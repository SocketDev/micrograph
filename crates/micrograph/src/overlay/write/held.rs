use std::cell::RefCell;
use std::ops::Range;
use std::sync::Arc;

use foldhash::fast::RandomState;

use crate::overlay::chunks::{MAX_VALUE_DEPTH, deeper};
use crate::overlay::declarations::{ReadDeclarations, read_declarations};
use crate::overlay::error::{Read, refused};
use crate::overlay::json::layered::{Layered, Top};
use crate::overlay::json::{Id, Pool, ValueCopies, Values};
use crate::overlay::load::{Loaded, LoadedOverlay};
use crate::overlay::owners::Owners;
use crate::overlay::registry::{Declaration, Registry, declaration_block};
use crate::overlay::subject_graph::Graph;
use crate::overlay::trees::{TreeMeter, Trees};
use crate::overlay::write::beneath::{Below, Beneath, Loading, shadowed};
use crate::overlay::write::laid_out::{ByKind, Subjects, add_by_kind, layouts_of};
use crate::overlay::write::scopes::{Overlay, Subject};
use crate::overlay::write::texts;
use crate::overlay::write::write_overlays;
use crate::query::overlays::{OverlayValues, ValuesBuilder};
use crate::store::{Numbering, Pieces, Store};
use crate::util::i_json::i_json_text;
use crate::util::seeded::{HashMap, HashSet};
use crate::work::{Done, Fail, error};

// `text` as a value of `values`; `what` names it in a refusal.
fn parse(values: &mut Pool, what: impl Fn() -> String, text: &str) -> Read<Id> {
    if let Err(problem) = i_json_text(text.as_bytes()) {
        return Err(Fail::Text(format!("{} text: {problem}", what())).into());
    }
    Ok(values
        .parse(text)?
        .map_err(|problem| Fail::Text(format!("{} text: is no JSON: {problem}", what())))?)
}

// What an atomic batch found, to restore on its refusal.
struct Batch {
    scopes: Vec<u32>,
    // The subjects added to scopes held before, by overlay, and the subject
    // of each value added to a subject of such a scope.
    added: Vec<(usize, Subject)>,
    more: Vec<(usize, Subject)>,
    cuts: usize,
    named: usize,
}

/// Overlay values set on a store's subjects, each overlay by the index of
/// its owner in `owners`.
pub struct Held {
    owners: Owners,
    values: Pool,
    overlays: Vec<Overlay>,
    // The host's keys of owners not in its registry.
    aliases: HashMap<String, usize>,
    seed: RandomState,
    batch: Option<Batch>,
    // The store's roll-backs when the last value was set, and one past the
    // highest node the values name: nodes a later roll-back may not drop.
    cuts: usize,
    named: usize,
    // The last value `hold` found its overlay's type to accept, by overlay.
    accepted: Option<(usize, Id)>,
}

/// A subject's values, a repeatable overlay's in the order of their canonical JSON (§6).
pub struct HeldValues<'a> {
    pub scope: &'a [i32],
    pub last: Option<i32>,
    pub values: Vec<Id>,
}

impl HeldValues<'_> {
    pub fn path(&self) -> impl Iterator<Item = i32> + '_ {
        self.scope.iter().copied().chain(self.last)
    }
}

struct Written<'a> {
    at: usize,
    kind: String,
    arrays: Vec<Id>,
    // A subject's values in `claimed` by number, the one written first.
    claims: HashMap<u32, Range<usize>>,
    claimed: Vec<Id>,
    loaded: Option<Unheld<'a>>,
}

// A loaded overlay, less the subjects whose values held stand for its own.
struct Unheld<'a> {
    overlay: &'a LoadedOverlay,
    shadowed: HashSet<(usize, u64)>,
}

// An overlay's subject values by subject, asked in walk order by their path of positions.
struct Walked<'a> {
    overlay: &'a Overlay,
    seed: &'a RandomState,
    order: &'a [i32],
    written: &'a Written<'a>,
    // The id each value held has in the values written, where those are not the values held.
    copies: Option<&'a ValueCopies>,
    // Each scope's first subject's number.
    starts: Vec<usize>,
    nodes: Vec<i32>,
    matched: usize,
    // The scope and position of the subject last found: a walk most often asks the one after it next.
    last: Option<(u32, usize)>,
}

impl Walked<'_> {
    fn value(&mut self, path: &[i32], claims: &mut Vec<Id>) -> Option<Id> {
        self.nodes.clear();
        self.nodes
            .extend(path.iter().map(|&position| self.order[position as usize]));
        let overlay = self.overlay;
        let next = self.last.and_then(|(scope, position)| {
            let first = overlay.named(scope, position + 1, &self.nodes)?;
            Some((scope, position + 1, first))
        });
        let (scope, position, first) = match next {
            Some(next) => next,
            None => {
                let (subject, position, first) = overlay.place(self.seed, &self.nodes)?;
                (subject.scope, position, first)
            }
        };
        self.last = Some((scope, position));
        let id = self.starts[scope as usize] + position;
        self.matched += 1;
        let written = self.written;
        if let Some(&array) = written.arrays.get(id) {
            return Some(array);
        }
        if written.claims.is_empty() {
            return Some(written_as(self.copies, first));
        }
        let Some(values) = written.claims.get(&(id as u32)) else {
            return Some(written_as(self.copies, first));
        };
        claims.extend_from_slice(&written.claimed[values.start + 1..values.end]);
        Some(written.claimed[values.start])
    }
}

fn written_as(copies: Option<&ValueCopies>, value: Id) -> Id {
    copies.map_or(value, |copies| copies[&value])
}

// An overlay's values, those held over those loaded.
struct Layers<'a, 'b> {
    held: Option<Walked<'a>>,
    loaded: Option<Loading<'a, 'b>>,
}

impl Layers<'_, '_> {
    fn unmatched(&self) -> usize {
        let held = self
            .held
            .as_ref()
            .map_or(0, |held| held.overlay.len() - held.matched);
        let loaded = self.loaded.as_ref();
        held + loaded.map_or(0, Loading::unmatched)
    }
}

impl Subjects for &mut Layers<'_, '_> {
    fn value(&mut self, path: &[i32], claims: &mut Vec<Id>) -> Read<Option<Id>> {
        let held = self.held.as_mut().and_then(|held| held.value(path, claims));
        match &mut self.loaded {
            Some(loaded) if held.is_some() => loaded.stand_for(path),
            Some(loaded) => return loaded.value(path, claims),
            None => {}
        }
        Ok(held)
    }
}

fn unshadowed(loaded: &LoadedOverlay, shadowed: &HashSet<(usize, u64)>, into: &mut Vec<Id>) {
    let records: HashSet<usize> = shadowed.iter().map(|&(record, _)| record).collect();
    for (at, record) in loaded.records.iter().enumerate() {
        let reading = &record.reading;
        if !records.contains(&at) {
            into.extend(reading.used().map(|k| reading.listed[k]));
            continue;
        }
        let mut used = vec![false; reading.listed.len()];
        for position in reading.positions() {
            if !shadowed.contains(&(at, position as u64)) {
                reading.indices_at(position).for_each(|k| used[k] = true);
            }
        }
        into.extend(
            (0..used.len())
                .filter(|&k| used[k])
                .map(|k| reading.listed[k]),
        );
    }
}

// A subject's values, in the order of their canonical JSON (§6).
fn sorted(
    pool: &impl Values,
    held: &Overlay,
    (subject, first): (Subject, Id),
    copies: Option<&ValueCopies>,
) -> Vec<Id> {
    let mut values: Vec<Id> = held
        .values(subject, first)
        .map(|value| written_as(copies, value))
        .collect();
    texts::sort(pool, &mut values);
    values
}

impl Held {
    pub fn new(registry: &Registry, built_ins: impl Into<Arc<Registry>>) -> Result<Held, String> {
        Ok(Held {
            owners: Owners::of(registry, built_ins)?,
            values: Pool::default(),
            overlays: Vec::new(),
            aliases: HashMap::default(),
            seed: RandomState::default(),
            batch: None,
            cuts: 0,
            named: 0,
            accepted: None,
        })
    }

    /// Drops every value and overlay it holds, keeping its owners.
    pub fn release(&mut self) {
        self.values = Pool::default();
        self.overlays = Vec::new();
        self.aliases = HashMap::default();
        self.batch = None;
        self.accepted = None;
    }

    fn intact(&self, store: &Store) -> Done<()> {
        if !store.intact(self.cuts, self.named) {
            return error("The store rolled back nodes overlay values name");
        }
        Ok(())
    }

    /// The overlay a host's key names: a registry's overlay by its name, or
    /// one `own` gave the key.
    pub fn overlay(&self, key: &str) -> Option<usize> {
        if let Some(&at) = self.aliases.get(key) {
            return Some(at);
        }
        let at = self.owners.index(key)?;
        let owner = &self.owners.all()[at];
        (owner.registered && matches!(owner.spec, Declaration::Overlay { .. })).then_some(at)
    }

    /// Gives `key`, a host's key of no registry overlay, to the overlay
    /// declared at `at` in `declarations`, a declaration block's JSON text
    /// by members' names; or, with none, to the built-in overlay `name`.
    pub fn own(
        &mut self,
        key: &str,
        name: &str,
        declarations: Option<(&str, usize)>,
        store: &Store,
    ) -> Done<usize> {
        let at = match declarations {
            Some((records, at)) => {
                let members = declaration_block(records, "declaration")
                    .map_err(|problem| Fail::Error(problem.0))?;
                let subjects: Vec<String> = store
                    .spec()
                    .subjects
                    .iter()
                    .map(|subject| subject.name.clone())
                    .collect();
                let ReadDeclarations { read, skipped } =
                    read_declarations(&members, &subjects, &self.owners.built_ins)
                        .map_err(|problem| Fail::Error(problem.message()))?;
                if skipped.iter().any(|each| each.at == at as u64) {
                    return error(format!(
                        "Declaration {at} is of a subject kind or type this writer does not know"
                    ));
                }
                let Some((_, declared, _)) = read.into_iter().find(|(index, ..)| *index == at)
                else {
                    return error(format!("The declarations have no declaration {at}"));
                };
                if declared.name != name {
                    return error(format!(
                        "Declaration {at} declares {}, not {name}",
                        declared.name
                    ));
                }
                self.owners.declared_at(&declared)
            }
            None => match self.owners.built_in_at(name) {
                Some(at) => at,
                None => return error(format!("Overlay {name} is no built-in")),
            },
        };
        if !matches!(self.owners.all()[at].spec, Declaration::Overlay { .. }) {
            return error(format!(
                "{name} is a shared type, not an overlay of subjects"
            ));
        }
        match self.aliases.get(key) {
            Some(&known) if known != at => error(format!("Key {key} names another overlay")),
            Some(_) => Ok(at),
            None if self
                .owners
                .index(key)
                .is_some_and(|known| self.owners.all()[known].registered) =>
            {
                error(format!("Key {key} names a registry's overlay"))
            }
            None => {
                self.aliases.insert(key.to_string(), at);
                Ok(at)
            }
        }
    }

    fn overlay_spec(&self, overlay: usize) -> Done<(&str, &str)> {
        match self.owners.all().get(overlay) {
            Some(owner) => match &owner.spec {
                Declaration::Overlay { subject, .. } => Ok((subject, &owner.key)),
                Declaration::Shared { .. } => {
                    error(format!("Overlay {} is a shared type", owner.name))
                }
            },
            None => error(format!("No overlay {overlay}")),
        }
    }

