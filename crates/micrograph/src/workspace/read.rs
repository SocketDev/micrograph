use std::cmp::Ordering;
use std::ops::Range;

use rustc_hash::FxHashMap;

use crate::facts::predicates as built_in;
use crate::facts::{Document, Graph, NodeId, Relation, WordId, WorkspaceId};
use crate::work::{Done, Work, error};

/// The facts of a tuple prefix: relations are sorted by tuple.
pub(crate) fn within(relation: Relation<'_>, prefix: &[u32]) -> Range<usize> {
    let (mut from, mut to) = (0, relation.len());
    for (at, &key) in prefix.iter().enumerate() {
        let column = &relation.column(at)[from..to];
        let first = column.partition_point(|&value| value < key);
        let past = column.partition_point(|&value| value <= key);
        (from, to) = (from + first, from + past);
    }
    from..to
}

fn column_within<'d>(relation: Option<Relation<'d>>, prefix: &[u32]) -> &'d [u32] {
    match relation {
        Some(relation) => &relation.column(prefix.len())[within(relation, prefix)],
        None => &[],
    }
}

pub(crate) const UNRESOLVED: u32 = 1;
pub(crate) const INCOMPLETE: u32 = 2;
pub(crate) const FLAGS: u32 = 2;

/// A document's identifying facts, read by node.
pub(crate) struct Defined<'d> {
    pub doc: &'d Document,
    package: Relation<'d>,
    module: Relation<'d>,
    depends_on: Relation<'d>,
    // Where each dependency's `dependsOn` facts start, for a reader of every
    // workspace; empty for one that reads a few.
    children_at: Vec<u32>,
    name: Relation<'d>,
    direct: Relation<'d>,
    replaced: Relation<'d>,
    unresolved: Relation<'d>,
    incomplete: Relation<'d>,
}

impl<'d> Defined<'d> {
    pub fn of(doc: &'d Document) -> Defined<'d> {
        Defined {
            doc,
            package: doc.define(built_in::PACKAGE),
            module: doc.define(built_in::MODULE),
            depends_on: doc.define(built_in::DEPENDS_ON),
            children_at: Vec::new(),
            name: doc.define(built_in::NAME),
            direct: doc.define(built_in::DIRECT),
            replaced: doc.define(built_in::REPLACED),
            unresolved: doc.define(built_in::UNRESOLVED),
            incomplete: doc.define(built_in::INCOMPLETE),
        }
    }

    pub fn indexed(doc: &'d Document) -> Defined<'d> {
        let mut defined = Defined::of(doc);
        let parents = defined.depends_on.column(0);
        let mut at = 0;
        for dependency in 0..=doc.dependencies() {
            while parents.get(at).is_some_and(|&parent| parent < dependency) {
                at += 1;
            }
            defined.children_at.push(at as u32);
        }
        defined
    }

    pub fn is_group(&self, node: NodeId) -> bool {
        node >= self.doc.dependencies()
    }

    pub fn children(&self, dependency: NodeId) -> &'d [NodeId] {
        let at = dependency as usize;
        let range = match self.children_at.get(at..at + 2) {
            Some(&[from, to]) => from as usize..to as usize,
            _ => within(self.depends_on, &[dependency]),
        };
        &self.depends_on.column(1)[range]
    }

    pub fn packages(&self, dependency: NodeId) -> &'d [WordId] {
        &self.package.column(1)[within(self.package, &[dependency])]
    }

    pub fn modules(&self, dependency: NodeId) -> &'d [WordId] {
        &self.module.column(1)[within(self.module, &[dependency])]
    }

    pub fn names(&self, group: NodeId) -> &'d [WordId] {
        &self.name.column(1)[within(self.name, &[group])]
    }

    pub fn direct(&self, group: NodeId) -> &'d [NodeId] {
        &self.direct.column(1)[within(self.direct, &[group])]
    }

    /// Its `replaced` facts' froms and tos, sorted by from.
    pub fn replaced(&self, group: NodeId) -> (&'d [NodeId], &'d [NodeId]) {
        let range = within(self.replaced, &[group]);
        (
            &self.replaced.column(1)[range.clone()],
            &self.replaced.column(2)[range],
        )
    }

    pub fn flags(&self, node: NodeId) -> u32 {
        let has = |relation: Relation<'_>| !within(relation, &[node]).is_empty();
        (if has(self.unresolved) { UNRESOLVED } else { 0 })
            | (if has(self.incomplete) { INCOMPLETE } else { 0 })
    }
}

