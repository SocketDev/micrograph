use std::cmp::Ordering;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use crate::facts::codec;
use crate::facts::column::{Column, Packed, Packer};
use crate::facts::cover::{Contexts, Rows, Universe, omitted};
use crate::facts::predicates::{GROUP, INCOMPLETE, UNRESOLVED};
use crate::facts::value::Values;
use crate::memory::Share;
use crate::overlay::types::{ValueType, same_type};
use crate::util::bytes::{HeapBytes, shared_bytes};
use crate::util::js::compare_code_units;
use crate::util::seeded::HashMap;
use crate::work::{Done, Ticket, Work, error};

pub type WordId = u32;
/// Dependencies are `0..D`, groups `D..D + G`, in every dependency and group column; a
/// union column numbers a group in its own sort, `0..G`.
pub type NodeId = u32;
pub type WorkspaceId = u32;
pub type ValueId = u32;
pub type PredicateId = u32;
/// A named type a builder declares.
pub type TypeId = u32;

#[derive(Clone, Debug)]
pub enum Sort {
    Word,
    Dependency,
    Group,
    Workspace,
    Union(Union),
    Value(Arc<ValueType>),
}

impl Sort {
    pub fn same(&self, other: &Sort) -> bool {
        match (self, other) {
            (Sort::Value(x), Sort::Value(y)) => same_type(x, y),
            (Sort::Union(x), Sort::Union(y)) => x == y,
            (Sort::Value(_), _) | (_, Sort::Value(_)) => false,
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }

    /// A term's own sort and its number there.
    pub fn split(&self, number: u32) -> (&Sort, u32) {
        match self {
            Sort::Union(union) => {
                let (sort, number) = union.split(u128::from(number));
                (sort, number as u32)
            }
            sort => (sort, number),
        }
    }

    /// The number in this column of term `number` of `sort`, if it takes that sort.
    pub fn join(&self, sort: &Sort, number: u32) -> Option<u32> {
        match self {
            Sort::Union(union) => u32::try_from(union.join(sort, u128::from(number))?).ok(),
            _ => self.same(sort).then_some(number),
        }
    }

    pub fn holds(&self, sort: &Sort) -> bool {
        match self {
            Sort::Union(union) => union.sorts().any(|known| known.same(sort)),
            _ => self.same(sort),
        }
    }
}

/// Two or more term sorts. A term of the union is `n·k + j`: `n` its number
/// in its own sort, `j` its sort's place among the union's `k` sorts in
/// the order word, dependency, group, workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Union(u8);

static TERM_SORTS: [Sort; 4] = [Sort::Word, Sort::Dependency, Sort::Group, Sort::Workspace];

impl Union {
    pub const NODE: Union = Union(0b0110);

    pub fn of(sorts: &[Sort]) -> Option<Union> {
        let mut mask = 0u8;
        for sort in sorts {
            let bit = 1 << TERM_SORTS.iter().position(|term| term.same(sort))?;
            if mask & bit != 0 {
                return None;
            }
            mask |= bit;
        }
        (mask.count_ones() >= 2).then_some(Union(mask))
    }

    pub fn sorts(self) -> impl Iterator<Item = &'static Sort> {
        TERM_SORTS
            .iter()
            .enumerate()
            .filter(move |(at, _)| self.0 & (1 << at) != 0)
            .map(|(_, sort)| sort)
    }

    fn count(self) -> u128 {
        u128::from(self.0.count_ones())
    }

    /// `number` of a term of `sort`, if the union holds it.
    pub fn join(self, sort: &Sort, number: u128) -> Option<u128> {
        let place = self.sorts().position(|known| known.same(sort))?;
        number.checked_mul(self.count())?.checked_add(place as u128)
    }