    /// A value of the overlay `key` for the subject `path` names.
    pub fn set(&mut self, store: &Store, key: &str, path: &[i32], value: &str) -> Read<()> {
        let Some(overlay) = self.overlay(key) else {
            return Ok(error(format!("No overlay {key}"))?);
        };
        self.set_at(store, overlay, path, value, false)
    }

    /// A value, as JSON text, of `overlay` for the subject `path` names.
    /// Refuses one its type refuses or nesting too deep, and any once the
    /// store has rolled back nodes values name. A single-valued overlay's
    /// subject holding a value refuses another (§8 Claims: a writer states
    /// one), unless `claims`: then it keeps both, as a rewrite keeps what it
    /// is given.
    pub fn set_at(
        &mut self,
        store: &Store,
        overlay: usize,
        path: &[i32],
        value: &str,
        claims: bool,
    ) -> Read<()> {
        self.subject_of(store, overlay, path)?;
        let Held { owners, values, .. } = self;
        let key = &owners.all()[overlay].key;
        let value = parse(
            values,
            || format!("Overlay {} value", owners.written(key)),
            value,
        )?;
        self.hold_all(overlay, path, &[value], claims)
    }

    /// The pool's value of `text`, held for `set_value`, so a text set on
    /// many subjects is read once.
    pub fn value(&mut self, text: &str) -> Read<u32> {
        Ok(parse(&mut self.values, || "Value".into(), text)?.index() as u32)
    }

    /// Like `set_at`, for a value `value` numbered.
    pub fn set_value(
        &mut self,
        store: &Store,
        overlay: usize,
        path: &[i32],
        value: u32,
    ) -> Read<()> {
        self.subject_of(store, overlay, path)?;
        let Some(value) = self.values.id(value) else {
            return Ok(error(format!("No value {value}"))?);
        };
        self.hold(overlay, path, value)
    }

    /// Like `set_at` with `claims`, for a value `value` numbered.
    pub fn set_claim(
        &mut self,
        store: &Store,
        overlay: usize,
        path: &[i32],
        value: u32,
    ) -> Read<()> {
        self.subject_of(store, overlay, path)?;
        let Some(value) = self.values.id(value) else {
            return Ok(error(format!("No value {value}"))?);
        };
        self.hold_all(overlay, path, &[value], true)
    }

    /// Values as `set_at` takes them, many in one call: each row is the
    /// overlay, the path's length, the path, and the index in `texts` of the
    /// value's JSON text, which is read once however many rows give it.
    /// Refuses as `set_at` does, at the first row refused. Outside a batch
    /// it is a batch of its own, so a refusal keeps none of the rows.
    pub fn set_many(&mut self, store: &Store, rows: &[i32], texts: &[String]) -> Read<()> {
        self.atomically(|held| held.set_rows(store, rows, texts))
    }

    fn set_rows(&mut self, store: &Store, rows: &[i32], texts: &[String]) -> Read<()> {
        let mut read: Vec<Option<Id>> = vec![None; texts.len()];
        let mut checked: HashSet<(usize, Id)> = HashSet::default();
        let mut rest = rows;
        while let [overlay, width, tail @ ..] = rest {
            let (Ok(overlay), Ok(width)) = (usize::try_from(*overlay), usize::try_from(*width))
            else {
                return Ok(error("A row names no overlay or path")?);
            };
            let Some((path, [text, after @ ..])) = tail.split_at_checked(width) else {
                return Ok(error("The rows end early")?);
            };
            rest = after;
            self.subject_of(store, overlay, path)?;
            let Some(slot) = usize::try_from(*text).ok().and_then(|at| read.get_mut(at)) else {
                return Ok(error(format!("No value text {text}"))?);
            };
            let value = match *slot {
                Some(value) => value,
                None => {
                    let Held { owners, values, .. } = self;
                    let key = &owners.all()[overlay].key;
                    let value = parse(
                        values,
                        || format!("Overlay {} value", owners.written(key)),
                        &texts[*text as usize],
                    )?;
                    *slot = Some(value);
                    value
                }
            };
            if checked.contains(&(overlay, value)) {
                self.accepted = Some((overlay, value));
            }
            self.hold(overlay, path, value)?;
            checked.insert((overlay, value));
        }
        if !rest.is_empty() {
            return Ok(error("The rows end early")?);
        }
        Ok(())
    }

    /// Like `set_value`, for values of another pool, such as a loaded
    /// document's. `copies` maps values of `from` copied already, so it
    /// lasts one change: a write drops what it interns.
    pub fn adopt(
        &mut self,
        store: &Store,
        overlay: usize,
        path: &[i32],
        from: &Pool,
        values: &[Id],
        copies: &mut ValueCopies,
    ) -> Read<()> {
        self.subject_of(store, overlay, path)?;
        let copied = self.copied_all(from, values, copies)?;
        self.hold_all(overlay, path, &copied, true)
    }

    /// Like `adopt`, unless it holds the subject `path` names already; whether it did not.
    pub fn pull(
        &mut self,
        store: &Store,
        overlay: usize,
        path: &[i32],
        from: &Pool,
        values: &[Id],
        copies: &mut ValueCopies,
    ) -> Read<bool> {
        if self.found(overlay, path).is_some() {
            return Ok(false);
        }
        self.subject_of(store, overlay, path)?;
        let copied = self.copied_all(from, values, copies)?;
        self.hold_found(overlay, path, &copied, true, None)?;
        Ok(true)
    }

    fn copied_all(
        &mut self,
        from: &Pool,
        values: &[Id],
        copies: &mut ValueCopies,
    ) -> Done<Vec<Id>> {
        let mut copied = values
            .iter()
            .map(|&value| self.copied(from, value, copies))
            .collect::<Done<Vec<Id>>>()?;
        copied.sort_unstable();
        copied.dedup();
        Ok(copied)
    }

    fn found(&self, overlay: usize, path: &[i32]) -> Option<(Subject, Id)> {
        self.overlays.get(overlay)?.find(&self.seed, path)
    }

    // Large values many subjects share are copied, and so hashed, once.
    fn copied(&mut self, from: &Pool, value: Id, copies: &mut ValueCopies) -> Done<Id> {
        if let Some(&copy) = copies.get(&value) {
            return Ok(copy);
        }
        let copy = self.values.copy(from, value)?;
        copies.insert(value, copy);
        Ok(copy)
    }

    /// Runs `change` in a batch of its own, so a refusal keeps none of it; or,
    /// inside an open batch, leaves undoing it to that batch's roll-back.
    pub fn atomically(&mut self, change: impl FnOnce(&mut Held) -> Read<()>) -> Read<()> {
        if self.batch.is_some() {
            return change(self);
        }
        self.begin()?;
        match change(self) {
            Ok(()) => Ok(self.commit()?),
            Err(refusal) => {
                self.roll_back()?;
                Err(refusal)
            }
        }
    }

    // Refuses unless the store is intact and `path` names a subject of `overlay`.
    fn subject_of(&mut self, store: &Store, overlay: usize, path: &[i32]) -> Read<()> {
        self.intact(store)?;
        self.cuts = store.cuts();
        let (subject, key) = self.overlay_spec(overlay)?;
        self.subject_path(store, subject, key, path)
    }

    fn subject_path(&self, store: &Store, subject: &str, key: &str, path: &[i32]) -> Read<()> {
        let name = || self.owners.written(key);
        let spec = store.spec();
        let Some(subject) = spec.subject(subject) else {
            return Ok(error(format!("No subject kind {subject}"))?);
        };
        if path.len() != subject.levels.len() {
            return Ok(error(format!(
                "Overlay {} names a subject by {} nodes",
                name(),
                path.len()
            ))?);
        }
        for ((&node, level), kind) in path.iter().zip(&subject.levels).zip(&subject.kinds) {
            let named = usize::try_from(node).is_ok_and(|at| at < store.size())
                && store.records().kind_of(node) == level.kind();
            if !named {
                return Ok(error(format!(
                    "Overlay {} names {node} as a {kind}",
                    name()
                ))?);
            }
        }
        Ok(())
    }

    fn hold(&mut self, overlay: usize, path: &[i32], value: Id) -> Read<()> {
        self.hold_all(overlay, path, &[value], false)
    }

    // Holds distinct values of the pool, each checked against its overlay's
    // type before any is held, so a refusal holds none. `claims`: values a
    // single-valued overlay's subject holds already or is given besides are
    // its claims (§8 Claims), as composing keeps them, not a second value.
    fn hold_all(&mut self, overlay: usize, path: &[i32], values: &[Id], claims: bool) -> Read<()> {
        self.hold_found(overlay, path, values, claims, self.found(overlay, path))
    }

    // `hold_all`, given what `found` finds of the subject.
    fn hold_found(
        &mut self,
        overlay: usize,
        path: &[i32],
        values: &[Id],
        claims: bool,
        found: Option<(Subject, Id)>,
    ) -> Read<()> {
        let owner = &self.owners.all()[overlay];
        let Declaration::Overlay {
            subject,
            repeatable,
            value: type_,
            ..
        } = &owner.spec
        else {
            unreachable!("values are held only for overlays");
        };
        let name = || self.owners.written(&owner.key);
        for &value in values {
            if self.accepted == Some((overlay, value)) {
                continue;
            }
            if self.values.depth(value) > MAX_VALUE_DEPTH as usize - usize::from(*repeatable) {
                return deeper(&name());
            }
            if !type_.accepts(&self.values, value) {
                let detail = format!("refuses the value {}", self.values.canonical(value));
                return refused("O3", name(), detail);
            }
            self.accepted = Some((overlay, value));
        }
        let Some(&first) = values.first() else {
            return Ok(());
        };
        let several = *repeatable || claims;
        let two = || refused("O3", name(), format!("has two values for one {subject}"));
        if !several && values.len() > 1 {
            return two();
        }
        if self.overlays.len() <= overlay {
            self.overlays.resize_with(overlay + 1, Overlay::default);
        }
        let held = &mut self.overlays[overlay];
        held.width = path.len();
        let Some((subject, first)) = found else {
            let subject = held.add(&self.seed, path, first);
            if values.len() > 1 {
                held.more.insert(subject, values[1..].to_vec());
            }
            if let Some(batch) = &mut self.batch
                && subject.scope < batch.scopes.get(overlay).copied().unwrap_or(0)
            {
                batch.added.push((overlay, subject));
            }
            self.name(path);
            return Ok(());
        };
        let fresh: Vec<Id> = if let [value] = values {
            let known = held.values(subject, first).any(|known| known == *value);
            if known { Vec::new() } else { vec![*value] }
        } else {
            let mut known: Vec<Id> = held.values(subject, first).collect();
            known.sort_unstable();
            values
                .iter()
                .filter(|value| known.binary_search(value).is_err())
                .copied()
                .collect()
        };
        if fresh.is_empty() {
            return Ok(());
        }
        if !several {
            return two();
        }
        if let Some(batch) = &mut self.batch
            && subject.scope < batch.scopes.get(overlay).copied().unwrap_or(0)
        {
            batch
                .more
                .extend(std::iter::repeat_n((overlay, subject), fresh.len()));
        }
        held.more.entry(subject).or_default().extend(fresh);
        self.name(path);
        Ok(())
    }

