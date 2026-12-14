use std::cell::Cell;
use std::marker::PhantomData;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use serde::de::{DeserializeSeed, Deserializer, MapAccess};
use serde_json::value::RawValue;

use crate::graph::unknown::{Unknown, UnknownParts};
use crate::overlay::error::{OverlayError, Refusal};
use crate::overlay::write::held::Held;
use crate::readable::digest::Hash;
use crate::readable::graph::{Kinds, Path, Waiting, Workspace};
use crate::readable::kinds::{Element, ListOf, RootOf, Seed, ValuesSeed};
use crate::readable::pending::{Flat, Value};
use crate::readable::values::{Given, Kept, Late, Names, Outcome, property, read};
use crate::spec::Spec;
use crate::store::{Numbering, Store};
use crate::util::js::compare_code_units;
use crate::util::js::number;
use crate::util::seeded::{HashMap, HashSet};
use crate::work::Fail;

/// Why a readable form is refused: by a rule of its own reading, or as a
/// document's records and overlays are.
#[derive(Debug)]
pub enum Refused {
    Readable { rule: &'static str, message: String },
    Read(Refusal),
}

impl From<Refusal> for Refused {
    fn from(refusal: Refusal) -> Self {
        Refused::Read(refusal)
    }
}

impl From<Fail> for Refused {
    fn from(fail: Fail) -> Self {
        Refused::Read(Refusal::Fail(fail))
    }
}

impl From<OverlayError> for Refused {
    fn from(error: OverlayError) -> Self {
        Refused::Read(Refusal::Overlay(error))
    }
}

pub type Reading<T> = Result<T, Refused>;

/// The readable form's member `at` refused for its shape.
pub fn shape_at(at: &str, detail: &str) -> Refused {
    Refused::Readable {
        rule: "grammar",
        message: format!("Readable{at} {detail}"),
    }
}

pub(crate) fn record(rule: &str, message: String) -> Refused {
    Fail::Record {
        rule: rule.into(),
        message,
    }
    .into()
}

// A step of the path to a member, as `.producers[0].tool` writes it.
#[derive(Clone, Copy)]
pub(super) enum Step {
    Name(&'static str),
    Index(usize),
}

#[derive(Default)]
pub(super) enum Field<T> {
    #[default]
    Missing,
    Wrong,
    Given(T),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Flag {
    #[default]
    Missing,
    True,
    Other,
}

/// What a readable form's text gave once read whole: its graph in the store,
/// its values held, and what decides whether it is accepted.
pub struct ReadReadable {
    /// Whether the text is an object, and whether and how it names its encoding.
    pub object: bool,
    pub encoding: Encoding,
    pub fault: Option<Refused>,
    pub skipped: UnknownParts,
    /// Whether it has members of objects its reader skipped, which its graph cannot write.
    pub merged: bool,
    pub digest: Option<Hash>,
    pub order: ReadOrder,
}

/// The order a readable form lists its producers, its packages with values and
/// each workspace's dependencies in, by node: §3a takes them in any order.
#[derive(Default)]
pub struct ReadOrder {
    pub producers: Vec<i32>,
    pub packages: Vec<i32>,
    /// Each workspace's dependencies, by producer and workspace, in `listed`.
    pub dependencies: HashMap<(i32, i32), Range<u32>>,
    pub listed: Vec<i32>,
}

impl ReadOrder {
    /// The same orders by position in `numbering`, unless it leaves a node out.
    pub fn positioned(mut self, numbering: &Numbering) -> Option<ReadOrder> {
        let mut positions = Vec::new();
        for nodes in [&mut self.producers, &mut self.packages, &mut self.listed] {
            if !numbering.positions_of(nodes.iter().copied(), &mut positions) {
                return None;
            }
            std::mem::swap(nodes, &mut positions);
        }
        let position = |node: i32| numbering.position(node).map(|at| at as i32);
        self.dependencies = self
            .dependencies
            .into_iter()
            .map(|((producer, workspace), listed)| {
                Some(((position(producer)?, position(workspace)?), listed))
            })
            .collect::<Option<_>>()?;
        Some(self)
    }