    /// A term's sort and its number in that sort.
    pub fn split(self, number: u128) -> (&'static Sort, u128) {
        let place = (number % self.count()) as usize;
        let sort = self
            .sorts()
            .nth(place)
            .expect("a place among the union's sorts");
        (sort, number / self.count())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Define,
    Graph,
}

#[derive(Clone, Debug)]
pub struct Predicate {
    pub name: Box<str>,
    pub columns: Box<[Sort]>,
    pub place: Place,
    pub built_in: bool,
}

/// A part of a document a lenient read did not know.
#[derive(Clone, Debug)]
pub struct Skipped {
    pub at: Box<str>,
}

/// Words in code-unit order.
#[derive(Default)]
pub struct Words {
    texts: String,
    /// Where each word ends in `texts`.
    ends: Packed,
}

impl HeapBytes for Words {
    fn heap_bytes(&self) -> usize {
        self.texts.heap_bytes() + self.ends.heap_bytes()
    }
}

impl HeapBytes for Predicate {
    fn heap_bytes(&self) -> usize {
        self.name.heap_bytes()
            + self.columns.len() * size_of::<Sort>()
            + self
                .columns
                .iter()
                .map(|sort| match sort {
                    Sort::Value(value_type) => shared_bytes(value_type),
                    _ => 0,
                })
                .sum::<usize>()
    }
}

impl HeapBytes for Skipped {
    fn heap_bytes(&self) -> usize {
        self.at.heap_bytes()
    }
}

impl Words {
    pub(crate) fn sorted(words: Vec<Box<str>>) -> Words {
        debug_assert!(
            words
                .windows(2)
                .all(|pair| compare_code_units(&pair[0], &pair[1]).is_lt())
        );
        let mut texts = String::with_capacity(words.iter().map(|word| word.len()).sum());
        let mut ends = Packer::default();
        for word in words {
            texts.push_str(&word);
            ends.push(u32::try_from(texts.len()).expect("words within 2^32 bytes"));
        }
        Words {
            texts,
            ends: ends.finish(),
        }
    }

    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.len() == 0
    }

    pub fn get(&self, word: WordId) -> &str {
        let at = word as usize;
        let start = if at == 0 { 0 } else { self.ends.get(at - 1) };
        &self.texts[start as usize..self.ends.get(at) as usize]
    }

    pub fn find(&self, text: &str) -> Option<WordId> {
        let (mut low, mut high) = (0, self.len());
        while low < high {
            let middle = low + (high - low) / 2;
            match compare_code_units(self.get(middle as WordId), text) {
                Ordering::Less => low = middle + 1,
                Ordering::Greater => high = middle,
                Ordering::Equal => return Some(middle as WordId),
            }
        }
        None
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        (0..self.len() as WordId).map(|word| self.get(word))
    }
}

/// A relation's tuples, distinct and sorted, one column per sort.
#[derive(Default)]
pub(crate) struct Stored {
    pub len: usize,
    pub columns: Vec<Vec<u32>>,
}

impl Stored {
    /// Rows of `width` numbers, sorted and made distinct.
    pub fn from_rows(width: usize, flat: Vec<u32>) -> Stored {
        match width {
            0 => Stored {
                len: usize::from(!flat.is_empty()),
                columns: Vec::new(),
            },
            1 => Stored::sorted::<1>(flat),
            2 => Stored::sorted::<2>(flat),
            3 => Stored::sorted::<3>(flat),
            4 => Stored::sorted::<4>(flat),
            5 => Stored::sorted::<5>(flat),
            6 => Stored::sorted::<6>(flat),
            _ => Stored::sorted_wide(width, flat),
        }
    }

    fn sorted<const W: usize>(flat: Vec<u32>) -> Stored {
        let mut rows: Vec<[u32; W]> = flat.as_chunks::<W>().0.to_vec();
        drop(flat);
        rows.sort_unstable();
        rows.dedup();
        let columns = (0..W)
            .map(|column| rows.iter().map(|row| row[column]).collect())
            .collect();
        Stored {
            len: rows.len(),
            columns,
        }
    }