    fn name(&mut self, path: &[i32]) {
        let highest = path.iter().map(|&node| node as usize + 1).max();
        self.named = self.named.max(highest.unwrap_or(0));
    }

    /// Starts an atomic batch: values set until `commit` are kept only if
    /// `roll_back` does not drop them.
    pub fn begin(&mut self) -> Done<()> {
        if self.batch.is_some() {
            return error("An atomic write takes no other");
        }
        self.batch = Some(Batch {
            scopes: self.overlays.iter().map(Overlay::scopes).collect(),
            added: Vec::new(),
            more: Vec::new(),
            cuts: self.cuts,
            named: self.named,
        });
        Ok(())
    }

    pub fn commit(&mut self) -> Done<()> {
        match self.batch.take() {
            Some(_) => Ok(()),
            None => error("No atomic write is open"),
        }
    }

    /// Drops every value the open batch set, leaving the values as they were.
    pub fn roll_back(&mut self) -> Done<()> {
        let Some(mut batch) = self.batch.take() else {
            return error("No atomic write is open");
        };
        for &(overlay, subject) in batch.more.iter().rev() {
            let held = &mut self.overlays[overlay];
            if let Some(more) = held.more.get_mut(&subject) {
                more.pop();
                if more.is_empty() {
                    held.more.remove(&subject);
                }
            }
        }
        batch
            .added
            .sort_unstable_by_key(|&(overlay, subject)| (overlay, subject.scope, subject.last));
        let mut gone = Vec::new();
        for added in batch
            .added
            .chunk_by(|(a, x), (b, y)| (a, x.scope) == (b, y.scope))
        {
            let (overlay, subject) = added[0];
            gone.clear();
            gone.extend(added.iter().map(|(_, subject)| subject.last));
            self.overlays[overlay].remove(subject.scope, &gone);
        }
        for (overlay, held) in self.overlays.iter_mut().enumerate() {
            held.truncate(&self.seed, batch.scopes.get(overlay).copied().unwrap_or(0));
        }
        self.cuts = batch.cuts;
        self.named = batch.named;
        Ok(())
    }

    pub fn pool(&self) -> &Pool {
        &self.values
    }

    /// How many subjects hold a value of `overlay`.
    pub fn size(&self, overlay: usize) -> usize {
        self.overlays.get(overlay).map_or(0, Overlay::len)
    }

    pub fn holds(&self, overlay: usize, path: &[i32]) -> bool {
        self.found(overlay, path).is_some()
    }

    /// The values of `overlay` the subject `path` holds, if any.
    pub fn values(&self, overlay: usize, path: &[i32]) -> Option<Vec<Id>> {
        let held = self.overlays.get(overlay)?;
        let subject = held.find(&self.seed, path)?;
        Some(sorted(&self.values, held, subject, None))
    }

    /// Each subject of `overlay` and its values, by scope.
    pub fn subjects(&self, overlay: usize) -> impl Iterator<Item = HeldValues<'_>> + '_ {
        self.overlays
            .get(overlay)
            .into_iter()
            .flat_map(|held| held.each().map(move |each| (held, each)))
            .map(move |(held, (subject, first))| HeldValues {
                scope: held.scope_path(subject.scope),
                last: (held.width > 0).then_some(subject.last),
                values: sorted(&self.values, held, (subject, first), None),
            })
    }

    /// Each subject's path of nodes, by scope, one after another.
    pub fn paths(&self, overlay: usize) -> Vec<i32> {
        let Some(held) = self.overlays.get(overlay) else {
            return Vec::new();
        };
        let mut paths = Vec::with_capacity(held.len() * held.width);
        let mut path = Vec::with_capacity(held.width);
        for (subject, _) in held.each() {
            held.path(subject, &mut path);
            paths.extend_from_slice(&path);
        }
        paths
    }

    /// The subjects of `overlay` under the scope `prefix`, by their last node.
    pub fn under(&self, overlay: usize, prefix: &[i32]) -> Vec<(i32, Vec<Id>)> {
        let Some((held, scope)) = self.scope_under(overlay, prefix) else {
            return Vec::new();
        };
        let mut under: Vec<(i32, Vec<Id>)> = held
            .under(scope)
            .map(|subject| {
                let values = sorted(&self.values, held, subject, None);
                (subject.0.last, values)
            })
            .collect();
        under.sort_unstable_by_key(|&(last, _)| last);
        under
    }

    /// The last node of each subject of `overlay` under the scope `prefix`.
    pub fn lasts_under(&self, overlay: usize, prefix: &[i32]) -> Vec<i32> {
        let Some((held, scope)) = self.scope_under(overlay, prefix) else {
            return Vec::new();
        };
        held.under(scope).map(|subject| subject.0.last).collect()
    }

    fn scope_under(&self, overlay: usize, prefix: &[i32]) -> Option<(&Overlay, u32)> {
        let held = self.overlays.get(overlay)?;
        if held.width != prefix.len() + 1 {
            return None;
        }
        Some((held, held.scope(&self.seed, prefix)?))
    }

    pub fn owners(&self) -> &Owners {
        &self.owners
    }

    pub(crate) fn owners_mut(&mut self) -> &mut Owners {
        &mut self.owners
    }

    /// Refuses a write while an atomic batch is open, once the store has
    /// rolled back nodes values name, or of a store holding what its spec
    /// does not know.
    pub fn writable(&self, store: &Store) -> Read<()> {
        if self.batch.is_some() {
            return Ok(error("An atomic write is open")?);
        }
        self.intact(store)?;
        store.refuse_unknown()?;
        Ok(())
    }

    /// The values of `from`'s overlay `overlay`, set on `from_store`, held
    /// here as `into`'s, each node a value names as `nodes` maps it, checked
    /// against `into`'s type.
    pub fn copy(
        &mut self,
        store: &Store,
        from: &Held,
        from_store: &Store,
        overlay: usize,
        into: usize,
        nodes: &[i32],
    ) -> Read<()> {
        from.intact(from_store)?;
        self.overlay_spec(into)?;
        self.atomically(|this| {
            let Some(held) = from.overlays.get(overlay) else {
                return Ok(());
            };
            let mut copies = ValueCopies::default();
            let mut values = Vec::new();
            let mut path = Vec::with_capacity(held.width);
            let mut from_path = Vec::with_capacity(held.width);
            for (subject, first) in held.each() {
                path.clear();
                held.path(subject, &mut from_path);
                for &node in &from_path {
                    match nodes.get(node as usize) {
                        Some(&mapped) if mapped >= 0 => path.push(mapped),
                        _ => return Ok(error(format!("Node {node} is not reached"))?),
                    }
                }
                this.subject_of(store, into, &path)?;
                values.clear();
                for value in held.values(subject, first) {
                    values.push(this.copied(&from.values, value, &mut copies)?);
                }
                this.hold_all(into, &path, &values, true)?;
            }
            Ok(())
        })
    }

    /// The store's micrograph with the values held, and those `beneath`
    /// where none held stand for them, in pieces (§8). Refuses values of
    /// subjects the document has no path for, while an atomic batch is open,
    /// or once the store has rolled back nodes values name.
    pub fn write(&mut self, store: &mut Store, beneath: Option<Beneath>) -> Read<Pieces> {
        self.writable(store)?;
        self.overlays.iter_mut().for_each(Overlay::settle);
        let Some(beneath) = beneath.filter(|beneath| !beneath.overlays.is_empty()) else {
            // What the writer interns is its own: no value held names it.
            let mark = self.values.mark();
            let mut values = std::mem::take(&mut self.values);
            let pieces = self.laid_out(store, &mut values, None, None);
            values.truncate(mark);
            self.values = values;
            return pieces;
        };
        self.refuse_unpaired(beneath.loaded, beneath.overlays)?;
        let Loaded {
            values: base,
            overlays,
            trees,
            ..
        } = beneath.loaded;
        let below = Below {
            overlays,
            trees: RefCell::new(trees),
            numbering: beneath.numbering,
            pairs: beneath.overlays,
        };
        let pieces = self.laid_over(store, base, below);
        base.drop_index();
        pieces
    }

    /// Refuses `pairs` unless each pairs one written overlay with one of
    /// `loaded`'s read under the declaration it is held under.
    pub(crate) fn refuse_unpaired(&self, loaded: &Loaded, pairs: &[(usize, usize)]) -> Read<()> {
        for (paired, &(at, read)) in pairs.iter().enumerate() {
            let repeated = pairs[..paired].iter().any(|&(held, _)| held == at);
            let (Some(held), Some(overlay), false) = (
                self.owners.all().get(at),
                loaded.overlays.get(read),
                repeated,
            ) else {
                return Ok(error(format!(
                    "No one overlay pairs with loaded overlay {read}"
                ))?);
            };
            let digest = &self.owners.declaration(held).digest;
            let owner = loaded.owners.owner(&overlay.key);
            if !owner.is_some_and(|owner| loaded.owners.declaration(owner).digest == *digest) {
                return Ok(error(format!(
                    "Overlay {} was read under another declaration than it is held under",
                    self.owners.written(&held.key)
                ))?);
            }
        }
        Ok(())
    }

    /// How many subjects of `loaded` have values the overlay `at` holds some of.
    pub(crate) fn shadowed(&self, at: usize, loaded: &LoadedOverlay, below: &Below) -> Read<usize> {
        match self.overlays.get(at) {
            Some(held) => Ok(shadowed(held, loaded, below)?.len()),
            None => Ok(0),
        }
    }

    fn laid_over(&self, store: &mut Store, base: &mut Pool, below: Below) -> Read<Pieces> {
        let mut top = Top::over(base)?;
        let mut layered = Layered::new(base, &mut top)?;
        let mut copies = ValueCopies::default();
        for (at, held) in self.overlays.iter().enumerate() {
            if !matches!(
                self.owners.all()[at].spec,
                Declaration::Overlay { written: true, .. }
            ) {
                continue;
            }
            for (subject, first) in held.each() {
                for value in held.values(subject, first) {
                    layered.adopt(&self.values, value, &mut copies)?;
                }
            }
        }
        self.laid_out(store, &mut layered, Some(&copies), Some(below))
    }

