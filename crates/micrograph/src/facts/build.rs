use std::sync::Arc;

use crate::facts::column::{BLOCK, Packed, Packer};
use crate::facts::cover::{Contexts, Rows, cover, omitted};
use crate::facts::model::{
    Document, NodeId, Part, Place, Pooler, Predicate, PredicateId, Sort, Stored, Table, TypeId,
    Union, ValueId, Words,
};
use crate::facts::predicates::{
    DEPENDS_ON, DIRECT, GROUP, INCOMPLETE, MODULE, NAME, PACKAGE, REPLACED, UNRESOLVED, built_ins,
};
use crate::facts::value::Values;
use crate::overlay::ordered::Json;
use crate::overlay::types::{Type, TypeError, ValueType, fail, same_type, value_type};
use crate::util::js::compare_code_units;
use crate::util::refine::{Rankable, rank_by_first};
use crate::util::seeded::HashMap;
use crate::work::{Done, Work, error};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BWord(u32);

impl BWord {
    pub(crate) fn id(self) -> u32 {
        self.0
    }
}

/// A dependency or group before §5 settles its identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BNode {
    Dependency(u32),
    Group(u32),
}

pub enum Term<'a> {
    Word(BWord),
    Node(BNode),
    Workspace(u32),
    Value(&'a serde_json::Value),
    /// A value of another document, as it is there.
    Stored(&'a Document, ValueId),
}

/// Facts with provisional numbers: a term as made, in a union column as
/// `Union` places it.
pub struct Builder {
    predicates: Vec<Predicate>,
    /// Named types, each a `ValueType::Named`.
    types: Vec<Type>,
    words: Vec<Box<str>>,
    word_at: HashMap<Box<str>, u32>,
    dependencies: u32,
    groups: u32,
    values: Values,
    define: Vec<Vec<u32>>,
    graphs: Vec<Staged>,
    row: Vec<u32>,
}

struct Staged {
    workspaces: u32,
    facts: HashMap<PredicateId, Staging>,
}

/// A graph's rows of one predicate as stated: whole blocks packed column by
/// column, the rest as rows, so a small relation costs no more than its rows.
#[derive(Default)]
struct Staging {
    columns: Vec<Packer>,
    tail: Vec<u32>,
}

impl Staging {
    fn push(&mut self, row: &[u32]) {
        self.tail.extend_from_slice(row);
        let width = row.len();
        if self.tail.len() == width * BLOCK {
            if self.columns.is_empty() {
                self.columns = row.iter().map(|_| Packer::default()).collect();
            }
            let mut block = [0; BLOCK];
            for (column, packer) in self.columns.iter_mut().enumerate() {
                for (at, row) in self.tail.chunks_exact(width).enumerate() {
                    block[at] = row[column];
                }
                packer.seal(&block);
            }
            self.tail.clear();
        }
    }

    fn finish(self) -> Stated {
        Stated {
            columns: self.columns.into_iter().map(Packer::finish).collect(),
            tail: self.tail.into(),
        }
    }
}

struct Stated {
    columns: Box<[Packed]>,
    tail: Box<[u32]>,
}

impl Stated {
    fn each(&self, width: usize, mut number: impl FnMut(usize, u32)) {
        for (column, numbers) in self.columns.iter().enumerate() {
            numbers.each(|_, at| number(column, at));
        }
        for row in self.tail.chunks_exact(width) {
            row.iter()
                .enumerate()
                .for_each(|(column, &at)| number(column, at));
        }
    }

    fn rows(&self, width: usize) -> Vec<u32> {
        let packed = self.columns.first().map_or(0, Packed::len);
        let mut rows = vec![0; packed * width + self.tail.len()];
        for (column, numbers) in self.columns.iter().enumerate() {
            numbers.each(|row, number| rows[row * width + column] = number);
        }
        rows[packed * width..].copy_from_slice(&self.tail);
        rows
    }
}

struct Finished {
    workspaces: u32,
    facts: Vec<(PredicateId, Stated)>,
}

pub struct GraphBuilder<'b> {
    builder: &'b mut Builder,
    at: u32,
}

impl Builder {
    pub fn new(work: &mut Work) -> Builder {
        let predicates = built_ins();
        Builder {
            define: vec![Vec::new(); predicates.len()],
            predicates,
            types: Vec::new(),
            words: Vec::new(),
            word_at: HashMap::default(),
            dependencies: 0,
            groups: 0,
            values: Values::default(),
            graphs: Vec::new(),
            row: Vec::new(),
        }
    }

    /// A named type; its `{"ref": name}`s name types of `uses`.
    pub fn declare_type(
        &mut self,
        name: &str,
        value_type: &serde_json::Value,
        uses: &[TypeId],
    ) -> Done<TypeId> {
        keyable("Type", name)?;
        let named: Type = Arc::new(ValueType::Named {
            name: name.to_string(),
            shared: false,
            value: self.compile(value_type, name, uses)?,
        });
        if let Some(found) = self.types.iter().position(|known| same_type(known, &named)) {
            return Ok(found as TypeId);
        }
        self.types.push(named);
        Ok(self.types.len() as TypeId - 1)
    }

