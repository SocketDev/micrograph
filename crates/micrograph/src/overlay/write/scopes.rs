use std::cell::Cell;
use std::hash::BuildHasher;

use foldhash::fast::RandomState;
use hashbrown::HashTable;

use crate::overlay::json::Id;
use crate::util::narrow::Narrow;
use crate::util::seeded::HashMap;

// The last node of a subject of no levels: no node is negative.
const NO_LAST: i32 = -1;

fn split(path: &[i32]) -> (&[i32], i32) {
    match path.split_last() {
        Some((&last, prefix)) => (prefix, last),
        None => (path, NO_LAST),
    }
}

/// A held subject: its scope and its last node.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Subject {
    pub scope: u32,
    pub last: i32,
}

#[derive(Default)]
struct Run {
    lasts: Vec<i32>,
    values: Narrow,
}

impl Run {
    fn len(&self) -> usize {
        self.lasts.len()
    }

    fn find(&self, last: i32) -> Option<usize> {
        let (&lowest, &highest) = (self.lasts.first()?, self.lasts.last()?);
        if last < lowest || last > highest {
            return None;
        }
        self.lasts.binary_search(&last).ok()
    }

    fn insert(&mut self, last: i32, value: usize) {
        let at = self.lasts.partition_point(|&known| known < last);
        self.lasts.insert(at, last);
        self.values.insert(at, value);
    }

    // Merged from the back, so its subjects past all of `newer`'s stay put.
    fn absorb(&mut self, newer: &Run) {
        let (mut x, mut y) = (self.len(), newer.len());
        self.lasts.reserve_exact(y);
        self.lasts.resize(x + y, 0);
        self.values.reserve_exact(y);
        self.values.resize(x + y);
        while y > 0 {
            let at = x + y - 1;
            if x > 0 && self.lasts[x - 1] > newer.lasts[y - 1] {
                x -= 1;
                self.lasts[at] = self.lasts[x];
                self.values.set(at, self.values.get(x));
            } else {
                y -= 1;
                self.lasts[at] = newer.lasts[y];
                self.values.set(at, newer.values.get(y));
            }
        }
    }

    // Drops the subjects whose last nodes `gone` lists, ascending; gives how many.
    fn remove(&mut self, gone: &[i32]) -> usize {
        let dropped: Vec<usize> = gone.iter().filter_map(|&last| self.find(last)).collect();
        let Some(&first) = dropped.first() else {
            return 0;
        };
        let held = self.len();
        let mut kept = first;
        for at in first..held {
            if dropped.binary_search(&at).is_err() {
                self.lasts[kept] = self.lasts[at];
                self.values.set(kept, self.values.get(at));
                kept += 1;
            }
        }
        self.lasts.truncate(kept);
        self.values.resize(kept);
        held - kept
    }

    fn each(&self) -> impl Iterator<Item = (i32, usize)> + '_ {
        (0..self.len()).map(|at| (self.lasts[at], self.values.get(at)))
    }
}

const NEWEST: usize = 32;

#[derive(Default)]
struct Runs {
    older: Vec<Run>,
    newest: Run,
}

impl Runs {
    fn runs(&self) -> impl Iterator<Item = &Run> {
        self.older.iter().chain([&self.newest])
    }

    fn len(&self) -> usize {
        self.runs().map(Run::len).sum()
    }

    // The subject's position among the scope's subjects, and its first value.
    fn find(&self, last: i32) -> Option<(usize, usize)> {
        let mut before = 0;
        for run in self.runs() {
            if let Some(at) = run.find(last) {
                return Some((before + at, run.values.get(at)));
            }
            before += run.len();
        }
        None
    }

    fn at(&self, mut position: usize) -> Option<(i32, usize)> {
        for run in self.runs() {
            if let Some(&last) = run.lasts.get(position) {
                return Some((last, run.values.get(position)));
            }
            position -= run.len();
        }
        None
    }

    // A run absorbs the next while that is over a quarter its size, so a set
    // moves few subjects and each subject is merged a few times per fourfold growth.
    fn insert(&mut self, last: i32, value: usize) {
        self.newest.insert(last, value);
        if self.newest.len() < NEWEST {
            return;
        }
        let mut run = std::mem::take(&mut self.newest);
        while let Some(older) = self.older.last_mut()
            && 4 * run.len() > older.len()
        {
            older.absorb(&run);
            run = self.older.pop().expect("an older run");
        }
        self.older.push(run);
    }

    fn settle(&mut self) {
        if self.older.is_empty() {
            return;
        }
        let newest = std::mem::take(&mut self.newest);
        let mut runs = std::mem::take(&mut self.older).into_iter();
        let mut settled = runs.next().expect("an older run");
        for run in runs.chain([newest]) {
            settled.absorb(&run);
        }
        self.older.push(settled);
    }

