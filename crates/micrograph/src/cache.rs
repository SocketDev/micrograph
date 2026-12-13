use std::borrow::Borrow;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};

use crate::util::bytes::{HeapBytes, arc_bytes, shared_bytes, table_bytes};
use crate::work::{Done, Frame, Work};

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
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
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

    fn forget(&self, id: u64) {
        let mut book = self.book();
        if let Some(kept) = book.kept.remove(&id) {
            book.total -= kept.bytes;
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

// Its entries go one by one, and it with the last.
impl<K, V> Shared for Cache<K, V> {
    fn shared(&self) -> bool {
        !self.table.is_empty()
    }
}

impl<K, V, S> Shared for HashMap<K, V, S> {
    fn shared(&self) -> bool {
        false
    }
}

struct Entry<V> {
    id: u64,
    cost: Arc<Cost>,
    value: V,
}

/// One kind of entry an engine keeps, under its keys (B6).
pub struct Cache<K, V> {
    table: HashMap<K, Entry<V>, FxBuildHasher>,
    ledger: Option<Arc<Ledger>>,
    within: Option<u64>,
}

impl<K, V> Default for Cache<K, V> {
    fn default() -> Self {
        Cache {
            table: HashMap::default(),
            ledger: None,
            within: None,
        }
    }
}

impl<K, V> Drop for Cache<K, V> {
    fn drop(&mut self) {
        if let Some(ledger) = &self.ledger {
            for entry in self.table.values() {
                ledger.forget(entry.id);
            }
        }
    }
}

/// A kept entry a run may use, or the build of one it must make.
pub enum Lookup<'a, V> {
    Hit(&'a mut V),
    Build(Frame),
}

impl<K: Eq + Hash, V> Cache<K, V> {
    #[cfg(test)]
    pub fn contains_key<Q: Eq + Hash + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.table.contains_key(key)
    }

    #[cfg(test)]
    pub fn peek<Q: Eq + Hash + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        self.table.get(key).map(|entry| &entry.value)
    }

    /// Whether the run used the entry under `key`, which then needs no build.
    pub fn used<Q: Eq + Hash + ?Sized>(&self, work: &Work, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.table.get(key).is_some_and(|entry| work.uses(entry.id))
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.table.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.table.is_empty()
    }

    #[cfg(feature = "measure")]
    pub fn into_values(mut self) -> impl Iterator<Item = V> {
        if let Some(ledger) = self.ledger.take() {
            for entry in self.table.values() {
                ledger.forget(entry.id);
            }
        }
        std::mem::take(&mut self.table)
            .into_values()
            .map(|entry| entry.value)
    }

    /// The entry under `key` once the run is charged what building it cost,
    /// or the build to make when the run cannot pay that or an entry it used
    /// is gone, so the run fails as building it would.
    pub fn find<Q: Eq + Hash + ?Sized>(&mut self, work: &mut Work, key: &Q) -> Done<Lookup<'_, V>>
    where
        K: Borrow<Q>,
    {
        let found = match self.table.get(key) {
            Some(entry) => work.found(entry.id, &entry.cost)?,
            None => false,
        };
        Ok(match found {
            true => Lookup::Hit(&mut self.table.get_mut(key).expect("found").value),
            false => Lookup::Build(work.open()),
        })
    }

    pub fn held_by(&mut self, owner: u64) {
        self.within = Some(owner);
        if let Some(ledger) = &self.ledger {
            ledger.hold(self.table.values().map(|entry| entry.id), owner);
        }
    }

    pub fn id_of<Q: Eq + Hash + ?Sized>(&self, key: &Q) -> Option<u64>
    where
        K: Borrow<Q>,
    {
        self.table.get(key).map(|entry| entry.id)
    }

    /// Adds the id of each entry whose key `pick` takes, and through `inner`
    /// those within it.
    pub fn ids(
        &self,
        into: &mut FxHashSet<u64>,
        pick: impl Fn(&K) -> bool,
        mut inner: impl FnMut(&V, &mut FxHashSet<u64>),
    ) {
        for (key, entry) in &self.table {
            if pick(key) {
                into.insert(entry.id);
                inner(&entry.value, into);
            }
        }
    }

    pub fn clear(&mut self) {
        if let Some(ledger) = &self.ledger {
            for entry in self.table.values() {
                ledger.forget(entry.id);
            }
        }
        self.table.clear();
    }

    pub fn evict(&mut self, victims: &FxHashSet<u64>)
    where
        V: Shared,
    {
        self.evict_nested(victims, |_| {});
    }

    /// Drops the victims nothing else holds, after `inner` drops those
    /// within each value.
    pub fn evict_nested(&mut self, victims: &FxHashSet<u64>, mut inner: impl FnMut(&mut V))
    where
        V: Shared,
    {
        let before = self.table.len();
        let ledger = &self.ledger;
        self.table.retain(|_, entry| {
            inner(&mut entry.value);
            if !victims.contains(&entry.id) || entry.value.shared() {
                return true;
            }
            if let Some(ledger) = ledger {
                ledger.forget(entry.id);
            }
            false
        });
        if self.table.len() < before && self.table.len() <= self.table.capacity() / 4 {
            self.table.shrink_to_fit();
        }
    }
}

