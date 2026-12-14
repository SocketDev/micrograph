use std::cell::RefCell;
use std::sync::Arc;

use crate::graph::records::Records;
use crate::overlay::declarations::{Declared, known_members};
use crate::overlay::error::Read;
use crate::overlay::json::{Id, Pool, View, write_string};
use crate::overlay::load::Loaded;
use crate::overlay::ordered::Json;
use crate::overlay::registry::Declaration;
use crate::overlay::subject_graph::Graph;
use crate::overlay::trees::{TreeMeter, Trees};
use crate::overlay::write::beneath::{Below, Beneath, Loading};
use crate::overlay::write::declarations::place;
use crate::overlay::write::held::Held;
use crate::readable::digest::{Hash, readable_digest};
use crate::readable::layout::{JsonPart, Layout, Shape, Tree, compact};
use crate::readable::read::ReadOrder;
use crate::spec::{Arity, Rewrite, Spec};
use crate::store::{Numbering, Store};
use crate::util::interner::Symbol;
use crate::util::js::compare_code_units;
use crate::util::pieces::Cutter;
use crate::util::seeded::{HashMap, HashSet};
use crate::work::{Done, error};

/// The values a value is among: those held, or those of the document's
/// overlays loaded beneath them.
#[derive(Clone, Copy)]
pub enum Layer {
    Held,
    Loaded,
}

#[derive(Clone)]
pub enum Name {
    Static(&'static str),
    Shared(Arc<str>),
    /// Its symbol in the layer's pool.
    Value(Layer, Symbol),
}

/// A part of the readable form (§3a), each list a part read an element at a time.
#[derive(Clone)]
pub enum Part {
    Int(u64),
    True,
    Text(Arc<str>),
    /// A record's string, by its symbol in the records.
    String(Symbol),
    Value(Layer, Id),
    Json(JsonPart),
    Object(Arc<[(Name, Part)]>),
    Values(Layer, Arc<[Id]>),
    Ints(Arc<[u32]>),
    Declarations,
    Producers,
    Packages(Arc<[i32]>),
    Workspaces {
        producer: i32,
        workspaces: Arc<[i32]>,
    },
    Members {
        path: Arc<[i32]>,
        members: Arc<[i32]>,
    },
    Dependencies {
        path: Arc<[i32]>,
        order: Arc<[i32]>,
    },
    Groups {
        path: Arc<[i32]>,
        groups: Arc<[i32]>,
    },
    Replacements(Arc<[(u32, u32)]>),
    // Subjects of `kind` with values, by their path, each its last position.
    Subjects {
        kind: Kind,
        path: Arc<[i32]>,
        lasts: Arc<[i32]>,
    },
}

/// The subject kinds a readable form writes values on (§8 Subjects).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Producer,
    Workspace,
    Member,
    Group,
    Use,
    MemberDependency,
    Package,
    ProducerPackage,
}

// Each `Kind`'s subject name, in its order.
const KIND_NAMES: [&str; 8] = [
    "producer",
    "workspace",
    "member",
    "group",
    "use",
    "memberDependency",
    "package",
    "producerPackage",
];

// An overlay as a subject's values hold it: under its key, or a namespace's member.
struct Keyed {
    overlay: usize,
    // Its index among the loaded overlays, where it has values beneath those held.
    loaded: Option<usize>,
    repeatable: bool,
    namespace: Option<Arc<str>>,
    name: Arc<str>,
}

// What a readable form reads of FactsSBOM's kinds: slots by role, string columns, flags.
struct Kinds {
    producer: i32,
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
    subject: usize,
    depends_on: usize,
    id: usize,
    rewrite: Rewrite,
    // The flag columns of `unresolved` and `incomplete`, by kind.
    flags: Vec<Option<(usize, usize)>>,
}

fn kind_of(spec: &Spec, name: &str) -> Done<usize> {
    match spec.kind_named(name) {
        Some(kind) => Ok(kind),
        None => error(format!("The spec has no kind {name}")),
    }
}

fn role(spec: &Spec, kind: &str, name: &str) -> Done<usize> {
    match spec.kinds[kind_of(spec, kind)?].role(name) {
        Some(slot) => Ok(slot),
        None => error(format!("{kind} has no {name}")),
    }
}

fn field(spec: &Spec, kind: &str, name: &str) -> Done<usize> {
    match spec.kinds[kind_of(spec, kind)?].field(name) {
        Some(column) => Ok(column),
        None => error(format!("{kind} has no {name}")),
    }
}

impl Kinds {
    fn of(spec: &Spec) -> Done<Kinds> {
        let Some(rewrite) = spec.walk("group").and_then(|walk| walk.rewrite) else {
            return error("The spec has no group walk");
        };
        let flag = |kind: &crate::spec::Kind, name: &str| {
            kind.flag_names.iter().position(|flag| flag == name)
        };
        Ok(Kinds {
            producer: kind_of(spec, "producer")? as i32,
            package: kind_of(spec, "package")? as i32,
            tool: field(spec, "producer", "tool")?,
            source: field(spec, "producer", "source")?,
            run: field(spec, "producer", "run")?,
            workspaces: role(spec, "producer", "workspaces")?,
            root: role(spec, "workspace", "root")?,
            members: role(spec, "workspace", "members")?,
            unreached: role(spec, "workspace", "unreached")?,
            key: field(spec, "member", "key")?,
            member_package: role(spec, "member", "package")?,
            groups: role(spec, "member", "dependencyGroups")?,
            name: field(spec, "dependencyGroup", "name")?,
            direct: role(spec, "dependencyGroup", "direct")?,
            subject: role(spec, "dependency", "subject")?,
            depends_on: role(spec, "dependency", "dependsOn")?,
            id: field(spec, "package", "id")?,
            rewrite,
            flags: spec
                .kinds
                .iter()
                .map(|kind| Some((flag(kind, "unresolved")?, flag(kind, "incomplete")?)))
                .collect(),
        })
    }
}

// A producer's workspace's members and the dependencies it reaches, ascending
// unless read in another order, each dependency's index in the readable form its
// index among them.
struct Prepared {
    producer: i32,
    at: i32,
    members: Arc<[i32]>,
    keys: HashMap<i32, Symbol>,
    root: Symbol,
    order: Arc<[i32]>,
    // Where read in another order: each dependency with its index, by dependency.
    read: Option<Box<[(i32, u32)]>>,
}

