use std::borrow::Borrow;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash};
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering, fence};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::Duration;

use hashbrown::HashTable;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};

use crate::memory::Memory;
use crate::util::bytes::{HeapBytes, arc_bytes, shared_bytes, table_bytes};
use crate::work::{Done, Frame, Ticket, Use, Work};

static ENTRIES: AtomicU64 = AtomicU64::new(0);

pub(crate) fn next_entry() -> u64 {
    ENTRIES.fetch_add(1, Ordering::Relaxed)
}

/// What building an entry cost the run that built it: its own steps and
/// bytes, between the entries it used, in the order it first used them (B6).
pub struct Cost {
    pub(crate) parts: Box<[Part]>,
    // What the entry holds once built, which every run using it holds.
    pub(crate) held: i64,
    // Of those, the bytes no ticket of the run that built it counts.
    pub(crate) untracked: usize,
}

pub(crate) enum Part {
    // Bytes count from where the build started, less the entries it used.
    Own { steps: f64, peak: i64, end: i64 },
    Uses(u64, Arc<Cost>),
}

impl Cost {
    fn bytes(&self) -> usize {
        arc_bytes::<Cost>() + size_of_val(&*self.parts)
    }

    fn uses(&self) -> impl Iterator<Item = u64> + '_ {
        self.parts.iter().filter_map(|part| match part {
            Part::Uses(id, _) => Some(*id),
            Part::Own { .. } => None,
        })
    }
}

/// The entries an engine's caches keep, within its cache limit; each run
/// pins the entries it uses until it ends.
pub struct Ledger {
    book: Mutex<Book>,
    memory: Arc<Memory>,
    waiting: Mutex<FxHashMap<u64, Arc<Flight>>>,
    waited: AtomicU64,
    deduplicated: AtomicU64,
    refused: AtomicU64,
}

/// How often runs waited on another's build of an entry, how many of those
/// waits ended in using the entry, and how many were refused as waiting on
/// a run that waits on the asking one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Waits {
    pub waited: u64,
    pub deduplicated: u64,
    pub refused: u64,
}

struct Book {
    limit: f64,
    total: usize,
    stamp: u64,
    kept: FxHashMap<u64, Kept>,
}

struct Kept {
    bytes: usize,
    // What the engine's memory counts for it besides its tickets.
    drawn: usize,
    stamp: u64,
    pins: u32,
    cost: Arc<Cost>,
    within: Option<u64>,
}

impl Kept {
    fn needs(&self) -> impl Iterator<Item = u64> + '_ {
        self.cost.uses().chain(self.within)
    }
}

/// The ledger held while a run checks that the entries it would use are
/// kept, so none goes before the run pins it.
pub(crate) struct Pins<'a>(MutexGuard<'a, Book>);

impl Pins<'_> {
    pub(crate) fn alive(&self, id: u64) -> bool {
        self.0.kept.contains_key(&id)
    }

    pub(crate) fn pin(&mut self, ids: &[u64]) {
        let book = &mut *self.0;
        for id in ids {
            book.stamp += 1;
            let stamp = book.stamp;
            if let Some(kept) = book.kept.get_mut(id) {
                kept.pins += 1;
                kept.stamp = stamp;
            }
        }
    }
}

impl Ledger {
    pub fn new(limit: f64, memory: Arc<Memory>) -> Arc<Ledger> {
        Arc::new(Ledger {
            book: Mutex::new(Book {
                limit,
                total: 0,
                stamp: 0,
                kept: FxHashMap::default(),
            }),
            memory,
            waiting: Mutex::default(),
            waited: AtomicU64::new(0),
            deduplicated: AtomicU64::new(0),
            refused: AtomicU64::new(0),
        })
    }