impl<K: HeapBytes + Eq + Hash, V> Cache<K, V> {
    /// Keeps what `frame` built, and the run holds `bytes` for it besides
    /// what the value's own tickets count.
    pub fn keep(
        &mut self,
        work: &mut Work,
        frame: Frame,
        key: K,
        value: V,
        bytes: usize,
    ) -> Done<&mut V> {
        let (id, cost) = work.close(frame, key.heap_bytes() + bytes)?;
        let ledger = self.ledger.get_or_insert_with(|| work.ledger().clone());
        // The table's growth is the engine's, so it counts toward the cache, not the run.
        let slots = table_bytes::<(K, Entry<V>)>(self.table.capacity());
        self.table.reserve(1);
        let grown = table_bytes::<(K, Entry<V>)>(self.table.capacity()) - slots;
        let kept = cost.held.max(0) as usize + cost.bytes() + grown.max(size_of::<(K, Entry<V>)>());
        ledger.keep(id, kept, cost.clone(), self.within);
        work.keep(kept);
        let entry = Entry { id, cost, value };
        let entry = match self.table.entry(key) {
            std::collections::hash_map::Entry::Occupied(mut known) => {
                let old = std::mem::replace(known.get_mut(), entry);
                ledger.forget(old.id);
                known.into_mut()
            }
            std::collections::hash_map::Entry::Vacant(room) => room.insert(entry),
        };
        Ok(&mut entry.value)
    }
}

impl<K: HeapBytes + Eq + Hash, T: HeapBytes> Cache<K, Arc<T>> {
    /// Keeps a shared value, the run holding its allocation and the bytes it holds.
    pub fn keep_arc(&mut self, work: &mut Work, frame: Frame, key: K, value: Arc<T>) -> Done<()> {
        let bytes = shared_bytes(&value);
        self.keep(work, frame, key, value, bytes).map(|_| ())
    }
}

impl<K, J, V> Cache<K, Cache<J, V>>
where
    K: HeapBytes + Eq + Hash,
    J: Eq + Hash,
{
    /// The cache under `outer`, kept empty the first time.
    pub fn within<Q: ToOwned<Owned = K> + Eq + Hash + ?Sized>(
        &mut self,
        work: &mut Work,
        outer: &Q,
    ) -> Done<&mut Cache<J, V>>
    where
        K: Borrow<Q>,
    {
        if let Lookup::Build(frame) = self.find(work, outer)? {
            self.keep(work, frame, outer.to_owned(), Cache::default(), 0)?;
        }
        let entry = self.table.get_mut(outer).expect("found");
        entry.value.within = Some(entry.id);
        Ok(&mut entry.value)
    }
}