    fn laid_out<V: Values>(
        &self,
        store: &mut Store,
        values: &mut V,
        copies: Option<&ValueCopies>,
        below: Option<Below>,
    ) -> Read<Pieces> {
        let numbering = store.numbering(store.size())?;
        let records = store.prefix(store.size())?.numbered_records(&numbering)?;
        let spec = store.shared_spec().clone();
        let order: Vec<i32> = numbering.order(&spec).collect();
        let graph = Graph::new(&spec, records);
        let trees = Trees::new(spec.clone(), graph, TreeMeter::new(f64::INFINITY));
        let in_step = below
            .as_ref()
            .is_some_and(|below| below.in_step(&numbering));
        let empty = Overlay::default();
        let mut written: Vec<Written> = Vec::new();
        for (at, owner) in self.owners.all().iter().enumerate() {
            let Declaration::Overlay {
                subject,
                repeatable,
                written: true,
                ..
            } = &owner.spec
            else {
                continue;
            };
            let held = self.overlays.get(at).unwrap_or(&empty);
            let loaded = below
                .as_ref()
                .and_then(|below| Some((below, below.paired(at)?.1)));
            let unheld = match loaded {
                Some((below, overlay)) => Some(Unheld {
                    overlay,
                    shadowed: shadowed(held, overlay, below)?,
                }),
                None => None,
            };
            if held.len() == 0 && unheld.is_none() {
                continue;
            }
            let mut overlay = Written {
                at,
                kind: subject.clone(),
                arrays: Vec::with_capacity(if *repeatable { held.len() } else { 0 }),
                claims: HashMap::default(),
                claimed: Vec::new(),
                loaded: unheld,
            };
            if *repeatable || !held.more.is_empty() {
                for (id, (subject, first)) in (0..).zip(held.each()) {
                    if !repeatable && !held.more.contains_key(&subject) {
                        continue;
                    }
                    let ordered = sorted(values, held, (subject, first), copies);
                    if *repeatable {
                        overlay.arrays.push(values.array(&ordered)?);
                    } else {
                        let start = overlay.claimed.len();
                        overlay.claimed.extend_from_slice(&ordered);
                        overlay.claims.insert(id, start..overlay.claimed.len());
                    }
                }
            }
            written.push(overlay);
        }
        let owners = &self.owners;
        let (overlays, seed) = (&self.overlays, &self.seed);
        let held_of = |at: usize| overlays.get(at).unwrap_or(&empty);
        let keys = written
            .iter()
            .map(|overlay| owners.all()[overlay.at].key.clone());
        let below = below.as_ref();
        let overlays_written = write_overlays(
            &spec,
            owners,
            values,
            keys.collect(),
            |index| {
                let overlay = &written[index];
                let mut apart = if !overlay.arrays.is_empty() {
                    overlay.arrays.clone()
                } else {
                    let firsts = held_of(overlay.at)
                        .each()
                        .map(|(_, first)| written_as(copies, first));
                    firsts.chain(overlay.claimed.iter().copied()).collect()
                };
                if let Some(unheld) = &overlay.loaded {
                    unshadowed(unheld.overlay, &unheld.shadowed, &mut apart);
                }
                apart
            },
            |lay| {
                // Taken by value, so they go with the walk, before chunks are placed.
                let (mut trees, order) = (trees, order);
                let mut layers: Vec<Layers> = written
                    .iter()
                    .map(|overlay| {
                        let held = held_of(overlay.at);
                        let loaded = below.zip(overlay.loaded.as_ref()).map(|(below, unheld)| {
                            let shadowed = unheld.shadowed.len();
                            Loading::new(unheld.overlay, below, &order, in_step, shadowed)
                        });
                        Layers {
                            held: (held.len() > 0).then(|| Walked {
                                overlay: held,
                                seed,
                                order: &order,
                                written: overlay,
                                copies,
                                starts: held.starts(),
                                nodes: Vec::new(),
                                matched: 0,
                                last: None,
                            }),
                            loaded,
                        }
                    })
                    .collect();
                let mut kinds = ByKind::new();
                for (walk, overlay) in layers.iter_mut().zip(&written) {
                    add_by_kind(
                        &mut kinds,
                        &overlay.kind,
                        &owners.all()[overlay.at].key,
                        walk,
                    );
                }
                layouts_of(&mut trees, kinds, lay)?;
                for (walk, overlay) in layers.iter().zip(&written) {
                    let unmatched = walk.unmatched();
                    if unmatched > 0 {
                        return Ok(error(format!(
                            "Overlay {} has {} values for subjects the document has no {} for",
                            owners.written(&owners.all()[overlay.at].key),
                            unmatched,
                            overlay.kind,
                        ))?);
                    }
                }
                Ok(())
            },
        )?;
        Ok(Pieces::new(
            spec.clone(),
            numbering,
            overlays_written.blocks(&spec),
        ))
    }

    /// The store's micrograph text with the values held, as `write` gives it.
    pub fn document(&mut self, store: &mut Store) -> Read<String> {
        let mut pieces = self.write(store, None)?;
        Ok(pieces.text(store.records()))
    }

    /// The values of `overlay` with each subject's path of positions in
    /// `numbering`, those it numbers: each value's canonical JSON (§6).
    pub fn texts(&self, overlay: usize, numbering: &Numbering) -> (Vec<i32>, Vec<String>) {
        let (mut positions, mut texts) = (Vec::new(), Vec::new());
        let mut path = Vec::new();
        for subject in self.subjects(overlay) {
            path.clear();
            if subject.path().any(|node| {
                numbering
                    .position(node)
                    .map(|at| path.push(at as i32))
                    .is_none()
            }) {
                continue;
            }
            for value in subject.values {
                positions.extend_from_slice(&path);
                texts.push(self.values.canonical(value));
            }
        }
        (positions, texts)
    }

