use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::predicates as built_in;
use crate::facts::{
    BNode, BWord, Builder, Document, NodeId, Place, Predicate, PredicateId, Relation, Sort, Term,
    WordId, WorkspaceId,
};
use crate::lockfile::encoding::{Encoding, Workspace};
use crate::work::{Done, Work, error};
use crate::workspace::read::{
    Contexts, Defined, Expand, FLAGS, GraphFacts, INCOMPLETE, Labels, UNRESOLVED, WorkspaceFacts,
    expanding,
};
use crate::workspace::trees::{MemberTrees, listed};

/// A document with dependencies cut out of one workspace.
pub struct Cut {
    pub document: Document,
    /// Facts of declared predicates not written: they name a node the cut
    /// removed, or one it left with no counterpart.
    pub dropped: usize,
    /// Of those, facts naming a node with two counterparts or more.
    pub ambiguous: usize,
}

/// Cuts `dependencies` out of `workspace` of `graph` (§6): an edge of a
/// group's `direct`, a `dependsOn` or an `unreached` is left out where it
/// reads as one of them after the group's replacements, and the workspace
/// is written again in lockfile form. Facts of declared predicates in the
/// workspace go to their nodes' counterparts.
pub fn cut(
    doc: &Document,
    graph: u32,
    workspace: WorkspaceId,
    dependencies: &[NodeId],
    work: &mut Work,
) -> Done<Cut> {
    if graph as usize >= doc.graphs().len() {
        return error(format!("The document has no graph {graph}"));
    }
    let found = doc.graph(graph as usize);
    if workspace >= found.workspaces() {
        return error(format!("Graph {graph} has no workspace {workspace}"));
    }
    let defined = Defined::of(doc, true, work)?;
    let labels = Labels::of(&defined, work)?;
    let without: FxHashSet<NodeId> = dependencies.iter().copied().collect();
    let graph_facts = GraphFacts::of(&mut expanding(doc), found);
    let facts = graph_facts.workspace(workspace);
    let encoded = Encoded::of(&defined, &labels, &facts, &without, work)?;
    let removed = removed(&defined, graph, &facts, work)?;
    let elsewhere = encoded.elsewhere(&removed, work)?;
    let mut rewrite = Rewrite {
        defined: &defined,
        graph,
        facts,
        encoded,
        removed,
        elsewhere,
        old_listed: (0, FxHashMap::default()),
        old_unread: None,
        dropped: 0,
        ambiguous: 0,
    };
    let document = rewrite.write(&labels, work)?;
    Ok(Cut {
        document,
        dropped: rewrite.dropped,
        ambiguous: rewrite.ambiguous,
    })
}

struct MemberGroup {
    group: NodeId,
    context: usize,
    encoded: usize,
    // The encoder's id of each position this group reaches, or -1.
    ids: Vec<i32>,
}

struct Member {
    key: WordId,
    positions: FxHashMap<(usize, NodeId), u32>,
    groups: Vec<MemberGroup>,
    // Positions no group reaches: declared ones.
    unread: FxHashMap<NodeId, Vec<u32>>,
}

// The cut workspace in lockfile form, and where its old readings went.
struct Encoded {
    members: Vec<Member>,
    // The workspace's unreached, read with no replacements.
    unread: FxHashMap<NodeId, u32>,
    encoding: Encoding,
}

