use std::num::NonZeroU32;
use std::sync::Arc;

use rustc_hash::FxHashMap as HashMap;

use crate::facts::{BNode, Builder, Document, NodeId, Place, PredicateId, Sort, TypeId};
use crate::graph::records::Records;
use crate::overlay::error::Read;
use crate::spec::Spec;
use crate::store::{Numbering, Store};
use crate::util::stack::deeper;
use crate::work::{Done, Fail, Work, error};

mod overlaid;
mod sink;
#[cfg(test)]
mod tests;

pub use overlaid::{EngineOverlays, Named, Overlaid, Stated};
pub(crate) use sink::{Of, Sink};

/// A document of facts, and where the store's records went in it;
/// `package` overlays' values are in a graph of their own.
pub struct Bridged {
    pub document: Document,
    /// Each (producer, workspace) pair of record positions, as its graph and
    /// workspace.
    pub workspaces: HashMap<(i32, i32), (u32, u32)>,
    // Each node id plus one, by record position.
    nodes: Vec<Option<NonZeroU32>>,
}

impl Bridged {
    /// The node of the dependency or group at record position `at`; none
    /// for other records and for nodes no fact names.
    pub fn node(&self, at: i32) -> Option<NodeId> {
        let node = *self.nodes.get(usize::try_from(at).ok()?)?;
        node.map(|node| node.get() - 1)
    }
}

/// The facts a store's records and its overlays state, each record, edge
/// and value its predicate of the fact model, none left out.
pub fn bridge(
    spec: &Spec,
    records: &Records,
    overlays: &mut dyn Overlaid,
    work: &mut Work,
) -> Read<Bridged> {
    let mut builder = Builder::new(work);
    let staged = state(spec, records, overlays, &mut builder, work)?;
    let (document, numbering) = builder.finish_numbered(work)?;
    let at = |node: BNode| match node {
        BNode::Dependency(at) => numbering.nodes[at as usize],
        BNode::Group(at) => numbering.nodes[(staged.dependencies + at) as usize],
    };
    Ok(Bridged {
        document,
        workspaces: staged
            .workspaces
            .into_iter()
            .map(|(old, (graph, workspace))| {
                let new = numbering.workspaces[graph as usize][workspace as usize];
                (old, (numbering.graphs[graph as usize], new))
            })
            .collect(),
        nodes: staged
            .nodes
            .into_iter()
            .map(|node| match node.and_then(at) {
                None => Ok(None),
                Some(id) => match id.checked_add(1).and_then(NonZeroU32::new) {
                    Some(id) => Ok(Some(id)),
                    None => error(format!("Node {id} has no successor")),
                },
            })
            .collect::<Done<_>>()?,
    })
}

/// `bridge` over a store's nodes as `numbering` numbers them, the numbering
/// its loaded overlays' paths are in.
pub fn bridge_store(
    store: &Store,
    numbering: &Arc<Numbering>,
    overlays: &mut dyn Overlaid,
    work: &mut Work,
) -> Read<Bridged> {
    let records = store.prefix(store.size())?.numbered_records(numbering)?;
    bridge(store.spec(), &records, overlays, work)
}

/// The fact model's predicate for built-in overlay `name`.
fn built_in(name: &str) -> &str {
    match name {
        "declarations" => "declaredAt",
        name => name,
    }
}

/// Where `state` put the store's records, as the sink numbered them.
pub(crate) struct Staged {
    pub workspaces: HashMap<(i32, i32), (u32, u32)>,
    pub nodes: Vec<Option<BNode>>,
    pub dependencies: u32,
}

/// What `bridge` builds, stated into `sink`.
pub(crate) fn state<S: Sink>(
    spec: &Spec,
    records: &Records,
    overlays: &mut dyn Overlaid,
    sink: &mut S,
    work: &mut Work,
) -> Read<Staged> {
    let mut mapping = Mapping::new(spec, records, sink, work)?;
    mapping.define()?;
    mapping.graphs()?;
    mapping.overlays(overlays)?;
    let nodes = mapping
        .bound
        .iter()
        .map(|bound| match bound {
            Bound::Node(node) => Some(*node),
            _ => None,
        })
        .collect();
    let graphs = &mapping.graphs;
    Ok(Staged {
        workspaces: mapping
            .workspaces
            .iter()
            .map(|(&(producer, workspace), &local)| {
                ((producer, workspace), (graphs[&producer], local))
            })
            .collect(),
        nodes,
        dependencies: mapping.dependencies,
    })
}