/// One workspace's stated facts.
pub(crate) struct WorkspaceFacts<'d> {
    pub workspace: WorkspaceId,
    member: Option<Relation<'d>>,
    root: Option<Relation<'d>>,
    member_package: Option<Relation<'d>>,
    group: Option<Relation<'d>>,
    unreached: Option<Relation<'d>>,
    declared_at: Option<Relation<'d>>,
    written_at: Option<Relation<'d>>,
    defined_at: Option<Relation<'d>>,
}

impl<'d> WorkspaceFacts<'d> {
    pub fn of(graph: &'d Graph, workspace: WorkspaceId) -> WorkspaceFacts<'d> {
        WorkspaceFacts {
            workspace,
            member: graph.relation(built_in::MEMBER),
            root: graph.relation(built_in::ROOT),
            member_package: graph.relation(built_in::MEMBER_PACKAGE),
            group: graph.relation(built_in::GROUP),
            unreached: graph.relation(built_in::UNREACHED),
            declared_at: graph.relation(built_in::DECLARED_AT),
            written_at: graph.relation(built_in::WRITTEN_AT),
            defined_at: graph.relation(built_in::DEFINED_AT),
        }
    }

    /// The keys facts of the workspace name as members, in word order.
    pub fn keys(&self, with_groups_only: bool) -> Vec<WordId> {
        let workspace = self.workspace;
        let mut keys: Vec<WordId> = Vec::new();
        let relations: &[Option<Relation<'d>>] = if with_groups_only {
            &[self.group, self.declared_at]
        } else {
            &[
                self.member,
                self.root,
                self.member_package,
                self.group,
                self.declared_at,
                self.written_at,
                self.defined_at,
            ]
        };
        for relation in relations {
            keys.extend_from_slice(column_within(*relation, &[workspace]));
        }
        keys.sort_unstable();
        keys.dedup();
        keys
    }

    /// Sorted, with no repeats.
    pub fn groups(&self, key: WordId) -> &'d [NodeId] {
        column_within(self.group, &[self.workspace, key])
    }

    pub fn packages(&self, key: WordId) -> &'d [WordId] {
        column_within(self.member_package, &[self.workspace, key])
    }

    pub fn unreached(&self) -> &'d [NodeId] {
        column_within(self.unreached, &[self.workspace])
    }

    /// Sorted; a dependency declared at two locations is listed twice.
    pub fn declared(&self, key: WordId) -> &'d [NodeId] {
        column_within(self.declared_at, &[self.workspace, key])
    }

    /// The `writtenAt` facts of a member: dependencies and location values.
    pub fn written_at(&self, key: WordId) -> (&'d [NodeId], &'d [u32]) {
        match self.written_at {
            Some(relation) => {
                let range = within(relation, &[self.workspace, key]);
                (
                    &relation.column(2)[range.clone()],
                    &relation.column(3)[range],
                )
            }
            None => (&[], &[]),
        }
    }

    pub fn defined_at(&self, key: WordId) -> &'d [u32] {
        column_within(self.defined_at, &[self.workspace, key])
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
        for (kind, relation) in [(1u64, defined.module), (0, defined.package)] {
            let (nodes, words) = (relation.column(0), relation.column(1));
            for at in (0..relation.len()).rev() {
                let dependency = nodes[at] as usize;
                if first[dependency] != 0 {
                    many[dependency] = true;
                }
                first[dependency] = (kind << 32 | words[at] as u64) + 1;
            }
        }
        let words = |dependency: NodeId| {
            let packages = defined.packages(dependency).iter().map(|&word| (0u8, word));
            packages.chain(defined.modules(dependency).iter().map(|&word| (1u8, word)))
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
        let pairs: Vec<(NodeId, NodeId)> = froms.iter().copied().zip(tos.iter().copied()).collect();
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
    pub fn read<'c>(&'c self, context: usize, child: &'c NodeId) -> &'c [NodeId] {
        match self.maps[context].get(child) {
            Some(tos) => tos,
            None => std::slice::from_ref(child),
        }
    }
}