impl Encoded {
    fn of(
        defined: &Defined<'_>,
        labels: &Labels,
        facts: &WorkspaceFacts<'_>,
        without: &FxHashSet<NodeId>,
        work: &mut Work,
    ) -> Done<Encoded> {
        let mut encoder = Workspace::new(FLAGS);
        let mut contexts = Contexts::new();
        let mut members = Vec::new();
        for key in facts.keys(true) {
            let mut trees = MemberTrees::new(defined, labels, Some(without));
            let mut groups = Vec::new();
            let mut directs: Vec<Vec<u32>> = Vec::new();
            for &group in facts.groups(key) {
                let context = contexts.of(defined, group);
                let direct = defined.direct(group);
                work.steps(direct.len() + 1)?;
                let kept = direct
                    .iter()
                    .filter(|dependency| !without.contains(dependency));
                directs.push(
                    kept.map(|dependency| trees.position(context, dependency))
                        .collect(),
                );
                trees.read(&contexts, work)?;
                groups.push((group, context));
            }
            let mut declared: Vec<u32> = Vec::new();
            let mut last = None;
            for &dependency in facts.declared(key) {
                if last == Some(dependency) || !trees.kept(dependency) {
                    continue;
                }
                last = Some(dependency);
                let context = groups
                    .iter()
                    .map(|&(_, context)| context)
                    .find(|&context| trees.at(context, dependency).is_some());
                declared.push(trees.position(context.unwrap_or(0), dependency));
            }
            let graph = trees.graph(&contexts, work)?;
            let asked: Vec<u32> = (0..trees.len() as u32).collect();
            let added = encoder.add_member(&graph, &directs, &declared, &asked);
            let mut unread: FxHashMap<NodeId, Vec<u32>> = FxHashMap::default();
            for &(position, id) in &added.unread {
                unread
                    .entry(trees.dependencies[position as usize])
                    .or_default()
                    .push(id);
            }
            members.push(Member {
                key,
                positions: trees.positions(),
                groups: groups
                    .into_iter()
                    .zip(added.groups)
                    .zip(added.uses)
                    .map(|(((group, context), encoded), ids)| MemberGroup {
                        group,
                        context,
                        encoded: encoded as usize,
                        ids,
                    })
                    .collect(),
                unread,
            });
        }
        let mut trees = MemberTrees::new(defined, labels, Some(without));
        for &dependency in facts.unreached() {
            if trees.kept(dependency) {
                trees.position(0, dependency);
            }
        }
        let graph = trees.graph(&contexts, work)?;
        let added = encoder.add_member(&graph, &[], &[], &[]);
        let unread = added
            .unread
            .iter()
            .map(|&(position, id)| (trees.dependencies[position as usize], id))
            .collect();
        Ok(Encoded {
            members,
            unread,
            encoding: encoder.finish(&labels.ranks),
        })
    }

    fn dependency(&self, id: u32) -> u32 {
        self.encoding.dependency_of[id as usize] as u32
    }

    fn member(&self, key: WordId) -> Option<usize> {
        self.members
            .binary_search_by_key(&key, |member| member.key)
            .ok()
    }

    // The new dependencies an old one's readings in a member went to, its
    // groups' or one group's, and the workspace's unreached.
    fn counterparts(&self, member: usize, group: Option<usize>, old: NodeId) -> Vec<u32> {
        let member = &self.members[member];
        let groups = match group {
            Some(group) => &member.groups[group..group + 1],
            None => &member.groups[..],
        };
        let mut found: Vec<u32> = groups
            .iter()
            .filter_map(|read| {
                let &position = member.positions.get(&(read.context, old))?;
                u32::try_from(read.ids[position as usize]).ok()
            })
            .collect();
        if group.is_none() {
            found.extend(member.unread.get(&old).into_iter().flatten());
            found.extend(self.unread.get(&old));
        }
        self.dependencies(found)
    }

