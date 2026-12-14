use foldhash::fast::RandomState;
use hashbrown::HashTable;
use rustc_hash::{FxHashMap as HashMap, FxHashSet};
use std::hash::BuildHasher;
use std::ops::Range;
use std::sync::Arc;

use serde_json::Value;

use crate::cache::{Cache, Nested, Victims};
use crate::memory::{Memory, Share};
use crate::overlay::json::{Id, Pool};
use crate::overlay::registry::{Declaration, Registry};
use crate::overlay::types::Type;
use crate::query::ends::Ends;
use crate::query::predicate::Resolved;
use crate::query::subjects::{SetBuilder, Space, SubjectSet};
use crate::util::bytes::{HeapBytes, shared_bytes, table_bytes};
use crate::util::js::canonical_json;
use crate::util::lists::{has_bit, set_bit, starts_cover};
use crate::work::{Done, Ticket, Work, error};

/// One overlay's values as the host holds them, in the host's order: each
/// value's subject path, kept as runs of paths that share all but their last
/// position, and each distinct value's canonical text once.
pub struct OverlayValues {
    runs: Vec<Run>,
    prefixes: Vec<i32>,
    lasts: Vec<i32>,
    mixed: Vec<u32>,
    texts: Vec<String>,
    hasher: RandomState,
    numbers: HashTable<u32>,
    share: Share,
}

impl HeapBytes for OverlayValues {
    fn heap_bytes(&self) -> usize {
        self.runs.capacity() * size_of::<Run>()
            + self.prefixes.heap_bytes()
            + self.lasts.heap_bytes()
            + self.mixed.heap_bytes()
            + self.texts.heap_bytes()
            + table_bytes::<u32>(self.numbers.capacity())
    }
}

// A run's values reach up to the next run's `first`. They are all `value`, or,
// when it is MIXED, those in `mixed` from `at`.
#[derive(Clone, Copy)]
struct Run {
    start: u32,
    end: u32,
    first: u32,
    value: u32,
    at: u32,
}

// No text is numbered so: a value is numbered below the count of values.
const MIXED: u32 = u32::MAX;

impl OverlayValues {
    /// Draws what they hold unless they drew already, refused if the engine has no room.
    pub fn draw(self: &Arc<Self>, memory: &Arc<Memory>, operator: &str) -> Done<()> {
        self.share.draw(memory, operator, shared_bytes(self))
    }

    pub fn len(&self) -> usize {
        self.lasts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lasts.is_empty()
    }

    /// The number of the value at `at`, the same for equal texts.
    pub fn value(&self, at: usize) -> u32 {
        let run = self.run_of(at);
        match run.value {
            MIXED => self.mixed[run.at as usize + at - run.first as usize],
            value => value,
        }
    }

    pub fn texts(&self) -> &[String] {
        &self.texts
    }

    pub fn text(&self, at: usize) -> &str {
        &self.texts[self.value(at) as usize]
    }

    pub fn numbered(&self, text: &str) -> Option<u32> {
        let hash = self.hasher.hash_one(text);
        self.numbers
            .find(hash, |&at| self.texts[at as usize] == text)
            .copied()
    }

    pub fn last(&self, at: usize) -> i32 {
        self.lasts[at]
    }

    /// Each run's prefix, its values and their numbers.
    pub fn runs(&self) -> impl Iterator<Item = (&[i32], Range<usize>, Numbers<'_>)> {
        self.runs.iter().enumerate().map(|(at, run)| {
            let end = self
                .runs
                .get(at + 1)
                .map_or(self.lasts.len(), |next| next.first as usize);
            let numbers = match run.value {
                MIXED => {
                    let from = run.at as usize;
                    Numbers::Each(&self.mixed[from..from + end - run.first as usize])
                }
                value => Numbers::All(value),
            };
            (
                &self.prefixes[run.start as usize..run.end as usize],
                run.first as usize..end,
                numbers,
            )
        })
    }

    fn run_of(&self, at: usize) -> Run {
        self.runs[self.runs.partition_point(|run| run.first as usize <= at) - 1]
    }

    pub fn path_into(&self, at: usize, path: &mut Vec<i32>) {
        let run = self.run_of(at);
        path.clear();
        path.extend_from_slice(&self.prefixes[run.start as usize..run.end as usize]);
        path.push(self.lasts[at]);
    }