    pub fn dependencies(&self, producer: i32, workspace: i32) -> Option<&[i32]> {
        let listed = self.dependencies.get(&(producer, workspace))?;
        self.listed.get(listed.start as usize..listed.end as usize)
    }
}

/// The readable form's `encoding` as given: missing, no string, or a string.
#[derive(Default, PartialEq, Eq)]
pub enum Encoding {
    #[default]
    Missing,
    Wrong,
    Named(String),
}

/// Reads a readable form's members into `store` and `held` as the text gives
/// them, refusing at the first fault met and reading the rest through.
pub struct Importer<'s> {
    pub(super) spec: Arc<Spec>,
    pub(super) kinds: Kinds,
    pub(super) store: &'s mut Store,
    pub(super) held: &'s mut Held,
    pub(super) encoding: Rc<Cell<bool>>,
    pub(super) fault: Option<Refused>,
    pub(super) steps: Vec<Step>,
    pub(super) walk: Vec<u32>,
    pub(super) skips: HashMap<Unknown, Vec<u32>>,
    pub(super) merged: bool,
    pub(super) names: Names,
    // Namespaces of built-in overlays whose members were read before the declarations.
    pub(super) early: HashSet<String>,
    pub(super) waiting: Waiting,
    pub(super) late: Vec<Late>,
    pub(super) sites: u64,
    pub(super) workspace: Workspace,
    pub(super) packages: Vec<(Box<str>, Vec<Kept>)>,
    pub(super) order: ReadOrder,
    // Of the producer being read: each workspace's dependencies as listed.
    pub(super) dependencies_read: Vec<(i32, Range<u32>)>,
}

impl<'s> Importer<'s> {
    pub fn new(
        store: &'s mut Store,
        held: &'s mut Held,
        encoding: Rc<Cell<bool>>,
    ) -> Reading<Self> {
        let spec = store.shared_spec().clone();
        let names = Names::new(&held.owners().built_ins.clone());
        Ok(Importer {
            kinds: Kinds::of(&spec)?,
            spec,
            store,
            held,
            encoding,
            fault: None,
            steps: Vec::new(),
            walk: Vec::new(),
            skips: HashMap::default(),
            merged: false,
            names,
            early: HashSet::default(),
            waiting: Waiting::default(),
            late: Vec::new(),
            sites: 0,
            workspace: Workspace::default(),
            packages: Vec::new(),
            order: ReadOrder::default(),
            dependencies_read: Vec::new(),
        })
    }

    /// Reads the text `deserializer` gives.
    pub fn read<'de, D: Deserializer<'de>>(
        mut self,
        deserializer: D,
    ) -> Result<ReadReadable, D::Error> {
        let root = Seed(RootOf {
            im: &mut self,
            _de: PhantomData,
        })
        .deserialize(deserializer)?;
        let (object, encoding, digest) = match root {
            Some((encoding, digest)) => (true, encoding, digest),
            None => (false, Encoding::Missing, None),
        };
        let mut skips: Vec<(Unknown, Vec<u32>)> = self.skips.into_iter().collect();
        skips.sort_by(|(_, x), (_, y)| x.cmp(y));
        let mut skipped = UnknownParts::default();
        for (part, _) in skips {
            skipped.add(part);
        }
        Ok(ReadReadable {
            object,
            encoding,
            fault: self.fault,
            skipped,
            merged: self.merged,
            digest,
            order: self.order,
        })
    }

    pub(super) fn ignoring(&self) -> bool {
        self.fault.is_some()
    }

    pub(super) fn fail(&mut self, refused: Refused) {
        if self.fault.is_none() {
            self.fault = Some(refused);
        }
    }

    pub(super) fn check<T>(&mut self, read: Reading<T>) -> Option<T> {
        match read {
            Ok(read) => Some(read),
            Err(refused) => {
                self.fail(refused);
                None
            }
        }
    }

    pub(super) fn at(&self) -> String {
        render(&self.steps)
    }

    pub(super) fn at_member(&self, name: &str) -> String {
        format!("{}.{name}", self.at())
    }

    pub(super) fn shape(&mut self, name: Option<&str>, detail: &str) {
        let at = match name {
            Some(name) => self.at_member(name),
            None => self.at(),
        };
        self.fail(shape_at(&at, detail));
    }

