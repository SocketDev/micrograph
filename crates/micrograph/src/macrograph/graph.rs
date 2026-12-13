use std::ops::Range;

use crate::build::Builder;
use crate::macrograph::read::{Reading, record};
use crate::macrograph::values::Kept;
use crate::overlay::write::held::Held;
use crate::spec::{Kind, Spec};
use crate::store::Store;
use crate::util::seeded::HashMap;
use crate::work::Fail;

/// Where a subject's path names the producer that holds it, before the
/// producer is stored.
pub const PRODUCER: i32 = i32::MIN;

// A builder input's member: a flag or its targets; absent where not given.
pub enum Input<'i> {
    True,
    Refs(&'i [i32]),
}

/// A dependency's or group's flags, `incomplete` only where `unresolved` (W2).
#[derive(Clone, Copy)]
pub struct ListFlags {
    pub unresolved: bool,
    pub incomplete: bool,
}

impl ListFlags {
    pub fn add_to(self, inputs: &mut Vec<(&str, Input<'_>)>) {
        if self.unresolved {
            inputs.push(("unresolved", Input::True));
        }
        if self.incomplete {
            inputs.push(("incomplete", Input::True));
        }
    }
}

// Builder inputs by ref, `!at` for reserved input `at`, each defined once in any order.
#[derive(Default)]
pub struct Batch {
    rows: Vec<i32>,
    text: Vec<u16>,
    // Each ref's rows and text, once defined.
    defined: Vec<Option<(Range<usize>, Range<usize>)>>,
}

impl Batch {
    pub fn reserve(&mut self) -> i32 {
        self.defined.push(None);
        !(self.defined.len() as i32 - 1)
    }

    pub fn define(
        &mut self,
        at: i32,
        kind: &Kind,
        strings: &[(&str, &str)],
        members: &[(&str, Input)],
    ) {
        let index = !at as usize;
        let (row, unit) = (self.rows.len(), self.text.len());
        self.rows.push(kind.index as i32);
        for field in &kind.strings {
            match strings.iter().find(|(name, _)| *name == field.name) {
                Some((_, text)) => {
                    let start = self.text.len();
                    self.text.extend(text.encode_utf16());
                    self.rows.push((self.text.len() - start) as i32);
                }
                None => self.rows.push(Builder::ABSENT),
            }
        }
        for name in &kind.input_members {
            match members.iter().find(|(member, _)| member == name) {
                Some((_, Input::True)) => self.rows.push(Builder::TRUE),
                Some((_, Input::Refs(targets))) => {
                    self.rows.push(targets.len() as i32);
                    self.rows.extend_from_slice(targets);
                }
                None => self.rows.push(Builder::ABSENT),
            }
        }
        self.defined[index] = Some((row..self.rows.len(), unit..self.text.len()));
    }

    pub fn add(&mut self, kind: &Kind, strings: &[(&str, &str)], members: &[(&str, Input)]) -> i32 {
        let at = self.reserve();
        self.define(at, kind, strings, members);
        at
    }

    // The rows and their text by ref, as the builder numbers them.
    fn inputs(&self) -> Reading<(Vec<i32>, Vec<u16>)> {
        let mut rows = Vec::with_capacity(self.rows.len());
        let mut text = Vec::with_capacity(self.text.len());
        for (at, defined) in self.defined.iter().enumerate() {
            let Some((range, units)) = defined else {
                return Err(Fail::Error(format!("Ref {} is not defined", !(at as i32))).into());
            };
            rows.extend_from_slice(&self.rows[range.clone()]);
            text.extend_from_slice(&self.text[units.clone()]);
        }
        Ok((rows, text))
    }
}

/// The kinds a macrograph's graph has, by index in its spec.
pub struct Kinds {
    pub producer: usize,
    pub workspace: usize,
    pub member: usize,
    pub dependency: usize,
    pub group: usize,
    pub replacement: usize,
    pub package: usize,
}

impl Kinds {
    pub fn of(spec: &Spec) -> Reading<Kinds> {
        let kind = |name: &str| {
            spec.kind_named(name)
                .ok_or_else(|| Fail::Error(format!("The spec has no kind {name}")))
        };
        Ok(Kinds {
            producer: kind("producer")?,
            workspace: kind("workspace")?,
            member: kind("member")?,
            dependency: kind("dependency")?,
            group: kind("dependencyGroup")?,
            replacement: kind("replacement")?,
            package: kind("package")?,
        })
    }
}

/// A subject's path: its nodes, refs of the workspace being read, or `PRODUCER`.
#[derive(Clone, Copy)]
pub struct Path {
    nodes: [i32; 5],
    width: u8,
}

impl Path {
    pub fn of(nodes: &[i32]) -> Path {
        let mut path = Path {
            nodes: [0; 5],
            width: nodes.len() as u8,
        };
        path.nodes[..nodes.len()].copy_from_slice(nodes);
        path
    }

