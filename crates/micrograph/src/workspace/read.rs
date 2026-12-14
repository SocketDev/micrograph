use std::cmp::Ordering;
use std::ops::Range;

use rustc_hash::FxHashMap;

use crate::facts::predicates as built_in;
use crate::facts::{Column, Document, Graph, NodeId, Relation, Tuples, WordId, WorkspaceId};
use crate::work::{Done, Work, error};

/// The rows of a tuple prefix: tuples are sorted.
fn rows_within(tuples: Tuples<'_>, prefix: &[u32]) -> Range<usize> {
    let (mut from, mut to) = (0, tuples.len());
    for (at, &key) in prefix.iter().enumerate() {
        let column = tuples.column(at);
        (from, to) = (
            column.partition_point(from..to, |value| value < key),
            column.partition_point(from..to, |value| value <= key),
        );
    }
    from..to
}

/// Numbers of one column over some rows, packed in the document or plain.
#[derive(Clone, Copy)]
pub(crate) enum Run<'a> {
    Packed(Column<'a>, usize, usize),
    Plain(&'a [u32]),
}

impl<'a> Run<'a> {
    fn of(tuples: Tuples<'a>, column: usize, rows: Range<usize>) -> Run<'a> {
        if rows.is_empty() {
            return Run::Plain(&[]);
        }
        Run::Packed(tuples.column(column), rows.start, rows.end)
    }

    pub fn len(self) -> usize {
        match self {
            Run::Packed(_, start, end) => end - start,
            Run::Plain(numbers) => numbers.len(),
        }
    }

    pub fn get(self, at: usize) -> u32 {
        match self {
            Run::Packed(column, start, _) => column.get(start + at),
            Run::Plain(numbers) => numbers[at],
        }
    }

    pub fn iter(self) -> RunIter<'a> {
        RunIter { run: self, at: 0 }
    }

    pub fn to_vec(self) -> Vec<u32> {
        self.iter().collect()
    }
}

impl<'a> IntoIterator for Run<'a> {
    type Item = u32;
    type IntoIter = RunIter<'a>;

    fn into_iter(self) -> RunIter<'a> {
        self.iter()
    }
}

pub(crate) struct RunIter<'a> {
    run: Run<'a>,
    at: usize,
}

impl Iterator for RunIter<'_> {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        (self.at < self.run.len()).then(|| {
            self.at += 1;
            self.run.get(self.at - 1)
        })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = self.run.len() - self.at;
        (left, Some(left))
    }
}

impl ExactSizeIterator for RunIter<'_> {}

pub(crate) const UNRESOLVED: u32 = 1;
pub(crate) const INCOMPLETE: u32 = 2;
pub(crate) const FLAGS: u32 = 2;

/// A document's identifying facts, read by node.
pub(crate) struct Defined<'d> {
    pub doc: &'d Document,
    package: Tuples<'d>,
    module: Tuples<'d>,
    depends_on: Tuples<'d>,
    // For a reader of every workspace, each dependency's `dependsOn` targets
    // and where they start, unpacked; empty for one that reads a few.
    children_at: Vec<u32>,
    children: Vec<NodeId>,
    name: Tuples<'d>,
    direct: Tuples<'d>,
    replaced: Tuples<'d>,
    unresolved: Tuples<'d>,
    incomplete: Tuples<'d>,
}