    pub(super) fn skip(&mut self, part: Unknown, suffix: &[u32]) {
        if matches!(part, Unknown::Member { .. }) {
            self.merged = true;
        }
        let mut walk = self.walk.clone();
        walk.extend_from_slice(suffix);
        match self.skips.get_mut(&part) {
            Some(known) if *known <= walk => {}
            Some(known) => *known = walk,
            None => {
                self.skips.insert(part, walk);
            }
        }
    }

    // Skips a member no reader knows of an object of `block`, or of the readable form.
    pub(super) fn unknown(&mut self, block: Option<&str>, key: String, position: u32) {
        let part = match block {
            None => Unknown::Block(key),
            Some(block) => Unknown::Member {
                block: block.into(),
                key,
            },
        };
        let name = match &part {
            Unknown::Block(key) | Unknown::Member { key, .. } => key.as_str(),
            _ => unreachable!("an unknown member is of a block or the readable form"),
        };
        let [rank, index] = property(name, position);
        self.skip(part, &[0, rank, index]);
    }

    // Reads a member's value with `step` and `walk` added to where the reader is.
    pub(super) fn within<T>(
        &mut self,
        step: Step,
        walk: &[u32],
        read: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let (steps, walked) = (self.steps.len(), self.walk.len());
        self.steps.push(step);
        self.walk.extend_from_slice(walk);
        let read = read(self);
        self.steps.truncate(steps);
        self.walk.truncate(walked);
        read
    }

    pub(super) fn site(&mut self) -> u64 {
        self.sites += 1;
        self.sites
    }

    // A list's indices as the workspace's refs, and as canonical JSON.
    pub(super) fn indices(
        &mut self,
        name: &'static str,
        given: Field<Vec<Option<f64>>>,
    ) -> Option<(Vec<i32>, String)> {
        let listed = match given {
            Field::Missing => return None,
            Field::Wrong => {
                self.shape(Some(name), "is no list");
                return None;
            }
            Field::Given(listed) if listed.is_empty() => {
                self.fail(empty(&self.at(), name));
                return None;
            }
            Field::Given(listed) => listed,
        };
        let mut refs = Vec::with_capacity(listed.len());
        let mut text = String::from("[");
        for (at, index) in listed.into_iter().enumerate() {
            let tail = |out: &mut String| {
                out.push('.');
                out.push_str(name);
                out.push('[');
                out.push_str(itoa::Buffer::new().format(at));
                out.push(']');
            };
            let Some(index) = index else {
                let mut place = self.at();
                tail(&mut place);
                self.fail(shape_at(&place, "is no index"));
                return None;
            };
            refs.push(self.dependency(index, &tail)?);
            if at > 0 {
                text.push(',');
            }
            text.push_str(itoa::Buffer::new().format(index as u64));
        }
        text.push(']');
        Some((refs, text))
    }

    // Values given for a subject whose nodes `path` names: kept ones wait
    // for the nodes; its overlays' and claims' canonical JSON.
    pub(super) fn subject(&mut self, values: ValuesOf, path: Path) -> [Option<Flat>; 2] {
        for &at in &values.late {
            self.late[at].path = path;
        }
        let (kept, texts) = values.split();
        if !kept.is_empty() {
            self.waiting.add(path, &kept);
        }
        texts
    }

    // Values given for the package `id`, which wait for the whole readable form.
    pub(super) fn package_values(&mut self, values: ValuesOf, id: Box<str>) -> [Option<Flat>; 2] {
        let entry = self.packages.len();
        for &at in &values.late {
            self.late[at].package = Some(entry);
        }
        let (kept, texts) = values.split();
        self.packages.push((id, kept));
        texts
    }

    // Reads list `name` of the object the reader is in, each element by
    // `each`; how many it has, or none where it is no list.
    pub(super) fn listed<'de, A: MapAccess<'de>, E: Element<'de>>(
        &mut self,
        object: &mut A,
        name: &'static str,
        walk: &[u32],
        each: E,
    ) -> Result<Option<usize>, A::Error> {
        self.within(Step::Name(name), walk, |im| {
            object.next_value_seed(Seed(ListOf {
                im,
                each,
                _de: PhantomData,
            }))
        })
    }