    pub fn path(&self, at: usize) -> Vec<i32> {
        let mut path = Vec::new();
        self.path_into(at, &mut path);
        path
    }

    pub fn positions(&self) -> Vec<i32> {
        let size = self
            .runs()
            .map(|(prefix, values, _)| (prefix.len() + 1) * values.len());
        let mut positions = Vec::with_capacity(size.sum());
        for (prefix, values, _) in self.runs() {
            for at in values {
                positions.extend_from_slice(prefix);
                positions.push(self.lasts[at]);
            }
        }
        positions
    }

    /// The numbers of the values on paths whose prefix is `depth` long, as bits.
    pub fn used(&self, depth: usize, work: &mut Work) -> Done<(Vec<u64>, Ticket)> {
        let words = self.texts.len().div_ceil(64);
        let ticket = work.take(words * 8)?;
        let mut used = vec![0u64; words];
        for (prefix, range, numbers) in self.runs() {
            work.one()?;
            if prefix.len() != depth {
                continue;
            }
            match numbers {
                Numbers::All(value) => set_bit(&mut used, value as usize),
                Numbers::Each(values) => {
                    work.steps(range.len())?;
                    for &value in values {
                        set_bit(&mut used, value as usize);
                    }
                }
            }
        }
        Ok((used, ticket))
    }

    /// Each value's canonical text, one per value.
    pub fn listed_texts(&self) -> Vec<String> {
        let mut listed = Vec::with_capacity(self.len());
        for (_, values, numbers) in self.runs() {
            for at in 0..values.len() {
                listed.push(self.texts[numbers.at(at) as usize].clone());
            }
        }
        listed
    }
}

/// The numbers of a run's values: one for all, or each in turn.
#[derive(Clone, Copy)]
pub enum Numbers<'a> {
    All(u32),
    Each(&'a [u32]),
}

impl Numbers<'_> {
    pub fn at(self, at: usize) -> u32 {
        match self {
            Numbers::All(value) => value,
            Numbers::Each(values) => values[at],
        }
    }
}

pub struct ValuesBuilder {
    values: OverlayValues,
    pooled: HashMap<Id, u32>,
}

impl Default for ValuesBuilder {
    fn default() -> Self {
        ValuesBuilder {
            values: OverlayValues {
                runs: Vec::new(),
                prefixes: Vec::new(),
                lasts: Vec::new(),
                mixed: Vec::new(),
                texts: Vec::new(),
                hasher: RandomState::default(),
                numbers: HashTable::new(),
                share: Share::default(),
            },
            pooled: HashMap::default(),
        }
    }
}

impl ValuesBuilder {
    /// The values whose paths are `paths[starts[at]..starts[at + 1]]`, each with
    /// `texts[at]`, if `starts` covers `paths` in order.
    pub fn listed(starts: &[u32], paths: &[i32], texts: &[String]) -> Option<OverlayValues> {
        if starts.len() != texts.len() + 1 || !starts_cover(starts, paths.len()) {
            return None;
        }
        let mut values = ValuesBuilder::default();
        for (at, text) in texts.iter().enumerate() {
            values.push_text(&paths[starts[at] as usize..starts[at + 1] as usize], text);
        }
        Some(values.done())
    }

    fn number(&mut self, text: &str) -> u32 {
        if let Some(known) = self.values.numbered(text) {
            return known;
        }
        let OverlayValues {
            texts,
            hasher,
            numbers,
            ..
        } = &mut self.values;
        let at = texts.len() as u32;
        texts.push(text.to_string());
        numbers.insert_unique(hasher.hash_one(text), at, |&at| {
            hasher.hash_one(&texts[at as usize])
        });
        at
    }

    fn push(&mut self, path: &[i32], value: u32) {
        let Some((&last, prefix)) = path.split_last() else {
            return;
        };
        let OverlayValues {
            runs,
            prefixes,
            lasts,
            mixed,
            ..
        } = &mut self.values;
        match runs.last_mut() {
            Some(run) if prefixes[run.start as usize..run.end as usize] == *prefix => {
                if run.value != MIXED && run.value != value {
                    run.at = mixed.len() as u32;
                    mixed.resize(mixed.len() + lasts.len() - run.first as usize, run.value);
                    run.value = MIXED;
                }
                if run.value == MIXED {
                    mixed.push(value);
                }
            }
            _ => {
                let start = prefixes.len() as u32;
                prefixes.extend_from_slice(prefix);
                runs.push(Run {
                    start,
                    end: prefixes.len() as u32,
                    first: lasts.len() as u32,
                    value,
                    at: 0,
                });
            }
        }
        lasts.push(last);
    }