    fn sorted_wide(width: usize, flat: Vec<u32>) -> Stored {
        let count = flat.len() / width;
        let mut order: Vec<usize> = (0..count).collect();
        order
            .sort_unstable_by(|&x, &y| flat[x * width..][..width].cmp(&flat[y * width..][..width]));
        order.dedup_by(|x, y| flat[*x * width..][..width] == flat[*y * width..][..width]);
        let columns = (0..width)
            .map(|column| {
                order
                    .iter()
                    .map(|&row| flat[row * width + column])
                    .collect()
            })
            .collect();
        Stored {
            len: order.len(),
            columns,
        }
    }
}

/// Tuples as a document holds them, one packed column per sort.
#[derive(Default)]
pub(crate) struct Table {
    pub len: usize,
    pub columns: Box<[Packed]>,
}

impl HeapBytes for Table {
    fn heap_bytes(&self) -> usize {
        self.columns.heap_bytes()
    }
}

impl Table {
    pub fn pack(stored: &Stored) -> Table {
        Table {
            len: stored.len,
            columns: stored
                .columns
                .iter()
                .map(|column| Packed::pack(column))
                .collect(),
        }
    }

    pub fn all(&self) -> Tuples<'_> {
        Tuples {
            table: self,
            start: 0,
            len: self.len,
        }
    }
}

/// Tables filled graph after graph.
pub(crate) struct Tabler {
    len: usize,
    columns: Vec<Packer>,
}

impl Tabler {
    fn new(width: usize) -> Tabler {
        Tabler {
            len: 0,
            columns: (0..width).map(|_| Packer::default()).collect(),
        }
    }

    fn push(&mut self, tuples: &Stored) {
        self.len += tuples.len;
        for (packer, column) in self.columns.iter_mut().zip(&tuples.columns) {
            column.iter().for_each(|&number| packer.push(number));
        }
    }

    fn finish(self) -> Table {
        Table {
            len: self.len,
            columns: self.columns.into_iter().map(Packer::finish).collect(),
        }
    }
}

/// A graph predicate's facts in every graph, graph after graph: those
/// stated, and those a cover stands for.
#[derive(Default)]
pub(crate) struct Pool {
    stated: Table,
    covered: Table,
    cover: Option<(usize, Universe)>,
    /// By graph, where its rows start, then where the last graph's end.
    stated_at: Packed,
    covered_at: Packed,
    /// By graph, its facts, a covered one once per value of its omitted column.
    lens: Packed,
}

/// A graph's facts of one predicate, as the builder hands them to a pool.
pub(crate) struct Part {
    pub stated: Stored,
    pub covered: Option<Stored>,
    pub len: usize,
}

impl Part {
    pub fn stated(stated: Stored) -> Part {
        Part {
            len: stated.len,
            stated,
            covered: None,
        }
    }
}

pub(crate) struct Pooler {
    stated: Tabler,
    covered: Tabler,
    cover: Option<(usize, Universe)>,
    stated_at: Packer,
    covered_at: Packer,
    lens: Packer,
}

fn row(at: usize) -> Done<u32> {
    u32::try_from(at).or_else(|_| error("A predicate's facts pass 2^32 rows"))
}

impl Pooler {
    pub fn new(columns: &[Sort]) -> Pooler {
        let cover = omitted(columns);
        let mut pooler = Pooler {
            stated: Tabler::new(columns.len()),
            covered: Tabler::new(cover.map_or(0, |_| columns.len() - 1)),
            cover,
            stated_at: Packer::default(),
            covered_at: Packer::default(),
            lens: Packer::default(),
        };
        pooler.stated_at.push(0);
        pooler.covered_at.push(0);
        pooler
    }

    pub fn push(&mut self, part: Option<&Part>) -> Done<()> {
        let stated = part.map_or(0, |part| part.stated.len);
        let covered = part
            .and_then(|part| part.covered.as_ref())
            .map_or(0, |covered| covered.len);
        let stated_at = row(self.stated.len + stated)?;
        let covered_at = row(self.covered.len + covered)?;
        let len = row(part.map_or(0, |part| part.len))?;
        if let Some(part) = part {
            self.stated.push(&part.stated);
            if let Some(covered) = &part.covered {
                self.covered.push(covered);
            }
        }
        self.stated_at.push(stated_at);
        self.covered_at.push(covered_at);
        self.lens.push(len);
        Ok(())
    }

