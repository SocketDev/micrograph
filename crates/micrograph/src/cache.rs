use std::borrow::Borrow;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};

use crate::util::bytes::{HeapBytes, arc_bytes, shared_bytes, table_bytes};
use crate::work::{Done, Frame, Ticket, Work};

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
pub struct Ledger(Mutex<Book>);

struct Book {
    limit: f64,
    total: usize,
    stamp: u64,
    kept: FxHashMap<u64, Kept>,
}

struct Kept {
    bytes: usize,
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

impl Ledger {
    pub fn new(limit: f64) -> Arc<Ledger> {
        Arc::new(Ledger(Mutex::new(Book {
            limit,
            total: 0,
            stamp: 0,
            kept: FxHashMap::default(),
        })))
    }

    fn book(&self) -> MutexGuard<'_, Book> {
        locked(&self.0)
    }

    pub fn limit(&self) -> f64 {
        self.book().limit
    }

    pub fn set_limit(&self, limit: f64) {
        self.book().limit = limit;
    }

    /// The bytes the kept entries hold, pinned or not.
    pub fn bytes(&self) -> usize {
        self.book().total
    }

    #[cfg(test)]
    pub fn entries(&self) -> usize {
        self.book().kept.len()
    }

    pub(crate) fn alive(&self, id: u64) -> bool {
        self.book().kept.contains_key(&id)
    }