    // Whether list `name` was given with elements, refusing it otherwise.
    pub(super) fn nonempty(&mut self, count: Option<usize>, name: &str) -> bool {
        match count {
            None => self.shape(Some(name), "is no list"),
            Some(0) => {
                let at = self.at();
                self.fail(empty(&at, name));
            }
            Some(_) => return true,
        }
        false
    }

    // Reads the overlays or claims of the object the reader is in, a subject of `kind`.
    pub(super) fn values<'de, A: MapAccess<'de>>(
        &mut self,
        object: &mut A,
        claims: bool,
        kind: &'static str,
        rank: u32,
        into: &mut ValuesOf,
    ) -> Result<(), A::Error> {
        into.given = true;
        let name = if claims { "claims" } else { "overlays" };
        self.within(Step::Name(name), &[rank, u32::from(claims)], |im| {
            object.next_value_seed(Seed(ValuesSeed {
                im,
                claims,
                kind,
                into,
                _de: PhantomData,
            }))
        })
    }

    pub(super) fn value(
        &mut self,
        key: String,
        position: u32,
        raw: &RawValue,
        claims: bool,
        kind: &'static str,
        into: &mut ValuesOf,
    ) {
        let given = Given {
            key: &key,
            property: property(&key, position),
            value: raw.get(),
            claims,
            kind,
        };
        let object = self.steps.len() - 1;
        if self.names.is_late(self.held, &key) {
            let at = render(&self.steps[..object]);
            let late = self.late(&given, None, at, into);
            into.late_keys[usize::from(claims)].push((key.clone(), Value::Late(late)));
            return;
        }
        if !self.names.read && self.names.is_namespace(&key) {
            self.early.insert(key.clone());
        }
        let steps = &self.steps[..object];
        let outcome = match read(&self.names, self.held, &given, &|| render(steps)) {
            Ok(outcome) => outcome,
            Err(refused) => return self.fail(refused),
        };
        if outcome.late.is_empty() {
            return self.take(outcome, &key, claims, into);
        }
        let at = render(&self.steps[..object]);
        let mut members: Vec<(String, Value)> = Vec::new();
        for (member, property, value) in &outcome.late {
            let late = Given { value, ..given };
            let index = self.late(&late, Some((member, *property)), at.clone(), into);
            members.push((member.clone(), Value::Late(index)));
        }
        for (part, suffix) in outcome.skips {
            self.skip(part, &suffix);
        }
        into.kept.extend(outcome.kept);
        members.extend(
            outcome
                .members
                .into_iter()
                .map(|(member, text)| (member, Value::Text(text))),
        );
        members.sort_by(|(x, _), (y, _)| compare_code_units(x, y));
        into.late_keys[usize::from(claims)].push((key.clone(), Value::Namespace(members)));
    }

    // Holds back `given`, or its namespace's `member`, until the declarations are read.
    fn late(
        &mut self,
        given: &Given,
        member: Option<(&str, [u32; 2])>,
        at: String,
        into: &mut ValuesOf,
    ) -> usize {
        let index = self.late.len();
        into.late.push(index);
        self.late.push(Late {
            path: Path::of(&[]),
            package: None,
            key: given.key.into(),
            member: member.map(|(member, property)| (member.into(), property)),
            property: given.property,
            value: given.value.into(),
            claims: given.claims,
            kind: given.kind,
            at: at.into(),
            walk: self.walk.clone(),
        });
        index
    }

    pub(super) fn take(&mut self, outcome: Outcome, key: &str, claims: bool, into: &mut ValuesOf) {
        for (part, suffix) in outcome.skips {
            self.skip(part, &suffix);
        }
        into.kept.extend(outcome.kept);
        if !outcome.text.is_empty() {
            into.texts[usize::from(claims)].push((key.to_string(), outcome.text));
        }
    }

    // Reads the values given before the declarations as they declare them:
    // the values kept of each, and each one's canonical JSON.
    pub(super) fn resolve(&mut self) -> (Vec<(usize, Vec<Kept>)>, Vec<String>) {
        let (mut kept, mut texts) = (Vec::new(), Vec::with_capacity(self.late.len()));
        for at in 0..self.late.len() {
            let outcome = match self.late[at].read(&self.names, self.held) {
                Ok(outcome) => outcome,
                Err(refused) => {
                    self.fail(refused);
                    break;
                }
            };
            let walk = std::mem::replace(&mut self.walk, self.late[at].walk.clone());
            for (part, suffix) in outcome.skips {
                self.skip(part, &suffix);
            }
            self.walk = walk;
            if !outcome.kept.is_empty() {
                kept.push((at, outcome.kept));
            }
            texts.push(outcome.text);
        }
        (kept, texts)
    }