    pub fn finish(self) -> Pool {
        if self.stated.len + self.covered.len == 0 {
            return Pool::default();
        }
        Pool {
            stated: self.stated.finish(),
            covered: self.covered.finish(),
            cover: self.cover,
            stated_at: self.stated_at.finish(),
            covered_at: self.covered_at.finish(),
            lens: self.lens.finish(),
        }
    }
}

impl HeapBytes for Pool {
    fn heap_bytes(&self) -> usize {
        self.stated.heap_bytes()
            + self.covered.heap_bytes()
            + self.stated_at.heap_bytes()
            + self.covered_at.heap_bytes()
            + self.lens.heap_bytes()
    }
}

impl Pool {
    fn len(&self, graph: usize) -> usize {
        if self.lens.len() == 0 {
            0
        } else {
            self.lens.get(graph) as usize
        }
    }

    fn rows(at: &Packed, graph: usize) -> (usize, usize) {
        let start = at.get(graph) as usize;
        (start, at.get(graph + 1) as usize - start)
    }

    fn stated(&self, graph: usize) -> Tuples<'_> {
        let (start, len) = Pool::rows(&self.stated_at, graph);
        Tuples {
            table: &self.stated,
            start,
            len,
        }
    }

    fn covered(&self, graph: usize) -> Option<Covered<'_>> {
        let (omitted, universe) = self.cover?;
        let (start, len) = Pool::rows(&self.covered_at, graph);
        (len > 0).then_some(Covered {
            omitted,
            universe,
            tuples: Tuples {
                table: &self.covered,
                start,
                len,
            },
        })
    }
}

#[derive(Clone, Copy)]
pub struct Graph<'d> {
    document: &'d Document,
    at: usize,
}

impl<'d> Graph<'d> {
    pub fn workspaces(&self) -> u32 {
        self.document.workspaces.get(self.at)
    }

    pub fn relation(&self, predicate: PredicateId) -> Option<Relation<'d>> {
        let pool = self.document.pools.get(predicate as usize)?;
        let len = pool.len(self.at);
        let covered = pool.covered(self.at);
        let groups = covered
            .filter(|covered| covered.universe == Universe::Members)
            .and_then(|_| self.document.pools.get(GROUP as usize))
            .filter(|groups| groups.len(self.at) > 0)
            .map(|groups| groups.stated(self.at));
        (len > 0).then(|| Relation {
            stated: pool.stated(self.at),
            covered,
            groups,
            len,
        })
    }

    /// By predicate.
    pub fn relations(self) -> impl Iterator<Item = (PredicateId, Relation<'d>)> + 'd {
        (0..self.document.pools.len() as PredicateId)
            .filter_map(move |predicate| Some((predicate, self.relation(predicate)?)))
    }
}

/// A set of facts. A cover's facts omit a column and stand for every
/// value the document's facts give it there.
#[derive(Clone, Copy)]
pub struct Relation<'d> {
    stated: Tuples<'d>,
    covered: Option<Covered<'d>>,
    groups: Option<Tuples<'d>>,
    len: usize,
}

/// Covered facts: `tuples` omit column `omitted`, which ranges over `universe`.
#[derive(Clone, Copy)]
pub struct Covered<'d> {
    pub omitted: usize,
    pub universe: Universe,
    pub tuples: Tuples<'d>,
}

impl<'d> Relation<'d> {
    pub(crate) fn defined(table: &'d Table) -> Relation<'d> {
        Relation {
            stated: table.all(),
            covered: None,
            groups: None,
            len: table.len,
        }
    }

    /// Every fact, a covered one once per value of its omitted column.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The facts no cover stands for, sorted by tuple.
    pub fn stated(&self) -> Tuples<'d> {
        self.stated
    }

    pub fn covered(&self) -> Option<Covered<'d>> {
        self.covered
    }
}

/// Tuples, sorted, so grouped by their first column.
#[derive(Clone, Copy)]
pub struct Tuples<'d> {
    table: &'d Table,
    start: usize,
    len: usize,
}