impl<'d> Defined<'d> {
    pub fn of(doc: &'d Document) -> Defined<'d> {
        let define = |predicate| doc.define(predicate).stated();
        Defined {
            doc,
            package: define(built_in::PACKAGE),
            module: define(built_in::MODULE),
            depends_on: define(built_in::DEPENDS_ON),
            children_at: Vec::new(),
            children: Vec::new(),
            name: define(built_in::NAME),
            direct: define(built_in::DIRECT),
            replaced: define(built_in::REPLACED),
            unresolved: define(built_in::UNRESOLVED),
            incomplete: define(built_in::INCOMPLETE),
        }
    }

    pub fn indexed(doc: &'d Document) -> Defined<'d> {
        let mut defined = Defined::of(doc);
        let edges = defined.depends_on;
        let mut children_at = vec![0u32; doc.dependencies() as usize + 1];
        let mut children = Vec::with_capacity(edges.len());
        if !edges.is_empty() {
            for parent in edges.column(0).iter() {
                children_at[parent as usize + 1] += 1;
            }
            children.extend(edges.column(1).iter());
        }
        for at in 1..children_at.len() {
            children_at[at] += children_at[at - 1];
        }
        defined.children_at = children_at;
        defined.children = children;
        defined
    }

    pub fn is_group(&self, node: NodeId) -> bool {
        node >= self.doc.dependencies()
    }

    pub fn children(&self, dependency: NodeId) -> Run<'_> {
        let at = dependency as usize;
        match self.children_at.get(at..at + 2) {
            Some(&[from, to]) => Run::Plain(&self.children[from as usize..to as usize]),
            _ => Run::of(
                self.depends_on,
                1,
                rows_within(self.depends_on, &[dependency]),
            ),
        }
    }

    pub fn packages(&self, dependency: NodeId) -> Run<'d> {
        Run::of(self.package, 1, rows_within(self.package, &[dependency]))
    }

    pub fn modules(&self, dependency: NodeId) -> Run<'d> {
        Run::of(self.module, 1, rows_within(self.module, &[dependency]))
    }

    pub fn names(&self, group: NodeId) -> Run<'d> {
        Run::of(self.name, 1, rows_within(self.name, &[group]))
    }

    pub fn direct(&self, group: NodeId) -> Run<'d> {
        Run::of(self.direct, 1, rows_within(self.direct, &[group]))
    }

    /// Its `replaced` facts' froms and tos, sorted by from.
    pub fn replaced(&self, group: NodeId) -> (Run<'d>, Run<'d>) {
        let rows = rows_within(self.replaced, &[group]);
        (
            Run::of(self.replaced, 1, rows.clone()),
            Run::of(self.replaced, 2, rows),
        )
    }

    pub fn flags(&self, node: NodeId) -> u32 {
        let has = |tuples: Tuples<'_>| !rows_within(tuples, &[node]).is_empty();
        (if has(self.unresolved) { UNRESOLVED } else { 0 })
            | (if has(self.incomplete) { INCOMPLETE } else { 0 })
    }
}

pub(crate) type Expand<'e> = dyn FnMut(Relation<'_>, &mut Fact<'_>) + 'e;

pub(crate) type Fact<'f> = dyn FnMut(&[u32]) + 'f;

/// Expands the relations of every graph of `doc`, its reach indexed once.
pub(crate) fn expanding(doc: &Document) -> impl FnMut(Relation<'_>, &mut Fact<'_>) {
    let mut expander = doc.expander();
    move |relation, fact| expander.each_fact(relation, fact)
}

/// A graph relation's facts, covered ones expanded, sorted by tuple.
#[derive(Default)]
pub(crate) struct Expanded {
    columns: Vec<Vec<u32>>,
}

