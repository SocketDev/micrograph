use std::ops::Range;

use crate::overlay::error::{Read, Refusal};
use crate::overlay::json::Id;
use crate::overlay::load::{Loaded, LoadedOverlay};
use crate::overlay::registry::Declaration;
use crate::overlay::trees::Trees;
use crate::overlay::write::forms::{Estimate, digits, estimate};
use crate::overlay::write::{Lay, Layout, WrittenOverlays, write_overlays};
use crate::util::seeded::HashMap;

/// An overlay's values by subject, asked in walk order.
pub trait Subjects {
    /// The subject's value, the first of its claims where it has several,
    /// each later one pushed to `claims` in order (§8 Claims).
    fn value(&mut self, path: &[i32], claims: &mut Vec<Id>) -> Read<Option<Id>>;
}

/// Where a walk is among one overlay's records, which are in walk order.
pub struct Cursor<'a> {
    overlay: &'a LoadedOverlay,
    record: Option<usize>,
    offset: f64,
}

impl Cursor<'_> {
    pub fn new(overlay: &LoadedOverlay) -> Cursor<'_> {
        Cursor {
            overlay,
            record: None,
            offset: 0.0,
        }
    }

    pub fn next(&mut self, path: &[i32], claims: &mut Vec<Id>) -> Option<Id> {
        let records = &self.overlay.records;
        let within = |at: usize| {
            records
                .get(at)
                .is_some_and(|record| path.starts_with(&record.scope))
        };
        match self.record {
            Some(at) if within(at) => {}
            _ => {
                let next = self.record.map_or(0, |at| at + 1);
                if !within(next) {
                    return None;
                }
                self.record = Some(next);
                self.offset = 0.0;
            }
        }
        let reading = &records[self.record?].reading;
        let position = self.offset;
        self.offset += 1.0;
        reading.value_at(position, claims)
    }
}

impl Subjects for Cursor<'_> {
    fn value(&mut self, path: &[i32], claims: &mut Vec<Id>) -> Read<Option<Id>> {
        Ok(self.next(path, claims))
    }
}

/// Overlays by their subject kind, each by its key.
pub type ByKind<S> = Vec<(String, Vec<(String, S)>)>;

pub fn add_by_kind<S>(kinds: &mut ByKind<S>, kind: &str, key: &str, subjects: S) {
    let overlay = (key.to_string(), subjects);
    match kinds.iter_mut().find(|(known, _)| known == kind) {
        Some((_, overlays)) => overlays.push(overlay),
        None => kinds.push((kind.to_string(), vec![overlay])),
    }
}

// A record's own cost, beside its values and form (§8 Writing).
const RECORD_COST: u64 = 64;

#[derive(Default)]
struct Tally {
    first: usize,
    claims: usize,
    subjects: u64,
    stated: u64,
    distinct: u64,
    runs: u64,
    last: Option<u32>,
    listed: u64,
    entries: u64,
    claimed: bool,
    below: u64,
    chosen: usize,
}

impl Tally {
    // A record's cost for these subjects (§8 Writing), 0 without a value.
    fn cost(&self) -> u64 {
        let (n, s, k, r) = (self.subjects, self.stated, self.distinct, self.runs);
        if s == 0 {
            return 0;
        }
        match estimate(n, s, k, r, self.claimed) {
            Estimate::Entries => {
                let at = if s == n && !self.claimed {
                    0
                } else {
                    s * (digits(n / s) + 1)
                };
                RECORD_COST + self.entries + at
            }
            Estimate::Smallest(_, size) => RECORD_COST + self.listed + size,
        }
    }
}

// A record's scope, and the ranges of `listed` and `claims` it holds.
type Record = (Vec<u64>, Range<usize>, Range<usize>);

// Holds every subject's value until `[]` closes, as which scopes cost least is known only then.
struct Chosen<S> {
    key: String,
    subjects: S,
    known: HashMap<Id, u32>,
    values: Vec<Id>,
    // The index in `values` of the last value tallied, which runs repeat.
    last: u32,
    sizes: Vec<u64>,
    seen: Vec<Vec<u32>>,
    listed: Vec<u32>,
    // Each later claim, by its subject's index in `listed`, as `listed` holds values.
    claims: Vec<(u32, u32)>,
    later: Vec<Id>,
    open: Vec<Tally>,
    records: Vec<Record>,
}

