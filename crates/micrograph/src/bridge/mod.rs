use std::num::NonZeroU32;
use std::sync::Arc;

use rustc_hash::FxHashMap as HashMap;
use serde_json::Value as Json;

use crate::facts::predicates::{RENAMED, context, renamed};
use crate::facts::{
    BNode, Builder, Document, NodeId, Place, PredicateId, Sort, TypeId, ValueId, Values,
};
use crate::graph::records::Records;
use crate::overlay::error::{Read, Refusal};
use crate::overlay::types::ValueType;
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
    /// workspace; none where no fact names the workspace.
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
            .filter_map(|(old, (graph, workspace))| {
                let new = numbering.workspaces[graph as usize][workspace as usize]?;
                Some((old, (numbering.graphs[graph as usize]?, new)))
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

const NATURALS: f64 = 340_282_366_920_938_463_463_374_607_431_768_211_456.0;

// The old store holds numbers as binary64; a whole one at a natural position is its exact integer.
fn whole(number: &serde_json::Number) -> Option<u128> {
    if let Some(natural) = number.as_u64() {
        return Some(u128::from(natural));
    }
    let whole = number.as_f64()?;
    (whole >= 0.0 && whole.fract() == 0.0 && whole < NATURALS).then_some(whole as u128)
}

fn natural_of<W>(value: &Json) -> Done<Of<'_, W>> {
    let Json::Number(number) = value else {
        return Ok(Of::Value(value));
    };
    match (whole(number), number.as_f64()) {
        (Some(natural), _) => Ok(Of::Natural(natural)),
        (None, Some(big)) if big >= NATURALS => error(format!("No natural holds {value}")),
        (None, _) => Ok(Of::Value(value)),
    }
}

// From 2^53 to 1e21 JSON writes a whole binary64 in digits that need not be
// its integer; from 1e21 it writes an exponent, read as that binary64.
fn integer(number: &serde_json::Number) -> Option<i128> {
    const EXACT: f64 = 9_007_199_254_740_992.0;
    if number.as_u64().is_some() || number.as_i64().is_some() {
        return None;
    }
    let whole = number.as_f64()?;
    let digits = whole.fract() == 0.0 && (EXACT..1e21).contains(&whole.abs());
    digits.then_some(whole as i128)
}

fn holds_number(value_type: &ValueType) -> bool {
    match value_type.named() {
        ValueType::Natural | ValueType::Json => true,
        ValueType::Union(alternatives) => alternatives
            .iter()
            .any(|(_, alternative)| deeper(|| holds_number(alternative))),
        ValueType::List { items, .. } => deeper(|| holds_number(items)),
        ValueType::Map { values, .. } => deeper(|| holds_number(values)),
        ValueType::Object { properties, .. } => properties
            .iter()
            .any(|(_, property)| deeper(|| holds_number(property))),
        _ => false,
    }
}

// A JSON value writes a whole binary64 as its shortest text, which is not
// always its integer, so a value that may hold one is held exact.
fn inexact(value_type: &ValueType, value: &Json) -> bool {
    match (value_type.named(), value) {
        (ValueType::Natural, Json::Number(number)) => {
            number.as_u64().is_none() && whole(number).is_some()
        }
        (ValueType::Json, _) => inexact_json(value),
        (ValueType::Union(alternatives), _) => any_inexact(
            alternatives
                .iter()
                .map(|(_, alternative)| (&**alternative, value)),
        ),
        (ValueType::List { items, .. }, Json::Array(list)) => {
            any_inexact(list.iter().map(|item| (&**items, item)))
        }
        (ValueType::Map { values, .. }, Json::Object(members)) => {
            any_inexact(members.values().map(|member| (&**values, member)))
        }
        (ValueType::Object { properties, .. }, Json::Object(members)) => any_inexact(
            properties
                .iter()
                .filter_map(|(name, value_type)| Some((&**value_type, members.get(name)?))),
        ),
        _ => false,
    }
}

fn any_inexact<'v>(mut within: impl Iterator<Item = (&'v ValueType, &'v Json)>) -> bool {
    within.any(|(value_type, value)| deeper(|| inexact(value_type, value)))
}

fn inexact_json(value: &Json) -> bool {
    match value {
        Json::Number(number) => integer(number).is_some(),
        Json::Array(list) => list.iter().any(|item| deeper(|| inexact_json(item))),
        Json::Object(members) => members
            .values()
            .any(|member| deeper(|| inexact_json(member))),
        _ => false,
    }
}

fn exact_json(value: &Json, values: &mut Values) -> ValueId {
    match value {
        Json::Number(number) => match integer(number) {
            Some(integer) => values.number(&integer.to_string()),
            None => values.json(value),
        },
        Json::Array(list) => {
            let items: Vec<ValueId> = list
                .iter()
                .map(|item| deeper(|| exact_json(item, values)))
                .collect();
            values.list(&items)
        }
        Json::Object(members) => {
            let members = members
                .iter()
                .map(|(name, member)| (name.as_str(), deeper(|| exact_json(member, values))))
                .collect();
            values.object(members)
        }
        _ => values.json(value),
    }
}