    /// Adds the value `pool` holds as `value`, writing its text once per pool id.
    pub fn push_pooled(&mut self, path: &[i32], pool: &Pool, value: Id) {
        if path.is_empty() {
            return;
        }
        let number = match self.pooled.get(&value) {
            Some(&number) => number,
            None => {
                let number = self.number(&pool.canonical(value));
                self.pooled.insert(value, number);
                number
            }
        };
        self.push(path, number);
    }

    // A value on the empty path names no subject.
    pub fn push_text(&mut self, path: &[i32], text: &str) {
        if path.is_empty() {
            return;
        }
        let value = self.number(text);
        self.push(path, value);
    }

    pub fn done(self) -> OverlayValues {
        let mut values = self.values;
        values.runs.shrink_to_fit();
        values.prefixes.shrink_to_fit();
        values.lasts.shrink_to_fit();
        values.mixed.shrink_to_fit();
        values.texts.shrink_to_fit();
        values
            .numbers
            .shrink_to(0, |&at| values.hasher.hash_one(&values.texts[at as usize]));
        values
    }
}

/// The overlays the host last sent, under the revision they were read at:
/// each one's subject kind and value type as its registry declares them.
#[derive(Default, Clone)]
pub struct Overlays {
    pub present: bool,
    pub revision: f64,
    pub declared: HashMap<String, (String, Type)>,
    pub values: HashMap<String, Arc<OverlayValues>>,
}

impl Overlays {
    pub fn kind_of(&self, name: &str) -> Option<&str> {
        self.declared.get(name).map(|(kind, _)| kind.as_str())
    }

    /// What entries read from these overlays are kept under: the values sent
    /// at one revision never change, so an entry kept under it stays true.
    pub fn revision_key(&self) -> u64 {
        match self.present {
            true => self.revision.to_bits(),
            false => 0,
        }
    }

    pub fn declare(&mut self, registry: &Registry) {
        for (name, declaration) in &registry.entries {
            if let Declaration::Overlay { subject, value, .. } = declaration {
                self.declared
                    .insert(name.clone(), (subject.clone(), value.clone()));
            }
        }
    }
}

pub enum Predicate {
    Eq(Value),
    Exists,
    Match(Resolved),
}

enum Wanted {
    Every,
    One(u32),
    Some(Vec<u64>),
}

impl Wanted {
    fn holds(&self, value: u32) -> bool {
        match self {
            Wanted::Every => true,
            Wanted::One(wanted) => value == *wanted,
            Wanted::Some(bits) => has_bit(bits, value as usize),
        }
    }
}

const EXISTS: &str = "\u{0}exists";

/// Each overlay predicate's subjects at a revision, found on first use by one
/// pass over the overlay's values.
#[derive(Default)]
pub struct OverlayIndex {
    sets: Cache<u64, Nested<String, Nested<String, SubjectSet>>>,
}

impl OverlayIndex {
    pub fn evict(&self, victims: &Victims) {
        self.sets.evict_nested(victims, |names| {
            names.evict_nested(victims, |sets| sets.evict(victims))
        });
    }

    pub fn ids_outside(&self, live: impl Fn(u64) -> bool, into: &mut FxHashSet<u64>) {
        self.sets.ids(
            into,
            |&revision| !live(revision),
            |names, into| {
                names.ids(
                    into,
                    |_| true,
                    |sets, into| sets.ids(into, |_| true, |_, _| {}),
                )
            },
        );
    }

    #[cfg(test)]
    pub fn indexed(&self, name: &str, overlays: &Overlays) -> Option<usize> {
        let names = self.sets.peek(&overlays.revision_key())?;
        names.peek(name).map(|sets| sets.len())
    }