    /// This path, `node` added.
    pub fn with(mut self, node: i32) -> Path {
        self.nodes[self.width as usize] = node;
        self.width += 1;
        self
    }

    pub fn nodes(&self) -> &[i32] {
        &self.nodes[..self.width as usize]
    }

    fn settle(&mut self, nodes: &[i32], producer: Option<i32>) {
        for node in &mut self.nodes[..self.width as usize] {
            match (*node, producer) {
                (PRODUCER, Some(producer)) => *node = producer,
                (PRODUCER, None) => {}
                (at, _) if at < 0 => *node = nodes[!at as usize],
                _ => {}
            }
        }
    }
}

/// A value read for a subject whose nodes are not all stored yet.
pub struct Waited {
    pub subject: u32,
    pub owner: u32,
    pub value: u32,
}

/// Values waiting for the nodes their subjects' paths name.
#[derive(Default)]
pub struct Waiting {
    pub subjects: Vec<Path>,
    pub values: Vec<Waited>,
}

impl Waiting {
    /// Holds `kept` for the subject `path` names.
    pub fn add(&mut self, path: Path, kept: &[Kept]) {
        let subject = self.subjects.len() as u32;
        self.subjects.push(path);
        self.values.extend(kept.iter().map(|kept| Waited {
            subject,
            owner: kept.owner,
            value: kept.value,
        }));
    }

    fn settle(&mut self, from: usize, nodes: &[i32], producer: Option<i32>) {
        for path in &mut self.subjects[from..] {
            path.settle(nodes, producer);
        }
    }

    // Sets the values of the subjects from `from` on, which name only stored nodes.
    pub fn set(&mut self, from: usize, store: &Store, held: &mut Held) -> Reading<()> {
        let first = self
            .values
            .iter()
            .position(|value| value.subject as usize >= from)
            .unwrap_or(self.values.len());
        for value in &self.values[first..] {
            let path = self.subjects[value.subject as usize].nodes();
            let overlay = value.owner as usize;
            held.set_value(store, overlay, path, value.value)?;
        }
        self.values.truncate(first);
        self.subjects.truncate(from);
        Ok(())
    }
}

/// What a workspace's references name before it ends: a dependency by its
/// index, read or not yet, and the first place that names one not read yet.
#[derive(Default)]
pub struct Workspace {
    pub batch: Batch,
    pub at: i32,
    pub members: Vec<i32>,
    keys: HashMap<Box<str>, i32>,
    // Module dependencies, defined once every member is known: ref, key, dependsOn, flags.
    modules: Vec<(i32, Box<str>, Vec<i32>, ListFlags)>,
    dependencies: Vec<i32>,
    forward: HashMap<u64, (i32, u64, Box<str>)>,
    pub ended: bool,
    packages: HashMap<Box<str>, i32>,
    pub unreached: Option<Vec<i32>>,
    // Where the values and late values read in it start.
    pub waiting: usize,
    pub late: usize,
}

impl Workspace {
    pub fn new(waiting: usize, late: usize) -> Workspace {
        let mut workspace = Workspace {
            waiting,
            late,
            ..Workspace::default()
        };
        workspace.at = workspace.batch.reserve();
        workspace
    }

    pub fn size(&self) -> usize {
        self.dependencies.len()
    }

    /// Its dependencies in the order listed, given its nodes by ref.
    pub fn listed(&self, nodes: &[i32]) -> impl Iterator<Item = i32> {
        self.dependencies.iter().map(|&at| nodes[!at as usize])
    }

    /// The ref of dependency `index` where the workspace may still list it;
    /// `site` numbers the place that names it, which `at` names.
    pub fn dependency(
        &mut self,
        index: f64,
        site: u64,
        at: impl FnOnce() -> String,
    ) -> Option<i32> {
        if let Some(&known) = self.dependencies.get(index as usize)
            && index < self.dependencies.len() as f64
        {
            return Some(known);
        }
        if self.ended {
            return None;
        }
        let batch = &mut self.batch;
        Some(
            self.forward
                .entry((index + 0.0).to_bits())
                .or_insert_with(|| (batch.reserve(), site, at().into()))
                .0,
        )
    }