// A union's value is at the first alternative that accepts it.
fn exact(value_type: &ValueType, value: &Json, values: &mut Values) -> ValueId {
    match (value_type.named(), value) {
        (ValueType::Natural, Json::Number(number)) => match whole(number) {
            Some(natural) => values.number(&natural.to_string()),
            None => values.json(value),
        },
        (ValueType::Json, _) => exact_json(value, values),
        (ValueType::Union(alternatives), _) => alternatives
            .iter()
            .find_map(|(_, alternative)| {
                let id = deeper(|| exact(alternative, value, values));
                values.accepts(alternative, id).then_some(id)
            })
            .unwrap_or_else(|| values.json(value)),
        (ValueType::List { items, .. }, Json::Array(list)) => {
            let items: Vec<ValueId> = list
                .iter()
                .map(|item| deeper(|| exact(items, item, values)))
                .collect();
            values.list(&items)
        }
        (ValueType::Map { values: of, .. }, Json::Object(members)) => {
            let members = members
                .iter()
                .map(|(name, member)| (name.as_str(), deeper(|| exact(of, member, values))))
                .collect();
            values.object(members)
        }
        (ValueType::Object { properties, .. }, Json::Object(members)) => {
            let members = members
                .iter()
                .map(|(name, member)| {
                    let property = properties.iter().find(|(property, _)| property == name);
                    let id = match property {
                        Some((_, value_type)) => deeper(|| exact(value_type, member, values)),
                        None => values.json(member),
                    };
                    (name.as_str(), id)
                })
                .collect();
            values.object(members)
        }
        _ => values.json(value),
    }
}

pub(crate) struct Staged {
    pub workspaces: HashMap<(i32, i32), (u32, u32)>,
    pub nodes: Vec<Option<BNode>>,
    pub dependencies: u32,
}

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

const MAPPED: [(&str, &[&str]); 7] = [
    ("producer", &["tool", "source", "run", "workspaces"]),
    ("workspace", &["root", "members", "unreached"]),
    ("member", &["key", "package", "dependencyGroups"]),
    (
        "dependencyGroup",
        &["name", "unresolved", "incomplete", "direct", "replacements"],
    ),
    (
        "dependency",
        &["unresolved", "incomplete", "subject", "dependsOn"],
    ),
    ("replacement", &["from", "to"]),
    ("package", &["id"]),
];

