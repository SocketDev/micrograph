use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, Weak};

use crate::cache::locked;
use crate::util::js::number;
use crate::work::{Budget, Done, Fail};

/// What frees memory when the engine is short of its limit: cache entries
/// no run uses.
pub(crate) trait Free: Send + Sync {
    fn free(&self, bytes: usize) -> bool;
}

/// The bytes the whole engine draws within one limit: what stores, documents
/// and engines hold, and every run, kept cache entry, build step and import.
#[derive(Debug)]
pub struct Memory {
    limit: AtomicU64,
    used: AtomicUsize,
    refused: AtomicU64,
    freers: Mutex<Vec<Weak<dyn Free>>>,
    next: AtomicUsize,
}

static ENGINE: LazyLock<Arc<Memory>> = LazyLock::new(|| Memory::new(f64::INFINITY));

/// What the engine draws, and how often it refused to draw more.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawing {
    pub limit: f64,
    pub used: usize,
    pub refused: u64,
}

impl Memory {
    pub fn new(limit: f64) -> Arc<Memory> {
        Arc::new(Memory {
            limit: AtomicU64::new(limit.to_bits()),
            used: AtomicUsize::new(0),
            refused: AtomicU64::new(0),
            freers: Mutex::default(),
            next: AtomicUsize::new(0),
        })
    }

    /// The process's engine memory, which every engine, store and import shares.
    pub fn engine() -> &'static Arc<Memory> {
        &ENGINE
    }

    pub fn limit(&self) -> f64 {
        f64::from_bits(self.limit.load(Ordering::Relaxed))
    }

    /// Takes effect at the next draw; what is drawn already stays.
    pub fn set_limit(&self, limit: f64) {
        debug_assert!(limit >= 0.0, "a limit is a number of bytes");
        self.limit.store(limit.to_bits(), Ordering::Relaxed);
    }

    pub fn drawing(&self) -> Drawing {
        Drawing {
            limit: self.limit(),
            used: self.used.load(Ordering::Relaxed),
            refused: self.refused.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn register(&self, freer: Weak<dyn Free>) {
        let mut freers = locked(&self.freers);
        freers.retain(|freer| freer.strong_count() > 0);
        freers.push(freer);
    }

    /// Draws `bytes` if they fit as it is.
    fn take(&self, bytes: usize) -> bool {
        let limit = self.limit();
        self.used
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                let after = used.checked_add(bytes)?;
                (after as f64 <= limit).then_some(after)
            })
            .is_ok()
    }

    /// Draws `bytes` if they fit, first freeing what no run uses; never waits for memory.
    pub(crate) fn reserve(&self, bytes: usize) -> bool {
        self.reserve_between(bytes, bytes).is_some()
    }

    /// Draws `most` bytes if they fit, else `least`, freeing what no run
    /// uses toward them; gives how many.
    pub(crate) fn reserve_between(&self, least: usize, most: usize) -> Option<usize> {
        if self.take(most) {
            return Some(most);
        }
        if self.take(least) {
            return Some(least);
        }
        let freers = locked(&self.freers).clone();
        // Each shortage starts with the next engine, so no one engine's cache always goes first.
        let first = self.next.fetch_add(1, Ordering::Relaxed);
        loop {
            let after = self.used.load(Ordering::Relaxed).saturating_add(least);
            let short = (after as f64 - self.limit()).ceil();
            let freed = short > 0.0
                && (0..freers.len()).any(|at| {
                    freers[(first + at) % freers.len()]
                        .upgrade()
                        .is_some_and(|freer| freer.free(short as usize))
                });
            if !freed {
                break;
            }
            if self.take(least) {
                return Some(least);
            }
        }
        self.refused.fetch_add(1, Ordering::Relaxed);
        None
    }

    /// Draws `bytes` already made, past the limit if need be.
    pub(crate) fn charge(&self, bytes: usize) {
        self.used.fetch_add(bytes, Ordering::Relaxed);
    }

    /// Draws `most` bytes if they fit, else `least` past the limit; gives how many.
    pub(crate) fn charge_between(&self, least: usize, most: usize) -> usize {
        if self.take(most) {
            return most;
        }
        self.charge(least);
        least
    }

    pub(crate) fn release(&self, bytes: usize) {
        let was = self.used.fetch_sub(bytes, Ordering::Relaxed);
        debug_assert!(was >= bytes, "released {bytes} of {was} drawn bytes");
    }

    fn adjust(&self, from: usize, to: usize) {
        match to.cmp(&from) {
            std::cmp::Ordering::Greater => self.charge(to - from),
            std::cmp::Ordering::Less => self.release(from - to),
            std::cmp::Ordering::Equal => {}
        }
    }

    pub fn none(self: &Arc<Self>) -> Drawn {
        Drawn {
            memory: self.clone(),
            bytes: 0,
        }
    }

    /// `bytes` drawn until the draw is dropped, refused with a `memory`
    /// failure naming `operator` if the engine has no room for them.
    pub fn draw(self: &Arc<Self>, operator: &str, bytes: usize) -> Done<Drawn> {
        let mut drawn = self.none();
        drawn.grow(operator, bytes)?;
        Ok(drawn)
    }

    pub(crate) fn short(&self, operator: &str) -> Fail {
        Fail::Budget {
            budget: Budget::Memory,
            message: format!(
                "{operator} takes the engine past its memory limit of {} bytes",
                number(self.limit())
            ),
        }
    }
}