impl Prepared {
    fn local(&self, dependency: i32) -> Done<u32> {
        let at = match &self.read {
            Some(read) => read
                .binary_search_by_key(&dependency, |&(dependency, _)| dependency)
                .ok()
                .map(|at| read[at].1),
            None => self
                .order
                .binary_search(&dependency)
                .ok()
                .map(|at| at as u32),
        };
        match at {
            Some(at) => Ok(at),
            None => error(format!(
                "Dependency {dependency} is not in workspace {}",
                self.at
            )),
        }
    }

    fn locals<T: FromIterator<u32>>(&self, dependencies: &[i32]) -> Done<T> {
        dependencies
            .iter()
            .map(|&dependency| self.local(dependency))
            .collect()
    }

    fn ascending(&self, dependencies: &[i32]) -> Done<Arc<[u32]>> {
        if self.read.is_none() {
            return self.locals(dependencies);
        }
        let mut locals: Vec<u32> = self.locals(dependencies)?;
        locals.sort_unstable();
        Ok(locals.into())
    }

    fn by_index(&self, dependencies: Arc<[i32]>) -> Done<Arc<[i32]>> {
        if self.read.is_none() {
            return Ok(dependencies);
        }
        let mut keyed = dependencies
            .iter()
            .map(|&dependency| Ok((self.local(dependency)?, dependency)))
            .collect::<Done<Vec<(u32, i32)>>>()?;
        keyed.sort_unstable();
        Ok(keyed
            .into_iter()
            .map(|(_, dependency)| dependency)
            .collect())
    }
}

fn same_positions(written: &[i32], read: &[i32]) -> bool {
    written.len() == read.len()
        && (written == read || {
            let mut sorted = read.to_vec();
            sorted.sort_unstable();
            sorted == written
        })
}

// Where a producer's package values go: on its first object of the package,
// by workspace and the member or dependency holding it.
struct Placement {
    producer: i32,
    placed: HashMap<(i32, i32), i32>,
}

/// What a readable form's writer keeps between lines.
struct State {
    spec: Arc<Spec>,
    numbering: Arc<Numbering>,
    records: Arc<Records>,
    order: Vec<i32>,
    kinds: Kinds,
    keyed: Vec<Vec<Keyed>>,
    plans: Vec<Box<[Planned]>>,
    declarations: Arc<[JsonPart]>,
    producers: Arc<[i32]>,
    reached_in: Vec<u32>,
    turn: u32,
    prepared: Option<Arc<Prepared>>,
    // The orders a readable form read listed its records in, by position.
    read: ReadOrder,
    placement: Option<Arc<Placement>>,
    nodes: Vec<i32>,
    // The numbering the overlays loaded beneath the values held were read in.
    beneath: Option<Arc<Numbering>>,
    near: Vec<Near>,
}

// The loaded values of one kind's subjects under the scope last asked: each
// keyed overlay's subjects by last node, ascending, with the range of their values.
#[derive(Default)]
struct Near {
    known: bool,
    scope: Vec<i32>,
    positions: Vec<i32>,
    lasts: Vec<Vec<(i32, u32, u32)>>,
    values: Vec<Id>,
}