#[derive(Clone, Copy)]
struct Kinds {
    producer: i32,
    workspace: i32,
    member: i32,
    group: i32,
    dependency: i32,
    replacement: i32,
    package: i32,
    tool: usize,
    source: usize,
    run: usize,
    workspaces: usize,
    root: usize,
    members: usize,
    unreached: usize,
    key: usize,
    member_package: usize,
    groups: usize,
    name: usize,
    direct: usize,
    replacements: usize,
    from: usize,
    to: usize,
    subject: usize,
    depends_on: usize,
    id: usize,
    group_flags: Flags,
    dependency_flags: Flags,
}

#[derive(Clone, Copy)]
struct Flags {
    unresolved: usize,
    incomplete: usize,
}

impl Kinds {
    fn of(spec: &Spec) -> Done<Kinds> {
        let kind = |name: &str| match spec.kind_named(name) {
            Some(kind) => Ok(kind),
            None => error(format!("The spec has no kind {name}")),
        };
        let role = |of: &str, name: &str| match spec.kinds[kind(of)?].role(name) {
            Some(slot) => Ok(slot),
            None => error(format!("{of} has no {name}")),
        };
        let field = |of: &str, name: &str| match spec.kinds[kind(of)?].field(name) {
            Some(column) => Ok(column),
            None => error(format!("{of} has no {name}")),
        };
        let flags = |of: &str| {
            let names = &spec.kinds[kind(of)?].flag_names;
            let flag = |name: &str| match names.iter().position(|flag| flag == name) {
                Some(at) => Ok(at),
                None => error(format!("{of} has no flag {name}")),
            };
            Ok(Flags {
                unresolved: flag("unresolved")?,
                incomplete: flag("incomplete")?,
            })
        };
        Ok(Kinds {
            producer: kind("producer")? as i32,
            workspace: kind("workspace")? as i32,
            member: kind("member")? as i32,
            group: kind("dependencyGroup")? as i32,
            dependency: kind("dependency")? as i32,
            replacement: kind("replacement")? as i32,
            package: kind("package")? as i32,
            tool: field("producer", "tool")?,
            source: field("producer", "source")?,
            run: field("producer", "run")?,
            workspaces: role("producer", "workspaces")?,
            root: role("workspace", "root")?,
            members: role("workspace", "members")?,
            unreached: role("workspace", "unreached")?,
            key: field("member", "key")?,
            member_package: role("member", "package")?,
            groups: role("member", "dependencyGroups")?,
            name: field("dependencyGroup", "name")?,
            direct: role("dependencyGroup", "direct")?,
            replacements: role("dependencyGroup", "replacements")?,
            from: role("replacement", "from")?,
            to: role("replacement", "to")?,
            subject: role("dependency", "subject")?,
            depends_on: role("dependency", "dependsOn")?,
            id: field("package", "id")?,
            group_flags: flags("dependencyGroup")?,
            dependency_flags: flags("dependency")?,
        })
    }
}

struct Core {
    package: PredicateId,
    module: PredicateId,
    depends_on: PredicateId,
    name: PredicateId,
    direct: PredicateId,
    replaced: PredicateId,
    tool: PredicateId,
    source: PredicateId,
    run: PredicateId,
    member: PredicateId,
    root: PredicateId,
    member_package: PredicateId,
    group: PredicateId,
    unreached: PredicateId,
    unresolved: (PredicateId, Place),
    incomplete: (PredicateId, Place),
}

impl Core {
    fn of(sink: &impl Sink) -> Done<Core> {
        let named = |name: &str| match sink.predicate(name) {
            Some(predicate) => Ok(predicate),
            None => error(format!("The fact model has no predicate {name}")),
        };
        let placed = |name: &str| {
            let predicate = named(name)?;
            Ok((predicate, sink.predicates()[predicate as usize].place))
        };
        Ok(Core {
            package: named("package")?,
            module: named("module")?,
            depends_on: named("dependsOn")?,
            name: named("name")?,
            direct: named("direct")?,
            replaced: named("replaced")?,
            tool: named("tool")?,
            source: named("source")?,
            run: named("run")?,
            member: named("member")?,
            root: named("root")?,
            member_package: named("memberPackage")?,
            group: named("group")?,
            unreached: named("unreached")?,
            unresolved: placed("unresolved")?,
            incomplete: placed("incomplete")?,
        })
    }
}