/// Bytes drawn from the engine until dropped.
#[must_use]
pub struct Drawn {
    memory: Arc<Memory>,
    bytes: usize,
}

impl Drawn {
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn memory(&self) -> &Arc<Memory> {
        &self.memory
    }

    /// Draws `more` bytes besides, refused if the engine has no room.
    pub fn grow(&mut self, operator: &str, more: usize) -> Done<()> {
        if more > 0 && !self.memory.reserve(more) {
            return Err(self.memory.short(operator));
        }
        self.bytes += more;
        Ok(())
    }

    /// Draws `bytes` from now, made already, past the limit if need be.
    pub fn settle(&mut self, bytes: usize) {
        self.memory.adjust(self.bytes, bytes);
        self.bytes = bytes;
    }

    /// Draws `bytes` from now, refused if the engine has no room for more.
    pub fn resize(&mut self, operator: &str, bytes: usize) -> Done<()> {
        if bytes > self.bytes {
            return self.grow(operator, bytes - self.bytes);
        }
        self.settle(bytes);
        Ok(())
    }

    /// As `resize`, growing first by what `spare` draws.
    pub fn resize_from(&mut self, operator: &str, bytes: usize, spare: &mut Drawn) -> Done<()> {
        if bytes <= self.bytes {
            self.settle(bytes);
            return Ok(());
        }
        spare.hand_over(&self.memory, operator, bytes - self.bytes)?;
        self.bytes = bytes;
        Ok(())
    }

    // Gives `more` bytes of its draw to another holder, drawing what it lacks.
    fn hand_over(&mut self, memory: &Arc<Memory>, operator: &str, more: usize) -> Done<()> {
        debug_assert!(
            Arc::ptr_eq(&self.memory, memory),
            "a draw hands over within one memory"
        );
        let lent = more.min(self.bytes);
        if more > lent && !memory.reserve(more - lent) {
            return Err(memory.short(operator));
        }
        self.bytes -= lent;
        Ok(())
    }
}

impl Drop for Drawn {
    fn drop(&mut self) {
        if self.bytes > 0 {
            self.memory.release(self.bytes);
        }
    }
}

/// What data several holders share draws while any holds it; a clone draws
/// nothing until it is drawn or settled. Lock-free: a lock may allocate
/// where its holders' byte counts would miss it.
#[derive(Debug, Default)]
pub struct Share {
    memory: OnceLock<Arc<Memory>>,
    bytes: AtomicUsize,
}

impl Clone for Share {
    fn clone(&self) -> Self {
        Share::default()
    }
}

impl Share {
    /// Draws `bytes` unless it drew already, refused if the engine has no room.
    pub fn draw(&self, memory: &Arc<Memory>, operator: &str, bytes: usize) -> Done<()> {
        if let Some(bound) = self.memory.get() {
            debug_assert!(Arc::ptr_eq(bound, memory), "a share draws on one memory");
            return Ok(());
        }
        self.resize(memory, operator, bytes)
    }

    /// Draws `bytes` from now, made already, past the limit if need be.
    pub fn settle(&self, memory: &Arc<Memory>, bytes: usize) {
        let memory = self.bound(memory);
        let was = self.bytes.swap(bytes, Ordering::Relaxed);
        memory.adjust(was, bytes);
    }

    /// Draws `bytes` from now, refused if the engine has no room for more.
    pub fn resize(&self, memory: &Arc<Memory>, operator: &str, bytes: usize) -> Done<()> {
        self.resize_from(memory, operator, bytes, &mut memory.none())
    }