    fn each(&self) -> impl Iterator<Item = (i32, usize)> + '_ {
        self.runs().flat_map(Run::each)
    }

    fn remove(&mut self, gone: &[i32]) -> usize {
        let dropped: usize = self.older.iter_mut().map(|run| run.remove(gone)).sum();
        self.older.retain(|run| run.len() > 0);
        dropped + self.newest.remove(gone)
    }
}

// Below `NEWEST` subjects, one exact allocation: runs would cost more than they hold.
enum Scope {
    Few(Box<[(i32, u32)]>),
    Runs(Box<Runs>),
}

impl Default for Scope {
    fn default() -> Self {
        Scope::Few(Box::default())
    }
}

impl Scope {
    fn len(&self) -> usize {
        match self {
            Scope::Few(few) => few.len(),
            Scope::Runs(runs) => runs.len(),
        }
    }

    fn find(&self, last: i32) -> Option<(usize, usize)> {
        match self {
            Scope::Few(few) => {
                let at = few.binary_search_by_key(&last, |&(last, _)| last).ok()?;
                Some((at, few[at].1 as usize))
            }
            Scope::Runs(runs) => runs.find(last),
        }
    }

    fn at(&self, position: usize) -> Option<(i32, usize)> {
        match self {
            Scope::Few(few) => few
                .get(position)
                .map(|&(last, value)| (last, value as usize)),
            Scope::Runs(runs) => runs.at(position),
        }
    }

    fn insert(&mut self, last: i32, value: usize) {
        match self {
            Scope::Runs(runs) => runs.insert(last, value),
            Scope::Few(few) if few.len() + 1 < NEWEST => {
                let at = few.partition_point(|&(known, _)| known < last);
                let mut grown = Vec::with_capacity(few.len() + 1);
                grown.extend_from_slice(&few[..at]);
                grown.push((last, value as u32));
                grown.extend_from_slice(&few[at..]);
                *few = grown.into_boxed_slice();
            }
            Scope::Few(few) => {
                let mut runs = Box::<Runs>::default();
                for &(known, first) in few.iter() {
                    runs.newest.lasts.push(known);
                    runs.newest.values.push(first as usize);
                }
                runs.insert(last, value);
                *self = Scope::Runs(runs);
            }
        }
    }

    fn settle(&mut self) {
        if let Scope::Runs(runs) = self {
            runs.settle();
        }
    }

    fn each(&self) -> impl Iterator<Item = (i32, usize)> + '_ {
        let (few, runs): (&[(i32, u32)], _) = match self {
            Scope::Few(few) => (few, None),
            Scope::Runs(runs) => (&[], Some(runs)),
        };
        let few = few.iter().map(|&(last, value)| (last, value as usize));
        few.chain(runs.into_iter().flat_map(|runs| runs.each()))
    }

    fn remove(&mut self, gone: &[i32]) -> usize {
        match self {
            Scope::Few(few) => {
                let held = few.len();
                *few = few
                    .iter()
                    .filter(|(last, _)| gone.binary_search(last).is_err())
                    .copied()
                    .collect();
                held - few.len()
            }
            Scope::Runs(runs) => runs.remove(gone),
        }
    }
}

// First values as indices into a dictionary while two bytes number it and
// its values repeat; else as pool ids.
enum Firsts {
    Listed {
        distinct: Vec<Id>,
        index: HashTable<u32>,
    },
    Pooled,
}

impl Default for Firsts {
    fn default() -> Self {
        Firsts::Listed {
            distinct: Vec::new(),
            index: HashTable::new(),
        }
    }
}

// How many distinct first values a dictionary lists before its overlay's
// subjects show whether they repeat.
const SAMPLED: usize = 4096;

/// One overlay's subjects, by scope, each scope's path held once.
#[derive(Default)]
pub struct Overlay {
    pub width: usize,
    scope_paths: Vec<i32>,
    scopes: Vec<Scope>,
    scope_ids: HashTable<u32>,
    // The scope last found, which a host's next value most often names too.
    last_scope: Cell<Option<u32>>,
    firsts: Firsts,
    last_first: Option<(Id, usize)>,
    // A subject's values past its first: a repeatable overlay's, or claims (§8 Claims).
    pub more: HashMap<Subject, Vec<Id>>,
    len: usize,
}

impl Overlay {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn scopes(&self) -> u32 {
        self.scopes.len() as u32
    }

    pub fn scope_path(&self, scope: u32) -> &[i32] {
        let width = self.width.saturating_sub(1);
        let start = scope as usize * width;
        &self.scope_paths[start..start + width]
    }