impl<'d> Tuples<'d> {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn width(&self) -> usize {
        self.table.columns.len()
    }

    pub fn column(&self, at: usize) -> Column<'d> {
        self.table.columns[at].part(self.start..self.start + self.len)
    }

    pub fn tuple(&self, at: usize) -> impl Iterator<Item = u32> + 'd {
        assert!(at < self.len, "row {at} of {}", self.len);
        let (columns, row) = (&self.table.columns, self.start + at);
        columns.iter().map(move |column| column.get(row))
    }
}

impl Tuples<'_> {
    fn unpacked(&self) -> Stored {
        Stored {
            len: self.len,
            columns: (0..self.width())
                .map(|at| self.column(at).to_vec())
                .collect(),
        }
    }
}

impl PartialEq for Tuples<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len
            && self.width() == other.width()
            && (0..self.width()).all(|at| self.column(at) == other.column(at))
    }
}

impl Rows for Tuples<'_> {
    fn len(&self) -> usize {
        if self.width() == 0 { 0 } else { self.len }
    }

    fn at(&self, column: usize, row: usize) -> u32 {
        self.column(column).get(row)
    }

    fn find(&self, column: usize, rows: Range<usize>, value: u32) -> Range<usize> {
        let column = self.column(column);
        column.partition_point(rows.clone(), |x| x < value)
            ..column.partition_point(rows, |x| x <= value)
    }
}

/// Expands covered facts, keeping what it learns across relations; it builds what expanding
/// needs once a relation is covered.
pub struct Expander<'d> {
    define: &'d [Table],
    dependencies: u32,
    indexed: bool,
    contexts: Option<Contexts<'d>>,
}

impl Expander<'_> {
    /// Calls `fact` with each of `relation`'s facts, covered ones expanded.
    pub fn each_fact(&mut self, relation: Relation<'_>, mut fact: impl FnMut(&[u32])) {
        let expanded = self.expand(
            relation,
            |tuple| {
                fact(tuple);
                Ok(())
            },
            |_| Ok(()),
        );
        debug_assert!(expanded.is_ok(), "nothing refuses");
    }

    /// As `each_fact` until `fact` fails, what the expander holds counted by `held` before
    /// each covered fact is expanded.
    pub fn try_each_fact(
        &mut self,
        relation: Relation<'_>,
        fact: impl FnMut(&[u32]) -> Done<()>,
        held: &mut Ticket,
    ) -> Done<()> {
        self.expand(relation, fact, |bytes| held.resize(bytes))
    }

    fn expand(
        &mut self,
        relation: Relation<'_>,
        mut fact: impl FnMut(&[u32]) -> Done<()>,
        mut held: impl FnMut(usize) -> Done<()>,
    ) -> Done<()> {
        let stated = relation.stated;
        let mut tuple = vec![0; stated.width()];
        for row in 0..stated.len {
            for (number, at) in tuple.iter_mut().zip(stated.tuple(row)) {
                *number = at;
            }
            fact(&tuple)?;
        }
        let Some(cover) = relation.covered else {
            return Ok(());
        };
        if self.contexts.is_none() {
            held(Contexts::bytes_of(self.dependencies, self.indexed))?;
        }
        let contexts = self.contexts.get_or_insert_with(|| match self.indexed {
            true => Contexts::indexed(self.define, self.dependencies),
            false => Contexts::new(self.define, self.dependencies),
        });
        contexts.next_graph();
        let omitted = cover.omitted;
        let mut full = tuple.clone();
        for row in 0..cover.tuples.len {
            held(contexts.heap_bytes())?;
            for (column, number) in cover.tuples.tuple(row).enumerate() {
                full[column + usize::from(column >= omitted)] = number;
            }
            let mut failed = Ok(());
            contexts.each(
                cover.universe,
                relation.groups.as_ref().map(|groups| groups as &dyn Rows),
                &full,
                |value| {
                    if failed.is_ok() {
                        tuple.copy_from_slice(&full);
                        tuple[omitted] = value;
                        failed = fact(&tuple);
                    }
                },
            );
            failed?;
        }
        held(contexts.heap_bytes())
    }

    /// `relation` with every fact stated, sorted.
    pub(crate) fn whole(&mut self, relation: Relation<'_>) -> Stored {
        let width = relation.stated.width();
        let mut rows = Vec::with_capacity(relation.len * width);
        self.each_fact(relation, |tuple| rows.extend_from_slice(tuple));
        Stored::from_rows(width, rows)
    }
}