    /// The ref of the next dependency in the list.
    pub fn next_dependency(&mut self) -> i32 {
        let index = (self.dependencies.len() as f64).to_bits();
        let at = match self.forward.remove(&index) {
            Some((at, ..)) => at,
            None => self.batch.reserve(),
        };
        self.dependencies.push(at);
        at
    }

    /// Ends the dependencies: the first place, by number, naming one past
    /// them, and the index it names.
    pub fn end_dependencies(&mut self) -> Option<(Box<str>, f64)> {
        self.ended = true;
        let (&index, (_, _, at)) = self.forward.iter().min_by_key(|(_, (_, site, _))| *site)?;
        Some((at.clone(), f64::from_bits(index)))
    }

    pub fn package(&mut self, kinds: &Kinds, spec: &Spec, id: &str) -> i32 {
        if let Some(&known) = self.packages.get(id) {
            return known;
        }
        let at = self
            .batch
            .add(&spec.kinds[kinds.package], &[("id", id)], &[]);
        self.packages.insert(id.into(), at);
        at
    }

    /// Names member `at` by `key`; refuses a key named twice (W3c).
    pub fn key(&mut self, key: &str, at: i32) -> Reading<()> {
        if self.keys.insert(key.into(), at).is_some() {
            return Err(record(
                "W3c",
                format!("W3c: a workspace has two members {key}"),
            ));
        }
        Ok(())
    }

    pub fn module(&mut self, at: i32, key: &str, depends_on: Vec<i32>, flags: ListFlags) {
        self.modules.push((at, key.into(), depends_on, flags));
    }

    /// Defines what waits for every member's key, then the workspace; its
    /// nodes once stored, by ref.
    pub fn end(
        &mut self,
        kinds: &Kinds,
        spec: &Spec,
        root: &str,
        store: &mut Store,
    ) -> Reading<Vec<i32>> {
        let keyed = |keys: &HashMap<Box<str>, i32>, key: &str, rule: &str| {
            keys.get(key)
                .copied()
                .ok_or_else(|| record(rule, format!("{rule}: a workspace has no member {key}")))
        };
        for (at, key, depends_on, flags) in std::mem::take(&mut self.modules) {
            let target = [keyed(&self.keys, &key, "W3b")?];
            let mut members = vec![("member", Input::Refs(&target))];
            if !depends_on.is_empty() {
                members.push(("dependsOn", Input::Refs(&depends_on)));
            }
            flags.add_to(&mut members);
            self.batch
                .define(at, &spec.kinds[kinds.dependency], &[], &members);
        }
        let root = [keyed(&self.keys, root, "W3")?];
        let mut inputs = vec![
            ("root", Input::Refs(&root)),
            ("members", Input::Refs(&self.members)),
        ];
        if let Some(unreached) = &self.unreached {
            inputs.push(("unreached", Input::Refs(unreached)));
        }
        self.batch
            .define(self.at, &spec.kinds[kinds.workspace], &[], &inputs);
        let (rows, text) = self.batch.inputs()?;
        self.batch = Batch::default();
        Ok(store.commit(&rows, &text)?)
    }
}

/// Stores a workspace's nodes and settles the paths read in it.
pub fn settle(
    waiting: &mut Waiting,
    late: &mut [super::values::Late],
    workspace: &Workspace,
    nodes: &[i32],
) {
    waiting.settle(workspace.waiting, nodes, None);
    for each in &mut late[workspace.late..] {
        each.path.settle(nodes, None);
    }
}

/// Stores a producer and sets the values of its subjects, from `waiting` and
/// `late` on.
pub fn end_producer(
    store: &mut Store,
    held: &mut Held,
    producer: (&Kind, &[(&str, &str)], &[i32]),
    waiting: (&mut Waiting, usize),
    late: &mut [super::values::Late],
) -> Reading<i32> {
    let (kind, strings, workspaces) = producer;
    let mut batch = Batch::default();
    batch.add(kind, strings, &[("workspaces", Input::Refs(workspaces))]);
    let (rows, text) = batch.inputs()?;
    let node = store.commit(&rows, &text)?[0];
    let (waiting, from) = waiting;
    waiting.settle(from, &[], Some(node));
    for each in late.iter_mut() {
        each.path.settle(&[], Some(node));
    }
    waiting.set(from, store, held)?;
    Ok(node)
}