    pub fn scope(&self, seed: &RandomState, prefix: &[i32]) -> Option<u32> {
        if let Some(scope) = self.last_scope.get()
            && self.scope_path(scope) == prefix
        {
            return Some(scope);
        }
        let scope = *self.scope_ids.find(seed.hash_one(prefix), |&scope| {
            self.scope_path(scope) == prefix
        })?;
        self.last_scope.set(Some(scope));
        Some(scope)
    }

    /// The subject `path` names, its position among its scope's subjects, and its first value.
    pub fn place(&self, seed: &RandomState, path: &[i32]) -> Option<(Subject, usize, Id)> {
        let (prefix, last) = split(path);
        let scope = self.scope(seed, prefix)?;
        let (position, value) = self.scopes[scope as usize].find(last)?;
        Some((Subject { scope, last }, position, self.first(value)))
    }

    pub fn named(&self, scope: u32, position: usize, path: &[i32]) -> Option<Id> {
        let (prefix, last) = split(path);
        let (held, value) = self.scopes[scope as usize].at(position)?;
        (held == last && self.scope_path(scope) == prefix).then(|| self.first(value))
    }

    pub fn find(&self, seed: &RandomState, path: &[i32]) -> Option<(Subject, Id)> {
        self.place(seed, path)
            .map(|(subject, _, first)| (subject, first))
    }

    fn intern_scope(&mut self, seed: &RandomState, prefix: &[i32]) -> u32 {
        if let Some(scope) = self.scope(seed, prefix) {
            return scope;
        }
        let scope = self.scopes();
        self.scopes.push(Scope::default());
        self.scope_paths.extend_from_slice(prefix);
        let Overlay {
            scope_paths,
            scope_ids,
            width,
            ..
        } = self;
        let width = width.saturating_sub(1);
        scope_ids.insert_unique(seed.hash_one(prefix), scope, |&known| {
            let start = known as usize * width;
            seed.hash_one(&scope_paths[start..start + width])
        });
        self.last_scope.set(Some(scope));
        scope
    }

    fn index_of(&mut self, seed: &RandomState, value: Id) -> usize {
        if let Some((last, index)) = self.last_first
            && last == value
        {
            return index;
        }
        let index = match &mut self.firsts {
            Firsts::Pooled => value.index(),
            Firsts::Listed { distinct, index } => {
                let hash = seed.hash_one(value);
                match index.find(hash, |&at| distinct[at as usize] == value) {
                    Some(&at) => at as usize,
                    None if distinct.len() <= usize::from(u16::MAX)
                        && (distinct.len() < SAMPLED || 4 * distinct.len() < self.len) =>
                    {
                        let at = distinct.len();
                        index.insert_unique(hash, at as u32, |&known| {
                            seed.hash_one(distinct[known as usize])
                        });
                        distinct.push(value);
                        at
                    }
                    None => {
                        self.pool_firsts();
                        value.index()
                    }
                }
            }
        };
        self.last_first = Some((value, index));
        index
    }

    fn pool_firsts(&mut self) {
        let Firsts::Listed { distinct, .. } = std::mem::replace(&mut self.firsts, Firsts::Pooled)
        else {
            return;
        };
        let most = distinct.iter().map(|id| id.index()).max().unwrap_or(0);
        for scope in &mut self.scopes {
            match scope {
                Scope::Few(few) => {
                    for (_, value) in few.iter_mut() {
                        *value = distinct[*value as usize].index() as u32;
                    }
                }
                Scope::Runs(runs) => {
                    for run in runs.older.iter_mut().chain([&mut runs.newest]) {
                        let mut pooled = Narrow::with_capacity(run.len(), most);
                        for at in 0..run.len() {
                            pooled.push(distinct[run.values.get(at)].index());
                        }
                        run.values = pooled;
                    }
                }
            }
        }
    }

    fn first(&self, value: usize) -> Id {
        match &self.firsts {
            Firsts::Listed { distinct, .. } => distinct[value],
            Firsts::Pooled => Id::at(value as u32),
        }
    }

    /// Holds a subject `path` names that it does not hold yet.
    pub fn add(&mut self, seed: &RandomState, path: &[i32], value: Id) -> Subject {
        let (prefix, last) = split(path);
        let scope = self.intern_scope(seed, prefix);
        let index = self.index_of(seed, value);
        self.scopes[scope as usize].insert(last, index);
        self.len += 1;
        Subject { scope, last }
    }