    // Settles what waits for the whole readable form; none once refused.
    pub(super) fn root_end(&mut self) -> Option<Vec<String>> {
        let (late, texts) = self.resolve();
        if self.ignoring() {
            return None;
        }
        let mut by_package: Vec<Vec<Kept>> = Vec::new();
        by_package.resize_with(self.packages.len(), Vec::new);
        let mut paths: Vec<(Path, Vec<Kept>)> = Vec::new();
        for (at, kept) in late {
            match self.late[at].package {
                Some(entry) => by_package[entry].extend(kept),
                None => paths.push((self.late[at].path, kept)),
            }
        }
        let packages = std::mem::take(&mut self.packages);
        let mut nodes: Option<HashMap<String, i32>> = None;
        for ((id, mut kept), more) in packages.into_iter().zip(by_package) {
            kept.extend(more);
            if kept.is_empty() {
                continue;
            }
            let nodes =
                nodes.get_or_insert_with(|| package_nodes(self.store, &self.spec, &self.kinds));
            let Some(&node) = nodes.get(&*id) else {
                self.fail(Refused::Readable {
                    rule: "unknownPackage",
                    message: format!(
                        "The readable form has values of package {id}, which it has not"
                    ),
                });
                return None;
            };
            self.order.packages.push(node);
            paths.push((Path::of(&[node]), kept));
        }
        for (path, mut kept) in paths {
            kept.sort_by_key(|kept| kept.order);
            self.waiting.add(path, &kept);
        }
        let set = self.waiting.set(0, self.store, self.held);
        self.check(set)?;
        Some(texts)
    }
}

pub(super) fn render(steps: &[Step]) -> String {
    let mut text = String::new();
    for step in steps {
        match step {
            Step::Name(name) => {
                text.push('.');
                text.push_str(name);
            }
            Step::Index(at) => {
                text.push('[');
                text.push_str(itoa::Buffer::new().format(*at));
                text.push(']');
            }
        }
    }
    text
}

pub(super) fn empty(at: &str, name: &str) -> Refused {
    record("W5", format!("W5: readable{at}.{name} is empty"))
}

pub(super) fn past(at: &str, index: f64, size: usize) -> Refused {
    record(
        "W1",
        format!(
            "W1: readable{at} is {}, past the workspace's {size} dependencies",
            number(index)
        ),
    )
}

fn package_nodes(store: &Store, spec: &Spec, kinds: &Kinds) -> HashMap<String, i32> {
    let kind = &spec.kinds[kinds.package];
    let column = kind
        .strings
        .iter()
        .position(|field| field.name == "id")
        .expect("a package has an id");
    let records = store.records();
    let mut nodes = HashMap::default();
    for node in 0..store.size() as i32 {
        if records.kind_of(node) != kind.index as i32 {
            continue;
        }
        if let Some(Some(id)) = records.strings_of(node).get(column) {
            nodes.insert(records.resolve(*id).to_string(), node);
        }
    }
    nodes
}

// A subject's overlays and claims as read: kept values, those read before
// the declarations, and each name's canonical JSON.
#[derive(Default)]
pub(super) struct ValuesOf {
    pub(super) given: bool,
    kept: Vec<Kept>,
    late: Vec<usize>,
    texts: [Vec<(String, String)>; 2],
    late_keys: [Vec<(String, Value)>; 2],
}

impl ValuesOf {
    // Its kept values in the order they are set, and the canonical JSON of
    // its overlays and claims.
    pub(super) fn split(mut self) -> (Vec<Kept>, [Option<Flat>; 2]) {
        self.kept.sort_by_key(|kept| kept.order);
        let [overlays, claims] = self.texts;
        let [late_overlays, late_claims] = self.late_keys;
        let texts = [
            Flat::values(overlays, late_overlays),
            Flat::values(claims, late_claims),
        ];
        (self.kept, texts)
    }
}