    /// Every value of `overlay` for an engine to take, refusing values whose
    /// subject `numbering` does not number, as a write refuses them.
    pub fn values_at(
        &self,
        store: &Store,
        overlay: usize,
        numbering: &Numbering,
    ) -> Done<OverlayValues> {
        self.intact(store)?;
        let mut values = ValuesBuilder::default();
        let mut path = Vec::new();
        for subject in self.subjects(overlay) {
            path.clear();
            for node in subject.path() {
                let Some(at) = numbering.position(node) else {
                    return error(format!(
                        "Overlay values name node {node}, which the numbering does not number"
                    ));
                };
                path.push(at as i32);
            }
            for value in subject.values {
                values.push_pooled(&path, &self.values, value);
            }
        }
        Ok(values.done())
    }
}
#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::overlay::error::Refusal;
    use crate::spec::Spec;

    const SPEC: &str = include_str!("../../../../../corpus/specs/micro-sbom.json");
    const OVERLAYS: &str = include_str!("../../../../../src/overlay/micro-sbom-overlays.json");
    const EXAMPLE: &str = include_str!("../../../../../corpus/documents/spec-example.json");
    const DOCUMENT: &str = concat!(
        r#"{"spec":"micro-sbom","version":1,"k":[{"i":"a@1"}],"d":[{"p":0}],"#,
        r#""g":[{"d":[0],"n":"main"}],"m":[{"d":[0],"k":"."},{"k":"b"}],"#,
        r#""w":[{"m":[0],"r":0}],"p":[{"t":"example","w":[0]}]}"#
    );

    // A store of DOCUMENT, its overlays, and its producer, workspace and members.
    fn held() -> (Store, Held, [i32; 4]) {
        let spec = Arc::new(Spec::compile(SPEC).expect("a spec"));
        let subjects: Vec<String> = spec.subjects.iter().map(|s| s.name.clone()).collect();
        let registry = || Registry::compile(&[OVERLAYS], &subjects).expect("a registry");
        let mut store = Store::new(spec.clone());
        let numbering = store.load(DOCUMENT.as_bytes()).expect("a document");
        let node = |kind: &str, at: usize| {
            numbering.tables[spec.kind_named(kind).expect("a kind")]
                .get(at)
                .expect("a node")
        };
        let nodes = [
            node("producer", 0),
            node("workspace", 0),
            node("member", 0),
            node("member", 1),
        ];
        let held = Held::new(&registry(), registry()).expect("overlays");
        (store, held, nodes)
    }

    fn refusal(set: Read<()>) -> String {
        match set {
            Err(Refusal::Overlay(error)) => error.message(),
            Err(Refusal::Fail(fail)) => format!("{fail:?}"),
            other => panic!("not refused: {:?}", other.is_ok()),
        }
    }

    #[test]
    fn holds_each_distinct_value_of_a_repeatable_overlay_once() {
        let (mut store, mut held, [p, w, m, _]) = held();
        for file in ["b", "a", "b"] {
            let value = format!(r#"{{"file":"{file}"}}"#);
            held.set(&store, "definedAt", &[p, w, m], &value)
                .expect("a value");
        }
        let document = held.document(&mut store).expect("a document");
        assert!(document.ends_with(
            r#""o":[{"e":[[0,1]],"n":"definedAt","s":[],"u":1},{"e":["a","b"],"n":"definedAt//file","s":[],"u":2}]}"#
        ), "{document}");
    }

    // Two workspaces of 120 members each, each member at one of 40 files of
    // its workspace's, or of one set the two share.
    fn located(shared: bool) -> String {
        let spec = Arc::new(Spec::compile(SPEC).expect("a spec"));
        let subjects: Vec<String> = spec.subjects.iter().map(|s| s.name.clone()).collect();
        let registry = || Registry::compile(&[OVERLAYS], &subjects).expect("a registry");
        let members: Vec<String> = (0..240)
            .map(|at| format!(r#"{{"k":"m{at:03}"}}"#))
            .collect();
        let listed = |from: usize| {
            (from..from + 120)
                .map(|at| at.to_string())
                .collect::<Vec<_>>()
                .join(",")
        };
        let document = format!(
            r#"{{"spec":"micro-sbom","version":1,"m":[{}],"w":[{{"m":[{}],"r":0}},{{"m":[{}],"r":120}}],"p":[{{"t":"example","w":[0,1]}}]}}"#,
            members.join(","),
            listed(0),
            listed(120),
        );
        let mut store = Store::new(spec.clone());
        let numbering = store.load(document.as_bytes()).expect("a document");
        let node = |kind: &str, at: usize| {
            numbering.tables[spec.kind_named(kind).expect("a kind")]
                .get(at)
                .expect("a node")
        };
        let mut held = Held::new(&registry(), registry()).expect("overlays");
        for at in 0..240 {
            let workspace = at / 120;
            let set = if shared { 0 } else { workspace };
            let value = format!(r#"{{"file":"f{set}-{:02}"}}"#, at % 40);
            let path = [
                node("producer", 0),
                node("workspace", workspace),
                node("member", at),
            ];
            held.set(&store, "definedAt", &path, &value)
                .expect("a value");
        }
        held.document(&mut store).expect("a document")
    }

    // A document of two workspaces of 120 members each with values of
    // several overlays, a producer's claims among them, and its spec.
    fn valued() -> (Arc<Spec>, String) {
        let spec = Arc::new(Spec::compile(SPEC).expect("a spec"));
        let source = located(false);
        let mut store = Store::new(spec.clone());
        let numbering = store.load(source.as_bytes()).expect("a document");
        let node = |kind: &str, at: usize| {
            numbering.tables[spec.kind_named(kind).expect("a kind")]
                .get(at)
                .expect("a node")
        };
        let (p, w) = (node("producer", 0), node("workspace", 1));
        let mut held = Held::new(&registry(&spec), registry(&spec)).expect("overlays");
        held.set(&store, "producer", &[p], r#"{"name":"a"}"#)
            .expect("a value");
        let producer = held.overlay("producer").expect("an overlay");
        held.set_at(&store, producer, &[p], r#"{"name":"b"}"#, true)
            .expect("a claim");
        held.set(&store, "environment", &[p, w], r#"{"A":"1"}"#)
            .expect("a value");
        for at in (120..240).step_by(3) {
            let value = format!(r#"{{"file":"g{:02}"}}"#, at % 7);
            held.set(&store, "definedAt", &[p, w, node("member", at)], &value)
                .expect("a value");
        }
        (spec, held.document(&mut store).expect("a document"))
    }

    const MORE: &str = r#"{"overlays":[
        {"name":"t.group","subject":"group","repeatable":false,"value":{"type":"string"},"written":true},
        {"name":"t.use","subject":"use","repeatable":true,"value":{"type":"string"},"written":true},
        {"name":"t.package","subject":"package","repeatable":true,"value":{"type":"natural"},"written":true},
        {"name":"t.notes","subject":"producerPackage","repeatable":false,"value":{"type":"string"},"written":true}
    ]}"#;

    fn registry(spec: &Spec) -> Registry {
        registry_of(spec, &[OVERLAYS, MORE])
    }

    fn registry_of(spec: &Spec, sources: &[&str]) -> Registry {
        let subjects: Vec<String> = spec.subjects.iter().map(|s| s.name.clone()).collect();
        Registry::compile(sources, &subjects).expect("a registry")
    }

    // An overlay of each subject kind, and whether it holds one value.
    const EVERYWHERE: [(&str, bool); 8] = [
        ("producer", true),
        ("environment", true),
        ("definedAt", false),
        ("declarations", false),
        ("t.group", true),
        ("t.use", false),
        ("t.package", false),
        ("t.notes", true),
    ];

    fn text_of(key: &str, at: usize) -> String {
        match key {
            "producer" => format!(r#"{{"name":"p{at}"}}"#),
            "environment" => format!(r#"{{"K":"{at}"}}"#),
            "definedAt" | "declarations" => format!(r#"{{"file":"f{}"}}"#, at % 3),
            "t.package" => (at % 4).to_string(),
            _ => format!(r#""{key}{}""#, at % 5),
        }
    }

    fn kind_of(held: &Held, overlay: usize) -> String {
        match &held.owners.all()[overlay].spec {
            Declaration::Overlay { subject, .. } => subject.clone(),
            Declaration::Shared { .. } => panic!("an overlay"),
        }
    }

    // The paths of nodes of the store's subjects of `kind`, in walk order.
    fn subjects_of(store: &mut Store, kind: &str) -> Vec<Vec<i32>> {
        let numbering = store.numbering(store.size()).expect("a numbering");
        let records = store
            .prefix(store.size())
            .and_then(|prefix| prefix.numbered_records(&numbering))
            .expect("records");
        let spec = store.shared_spec().clone();
        let order: Vec<i32> = numbering.order(&spec).collect();
        let graph = Graph::new(&spec, records);
        let mut trees = Trees::new(spec.clone(), graph, TreeMeter::new(f64::INFINITY));
        let mut paths = Vec::new();
        trees
            .for_each(kind, &mut |path| {
                paths.push(path.iter().map(|&at| order[at as usize]).collect());
                Ok(())
            })
            .expect("subjects");
        paths
    }

    // The §10 example's graph under two producers, with values of an overlay
    // of each subject kind on every other subject, a second claim or value on
    // the first.
    fn everywhere() -> (Arc<Spec>, String) {
        let spec = Arc::new(Spec::compile(SPEC).expect("a spec"));
        let mut store = Store::new(spec.clone());
        store.load(EXAMPLE.as_bytes()).expect("a document");
        let other = EXAMPLE.replace(r#""t":"maven""#, r#""t":"other""#);
        store
            .add_document(other.as_bytes(), false)
            .expect("a document");
        let mut held = Held::new(&registry(&spec), registry(&spec)).expect("overlays");
        for (key, single) in EVERYWHERE {
            let overlay = held.overlay(key).expect("an overlay");
            let paths = subjects_of(&mut store, &kind_of(&held, overlay));
            assert!(paths.len() > 1, "{key} has subjects");
            for (at, path) in paths.iter().enumerate().step_by(2) {
                held.set(&store, key, path, &text_of(key, at))
                    .expect("a value");
            }
            held.set_at(&store, overlay, &paths[0], &text_of(key, 1), single)
                .expect("a value");
        }
        (spec, held.document(&mut store).expect("a document"))
    }

    // A host's change to each overlay: a claim or value added to a subject the
    // document has values of, a value of a subject it has none of, and a
    // third subject's loaded values held unchanged.
    fn changed_everywhere(
        store: &mut Store,
        held: &mut Held,
        loaded: &mut Loaded,
        numbering: &Numbering,
        pairs: &[(usize, usize)],
    ) {
        for (key, single) in EVERYWHERE {
            let overlay = held.overlay(key).expect("an overlay");
            let &pair = pairs
                .iter()
                .find(|&&(at, _)| at == overlay)
                .expect("a loaded overlay");
            let paths = subjects_of(store, &kind_of(held, overlay));
            pull(store, held, loaded, numbering, pair, &paths[0]);
            held.set_at(store, overlay, &paths[0], &text_of(key, 7), single)
                .expect("a value");
            held.set(store, key, &paths[1], &text_of(key, 8))
                .expect("a value");
            if let Some(path) = paths.get(2) {
                pull(store, held, loaded, numbering, pair, path);
            }
        }
    }

    type Opened = (Store, Arc<Numbering>, Loaded, Held, Vec<(usize, usize)>);

    // `document` loaded, and its overlays held as their keys' by index in the loaded ones.
    fn loaded(spec: &Arc<Spec>, document: &str) -> Opened {
        let registry = registry(spec);
        loaded_under(spec, document, &registry, &registry)
    }

    // `document`'s declaration block, by members' names.
    fn declaration_block(spec: &Spec, document: &str) -> String {
        let document: serde_json::Value = serde_json::from_str(document).expect("a document");
        let named = |record: &serde_json::Value| {
            let record = record.as_object().expect("a declaration");
            let named = record.iter().map(|(key, value)| {
                let names = &spec.declarations.keys;
                let (name, _) = names.iter().find(|(_, of)| of == key).expect("a member");
                (name.clone(), value.clone())
            });
            serde_json::Value::Object(named.collect())
        };
        match &document[&spec.declarations.key] {
            serde_json::Value::Array(records) => {
                serde_json::Value::Array(records.iter().map(named).collect()).to_string()
            }
            _ => "[]".to_string(),
        }
    }

    // `document` loaded under `registry`, each overlay it lacks owned by its
    // key and its declaration in the document, as a host owns it.
    fn loaded_under(
        spec: &Arc<Spec>,
        document: &str,
        registry: &Registry,
        built_ins: &Registry,
    ) -> Opened {
        let mut store = Store::new(spec.clone());
        let numbering = store.load(document.as_bytes()).expect("a document");
        let records = store
            .prefix(store.size())
            .and_then(|prefix| prefix.numbered_records(&numbering))
            .expect("records");
        let loaded = crate::overlay::load::load(
            spec.clone(),
            document.as_bytes(),
            records,
            registry,
            built_ins.clone(),
            crate::overlay::load::LoadOptions::default(),
        )
        .unwrap_or_else(|_| panic!("overlays"));
        let mut held = Held::new(registry, built_ins.clone()).expect("overlays");
        let block = declaration_block(spec, document);
        let pairs = (0..loaded.overlays.len())
            .map(|at| {
                let key = &loaded.overlays[at].key;
                let owner = loaded.owners.owner(key).expect("an owner");
                let overlay = match (owner.registered, &owner.declared) {
                    (false, Some(declared)) => {
                        let at = loaded.owners.declaration_index(declared);
                        let at = at.expect("a declaration read");
                        held.own(key, &declared.name, Some((&block, at)), &store)
                            .expect("an overlay")
                    }
                    _ => held.overlay(key).expect("an overlay"),
                };
                (overlay, at)
            })
            .collect();
        (store, numbering, loaded, held, pairs)
    }

    // Holds the subject's loaded values of one overlay, as a host's set does first.
    fn pull(
        store: &Store,
        held: &mut Held,
        loaded: &mut Loaded,
        numbering: &Numbering,
        (overlay, at): (usize, usize),
        path: &[i32],
    ) {
        let mut positions = Vec::new();
        if !numbering.positions_of(path.iter().copied(), &mut positions) {
            return;
        }
        if let Some(values) = loaded.values(at, &positions).expect("values") {
            held.pull(
                store,
                overlay,
                path,
                &loaded.values,
                &values,
                &mut ValueCopies::default(),
            )
            .expect("pulled");
        }
    }

    type Change<'a> = &'a dyn Fn(&mut Store, &mut Held, &mut Loaded, &Numbering, &[(usize, usize)]);

    // The overlays loaded and how they pair with those held, where a write reads them.
    type Below<'a> = Option<(&'a mut Loaded, &'a Arc<Numbering>, &'a [(usize, usize)])>;

    fn micrograph(store: &mut Store, held: &mut Held, below: Below) -> String {
        let beneath = below.map(|(loaded, numbering, overlays)| Beneath {
            loaded,
            numbering,
            overlays,
        });
        let mut pieces = held.write(store, beneath).expect("a document");
        pieces.text(store.records())
    }

    fn macrograph(store: &mut Store, held: &mut Held, below: Below) -> String {
        let meter = || TreeMeter::new(f64::INFINITY);
        let Some((loaded, numbering, overlays)) = below else {
            let (mut text, _) = held.macrograph(store, meter(), None).expect("a macrograph");
            return text.text(held, None).expect("a macrograph");
        };
        let beneath = Beneath {
            loaded: &mut *loaded,
            numbering,
            overlays,
        };
        let (mut text, _) = held
            .macrograph(store, meter(), Some(beneath))
            .expect("a macrograph");
        text.text(held, Some(loaded)).expect("a macrograph")
    }

    // The micrograph `change` leaves, written with the loaded values beneath
    // those held, and written once every loaded value is held.
    fn layered_and_pulled(change: Change) -> (String, String) {
        let (spec, document) = valued();
        written_both(&spec, &document, change, micrograph)
    }

    // What `write` writes of `document` once changed, with the loaded values
    // beneath those held, and once every loaded value is held.
    fn written_both(
        spec: &Arc<Spec>,
        document: &str,
        change: Change,
        write: fn(&mut Store, &mut Held, Below) -> String,
    ) -> (String, String) {
        written_both_by(&|| loaded(spec, document), spec, change, write)
    }

    fn written_both_by(
        open: &dyn Fn() -> Opened,
        spec: &Arc<Spec>,
        change: Change,
        write: fn(&mut Store, &mut Held, Below) -> String,
    ) -> (String, String) {
        let mut written = Vec::new();
        for pulled in [false, true] {
            let (mut store, numbering, mut loaded, mut held, pairs) = open();
            change(&mut store, &mut held, &mut loaded, &numbering, &pairs);
            if pulled {
                for &(overlay, at) in &pairs {
                    let mut paths = Vec::new();
                    loaded
                        .each_at(at, &mut |_, positions, _| {
                            paths.push(positions.to_vec());
                            Ok(())
                        })
                        .expect("subjects");
                    for positions in paths {
                        let path: Vec<i32> = positions
                            .iter()
                            .map(|&at| numbering.node(spec, at as usize).expect("a node"))
                            .collect();
                        if !held.holds(overlay, &path) {
                            pull(
                                &store,
                                &mut held,
                                &mut loaded,
                                &numbering,
                                (overlay, at),
                                &path,
                            );
                        }
                    }
                }
            }
            let below = (!pulled).then_some((&mut loaded, &numbering, &pairs[..]));
            written.push(write(&mut store, &mut held, below));
        }
        let pulled = written.pop().expect("pulled");
        (written.pop().expect("layered"), pulled)
    }

    // The loaded producer, its workspaces, and the second's first two members.
    fn nodes(spec: &Spec, numbering: &Numbering) -> [i32; 5] {
        let node = |kind: &str, at: usize| {
            numbering.tables[spec.kind_named(kind).expect("a kind")]
                .get(at)
                .expect("a node")
        };
        [
            node("producer", 0),
            node("workspace", 0),
            node("workspace", 1),
            node("member", 120),
            node("member", 121),
        ]
    }

    // A host's change: a held repeatable subject the document has values of
    // too, one it has none of, a single-valued one's second claim, and a new value.
    fn changed(
        store: &mut Store,
        held: &mut Held,
        loaded: &mut Loaded,
        numbering: &Numbering,
        pairs: &[(usize, usize)],
    ) {
        let [p, w0, w1, first, second] = nodes(&store.shared_spec().clone(), numbering);
        let pair = |key: &str| {
            let overlay = held.overlay(key).expect("an overlay");
            *pairs
                .iter()
                .find(|&&(at, _)| at == overlay)
                .expect("a loaded overlay")
        };
        let (defined, producer, environment) =
            (pair("definedAt"), pair("producer"), pair("environment"));
        for path in [[p, w1, first], [p, w1, second]] {
            pull(store, held, loaded, numbering, defined, &path);
            held.set(store, "definedAt", &path, r#"{"file":"h"}"#)
                .expect("a value");
        }
        pull(store, held, loaded, numbering, producer, &[p]);
        held.set_at(store, producer.0, &[p], r#"{"name":"c"}"#, true)
            .expect("a claim");
        pull(store, held, loaded, numbering, environment, &[p, w0]);
        held.set(store, "environment", &[p, w0], r#"{"B":"2"}"#)
            .expect("a value");
    }

    const ANOTHER: &str = r#"{"spec":"micro-sbom","version":1,"m":[{"k":"a"}],"w":[{"m":[0],"r":0}],"p":[{"t":"example","w":[0]}]}"#;

    #[test]
    fn writes_loaded_values_beneath_held_ones_as_pulled_ones() {
        let (layered, pulled) = layered_and_pulled(&|_, _, _, _, _| {});
        assert_eq!(layered, pulled);
        let (layered, pulled) = layered_and_pulled(&changed);
        assert_eq!(layered, pulled);
        assert!(layered.contains(r#""h""#) && layered.contains(r#""c""#));
    }

    #[test]
    fn writes_loaded_values_by_path_once_the_store_grew() {
        let (layered, pulled) = layered_and_pulled(&|store, held, loaded, numbering, pairs| {
            store
                .add_document(ANOTHER.as_bytes(), false)
                .expect("a document");
            let grown = store.numbering(store.size()).expect("a numbering");
            let [.., first, _] = nodes(&store.shared_spec().clone(), numbering);
            assert_ne!(grown.position(first), numbering.position(first));
            changed(store, held, loaded, numbering, pairs);
        });
        assert_eq!(layered, pulled);
        assert!(layered.contains(r#"{"k":"a"}"#));
    }

    #[test]
    fn refuses_values_read_under_another_declaration() {
        let (spec, document) = valued();
        let (mut store, numbering, mut loaded, mut held, mut pairs) = loaded(&spec, &document);
        let producer = held.overlay("producer").expect("an overlay");
        let held_environment = held.overlay("environment").expect("an overlay");
        let environment = pairs.iter().find(|&&(at, _)| at == held_environment);
        let environment = environment.expect("a loaded overlay").1;
        pairs.retain(|&(at, _)| at != producer);
        pairs.push((producer, environment));
        let beneath = Beneath {
            loaded: &mut loaded,
            numbering: &numbering,
            overlays: &pairs,
        };
        assert!(
            refusal(held.write(&mut store, Some(beneath)).map(|_| ()))
                .contains("Overlay producer was read under another declaration")
        );
        let unpaired = [
            vec![(producer, loaded.overlays.len())],
            vec![(held.owners.all().len(), environment)],
            vec![
                (held_environment, environment),
                (held_environment, environment),
            ],
        ];
        for pairs in unpaired {
            let beneath = Beneath {
                loaded: &mut loaded,
                numbering: &numbering,
                overlays: &pairs,
            };
            assert!(
                refusal(held.write(&mut store, Some(beneath)).map(|_| ()))
                    .contains("No one overlay pairs with loaded overlay")
            );
        }
    }

    #[test]
    fn writes_loaded_values_in_step_while_the_store_numbers_its_nodes_alike() {
        let (layered, pulled) = layered_and_pulled(&|store, held, loaded, numbering, pairs| {
            let package = store.spec().kind_named("package").expect("a kind") as i32;
            let id: Vec<u16> = "z@1".encode_utf16().collect();
            store
                .add(&[package, id.len() as i32], &id)
                .expect("a package");
            let grown = store.numbering(store.size()).expect("a numbering");
            assert!(!std::ptr::eq(&*grown, numbering) && grown.tables == numbering.tables);
            changed(store, held, loaded, numbering, pairs);
        });
        assert_eq!(layered, pulled);
    }

    #[test]
    fn writes_loaded_values_of_each_subject_kind_beneath_held_ones() {
        let (spec, document) = everywhere();
        for write in [micrograph, macrograph] {
            let (layered, pulled) = written_both(&spec, &document, &|_, _, _, _, _| {}, write);
            assert_eq!(layered, pulled);
            let (layered, pulled) = written_both(&spec, &document, &changed_everywhere, write);
            assert_eq!(layered, pulled);
            assert!(layered.contains("t.use0") && layered.contains("t.notes4"));
        }
    }

    #[test]
    fn writes_a_macrograph_of_loaded_values_once_the_store_grew() {
        let (spec, document) = everywhere();
        fn another(
            store: &mut Store,
            held: &mut Held,
            loaded: &mut Loaded,
            numbering: &Numbering,
            pairs: &[(usize, usize)],
        ) {
            store
                .add_document(ANOTHER.as_bytes(), false)
                .expect("a document");
            let grown = store.numbering(store.size()).expect("a numbering");
            assert!(grown.tables != numbering.tables);
            changed_everywhere(store, held, loaded, numbering, pairs);
        }
        fn package(
            store: &mut Store,
            held: &mut Held,
            loaded: &mut Loaded,
            numbering: &Numbering,
            pairs: &[(usize, usize)],
        ) {
            let package = store.spec().kind_named("package").expect("a kind") as i32;
            let id: Vec<u16> = "z@1".encode_utf16().collect();
            store
                .add(&[package, id.len() as i32], &id)
                .expect("a package");
            let grown = store.numbering(store.size()).expect("a numbering");
            assert!(grown.tables == numbering.tables);
            changed_everywhere(store, held, loaded, numbering, pairs);
        }
        let changes: [Change; 2] = [&another, &package];
        for change in changes {
            let (layered, pulled) = written_both(&spec, &document, change, macrograph);
            assert_eq!(layered, pulled);
        }
    }

    const DECLARED: &str = r#"{"types":{"t.note":{"type":"string"}},"shared":["t.note"],"overlays":[
        {"name":"t.first","subject":"producer","repeatable":false,"value":{"type":"string"},"written":true},
        {"name":"t.lists","subject":"member","repeatable":false,"value":{"type":"list","items":{"ref":"t.note"}},"written":true},
        {"name":"t.tag","subject":"workspace","repeatable":false,"value":{"type":"string"},"written":true}
    ]}"#;

    const TAGGED: &str = r#"{"overlays":[
        {"name":"t.tag","subject":"workspace","repeatable":false,"value":{"type":"string"},"written":true}
    ]}"#;

    // A document declaring DECLARED's overlays, with values of each.
    fn declared() -> (Arc<Spec>, String) {
        let spec = Arc::new(Spec::compile(SPEC).expect("a spec"));
        let mut store = Store::new(spec.clone());
        let numbering = store.load(located(false).as_bytes()).expect("a document");
        let node = |kind: &str, at: usize| {
            numbering.tables[spec.kind_named(kind).expect("a kind")]
                .get(at)
                .expect("a node")
        };
        let registry = registry_of(&spec, &[OVERLAYS, DECLARED]);
        let mut held = Held::new(&registry, registry_of(&spec, &[OVERLAYS])).expect("overlays");
        let p = node("producer", 0);
        held.set(&store, "t.first", &[p], r#""one""#)
            .expect("a value");
        for at in 0..2 {
            held.set(
                &store,
                "t.tag",
                &[p, node("workspace", at)],
                &format!(r#""w{at}""#),
            )
            .expect("a value");
        }
        for at in (0..240).step_by(2) {
            let path = [p, node("workspace", at / 120), node("member", at)];
            let value = format!(r#"["n{}","n{}"]"#, at % 3, at % 5);
            held.set(&store, "t.lists", &path, &value).expect("a value");
        }
        (spec, held.document(&mut store).expect("a document"))
    }

    // The store grown by another document, and a held claim of a declared
    // overlay on a subject with a loaded one.
    fn grown_declared(
        store: &mut Store,
        held: &mut Held,
        loaded: &mut Loaded,
        numbering: &Numbering,
        pairs: &[(usize, usize)],
    ) {
        store
            .add_document(ANOTHER.as_bytes(), false)
            .expect("a document");
        let [p, _, w1, first, _] = nodes(&store.shared_spec().clone(), numbering);
        let lists = loaded
            .owners
            .all()
            .iter()
            .find(|owner| owner.name == "t.lists");
        let key = lists.expect("a loaded overlay").key.clone();
        let overlay = held.overlay(&key).expect("an overlay");
        let &pair = pairs
            .iter()
            .find(|&&(at, _)| at == overlay)
            .expect("a loaded overlay");
        pull(store, held, loaded, numbering, pair, &[p, w1, first]);
        held.set_at(store, overlay, &[p, w1, first], r#"["n9"]"#, true)
            .expect("a claim");
    }

    // Under registries lacking all of DECLARED, all but `t.tag`, and none.
    fn declared_written(
        change: Change,
        write: fn(&mut Store, &mut Held, Below) -> String,
    ) -> (String, Vec<String>) {
        let (spec, document) = declared();
        let built_ins = registry_of(&spec, &[OVERLAYS]);
        let mut written = Vec::new();
        for sources in [&[OVERLAYS][..], &[OVERLAYS, TAGGED], &[OVERLAYS, DECLARED]] {
            let registry = registry_of(&spec, sources);
            let open = || loaded_under(&spec, &document, &registry, &built_ins);
            let (_, _, loaded, held, _) = open();
            let note = |owners: &Owners| {
                let note = owners.all().iter().find(|owner| owner.name == "t.note");
                note.map(|owner| (owner.key.clone(), owner.registered))
            };
            let (held, loaded) = (note(&held.owners), note(&loaded.owners));
            assert!(
                held != loaded || loaded.is_some_and(|(_, registered)| registered),
                "the held and the loaded overlays key a shared type the registry lacks apart"
            );
            let (layered, pulled) = written_both_by(&open, &spec, change, write);
            assert_eq!(layered, pulled);
            written.push(layered);
        }
        (document, written)
    }

    #[test]
    fn writes_a_micrograph_of_declared_overlays_the_registry_lacks() {
        let (document, written) = declared_written(&|_, _, _, _, _| {}, micrograph);
        assert!(written.iter().all(|each| *each == document));
    }

    #[test]
    fn writes_a_micrograph_of_declared_overlays_the_registry_lacks_once_grown() {
        let (_, written) = declared_written(&grown_declared, micrograph);
        assert!(
            written
                .iter()
                .all(|each| *each == written[0] && each.contains("n9"))
        );
    }

    #[test]
    fn writes_a_macrograph_of_declared_overlays_the_registry_lacks() {
        let (_, written) = declared_written(&|_, _, _, _, _| {}, macrograph);
        assert!(written.iter().all(|each| *each == written[0]));
    }

    #[test]
    fn writes_a_macrograph_of_declared_overlays_the_registry_lacks_once_grown() {
        let (_, written) = declared_written(&grown_declared, macrograph);
        assert!(
            written
                .iter()
                .all(|each| *each == written[0] && each.contains("n9"))
        );
    }

    #[test]
    fn refuses_to_write_on_without_the_overlays_a_macrograph_began_over() {
        let (spec, document) = everywhere();
        let (mut store, numbering, mut loaded, mut held, pairs) = loaded(&spec, &document);
        let beneath = Beneath {
            loaded: &mut loaded,
            numbering: &numbering,
            overlays: &pairs,
        };
        let meter = TreeMeter::new(f64::INFINITY);
        let (mut text, _) = held
            .macrograph(&mut store, meter, Some(beneath))
            .expect("a macrograph");
        let next = text.next(&mut held, None, 16).map(|_| ());
        assert!(refusal(next).contains("which are not given"));
        assert!(text.next(&mut held, Some(&mut loaded), 16).is_ok());
    }

    // What a micrograph and a macrograph write of `held` refuse, `beneath` it.
    fn refusals(store: &mut Store, held: &mut Held, mut beneath: Below) -> [String; 2] {
        let micro = {
            let beneath = beneath
                .as_mut()
                .map(|(loaded, numbering, overlays)| Beneath {
                    loaded,
                    numbering,
                    overlays,
                });
            held.write(store, beneath).map(|_| ())
        };
        let macro_ = {
            let meter = TreeMeter::new(f64::INFINITY);
            let (begun, loaded) = match beneath {
                Some((loaded, numbering, overlays)) => {
                    let beneath = Beneath {
                        loaded: &mut *loaded,
                        numbering,
                        overlays,
                    };
                    (held.macrograph(store, meter, Some(beneath)), Some(loaded))
                }
                None => (held.macrograph(store, meter, None), None),
            };
            begun.and_then(|(mut text, _)| text.text(held, loaded).map(|_| ()))
        };
        [refusal(micro), refusal(macro_)]
    }

    #[test]
    fn refuses_a_held_value_of_no_levels_as_once_its_loaded_one_is_held() {
        const NOWHERE: &str = r#"{"overlays":[{"name":"t.nowhere","subject":"nowhere","repeatable":false,"value":{"type":"string"},"written":true}]}"#;
        let text = SPEC.replacen(r#""subjects": {"#, r#""subjects": {"nowhere": [],"#, 1);
        let spec = Arc::new(Spec::compile(&text).expect("a spec"));
        let subjects: Vec<String> = spec.subjects.iter().map(|s| s.name.clone()).collect();
        let registry = Registry::compile(&[OVERLAYS, NOWHERE], &subjects).expect("a registry");
        let record = r#","o":[{"n":"t.nowhere","s":[],"u":1,"e":["x"]}]}"#;
        let document = format!("{}{record}", &DOCUMENT[..DOCUMENT.len() - 1]);
        for grown in [false, true] {
            let mut written = Vec::new();
            for pulled in [false, true] {
                let mut store = Store::new(spec.clone());
                let numbering = store.load(document.as_bytes()).expect("a document");
                let records = store
                    .prefix(store.size())
                    .and_then(|prefix| prefix.numbered_records(&numbering))
                    .expect("records");
                let mut loaded = crate::overlay::load::load(
                    spec.clone(),
                    document.as_bytes(),
                    records,
                    &registry,
                    registry.clone(),
                    crate::overlay::load::LoadOptions::default(),
                )
                .unwrap_or_else(|_| panic!("overlays"));
                if grown {
                    let other = DOCUMENT.replace(r#""t":"example""#, r#""t":"other""#);
                    store
                        .add_document(other.as_bytes(), false)
                        .expect("a document");
                }
                let mut held = Held::new(&registry, registry.clone()).expect("overlays");
                let overlay = held.overlay("t.nowhere").expect("an overlay");
                let pairs = [(overlay, 0)];
                if pulled {
                    pull(&store, &mut held, &mut loaded, &numbering, pairs[0], &[]);
                }
                held.set_at(&store, overlay, &[], r#""y""#, true)
                    .expect("a claim");
                let below = (!pulled).then_some((&mut loaded, &numbering, &pairs[..]));
                written.push(refusals(&mut store, &mut held, below));
            }
            assert_eq!(written[0], written[1], "grown: {grown}");
        }
    }

    #[test]
    fn writes_a_record_per_scope_where_that_costs_less() {
        let scopes = |document: &str| -> Vec<String> {
            document
                .split(r#""n":"definedAt","s":"#)
                .skip(1)
                .map(|rest| rest[..rest.find(']').expect("a scope") + 1].to_string())
                .collect()
        };
        assert_eq!(scopes(&located(false)), ["[0,0]", "[0,1]"]);
        assert_eq!(scopes(&located(true)), ["[]"]);
    }

    #[test]
    fn hands_an_engine_every_value_or_refuses() {
        let (mut store, mut held, [p, w, ..]) = held();
        held.set(&store, "environment", &[p, w], r#"{"A":"1"}"#)
            .expect("a value");
        let overlay = held.overlay("environment").expect("an overlay");
        let numbering = store.numbering(store.size()).expect("a numbering");
        let values = held.values_at(&store, overlay, &numbering).expect("values");
        assert_eq!(values.len(), 1);
        let none = store.numbering(0).expect("a numbering");
        assert!(matches!(
            held.values_at(&store, overlay, &none),
            Err(Fail::Error(message)) if message.ends_with("which the numbering does not number")
        ));
    }

    #[test]
    fn refuses_a_second_value_of_a_single_valued_overlay() {
        let (store, mut held, [p, w, ..]) = held();
        held.set(&store, "environment", &[p, w], r#"{"A":"1"}"#)
            .expect("a value");
        held.set(&store, "environment", &[p, w], r#"{"A":"1"}"#)
            .expect("an equal value");
        assert_eq!(
            refusal(held.set(&store, "environment", &[p, w], r#"{"A":"2"}"#)),
            "O3: overlay environment has two values for one workspace"
        );
    }

    #[test]
    fn keeps_no_row_of_a_refused_set_many() {
        let (store, mut held, [p, w, m, n]) = held();
        let defined = held.overlay("definedAt").expect("an overlay") as i32;
        let environment = held.overlay("environment").expect("an overlay") as i32;
        let texts = [r#"{"file":"a"}"#, r#"{"A":"1"}"#, r#"{"A":"2"}"#].map(String::from);
        let rows = [
            [defined, 3, p, w, m, 0].as_slice(),
            &[defined, 3, p, w, n, 0],
            &[environment, 2, p, w, 1],
            &[environment, 2, p, w, 2],
        ]
        .concat();
        assert_eq!(
            refusal(held.set_many(&store, &rows, &texts)),
            "O3: overlay environment has two values for one workspace"
        );
        assert_eq!(held.size(defined as usize), 0);
        assert_eq!(held.size(environment as usize), 0);
        held.set_many(&store, &rows[..17], &texts).expect("values");
        assert_eq!(held.size(defined as usize), 2);
    }

    #[test]
    fn refuses_value_text_i_json_or_its_parser_refuses() {
        let (store, mut held, [p, w, ..]) = held();
        for text in [r#"{"A":"1","A":"2"}"#, "{\"A\":\"\u{ffff}\"}", "{", "{} x"] {
            assert!(matches!(
                held.set(&store, "environment", &[p, w], text),
                Err(Refusal::Fail(Fail::Text(message))) if message.starts_with("Overlay environment value text: ")
            ));
        }
    }

    #[test]
    fn refuses_a_value_its_type_refuses() {
        let (store, mut held, [p, w, ..]) = held();
        assert_eq!(
            refusal(held.set(&store, "environment", &[p, w], r#"{"A":1}"#)),
            r#"O3: overlay environment refuses the value {"A":1}"#
        );
    }

    #[test]
    fn refuses_once_the_store_rolls_back_nodes_a_value_names() {
        let (mut store, mut held, [p, w, ..]) = held();
        let other = DOCUMENT.replace("a@1", "c@1").replace("example", "other");
        held.set(&store, "environment", &[p, w], "{}")
            .expect("a value");
        let mark = store.mark();
        store
            .add_document(other.as_bytes(), false)
            .expect("a document");
        store.roll_back(mark);
        held.document(&mut store)
            .expect("values a roll-back leaves alone");
        let before = store.size();
        let mark = store.mark();
        store
            .add_document(other.as_bytes(), false)
            .expect("a document");
        let spec = store.shared_spec().clone();
        let added = |kind: &str| {
            (before..store.size())
                .map(|node| node as i32)
                .find(|&node| spec.kinds[store.records().kind_of(node) as usize].name == kind)
                .expect("an added node")
        };
        let path = [added("producer"), added("workspace")];
        held.set(&store, "environment", &path, "{}")
            .expect("a value set after a harmless roll-back");
        store.roll_back(mark);
        let rolled_back = "The store rolled back nodes overlay values name";
        assert!(refusal(held.document(&mut store).map(|_| ())).contains(rolled_back));
        store
            .add_document(other.as_bytes(), false)
            .expect("a document");
        assert!(refusal(held.set(&store, "environment", &path, "{}")).contains(rolled_back));
        assert!(refusal(held.document(&mut store).map(|_| ())).contains(rolled_back));
        let (target, mut into, _) = self::held();
        let environment = held.overlay("environment").expect("an overlay");
        let nodes: Vec<i32> = (0..store.size() as i32).collect();
        let copied = into.copy(&target, &held, &store, environment, environment, &nodes);
        assert!(refusal(copied).contains(rolled_back));
    }

    #[test]
    fn refuses_a_path_that_names_no_subject() {
        let (store, mut held, [p, w, m, _]) = held();
        assert!(refusal(held.set(&store, "environment", &[p], "{}")).contains("by 1 nodes"));
        assert!(refusal(held.set(&store, "environment", &[p, m], "{}")).contains("as a workspace"));
        assert!(refusal(held.set(&store, "environment", &[w, w], "{}")).contains("as a producer"));
    }

    #[test]
    fn refuses_a_value_of_a_subject_the_document_lacks() {
        let (mut store, mut held, [p, w, _, b]) = held();
        held.set(&store, "definedAt", &[p, w, b], r#"{"file":"x"}"#)
            .expect("a member");
        assert!(
            refusal(held.document(&mut store).map(|_| ()))
                .contains("has 1 values for subjects the document has no member for")
        );
    }

    fn texts(held: &Held, values: Option<Vec<Id>>) -> Vec<String> {
        values
            .unwrap_or_default()
            .into_iter()
            .map(|value| held.pool().canonical(value))
            .collect()
    }

    #[test]
    fn rolls_back_every_value_a_refused_batch_set() {
        let (mut store, mut held, [p, w, m, b]) = held();
        let defined = held.overlay("definedAt").expect("an overlay");
        held.set(&store, "definedAt", &[p, w, m], r#"{"file":"a"}"#)
            .expect("a value");
        let before = held.document(&mut store).expect("a document");
        held.begin().expect("a batch");
        assert!(refusal(held.begin().map_err(Into::into)).contains("takes no other"));
        assert!(refusal(held.document(&mut store).map(|_| ())).contains("An atomic write is open"));
        held.set(&store, "definedAt", &[p, w, m], r#"{"file":"b"}"#)
            .expect("a second value");
        held.set(&store, "definedAt", &[p, w, b], r#"{"file":"c"}"#)
            .expect("another subject");
        held.set(&store, "environment", &[p, w], "{}")
            .expect("another overlay");
        assert!(
            held.set(&store, "environment", &[p, w], r#"{"A":"1"}"#)
                .is_err()
        );
        held.roll_back().expect("a batch to roll back");
        assert_eq!(held.size(defined), 1);
        assert_eq!(
            texts(&held, held.values(defined, &[p, w, m])),
            [r#"{"file":"a"}"#]
        );
        assert!(held.values(defined, &[p, w, b]).is_none());
        assert_eq!(held.document(&mut store).expect("a document"), before);
        held.begin().expect("a batch");
        held.set(&store, "definedAt", &[p, w, m], r#"{"file":"b"}"#)
            .expect("a second value");
        held.commit().expect("a batch to commit");
        assert_eq!(
            texts(&held, held.values(defined, &[p, w, m])),
            [r#"{"file":"a"}"#, r#"{"file":"b"}"#]
        );
        assert!(refusal(held.roll_back().map_err(Into::into)).contains("No atomic write"));
    }

    #[test]
    fn lists_subjects_under_a_scope() {
        let (store, mut held, [p, w, m, b]) = held();
        let defined = held.overlay("definedAt").expect("an overlay");
        held.set(&store, "definedAt", &[p, w, b], r#"{"file":"b"}"#)
            .expect("a value");
        held.set(&store, "definedAt", &[p, w, m], r#"{"file":"a"}"#)
            .expect("a value");
        let under = |held: &Held| -> HashMap<i32, Vec<String>> {
            held.under(defined, &[p, w])
                .into_iter()
                .map(|(node, values)| (node, texts(held, Some(values))))
                .collect()
        };
        assert_eq!(under(&held)[&b], [r#"{"file":"b"}"#]);
        assert_eq!(under(&held)[&m], [r#"{"file":"a"}"#]);
        held.set(&store, "definedAt", &[p, w, m], r#"{"file":"c"}"#)
            .expect("a value");
        assert_eq!(under(&held)[&m].len(), 2);
        assert!(held.under(defined, &[p]).is_empty());
    }

    #[test]
    fn holds_the_one_subject_of_no_levels() {
        let seed = RandomState::default();
        let value = parse(&mut Pool::default(), String::new, "1").expect("a value");
        let mut overlay = Overlay::default();
        let subject = overlay.add(&seed, &[], value);
        assert!(overlay.find(&seed, &[]) == Some((subject, value)));
        let mut path = vec![7];
        overlay.path(subject, &mut path);
        assert!(path.is_empty());
    }

    #[test]
    fn rolls_back_the_scopes_a_refused_batch_added() {
        let spec = Arc::new(Spec::compile(SPEC).expect("a spec"));
        let mut store = Store::new(spec.clone());
        let document = DOCUMENT.replace(
            r#""w":[{"m":[0],"r":0}],"p":[{"t":"example","w":[0]}]"#,
            r#""w":[{"m":[0],"r":0},{"m":[1],"r":1}],"p":[{"t":"example","w":[0,1]}]"#,
        );
        let numbering = store.load(document.as_bytes()).expect("a document");
        let node = |kind: &str, at: usize| {
            numbering.tables[spec.kind_named(kind).expect("a kind")]
                .get(at)
                .expect("a node")
        };
        let (p, w, v) = (
            node("producer", 0),
            node("workspace", 0),
            node("workspace", 1),
        );
        let (m, b) = (node("member", 0), node("member", 1));
        let mut held = held_of(&store);
        let defined = held.overlay("definedAt").expect("an overlay");
        let a = r#"{"file":"a"}"#;
        held.set(&store, "definedAt", &[p, w, m], a)
            .expect("a value");
        held.begin().expect("a batch");
        held.set(&store, "definedAt", &[p, v, m], a)
            .expect("a value");
        held.set(&store, "definedAt", &[p, v, b], a)
            .expect("a value");
        held.roll_back().expect("a batch to roll back");
        assert_eq!(held.overlays[defined].scopes(), 1);
        assert!(held.under(defined, &[p, v]).is_empty());
        assert_eq!(held.paths(defined), [p, w, m]);
        held.set(&store, "definedAt", &[p, v, b], a)
            .expect("a value");
        assert_eq!(held.paths(defined), [p, w, m, p, v, b]);
        assert!(held.values(defined, &[p, v, m]).is_none());
        let lasts = |held: &mut Held, scope: &[i32]| -> Vec<i32> {
            held.under(defined, scope)
                .into_iter()
                .map(|(last, _)| last)
                .collect()
        };
        assert_eq!(lasts(&mut held, &[p, w]), [m]);
        assert_eq!(lasts(&mut held, &[p, v]), [b]);
    }

    #[test]
    fn copies_values_onto_mapped_nodes_under_another_key() {
        let (mut store, mut held, [p, w, m, _]) = held();
        let mut into = held_of(&store);
        held.set(&store, "definedAt", &[p, w, m], r#"{"file":"a"}"#)
            .expect("a value");
        let unknown = into.own("example.none#0", "example.none", None, &store);
        assert!(refusal(unknown.map(|_| ()).map_err(Into::into)).contains("no built-in"));
        let from = held.overlay("definedAt").expect("an overlay");
        let to = into.overlay("definedAt").expect("an overlay");
        let mut nodes = vec![-1; store.size()];
        for node in [p, w, m] {
            nodes[node as usize] = node;
        }
        into.copy(&store, &held, &store, from, to, &nodes)
            .expect("values copied");
        assert_eq!(
            into.document(&mut store).expect("a document"),
            held.document(&mut store).expect("a document")
        );
        nodes[m as usize] = -1;
        assert!(
            refusal(into.copy(&store, &held, &store, from, to, &nodes)).contains("is not reached")
        );
    }

    #[test]
    fn adopts_values_of_another_pool_as_set() {
        let (mut store, mut held, [p, w, m, _]) = held();
        let mut into = held_of(&store);
        held.set(&store, "definedAt", &[p, w, m], r#"{"file":"a"}"#)
            .expect("a value");
        let overlay = held.overlay("definedAt").expect("an overlay");
        let values = held.values(overlay, &[p, w, m]).expect("values");
        into.adopt(
            &store,
            overlay,
            &[p, w, m],
            held.pool(),
            &values,
            &mut ValueCopies::default(),
        )
        .expect("values adopted");
        assert_eq!(
            into.document(&mut store).expect("a document"),
            held.document(&mut store).expect("a document")
        );
        let producer = into.overlay("producer").expect("an overlay");
        assert!(
            refusal(into.adopt(
                &store,
                producer,
                &[p],
                held.pool(),
                &values,
                &mut ValueCopies::default()
            ))
            .contains("O3")
        );
        let [a, b] = [r#"{"file":"a"}"#, r#"{"file":"b"}"#].map(|text| {
            let index = held.value(text).expect("a value");
            held.pool().id(index).expect("an id")
        });
        into.adopt(
            &store,
            overlay,
            &[p, w, m],
            held.pool(),
            &[b, a, b],
            &mut ValueCopies::default(),
        )
        .expect("values adopted");
        assert_eq!(
            texts(&into, into.values(overlay, &[p, w, m])),
            [r#"{"file":"a"}"#, r#"{"file":"b"}"#]
        );
        let two = [r#"{"name":"a"}"#, r#"{"name":"b"}"#].map(|text| {
            let index = held.value(text).expect("a value");
            held.pool().id(index).expect("an id")
        });
        into.adopt(
            &store,
            producer,
            &[p],
            held.pool(),
            &two[1..],
            &mut ValueCopies::default(),
        )
        .expect("a value adopted");
        into.adopt(
            &store,
            producer,
            &[p],
            held.pool(),
            &two,
            &mut ValueCopies::default(),
        )
        .expect("claims adopted");
        assert_eq!(
            texts(&into, into.values(producer, &[p])),
            [r#"{"name":"a"}"#, r#"{"name":"b"}"#]
        );
        assert_eq!(into.size(producer), 1);
        assert!(
            refusal(into.set(&store, "producer", &[p], r#"{"name":"c"}"#))
                .contains("has two values for one producer")
        );
        let document = into.document(&mut store).expect("a document");
        assert!(
            document.contains(r#"{"a":[0,0],"e":[0,1],"n":"producer","s":[],"u":1}"#),
            "{document}"
        );
    }

    #[test]
    fn owns_a_declared_overlay_by_a_hosts_key() {
        let (mut store, mut held, [p, w, ..]) = held();
        let declarations =
            r#"[{"name":"example.note","subject":"workspace","value":{"type":"string"}}]"#;
        let note = held
            .own(
                "example.note#3",
                "example.note",
                Some((declarations, 0)),
                &store,
            )
            .expect("an owner");
        assert_eq!(held.overlay("example.note#3"), Some(note));
        assert_eq!(
            held.own(
                "example.note#3",
                "example.note",
                Some((declarations, 0)),
                &store
            )
            .expect("the same owner"),
            note
        );
        assert!(
            held.own("environment", "environment", None, &store)
                .is_err()
        );
        let built_in = r#"[{"name":"environment","subject":"workspace","value":{"type":"map","values":{"type":"string"}}}]"#;
        assert!(matches!(
            held.own("environment#0", "environment", Some((built_in, 0)), &store),
            Err(Fail::Error(message)) if message.contains("is declared, though it is a built-in")
        ));
        let later =
            r#"[{"name":"example.later","subject":"later-kind","value":{"type":"string"}}]"#;
        assert!(matches!(
            held.own("example.later", "example.later", Some((later, 0)), &store),
            Err(Fail::Error(message)) if message.contains("this writer does not know")
        ));
        held.set(&store, "example.note#3", &[p, w], r#""hello""#)
            .expect("a value");
        assert_eq!(
            refusal(held.set(&store, "example.note#3", &[p, w], "1")),
            "O3: overlay example.note refuses the value 1"
        );
        let document = held.document(&mut store).expect("a document");
        assert!(document.contains(r#""n":"example.note""#), "{document}");
    }

    #[test]
    fn writes_the_document_in_pieces_of_any_size() {
        let (mut store, mut held, [p, w, m, _]) = held();
        held.set(
            &store,
            "definedAt",
            &[p, w, m],
            r#"{"file":"\u00e9\ud83d\ude00"}"#,
        )
        .expect("a value");
        let whole = held.document(&mut store).expect("a document");
        for size in [2, 3, 7, 64, 1 << 20] {
            let mut pieces = held.write(&mut store, None).expect("pieces");
            let mut joined = String::new();
            while let Some(piece) = pieces.next(store.records(), size) {
                let units = piece.encode_utf16().count();
                assert!(units <= size, "{units} units in a piece of {size}");
                joined.push_str(&piece);
                if joined.len() < whole.len() {
                    assert!(units + 1 >= size, "a short piece before the end");
                }
            }
            assert_eq!(joined, whole);
        }
    }

    fn subjects(store: &Store) -> Vec<String> {
        store
            .spec()
            .subjects
            .iter()
            .map(|s| s.name.clone())
            .collect()
    }

    fn held_of(store: &Store) -> Held {
        let subjects = subjects(store);
        let registry = || Registry::compile(&[OVERLAYS], &subjects).expect("a registry");
        Held::new(&registry(), registry()).expect("overlays")
    }
}