/// A readable form's text (§3a), written a line at a time from a store and
/// the values held on it, which must not change until it ends.
pub struct ReadableText {
    state: State,
    root: Arc<[(&'static str, Part)]>,
    layout: Layout<Name, Part>,
    cutter: Cutter,
}

fn namespaced(name: &str) -> Option<(&str, &str)> {
    name.split_once('.')
}

fn declaration_record(declared: &Declared, position: impl Fn(&Declared) -> usize) -> Json {
    let mut members = known_members(
        &declared.name,
        &declared.subject,
        declared.repeatable,
        declared.shared,
        &declared.value,
    );
    let mut uses: Vec<usize> = declared.uses.iter().map(|used| position(used)).collect();
    uses.sort_unstable();
    if !uses.is_empty() {
        members.push((
            "uses".to_string(),
            Json::Array(uses.into_iter().map(|at| Json::Number(at as f64)).collect()),
        ));
    }
    Json::Object(members)
}

impl Held {
    /// The readable form of the store and the values held, and those `beneath`
    /// where none held stand for them (§3a), written as it is read. Refuses
    /// values of subjects the document has no path for, as a document's
    /// writer does, and a registry naming an overlay as another's namespace.
    /// Charges the trees it reads to find the subjects to `meter`. Lists
    /// producers, packages and a workspace's dependencies as `read` lists the
    /// same ones.
    pub fn readable(
        &mut self,
        store: &mut Store,
        meter: TreeMeter,
        beneath: Option<Beneath>,
        read: Option<ReadOrder>,
    ) -> Read<(ReadableText, f64)> {
        self.writable(store)?;
        let mut beneath = beneath.filter(|beneath| !beneath.overlays.is_empty());
        if let Some(beneath) = &beneath {
            self.refuse_unpaired(beneath.loaded, beneath.overlays)?;
        }
        let below = beneath.as_mut().map(|beneath| Below {
            overlays: &beneath.loaded.overlays,
            trees: RefCell::new(&mut beneath.loaded.trees),
            numbering: beneath.numbering,
            pairs: beneath.overlays,
        });
        let paired = |at: usize| below.as_ref().and_then(|below| below.paired(at));
        let numbering = store.canonical_numbering(store.size())?;
        let records = store.prefix(store.size())?.numbered_records(&numbering)?;
        let spec = store.shared_spec().clone();
        let order: Vec<i32> = numbering.order(&spec).collect();
        let kinds = Kinds::of(&spec)?;
        let owners = self.owners();
        let keys: Vec<usize> = owners
            .all()
            .iter()
            .enumerate()
            .filter(|&(at, owner)| {
                matches!(owner.spec, Declaration::Overlay { written: true, .. })
                    && (self.size(at) > 0 || paired(at).is_some())
            })
            .map(|(at, _)| at)
            .collect();
        let placed = place(
            keys.iter()
                .filter_map(|&at| owners.all()[at].declared.clone()),
            &spec.declarations,
        );
        let declarations: Arc<[JsonPart]> = placed
            .declared
            .iter()
            .map(|declared| {
                JsonPart::from(&declaration_record(declared, |used| placed.position(used)))
            })
            .collect();
        let mut declared_names: HashMap<&str, usize> = HashMap::default();
        for &at in &keys {
            let owner = &owners.all()[at];
            if owner.declared.is_some() {
                *declared_names.entry(&owner.name).or_default() += 1;
            }
        }
        let mut named: Vec<&str> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::default();
        let registered = owners.all().iter().filter(|owner| owner.registered);
        for name in registered
            .map(|owner| owner.name.as_str())
            .chain(keys.iter().map(|&at| owners.all()[at].name.as_str()))
        {
            if seen.insert(name) {
                named.push(name);
            }
        }
        for name in &named {
            if let Some((namespace, _)) = namespaced(name)
                && seen.contains(namespace)
            {
                return Ok(error(format!(
                    "Overlay {namespace} is named as the namespace of {name}, so a readable form cannot group them"
                ))?);
            }
        }
        // By subject kind, in the order the keys first name it.
        let mut by_kind: Vec<(&str, Vec<Keyed>)> = Vec::new();
        for &at in &keys {
            let owner = &owners.all()[at];
            let Declaration::Overlay {
                subject,
                repeatable,
                ..
            } = &owner.spec
            else {
                continue;
            };
            let key = match &owner.declared {
                Some(declared)
                    if owners.built_ins.get(&owner.name).is_some()
                        || declared_names[owner.name.as_str()] > 1 =>
                {
                    format!("{}#{}", owner.name, placed.position(declared))
                }
                _ => owner.name.clone(),
            };
            let (namespace, name) = match namespaced(&key) {
                Some((namespace, member)) => (Some(namespace.into()), member.into()),
                None => (None, key.as_str().into()),
            };
            let keyed = Keyed {
                overlay: at,
                loaded: paired(at).map(|(loaded, _)| loaded),
                repeatable: *repeatable,
                namespace,
                name,
            };
            match by_kind.iter_mut().find(|(kind, _)| kind == subject) {
                Some((_, overlays)) => overlays.push(keyed),
                None => by_kind.push((subject, vec![keyed])),
            }
        }
        let graph = Graph::new(&spec, records.clone());
        let mut trees = Trees::new(spec.clone(), graph, meter);
        let in_step = below
            .as_ref()
            .is_some_and(|below| below.in_step(&numbering));
        let (mut nodes, mut claims) = (Vec::new(), Vec::new());
        for (kind, overlays) in &by_kind {
            let mut written = vec![0usize; overlays.len()];
            let mut loading = Vec::with_capacity(overlays.len());
            for keyed in overlays {
                loading.push(match (&below, keyed.loaded) {
                    (Some(below), Some(at)) => {
                        let overlay = &below.overlays[at];
                        let shadowed = self.shadowed(keyed.overlay, overlay, below)?;
                        Some(Loading::new(overlay, below, &order, in_step, shadowed))
                    }
                    _ => None,
                });
            }
            trees.for_each(kind, &mut |path| {
                nodes.clear();
                nodes.extend(path.iter().map(|&position| order[position as usize]));
                let each = overlays.iter().zip(written.iter_mut()).zip(&mut loading);
                for ((keyed, count), loading) in each {
                    match loading {
                        _ if self.holds(keyed.overlay, &nodes) => {
                            *count += 1;
                            if let Some(loading) = loading {
                                loading.stand_for(path);
                            }
                        }
                        Some(loading) => {
                            claims.clear();
                            loading.value(path, &mut claims)?;
                        }
                        None => {}
                    }
                }
                Ok(())
            })?;
            let each = overlays.iter().zip(&written).zip(&loading);
            for ((keyed, count), loading) in each {
                let unmatched = self.size(keyed.overlay) - count
                    + loading.as_ref().map_or(0, Loading::unmatched);
                if unmatched > 0 {
                    let owners = self.owners();
                    return Ok(error(format!(
                        "Overlay {} has {unmatched} values for subjects the document has no {kind} for",
                        owners.written(&owners.all()[keyed.overlay].key),
                    ))?);
                }
            }
        }
        let reads = trees.meter.used;
        drop(trees);
        let mut keyed: Vec<Vec<Keyed>> = KIND_NAMES.iter().map(|_| Vec::new()).collect();
        for (kind, overlays) in by_kind {
            if let Some(at) = KIND_NAMES.iter().position(|name| *name == kind) {
                keyed[at] = overlays;
            }
        }
        let mut producers: Arc<[i32]> = (0..records.size as i32)
            .filter(|&at| records.kind_of(at) == kinds.producer)
            .collect();
        // A node not numbered is not in the graph written, so no order of it is.
        let read = read.and_then(|read| read.positioned(&numbering));
        if let Some(read) = &read
            && same_positions(&producers, &read.producers)
        {
            producers = read.producers.as_slice().into();
        }
        let size = records.size;
        let mut state = State {
            spec,
            numbering,
            records,
            order,
            kinds,
            plans: keyed.iter().map(|keyed| plan(keyed)).collect(),
            keyed,
            declarations,
            producers,
            reached_in: vec![0; size],
            turn: 0,
            prepared: None,
            read: read.unwrap_or_default(),
            placement: None,
            nodes,
            beneath: beneath.as_ref().map(|beneath| beneath.numbering.clone()),
            near: KIND_NAMES.iter().map(|_| Near::default()).collect(),
        };
        let root = Writing {
            state: &mut state,
            held: self,
            loaded: beneath.map(|beneath| beneath.loaded),
        }
        .root()?;
        let object = root
            .iter()
            .map(|(name, part)| (Name::Static(name), part.clone()))
            .collect();
        Ok((
            ReadableText {
                state,
                root,
                layout: Layout::new(Part::Object(object)),
                cutter: Cutter::default(),
            },
            reads,
        ))
    }
}

impl ReadableText {
    /// The next piece: `size` UTF-16 code units, one fewer where a surrogate
    /// pair would straddle its end, or what is left at the end; none past it.
    pub fn next(
        &mut self,
        held: &mut Held,
        loaded: Option<&mut Loaded>,
        size: usize,
    ) -> Read<Option<String>> {
        let ReadableText {
            state,
            layout,
            cutter,
            ..
        } = self;
        let mut tree = Writing::new(state, held, loaded)?;
        cutter.next(size, |out| layout.advance(&mut tree, out))
    }

    /// The names of the readable form's own members, in order.
    pub fn members(&self) -> Vec<String> {
        self.root.iter().map(|(name, _)| name.to_string()).collect()
    }

    fn root_member(&self, name: &str) -> Option<&Part> {
        self.root
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, part)| part)
    }