    pub(crate) fn compile(
        &self,
        value_type: &serde_json::Value,
        place: &str,
        uses: &[TypeId],
    ) -> Done<Type> {
        let json: Json = serde_json::from_value(value_type.clone())
            .map_err(|problem| crate::work::Fail::Error(problem.to_string()))?;
        let mut used = Vec::with_capacity(uses.len());
        for &type_id in uses {
            match self.types.get(type_id as usize) {
                Some(named) => used.push(named.clone()),
                None => return error(format!("{place} uses no type {type_id}")),
            }
        }
        let named = |name: &str, place: &str| -> Result<Type, TypeError> {
            let mut found = used.iter().filter(
                |named| matches!(&***named, ValueType::Named { name: known, .. } if known == name),
            );
            match (found.next(), found.next()) {
                (Some(named), None) => Ok(named.clone()),
                (Some(_), Some(_)) => fail(place, &format!("uses two types {name}")),
                (None, _) => fail(place, &format!("uses no type {name}")),
            }
        };
        value_type_of(&json, &named, place)
    }

    /// A predicate of `columns`, then a value column of `value_type` if given.
    pub fn declare(
        &mut self,
        name: &str,
        columns: &[Sort],
        value_type: Option<&serde_json::Value>,
        uses: &[TypeId],
    ) -> Done<PredicateId> {
        let mut sorts = columns.to_vec();
        if let Some(value_type) = value_type {
            sorts.push(Sort::Value(self.compile(value_type, name, uses)?));
        }
        self.declare_sorts(name, sorts)
    }

    pub(crate) fn declare_sorts(&mut self, name: &str, sorts: Vec<Sort>) -> Done<PredicateId> {
        keyable("Predicate", name)?;
        if sorts.is_empty() {
            return error(format!("Predicate {name} has no columns"));
        }
        let found = self.predicates.iter().position(|known| {
            &*known.name == name
                && known.place == Place::Graph
                && known.columns.len() == sorts.len()
                && known.columns.iter().zip(&sorts).all(|(x, y)| x.same(y))
        });
        if let Some(found) = found {
            return Ok(found as PredicateId);
        }
        self.predicates.push(Predicate {
            name: name.into(),
            columns: sorts.into(),
            place: Place::Graph,
            built_in: false,
        });
        self.define.push(Vec::new());
        Ok(self.predicates.len() as PredicateId - 1)
    }

    /// `document`'s predicate as this builder's; a built-in is this builder's own.
    pub fn declare_from(
        &mut self,
        document: &Document,
        predicate: PredicateId,
    ) -> Done<PredicateId> {
        let declared = &document.predicates()[predicate as usize];
        if declared.built_in {
            return Ok(self
                .predicates
                .iter()
                .position(|own| own.built_in && own.name == declared.name)
                .expect("built-ins are the same in every document")
                as PredicateId);
        }
        self.declare_sorts(&declared.name, declared.columns.to_vec())
    }

    /// Indexed by `PredicateId`, as `Document::predicates`.
    pub fn predicates(&self) -> &[Predicate] {
        &self.predicates
    }

    pub fn predicate(&self, name: &str) -> Option<PredicateId> {
        self.predicates
            .iter()
            .position(|predicate| &*predicate.name == name)
            .map(|at| at as PredicateId)
    }

    pub fn word(&mut self, text: &str) -> Done<BWord> {
        if let Some(&word) = self.word_at.get(text) {
            return Ok(BWord(word));
        }
        let word = self.words.len() as u32;
        self.words.push(text.into());
        self.word_at.insert(text.into(), word);
        Ok(BWord(word))
    }

    /// Provisional; identity is settled by §5 at `finish`.
    pub fn dependency(&mut self) -> Done<BNode> {
        self.dependencies += 1;
        Ok(BNode::Dependency(self.dependencies - 1))
    }

    pub fn group(&mut self) -> Done<BNode> {
        self.groups += 1;
        Ok(BNode::Group(self.groups - 1))
    }

    /// An identifying fact: `dependsOn` facts may form cycles.
    pub fn define(&mut self, predicate: PredicateId, terms: &[Term]) -> Done<()> {
        let mut row = std::mem::take(&mut self.row);
        row.clear();
        self.row(predicate, Place::Define, None, terms, &mut row)?;
        self.define[predicate as usize].extend_from_slice(&row);
        self.row = row;
        Ok(())
    }