impl Expanded {
    fn of(expand: &mut Expand<'_>, relation: Option<Relation<'_>>) -> Expanded {
        let Some(relation) = relation else {
            return Expanded::default();
        };
        let stated = relation.stated();
        let width = stated.width();
        if relation.covered().is_none() {
            return Expanded {
                columns: (0..width).map(|at| stated.column(at).to_vec()).collect(),
            };
        }
        let mut rows: Vec<Vec<u32>> = Vec::with_capacity(relation.len());
        expand(relation, &mut |tuple| rows.push(tuple.to_vec()));
        rows.sort_unstable();
        rows.dedup();
        Expanded {
            columns: (0..width)
                .map(|column| rows.iter().map(|row| row[column]).collect())
                .collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.columns.first().map_or(0, Vec::len)
    }

    fn within(&self, prefix: &[u32]) -> Range<usize> {
        let (mut from, mut to) = (0, self.len());
        for (at, &key) in prefix.iter().enumerate() {
            let column = &self.columns[at][from..to];
            let first = column.partition_point(|&value| value < key);
            let past = column.partition_point(|&value| value <= key);
            (from, to) = (from + first, from + past);
        }
        from..to
    }

    fn column_within(&self, prefix: &[u32]) -> &[u32] {
        match self.columns.get(prefix.len()) {
            Some(column) => &column[self.within(prefix)],
            None => &[],
        }
    }
}

/// One graph's stated facts of the spec's predicates, covered ones expanded.
pub(crate) struct GraphFacts {
    pub workspaces: u32,
    member: Expanded,
    root: Expanded,
    member_package: Expanded,
    group: Expanded,
    unreached: Expanded,
    declared_at: Expanded,
    written_at: Expanded,
    defined_at: Expanded,
}

impl GraphFacts {
    pub fn of(expand: &mut Expand<'_>, graph: Graph<'_>) -> GraphFacts {
        let mut read = |predicate| Expanded::of(expand, graph.relation(predicate));
        GraphFacts {
            workspaces: graph.workspaces(),
            member: read(built_in::MEMBER),
            root: read(built_in::ROOT),
            member_package: read(built_in::MEMBER_PACKAGE),
            group: read(built_in::GROUP),
            unreached: read(built_in::UNREACHED),
            declared_at: read(built_in::DECLARED_AT),
            written_at: read(built_in::WRITTEN_AT),
            defined_at: read(built_in::DEFINED_AT),
        }
    }

    pub fn workspace(&self, workspace: WorkspaceId) -> WorkspaceFacts<'_> {
        WorkspaceFacts {
            workspace,
            graph: self,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct WorkspaceFacts<'g> {
    pub workspace: WorkspaceId,
    graph: &'g GraphFacts,
}

impl<'g> WorkspaceFacts<'g> {
    /// The keys facts of the workspace name as members, in word order.
    pub fn keys(&self, with_groups_only: bool) -> Vec<WordId> {
        let graph = self.graph;
        let mut keys: Vec<WordId> = Vec::new();
        let relations: &[&Expanded] = if with_groups_only {
            &[&graph.group, &graph.declared_at]
        } else {
            &[
                &graph.member,
                &graph.root,
                &graph.member_package,
                &graph.group,
                &graph.declared_at,
                &graph.written_at,
                &graph.defined_at,
            ]
        };
        for relation in relations {
            keys.extend_from_slice(relation.column_within(&[self.workspace]));
        }
        keys.sort_unstable();
        keys.dedup();
        keys
    }

    /// Sorted, with no repeats.
    pub fn groups(&self, key: WordId) -> &'g [NodeId] {
        self.graph.group.column_within(&[self.workspace, key])
    }

    pub fn packages(&self, key: WordId) -> &'g [WordId] {
        self.graph
            .member_package
            .column_within(&[self.workspace, key])
    }

    pub fn unreached(&self) -> &'g [NodeId] {
        self.graph.unreached.column_within(&[self.workspace])
    }

    /// Sorted; a dependency declared at two locations is listed twice.
    pub fn declared(&self, key: WordId) -> &'g [NodeId] {
        self.graph.declared_at.column_within(&[self.workspace, key])
    }

    /// The `writtenAt` facts of a member: dependencies and location values.
    pub fn written_at(&self, key: WordId) -> (&'g [NodeId], &'g [u32]) {
        let relation = &self.graph.written_at;
        if relation.len() == 0 {
            return (&[], &[]);
        }
        let rows = relation.within(&[self.workspace, key]);
        (
            &relation.columns[2][rows.clone()],
            &relation.columns[3][rows],
        )
    }

    pub fn defined_at(&self, key: WordId) -> &'g [u32] {
        self.graph.defined_at.column_within(&[self.workspace, key])
    }
}

/// Every dependency's reading content: its label, the set of its `package`
/// and `module` words in §5's tie order, shifted past its flags.
pub(crate) struct Labels {
    pub contents: Vec<i32>,
    /// Each label's first dependency, for its words.
    pub firsts: Vec<NodeId>,
    /// The identity: labels are numbered in rank order.
    pub ranks: Vec<u32>,
}