impl<S: Subjects> Chosen<S> {
    fn open(&mut self) {
        self.open.push(Tally {
            first: self.listed.len(),
            claims: self.claims.len(),
            chosen: self.records.len(),
            ..Tally::default()
        });
    }

    // A value as 1 + its index in `values`.
    fn index_of(&mut self, lay: &mut dyn Lay, value: Id) -> Read<u32> {
        if let Some(&at) = self.known.get(&value) {
            return Ok(at);
        }
        self.values.push(value);
        let at = self.values.len() as u32;
        self.known.insert(value, at);
        self.sizes.push(lay.size(&self.key, value)? + 1);
        self.seen.iter_mut().for_each(|seen| seen.push(0));
        Ok(at)
    }

    fn tally(&mut self, lay: &mut dyn Lay, path: &[i32], scopes: &[(u32, Vec<u64>)]) -> Read<()> {
        let mut later = std::mem::take(&mut self.later);
        later.clear();
        let value = match self.subjects.value(path, &mut later)? {
            None => 0,
            Some(value) if self.values.get(self.last as usize) == Some(&value) => self.last + 1,
            Some(value) => self.index_of(lay, value)?,
        };
        self.last = value.wrapping_sub(1);
        let position = self.listed.len() as u32;
        self.listed.push(value);
        let claims = self.claims.len();
        for &claim in &later {
            let claim = self.index_of(lay, claim)?;
            self.claims.push((position, claim));
        }
        self.later = later;
        let Chosen {
            open,
            seen,
            sizes,
            claims: all,
            ..
        } = self;
        let claims = &all[claims..];
        for ((tally, seen), &(scope, _)) in open.iter_mut().zip(seen).zip(scopes) {
            tally.subjects += 1;
            if tally.last != Some(value) {
                tally.runs += 1;
                tally.last = Some(value);
            }
            if value == 0 {
                continue;
            }
            tally.claimed |= !claims.is_empty();
            let stated = std::iter::once(value).chain(claims.iter().map(|&(_, claim)| claim));
            for value in stated {
                let at = value as usize - 1;
                let size = sizes[at];
                tally.stated += 1;
                tally.entries += size;
                if seen[at] != scope {
                    seen[at] = scope;
                    tally.distinct += 1;
                    tally.listed += size;
                }
            }
        }
        Ok(())
    }

    fn close(&mut self, scope: &[u64]) {
        let tally = self.open.pop().expect("a scope the walk opened");
        let single = tally.cost();
        let parent_scope = self.open.len() + 1 == self.seen.len();
        let best = if parent_scope || single <= tally.below {
            self.records.truncate(tally.chosen);
            if tally.stated > 0 {
                self.records.push((
                    scope.to_vec(),
                    tally.first..self.listed.len(),
                    tally.claims..self.claims.len(),
                ));
            }
            single
        } else {
            tally.below
        };
        if let Some(above) = self.open.last_mut() {
            above.below += best;
        }
    }

    fn lay(self, lay: &mut dyn Lay) -> Read<()> {
        for (scope, subjects, claims) in self.records {
            let claims = self.claims[claims]
                .iter()
                .map(|&(at, claim)| {
                    (
                        at as usize - subjects.start,
                        self.values[claim as usize - 1],
                    )
                })
                .collect();
            lay.lay(Layout {
                key: &self.key,
                scope,
                values: &self.values,
                subjects: &self.listed[subjects],
                claims,
            })?;
        }
        Ok(())
    }
}