    fn row(
        &mut self,
        predicate: PredicateId,
        place: Place,
        workspaces: Option<u32>,
        terms: &[Term],
        row: &mut Vec<u32>,
    ) -> Done<()> {
        let Some(declared) = self.predicates.get(predicate as usize) else {
            return error(format!("No predicate {predicate}"));
        };
        if declared.place != place {
            return error(format!(
                "{} is not stated {}",
                declared.name,
                match place {
                    Place::Define => "in define",
                    Place::Graph => "in a graph",
                }
            ));
        }
        if declared.columns.len() != terms.len() {
            return error(format!(
                "{} takes {} terms, not {}",
                declared.name,
                declared.columns.len(),
                terms.len()
            ));
        }
        for (column, term) in terms.iter().enumerate() {
            let sort = self.predicates[predicate as usize].columns[column].clone();
            let number = match (&sort, term) {
                (Sort::Value(value_type), Term::Value(json)) => {
                    let value = self.values.json(json);
                    Some(self.typed(value_type, value, predicate, column)?)
                }
                (Sort::Value(value_type), Term::Stored(document, value)) => {
                    let value = self.values.copy(document.values(), *value);
                    Some(self.typed(value_type, value, predicate, column)?)
                }
                (Sort::Union(union), term) => {
                    let sort = match term {
                        Term::Word(_) => Some(Sort::Word),
                        Term::Node(BNode::Dependency(_)) => Some(Sort::Dependency),
                        Term::Node(BNode::Group(_)) => Some(Sort::Group),
                        Term::Workspace(_) => Some(Sort::Workspace),
                        _ => None,
                    };
                    sort.and_then(|sort| {
                        let number = self.term_number(&sort, term, workspaces)?;
                        let number = union.join(&sort, u128::from(number))?;
                        u32::try_from(number).ok()
                    })
                }
                (sort, term) => self.term_number(sort, term, workspaces),
            };
            let Some(number) = number else {
                return error(format!(
                    "{}'s column {column} takes no such term",
                    self.predicates[predicate as usize].name
                ));
            };
            row.push(number);
        }
        Ok(())
    }

    fn term_number(&self, sort: &Sort, term: &Term, workspaces: Option<u32>) -> Option<u32> {
        match (sort, term) {
            (Sort::Word, Term::Word(BWord(word))) if *word < self.words.len() as u32 => Some(*word),
            (Sort::Dependency, Term::Node(BNode::Dependency(at))) if *at < self.dependencies => {
                Some(*at)
            }
            (Sort::Group, Term::Node(BNode::Group(at))) if *at < self.groups => Some(*at),
            (Sort::Workspace, Term::Workspace(at))
                if workspaces.is_some_and(|count| *at < count) =>
            {
                Some(*at)
            }
            _ => None,
        }
    }

    fn typed(
        &self,
        value_type: &ValueType,
        value: ValueId,
        predicate: PredicateId,
        column: usize,
    ) -> Done<u32> {
        if self.values.accepts(value_type, value) {
            return Ok(value);
        }
        error(format!(
            "{}'s column {column} does not take {}",
            self.predicates[predicate as usize].name,
            self.values.canonical(value)
        ))
    }

    pub(crate) fn named_type(&self, type_id: TypeId) -> Type {
        self.types[type_id as usize].clone()
    }

    pub(crate) fn values_mut(&mut self) -> &mut Values {
        &mut self.values
    }

    /// `define`'s rows of `predicate`, taken until `restore_define`.
    pub(crate) fn take_define(&mut self, predicate: PredicateId) -> Vec<u32> {
        std::mem::take(&mut self.define[predicate as usize])
    }

    pub(crate) fn restore_define(&mut self, predicate: PredicateId, rows: Vec<u32>) {
        self.define[predicate as usize] = rows;
    }

    pub(crate) fn raw(
        &mut self,
        graph: Option<u32>,
        predicate: PredicateId,
        row: &[u32],
    ) -> Done<()> {
        let Some(declared) = self.predicates.get(predicate as usize) else {
            return error(format!("No predicate {predicate}"));
        };
        let place = if graph.is_some() {
            Place::Graph
        } else {
            Place::Define
        };
        if declared.place != place || declared.columns.len() != row.len() {
            return error(format!("{} does not take this fact", declared.name));
        }
        for (sort, &number) in declared.columns.iter().zip(row) {
            let (sort, number) = match sort {
                Sort::Union(union) => {
                    let (sort, number) = union.split(u128::from(number));
                    (sort, number as u32)
                }
                sort => (sort, number),
            };
            match sort {
                Sort::Word if number as usize >= self.words.len() => {
                    return error(format!("Word {number} is out of range"));
                }
                Sort::Dependency => self.dependencies = self.dependencies.max(number + 1),
                Sort::Group => self.groups = self.groups.max(number + 1),
                Sort::Workspace => {
                    let Some(graph) = graph else {
                        return error("A workspace in define");
                    };
                    let staged = &mut self.graphs[graph as usize];
                    staged.workspaces = staged.workspaces.max(number + 1);
                }
                Sort::Value(value_type) if !self.values.accepts(value_type, number) => {
                    return error(format!(
                        "{} does not take {}",
                        declared.name,
                        self.values.canonical(number)
                    ));
                }
                _ => {}
            }
        }
        match graph {
            None => self.define[predicate as usize].extend_from_slice(row),
            Some(graph) => self.graphs[graph as usize]
                .facts
                .entry(predicate)
                .or_default()
                .push(row),
        }
        Ok(())
    }