pub struct Document {
    pub(crate) words: Words,
    pub(crate) dependencies: u32,
    pub(crate) groups: u32,
    pub(crate) predicates: Vec<Predicate>,
    /// By predicate; empty for a graph's predicates.
    pub(crate) define: Vec<Table>,
    /// By graph.
    pub(crate) workspaces: Packed,
    /// By predicate; empty for a defining one.
    pub(crate) pools: Vec<Pool>,
    pub(crate) values: Values,
    pub(crate) skipped: Vec<Skipped>,
    pub(crate) share: Share,
}

impl HeapBytes for Document {
    fn heap_bytes(&self) -> usize {
        self.words.heap_bytes()
            + self.predicates.heap_bytes()
            + self.define.heap_bytes()
            + self.workspaces.heap_bytes()
            + self.pools.heap_bytes()
            + self.values.heap_bytes()
            + self.skipped.heap_bytes()
    }
}

impl Document {
    pub fn read(bytes: &[u8], work: &mut Work) -> Done<Document> {
        codec::read(bytes, work)
    }

    pub fn write(&self, out: &mut impl std::io::Write, work: &mut Work) -> Done<()> {
        codec::write(self, out, work)
    }

    /// Writes the document as if it stated no fact of the graph predicates
    /// `unwritten`: their facts, declarations, and the words and numbers only
    /// they use are left out.
    pub fn write_without(
        &self,
        unwritten: &[PredicateId],
        out: &mut impl std::io::Write,
        work: &mut Work,
    ) -> Done<()> {
        for &predicate in unwritten {
            match self.predicates.get(predicate as usize) {
                Some(declared) if declared.place == Place::Graph => {}
                Some(declared) => {
                    return error(format!(
                        "Predicate {} states no graph's facts",
                        declared.name
                    ));
                }
                None => return error(format!("No predicate {predicate}")),
            }
        }
        if unwritten
            .iter()
            .any(|&predicate| self.stated_in_graphs(predicate))
        {
            let written = crate::facts::compose::without(self, unwritten, work)?;
            let _written = work.take(written.heap_bytes())?;
            written.write(out, work)
        } else {
            self.write(out, work)
        }
    }

    pub fn words(&self) -> &Words {
        &self.words
    }

    pub fn dependencies(&self) -> u32 {
        self.dependencies
    }

    pub fn groups(&self) -> u32 {
        self.groups
    }

    pub fn predicates(&self) -> &[Predicate] {
        &self.predicates
    }

    /// The first predicate of that name; built-ins come first.
    pub fn predicate(&self, name: &str) -> Option<PredicateId> {
        self.predicates
            .iter()
            .position(|predicate| &*predicate.name == name)
            .map(|at| at as PredicateId)
    }