#[derive(Clone, Copy)]
enum Bound<W> {
    None,
    Word(W),
    Node(BNode),
}

#[derive(Clone, Copy)]
enum Shape {
    Producer,
    Workspace,
    Member,
    Group,
    Use,
    MemberDependency,
    Package,
    ProducerPackage,
}

impl Shape {
    fn of(subject: &str) -> Done<Shape> {
        Ok(match subject {
            "producer" => Shape::Producer,
            "workspace" => Shape::Workspace,
            "member" => Shape::Member,
            "group" => Shape::Group,
            "use" => Shape::Use,
            "memberDependency" => Shape::MemberDependency,
            "package" => Shape::Package,
            "producerPackage" => Shape::ProducerPackage,
            other => return error(format!("No predicate places subjects of kind {other}")),
        })
    }

    fn columns(self) -> &'static [Sort] {
        use Sort::{Dependency, Group, Word, Workspace};
        match self {
            Shape::Producer => &[],
            Shape::Workspace => &[Workspace],
            Shape::Member => &[Workspace, Word],
            Shape::Group => &[Workspace, Word, Group],
            Shape::Use => &[Workspace, Word, Group, Dependency],
            Shape::MemberDependency => &[Workspace, Word, Dependency],
            Shape::Package | Shape::ProducerPackage => &[Word],
        }
    }

    fn depth(self) -> usize {
        match self {
            Shape::Producer | Shape::Package => 1,
            Shape::Workspace | Shape::ProducerPackage => 2,
            Shape::Member => 3,
            Shape::Group | Shape::MemberDependency => 4,
            Shape::Use => 5,
        }
    }
}

#[derive(Clone, Copy)]
struct Placed<'v, W> {
    graph: u32,
    terms: [Of<'v, W>; 5],
    len: usize,
}

struct Mapping<'a, S: Sink> {
    spec: &'a Spec,
    records: &'a Records,
    kinds: Kinds,
    core: Core,
    sink: &'a mut S,
    work: &'a mut Work,
    bound: Vec<Bound<S::Word>>,
    graphs: HashMap<i32, u32>,
    workspaces: HashMap<(i32, i32), u32>,
    packages: Option<u32>,
    types: HashMap<*const Named, TypeId>,
    dependencies: u32,
}