    /// Graphs are numbered in the order they are made.
    pub fn graph(&mut self) -> GraphBuilder<'_> {
        self.graphs.push(Staged {
            workspaces: 0,
            facts: HashMap::default(),
        });
        let at = self.graphs.len() as u32 - 1;
        GraphBuilder { builder: self, at }
    }

    /// Reopens graph `at`; its workspaces keep their numbers.
    pub fn graph_at(&mut self, at: u32) -> GraphBuilder<'_> {
        assert!((at as usize) < self.graphs.len(), "graph {at} was not made");
        GraphBuilder { builder: self, at }
    }

    pub fn finish(self, work: &mut Work) -> Done<Document> {
        self.finish_numbered(work).map(|(document, _)| document)
    }

    pub fn finish_numbered(self, work: &mut Work) -> Done<(Document, Numbering)> {
        let Builder {
            predicates,
            words,
            dependencies,
            groups,
            values,
            mut define,
            graphs,
            ..
        } = self;
        let graphs: Vec<Finished> = graphs
            .into_iter()
            .map(|staged| {
                let mut facts: Vec<(PredicateId, Stated)> = staged
                    .facts
                    .into_iter()
                    .map(|(predicate, staging)| (predicate, staging.finish()))
                    .collect();
                facts.sort_unstable_by_key(|(predicate, _)| *predicate);
                Finished {
                    workspaces: staged.workspaces,
                    facts,
                }
            })
            .collect();
        let used = Used::of(
            &predicates,
            &define,
            &graphs,
            [
                words.len(),
                dependencies as usize,
                groups as usize,
                values.len(),
            ],
        );
        let (words, word_order) = sorted_words(words, &used.words);
        let (values, value_order) = values.into_canonical(&used.values);
        let (dependency_rank, dependency_count) = kept(
            rank_dependencies(dependencies, &define, &word_order),
            &used.dependencies,
        );
        let (group_rank, group_count) = kept(
            rank_groups(groups, &define, &word_order, &dependency_rank),
            &used.groups,
        );
        let ranks = predicate_ranks(&predicates)?;
        let numbers = Numbers {
            words: &word_order,
            values: &value_order,
            dependencies: &dependency_rank,
            groups: &group_rank,
            group_base: dependency_count,
        };
        let mut stored = Vec::with_capacity(predicates.len());
        for (predicate, rows) in define.iter_mut().enumerate() {
            let columns = &predicates[predicate].columns;
            numbers.renumber(columns, rows, None);
            stored.push(Table::pack(&Stored::from_rows(
                columns.len(),
                std::mem::take(rows),
            )));
        }
        let mut workspaces = Vec::with_capacity(graphs.len());
        let mut graph_numbers = Vec::with_capacity(graphs.len());
        let mut kept = 0;
        let mut counts = Packer::default();
        let mut poolers: Vec<Pooler> = predicates
            .iter()
            .map(|predicate| Pooler::new(&predicate.columns))
            .collect();
        let mut contexts = Contexts::indexed(&stored, dependency_count);
        for staged in graphs {
            if staged.facts.is_empty() {
                graph_numbers.push(None);
                workspaces.push(vec![None; staged.workspaces as usize]);
                continue;
            }
            graph_numbers.push(Some(kept));
            kept += 1;
            let (parts, order, count) = numbers.graph(&predicates, &ranks, staged, &mut contexts);
            counts.push(count);
            workspaces.push(order);
            let mut parts = parts.into_iter().peekable();
            for (predicate, pooler) in poolers.iter_mut().enumerate() {
                let part = parts.next_if(|(at, _)| *at as usize == predicate);
                pooler.push(part.as_ref().map(|(_, part)| part));
            }
        }
        let pools = poolers.into_iter().map(Pooler::finish).collect();
        drop(contexts);
        let nodes = dependency_rank
            .iter()
            .map(|&rank| (rank != u32::MAX).then_some(rank))
            .chain(
                group_rank
                    .iter()
                    .map(|&rank| (rank != u32::MAX).then(|| dependency_count + rank)),
            )
            .collect();
        let mut numbering = Numbering {
            graphs: graph_numbers,
            workspaces,
            nodes,
        };
        let mut document = Document {
            words,
            dependencies: dependency_count,
            groups: group_count,
            predicates,
            define: stored,
            workspaces: counts.finish(),
            pools,
            values,
            skipped: Vec::new(),
        };
        let merged = document.merge_equal_graphs();
        for graph in numbering.graphs.iter_mut().flatten() {
            *graph = merged[*graph as usize];
        }
        Ok((document, numbering))
    }
}