    /// How many elements the readable form's member `name` lists; none for no list.
    pub fn length(
        &mut self,
        held: &mut Held,
        loaded: Option<&mut Loaded>,
        name: &str,
    ) -> Read<Option<usize>> {
        let Some(part) = self.root_member(name).cloned() else {
            return Ok(None);
        };
        let mut tree = Writing::new(&mut self.state, held, loaded)?;
        Ok(match tree.shape(&part, false)? {
            Shape::List(len) => Some(len),
            Shape::Object(_) | Shape::Scalar => None,
        })
    }

    /// The readable form's member `name`, or its element `at` where given, as
    /// `JSON.stringify` writes it; none where it has no such member or element.
    pub fn json(
        &mut self,
        held: &mut Held,
        loaded: Option<&mut Loaded>,
        name: &str,
        at: Option<usize>,
    ) -> Read<Option<String>> {
        let Some(part) = self.root_member(name).cloned() else {
            return Ok(None);
        };
        let mut tree = Writing::new(&mut self.state, held, loaded)?;
        let part = match at {
            None => part,
            Some(at) => match tree.shape(&part, false)? {
                Shape::List(len) if at < len => tree.member(&part, false, at)?.1,
                _ => return Ok(None),
            },
        };
        let mut out = String::new();
        compact(&mut tree, &part, false, &mut out)?;
        Ok(Some(out))
    }

    /// The readable form's digest, as `readable_digest` hashes it.
    pub fn digest(&mut self, held: &mut Held, loaded: Option<&mut Loaded>) -> Read<Hash> {
        let object = self
            .root
            .iter()
            .map(|(name, part)| (Name::Static(name), part.clone()))
            .collect();
        let mut tree = Writing::new(&mut self.state, held, loaded)?;
        readable_digest(&mut tree, &Part::Object(object))
    }

    /// The whole text left.
    pub fn text(&mut self, held: &mut Held, loaded: Option<&mut Loaded>) -> Read<String> {
        let ReadableText {
            state,
            layout,
            cutter,
            ..
        } = self;
        let mut tree = Writing::new(state, held, loaded)?;
        cutter.rest(|out| layout.advance(&mut tree, out))
    }
}

struct Writing<'a> {
    state: &'a mut State,
    held: &'a mut Held,
    // The overlays loaded beneath the values held, given where the text began with them.
    loaded: Option<&'a mut Loaded>,
}

impl<'a> Writing<'a> {
    fn new(
        state: &'a mut State,
        held: &'a mut Held,
        loaded: Option<&'a mut Loaded>,
    ) -> Read<Writing<'a>> {
        let loaded = match (&state.beneath, loaded) {
            (None, _) => None,
            (Some(_), Some(loaded)) => Some(loaded),
            (Some(_), None) => {
                return Ok(error(
                    "The text writes overlays loaded beneath the values held, which are not given",
                )?);
            }
        };
        Ok(Writing {
            state,
            held,
            loaded,
        })
    }

    fn pool(&self, layer: Layer) -> &Pool {
        match (layer, &self.loaded) {
            (Layer::Loaded, Some(loaded)) => &loaded.values,
            (Layer::Loaded, None) => {
                unreachable!("loaded values are read only with their overlays")
            }
            (Layer::Held, _) => self.held.pool(),
        }
    }
}

fn object(members: Vec<(Name, Part)>) -> Part {
    Part::Object(members.into())
}