impl<'a, S: Sink> Mapping<'a, S> {
    fn new(
        spec: &'a Spec,
        records: &'a Records,
        sink: &'a mut S,
        work: &'a mut Work,
    ) -> Done<Mapping<'a, S>> {
        let kinds = Kinds::of(spec)?;
        let core = Core::of(sink)?;
        let mut bound = Vec::with_capacity(records.size);
        let mut dependencies = 0;
        for at in 0..records.size as i32 {
            let kind = records.kind_of(at);
            let named = match kind {
                _ if kind == kinds.package => Some(kinds.id),
                _ if kind == kinds.member => Some(kinds.key),
                _ => None,
            };
            bound.push(if let Some(column) = named {
                match records.symbol(at, column) {
                    Some(text) => Bound::Word(sink.word(records.resolve(text))?),
                    None => Bound::None,
                }
            } else if kind == kinds.dependency {
                dependencies += 1;
                Bound::Node(sink.dependency()?)
            } else if kind == kinds.group {
                Bound::Node(sink.group()?)
            } else {
                Bound::None
            });
        }
        Ok(Mapping {
            spec,
            records,
            kinds,
            core,
            sink,
            work,
            bound,
            graphs: HashMap::default(),
            workspaces: HashMap::default(),
            packages: None,
            types: HashMap::default(),
            dependencies,
        })
    }

    fn defined(&mut self, predicate: PredicateId, terms: &[Of<'_, S::Word>]) -> Done<()> {
        self.work.one()?;
        self.sink.define(predicate, terms)
    }

    fn stated(
        &mut self,
        graph: u32,
        predicate: PredicateId,
        terms: &[Of<'_, S::Word>],
    ) -> Done<()> {
        self.work.one()?;
        self.sink.state(graph, predicate, terms)
    }

    fn list(&self, at: i32, slot: usize) -> &'a [i32] {
        self.records.list(at, slot)
    }

    fn text(&self, at: i32, column: usize) -> Option<&'a str> {
        let text = self.records.symbol(at, column)?;
        Some(self.records.resolve(text))
    }

    fn of_kind(&self, at: i32, kind: i32) -> Done<Bound<S::Word>> {
        match self.records.kind_of(at) == kind {
            true => Ok(self.bound[at as usize]),
            false => error(format!(
                "Record {at} is no {}",
                self.spec.kinds[kind as usize].name
            )),
        }
    }

    fn word(&self, at: i32, kind: i32) -> Done<S::Word> {
        match self.of_kind(at, kind)? {
            Bound::Word(word) => Ok(word),
            _ => error(format!("Record {at} has no id or key")),
        }
    }

    fn node(&self, at: i32, kind: i32) -> Done<BNode> {
        match self.of_kind(at, kind)? {
            Bound::Node(node) => Ok(node),
            _ => error(format!("Record {at} is no node")),
        }
    }

    fn flagged(&self, at: i32, place: Place) -> Done<[Option<PredicateId>; 2]> {
        let kind = self.records.kind_of(at);
        let flags = match kind == self.kinds.group {
            true => self.kinds.group_flags,
            false => self.kinds.dependency_flags,
        };
        let Some(form) = self.records.form_of(at) else {
            return error(format!("Record {at} has no form"));
        };
        let placed = |flag: usize, (predicate, at): (PredicateId, Place)| {
            (at == place && self.spec.form_has(kind, form, flag)).then_some(predicate)
        };
        Ok([
            placed(flags.unresolved, self.core.unresolved),
            placed(flags.incomplete, self.core.incomplete),
        ])
    }

    fn define(&mut self) -> Done<()> {
        let kinds = self.kinds;
        for at in 0..self.records.size as i32 {
            let kind = self.records.kind_of(at);
            if kind != kinds.dependency && kind != kinds.group {
                continue;
            }
            let node = Of::Node(self.node(at, kind)?);
            if kind == kinds.dependency {
                for &subject in self.list(at, kinds.subject) {
                    let of = self.records.kind_of(subject);
                    let predicate = match of {
                        _ if of == kinds.package => self.core.package,
                        _ if of == kinds.member => self.core.module,
                        _ => return error(format!("Dependency {at} is of no package or member")),
                    };
                    let word = Of::Word(self.word(subject, of)?);
                    self.defined(predicate, &[node, word])?;
                }
                for &child in self.list(at, kinds.depends_on) {
                    let child = Of::Node(self.node(child, kinds.dependency)?);
                    self.defined(self.core.depends_on, &[node, child])?;
                }
            } else {
                if let Some(name) = self.text(at, kinds.name) {
                    let name = Of::Word(self.sink.word(name)?);
                    self.defined(self.core.name, &[node, name])?;
                }
                for &direct in self.list(at, kinds.direct) {
                    let direct = Of::Node(self.node(direct, kinds.dependency)?);
                    self.defined(self.core.direct, &[node, direct])?;
                }
                for &replacement in self.list(at, kinds.replacements) {
                    if self.records.kind_of(replacement) != kinds.replacement {
                        return error(format!("Record {replacement} is no replacement"));
                    }
                    for &from in self.list(replacement, kinds.from) {
                        let from = Of::Node(self.node(from, kinds.dependency)?);
                        for &to in self.list(replacement, kinds.to) {
                            let to = Of::Node(self.node(to, kinds.dependency)?);
                            self.defined(self.core.replaced, &[node, from, to])?;
                        }
                    }
                }
            }
            for predicate in self.flagged(at, Place::Define)?.into_iter().flatten() {
                self.defined(predicate, &[node])?;
            }
        }
        Ok(())
    }

    fn graphs(&mut self) -> Done<()> {
        let mut reached = Reached::new(self.records.size);
        for producer in 0..self.records.size as i32 {
            if self.records.kind_of(producer) == self.kinds.producer {
                self.graph(producer, &mut reached)?;
            }
        }
        Ok(())
    }

    fn graph(&mut self, producer: i32, reached: &mut Reached) -> Done<()> {
        let kinds = self.kinds;
        let graph = self.sink.graph();
        self.graphs.insert(producer, graph);
        for (column, predicate) in [
            (kinds.tool, self.core.tool),
            (kinds.source, self.core.source),
            (kinds.run, self.core.run),
        ] {
            if let Some(text) = self.text(producer, column) {
                let word = Of::Word(self.sink.word(text)?);
                self.stated(graph, predicate, &[word])?;
            }
        }
        for &workspace in self.list(producer, kinds.workspaces) {
            if self.records.kind_of(workspace) != kinds.workspace {
                return error(format!("Record {workspace} is no workspace"));
            }
            if self.workspaces.contains_key(&(producer, workspace)) {
                continue;
            }
            let local = self.sink.workspace(graph);
            self.workspaces.insert((producer, workspace), local);
            let local = Of::Workspace(local);
            for &root in self.list(workspace, kinds.root) {
                let key = Of::Word(self.word(root, kinds.member)?);
                self.stated(graph, self.core.root, &[local, key])?;
            }
            for &member in self.list(workspace, kinds.members) {
                let key = Of::Word(self.word(member, kinds.member)?);
                self.stated(graph, self.core.member, &[local, key])?;
                for &package in self.list(member, kinds.member_package) {
                    let package = Of::Word(self.word(package, kinds.package)?);
                    let terms = [local, key, package];
                    self.stated(graph, self.core.member_package, &terms)?;
                }
                for &group in self.list(member, kinds.groups) {
                    let group = Of::Node(self.node(group, kinds.group)?);
                    self.stated(graph, self.core.group, &[local, key, group])?;
                }
            }
            for &dependency in self.list(workspace, kinds.unreached) {
                let dependency = Of::Node(self.node(dependency, kinds.dependency)?);
                self.stated(graph, self.core.unreached, &[local, dependency])?;
            }
        }
        let placed = |(_, place)| place == Place::Graph;
        if placed(self.core.unresolved) || placed(self.core.incomplete) {
            for &at in reached.of(self.records, &kinds, producer) {
                let node = Of::Node(self.node(at, self.records.kind_of(at))?);
                for predicate in self.flagged(at, Place::Graph)?.into_iter().flatten() {
                    self.stated(graph, predicate, &[node])?;
                }
            }
        }
        Ok(())
    }

    fn overlays(&mut self, overlaid: &mut dyn Overlaid) -> Read<()> {
        let stated = overlaid.stated()?;
        for (at, stated) in stated.iter().enumerate() {
            let about = |fail| match fail {
                Fail::Error(problem) => Fail::Error(format!("Overlay {}: {problem}", stated.name)),
                fail => fail,
            };
            let shape = Shape::of(&stated.subject).map_err(about)?;
            let predicate = self.predicate(stated, shape)?;
            let mut known = Vec::new();
            let mut placed: Option<Placed<'static, S::Word>> = None;
            overlaid.each_value(at, &mut |path, value| {
                let Placed {
                    graph,
                    mut terms,
                    len,
                } = match placed {
                    Some(placed) if known == path => placed,
                    _ => {
                        known.clear();
                        known.extend_from_slice(path);
                        *placed.insert(self.place(shape, path).map_err(about)?)
                    }
                };
                terms[len] = Of::Value(value);
                self.stated(graph, predicate, &terms[..=len])
            })?;
        }
        Ok(())
    }

    fn predicate(&mut self, stated: &Stated, shape: Shape) -> Done<PredicateId> {
        if let Some((value, uses)) = &stated.declared {
            let uses = self.declare_types(uses)?;
            return self
                .sink
                .declare(&stated.name, shape.columns(), value, &uses);
        }
        let name = built_in(&stated.name);
        let predicate = self.sink.predicate(name);
        let Some(predicate) = predicate.filter(|&at| self.sink.predicates()[at as usize].built_in)
        else {
            return error(format!("The fact model has no built-in {name}"));
        };
        let columns = &self.sink.predicates()[predicate as usize].columns;
        let terms: Vec<&Sort> = columns
            .iter()
            .filter(|sort| !matches!(sort, Sort::Value(_)))
            .collect();
        let expected = shape.columns();
        let same =
            terms.len() == expected.len() && terms.iter().zip(expected).all(|(x, y)| x.same(y));
        if !same {
            return error(format!(
                "{name}'s columns are not a {} subject's",
                stated.subject
            ));
        }
        Ok(predicate)
    }

    fn declare_types(&mut self, named: &[Arc<Named>]) -> Done<Vec<TypeId>> {
        named
            .iter()
            .map(|named| {
                if let Some(&id) = self.types.get(&Arc::as_ptr(named)) {
                    return Ok(id);
                }
                let uses = deeper(|| self.declare_types(&named.uses))?;
                let id = self.sink.declare_type(&named.name, &named.value, &uses)?;
                self.types.insert(Arc::as_ptr(named), id);
                Ok(id)
            })
            .collect()
    }

    fn place<'v>(&mut self, shape: Shape, path: &[i32]) -> Done<Placed<'v, S::Word>> {
        if path.len() != shape.depth() {
            return error(format!(
                "A path of {} positions is no subject here",
                path.len()
            ));
        }
        let kinds = self.kinds;
        let mut terms = [Of::Workspace(0); 5];
        let graph = match shape {
            Shape::Package => match self.packages {
                Some(graph) => graph,
                None => *self.packages.insert(self.sink.graph()),
            },
            _ => match self.graphs.get(&path[0]) {
                Some(&graph) => graph,
                None => return error(format!("Record {} is no producer", path[0])),
            },
        };
        let len = match shape {
            Shape::Producer => 0,
            Shape::Package => {
                terms[0] = Of::Word(self.word(path[0], kinds.package)?);
                1
            }
            Shape::ProducerPackage => {
                terms[0] = Of::Word(self.word(path[1], kinds.package)?);
                1
            }
            _ => {
                let Some(&local) = self.workspaces.get(&(path[0], path[1])) else {
                    return error(format!("{} is no workspace of {}", path[1], path[0]));
                };
                terms[0] = Of::Workspace(local);
                if let Some(&member) = path.get(2) {
                    terms[1] = Of::Word(self.word(member, kinds.member)?);
                }
                if let Shape::Group | Shape::Use = shape {
                    terms[2] = Of::Node(self.node(path[3], kinds.group)?);
                }
                if let Shape::Use | Shape::MemberDependency = shape {
                    let last = path[path.len() - 1];
                    terms[path.len() - 2] = Of::Node(self.node(last, kinds.dependency)?);
                }
                path.len() - 1
            }
        };
        Ok(Placed { graph, terms, len })
    }
}