/// Where `finish_numbered` put what was staged: graphs in `graph()` order,
/// each graph's workspaces in `workspace()` order, and nodes in the order
/// made, dependencies first.
pub struct Numbering {
    /// None for a graph that states no fact.
    pub graphs: Vec<Option<u32>>,
    /// None for a workspace no fact names.
    pub workspaces: Vec<Vec<Option<u32>>>,
    /// None for a node no fact names.
    pub nodes: Vec<Option<NodeId>>,
}

fn value_type_of(
    json: &Json,
    named: &dyn Fn(&str, &str) -> Result<Type, TypeError>,
    place: &str,
) -> Done<Type> {
    value_type(json, named, place, true)
        .map_err(|TypeError(problem)| crate::work::Fail::Error(problem))
}

/// What some fact names, by provisional number: words, dependencies, groups, values.
struct Used {
    words: Vec<bool>,
    dependencies: Vec<bool>,
    groups: Vec<bool>,
    values: Vec<bool>,
}

impl Used {
    fn of(
        predicates: &[Predicate],
        define: &[Vec<u32>],
        graphs: &[Finished],
        sizes: [usize; 4],
    ) -> Used {
        let mut used = Used {
            words: vec![false; sizes[0]],
            dependencies: vec![false; sizes[1]],
            groups: vec![false; sizes[2]],
            values: vec![false; sizes[3]],
        };
        let mut mark = |sort: &Sort, number: u32| {
            let (sort, number) = match sort {
                Sort::Union(union) => {
                    let (sort, number) = union.split(u128::from(number));
                    (sort, number as usize)
                }
                sort => (sort, number as usize),
            };
            match sort {
                Sort::Word => used.words[number] = true,
                Sort::Dependency => used.dependencies[number] = true,
                Sort::Group => used.groups[number] = true,
                Sort::Workspace | Sort::Union(_) => {}
                Sort::Value(_) => used.values[number] = true,
            }
        };
        for (predicate, rows) in define.iter().enumerate() {
            let columns = &predicates[predicate].columns;
            for row in rows.chunks_exact(columns.len()) {
                for (&number, sort) in row.iter().zip(columns.iter()) {
                    mark(sort, number);
                }
            }
        }
        for (predicate, stated) in graphs.iter().flat_map(|graph| &graph.facts) {
            let columns = &predicates[*predicate as usize].columns;
            stated.each(columns.len(), |column, number| {
                mark(&columns[column], number)
            });
        }
        used
    }
}

/// Ranks of what is used, from 0 with no gaps, and their count; `u32::MAX` for the rest.
fn kept(ranks: Vec<u32>, used: &[bool]) -> (Vec<u32>, u32) {
    let mut distinct: Vec<u32> = ranks
        .iter()
        .zip(used)
        .filter(|(_, used)| **used)
        .map(|(rank, _)| *rank)
        .collect();
    distinct.sort_unstable();
    distinct.dedup();
    let ranks = ranks
        .iter()
        .zip(used)
        .map(|(rank, used)| {
            if *used {
                distinct.binary_search(rank).expect("a used rank") as u32
            } else {
                u32::MAX
            }
        })
        .collect();
    (ranks, distinct.len() as u32)
}

fn sorted_words(words: Vec<Box<str>>, used: &[bool]) -> (Words, Vec<u32>) {
    let mut sorted: Vec<u32> = (0..words.len() as u32)
        .filter(|&word| used[word as usize])
        .collect();
    sorted.sort_by(|&x, &y| compare_code_units(&words[x as usize], &words[y as usize]));
    let mut order = vec![u32::MAX; words.len()];
    for (new, &old) in sorted.iter().enumerate() {
        order[old as usize] = new as u32;
    }
    let mut words: Vec<Option<Box<str>>> = words.into_iter().map(Some).collect();
    let texts = sorted
        .iter()
        .map(|&old| words[old as usize].take().expect("each word once"))
        .collect();
    (Words::sorted(texts), order)
}

fn rows(
    define: &[Vec<u32>],
    predicate: PredicateId,
    width: usize,
) -> std::slice::ChunksExact<'_, u32> {
    define[predicate as usize].chunks_exact(width)
}

fn open_lists(define: &[Vec<u32>], sort: &Sort, count: usize) -> Vec<(bool, bool)> {
    let mut flags = vec![(false, false); count];
    let node = |number: u32| {
        let (of, at) = Union::NODE.split(u128::from(number));
        of.same(sort).then_some(at as usize)
    };
    for row in rows(define, UNRESOLVED, 1) {
        if let Some(at) = node(row[0]) {
            flags[at].0 = true;
        }
    }
    for row in rows(define, INCOMPLETE, 1) {
        if let Some(at) = node(row[0]) {
            flags[at].1 = true;
        }
    }
    flags
}