/// Each overlay laid out for writing, its subjects in walk order: one walk
/// tallies each scope and chooses the records' scopes (§8 Writing), then
/// `lay` takes each record.
pub fn layouts_of<S: Subjects>(trees: &mut Trees, kinds: ByKind<S>, lay: &mut dyn Lay) -> Read<()> {
    let records = trees.graph.records.clone();
    let starts: Vec<i32> = (0..trees.spec().kinds.len() as i32)
        .map(|kind| trees.graph.block(kind).first().copied().unwrap_or(0))
        .collect();
    let scope_of = |scope: &[i32]| -> Vec<u64> {
        scope
            .iter()
            .map(|&position| (position - starts[records.kind_of(position) as usize]) as u64)
            .collect()
    };
    for (kind, overlays) in kinds {
        let depth = trees.depth(&kind)?;
        let mut overlays: Vec<Chosen<S>> = overlays
            .into_iter()
            .map(|(key, subjects)| Chosen {
                key,
                subjects,
                known: HashMap::default(),
                values: Vec::new(),
                last: u32::MAX,
                sizes: Vec::new(),
                seen: vec![Vec::new(); depth],
                listed: Vec::new(),
                claims: Vec::new(),
                later: Vec::new(),
                open: Vec::new(),
                records: Vec::new(),
            })
            .collect();
        // Each open scope's number, from 1 as `seen` holds 0 for none, and its path.
        let mut scopes: Vec<(u32, Vec<u64>)> = Vec::new();
        let mut next: u32 = 1;
        let mut last: Vec<i32> = Vec::new();
        trees.for_each(&kind, &mut |path| {
            let parent = &path[..path.len() - 1];
            let kept = if scopes.is_empty() {
                0
            } else {
                1 + parent.iter().zip(&last).take_while(|(x, y)| x == y).count()
            };
            while scopes.len() > kept {
                let (_, scope) = scopes.pop().expect("an open scope");
                overlays
                    .iter_mut()
                    .for_each(|overlay| overlay.close(&scope));
            }
            while scopes.len() <= parent.len() {
                overlays.iter_mut().for_each(Chosen::open);
                scopes.push((next, scope_of(&parent[..scopes.len()])));
                next += 1;
            }
            last.clear();
            last.extend_from_slice(parent);
            for overlay in overlays.iter_mut() {
                overlay.tally(lay, path, &scopes)?;
            }
            Ok(())
        })?;
        while let Some((_, scope)) = scopes.pop() {
            overlays
                .iter_mut()
                .for_each(|overlay| overlay.close(&scope));
        }
        for overlay in overlays {
            overlay.lay(lay)?;
        }
    }
    Ok(())
}

/// A loaded document's overlays written again, their values collected
/// before the walk lays out their records.
fn used(overlay: &LoadedOverlay) -> impl Iterator<Item = Id> + '_ {
    let records = overlay.records.iter();
    records.flat_map(|record| record.reading.used().map(|k| record.reading.listed[k]))
}

pub fn write_loaded(loaded: &mut Loaded) -> Read<WrittenOverlays> {
    loaded.with_lists(0..loaded.overlays.len(), write_listed)
}

fn write_listed(loaded: &mut Loaded) -> Read<WrittenOverlays> {
    let Loaded {
        owners,
        overlays,
        trees,
        values: pool,
        unknown,
        ..
    } = loaded;
    if let Some(refused) = unknown.refusal(&trees.spec().rules.unknown) {
        return Err(Refusal::Fail(refused));
    }
    let mut kinds = ByKind::new();
    let mut held = Vec::new();
    for owner in owners.all() {
        if !matches!(owner.spec, Declaration::Overlay { written: true, .. }) {
            continue;
        }
        let Some(overlay) = overlays
            .iter()
            .find(|overlay| overlay.key == owner.key && overlay.valued > 0)
        else {
            continue;
        };
        if used(overlay).next().is_some() {
            held.push((owner.key.clone(), overlay));
        }
        add_by_kind(&mut kinds, &overlay.kind, &owner.key, Cursor::new(overlay));
    }
    let spec = trees.spec().clone();
    let keys = held.iter().map(|(key, _)| key.clone()).collect();
    let apart = |index: usize| used(held[index].1).collect();
    write_overlays(&spec, owners, pool, keys, apart, |lay| {
        layouts_of(trees, kinds, lay)
    })
}