    fn book(&self) -> MutexGuard<'_, Book> {
        locked(&self.book)
    }

    pub fn limit(&self) -> f64 {
        self.book().limit
    }

    pub fn set_limit(&self, limit: f64) {
        self.book().limit = limit;
    }

    pub fn memory(&self) -> &Arc<Memory> {
        &self.memory
    }

    /// The bytes the kept entries hold, pinned or not.
    pub fn bytes(&self) -> usize {
        self.book().total
    }

    pub fn waits(&self) -> Waits {
        Waits {
            waited: self.waited.load(Ordering::Relaxed),
            deduplicated: self.deduplicated.load(Ordering::Relaxed),
            refused: self.refused.load(Ordering::Relaxed),
        }
    }

    #[cfg(test)]
    pub fn entries(&self) -> usize {
        self.book().kept.len()
    }

    pub(crate) fn alive(&self, id: u64) -> bool {
        self.book().kept.contains_key(&id)
    }

    pub(crate) fn pinning(&self) -> Pins<'_> {
        Pins(self.book())
    }

    fn keep(&self, id: u64, (bytes, drawn): (usize, usize), cost: Arc<Cost>, within: Option<u64>) {
        let mut book = self.book();
        book.stamp += 1;
        book.total += bytes;
        let stamp = book.stamp;
        self.memory.charge(drawn);
        book.kept.insert(
            id,
            Kept {
                bytes,
                drawn,
                stamp,
                pins: 1,
                cost,
                within,
            },
        );
    }

    fn hold(&self, ids: impl Iterator<Item = u64>, owner: u64) {
        let mut book = self.book();
        for id in ids {
            if let Some(kept) = book.kept.get_mut(&id) {
                kept.within = Some(owner);
            }
        }
    }

    pub(crate) fn unpin(&self, ids: impl Iterator<Item = u64>) {
        let mut book = self.book();
        for id in ids {
            if let Some(kept) = book.kept.get_mut(&id) {
                kept.pins = kept.pins.saturating_sub(1);
            }
        }
    }

    fn forget(&self, ids: impl IntoIterator<Item = u64>) {
        let mut book = self.book();
        for id in ids {
            if let Some(kept) = book.kept.remove(&id) {
                book.total -= kept.bytes;
                self.memory.release(kept.drawn);
            }
        }
    }

    // A run may have pinned the entry since it was picked to go; then it stays.
    fn retire(&self, id: u64) -> bool {
        let mut book = self.book();
        if book.kept.get(&id).is_some_and(|kept| kept.pins > 0) {
            return false;
        }
        if let Some(kept) = book.kept.remove(&id) {
            book.total -= kept.bytes;
            self.memory.release(kept.drawn);
        }
        true
    }

    // A wait that closes a cycle of runs waiting on each other never ends.
    // A landed flight's waiter waits no more, though it has yet to say so.
    fn wait_on(&self, run: u64, flight: &Arc<Flight>) -> bool {
        let mut waiting = locked(&self.waiting);
        let mut at = flight.run;
        while at != run {
            match waiting.get(&at) {
                Some(next) if !next.landed() => at = next.run,
                _ => {
                    waiting.insert(run, flight.clone());
                    self.waited.fetch_add(1, Ordering::Relaxed);
                    return true;
                }
            }
        }
        self.refused.fetch_add(1, Ordering::Relaxed);
        false
    }

    fn used_after_wait(&self) {
        self.deduplicated.fetch_add(1, Ordering::Relaxed);
    }

    fn done_waiting(&self, run: u64) {
        locked(&self.waiting).remove(&run);
    }

    #[cfg(test)]
    pub(crate) fn victims(&self, held: &FxHashSet<u64>) -> FxHashSet<u64> {
        self.victims_within(None, held)
    }

    /// The entries to drop to come within `limit` if given, else the cache
    /// limit, besides pinned ones and those in `held`, which dropping did not
    /// free (B6).
    pub(crate) fn victims_within(
        &self,
        limit: Option<f64>,
        held: &FxHashSet<u64>,
    ) -> FxHashSet<u64> {
        let book = self.book();
        let mut victims = FxHashSet::default();
        let limit = limit.unwrap_or(book.limit);
        if book.total as f64 <= limit {
            return victims;
        }
        let mut needed_by: FxHashMap<u64, Vec<u64>> = FxHashMap::default();
        let mut orphans = FxHashSet::default();
        let mut stack = Vec::new();
        for (&id, kept) in &book.kept {
            for need in kept.needs() {
                match book.kept.contains_key(&need) {
                    true => needed_by.entry(need).or_default().push(id),
                    false => stack.push(id),
                }
            }
        }
        while let Some(id) = stack.pop() {
            if orphans.insert(id) {
                stack.extend(needed_by.get(&id).into_iter().flatten());
            }
        }
        let mut by_stamp: Vec<(u64, u64)> = book
            .kept
            .iter()
            .filter(|(id, _)| !orphans.contains(*id))
            .map(|(&id, kept)| (kept.stamp, id))
            .collect();
        by_stamp.sort_unstable_by(|a, b| b.cmp(a));
        let mut latest: FxHashMap<u64, u64> = FxHashMap::default();
        for (stamp, id) in by_stamp {
            stack.push(id);
            while let Some(id) = stack.pop() {
                if latest.contains_key(&id) {
                    continue;
                }
                latest.insert(id, stamp);
                stack.extend(
                    book.kept[&id]
                        .needs()
                        .filter(|need| book.kept.contains_key(need)),
                );
            }
        }
        let mut order: Vec<(u8, u64, Reverse<u64>)> = book
            .kept
            .iter()
            .filter(|(id, kept)| kept.pins == 0 && !held.contains(*id))
            .map(|(&id, kept)| match latest.get(&id) {
                None => (0, 0, Reverse(id)),
                Some(&stamp) => (
                    1 + u8::from(kept.bytes as f64 <= book.limit),
                    stamp,
                    Reverse(id),
                ),
            })
            .collect();
        order.sort_unstable();
        let mut total = book.total;
        for (_, _, Reverse(id)) in order {
            if total as f64 <= limit {
                break;
            }
            if victims.contains(&id) {
                continue;
            }
            let mut dropping = vec![id];
            let mut reached = FxHashSet::from_iter([id]);
            let mut at = 0;
            while let Some(&next) = dropping.get(at) {
                at += 1;
                for &on in needed_by.get(&next).into_iter().flatten() {
                    if !victims.contains(&on) && reached.insert(on) {
                        dropping.push(on);
                    }
                }
            }
            if dropping
                .iter()
                .any(|id| book.kept[id].pins > 0 || held.contains(id))
            {
                continue;
            }
            total -= dropping.iter().map(|id| book.kept[id].bytes).sum::<usize>();
            victims.extend(dropping);
        }
        victims
    }
}

/// Settles one cache at a time: a thread that finds another settling leaves it to settle
/// once more, so neither waits.
#[derive(Default)]
pub struct Settler {
    settling: Mutex<()>,
    resettle: AtomicBool,
}

impl Settler {
    pub fn settle(&self, mut once: impl FnMut()) {
        self.resettle.store(true, Ordering::Release);
        // Orders each flag access against the lock's: else a caller that finds
        // it held and the holder that lets it go can both miss the flag.
        fence(Ordering::SeqCst);
        loop {
            let settling = match self.settling.try_lock() {
                Ok(settling) => settling,
                Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
                Err(TryLockError::WouldBlock) => return,
            };
            while self.resettle.swap(false, Ordering::AcqRel) {
                once();
            }
            drop(settling);
            fence(Ordering::SeqCst);
            if !self.resettle.load(Ordering::Acquire) {
                return;
            }
        }
    }
}

/// Locks `held`, taking it over from a holder that panicked.
pub(crate) fn locked<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn try_locked<T>(held: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match held.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// Entries to drop; dropped at once leaves those under a lock another
/// holder has, which may be the run that asks for the memory.
pub struct Victims {
    ids: FxHashSet<u64>,
    waits: bool,
}

impl Victims {
    pub(crate) fn waiting(ids: FxHashSet<u64>) -> Victims {
        Victims { ids, waits: true }
    }

    pub(crate) fn at_once(ids: FxHashSet<u64>) -> Victims {
        Victims { ids, waits: false }
    }

    pub(crate) fn contains(&self, id: &u64) -> bool {
        self.ids.contains(id)
    }

    pub(crate) fn into_ids(self) -> FxHashSet<u64> {
        self.ids
    }

    pub(crate) fn lock<'a, T>(&self, held: &'a Mutex<T>) -> Option<MutexGuard<'a, T>> {
        if self.waits {
            Some(locked(held))
        } else {
            try_locked(held)
        }
    }
}