fn sorted_set(mut list: Vec<u32>) -> Vec<u32> {
    list.sort_unstable();
    list.dedup();
    list
}

/// §6: by `package` words, then `module` words, then open lists, then refined by `dependsOn`.
fn rank_dependencies(count: u32, define: &[Vec<u32>], word_order: &[u32]) -> Vec<u32> {
    let count = count as usize;
    let words = |predicate| {
        move || rows(define, predicate, 2).map(|row| (row[0] as usize, word_order[row[1] as usize]))
    };
    let packages = Grouped::of(count, words(PACKAGE), true);
    let modules = Grouped::of(count, words(MODULE), true);
    let flags = open_lists(define, &Sort::Dependency, count);
    let key = |node: usize| (packages.items(node), modules.items(node), flags[node]);
    let mut sorted: Vec<u32> = (0..count as u32).collect();
    sorted.sort_unstable_by(|&x, &y| key(x as usize).cmp(&key(y as usize)));
    let mut firsts = vec![0u32; count];
    for at in 1..count {
        let (before, node) = (sorted[at - 1] as usize, sorted[at] as usize);
        firsts[node] = firsts[before] + u32::from(key(before) != key(node));
    }
    drop(sorted);
    drop((packages, modules, flags));
    let children = Grouped::of(
        count,
        || rows(define, DEPENDS_ON, 2).map(|row| (row[0] as usize, row[1])),
        false,
    );
    let mut nodes = Rankable::new();
    for node in 0..count {
        for &child in children.items(node) {
            nodes.target(child as i32);
        }
        nodes.end_list(false);
        nodes.end_node();
    }
    drop(children);
    rank_by_first(&nodes, firsts.into_iter())
}

struct Grouped {
    starts: Vec<u32>,
    items: Vec<u32>,
}

impl Grouped {
    fn of<I: Iterator<Item = (usize, u32)>>(
        count: usize,
        pairs: impl Fn() -> I,
        sets: bool,
    ) -> Grouped {
        let mut starts = vec![0u32; count + 1];
        for (node, _) in pairs() {
            starts[node + 1] += 1;
        }
        for at in 0..count {
            starts[at + 1] += starts[at];
        }
        let mut next = starts.clone();
        let mut items = vec![0; starts[count] as usize];
        for (node, item) in pairs() {
            items[next[node] as usize] = item;
            next[node] += 1;
        }
        drop(next);
        if sets {
            let mut kept = 0;
            for node in 0..count {
                let (start, end) = (starts[node] as usize, starts[node + 1] as usize);
                items[start..end].sort_unstable();
                starts[node] = kept as u32;
                for at in start..end {
                    if at == start || items[at] != items[at - 1] {
                        items[kept] = items[at];
                        kept += 1;
                    }
                }
            }
            starts[count] = kept as u32;
            items.truncate(kept);
        }
        Grouped { starts, items }
    }

    fn items(&self, node: usize) -> &[u32] {
        &self.items[self.starts[node] as usize..self.starts[node + 1] as usize]
    }
}

/// §6: by `name` words, then `direct` dependencies, then `replaced` pairs, then open lists.
fn rank_groups(
    count: u32,
    define: &[Vec<u32>],
    word_order: &[u32],
    dependency: &[u32],
) -> Vec<u32> {
    let count = count as usize;
    let mut names = vec![Vec::new(); count];
    let mut direct = vec![Vec::new(); count];
    let mut replaced = vec![Vec::new(); count];
    for row in rows(define, NAME, 2) {
        names[row[0] as usize].push(word_order[row[1] as usize]);
    }
    for row in rows(define, DIRECT, 2) {
        direct[row[0] as usize].push(dependency[row[1] as usize]);
    }
    for row in rows(define, REPLACED, 3) {
        replaced[row[0] as usize].push((dependency[row[1] as usize], dependency[row[2] as usize]));
    }
    let flags = open_lists(define, &Sort::Group, count);
    let keys: Vec<_> = names
        .into_iter()
        .zip(direct)
        .zip(replaced)
        .zip(flags)
        .map(|(((names, direct), mut replaced), flags)| {
            replaced.sort_unstable();
            replaced.dedup();
            (sorted_set(names), sorted_set(direct), replaced, flags)
        })
        .collect();
    let mut sorted: Vec<usize> = (0..count).collect();
    sorted.sort_by(|&x, &y| keys[x].cmp(&keys[y]));
    let mut rank = vec![0; count];
    let mut next = 0;
    for (at, &group) in sorted.iter().enumerate() {
        if at > 0 && keys[sorted[at - 1]] != keys[group] {
            next += 1;
        }
        rank[group] = next;
    }
    rank
}