    pub fn values(&self, subject: Subject, first: Id) -> impl Iterator<Item = Id> + '_ {
        let more = self.more.get(&subject).into_iter().flatten().copied();
        std::iter::once(first).chain(more)
    }

    /// Each subject and its first value, by scope, in the order `place` positions them.
    pub fn each(&self) -> impl Iterator<Item = (Subject, Id)> + '_ {
        (0..self.scopes()).flat_map(|scope| self.under(scope))
    }

    /// Each scope's first subject's number in `each`.
    pub fn starts(&self) -> Vec<usize> {
        let mut start = 0;
        self.scopes
            .iter()
            .map(|scope| {
                let at = start;
                start += scope.len();
                at
            })
            .collect()
    }

    pub fn under(&self, scope: u32) -> impl Iterator<Item = (Subject, Id)> + '_ {
        self.scopes[scope as usize]
            .each()
            .map(move |(last, value)| (Subject { scope, last }, self.first(value)))
    }

    pub fn path(&self, subject: Subject, path: &mut Vec<i32>) {
        path.clear();
        path.extend_from_slice(self.scope_path(subject.scope));
        if self.width > 0 {
            path.push(subject.last);
        }
    }

    /// Keeps each scope's subjects in one run, for `place` to search once.
    pub fn settle(&mut self) {
        self.scopes.iter_mut().for_each(Scope::settle);
    }

    /// Drops the subjects of `scope` whose last nodes `gone` lists, ascending.
    pub fn remove(&mut self, scope: u32, gone: &[i32]) {
        if let Some(held) = self.scopes.get_mut(scope as usize) {
            self.len -= held.remove(gone);
        }
        for &last in gone {
            self.more.remove(&Subject { scope, last });
        }
    }

    /// Drops every scope from `scopes` on, and its subjects.
    pub fn truncate(&mut self, seed: &RandomState, scopes: u32) {
        for scope in scopes..self.scopes() {
            let hash = seed.hash_one(self.scope_path(scope));
            if let Ok(entry) = self.scope_ids.find_entry(hash, |&known| known == scope) {
                entry.remove();
            }
            self.len -= self.scopes[scope as usize].len();
        }
        if scopes < self.scopes() {
            self.scopes.truncate(scopes as usize);
            self.scope_paths
                .truncate(scopes as usize * self.width.saturating_sub(1));
            self.more.retain(|subject, _| subject.scope < scopes);
            self.last_scope.set(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::json::Pool;

    fn values(count: usize) -> Vec<Id> {
        let mut pool = Pool::default();
        (0..count)
            .map(|at| {
                pool.parse(&at.to_string())
                    .expect("a pool")
                    .expect("a number")
            })
            .collect()
    }

    fn overlay() -> Overlay {
        Overlay {
            width: 2,
            ..Overlay::default()
        }
    }

    fn first(overlay: &Overlay, seed: &RandomState, path: &[i32]) -> Option<Id> {
        overlay.find(seed, path).map(|(_, first)| first)
    }

    #[test]
    fn finds_each_subject_set_in_any_order() {
        let seed = RandomState::default();
        let ids = values(70_000);
        for (repeats, scopes) in [(1, 3), (50, 7_000)] {
            let mut overlay = overlay();
            let lasts: Vec<i32> = (0..70_000).map(|at| (at * 7919) % 70_000).collect();
            let value = |at: usize| ids[at / repeats];
            for (at, &last) in lasts.iter().enumerate() {
                let scope = (at % scopes) as i32;
                assert!(overlay.find(&seed, &[scope, last]).is_none());
                overlay.add(&seed, &[scope, last], value(at));
            }
            assert_eq!(overlay.len(), 70_000);
            assert_eq!(overlay.scopes() as usize, scopes);
            for settled in [false, true] {
                if settled {
                    overlay.settle();
                }
                for (at, &last) in lasts.iter().enumerate() {
                    let path = [(at % scopes) as i32, last];
                    assert!(first(&overlay, &seed, &path) == Some(value(at)));
                }
                let starts = overlay.starts();
                let mut path = Vec::new();
                for (number, (subject, first)) in overlay.each().enumerate() {
                    overlay.path(subject, &mut path);
                    let (found, position, value) = overlay.place(&seed, &path).expect("a subject");
                    assert!(found == subject && value == first);
                    assert_eq!(starts[subject.scope as usize] + position, number);
                }
            }
        }
    }

    #[test]
    fn drops_the_subjects_and_scopes_it_is_told_to() {
        let seed = RandomState::default();
        let ids = values(300);
        let mut overlay = overlay();
        for last in 0..100 {
            overlay.add(&seed, &[1, last], ids[200 + last as usize]);
        }
        overlay.add(&seed, &[2, 0], ids[0]);
        let even: Vec<i32> = (0..100).filter(|last| last % 2 == 0).collect();
        overlay.remove(0, &even);
        assert_eq!(overlay.len(), 51);
        assert!(overlay.find(&seed, &[1, 4]).is_none());
        assert!(first(&overlay, &seed, &[1, 5]) == Some(ids[205]));
        overlay.truncate(&seed, 1);
        assert_eq!((overlay.len(), overlay.scopes()), (50, 1));
        assert!(overlay.find(&seed, &[2, 0]).is_none());
    }
}