impl Writing<'_> {
    fn root(&mut self) -> Read<Arc<[(&'static str, Part)]>> {
        let spec = &self.state.spec;
        let mut members = vec![
            ("spec", Part::Text(spec.name.as_str().into())),
            ("encoding", Part::Text("readable".into())),
            ("version", Part::Int(spec.version as u64)),
        ];
        if !self.state.declarations.is_empty() {
            members.push(("declarations", Part::Declarations));
        }
        members.push(("producers", Part::Producers));
        let mut packages = self.subjects(Kind::Package, &[])?;
        let read = std::mem::take(&mut self.state.read.packages);
        if same_positions(&packages, &read) {
            packages = read.into();
        }
        // Not kept through the text: the packages, written last, read them again.
        self.state.near[Kind::Package as usize] = Near::default();
        if !packages.is_empty() {
            members.push(("packages", Part::Packages(packages)));
        }
        Ok(members.into())
    }

    fn string(&self, at: i32, column: usize) -> Option<Symbol> {
        self.state.records.symbol(at, column)
    }

    fn required(&self, at: i32, column: usize, field: &str) -> Done<Symbol> {
        match self.string(at, column) {
            Some(text) => Ok(text),
            None => error(format!("Record {at} has no {field}")),
        }
    }

    fn targets(&self, at: i32, slot: usize) -> &[i32] {
        self.state.records.list(at, slot)
    }

    fn target(&self, at: i32, slot: usize) -> Done<i32> {
        match self.targets(at, slot).first() {
            Some(&target) => Ok(target),
            None => error(format!("Record {at} has no edge in slot {slot}")),
        }
    }

    fn member_package(&self, member: i32) -> Option<i32> {
        self.targets(member, self.state.kinds.member_package)
            .first()
            .copied()
    }

    fn dependency_package(&self, dependency: i32) -> Option<i32> {
        let target = *self.targets(dependency, self.state.kinds.subject).first()?;
        (self.state.records.kind_of(target) == self.state.kinds.package).then_some(target)
    }

    // `unresolved` and `incomplete` as the record's form gives them (§3 Listed).
    fn list_flags(&self, at: i32, members: &mut Vec<(Name, Part)>) {
        let records = &self.state.records;
        let kind = records.kind_of(at);
        let Some((unresolved, incomplete)) = usize::try_from(kind)
            .ok()
            .and_then(|kind| self.state.kinds.flags.get(kind).copied().flatten())
        else {
            return;
        };
        let form = records.form_of(at).unwrap_or(0);
        let spec = &self.state.spec;
        if !spec.form_has(kind, form, unresolved) {
            return;
        }
        members.push((Name::Static("unresolved"), Part::True));
        if spec.form_has(kind, form, incomplete) {
            members.push((Name::Static("incomplete"), Part::True));
        }
    }

    fn nodes(&mut self, path: &[i32]) {
        let state = &mut *self.state;
        state.nodes.clear();
        state
            .nodes
            .extend(path.iter().map(|&position| state.order[position as usize]));
    }

    // The subjects of `kind` under `path` with a value, by their last position, ascending.
    fn subjects(&mut self, kind: Kind, path: &[i32]) -> Read<Arc<[i32]>> {
        self.nodes(path);
        let mut lasts: Vec<i32> = Vec::new();
        for keyed in &self.state.keyed[kind as usize] {
            lasts.extend(self.held.lasts_under(keyed.overlay, &self.state.nodes));
        }
        self.near(kind, path.len())?;
        for loaded in &self.state.near[kind as usize].lasts {
            lasts.extend(loaded.iter().map(|&(last, ..)| last));
        }
        let mut positions = lasts
            .into_iter()
            .map(|node| self.position(node))
            .collect::<Done<Vec<i32>>>()?;
        positions.sort_unstable();
        positions.dedup();
        Ok(positions.into())
    }

    fn position(&self, node: i32) -> Done<i32> {
        match self.state.numbering.position(node) {
            Some(at) => Ok(at as i32),
            None => error(format!("Node {node} is not numbered")),
        }
    }

    // The loaded values of `kind`'s subjects under the first `length` nodes asked, kept in `near`.
    fn near(&mut self, kind: Kind, length: usize) -> Read<()> {
        let State {
            nodes,
            keyed,
            beneath,
            near,
            ..
        } = &mut *self.state;
        let (Some(numbering), Some(loaded)) = (beneath, self.loaded.as_deref_mut()) else {
            return Ok(());
        };
        let (keyed, near, scope) = (
            &keyed[kind as usize],
            &mut near[kind as usize],
            &nodes[..length],
        );
        if (near.known && near.scope == scope) || keyed.iter().all(|keyed| keyed.loaded.is_none()) {
            return Ok(());
        }
        near.known = false;
        near.values.clear();
        near.lasts.resize_with(keyed.len(), Vec::new);
        near.lasts.iter_mut().for_each(Vec::clear);
        let positions = &mut near.positions;
        if numbering.positions_of(scope.iter().copied(), positions) {
            let spec = loaded.trees.spec().clone();
            for (keyed, lasts) in keyed.iter().zip(&mut near.lasts) {
                let Some(at) = keyed.loaded else {
                    continue;
                };
                let (values, mut unnumbered) = (&mut near.values, None);
                loaded.each_under(at, positions, &mut |last, found| match numbering
                    .node(&spec, last as usize)
                {
                    Some(node) => {
                        let start = values.len() as u32;
                        values.extend_from_slice(found);
                        lasts.push((node, start, values.len() as u32));
                    }
                    None => unnumbered = Some(last),
                })?;
                if let Some(last) = unnumbered {
                    return Ok(error(format!("No node at position {last}"))?);
                }
                lasts.sort_unstable_by_key(|&(node, ..)| node);
            }
        }
        near.scope.clear();
        near.scope.extend_from_slice(scope);
        near.known = true;
        Ok(())
    }

    // A subject's values: `overlays` and `claims`, each where it has members.
    fn values(&mut self, kind: Kind, path: &[i32], members: &mut Vec<(Name, Part)>) -> Read<()> {
        self.nodes(path);
        self.near(kind, path.len() - 1)?;
        let (mut found, mut claimed) = (Vec::new(), Vec::new());
        for planned in &self.state.plans[kind as usize] {
            match planned {
                Planned::Value(at) => self.value_of(kind, *at, &mut found, &mut claimed),
                Planned::Space(name, space) => {
                    let (mut found_in, mut claimed_in) = (Vec::new(), Vec::new());
                    for &at in space {
                        self.value_of(kind, at, &mut found_in, &mut claimed_in);
                    }
                    if !found_in.is_empty() {
                        found.push((Name::Shared(name.clone()), object(found_in)));
                    }
                    if !claimed_in.is_empty() {
                        claimed.push((Name::Shared(name.clone()), object(claimed_in)));
                    }
                }
            }
        }
        if !found.is_empty() {
            members.push((Name::Static("overlays"), object(found)));
        }
        if !claimed.is_empty() {
            members.push((Name::Static("claims"), object(claimed)));
        }
        Ok(())
    }

    // The subject's values of `kind`'s keyed overlay `at`: those held, else those loaded.
    fn value_of(
        &self,
        kind: Kind,
        at: usize,
        found: &mut Vec<(Name, Part)>,
        claimed: &mut Vec<(Name, Part)>,
    ) {
        let keyed = &self.state.keyed[kind as usize][at];
        let nodes = &self.state.nodes;
        let held = self.held.values(keyed.overlay, nodes);
        let (layer, values) = match &held {
            Some(values) => (Layer::Held, values.as_slice()),
            None => {
                let near = &self.state.near[kind as usize];
                let (Some(last), Some(lasts)) = (nodes.last(), near.lasts.get(at)) else {
                    return;
                };
                let Ok(found) = lasts.binary_search_by_key(last, |&(node, ..)| node) else {
                    return;
                };
                let (_, start, end) = lasts[found];
                (Layer::Loaded, &near.values[start as usize..end as usize])
            }
        };
        let claims = !keyed.repeatable && values.len() > 1;
        let part = if keyed.repeatable || claims {
            Part::Values(layer, values.into())
        } else {
            Part::Value(layer, values[0])
        };
        define(if claims { claimed } else { found }, &keyed.name, part);
    }
}

// A plan keeps keys that repeat side by side, and a later one's value replaces the earlier's.
fn define(into: &mut Vec<(Name, Part)>, name: &Arc<str>, part: Part) {
    if let Some((Name::Shared(last), held)) = into.last_mut()
        && last == name
    {
        *held = part;
        return;
    }
    into.push((Name::Shared(name.clone()), part));
}

// A kind's overlays, by index in its keyed ones, in the order a subject writes
// their values: by key in code-unit order, a namespace's members likewise
// within its object.
enum Planned {
    Value(usize),
    Space(Arc<str>, Vec<usize>),
}

impl Planned {
    fn name<'k>(&'k self, keyed: &'k [Keyed]) -> &'k str {
        match self {
            Planned::Value(at) => &keyed[*at].name,
            Planned::Space(name, _) => name,
        }
    }
}