    /// Empty for a predicate whose place is a graph.
    pub fn define(&self, predicate: PredicateId) -> Relation<'_> {
        Relation::defined(&self.define[predicate as usize])
    }

    /// `unresolved` facts but those of `incomplete` nodes, which imply them.
    pub(crate) fn unimplied_unresolved(&self) -> Table {
        let incomplete = self.define[INCOMPLETE as usize].all().column(0);
        let rows: Vec<u32> = self.define[UNRESOLVED as usize]
            .all()
            .column(0)
            .iter()
            .filter(|&node| {
                let at = incomplete.partition_point(0..incomplete.len(), |known| known < node);
                at == incomplete.len() || incomplete.get(at) != node
            })
            .collect();
        Table::pack(&Stored::from_rows(1, rows))
    }

    /// Calls `fact` with each of `relation`'s facts, covered ones expanded.
    pub fn each_fact(&self, relation: Relation<'_>, fact: impl FnMut(&[u32])) {
        Expander {
            define: &self.define,
            dependencies: self.dependencies,
            indexed: false,
            contexts: None,
        }
        .each_fact(relation, fact);
    }

    /// For expanding many relations of this document.
    pub fn expander(&self) -> Expander<'_> {
        Expander {
            define: &self.define,
            dependencies: self.dependencies,
            indexed: true,
            contexts: None,
        }
    }

    pub fn graph(&self, at: usize) -> Graph<'_> {
        assert!(
            at < self.workspaces.len(),
            "graph {at} of {}",
            self.workspaces.len()
        );
        Graph { document: self, at }
    }

    pub fn graphs(&self) -> impl ExactSizeIterator<Item = Graph<'_>> {
        (0..self.workspaces.len()).map(|at| Graph { document: self, at })
    }

    pub(crate) fn stated_in_graphs(&self, predicate: PredicateId) -> bool {
        self.pools
            .get(predicate as usize)
            .is_some_and(|pool| pool.lens.len() > 0)
    }

    /// Equal graphs as one; per graph, the number of the one it is.
    pub(crate) fn merge_equal_graphs(&mut self) -> Vec<u32> {
        let count = self.graphs().len();
        let mut kept: Vec<usize> = Vec::with_capacity(count);
        let mut merged = Vec::with_capacity(count);
        let mut alike: HashMap<u64, Vec<u32>> = HashMap::default();
        for at in 0..count {
            let graph = self.graph(at);
            let places = alike.entry(content_hash(graph)).or_default();
            match places
                .iter()
                .find(|&&place| same_graph(self.graph(kept[place as usize]), graph))
            {
                Some(&place) => merged.push(place),
                None => {
                    let place = kept.len() as u32;
                    places.push(place);
                    merged.push(place);
                    kept.push(at);
                }
            }
        }
        if kept.len() < count {
            self.keep_graphs(&kept);
        }
        merged
    }

    fn keep_graphs(&mut self, kept: &[usize]) {
        let pools = std::mem::take(&mut self.pools);
        self.pools = pools
            .into_iter()
            .zip(&self.predicates)
            .map(|(pool, predicate)| {
                if pool.lens.len() == 0 {
                    return pool;
                }
                let mut pooler = Pooler::new(&predicate.columns);
                for &graph in kept {
                    let part = (pool.len(graph) > 0).then(|| Part {
                        stated: pool.stated(graph).unpacked(),
                        covered: pool.covered(graph).map(|covered| covered.tuples.unpacked()),
                        len: pool.len(graph),
                    });
                    pooler
                        .push(part.as_ref())
                        .expect("kept graphs fit where all did");
                }
                pooler.finish()
            })
            .collect();
        let mut workspaces = Packer::default();
        kept.iter()
            .for_each(|&graph| workspaces.push(self.workspaces.get(graph)));
        self.workspaces = workspaces.finish();
    }

    pub fn values(&self) -> &Values {
        &self.values
    }

    pub fn skipped(&self) -> &[Skipped] {
        &self.skipped
    }
}

fn content_hash(graph: Graph<'_>) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    graph.workspaces().hash(&mut hasher);
    for (predicate, relation) in graph.relations() {
        (predicate, relation.len()).hash(&mut hasher);
        let covered = relation.covered().map(|cover| cover.tuples);
        for tuples in std::iter::once(relation.stated()).chain(covered) {
            for column in 0..tuples.width() {
                tuples
                    .column(column)
                    .iter()
                    .for_each(|number| number.hash(&mut hasher));
            }
            u32::MAX.hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn same_graph(x: Graph<'_>, y: Graph<'_>) -> bool {
    x.workspaces() == y.workspaces()
        && x.relations().count() == y.relations().count()
        && x.relations().zip(y.relations()).all(|((p, a), (q, b))| {
            p == q
                && a.len() == b.len()
                && a.stated() == b.stated()
                && a.covered().map(|cover| cover.tuples) == b.covered().map(|cover| cover.tuples)
        })
}