impl Kinds {
    fn of(spec: &Spec) -> Done<Kinds> {
        for kind in &spec.kinds {
            let Some((_, mapped)) = MAPPED.iter().find(|(name, _)| *name == kind.name) else {
                return error(format!(
                    "The fact model has no place for kind {}",
                    kind.name
                ));
            };
            let members = kind.strings.iter().map(|field| &field.name);
            for member in members.chain(&kind.flag_names).chain(&kind.roles) {
                if !mapped.contains(&member.as_str()) {
                    return error(format!(
                        "The fact model has no place for {}'s {member}",
                        kind.name
                    ));
                }
            }
        }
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
    unresolved: PredicateId,
    incomplete: PredicateId,
}

impl Core {
    fn of(sink: &impl Sink) -> Done<Core> {
        let named = |name: &str| match sink.predicate(name) {
            Some(predicate) => Ok(predicate),
            None => error(format!("The fact model has no predicate {name}")),
        };
        let defined = |name: &str| {
            let predicate = named(name)?;
            match sink.predicates()[predicate as usize].place {
                Place::Define => Ok(predicate),
                Place::Graph => error(format!("The fact model states {name} in graphs")),
            }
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
            unresolved: defined("unresolved")?,
            incomplete: defined("incomplete")?,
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
    fn of(subject: &str) -> Done<(Shape, &'static [Sort])> {
        let Some(columns) = context(subject) else {
            return error(format!("No predicate places subjects of kind {subject}"));
        };
        let shape = match subject {
            "producer" => Shape::Producer,
            "workspace" => Shape::Workspace,
            "member" => Shape::Member,
            "group" => Shape::Group,
            "use" => Shape::Use,
            "memberDependency" => Shape::MemberDependency,
            "package" => Shape::Package,
            "producerPackage" => Shape::ProducerPackage,
            other => return error(format!("No predicate places subjects of kind {other}")),
        };
        Ok((shape, columns))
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
            work.one()?;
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

    fn flagged(&self, at: i32) -> Done<[Option<PredicateId>; 2]> {
        let kind = self.records.kind_of(at);
        let flags = match kind == self.kinds.group {
            true => self.kinds.group_flags,
            false => self.kinds.dependency_flags,
        };
        let Some(form) = self.records.form_of(at) else {
            return error(format!("Record {at} has no form"));
        };
        let placed = |flag: usize, predicate: PredicateId| {
            self.spec.form_has(kind, form, flag).then_some(predicate)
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
            for predicate in self.flagged(at)?.into_iter().flatten() {
                self.defined(predicate, &[node])?;
            }
        }
        Ok(())
    }

    // A workspace or member no producer reaches has no graph to state its facts in.
    fn graphs(&mut self) -> Done<()> {
        let mut reached = vec![false; self.records.size];
        for producer in 0..self.records.size as i32 {
            if self.records.kind_of(producer) == self.kinds.producer {
                self.graph(producer, &mut reached)?;
            }
        }
        for (at, reached) in reached.into_iter().enumerate() {
            let kind = self.records.kind_of(at as i32);
            if !reached && (kind == self.kinds.workspace || kind == self.kinds.member) {
                return error(format!(
                    "No producer's graph has {} {at}",
                    self.spec.kinds[kind as usize].name
                ));
            }
        }
        Ok(())
    }

    fn graph(&mut self, producer: i32, reached: &mut [bool]) -> Done<()> {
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
            reached[workspace as usize] = true;
            let local = self.sink.workspace(graph);
            self.workspaces.insert((producer, workspace), local);
            let local = Of::Workspace(local);
            for &root in self.list(workspace, kinds.root) {
                let key = Of::Word(self.word(root, kinds.member)?);
                self.stated(graph, self.core.root, &[local, key])?;
            }
            for &member in self.list(workspace, kinds.members) {
                let key = Of::Word(self.word(member, kinds.member)?);
                reached[member as usize] = true;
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
        Ok(())
    }

    fn overlays(&mut self, overlaid: &mut dyn Overlaid) -> Read<()> {
        let stated = overlaid.stated()?;
        let mut types = HashMap::default();
        for (at, stated) in stated.iter().enumerate() {
            let about = |fail| match fail {
                Fail::Error(problem) => Fail::Error(format!("Overlay {}: {problem}", stated.name)),
                fail => fail,
            };
            let (shape, columns) = Shape::of(&stated.subject).map_err(about)?;
            let predicate = self.predicate(stated, columns, &mut types).map_err(about)?;
            let value_type = match self.sink.predicates()[predicate as usize].columns.last() {
                Some(Sort::Value(value_type)) => Some(Arc::clone(value_type)),
                _ => None,
            };
            let numbered = value_type.as_deref().is_some_and(holds_number);
            let mut known = Vec::new();
            let mut placed: Option<Placed<'static, S::Word>> = None;
            overlaid
                .each_value(at, &mut |path, value| {
                    let mut held: Option<Values> = None;
                    let Placed {
                        graph,
                        mut terms,
                        len,
                    } = match placed {
                        Some(placed) if known == path => placed,
                        _ => {
                            known.clear();
                            known.extend_from_slice(path);
                            *placed.insert(self.place(shape, path)?)
                        }
                    };
                    terms[len] = match value_type.as_deref().map(ValueType::named) {
                        Some(ValueType::Natural) => natural_of(value)?,
                        Some(value_type) if numbered && inexact(value_type, value) => {
                            let values = held.insert(Values::default());
                            let exact = exact(value_type, value, values);
                            Of::Held(values, exact)
                        }
                        Some(_) => Of::Value(value),
                        None => Of::Value(value),
                    };
                    self.stated(graph, predicate, &terms[..=len])
                })
                .map_err(|refusal| match refusal {
                    Refusal::Fail(fail) => Refusal::Fail(about(fail)),
                    refusal => refusal,
                })?;
        }
        Ok(())
    }

    fn predicate(
        &mut self,
        stated: &Stated,
        columns: &[Sort],
        types: &mut HashMap<*const Named, TypeId>,
    ) -> Done<PredicateId> {
        if let Some((value, uses)) = &stated.declared {
            // The old format leaves these names free; the fact model's built-ins take them.
            if RENAMED
                .iter()
                .any(|(_, predicate)| *predicate == stated.name)
            {
                return error(format!("{} is a built-in predicate's name", stated.name));
            }
            let uses = self.declare_types(uses, types)?;
            return self.sink.declare(&stated.name, columns, value, &uses);
        }
        let name = renamed(&stated.name);
        let predicate = self.sink.predicate(name);
        let Some(predicate) = predicate.filter(|&at| self.sink.predicates()[at as usize].built_in)
        else {
            return error(format!("The fact model has no built-in {name}"));
        };
        let terms: Vec<&Sort> = self.sink.predicates()[predicate as usize]
            .columns
            .iter()
            .filter(|sort| !matches!(sort, Sort::Value(_)))
            .collect();
        let same =
            terms.len() == columns.len() && terms.iter().zip(columns).all(|(x, y)| x.same(y));
        if !same {
            return error(format!(
                "{name}'s columns are not a {} subject's",
                stated.subject
            ));
        }
        Ok(predicate)
    }

    // `types` is keyed by the address of a `Named` the caller holds throughout.
    fn declare_types(
        &mut self,
        named: &[Arc<Named>],
        types: &mut HashMap<*const Named, TypeId>,
    ) -> Done<Vec<TypeId>> {
        named
            .iter()
            .map(|named| {
                if let Some(&id) = types.get(&Arc::as_ptr(named)) {
                    return Ok(id);
                }
                let uses = deeper(|| self.declare_types(&named.uses, types))?;
                let id = self.sink.declare_type(&named.name, &named.value, &uses)?;
                types.insert(Arc::as_ptr(named), id);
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