fn plan(keyed: &[Keyed]) -> Box<[Planned]> {
    let mut plan: Vec<Planned> = Vec::new();
    for (at, overlay) in keyed.iter().enumerate() {
        let Some(namespace) = &overlay.namespace else {
            plan.push(Planned::Value(at));
            continue;
        };
        let space = plan.iter_mut().find_map(|planned| match planned {
            Planned::Space(name, space) if name == namespace => Some(space),
            _ => None,
        });
        match space {
            Some(space) => space.push(at),
            None => plan.push(Planned::Space(namespace.clone(), vec![at])),
        }
    }
    for planned in &mut plan {
        if let Planned::Space(_, space) = planned {
            space.sort_by(|&x, &y| compare_code_units(&keyed[x].name, &keyed[y].name));
        }
    }
    plan.sort_by(|x, y| compare_code_units(x.name(keyed), y.name(keyed)));
    plan.into()
}

impl Writing<'_> {
    // A slot's targets, a set's ascending.
    fn listed(&self, at: i32, slot: usize) -> Arc<[i32]> {
        let records = &self.state.records;
        let targets = records.list(at, slot);
        let set = usize::try_from(records.kind_of(at))
            .ok()
            .and_then(|kind| self.state.spec.kinds[kind].arities.get(slot))
            .is_some_and(|arity| *arity == Arity::Set);
        if set && !targets.is_sorted() {
            let mut sorted = targets.to_vec();
            sorted.sort_unstable();
            return sorted.into();
        }
        targets.into()
    }

    // What a group's replacements rewrite, each `from` to its `to`, the last pair for a `from` winning.
    fn rewrites(&self, group: i32) -> Done<Vec<(i32, i32)>> {
        let Rewrite { slot, from, to } = self.state.kinds.rewrite;
        let mut pairs: Vec<(i32, i32)> = Vec::new();
        for &pair in self.state.records.list(group, slot) {
            let (from, to) = (self.target(pair, from)?, self.target(pair, to)?);
            match pairs.iter_mut().find(|(known, _)| *known == from) {
                Some(found) => found.1 = to,
                None => pairs.push((from, to)),
            }
        }
        Ok(pairs)
    }

    // The dependencies a workspace's members' groups and its `unreached` reach, ascending.
    fn reached(&mut self, workspace: i32, members: &[i32]) -> Done<Vec<i32>> {
        self.state.turn += 1;
        let turn = self.state.turn;
        let mut reached: Vec<i32> = Vec::new();
        let reach = |state: &mut State, reached: &mut Vec<i32>, dependencies: &[i32]| {
            for &dependency in dependencies {
                let mark = &mut state.reached_in[dependency as usize];
                if *mark != turn {
                    *mark = turn;
                    reached.push(dependency);
                }
            }
        };
        let kinds = &self.state.kinds;
        let (unreached, groups, direct) = (kinds.unreached, kinds.groups, kinds.direct);
        let roots = self.listed(workspace, unreached);
        reach(self.state, &mut reached, &roots);
        for &member in members {
            for &group in self.listed(member, groups).iter() {
                let direct = self.listed(group, direct);
                reach(self.state, &mut reached, &direct);
                for (from, to) in self.rewrites(group)? {
                    reach(self.state, &mut reached, &[from, to]);
                }
            }
        }
        let mut next = 0;
        while next < reached.len() {
            let below = self.listed(reached[next], self.state.kinds.depends_on);
            reach(self.state, &mut reached, &below);
            next += 1;
        }
        reached.sort_unstable();
        Ok(reached)
    }

    fn prepare(&mut self, producer: i32, workspace: i32) -> Done<Arc<Prepared>> {
        if let Some(prepared) = &self.state.prepared
            && prepared.at == workspace
            && (prepared.producer == producer
                || self.state.read.dependencies(prepared.producer, workspace)
                    == self.state.read.dependencies(producer, workspace))
        {
            return Ok(prepared.clone());
        }
        let members = self.listed(workspace, self.state.kinds.members);
        let mut keys: HashMap<i32, Symbol> = HashMap::default();
        for &member in members.iter() {
            keys.insert(member, self.required(member, self.state.kinds.key, "key")?);
        }
        let Some(root) = keys
            .get(&self.target(workspace, self.state.kinds.root)?)
            .cloned()
        else {
            return error(format!(
                "W3: workspace {workspace}'s root is not its member"
            ));
        };
        let mut order = self.reached(workspace, &members)?;
        let mut read = None;
        if let Some(listed) = self.state.read.dependencies(producer, workspace)
            && listed != order
        {
            let mut by_dependency: Box<[(i32, u32)]> = listed
                .iter()
                .enumerate()
                .map(|(at, &dependency)| (dependency, at as u32))
                .collect();
            by_dependency.sort_unstable();
            if by_dependency
                .iter()
                .map(|&(dependency, _)| dependency)
                .eq(order.iter().copied())
            {
                order = listed.to_vec();
                read = Some(by_dependency);
            }
        }
        let prepared = Arc::new(Prepared {
            producer,
            at: workspace,
            members,
            keys,
            root,
            order: order.into(),
            read,
        });
        self.state.prepared = Some(prepared.clone());
        Ok(prepared)
    }

    // The package each member or dependency of a producer's workspaces holds
    // the producer's values of, where it has any.
    fn placement(&mut self, producer: i32) -> Read<Arc<Placement>> {
        if let Some(placement) = &self.state.placement
            && placement.producer == producer
        {
            return Ok(placement.clone());
        }
        let valued: HashSet<i32> = self
            .subjects(Kind::ProducerPackage, &[producer])?
            .iter()
            .copied()
            .collect();
        let mut placed = HashMap::default();
        if !valued.is_empty() {
            // Placing walks every workspace; the one being written is kept prepared.
            let writing = self.state.prepared.clone();
            let mut seen: HashSet<i32> = HashSet::default();
            for &workspace in self.listed(producer, self.state.kinds.workspaces).iter() {
                let prepared = self.prepare(producer, workspace)?;
                let held = prepared
                    .members
                    .iter()
                    .map(|&member| (self.member_package(member), member))
                    .chain(
                        prepared
                            .order
                            .iter()
                            .map(|&dependency| (self.dependency_package(dependency), dependency)),
                    );
                for (package, node) in held {
                    let Some(package) = package else {
                        continue;
                    };
                    if seen.insert(package) && valued.contains(&package) {
                        placed.insert((workspace, node), package);
                    }
                }
            }
            self.state.prepared = writing;
        }
        let placement = Arc::new(Placement { producer, placed });
        self.state.placement = Some(placement.clone());
        Ok(placement)
    }

    // `{ id, overlays?, claims? }`: a package with its producer's values where this object holds them.
    fn package(&mut self, path: &[i32], node: i32, package: i32) -> Read<Part> {
        let mut members = vec![(
            Name::Static("id"),
            Part::String(self.required(package, self.state.kinds.id, "id")?),
        )];
        let [producer, workspace, ..] = *path else {
            return Ok(error("A package object is under a workspace")?);
        };
        if let Some(&placed) = self.placement(producer)?.placed.get(&(workspace, node)) {
            self.values(Kind::ProducerPackage, &[producer, placed], &mut members)?;
        }
        Ok(object(members))
    }

    fn producer(&mut self, at: i32) -> Read<Part> {
        let kinds = &self.state.kinds;
        let (tool, source, run) = (kinds.tool, kinds.source, kinds.run);
        let mut members = vec![(
            Name::Static("tool"),
            Part::String(self.required(at, tool, "tool")?),
        )];
        if let Some(source) = self.string(at, source) {
            members.push((Name::Static("source"), Part::String(source)));
        }
        if let Some(run) = self.string(at, run) {
            members.push((Name::Static("run"), Part::String(run)));
        }
        let workspaces = self.listed(at, self.state.kinds.workspaces);
        members.push((
            Name::Static("workspaces"),
            Part::Workspaces {
                producer: at,
                workspaces,
            },
        ));
        self.values(Kind::Producer, &[at], &mut members)?;
        Ok(object(members))
    }

    fn workspace(&mut self, producer: i32, at: i32) -> Read<Part> {
        let path: Arc<[i32]> = [producer, at].into();
        let prepared = self.prepare(producer, at)?;
        let unreached = prepared.ascending(&self.listed(at, self.state.kinds.unreached))?;
        let mut members = vec![
            (Name::Static("root"), Part::String(prepared.root)),
            (
                Name::Static("members"),
                Part::Members {
                    path: path.clone(),
                    members: prepared.members.clone(),
                },
            ),
        ];
        if !prepared.order.is_empty() {
            members.push((
                Name::Static("dependencies"),
                Part::Dependencies {
                    path: path.clone(),
                    order: prepared.order.clone(),
                },
            ));
        }
        if !unreached.is_empty() {
            members.push((Name::Static("unreached"), Part::Ints(unreached)));
        }
        self.values(Kind::Workspace, &path, &mut members)?;
        Ok(object(members))
    }

    fn workspace_member(&mut self, path: &[i32], at: i32) -> Read<Part> {
        let path: Arc<[i32]> = [path, &[at]].concat().into();
        let mut members = vec![(
            Name::Static("key"),
            Part::String(self.required(at, self.state.kinds.key, "key")?),
        )];
        if let Some(package) = self.member_package(at) {
            members.push((Name::Static("package"), self.package(&path, at, package)?));
        }
        let groups = self.listed(at, self.state.kinds.groups);
        if !groups.is_empty() {
            members.push((
                Name::Static("dependencyGroups"),
                Part::Groups {
                    path: path.clone(),
                    groups,
                },
            ));
        }
        self.values(Kind::Member, &path, &mut members)?;
        let lasts = self.subjects(Kind::MemberDependency, &path)?;
        let lasts = self.prepare(path[0], path[1])?.by_index(lasts)?;
        if !lasts.is_empty() {
            members.push((
                Name::Static("dependencies"),
                Part::Subjects {
                    kind: Kind::MemberDependency,
                    path,
                    lasts,
                },
            ));
        }
        Ok(object(members))
    }

    fn group(&mut self, path: &[i32], at: i32) -> Read<Part> {
        let path: Arc<[i32]> = [path, &[at]].concat().into();
        let prepared = self.prepare(path[0], path[1])?;
        let mut members = vec![(
            Name::Static("name"),
            Part::String(self.required(at, self.state.kinds.name, "name")?),
        )];
        self.list_flags(at, &mut members);
        let direct: Arc<[u32]> = prepared.locals(&self.listed(at, self.state.kinds.direct))?;
        if !direct.is_empty() {
            members.push((Name::Static("direct"), Part::Ints(direct)));
        }
        let mut replacements = self
            .rewrites(at)?
            .into_iter()
            .map(|(from, to)| Ok((prepared.local(from)?, prepared.local(to)?)))
            .collect::<Done<Vec<(u32, u32)>>>()?;
        replacements.sort_by_key(|&(from, _)| from);
        if !replacements.is_empty() {
            members.push((
                Name::Static("replacements"),
                Part::Replacements(replacements.into()),
            ));
        }
        self.values(Kind::Group, &path, &mut members)?;
        let lasts = prepared.by_index(self.subjects(Kind::Use, &path)?)?;
        if !lasts.is_empty() {
            members.push((
                Name::Static("uses"),
                Part::Subjects {
                    kind: Kind::Use,
                    path,
                    lasts,
                },
            ));
        }
        Ok(object(members))
    }

    fn dependency(&mut self, path: &[i32], at: i32) -> Read<Part> {
        let workspace = path[1];
        let prepared = self.prepare(path[0], workspace)?;
        let depends_on = prepared.ascending(&self.listed(at, self.state.kinds.depends_on))?;
        let mut members = Vec::new();
        match self.dependency_package(at) {
            Some(package) => {
                members.push((Name::Static("package"), self.package(path, at, package)?));
            }
            None => {
                let member = self.target(at, self.state.kinds.subject)?;
                let Some(key) = prepared.keys.get(&member) else {
                    return Ok(error(format!(
                        "W3b: dependency {at} names member {member}, not of workspace {workspace}"
                    ))?);
                };
                members.push((Name::Static("member"), Part::String(*key)));
            }
        }
        self.list_flags(at, &mut members);
        if !depends_on.is_empty() {
            members.push((Name::Static("dependsOn"), Part::Ints(depends_on)));
        }
        Ok(object(members))
    }

    // `{ dependency, overlays?, claims? }`: a use's or member dependency's values.
    fn dependency_values(&mut self, kind: Kind, path: &[i32], last: i32) -> Read<Part> {
        let prepared = self.prepare(path[0], path[1])?;
        let mut members = vec![(
            Name::Static("dependency"),
            Part::Int(u64::from(prepared.local(last)?)),
        )];
        self.values(kind, &[path, &[last]].concat(), &mut members)?;
        Ok(object(members))
    }

    fn package_values(&mut self, package: i32) -> Read<Part> {
        let id = self.required(package, self.state.kinds.id, "id")?;
        let mut members = vec![(
            Name::Static("package"),
            object(vec![(Name::Static("id"), Part::String(id))]),
        )];
        self.values(Kind::Package, &[package], &mut members)?;
        Ok(object(members))
    }
}

