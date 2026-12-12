use foldhash::fast::RandomState;
use hashbrown::HashTable;
use rustc_hash::{FxHashMap as HashMap, FxHashSet};
use std::hash::BuildHasher;
use std::ops::Range;
use std::sync::Arc;

use serde_json::Value;

use crate::cache::{Cache, Lookup};
use crate::overlay::json::{Id, Pool};
use crate::query::ends::Ends;
use crate::query::subjects::{SetBuilder, Space, SubjectSet};
use crate::util::js::canonical_json;
use crate::util::lists::starts_cover;
use crate::work::{Done, Work, error};

/// One overlay's values as the host holds them, in the host's order: each
/// value's subject path, kept as runs of paths that share all but their last
/// position, and each distinct value's canonical text once.
pub struct OverlayValues {
    runs: Vec<Run>,
    prefixes: Vec<i32>,
    lasts: Vec<i32>,
    values: Vec<u32>,
    texts: Vec<String>,
    hasher: RandomState,
    numbers: HashTable<u32>,
}

// A run's values reach up to the next run's `first`.
#[derive(Clone, Copy)]
struct Run {
    start: u32,
    end: u32,
    first: u32,
}

impl OverlayValues {
    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// The number of the value at `at`, the same for equal texts.
    pub fn value(&self, at: usize) -> u32 {
        self.values[at]
    }

    pub fn text(&self, at: usize) -> &str {
        &self.texts[self.values[at] as usize]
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

    pub fn runs(&self) -> impl Iterator<Item = (&[i32], Range<usize>)> {
        self.runs.iter().enumerate().map(|(at, run)| {
            let end = self
                .runs
                .get(at + 1)
                .map_or(self.values.len(), |next| next.first as usize);
            (
                &self.prefixes[run.start as usize..run.end as usize],
                run.first as usize..end,
            )
        })
    }

    pub fn path_into(&self, at: usize, path: &mut Vec<i32>) {
        let run = self.runs[self.runs.partition_point(|run| run.first as usize <= at) - 1];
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
            .map(|(prefix, values)| (prefix.len() + 1) * values.len());
        let mut positions = Vec::with_capacity(size.sum());
        for (prefix, values) in self.runs() {
            for at in values {
                positions.extend_from_slice(prefix);
                positions.push(self.lasts[at]);
            }
        }
        positions
    }

    /// Each value's canonical text, one per value.
    pub fn listed_texts(&self) -> Vec<String> {
        self.values
            .iter()
            .map(|&value| self.texts[value as usize].clone())
            .collect()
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
                values: Vec::new(),
                texts: Vec::new(),
                hasher: RandomState::default(),
                numbers: HashTable::new(),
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

    // A value on the empty path names no subject.
    fn push(&mut self, path: &[i32], value: u32) {
        let Some((&last, prefix)) = path.split_last() else {
            return;
        };
        let values = &mut self.values;
        let same = values
            .runs
            .last()
            .is_some_and(|run| values.prefixes[run.start as usize..run.end as usize] == *prefix);
        if !same {
            let start = values.prefixes.len() as u32;
            values.prefixes.extend_from_slice(prefix);
            values.runs.push(Run {
                start,
                end: values.prefixes.len() as u32,
                first: values.values.len() as u32,
            });
        }
        values.lasts.push(last);
        values.values.push(value);
    }

    /// Adds the value `pool` holds as `value`, writing its text once per pool id.
    pub fn push_pooled(&mut self, path: &[i32], pool: &Pool, value: Id) {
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

    pub fn push_text(&mut self, path: &[i32], text: &str) {
        let value = self.number(text);
        self.push(path, value);
    }

    pub fn done(self) -> OverlayValues {
        let mut values = self.values;
        values.runs.shrink_to_fit();
        values.prefixes.shrink_to_fit();
        values.lasts.shrink_to_fit();
        values.values.shrink_to_fit();
        values.texts.shrink_to_fit();
        values
            .numbers
            .shrink_to(0, |&at| values.hasher.hash_one(&values.texts[at as usize]));
        values
    }
}

/// The overlays the host last sent, under the revision they were read at.
#[derive(Default, Clone)]
pub struct Overlays {
    pub present: bool,
    pub revision: f64,
    pub kinds: HashMap<String, String>,
    pub values: HashMap<String, Arc<OverlayValues>>,
}

impl Overlays {
    pub fn kind_of(&self, name: &str) -> Option<&str> {
        self.kinds.get(name).map(String::as_str)
    }
}

pub enum Predicate {
    Eq(Value),
    Exists,
}

const EXISTS: &str = "\u{0}exists";

/// Each overlay predicate's subjects, found on first use by one
/// pass over the overlay's values, and again once the overlays change.
#[derive(Default)]
pub struct OverlayIndex {
    sets: Cache<String, Cache<String, SubjectSet>>,
    revision: f64,
}

impl OverlayIndex {
    pub fn evict(&mut self, victims: &FxHashSet<u64>) {
        self.sets.evict_nested(victims, |sets| sets.evict(victims));
    }

    #[cfg(test)]
    pub fn indexed(&self, name: &str) -> Option<usize> {
        self.sets.peek(name).map(|sets| sets.len())
    }

    /// The subjects of the overlay's own kind its predicate holds for.
    pub fn matching(
        &mut self,
        space: &mut Space,
        overlays: &Overlays,
        name: &str,
        predicate: &Predicate,
        work: &mut Work,
    ) -> Done<SubjectSet> {
        if overlays.revision != self.revision {
            self.sets.clear();
            self.revision = overlays.revision;
        }
        let Some(kind) = overlays.kind_of(name) else {
            return error(format!("No overlay {name} names subjects"));
        };
        let text = match predicate {
            Predicate::Exists => EXISTS.to_string(),
            Predicate::Eq(value) => canonical_json(value),
        };
        let sets = self.sets.within(work, name)?;
        let frame = match sets.find(work, &text)? {
            Lookup::Hit(known) => return Ok(known.clone()),
            Lookup::Build(frame) => frame,
        };
        let mut out = SetBuilder::new(space, kind, work)?;
        let values = overlays.values.get(name);
        // `Some(None)`: every value; `None`: no value holds the predicate.
        let wanted = match (predicate, values) {
            (_, None) => None,
            (Predicate::Exists, Some(_)) => Some(None),
            (Predicate::Eq(_), Some(values)) => {
                work.steps(1 + text.len() / 8)?;
                values.numbered(&text).map(Some)
            }
        };
        if let (Some(values), Some(wanted)) = (values, wanted) {
            work.steps(values.len())?;
            let shape = out.shape;
            let (at, paired) = {
                let shape = space.shape_by(shape);
                (shape.at, shape.paired)
            };
            let mut path = Vec::new();
            for (prefix, range) in values.runs() {
                if prefix.len() != at + usize::from(paired) {
                    continue;
                }
                // A paired kind's anchor is in the prefix, so the run shares one row.
                let mut row = None;
                for index in range {
                    if wanted.is_some_and(|wanted| values.value(index) != wanted) {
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
        let set = out.done(space, work)?;
        sets.keep(work, frame, text, set.clone(), 0)?;
        Ok(set)
    }
}