struct Numbers<'a> {
    words: &'a [u32],
    values: &'a [u32],
    dependencies: &'a [u32],
    groups: &'a [u32],
    group_base: u32,
}

impl Numbers<'_> {
    /// Final numbers in place; a workspace column through `workspaces` where given.
    fn renumber(&self, columns: &[Sort], rows: &mut [u32], workspaces: Option<&[u32]>) {
        let width = columns.len();
        for row in rows.chunks_exact_mut(width) {
            for (number, sort) in row.iter_mut().zip(columns) {
                *number = match sort {
                    Sort::Group => self.group_base + self.groups[*number as usize],
                    Sort::Union(union) => {
                        let (sort, at) = union.split(u128::from(*number));
                        let at = match sort {
                            Sort::Group => self.groups[at as usize],
                            sort => self.plain(sort, at as u32, workspaces),
                        };
                        let joined = union
                            .join(sort, u128::from(at))
                            .expect("a sort of the union");
                        u32::try_from(joined).expect("a renumbered term no larger than as stated")
                    }
                    sort => self.plain(sort, *number, workspaces),
                };
            }
        }
    }

    fn plain(&self, sort: &Sort, number: u32, workspaces: Option<&[u32]>) -> u32 {
        match sort {
            Sort::Word => self.words[number as usize],
            Sort::Dependency => self.dependencies[number as usize],
            Sort::Group => self.group_base + self.groups[number as usize],
            Sort::Workspace => workspaces.map_or(number, |order| order[number as usize]),
            Sort::Union(_) => unreachable!("a union of term sorts"),
            Sort::Value(_) => self.values[number as usize],
        }
    }

    fn graph(
        &self,
        predicates: &[Predicate],
        ranks: &[u32],
        staged: Finished,
        contexts: &mut Contexts,
    ) -> (Vec<(PredicateId, Part)>, Vec<Option<u32>>, u32) {
        let mut facts: Vec<(PredicateId, Vec<u32>)> = staged
            .facts
            .into_iter()
            .map(|(predicate, stated)| {
                let width = predicates[predicate as usize].columns.len();
                (predicate, stated.rows(width))
            })
            .collect();
        for (predicate, rows) in &mut facts {
            self.renumber(&predicates[*predicate as usize].columns, rows, None);
        }
        let (order, count) = workspace_order(staged.workspaces, predicates, ranks, &facts);
        let mut relations: Vec<(PredicateId, Stored)> = facts
            .into_iter()
            .map(|(predicate, mut rows)| {
                let columns = &predicates[predicate as usize].columns;
                renumber_workspaces(columns, &mut rows, &order);
                (predicate, Stored::from_rows(columns.len(), rows))
            })
            .collect();
        let groups = relations
            .iter()
            .position(|(predicate, _)| *predicate == GROUP)
            .map(|at| relations.remove(at).1);
        contexts.next_graph();
        let mut parts: Vec<(PredicateId, Part)> = relations
            .into_iter()
            .map(|(predicate, stored)| {
                let columns = &predicates[predicate as usize].columns;
                let part = match omitted(columns) {
                    Some((omitted, universe)) => cover(
                        stored,
                        omitted,
                        universe,
                        contexts,
                        groups.as_ref().map(|groups| groups as &dyn Rows),
                    ),
                    None => Part::stated(stored),
                };
                (predicate, part)
            })
            .collect();
        if let Some(groups) = groups {
            let at = parts.partition_point(|(predicate, _)| *predicate < GROUP);
            parts.insert(at, (GROUP, Part::stated(groups)));
        }
        (parts, order, count)
    }
}

fn keyable(kind: &str, name: &str) -> Done<()> {
    if name.is_empty() || name.contains(['/', '#']) {
        return error(format!("{kind} name {name:?} is empty or has / or #"));
    }
    Ok(())
}

/// By what each predicate is, so the order of declarations changes no bytes.
fn predicate_ranks(predicates: &[Predicate]) -> Done<Vec<u32>> {
    let identities = predicates
        .iter()
        .map(crate::facts::codec::identity)
        .collect::<Done<Vec<String>>>()?;
    let mut sorted: Vec<usize> = (0..predicates.len()).collect();
    sorted.sort_by(|&x, &y| {
        compare_code_units(&predicates[x].name, &predicates[y].name)
            .then_with(|| compare_code_units(&identities[x], &identities[y]))
    });
    let mut ranks = vec![0; predicates.len()];
    for (rank, &predicate) in sorted.iter().enumerate() {
        ranks[predicate] = rank as u32;
    }
    Ok(ranks)
}

fn renumber_workspaces(columns: &[Sort], rows: &mut [u32], order: &[Option<u32>]) {
    for row in rows.chunks_exact_mut(columns.len()) {
        for (number, sort) in row.iter_mut().zip(columns) {
            let Some(workspace) = workspace_of(sort, *number) else {
                continue;
            };
            let renumbered = order[workspace as usize].expect("a workspace a fact names");
            *number = match sort {
                Sort::Union(union) => {
                    let joined = union
                        .join(&Sort::Workspace, u128::from(renumbered))
                        .expect("a sort of the union");
                    u32::try_from(joined).expect("a renumbered term no larger than as stated")
                }
                _ => renumbered,
            };
        }
    }
}