/// Whether a value outside the cache still holds a kept value's memory, so
/// dropping the entry would free nothing while the ledger stopped counting it.
pub trait Shared {
    fn shared(&self) -> bool;
}

impl<T: ?Sized> Shared for Arc<T> {
    fn shared(&self) -> bool {
        Arc::strong_count(self) > 1
    }
}

impl<K, V, S> Shared for HashMap<K, V, S> {
    fn shared(&self) -> bool {
        false
    }
}

struct Flight {
    run: u64,
    landed: Mutex<bool>,
    wake: Condvar,
}

impl Flight {
    fn new(run: u64) -> Arc<Flight> {
        Arc::new(Flight {
            run,
            landed: Mutex::new(false),
            wake: Condvar::new(),
        })
    }

    fn land(&self) {
        *locked(&self.landed) = true;
        self.wake.notify_all();
    }

    fn landed(&self) -> bool {
        *locked(&self.landed)
    }

    fn wait(&self, left: Option<Duration>) -> bool {
        let landed = locked(&self.landed);
        let pending = |landed: &mut bool| !*landed;
        match left {
            None => *self
                .wake
                .wait_while(landed, pending)
                .unwrap_or_else(PoisonError::into_inner),
            Some(left) => {
                *self
                    .wake
                    .wait_timeout_while(landed, left, pending)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            }
        }
    }
}

enum Slot<V> {
    Ready { id: u64, cost: Arc<Cost>, value: V },
    Building(Arc<Flight>),
}

impl<V> Slot<V> {
    fn ready(&self) -> Option<(u64, &V)> {
        match self {
            Slot::Ready { id, value, .. } => Some((*id, value)),
            Slot::Building(_) => None,
        }
    }

    fn of(&self, flight: &Arc<Flight>) -> bool {
        matches!(self, Slot::Building(building) if Arc::ptr_eq(building, flight))
    }
}

struct Table<K, V> {
    slots: HashTable<(K, Slot<V>)>,
    ledger: Option<Arc<Ledger>>,
    within: Option<u64>,
    // Growth for builds that failed, which the next entry kept counts.
    grown: usize,
}

fn hash_of<Q: Hash + ?Sized>(key: &Q) -> u64 {
    FxBuildHasher.hash_one(key)
}

fn rehash<K: Hash, V>((key, _): &(K, Slot<V>)) -> u64 {
    hash_of(key)
}

fn grow<K: Hash, V>(slots: &mut HashTable<(K, Slot<V>)>) -> usize {
    let before = table_bytes::<(K, Slot<V>)>(slots.capacity());
    slots.reserve(1, rehash);
    table_bytes::<(K, Slot<V>)>(slots.capacity()) - before
}

/// A cache kept as an entry of another, under one of its keys.
pub struct Nested<K, V>(Arc<Cache<K, V>>);

impl<K, V> Clone for Nested<K, V> {
    fn clone(&self) -> Self {
        Nested(self.0.clone())
    }
}

impl<K, V> Deref for Nested<K, V> {
    type Target = Cache<K, V>;

    fn deref(&self) -> &Cache<K, V> {
        &self.0
    }
}

// Its entries go one by one, and it with the last.
impl<K: Eq + Hash, V> Shared for Nested<K, V> {
    fn shared(&self) -> bool {
        self.0.shared() || !self.is_empty()
    }
}

/// One kind of entry an engine keeps, under its keys (B6), shared by its
/// runs: its lock is held to find or put a slot, never while an entry is
/// built, and runs missing one key at once wait for one build of it.
pub struct Cache<K, V>(Mutex<Table<K, V>>);

impl<K, V> Default for Cache<K, V> {
    fn default() -> Self {
        Cache(Mutex::new(Table {
            slots: HashTable::new(),
            ledger: None,
            within: None,
            grown: 0,
        }))
    }
}

impl<K, V> Table<K, V> {
    fn ready(&self) -> impl Iterator<Item = (&K, u64, &V)> {
        self.slots
            .iter()
            .filter_map(|(key, slot)| slot.ready().map(|(id, value)| (key, id, value)))
    }

    fn forget_all(&self) {
        if let Some(ledger) = &self.ledger {
            ledger.forget(self.ready().map(|(_, id, _)| id));
        }
    }
}

impl<K, V> Table<K, V> {
    fn fill(
        &mut self,
        work: &mut Work,
        cost: Arc<Cost>,
        grown: usize,
        value: &V,
        hold: impl FnOnce(&V, u64),
    ) -> (u64, Arc<Cost>) {
        let id = next_entry();
        hold(value, id);
        let grown = grown + std::mem::take(&mut self.grown);
        let slot = grown.max(size_of::<(K, Slot<V>)>());
        let kept = cost.held.max(0) as usize + cost.bytes() + slot;
        let drawn = cost.untracked + cost.bytes() + slot;
        let ledger = self.ledger.get_or_insert_with(|| work.ledger().clone());
        ledger.keep(id, (kept, drawn), cost.clone(), self.within);
        work.keep(kept);
        work.kept(id, cost.clone());
        (id, cost)
    }
}

impl<K: Hash, V> Table<K, V> {
    fn put(&mut self, hash: u64, key: K, slot: Slot<V>) -> usize {
        let grown = grow(&mut self.slots);
        self.slots.insert_unique(hash, (key, slot), rehash);
        grown
    }
}

impl<K, V> Drop for Cache<K, V> {
    fn drop(&mut self) {
        self.0
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .forget_all();
    }
}

// A build that fails or unwinds takes its slot away, so its waiters build again.
struct Claim<'a, K, V> {
    cache: &'a Cache<K, V>,
    hash: u64,
    flight: Arc<Flight>,
    key_bytes: usize,
    grown: usize,
    kept: bool,
}

impl<K, V> Drop for Claim<'_, K, V> {
    fn drop(&mut self) {
        if self.kept {
            self.flight.land();
            return;
        }
        let gone = {
            let mut table = locked(&self.cache.0);
            let gone = table
                .slots
                .find_entry(self.hash, |(_, slot)| slot.of(&self.flight))
                .ok()
                .map(|entry| entry.remove().0);
            if gone.is_some() {
                table.grown += self.grown;
            }
            gone
        };
        drop(gone);
        self.flight.land();
    }
}