    /// The subjects of the overlay's own kind its predicate holds for.
    pub fn matching(
        &self,
        space: &Space,
        overlays: &Overlays,
        name: &str,
        predicate: &Predicate,
        work: &mut Work,
    ) -> Done<SubjectSet> {
        let Some(kind) = overlays.kind_of(name) else {
            return error(format!("No overlay {name} names subjects"));
        };
        let text = match predicate {
            Predicate::Exists => EXISTS.to_string(),
            Predicate::Eq(value) => canonical_json(value),
            Predicate::Match(test) => test.key(),
        };
        let sets = self
            .sets
            .within(work, &overlays.revision_key())?
            .within(work, name)?;
        sets.get_with(work, &text, SubjectSet::clone, |_, work| {
            let mut out = SetBuilder::new(space, kind, work)?;
            let (depth, paired) = {
                let shape = space.shape_by(out.shape);
                (shape.at + usize::from(shape.paired), shape.paired)
            };
            let values = overlays.values.get(name);
            let mut counted = None;
            let wanted = match (predicate, values) {
                (_, None) => None,
                (Predicate::Exists, Some(_)) => Some(Wanted::Every),
                (Predicate::Eq(_), Some(values)) => {
                    work.steps(1 + text.len() / 8)?;
                    values.numbered(&text).map(Wanted::One)
                }
                (Predicate::Match(test), Some(values)) => {
                    let (used, _counted) = values.used(depth, work)?;
                    let (bits, ticket) = test.holding(name, &values.texts, &used, work)?;
                    counted = Some(ticket);
                    bits.iter()
                        .any(|&word| word != 0)
                        .then_some(Wanted::Some(bits))
                }
            };
            if let (Some(values), Some(wanted)) = (values, wanted) {
                work.steps(values.len())?;
                let shape = out.shape;
                let mut path = Vec::new();
                for (prefix, range, numbers) in values.runs() {
                    if prefix.len() != depth {
                        continue;
                    }
                    if let Numbers::All(shared) = numbers
                        && !wanted.holds(shared)
                    {
                        continue;
                    }
                    let first = range.start;
                    // A paired kind's anchor is in the prefix, so the run shares one row.
                    let mut row = None;
                    for index in range {
                        if !wanted.holds(numbers.at(index - first)) {
                            continue;
                        }
                        work.steps(prefix.len() + 1)?;
                        let last = values.last(index);
                        if row.is_none() || !paired {
                            path.clear();
                            path.extend_from_slice(prefix);
                            path.push(last);
                            row = Some(space.subject_at(shape, &path, work)?);
                        }
                        match row.flatten() {
                            Some((a, p, Some(_))) => out.end(a, p, last)?,
                            Some((a, p, None)) => out.row(a, p, Ends::Every)?,
                            None => {}
                        }
                    }
                }
            }
            drop(counted);
            Ok((out.done(space, work)?, 0))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Numbers, ValuesBuilder};

    #[test]
    fn values_keep_their_order_paths_and_texts() {
        let held: [(&[i32], &str); 7] = [
            (&[1, 2, 3], "a"),
            (&[1, 2, 4], "a"),
            (&[1, 5, 6], "a"),
            (&[1, 5, 7], "b"),
            (&[1, 5, 7], "a"),
            (&[], "c"),
            (&[8], "b"),
        ];
        let mut builder = ValuesBuilder::default();
        for (path, text) in held {
            builder.push_text(path, text);
        }
        let values = builder.done();
        let kept: Vec<_> = held.iter().filter(|(path, _)| !path.is_empty()).collect();
        assert_eq!(values.len(), kept.len());
        for (at, (path, text)) in kept.iter().enumerate() {
            assert_eq!(values.path(at), path.to_vec());
            assert_eq!(values.text(at), *text);
        }
        let listed: Vec<String> = kept.iter().map(|(_, text)| text.to_string()).collect();
        assert_eq!(values.listed_texts(), listed);
        let flat: Vec<i32> = kept
            .iter()
            .flat_map(|(path, _)| path.iter().copied())
            .collect();
        assert_eq!(values.positions(), flat);
        let runs: Vec<_> = values
            .runs()
            .map(|(prefix, range, numbers)| {
                let shared = match numbers {
                    Numbers::All(value) => Some(value),
                    Numbers::Each(_) => None,
                };
                (prefix.to_vec(), range, shared)
            })
            .collect();
        let a = values.numbered("a");
        assert_eq!(
            runs,
            vec![
                (vec![1, 2], 0..2, a),
                (vec![1, 5], 2..5, None),
                (vec![], 5..6, values.numbered("b")),
            ]
        );
        assert_eq!(values.numbered("c"), None);
        assert_eq!(values.numbered("d"), None);
    }
}