    fn dependencies(&self, mut ids: Vec<u32>) -> Vec<u32> {
        for id in &mut ids {
            *id = self.dependency(*id);
        }
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    // Each removed node's counterparts in every member: new groups by
    // (member, group) and new dependencies.
    fn elsewhere(&self, removed: &[bool], work: &mut Work) -> Done<Elsewhere> {
        let mut found = Elsewhere::default();
        for (member_at, member) in self.members.iter().enumerate() {
            let mut in_context: FxHashMap<usize, Vec<&MemberGroup>> = FxHashMap::default();
            for (at, read) in member.groups.iter().enumerate() {
                if removed[read.group as usize] {
                    found
                        .groups
                        .entry(read.group)
                        .or_default()
                        .push((member_at, at));
                }
                in_context.entry(read.context).or_default().push(read);
            }
            work.steps(member.positions.len() + member.unread.len())?;
            for (&(context, old), &position) in &member.positions {
                if !removed[old as usize] {
                    continue;
                }
                let ids = in_context
                    .get(&context)
                    .into_iter()
                    .flatten()
                    .filter_map(|read| u32::try_from(read.ids[position as usize]).ok());
                found.dependencies.entry(old).or_default().extend(ids);
            }
            for (&old, ids) in &member.unread {
                if removed[old as usize] {
                    found.dependencies.entry(old).or_default().extend(ids);
                }
            }
        }
        for (&old, &id) in &self.unread {
            if removed[old as usize] {
                found.dependencies.entry(old).or_default().push(id);
            }
        }
        for ids in found.dependencies.values_mut() {
            *ids = self.dependencies(std::mem::take(ids));
        }
        Ok(found)
    }
}

#[derive(Default)]
struct Elsewhere {
    groups: FxHashMap<NodeId, Vec<(usize, usize)>>,
    dependencies: FxHashMap<NodeId, Vec<u32>>,
}

fn mark_reach(
    defined: &Defined<'_>,
    marks: &mut [bool],
    mut pending: Vec<NodeId>,
    work: &mut Work,
) -> Done<()> {
    while let Some(node) = pending.pop() {
        if std::mem::replace(&mut marks[node as usize], true) {
            continue;
        }
        if defined.is_group(node) {
            let direct = defined.direct(node);
            let (froms, tos) = defined.replaced(node);
            work.steps(direct.len() + froms.len() + 1)?;
            pending.extend(direct.iter().chain(froms).chain(tos));
        } else {
            let children = defined.children(node);
            work.steps(children.len() + 1)?;
            pending.extend(children);
        }
    }
    Ok(())
}

// The old nodes only the cut workspace reached: what no other workspace's
// groups and unreached reach, nor any node it does not reach.
fn removed(
    defined: &Defined<'_>,
    graph: u32,
    facts: &WorkspaceFacts<'_>,
    work: &mut Work,
) -> Done<Vec<bool>> {
    let doc = defined.doc;
    let nodes = (doc.dependencies() + doc.groups()) as usize;
    let mut cut_reach = vec![false; nodes];
    let mut roots: Vec<NodeId> = facts.unreached().to_vec();
    for key in facts.keys(true) {
        roots.extend_from_slice(facts.groups(key));
    }
    mark_reach(defined, &mut cut_reach, roots, work)?;
    let mut rest: Vec<NodeId> = (0..nodes as NodeId)
        .filter(|&node| !cut_reach[node as usize])
        .collect();
    for (at, other) in doc.graphs().enumerate() {
        for (predicate, column) in [(built_in::GROUP, 2), (built_in::UNREACHED, 1)] {
            let Some(relation) = other.relation(predicate) else {
                continue;
            };
            let stated = relation.stated();
            let nodes = stated.column(column).iter();
            rest.extend(
                stated
                    .column(0)
                    .iter()
                    .zip(nodes)
                    .filter(|&(space, _)| at as u32 != graph || space != facts.workspace)
                    .map(|(_, node)| node),
            );
        }
    }
    let mut rest_reach = vec![false; nodes];
    mark_reach(defined, &mut rest_reach, rest, work)?;
    Ok(cut_reach
        .iter()
        .zip(&rest_reach)
        .map(|(&cut, &rest)| cut && !rest)
        .collect())
}

// Width at least one: `chunks_exact` panics on zero.
fn expanded(expand: &mut Expand<'_>, relation: Relation<'_>, rows: &mut Vec<u32>) -> usize {
    rows.clear();
    expand(relation, &mut |tuple| rows.extend_from_slice(tuple));
    relation.stated().width().max(1)
}

// A declared predicate's term columns, matched against §8's context shapes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    MemberDependency,
    Use,
    Other,
}