enum Lookup<'a, K, V, R> {
    Hit(R),
    Build(Frame, Option<Claim<'a, K, V>>),
}

fn wait(work: &Work, flight: &Arc<Flight>) -> Done<bool> {
    let ledger = work.ledger();
    if !ledger.wait_on(work.run(), flight) {
        return Ok(false);
    }
    let landed = flight.wait(work.time_left());
    ledger.done_waiting(work.run());
    match landed {
        true => Ok(true),
        false => Err(work.out_of_time()),
    }
}

impl<K: Eq + Hash, V> Cache<K, V> {
    fn table(&self) -> MutexGuard<'_, Table<K, V>> {
        locked(&self.0)
    }

    fn ready_under<'a, Q: Eq + Hash + ?Sized>(
        table: &'a Table<K, V>,
        key: &Q,
    ) -> Option<(u64, &'a V)>
    where
        K: Borrow<Q>,
    {
        table
            .slots
            .find(hash_of(key), |(known, _)| known.borrow() == key)
            .and_then(|(_, slot)| slot.ready())
    }

    #[cfg(test)]
    pub fn contains_key<Q: Eq + Hash + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        Self::ready_under(&self.table(), key).is_some()
    }

    /// Whether the run used the entry under `key`, which then needs no build.
    pub fn used<Q: Eq + Hash + ?Sized>(&self, work: &Work, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        Self::ready_under(&self.table(), key).is_some_and(|(id, _)| work.uses(id))
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.table().ready().count()
    }

    pub fn is_empty(&self) -> bool {
        self.table().slots.is_empty()
    }

    #[cfg(feature = "measure")]
    pub fn into_values(mut self) -> impl Iterator<Item = V> {
        let table = self.0.get_mut().unwrap_or_else(PoisonError::into_inner);
        table.forget_all();
        std::mem::take(&mut table.slots)
            .into_iter()
            .filter_map(|(_, slot)| match slot {
                Slot::Ready { value, .. } => Some(value),
                Slot::Building(_) => None,
            })
    }

    pub fn held_by(&self, owner: u64) {
        let mut table = self.table();
        table.within = Some(owner);
        if let Some(ledger) = &table.ledger {
            ledger.hold(table.ready().map(|(_, id, _)| id), owner);
        }
    }

    /// Adds the id of each entry whose key `pick` takes, and through `inner`
    /// those within it.
    pub fn ids(
        &self,
        into: &mut FxHashSet<u64>,
        pick: impl Fn(&K) -> bool,
        mut inner: impl FnMut(&V, &mut FxHashSet<u64>),
    ) {
        for (key, id, value) in self.table().ready() {
            if pick(key) {
                into.insert(id);
                inner(value, into);
            }
        }
    }

    pub fn clear(&self) {
        let gone: Vec<(K, Slot<V>)> = {
            let mut table = self.table();
            table.forget_all();
            table
                .slots
                .extract_if(|(_, slot)| slot.ready().is_some())
                .collect()
        };
        drop(gone);
    }

    /// Drops the victims nothing else holds or pins; their values are
    /// dropped after the table's lock.
    pub fn evict(&self, victims: &Victims)
    where
        V: Shared,
    {
        let gone: Vec<(K, Slot<V>)> = {
            let Some(mut table) = victims.lock(&self.0) else {
                return;
            };
            let Table {
                slots,
                ledger,
                grown,
                ..
            } = &mut *table;
            let before = slots.len();
            let gone: Vec<_> = slots
                .extract_if(|(_, slot)| {
                    slot.ready().is_some_and(|(id, value)| {
                        victims.contains(&id)
                            && !value.shared()
                            && ledger.as_ref().is_none_or(|ledger| ledger.retire(id))
                    })
                })
                .collect();
            if slots.len() < before && slots.len() <= slots.capacity() / 4 {
                slots.shrink_to_fit(rehash);
                *grown = 0;
            }
            gone
        };
        drop(gone);
    }

    /// Drops the victims nothing else holds, after `inner` drops those
    /// within each value, outside this table's lock.
    pub fn evict_nested(&self, victims: &Victims, mut inner: impl FnMut(&V))
    where
        V: Shared + Clone,
    {
        let Some(table) = victims.lock(&self.0) else {
            return;
        };
        let values: Vec<V> = table.ready().map(|(_, _, value)| value.clone()).collect();
        drop(table);
        values.iter().for_each(&mut inner);
        drop(values);
        self.evict(victims);
    }

    #[cfg(test)]
    pub fn peek<Q: Eq + Hash + ?Sized>(&self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        V: Clone,
    {
        Self::ready_under(&self.table(), key).map(|(_, value)| value.clone())
    }

    // A run that cannot pay builds its own, failing as that build would (B6).
    fn lookup<Q, R>(
        &self,
        work: &mut Work,
        key: &Q,
        hash: u64,
        read: &impl Fn(&V) -> R,
    ) -> Done<Lookup<'_, K, V, R>>
    where
        K: Borrow<Q> + HeapBytes,
        Q: ToOwned<Owned = K> + Eq + Hash + ?Sized,
    {
        let mut waited = false;
        loop {
            let mut table = self.table();
            let Table { slots, ledger, .. } = &mut *table;
            let (key_bytes, grown, flight, old) =
                match slots.find_mut(hash, |(known, _)| known.borrow() == key) {
                    Some((known, slot)) => match slot {
                        Slot::Building(flight) => {
                            let flight = flight.clone();
                            drop(table);
                            if !wait(work, &flight)? {
                                return Ok(Lookup::Build(work.open(), None));
                            }
                            waited = true;
                            continue;
                        }
                        Slot::Ready { id, cost, value } => match work.found(*id, cost)? {
                            Use::Used => {
                                if waited {
                                    work.ledger().used_after_wait();
                                }
                                return Ok(Lookup::Hit(read(value)));
                            }
                            Use::Short => {
                                drop(table);
                                return Ok(Lookup::Build(work.open(), None));
                            }
                            Use::Gone => {
                                if let Some(ledger) = ledger {
                                    ledger.forget([*id]);
                                }
                                let flight = Flight::new(work.run());
                                let old = std::mem::replace(slot, Slot::Building(flight.clone()));
                                (known.heap_bytes(), 0, flight, Some(old))
                            }
                        },
                    },
                    // Waiters of a build that failed build their own at once,
                    // not one after another.
                    None if waited => {
                        drop(table);
                        return Ok(Lookup::Build(work.open(), None));
                    }
                    None => {
                        let flight = Flight::new(work.run());
                        let owned = key.to_owned();
                        let key_bytes = owned.heap_bytes();
                        let grown = table.put(hash, owned, Slot::Building(flight.clone()));
                        (key_bytes, grown, flight, None)
                    }
                };
            let claim = Claim {
                cache: self,
                hash,
                flight,
                key_bytes,
                grown,
                kept: false,
            };
            drop(table);
            drop(old);
            return Ok(Lookup::Build(work.open(), Some(claim)));
        }
    }

    // An entry another run kept meanwhile is adopted, not replaced: other
    // entries' costs may name it.
    #[allow(clippy::too_many_arguments)]
    fn keep<Q, R>(
        &self,
        work: &mut Work,
        (frame, claim): (Frame, Option<Claim<'_, K, V>>),
        key: &Q,
        hash: u64,
        value: V,
        bytes: usize,
        read: &impl Fn(&V) -> R,
        hold: impl FnOnce(&V, u64),
    ) -> Done<R>
    where
        K: Borrow<Q> + HeapBytes,
        Q: ToOwned<Owned = K> + Eq + Hash + ?Sized,
    {
        if let Some(mut claim) = claim {
            let cost = work.closed(frame, claim.key_bytes + bytes)?;
            let mut table = self.table();
            let (id, cost) = table.fill(work, cost, claim.grown, &value, hold);
            let found = read(&value);
            let (_, slot) = table
                .slots
                .find_mut(hash, |(_, slot)| slot.of(&claim.flight))
                .expect("a claimed slot stays until its claim ends");
            *slot = Slot::Ready { id, cost, value };
            claim.kept = true;
            drop(table);
            return Ok(found);
        }
        let owned = key.to_owned();
        let key_bytes = owned.heap_bytes();
        let mut table = self.table();
        let (found, spare) = match table.slots.find(hash, |(known, _)| known.borrow() == key) {
            Some((
                _,
                Slot::Ready {
                    id,
                    cost,
                    value: kept,
                },
            )) => {
                work.adopted(frame, key_bytes + bytes, *id, cost)?;
                (read(kept), Some(value))
            }
            Some((_, Slot::Building(_))) => {
                work.inlined(frame, key_bytes + bytes)?;
                (read(&value), Some(value))
            }
            None => {
                let cost = work.closed(frame, key_bytes + bytes)?;
                let grown = grow(&mut table.slots);
                let (id, cost) = table.fill(work, cost, grown, &value, hold);
                let found = read(&value);
                let ready = Slot::Ready { id, cost, value };
                table.slots.insert_unique(hash, (owned, ready), rehash);
                (found, None)
            }
        };
        drop(table);
        drop(spare);
        Ok(found)
    }

    fn entry<Q, R>(
        &self,
        work: &mut Work,
        key: &Q,
        read: &impl Fn(&V) -> R,
        build: impl FnOnce(&mut Ticket, &mut Work) -> Done<(V, usize)>,
        hold: impl FnOnce(&V, u64),
    ) -> Done<R>
    where
        K: Borrow<Q> + HeapBytes,
        Q: ToOwned<Owned = K> + Eq + Hash + ?Sized,
    {
        let hash = hash_of(key);
        let building = match self.lookup(work, key, hash, read)? {
            Lookup::Hit(found) => return Ok(found),
            Lookup::Build(frame, claim) => (frame, claim),
        };
        let mut held = work.ticket();
        let (value, bytes) = build(&mut held, work)?;
        drop(held);
        self.keep(work, building, key, hash, value, bytes, read, hold)
    }

    /// The entry under `key` as `read` reads it, built and kept the first
    /// time with the bytes `build` gives besides what the value's own tickets
    /// count; what `build` holds while it builds counts to the run.
    pub fn get_with<Q, R>(
        &self,
        work: &mut Work,
        key: &Q,
        read: impl Fn(&V) -> R,
        build: impl FnOnce(&mut Ticket, &mut Work) -> Done<(V, usize)>,
    ) -> Done<R>
    where
        K: Borrow<Q> + HeapBytes,
        Q: ToOwned<Owned = K> + Eq + Hash + ?Sized,
    {
        self.entry(work, key, &read, build, |_, _| {})
    }
}

impl<K: HeapBytes + Eq + Hash, T: HeapBytes> Cache<K, Arc<T>> {
    /// The value under `key`, built and kept the first time, what `build`
    /// holds while it builds counted to the run.
    pub fn get<Q: ToOwned<Owned = K> + Eq + Hash + ?Sized>(
        &self,
        work: &mut Work,
        key: &Q,
        build: impl FnOnce(&mut Ticket, &mut Work) -> Done<T>,
    ) -> Done<Arc<T>>
    where
        K: Borrow<Q>,
    {
        self.get_holding(work, key, build, |_, _| {})
    }

    /// As [`Cache::get`], `hold` given a new value's entry id before any
    /// other run can find it.
    pub fn get_holding<Q: ToOwned<Owned = K> + Eq + Hash + ?Sized>(
        &self,
        work: &mut Work,
        key: &Q,
        build: impl FnOnce(&mut Ticket, &mut Work) -> Done<T>,
        hold: impl FnOnce(&Arc<T>, u64),
    ) -> Done<Arc<T>>
    where
        K: Borrow<Q>,
    {
        let build = |held: &mut Ticket, work: &mut Work| {
            let built = Arc::new(build(held, work)?);
            let bytes = shared_bytes(&built);
            Ok((built, bytes))
        };
        self.entry(work, key, &Arc::clone, build, hold)
    }
}

impl<K, J, V> Cache<K, Nested<J, V>>
where
    K: HeapBytes + Eq + Hash,
{
    /// The cache under `outer`, kept empty the first time, its entries held by its own.
    pub fn within<Q: ToOwned<Owned = K> + Eq + Hash + ?Sized>(
        &self,
        work: &mut Work,
        outer: &Q,
    ) -> Done<Nested<J, V>>
    where
        K: Borrow<Q>,
        J: Eq + Hash,
    {
        let empty = |_: &mut Ticket, _: &mut Work| {
            let inner = Nested(Arc::new(Cache::default()));
            Ok((inner, arc_bytes::<Cache<J, V>>()))
        };
        self.entry(work, outer, &Nested::clone, empty, |inner, id| {
            inner.held_by(id)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{self, AssertUnwindSafe};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier, Mutex, OnceLock, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    use rustc_hash::FxHashSet;

    use super::{Cache, Flight, Ledger, Victims, Waits};
    use crate::memory::Memory;
    use crate::testing::Random;
    use crate::util::bytes::HeapBytes;
    use crate::work::{Budget, Done, Fail, Meter, Work, error};

    fn metered(ledger: &Arc<Ledger>, budget: f64, time_limit_ms: f64) -> Work {
        let meter = Meter {
            budget,
            time_limit_ms,
            memory_limit: f64::INFINITY,
            asked: Instant::now(),
        };
        Work::of("test", &meter, ledger.clone())
    }

    fn run(ledger: &Arc<Ledger>) -> Work {
        metered(ledger, f64::INFINITY, f64::INFINITY)
    }

    fn value(cache: &Cache<u32, Arc<u32>>, work: &mut Work, key: u32) -> Done<Arc<u32>> {
        cache.get(work, &key, |_, work| {
            work.steps(1)?;
            Ok(key * 2)
        })
    }

    fn evict_all(cache: &Cache<u32, Arc<u32>>, ledger: &Ledger) {
        ledger.set_limit(0.0);
        cache.evict(&Victims::waiting(ledger.victims(&FxHashSet::default())));
    }

    fn id_of(cache: &Cache<u32, Arc<u32>>, key: u32) -> Option<u64> {
        Cache::ready_under(&cache.table(), &key).map(|(id, _)| id)
    }

    // Until `done` holds, or a test that would hang fails instead.
    fn until(done: impl Fn() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(20), "timed out");
            thread::yield_now();
        }
    }

    #[test]
    fn finds_and_keeps_from_many_threads_at_once() {
        let (threads, keys) = (8, 64);
        let ledger = Ledger::new(f64::INFINITY, Memory::new(f64::INFINITY));
        let cache = Cache::default();
        let builds = AtomicUsize::new(0);
        let start = Barrier::new(threads);
        thread::scope(|scope| {
            for at in 0..threads {
                let (cache, ledger, start, builds) = (&cache, &ledger, &start, &builds);
                scope.spawn(move || {
                    let mut work = run(ledger);
                    start.wait();
                    for round in 0..keys * 4 {
                        let key = ((round * 7 + at * 13) % keys) as u32;
                        let found = cache.get(&mut work, &key, |_, work| {
                            builds.fetch_add(1, Ordering::Relaxed);
                            work.steps(1)?;
                            Ok(key * 2)
                        });
                        assert_eq!(*found.expect("value"), key * 2);
                    }
                    work.unpin();
                });
            }
        });
        assert_eq!(builds.load(Ordering::Relaxed), keys);
        assert_eq!((cache.len(), ledger.entries()), (keys, keys));
        evict_all(&cache, &ledger);
        assert!(cache.is_empty());
        assert_eq!((ledger.entries(), ledger.bytes()), (0, 0));
    }

    #[test]
    fn evicts_an_entry_whose_value_another_thread_holds_only_once_it_lets_go() {
        let ledger = Ledger::new(f64::INFINITY, Memory::new(f64::INFINITY));
        let cache = Cache::default();
        let mut work = run(&ledger);
        value(&cache, &mut work, 1).expect("kept");
        work.unpin();
        let (held, evicted) = (Barrier::new(2), Barrier::new(2));
        thread::scope(|scope| {
            scope.spawn(|| {
                let mut work = run(&ledger);
                let found = value(&cache, &mut work, 1).expect("found");
                work.unpin();
                held.wait();
                evicted.wait();
                assert_eq!(*found, 2);
            });
            held.wait();
            evict_all(&cache, &ledger);
            let kept = cache.contains_key(&1);
            evicted.wait();
            assert!(kept);
        });
        evict_all(&cache, &ledger);
        assert!(cache.is_empty());
        assert_eq!(ledger.bytes(), 0);
    }

    #[test]
    fn leaves_no_slot_for_a_build_that_fails_or_unwinds() {
        let ledger = Ledger::new(f64::INFINITY, Memory::new(f64::INFINITY));
        let cache: Cache<u32, Arc<u32>> = Cache::default();
        let mut work = run(&ledger);
        let failed = cache.get(&mut work, &1, |_, _| error("the build fails"));
        assert!(failed.is_err());
        assert!(cache.is_empty());
        let unwound = thread::scope(|scope| {
            scope
                .spawn(|| {
                    let mut work = run(&ledger);
                    cache.get(&mut work, &1, |_, _| {
                        panic::resume_unwind(Box::new("the build unwinds"))
                    })
                })
                .join()
        });
        assert!(unwound.is_err());
        assert!(!cache.0.is_poisoned());
        assert!(cache.is_empty());
        assert_eq!(ledger.entries(), 0);
        let mut work = run(&ledger);
        assert_eq!(*value(&cache, &mut work, 1).expect("built"), 2);
    }

    #[test]
    fn runs_missing_one_key_at_once_wait_for_one_build() {
        let threads = 6;
        let ledger = Ledger::new(f64::INFINITY, Memory::new(f64::INFINITY));
        let cache: Cache<u32, Arc<u32>> = Cache::default();
        let builds = AtomicUsize::new(0);
        let start = Barrier::new(threads);
        thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    let mut work = run(&ledger);
                    start.wait();
                    let found = cache.get(&mut work, &1, |_, _| {
                        builds.fetch_add(1, Ordering::Relaxed);
                        until(|| ledger.waits().waited == threads as u64 - 1);
                        Ok(2)
                    });
                    assert_eq!(*found.expect("value"), 2);
                });
            }
        });
        assert_eq!(builds.load(Ordering::Relaxed), 1);
        let waited = threads as u64 - 1;
        let waits = Waits {
            waited,
            deduplicated: waited,
            refused: 0,
        };
        assert_eq!(ledger.waits(), waits);
        assert_eq!(ledger.entries(), 1);
    }

    #[test]
    fn a_wait_past_the_runs_time_limit_fails_on_time() {
        let ledger = Ledger::new(f64::INFINITY, Memory::new(f64::INFINITY));
        let cache: Cache<u32, Arc<u32>> = Cache::default();
        let (failed, told) = mpsc::channel();
        thread::scope(|scope| {
            let (ledger, cache) = (&ledger, &cache);
            scope.spawn(move || {
                let mut work = run(ledger);
                let found = cache.get(&mut work, &1, |_, _| {
                    told.recv_timeout(Duration::from_secs(20))
                        .expect("the waiter's end");
                    Ok(2)
                });
                assert_eq!(*found.expect("built"), 2);
            });
            until(|| !cache.is_empty());
            let mut work = metered(ledger, f64::INFINITY, 30.0);
            let fail = value(cache, &mut work, 1).expect_err("out of time");
            assert!(matches!(
                fail,
                Fail::Budget {
                    budget: Budget::Time,
                    ..
                }
            ));
            assert!(work.ms() >= 30.0);
            failed.send(()).expect("the builder");
        });
        assert_eq!((ledger.waits().waited, ledger.entries()), (1, 1));
    }

    #[test]
    fn a_build_that_fails_or_unwinds_wakes_its_waiters_to_build_again() {
        for unwinds in [false, true] {
            let ledger = Ledger::new(f64::INFINITY, Memory::new(f64::INFINITY));
            let cache: Cache<u32, Arc<u32>> = Cache::default();
            let builds = AtomicUsize::new(0);
            thread::scope(|scope| {
                let first = scope.spawn(|| {
                    let mut work = run(&ledger);
                    cache.get(&mut work, &1, |_, _| {
                        builds.fetch_add(1, Ordering::Relaxed);
                        until(|| ledger.waits().waited == 1);
                        match unwinds {
                            true => panic::resume_unwind(Box::new("the build unwinds")),
                            false => error("the build fails"),
                        }
                    })
                });
                until(|| !cache.is_empty());
                let mut work = run(&ledger);
                let found = cache.get(&mut work, &1, |_, _| {
                    builds.fetch_add(1, Ordering::Relaxed);
                    Ok(2)
                });
                assert_eq!(*found.expect("built again"), 2);
                let first = first.join();
                assert!(if unwinds {
                    first.is_err()
                } else {
                    matches!(first, Ok(Err(_)))
                });
            });
            assert_eq!(builds.load(Ordering::Relaxed), 2);
            assert_eq!(ledger.waits().deduplicated, 0);
            assert_eq!(ledger.entries(), 1);
        }
    }

    #[test]
    fn refuses_a_wait_on_a_run_that_waits_on_it() {
        let ledger = Ledger::new(f64::INFINITY, Memory::new(f64::INFINITY));
        let cache: Cache<u32, Arc<u32>> = Cache::default();
        let both = Barrier::new(2);
        // A wait that would deadlock fails on time instead.
        let bounded = || metered(&ledger, f64::INFINITY, 20_000.0);
        let crossed = |key: u32, other: u32| {
            let mut work = bounded();
            let found = cache.get(&mut work, &key, |_, work| {
                both.wait();
                Ok(*value(&cache, work, other)? / 2 * 2 + key * 2 - other * 2)
            });
            assert_eq!(*found.expect("value"), key * 2);
        };
        thread::scope(|scope| {
            scope.spawn(|| crossed(1, 2));
            scope.spawn(|| crossed(2, 1));
        });
        let Waits {
            waited, refused, ..
        } = ledger.waits();
        assert_eq!((waited, refused), (1, 1));
        assert_eq!(ledger.entries(), 2);

        let again = AtomicUsize::new(0);
        let mut work = bounded();
        let found = cache.get(&mut work, &3, |_, work| {
            if again.fetch_add(1, Ordering::Relaxed) == 0 {
                value(&cache, work, 3)?;
            }
            Ok(6)
        });
        assert_eq!(*found.expect("value"), 6);
        assert_eq!(ledger.waits().refused, 2);
        assert_eq!(ledger.entries(), 3);
    }

    #[test]
    fn a_landed_flights_waiter_closes_no_cycle() {
        let ledger = Ledger::new(f64::INFINITY, Memory::new(f64::INFINITY));
        let (first, second) = (Flight::new(2), Flight::new(1));
        assert!(ledger.wait_on(1, &first));
        assert!(!ledger.wait_on(2, &second));
        first.land();
        assert!(ledger.wait_on(2, &second));
        assert_eq!(ledger.waits().refused, 1);
    }

    #[test]
    fn adopts_an_entry_kept_while_it_built_its_own() {
        let ledger = Ledger::new(f64::INFINITY, Memory::new(f64::INFINITY));
        let cache: Cache<u32, Arc<u32>> = Cache::default();
        let costly = |work: &mut Work, steps: usize, built: u32| {
            cache.get(work, &1, |_, work| {
                work.steps(steps)?;
                Ok(built)
            })
        };
        let mut first = run(&ledger);
        assert_eq!(*costly(&mut first, 10, 2).expect("kept"), 2);
        let kept = id_of(&cache, 1);
        let mut short = metered(&ledger, 5.0, f64::INFINITY);
        assert_eq!(*costly(&mut short, 1, 3).expect("adopted"), 2);
        assert_eq!(short.spent, 1.0);
        assert_eq!((id_of(&cache, 1), ledger.entries()), (kept, 1));
        drop((first, short));
        evict_all(&cache, &ledger);
        assert_eq!((ledger.entries(), ledger.bytes()), (0, 0));
    }

    #[test]
    fn rebuilds_an_entry_whose_build_used_one_that_is_gone() {
        let ledger = Ledger::new(f64::INFINITY, Memory::new(f64::INFINITY));
        let outer: Cache<u32, Arc<u32>> = Cache::default();
        let inner: Cache<u32, Arc<u32>> = Cache::default();
        let builds = AtomicUsize::new(0);
        let get = |work: &mut Work| {
            outer.get(work, &1, |_, work| {
                builds.fetch_add(1, Ordering::Relaxed);
                Ok(*value(&inner, work, 1)?)
            })
        };
        let mut work = run(&ledger);
        let held = get(&mut work).expect("built");
        drop(work);
        let first = id_of(&outer, 1);
        ledger.set_limit(0.0);
        let victims = Victims::waiting(ledger.victims(&FxHashSet::default()));
        outer.evict(&victims);
        inner.evict(&victims);
        assert_eq!((outer.len(), inner.len()), (1, 0));
        drop(held);
        ledger.set_limit(f64::INFINITY);
        let mut work = run(&ledger);
        assert_eq!(*get(&mut work).expect("built again"), 2);
        assert_eq!(builds.load(Ordering::Relaxed), 2);
        assert_ne!(id_of(&outer, 1), first);
        assert_eq!(ledger.entries(), 2);
    }

    #[test]
    fn keeps_an_entry_a_run_pins_after_a_settle_picked_it() {
        let ledger = Ledger::new(f64::INFINITY, Memory::new(f64::INFINITY));
        let cache: Cache<u32, Arc<u32>> = Cache::default();
        let mut work = run(&ledger);
        value(&cache, &mut work, 1).expect("kept");
        drop(work);
        ledger.set_limit(0.0);
        let victims = ledger.victims(&FxHashSet::default());
        assert_eq!(victims.len(), 1);
        let victims = Victims::waiting(victims);
        let pinned = Barrier::new(2);
        thread::scope(|scope| {
            scope.spawn(|| {
                let mut work = run(&ledger);
                drop(value(&cache, &mut work, 1).expect("found"));
                pinned.wait();
                pinned.wait();
            });
            pinned.wait();
            cache.evict(&victims);
            let kept = cache.contains_key(&1);
            pinned.wait();
            assert!(kept);
        });
        evict_all(&cache, &ledger);
        assert!(cache.is_empty());
        assert_eq!(ledger.bytes(), 0);
    }

    struct Probe;

    static PROBED: OnceLock<&'static Cache<u32, Arc<Probe>>> = OnceLock::new();

    impl HeapBytes for Probe {
        fn heap_bytes(&self) -> usize {
            0
        }
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            if let Some(cache) = PROBED.get() {
                assert!(cache.0.try_lock().is_ok(), "dropped under the table's lock");
            }
        }
    }

    #[test]
    fn drops_evicted_values_outside_the_tables_lock() {
        let ledger = Ledger::new(f64::INFINITY, Memory::new(f64::INFINITY));
        let cache: &'static Cache<u32, Arc<Probe>> = Box::leak(Box::default());
        PROBED.set(cache).ok().expect("one probed cache");
        let mut work = run(&ledger);
        for key in 0..4 {
            cache.get(&mut work, &key, |_, _| Ok(Probe)).expect("kept");
        }
        drop(work);
        ledger.set_limit(0.0);
        cache.evict(&Victims::waiting(ledger.victims(&FxHashSet::default())));
        assert!(cache.is_empty());
        let mut work = run(&ledger);
        cache.get(&mut work, &9, |_, _| Ok(Probe)).expect("kept");
        drop(work);
        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn stays_whole_under_seeded_interleavings() {
        for seed in 0..8u64 {
            let ledger = Ledger::new(f64::INFINITY, Memory::new(f64::INFINITY));
            let cache: Cache<u32, Arc<u32>> = Cache::default();
            let running = AtomicUsize::new(4);
            let start = Barrier::new(5);
            let lost = Mutex::new(Vec::new());
            thread::scope(|scope| {
                for at in 0..4 {
                    let (ledger, cache, running, start, lost) =
                        (&ledger, &cache, &running, &start, &lost);
                    scope.spawn(move || {
                        let mut seeded = Random(seed * 31 + at + 1);
                        start.wait();
                        for _ in 0..200 {
                            let key = seeded.below(5) as u32;
                            let time_limit = match seeded.below(8) {
                                0 => 1.0,
                                _ => f64::INFINITY,
                            };
                            let mut work = metered(ledger, f64::INFINITY, time_limit);
                            let fate = seeded.below(10);
                            let pause = seeded.below(3);
                            let got = panic::catch_unwind(AssertUnwindSafe(|| {
                                cache.get(&mut work, &key, |_, work| {
                                    for _ in 0..pause {
                                        thread::sleep(Duration::from_micros(200));
                                    }
                                    work.steps(1)?;
                                    match fate {
                                        0 => error("the build fails"),
                                        1 => panic::resume_unwind(Box::new("the build unwinds")),
                                        _ => Ok(key * 2),
                                    }
                                })
                            }));
                            match got {
                                Ok(Ok(found)) => assert_eq!(*found, key * 2),
                                Ok(Err(Fail::Error(_) | Fail::Budget { .. })) | Err(_) => {}
                                Ok(Err(fail)) => {
                                    crate::cache::locked(lost).push(format!("{fail:?}"))
                                }
                            }
                        }
                        running.fetch_sub(1, Ordering::Relaxed);
                    });
                }
                scope.spawn(|| {
                    let mut seeded = Random(seed + 1);
                    start.wait();
                    while running.load(Ordering::Relaxed) > 0 {
                        ledger.set_limit(seeded.below(3) as f64 * 64.0);
                        cache.evict(&Victims::waiting(ledger.victims(&FxHashSet::default())));
                        thread::yield_now();
                    }
                });
            });
            let lost = lost.into_inner().expect("lost");
            assert!(lost.is_empty(), "{lost:?}");
            let waits = ledger.waits();
            assert!(waits.deduplicated <= waits.waited);
            assert_eq!(waits.refused, 0);
            assert!(crate::cache::locked(&ledger.waiting).is_empty());
            assert_eq!(cache.len(), ledger.entries());
            let slots = cache.table().slots.len();
            assert_eq!(slots, cache.len());
            evict_all(&cache, &ledger);
            assert!(cache.is_empty());
            assert_eq!((ledger.entries(), ledger.bytes()), (0, 0));
        }
    }
}