    fn keep(&self, id: u64, bytes: usize, cost: Arc<Cost>, within: Option<u64>) {
        let mut book = self.book();
        book.stamp += 1;
        book.total += bytes;
        let stamp = book.stamp;
        book.kept.insert(
            id,
            Kept {
                bytes,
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

    pub(crate) fn pin(&self, ids: &[u64]) {
        let mut book = self.book();
        for id in ids {
            book.stamp += 1;
            let stamp = book.stamp;
            if let Some(kept) = book.kept.get_mut(id) {
                kept.pins += 1;
                kept.stamp = stamp;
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
            }
        }
    }

    /// The entries to drop to come within the limit, besides pinned ones and
    /// those in `held`, which dropping did not free (B6).
    pub(crate) fn victims(&self, held: &FxHashSet<u64>) -> FxHashSet<u64> {
        let book = self.book();
        let mut victims = FxHashSet::default();
        if book.total as f64 <= book.limit {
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
            if total as f64 <= book.limit {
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

/// Locks `held`, taking it over from a holder that panicked.
pub(crate) fn locked<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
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

struct Slot<V> {
    id: u64,
    cost: Arc<Cost>,
    value: V,
}

struct Table<K, V> {
    slots: HashMap<K, Slot<V>, FxBuildHasher>,
    ledger: Option<Arc<Ledger>>,
    within: Option<u64>,
}

/// A cache kept as an entry of another, under one of its keys.
pub type Nested<K, V> = Arc<Cache<K, V>>;

/// One kind of entry an engine keeps, under its keys (B6), shared by its
/// runs: its lock is held to find or put a slot, never while an entry is built.
pub struct Cache<K, V>(Mutex<Table<K, V>>);

impl<K, V> Default for Cache<K, V> {
    fn default() -> Self {
        Cache(Mutex::new(Table {
            slots: HashMap::default(),
            ledger: None,
            within: None,
        }))
    }
}

impl<K, V> Table<K, V> {
    fn forget_all(&self) {
        if let Some(ledger) = &self.ledger {
            ledger.forget(self.slots.values().map(|slot| slot.id));
        }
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

/// A kept entry a run may use, or the build of one it must make.
pub enum Lookup<V> {
    Hit(V),
    Build(Frame),
}

impl<K: Eq + Hash, V> Cache<K, V> {
    fn table(&self) -> MutexGuard<'_, Table<K, V>> {
        locked(&self.0)
    }

    #[cfg(test)]
    pub fn contains_key<Q: Eq + Hash + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.table().slots.contains_key(key)
    }

    /// Whether the run used the entry under `key`, which then needs no build.
    pub fn used<Q: Eq + Hash + ?Sized>(&self, work: &Work, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.table()
            .slots
            .get(key)
            .is_some_and(|slot| work.uses(slot.id))
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.table().slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.table().slots.is_empty()
    }

    #[cfg(feature = "measure")]
    pub fn into_values(mut self) -> impl Iterator<Item = V> {
        let table = self.0.get_mut().unwrap_or_else(PoisonError::into_inner);
        table.forget_all();
        std::mem::take(&mut table.slots)
            .into_values()
            .map(|slot| slot.value)
    }

    pub fn held_by(&self, owner: u64) {
        let mut table = self.table();
        table.within = Some(owner);
        if let Some(ledger) = &table.ledger {
            ledger.hold(table.slots.values().map(|slot| slot.id), owner);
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
        for (key, slot) in &self.table().slots {
            if pick(key) {
                into.insert(slot.id);
                inner(&slot.value, into);
            }
        }
    }

    pub fn clear(&self) {
        let slots = {
            let mut table = self.table();
            table.forget_all();
            std::mem::take(&mut table.slots)
        };
        drop(slots);
    }

    pub fn evict(&self, victims: &FxHashSet<u64>)
    where
        V: Shared,
    {
        self.retain(victims, |_| {}, V::shared);
    }

    /// Drops the victims nothing else holds, after `inner` drops those
    /// within each value.
    pub fn evict_nested(&self, victims: &FxHashSet<u64>, inner: impl FnMut(&V))
    where
        V: Shared,
    {
        self.retain(victims, inner, V::shared);
    }

    fn retain(
        &self,
        victims: &FxHashSet<u64>,
        mut inner: impl FnMut(&V),
        held: impl Fn(&V) -> bool,
    ) {
        let mut table = self.table();
        let Table { slots, ledger, .. } = &mut *table;
        let before = slots.len();
        slots.retain(|_, slot| {
            inner(&slot.value);
            if !victims.contains(&slot.id) || held(&slot.value) {
                return true;
            }
            if let Some(ledger) = ledger {
                ledger.forget([slot.id]);
            }
            false
        });
        if slots.len() < before && slots.len() <= slots.capacity() / 4 {
            slots.shrink_to_fit();
        }
    }
}

impl<K: Eq + Hash, V: Clone> Cache<K, V> {
    #[cfg(test)]
    pub fn peek<Q: Eq + Hash + ?Sized>(&self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
    {
        self.table().slots.get(key).map(|slot| slot.value.clone())
    }

    /// The entry under `key` once the run is charged what building it cost,
    /// or the build to make when the run cannot pay that or an entry it used
    /// is gone, so the run fails as building it would.
    pub fn find<Q: Eq + Hash + ?Sized>(&self, work: &mut Work, key: &Q) -> Done<Lookup<V>>
    where
        K: Borrow<Q>,
    {
        self.find_with(work, key, V::clone)
    }
}

impl<K: Eq + Hash, V> Cache<K, V> {
    /// As [`Cache::find`], reading the entry in place.
    pub fn find_with<Q: Eq + Hash + ?Sized, R>(
        &self,
        work: &mut Work,
        key: &Q,
        read: impl FnOnce(&V) -> R,
    ) -> Done<Lookup<R>>
    where
        K: Borrow<Q>,
    {
        {
            let table = self.table();
            if let Some(slot) = table.slots.get(key)
                && work.found(slot.id, &slot.cost)?
            {
                return Ok(Lookup::Hit(read(&slot.value)));
            }
        }
        Ok(Lookup::Build(work.open()))
    }
}

impl<K: HeapBytes + Eq + Hash, V> Cache<K, V> {
    /// Keeps what `frame` built, and the run holds `bytes` for it besides
    /// what the value's own tickets count; the entry's id.
    pub fn keep(&self, work: &mut Work, frame: Frame, key: K, value: V, bytes: usize) -> Done<u64> {
        let closed = work.close(frame, key.heap_bytes() + bytes)?;
        Ok(self.put(work, closed, key, value))
    }

    fn put(&self, work: &mut Work, (id, cost): (u64, Arc<Cost>), key: K, value: V) -> u64 {
        let mut table = self.table();
        let Table {
            slots,
            ledger,
            within,
        } = &mut *table;
        let ledger = ledger.get_or_insert_with(|| work.ledger().clone());
        // The table's growth is the engine's, so it counts toward the cache, not the run.
        let before = table_bytes::<(K, Slot<V>)>(slots.capacity());
        slots.reserve(1);
        let grown = table_bytes::<(K, Slot<V>)>(slots.capacity()) - before;
        let kept = cost.held.max(0) as usize + cost.bytes() + grown.max(size_of::<(K, Slot<V>)>());
        ledger.keep(id, kept, cost.clone(), *within);
        work.keep(kept);
        let replaced = slots.insert(key, Slot { id, cost, value });
        if let Some(old) = &replaced {
            ledger.forget([old.id]);
        }
        drop(table);
        id
    }
}

impl<K: HeapBytes + Eq + Hash, T: HeapBytes> Cache<K, Arc<T>> {
    /// Keeps a shared value, the run holding its allocation and the bytes it holds.
    pub fn keep_arc(&self, work: &mut Work, frame: Frame, key: K, value: Arc<T>) -> Done<u64> {
        let bytes = shared_bytes(&value);
        self.keep(work, frame, key, value, bytes)
    }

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
        let frame = match self.find(work, key)? {
            Lookup::Hit(known) => return Ok(known),
            Lookup::Build(frame) => frame,
        };
        let mut held = work.ticket();
        let built = Arc::new(build(&mut held, work)?);
        drop(held);
        self.keep_arc(work, frame, key.to_owned(), built.clone())?;
        Ok(built)
    }
}

impl<K, J, V> Cache<K, Nested<J, V>>
where
    K: HeapBytes + Eq + Hash,
    J: Eq + Hash,
{
    /// The cache under `outer`, kept empty the first time, its entries held by its own.
    pub fn within<Q: ToOwned<Owned = K> + Eq + Hash + ?Sized>(
        &self,
        work: &mut Work,
        outer: &Q,
    ) -> Done<Nested<J, V>>
    where
        K: Borrow<Q>,
    {
        let frame = match self.find(work, outer)? {
            Lookup::Hit(inner) => return Ok(inner),
            Lookup::Build(frame) => frame,
        };
        let key = outer.to_owned();
        let (id, cost) = work.close(frame, key.heap_bytes() + arc_bytes::<Cache<J, V>>())?;
        let inner = Arc::new(Cache::default());
        inner.held_by(id);
        self.put(work, (id, cost), key, inner.clone());
        Ok(inner)
    }

    /// Drops the victims nothing else holds and that hold none of their own,
    /// after `inner` drops those within each.
    pub fn evict_within(&self, victims: &FxHashSet<u64>, mut inner: impl FnMut(&Cache<J, V>)) {
        self.retain(
            victims,
            |nested| inner(nested),
            |nested| nested.shared() || !nested.is_empty(),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::panic;
    use std::sync::{Arc, Barrier};
    use std::thread;
    use std::time::Instant;

    use rustc_hash::FxHashSet;

    use super::{Cache, Ledger, Lookup};
    use crate::work::{Done, Meter, Work, error};

    fn run(ledger: &Arc<Ledger>) -> Work {
        let meter = Meter {
            budget: f64::INFINITY,
            time_limit_ms: f64::INFINITY,
            memory_limit: f64::INFINITY,
            asked: Instant::now(),
        };
        Work::of("test", &meter, ledger.clone())
    }

    fn value(cache: &Cache<u32, Arc<u32>>, work: &mut Work, key: u32) -> Done<Arc<u32>> {
        cache.get(work, &key, |_, work| {
            work.steps(1)?;
            Ok(key * 2)
        })
    }

    fn evict_all(cache: &Cache<u32, Arc<u32>>, ledger: &Ledger) {
        ledger.set_limit(0.0);
        cache.evict(&ledger.victims(&FxHashSet::default()));
    }

    #[test]
    fn finds_and_keeps_from_many_threads_at_once() {
        let (threads, keys) = (8, 64);
        let ledger = Ledger::new(f64::INFINITY);
        let cache = Cache::default();
        let start = Barrier::new(threads);
        thread::scope(|scope| {
            for at in 0..threads {
                let (cache, ledger, start) = (&cache, &ledger, &start);
                scope.spawn(move || {
                    let mut work = run(ledger);
                    start.wait();
                    for round in 0..keys * 4 {
                        let key = ((round * 7 + at * 13) % keys) as u32;
                        assert_eq!(*value(cache, &mut work, key).expect("value"), key * 2);
                    }
                    work.unpin();
                });
            }
        });
        assert_eq!((cache.len(), ledger.entries()), (keys, keys));
        evict_all(&cache, &ledger);
        assert!(cache.is_empty());
        assert_eq!((ledger.entries(), ledger.bytes()), (0, 0));
    }

    #[test]
    fn evicts_an_entry_whose_value_another_thread_holds_only_once_it_lets_go() {
        let ledger = Ledger::new(f64::INFINITY);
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
            assert!(cache.contains_key(&1));
            evicted.wait();
        });
        evict_all(&cache, &ledger);
        assert!(cache.is_empty());
        assert_eq!(ledger.bytes(), 0);
    }

    #[test]
    fn leaves_no_slot_for_a_build_that_fails_or_unwinds() {
        let ledger = Ledger::new(f64::INFINITY);
        let cache: Cache<u32, Arc<u32>> = Cache::default();
        let mut work = run(&ledger);
        let failed: Done<()> = match cache.find(&mut work, &1).expect("lookup") {
            Lookup::Hit(_) => panic!("nothing is kept"),
            Lookup::Build(_frame) => error("the build fails"),
        };
        assert!(failed.is_err());
        let unwound = thread::scope(|scope| {
            scope
                .spawn(|| {
                    let mut work = run(&ledger);
                    if let Lookup::Build(_frame) = cache.find(&mut work, &1).expect("lookup") {
                        panic::resume_unwind(Box::new("the build unwinds"));
                    }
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
}