impl Labels {
    pub fn of(defined: &Defined<'_>, work: &mut Work) -> Done<Labels> {
        let count = defined.doc.dependencies();
        work.steps(count as usize)?;
        // Most dependencies have one word: they sort by it alone.
        let mut first = vec![0u64; count as usize];
        let mut many = vec![false; count as usize];
        for (kind, tuples) in [(1u64, defined.module), (0, defined.package)] {
            if tuples.is_empty() {
                continue;
            }
            let words = tuples.column(1).to_vec();
            let nodes = tuples.column(0).to_vec();
            for at in (0..tuples.len()).rev() {
                let dependency = nodes[at] as usize;
                if first[dependency] != 0 {
                    many[dependency] = true;
                }
                first[dependency] = (kind << 32 | words[at] as u64) + 1;
            }
        }
        let words = |dependency: NodeId| {
            let packages = defined.packages(dependency).iter().map(|word| (0u8, word));
            packages.chain(defined.modules(dependency).iter().map(|word| (1u8, word)))
        };
        let compare = |&a: &NodeId, &b: &NodeId| {
            let (x, y) = (a as usize, b as usize);
            first[x]
                .cmp(&first[y])
                .then(many[x].cmp(&many[y]))
                .then_with(|| {
                    if many[x] && many[y] {
                        words(a).cmp(words(b))
                    } else {
                        Ordering::Equal
                    }
                })
        };
        let mut order: Vec<NodeId> = (0..count).collect();
        order.sort_unstable_by(compare);
        let mut labels = vec![0u32; count as usize];
        let mut firsts: Vec<NodeId> = Vec::new();
        for (at, &dependency) in order.iter().enumerate() {
            if at == 0 || compare(&order[at - 1], &dependency) != Ordering::Equal {
                firsts.push(dependency);
            }
            labels[dependency as usize] = firsts.len() as u32 - 1;
        }
        if firsts.len() as u64 >= 1 << (31 - FLAGS) {
            return error(format!(
                "{} labels are more than a content holds",
                firsts.len()
            ));
        }
        let contents = (0..count)
            .map(|dependency| {
                ((labels[dependency as usize] << FLAGS) | defined.flags(dependency)) as i32
            })
            .collect();
        Ok(Labels {
            contents,
            ranks: (0..firsts.len() as u32).collect(),
            firsts,
        })
    }

    pub fn content(&self, dependency: NodeId) -> i32 {
        self.contents[dependency as usize]
    }
}

/// A group's replacements, `from` to each of its `to`s, interned by group
/// so groups with one set of replacements share their readings.
#[derive(Default)]
pub(crate) struct Contexts {
    ids: FxHashMap<Vec<(NodeId, NodeId)>, usize>,
    pub maps: Vec<FxHashMap<NodeId, Vec<NodeId>>>,
}

impl Contexts {
    pub fn new() -> Contexts {
        let mut contexts = Contexts::default();
        contexts.ids.insert(Vec::new(), 0);
        contexts.maps.push(FxHashMap::default());
        contexts
    }

    pub fn of(&mut self, defined: &Defined<'_>, group: NodeId) -> usize {
        let (froms, tos) = defined.replaced(group);
        let pairs: Vec<(NodeId, NodeId)> = froms.iter().zip(tos.iter()).collect();
        if let Some(&id) = self.ids.get(&pairs) {
            return id;
        }
        let mut map: FxHashMap<NodeId, Vec<NodeId>> = FxHashMap::default();
        for &(from, to) in &pairs {
            map.entry(from).or_default().push(to);
        }
        self.maps.push(map);
        self.ids.insert(pairs, self.maps.len() - 1);
        self.maps.len() - 1
    }

    /// Where an edge to `child` goes in `context`: each `to` of a replaced
    /// `from`, in one step.
    pub fn read(&self, context: usize, child: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let tos = self.maps[context].get(&child);
        let kept = tos.is_none().then_some(child);
        tos.into_iter().flatten().copied().chain(kept)
    }
}