impl Tree for Writing<'_> {
    type Name = Name;
    type Part = Part;

    fn name<'n>(&'n self, name: &'n Name) -> &'n str {
        match name {
            Name::Static(name) => name,
            Name::Shared(name) => name,
            Name::Value(layer, symbol) => self.pool(*layer).name(*symbol),
        }
    }

    fn canonical(&mut self, part: &Part, out: &mut String) -> bool {
        let Part::Value(layer, id) = part else {
            return false;
        };
        self.pool(*layer).write(*id, out);
        true
    }

    fn shape(&mut self, part: &Part, _: bool) -> Read<Shape> {
        Ok(match part {
            Part::Int(_) | Part::True | Part::Text(_) | Part::String(_) => Shape::Scalar,
            Part::Value(layer, id) => {
                let pool = self.pool(*layer);
                match pool.view(*id) {
                    View::Array(elements) => Shape::List(elements.len()),
                    View::Object(members) => Shape::Object(pool.present_count(members)),
                    _ => Shape::Scalar,
                }
            }
            Part::Json(json) => json.shape(),
            Part::Object(members) => Shape::Object(members.len()),
            Part::Values(_, values) => Shape::List(values.len()),
            Part::Ints(values) => Shape::List(values.len()),
            Part::Declarations => Shape::List(self.state.declarations.len()),
            Part::Producers => Shape::List(self.state.producers.len()),
            Part::Packages(packages) => Shape::List(packages.len()),
            Part::Workspaces { workspaces, .. } => Shape::List(workspaces.len()),
            Part::Members { members, .. } => Shape::List(members.len()),
            Part::Dependencies { order, .. } => Shape::List(order.len()),
            Part::Groups { groups, .. } => Shape::List(groups.len()),
            Part::Replacements(pairs) => Shape::List(pairs.len()),
            Part::Subjects { lasts, .. } => Shape::List(lasts.len()),
        })
    }

    fn scalar(&mut self, part: &Part, out: &mut String) {
        match part {
            Part::Int(value) => out.push_str(itoa::Buffer::new().format(*value)),
            Part::True => out.push_str("true"),
            Part::Text(text) => write_string(text, out),
            Part::String(symbol) => write_string(self.state.records.resolve(*symbol), out),
            Part::Value(layer, id) => self.pool(*layer).write(*id, out),
            Part::Json(json) => json.scalar(out),
            _ => unreachable!("only a scalar is written whole"),
        }
    }

    fn member(&mut self, part: &Part, sorted: bool, at: usize) -> Read<(Option<Name>, Part)> {
        let element = match part {
            Part::Value(layer, id) => {
                let pool = self.pool(*layer);
                return Ok(match pool.view(*id) {
                    View::Array(elements) => (
                        None,
                        Part::Value(
                            *layer,
                            elements.get(at).expect("an element is asked by its index"),
                        ),
                    ),
                    View::Object(members) => {
                        let (name, member) = pool
                            .present_at(members, at)
                            .expect("a member is asked by its index");
                        (Some(Name::Value(*layer, name)), Part::Value(*layer, member))
                    }
                    _ => unreachable!("a scalar has no members"),
                });
            }
            Part::Json(json) => {
                let (name, member) = json.member(sorted, at);
                return Ok((name.map(Name::Shared), Part::Json(member)));
            }
            Part::Object(members) => {
                let (name, member) = &members[at];
                return Ok((Some(name.clone()), member.clone()));
            }
            Part::Values(layer, values) => Part::Value(*layer, values[at]),
            Part::Ints(values) => Part::Int(u64::from(values[at])),
            Part::Declarations => Part::Json(self.state.declarations[at].clone()),
            Part::Producers => self.producer(self.state.producers[at])?,
            Part::Packages(packages) => self.package_values(packages[at])?,
            Part::Workspaces {
                producer,
                workspaces,
            } => self.workspace(*producer, workspaces[at])?,
            Part::Members { path, members } => self.workspace_member(path, members[at])?,
            Part::Dependencies { path, order } => self.dependency(path, order[at])?,
            Part::Groups { path, groups } => self.group(path, groups[at])?,
            Part::Replacements(pairs) => {
                let (from, to) = pairs[at];
                object(vec![
                    (Name::Static("from"), Part::Int(u64::from(from))),
                    (Name::Static("to"), Part::Int(u64::from(to))),
                ])
            }
            Part::Subjects { kind, path, lasts } => {
                self.dependency_values(*kind, path, lasts[at])?
            }
            Part::Int(_) | Part::True | Part::Text(_) | Part::String(_) => {
                unreachable!("a scalar has no members")
            }
        };
        Ok((None, element))
    }
}