fn workspace_of(sort: &Sort, number: u32) -> Option<u32> {
    match sort {
        Sort::Workspace => Some(number),
        Sort::Union(union) => match union.split(u128::from(number)) {
            (Sort::Workspace, number) => Some(number as u32),
            _ => None,
        },
        _ => None,
    }
}

/// §6: workspaces by the facts that name them, predicate by predicate; one no fact names takes no number.
fn workspace_order(
    count: u32,
    predicates: &[Predicate],
    ranks: &[u32],
    facts: &[(PredicateId, Vec<u32>)],
) -> (Vec<Option<u32>>, u32) {
    let mut arena: Vec<u32> = Vec::new();
    let mut entries: Vec<(u32, u32, u32)> = Vec::new();
    for (predicate, rows) in facts {
        let columns = &predicates[*predicate as usize].columns;
        if !columns
            .iter()
            .any(|sort| matches!(sort, Sort::Workspace | Sort::Union(_)))
        {
            continue;
        }
        for row in rows.chunks_exact(columns.len()) {
            let named = || {
                columns
                    .iter()
                    .zip(row)
                    .filter_map(|(sort, &number)| workspace_of(sort, number))
            };
            if named().next().is_none() {
                continue;
            }
            let start = arena.len() as u32;
            arena.push(ranks[*predicate as usize]);
            arena.extend(columns.iter().zip(row).map(|(sort, &number)| {
                match workspace_of(sort, number) {
                    Some(_) => u32::MAX,
                    None => number,
                }
            }));
            let end = arena.len() as u32;
            for workspace in named() {
                entries.push((workspace, start, end));
            }
        }
    }
    let key = |&(_, start, end): &(u32, u32, u32)| &arena[start as usize..end as usize];
    entries.sort_unstable_by(|x, y| x.0.cmp(&y.0).then_with(|| key(x).cmp(key(y))));
    entries.dedup_by(|x, y| x.0 == y.0 && key(x) == key(y));
    let mut named = vec![0..0; count as usize];
    let mut at = 0;
    while at < entries.len() {
        let workspace = entries[at].0;
        let end = at + entries[at..].partition_point(|entry| entry.0 == workspace);
        named[workspace as usize] = at..end;
        at = end;
    }
    let keys = |workspace: u32| entries[named[workspace as usize].clone()].iter().map(key);
    let mut sorted: Vec<u32> = (0..count)
        .filter(|&workspace| !named[workspace as usize].is_empty())
        .collect();
    sorted.sort_by(|&x, &y| keys(x).cmp(keys(y)));
    let mut order = vec![None; count as usize];
    for (new, &old) in sorted.iter().enumerate() {
        order[old as usize] = Some(new as u32);
    }
    (order, sorted.len() as u32)
}

impl GraphBuilder<'_> {
    pub fn at(&self) -> u32 {
        self.at
    }

    pub fn workspace(&mut self) -> u32 {
        let staged = &mut self.builder.graphs[self.at as usize];
        staged.workspaces += 1;
        staged.workspaces - 1
    }

    /// Checks sorts and value types; a second value is a second fact.
    pub fn state(&mut self, predicate: PredicateId, terms: &[Term]) -> Done<()> {
        let workspaces = self.builder.graphs[self.at as usize].workspaces;
        let mut row = std::mem::take(&mut self.builder.row);
        row.clear();
        self.builder
            .row(predicate, Place::Graph, Some(workspaces), terms, &mut row)?;
        self.builder.graphs[self.at as usize]
            .facts
            .entry(predicate)
            .or_default()
            .push(&row);
        self.builder.row = row;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_rows_read_back_across_blocks() {
        for width in 1..4 {
            for count in [0, 1, BLOCK - 1, BLOCK, BLOCK + 1, 3 * BLOCK + 5] {
                let rows: Vec<u32> = (0..count * width)
                    .map(|at| (at as u32).wrapping_mul(2_654_435_761) % 1000)
                    .collect();
                let mut staging = Staging::default();
                rows.chunks_exact(width).for_each(|row| staging.push(row));
                let stated = staging.finish();
                assert_eq!(stated.rows(width), rows);
                let mut seen = vec![Vec::new(); width];
                stated.each(width, |column, number| seen[column].push(number));
                for (column, seen) in seen.iter_mut().enumerate() {
                    let mut expected: Vec<u32> =
                        rows.iter().skip(column).step_by(width).copied().collect();
                    expected.sort_unstable();
                    seen.sort_unstable();
                    assert_eq!(*seen, expected);
                }
            }
        }
    }
}