fn shape_of(predicate: &Predicate) -> Shape {
    let terms: Vec<&Sort> = predicate
        .columns
        .iter()
        .take_while(|sort| !matches!(sort, Sort::Value(_)))
        .collect();
    match terms.as_slice() {
        [Sort::Workspace, Sort::Word, Sort::Dependency] => Shape::MemberDependency,
        [Sort::Workspace, Sort::Word, Sort::Group, Sort::Dependency] => Shape::Use,
        _ => Shape::Other,
    }
}

fn is_node(sort: &Sort) -> bool {
    matches!(sort, Sort::Dependency | Sort::Group)
}

// A term in its own sort; a group by its node id.
fn own<'s>(doc: &Document, sort: &'s Sort, number: u32) -> (&'s Sort, u32) {
    match (sort, sort.split(number)) {
        (Sort::Union(_), (Sort::Group, group)) => (&Sort::Group, doc.dependencies() + group),
        (_, split) => split,
    }
}

// A node of a fact as written again.
#[derive(Clone, Copy)]
enum NewNode {
    Old(NodeId),
    Dependency(u32),
    Group(usize, usize),
}

enum Decided {
    Keep(Vec<NewNode>),
    Drop { ambiguous: bool },
}

struct Rewrite<'a, 'd> {
    defined: &'a Defined<'d>,
    graph: u32,
    facts: WorkspaceFacts<'d>,
    encoded: Encoded,
    removed: Vec<bool>,
    elsewhere: Elsewhere,
    // What one member, per group (none for all its groups), read before the
    // cut: facts come sorted by member, so one member's are held at a time.
    old_listed: (WordId, FxHashMap<Option<NodeId>, FxHashSet<NodeId>>),
    old_unread: Option<FxHashSet<NodeId>>,
    dropped: usize,
    ambiguous: usize,
}

struct Terms {
    words: Vec<Option<BWord>>,
    old: Vec<Option<BNode>>,
    dependencies: Vec<BNode>,
    // Per member, per group.
    groups: Vec<Vec<BNode>>,
}

impl Terms {
    fn word(&mut self, builder: &mut Builder, doc: &Document, word: WordId) -> Done<BWord> {
        if let Some(made) = self.words[word as usize] {
            return Ok(made);
        }
        let made = builder.word(doc.words().get(word))?;
        self.words[word as usize] = Some(made);
        Ok(made)
    }

    fn old(&mut self, builder: &mut Builder, defined: &Defined<'_>, node: NodeId) -> Done<BNode> {
        if let Some(made) = self.old[node as usize] {
            return Ok(made);
        }
        let made = if defined.is_group(node) {
            builder.group()?
        } else {
            builder.dependency()?
        };
        self.old[node as usize] = Some(made);
        Ok(made)
    }

    fn node(&self, node: NewNode) -> BNode {
        match node {
            NewNode::Old(old) => self.old[old as usize].expect("made before stating"),
            NewNode::Dependency(at) => self.dependencies[at as usize],
            NewNode::Group(member, group) => self.groups[member][group],
        }
    }
}