    /// As `resize`, growing first by what `spare` draws.
    pub fn resize_from(
        &self,
        memory: &Arc<Memory>,
        operator: &str,
        bytes: usize,
        spare: &mut Drawn,
    ) -> Done<()> {
        let was = self.bytes.load(Ordering::Relaxed);
        if bytes <= was {
            self.settle(memory, bytes);
            return Ok(());
        }
        spare.hand_over(memory, operator, bytes - was)?;
        let memory = self.bound(memory);
        let now = self.bytes.swap(bytes, Ordering::Relaxed);
        memory.adjust(now, was);
        Ok(())
    }

    fn bound(&self, memory: &Arc<Memory>) -> &Arc<Memory> {
        let bound = self.memory.get_or_init(|| memory.clone());
        debug_assert!(Arc::ptr_eq(bound, memory), "a share draws on one memory");
        bound
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        if let Some(memory) = self.memory.get() {
            memory.release(*self.bytes.get_mut());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::{Free, Memory, Share};
    use crate::work::{Budget, Fail};

    struct Freed {
        memory: Arc<Memory>,
        held: Mutex<usize>,
    }

    impl Free for Freed {
        fn free(&self, bytes: usize) -> bool {
            let mut held = self.held.lock().expect("held");
            let freed = bytes.min(*held);
            *held -= freed;
            self.memory.release(freed);
            freed > 0
        }
    }

    #[test]
    fn draws_within_its_limit_and_gives_back_on_drop() {
        let memory = Memory::new(100.0);
        let first = memory.draw("build", 60).expect("fits");
        assert!(matches!(
            memory.draw("build", 41),
            Err(Fail::Budget {
                budget: Budget::Memory,
                ..
            })
        ));
        assert_eq!(memory.drawing().refused, 1);
        drop(first);
        let all = memory.draw("build", 100).expect("fits once freed");
        assert_eq!(memory.drawing().used, 100);
        drop(all);
        assert_eq!(memory.drawing().used, 0);
    }

    #[test]
    fn draws_what_holders_share_once_while_any_holds_it() {
        let memory = Memory::new(100.0);
        let shared = Arc::new(Share::default());
        shared.draw(&memory, "An engine", 60).expect("fits");
        shared
            .draw(&memory, "An engine", 60)
            .expect("drawn already");
        let other = shared.clone();
        drop(shared);
        assert_eq!(memory.drawing().used, 60);
        let copy = (*other).clone();
        copy.settle(&memory, 30);
        assert_eq!(memory.drawing().used, 90);
        drop((other, copy));
        assert_eq!(memory.drawing().used, 0);
    }

    #[test]
    fn a_share_refused_draws_once_there_is_room() {
        let memory = Memory::new(10.0);
        let shared = Share::default();
        assert!(shared.draw(&memory, "An engine", 20).is_err());
        memory.set_limit(100.0);
        shared.draw(&memory, "An engine", 20).expect("fits");
        assert_eq!(memory.drawing().used, 20);
    }

    #[test]
    fn hands_over_a_draw_without_giving_its_room_back() {
        let memory = Memory::new(100.0);
        let mut working = memory.draw("A write", 60).expect("fits");
        let shared = Share::default();
        shared
            .resize_from(&memory, "A write", 50, &mut working)
            .expect("drawn already");
        let mut own = memory.none();
        own.resize_from("A write", 50, &mut working)
            .expect("the rest fits");
        assert_eq!((memory.drawing().used, working.bytes()), (100, 0));
        assert!(own.resize_from("A write", 51, &mut working).is_err());
        drop((shared, own, working));
        assert_eq!(memory.drawing().used, 0);
    }

    #[test]
    fn frees_what_no_run_uses_before_it_refuses() {
        let memory = Memory::new(100.0);
        let freed = Arc::new(Freed {
            memory: memory.clone(),
            held: Mutex::new(70),
        });
        memory.charge(70);
        let weak: std::sync::Weak<Freed> = Arc::downgrade(&freed);
        memory.register(weak);
        let drawn = memory.draw("query", 50).expect("fits after freeing");
        assert_eq!((*freed.held.lock().expect("held"), drawn.bytes()), (50, 50));
        assert!(memory.draw("query", 51).is_err());
        assert_eq!(*freed.held.lock().expect("held"), 0);
    }
}