#[cfg(test)]
mod tests {
    use super::{Keyed, Name, Part, Planned, define, plan};

    fn keyed(overlay: usize, namespace: Option<&str>, name: &str) -> Keyed {
        Keyed {
            overlay,
            loaded: None,
            repeatable: false,
            namespace: namespace.map(Into::into),
            name: name.into(),
        }
    }

    fn written(members: &[(Name, Part)]) -> Vec<(String, u64)> {
        members
            .iter()
            .map(|member| match member {
                (Name::Shared(name), Part::Int(overlay)) => (name.to_string(), *overlay),
                _ => unreachable!("each member is a value"),
            })
            .collect()
    }

    #[test]
    fn writes_the_later_value_of_a_repeated_key() {
        let keyed = [
            keyed(0, None, "b"),
            keyed(1, Some("n"), "x"),
            keyed(2, None, "a"),
            keyed(3, Some("n"), "x"),
            keyed(4, None, "b"),
        ];
        let (mut values, mut space) = (Vec::new(), Vec::new());
        for planned in &plan(&keyed) {
            match planned {
                Planned::Value(at) => define(&mut values, &keyed[*at].name, Part::Int(*at as u64)),
                Planned::Space(_, members) => {
                    for &at in members {
                        define(&mut space, &keyed[at].name, Part::Int(at as u64));
                    }
                }
            }
        }
        assert_eq!(written(&values), [("a".into(), 2), ("b".into(), 4)]);
        assert_eq!(written(&space), [("x".into(), 3)]);
    }
}