impl<'d> Rewrite<'_, 'd> {
    fn in_cut(&self, graph: usize, workspace: u32) -> bool {
        graph as u32 == self.graph && workspace == self.facts.workspace
    }

    fn was_listed(
        &mut self,
        key: WordId,
        group: Option<NodeId>,
        old: NodeId,
        work: &mut Work,
    ) -> Done<bool> {
        if group.is_none() {
            if self.old_unread.is_none() {
                let unreached = self.facts.unreached();
                let found = listed(self.defined, &mut Contexts::new(), &[], unreached, work)?;
                self.old_unread = Some(found);
            }
            if self
                .old_unread
                .as_ref()
                .is_some_and(|unread| unread.contains(&old))
            {
                return Ok(true);
            }
        }
        if self.old_listed.0 != key {
            self.old_listed = (key, FxHashMap::default());
        }
        if !self.old_listed.1.contains_key(&group) {
            let groups: Vec<NodeId> = match group {
                Some(group) => vec![group],
                None => self.facts.groups(key).to_vec(),
            };
            let found = listed(self.defined, &mut Contexts::new(), &groups, &[], work)?;
            self.old_listed.1.insert(group, found);
        }
        Ok(self.old_listed.1[&group].contains(&old))
    }

    // A node outside the cut workspace's context: itself while it lives,
    // else its one counterpart.
    fn outside(&self, node: NodeId) -> Result<NewNode, Decided> {
        if !self.removed[node as usize] {
            return Ok(NewNode::Old(node));
        }
        let found = if self.defined.is_group(node) {
            match self.elsewhere.groups.get(&node).map(Vec::as_slice) {
                Some(&[(member, at)]) => return Ok(NewNode::Group(member, at)),
                found => found.map_or(0, <[_]>::len),
            }
        } else {
            match self.elsewhere.dependencies.get(&node).map(Vec::as_slice) {
                Some(&[new]) => return Ok(NewNode::Dependency(new)),
                found => found.map_or(0, <[_]>::len),
            }
        };
        Err(Decided::Drop {
            ambiguous: found > 1,
        })
    }

    fn decide(
        &mut self,
        predicate: &Predicate,
        shape: Shape,
        graph: usize,
        tuple: &[u32],
        work: &mut Work,
    ) -> Done<Decided> {
        let mut nodes = Vec::new();
        let in_context = shape != Shape::Other && self.in_cut(graph, tuple[0]);
        let member = if in_context {
            self.encoded.member(tuple[1])
        } else {
            None
        };
        let group_at = match (shape, member) {
            (Shape::Use, Some(member)) => self.encoded.members[member]
                .groups
                .binary_search_by_key(&tuple[2], |read| read.group)
                .ok(),
            _ => None,
        };
        for (column, sort) in predicate.columns.iter().enumerate() {
            let (sort, node) = own(self.defined.doc, sort, tuple[column]);
            if !is_node(sort) {
                continue;
            }
            let resolved = if !in_context {
                self.outside(node)
            } else if let (Sort::Group, Some(member), Some(group)) = (sort, member, group_at) {
                Ok(NewNode::Group(member, group))
            } else if let (Sort::Dependency, Some(member_at)) = (sort, member) {
                let group = group_at.map(|at| self.encoded.members[member_at].groups[at].group);
                match self.encoded.counterparts(member_at, group_at, node)[..] {
                    [new] => Ok(NewNode::Dependency(new)),
                    [] if !self.was_listed(tuple[1], group, node, work)? => self.outside(node),
                    [] => Err(Decided::Drop { ambiguous: false }),
                    _ => Err(Decided::Drop { ambiguous: true }),
                }
            } else {
                self.outside(node)
            };
            match resolved {
                Ok(new) => nodes.push(new),
                Err(dropped) => return Ok(dropped),
            }
        }
        Ok(Decided::Keep(nodes))
    }

    fn write(&mut self, labels: &Labels, work: &mut Work) -> Done<Document> {
        let doc = self.defined.doc;
        let defined = self.defined;
        let mut builder = Builder::new(work);
        let predicates: Vec<PredicateId> = (0..doc.predicates().len() as PredicateId)
            .map(|predicate| builder.declare_from(doc, predicate))
            .collect::<Done<_>>()?;
        let mut terms = Terms {
            words: vec![None; doc.words().len()],
            old: vec![None; (doc.dependencies() + doc.groups()) as usize],
            dependencies: Vec::new(),
            groups: Vec::new(),
        };
        self.define_kept(&mut builder, &predicates, &mut terms, work)?;
        self.define_new(&mut builder, &predicates, labels, &mut terms, work)?;
        for member in &self.encoded.members {
            terms.word(&mut builder, doc, member.key)?;
        }
        let shapes: Vec<Shape> = doc.predicates().iter().map(shape_of).collect();
        let mut expand = expanding(doc);
        let mut rows = Vec::new();
        // Every word and node a graph fact names is made before any graph is,
        // so each fact is decided twice rather than held.
        for (graph_at, graph) in doc.graphs().enumerate() {
            for (predicate, relation) in graph.relations() {
                let declared = &doc.predicates()[predicate as usize];
                let replaced = self.replaced(predicate, graph_at);
                let width = expanded(&mut expand, relation, &mut rows);
                for tuple in rows.chunks_exact(width) {
                    if replaced && tuple[0] == self.facts.workspace {
                        continue;
                    }
                    work.one()?;
                    let nodes = match self.decide(
                        declared,
                        shapes[predicate as usize],
                        graph_at,
                        tuple,
                        work,
                    )? {
                        Decided::Keep(nodes) => nodes,
                        Decided::Drop { ambiguous } => {
                            self.dropped += 1;
                            self.ambiguous += usize::from(ambiguous);
                            continue;
                        }
                    };
                    for (column, sort) in declared.columns.iter().enumerate() {
                        if let (Sort::Word, word) = own(doc, sort, tuple[column]) {
                            terms.word(&mut builder, doc, word)?;
                        }
                    }
                    for node in nodes {
                        if let NewNode::Old(old) = node {
                            terms.old(&mut builder, defined, old)?;
                        }
                    }
                }
            }
        }
        for (graph_at, graph) in doc.graphs().enumerate() {
            let mut stating = builder.graph();
            for _ in 0..graph.workspaces() {
                stating.workspace();
            }
            for (predicate, relation) in graph.relations() {
                let declared = &doc.predicates()[predicate as usize];
                let replaced = self.replaced(predicate, graph_at);
                let width = expanded(&mut expand, relation, &mut rows);
                for tuple in rows.chunks_exact(width) {
                    if replaced && tuple[0] == self.facts.workspace {
                        continue;
                    }
                    work.one()?;
                    let Decided::Keep(nodes) =
                        self.decide(declared, shapes[predicate as usize], graph_at, tuple, work)?
                    else {
                        continue;
                    };
                    let mut nodes = nodes.into_iter();
                    let stated: Vec<Term> = tuple
                        .iter()
                        .zip(declared.columns.iter())
                        .map(|(&term, sort)| match own(doc, sort, term) {
                            (Sort::Word, word) => {
                                Term::Word(terms.words[word as usize].expect("made"))
                            }
                            (Sort::Workspace, workspace) => Term::Workspace(workspace),
                            (Sort::Value(_), _) => Term::Stored(doc, term),
                            _ => Term::Node(terms.node(nodes.next().expect("one per node column"))),
                        })
                        .collect();
                    stating.state(predicates[predicate as usize], &stated)?;
                }
            }
            if graph_at as u32 != self.graph {
                continue;
            }
            let workspace = self.facts.workspace;
            for (member_at, member) in self.encoded.members.iter().enumerate() {
                let key = terms.words[member.key as usize].expect("a member's key is stated");
                for &group in &terms.groups[member_at] {
                    stating.state(
                        predicates[built_in::GROUP as usize],
                        &[
                            Term::Workspace(workspace),
                            Term::Word(key),
                            Term::Node(group),
                        ],
                    )?;
                }
            }
            for &dependency in &self.encoded.encoding.unreached {
                stating.state(
                    predicates[built_in::UNREACHED as usize],
                    &[
                        Term::Workspace(workspace),
                        Term::Node(terms.dependencies[dependency as usize]),
                    ],
                )?;
            }
        }
        builder.finish(work)
    }

    // The cut workspace's own `group` and `unreached` facts are written from
    // its encoding instead.
    fn replaced(&self, predicate: PredicateId, graph: usize) -> bool {
        graph as u32 == self.graph
            && (predicate == built_in::GROUP || predicate == built_in::UNREACHED)
    }

    fn define_kept(
        &self,
        builder: &mut Builder,
        predicates: &[PredicateId],
        terms: &mut Terms,
        work: &mut Work,
    ) -> Done<()> {
        let doc = self.defined.doc;
        for (predicate, declared) in doc.predicates().iter().enumerate() {
            if declared.place != Place::Define {
                continue;
            }
            let stated = doc.define(predicate as PredicateId).stated();
            'facts: for at in 0..stated.len() {
                work.one()?;
                let mut tuple = Vec::with_capacity(declared.columns.len());
                for (term, sort) in stated.tuple(at).zip(declared.columns.iter()) {
                    tuple.push(match own(doc, sort, term) {
                        (Sort::Word, word) => Term::Word(terms.word(builder, doc, word)?),
                        (Sort::Value(_), _) => Term::Stored(doc, term),
                        (Sort::Workspace, _) => return error("A defining fact names a workspace"),
                        (_, node) if self.removed[node as usize] => continue 'facts,
                        (_, node) => Term::Node(terms.old(builder, self.defined, node)?),
                    });
                }
                builder.define(predicates[predicate], &tuple)?;
            }
        }
        Ok(())
    }

    fn define_new(
        &self,
        builder: &mut Builder,
        predicates: &[PredicateId],
        labels: &Labels,
        terms: &mut Terms,
        work: &mut Work,
    ) -> Done<()> {
        let doc = self.defined.doc;
        let defined = self.defined;
        let new = |predicate: PredicateId| predicates[predicate as usize];
        let encoding = &self.encoded.encoding;
        for _ in 0..encoding.contents.len() {
            terms.dependencies.push(builder.dependency()?);
        }
        let flagged = |builder: &mut Builder, node: BNode, flags: u32| -> Done<()> {
            for (flag, predicate) in [
                (UNRESOLVED, new(built_in::UNRESOLVED)),
                (INCOMPLETE, new(built_in::INCOMPLETE)),
            ] {
                if flags & flag != 0 {
                    builder.define(predicate, &[Term::Node(node)])?;
                }
            }
            Ok(())
        };
        for (at, &content) in encoding.contents.iter().enumerate() {
            let node = terms.dependencies[at];
            let first = labels.firsts[(content as u32 >> FLAGS) as usize];
            work.steps(encoding.depends_on[at].len() + 1)?;
            for (predicate, words) in [
                (new(built_in::PACKAGE), defined.packages(first)),
                (new(built_in::MODULE), defined.modules(first)),
            ] {
                for word in words {
                    let word = terms.word(builder, doc, word)?;
                    builder.define(predicate, &[Term::Node(node), Term::Word(word)])?;
                }
            }
            flagged(builder, node, content as u32 & ((1 << FLAGS) - 1))?;
            for &child in &encoding.depends_on[at] {
                let child = terms.dependencies[child as usize];
                builder.define(
                    new(built_in::DEPENDS_ON),
                    &[Term::Node(node), Term::Node(child)],
                )?;
            }
        }
        for member in &self.encoded.members {
            let mut made = Vec::with_capacity(member.groups.len());
            for read in &member.groups {
                let node = builder.group()?;
                let encoded = &encoding.groups[read.encoded];
                work.steps(encoded.direct.len() + encoded.replacements.len() + 1)?;
                for name in defined.names(read.group) {
                    let name = terms.word(builder, doc, name)?;
                    builder.define(new(built_in::NAME), &[Term::Node(node), Term::Word(name)])?;
                }
                for &direct in &encoded.direct {
                    let direct = terms.dependencies[direct as usize];
                    builder.define(
                        new(built_in::DIRECT),
                        &[Term::Node(node), Term::Node(direct)],
                    )?;
                }
                for &(from, to) in &encoded.replacements {
                    let (from, to) = (
                        terms.dependencies[from as usize],
                        terms.dependencies[to as usize],
                    );
                    builder.define(
                        new(built_in::REPLACED),
                        &[Term::Node(node), Term::Node(from), Term::Node(to)],
                    )?;
                }
                flagged(builder, node, defined.flags(read.group))?;
                made.push(node);
            }
            terms.groups.push(made);
        }
        Ok(())
    }
}