// The groups and dependencies a producer's workspaces reach, through groups'
// `direct` and replacements, `unreached`, then `dependsOn`.
struct Reached {
    seen: Vec<bool>,
    found: Vec<i32>,
}

impl Reached {
    fn new(size: usize) -> Reached {
        Reached {
            seen: vec![false; size],
            found: Vec::new(),
        }
    }

    fn of(&mut self, records: &Records, kinds: &Kinds, producer: i32) -> &[i32] {
        for &at in &self.found {
            self.seen[at as usize] = false;
        }
        self.found.clear();
        let mut stack = Vec::new();
        let mut reach = |at: i32, stack: &mut Vec<i32>| {
            let Some(seen) = usize::try_from(at)
                .ok()
                .and_then(|at| self.seen.get_mut(at))
            else {
                return;
            };
            if !*seen {
                *seen = true;
                self.found.push(at);
                stack.push(at);
            }
        };
        for &workspace in records.list(producer, kinds.workspaces) {
            for &member in records.list(workspace, kinds.members) {
                for &group in records.list(member, kinds.groups) {
                    reach(group, &mut stack);
                    for &direct in records.list(group, kinds.direct) {
                        reach(direct, &mut stack);
                    }
                    for &replacement in records.list(group, kinds.replacements) {
                        for &end in records
                            .list(replacement, kinds.from)
                            .iter()
                            .chain(records.list(replacement, kinds.to))
                        {
                            reach(end, &mut stack);
                        }
                    }
                }
            }
            for &dependency in records.list(workspace, kinds.unreached) {
                reach(dependency, &mut stack);
            }
        }
        while let Some(at) = stack.pop() {
            if records.kind_of(at) == kinds.dependency {
                for &child in records.list(at, kinds.depends_on) {
                    reach(child, &mut stack);
                }
            }
        }
        &self.found
    }
}
