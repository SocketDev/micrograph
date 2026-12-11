use std::collections::HashMap;
use std::hash::{BuildHasher, Hash};
use std::ops::Deref;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use serde::Serialize;

use crate::util::bytes::{HeapBytes, table_bytes};
use crate::util::js::number;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Budget {
    Steps,
    Time,
    Memory,
}

impl Budget {
    pub fn name(self) -> &'static str {
        match self {
            Budget::Steps => "steps",
            Budget::Time => "time",
            Budget::Memory => "memory",
        }
    }
}

#[derive(Debug)]
pub enum Fail {
    Budget { budget: Budget, message: String },
    // A path search's own cap, reported as a steps failure.
    Steps(String),
    Unanswerable(String),
    Query { rule: Rule, message: String },
    // Thrown, not reported: a document or spec the engine cannot read.
    Record { rule: String, message: String },
    Error(String),
}

pub type Done<T> = Result<T, Fail>;

pub fn error<T>(message: impl Into<String>) -> Done<T> {
    Err(Fail::Error(message.into()))
}

/// The rule a query breaks; the wrapper names each one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    Sort,
    Overlay,
    Ref,
    Limit,
    Param,
    Spec,
    Value,
}

impl Rule {
    pub const ALL: [Rule; 7] = [
        Rule::Sort,
        Rule::Overlay,
        Rule::Ref,
        Rule::Limit,
        Rule::Param,
        Rule::Spec,
        Rule::Value,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Rule::Sort => "sort",
            Rule::Overlay => "overlay",
            Rule::Ref => "ref",
            Rule::Limit => "limit",
            Rule::Param => "param",
            Rule::Spec => "spec",
            Rule::Value => "value",
        }
    }
}

pub fn query_error<T>(rule: Rule, message: String) -> Done<T> {
    Err(Fail::Query { rule, message })
}

pub fn budget_error(operator: &str, limit: f64, budget: Budget) -> Fail {
    let over = match budget {
        Budget::Steps => format!("needs more than {} steps", number(limit)),
        Budget::Time => format!("takes more than {} ms", number(limit)),
        Budget::Memory => format!("keeps more than {} bytes", number(limit)),
    };
    Fail::Budget {
        budget,
        message: format!("{operator} {over}"),
    }
}

const STEPS_PER_CLOCK: f64 = 4096.0;

/// The limits a run is metered against, its time counted from when it was asked for.
pub struct Meter {
    pub budget: f64,
    pub time_limit_ms: f64,
    pub memory_limit: f64,
    pub asked: Instant,
}

impl Meter {
    pub fn checked(&self) -> Done<()> {
        for (name, limit) in [
            ("budget", self.budget),
            ("time limit", self.time_limit_ms),
            ("memory limit", self.memory_limit),
        ] {
            if limit.is_nan() {
                return query_error(Rule::Limit, format!("The {name} is no number"));
            }
        }
        Ok(())
    }
}

/// What a run took: its time, steps and the most bytes it held at once: its
/// new cache entries, its live subject sets and what builds them.
#[derive(Serialize)]
pub struct Stats {
    pub ms: f64,
    pub steps: f64,
    pub held: f64,
}

/// A run's meter: steps, wall time from when the run was asked for, and the
/// most it held at once: what it keeps, and what its tickets take while alive.
pub struct Work {
    pub operator: String,
    pub limit: f64,
    pub time_limit_ms: f64,
    pub memory_limit: f64,
    pub spent: f64,
    pub held: f64,
    kept: f64,
    live: Arc<AtomicUsize>,
    started: Instant,
    clock_at: f64,
}

#[cfg(test)]
pub fn unmetered() -> Work {
    Work::new(
        "test",
        &Meter {
            budget: f64::INFINITY,
            time_limit_ms: f64::INFINITY,
            memory_limit: f64::INFINITY,
            asked: Instant::now(),
        },
    )
}

/// Bytes a value takes from the run that made it, given back when the ticket
/// is dropped.
#[derive(Debug)]
pub struct Ticket {
    live: Arc<AtomicUsize>,
    bytes: usize,
}

impl Ticket {
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn resize(&mut self, work: &mut Work, bytes: usize) -> Done<()> {
        if bytes == self.bytes {
            return Ok(());
        }
        match bytes > self.bytes {
            true => self.live.fetch_add(bytes - self.bytes, Ordering::Relaxed),
            false => self.live.fetch_sub(self.bytes - bytes, Ordering::Relaxed),
        };
        self.bytes = bytes;
        work.peaked()
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.live.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

/// A value whose heap bytes count toward the run that made it while it lives.
pub struct Counted<T: HeapBytes> {
    value: T,
    ticket: Ticket,
}

impl<T: HeapBytes> Counted<T> {
    pub fn new(value: T, work: &mut Work) -> Done<Counted<T>> {
        let ticket = work.take(value.heap_bytes())?;
        Ok(Counted { value, ticket })
    }

    pub fn update<R>(
        &mut self,
        work: &mut Work,
        change: impl FnOnce(&mut T, &mut Work) -> Done<R>,
    ) -> Done<R> {
        let out = change(&mut self.value, work)?;
        self.ticket.resize(work, self.value.heap_bytes())?;
        Ok(out)
    }

    pub fn into_inner(self) -> T {
        self.value
    }
}

impl<T: HeapBytes> Counted<Vec<T>> {
    pub fn push(&mut self, item: T, work: &mut Work) -> Done<()> {
        self.update(work, |items, _| {
            items.push(item);
            Ok(())
        })
    }
}

impl<T: HeapBytes> Deref for Counted<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T: HeapBytes> HeapBytes for Counted<T> {
    const FLAT: bool = true;

    fn heap_bytes(&self) -> usize {
        0
    }
}

impl Work {
    pub fn new(operator: &str, meter: &Meter) -> Self {
        Work {
            operator: operator.to_string(),
            limit: meter.budget,
            time_limit_ms: meter.time_limit_ms,
            memory_limit: meter.memory_limit,
            spent: 0.0,
            held: 0.0,
            kept: 0.0,
            live: Arc::default(),
            started: meter.asked,
            clock_at: if meter.time_limit_ms == f64::INFINITY {
                f64::INFINITY
            } else {
                STEPS_PER_CLOCK
            },
        }
    }

    pub fn stats(&self) -> Stats {
        Stats {
            ms: self.ms(),
            steps: self.spent,
            held: self.held,
        }
    }

    pub fn keep(&mut self, bytes: usize) -> Done<()> {
        self.kept += bytes as f64;
        self.peaked()
    }

    /// The value in `cell`, built and kept by the first run that asks for it.
    pub fn keep_once<'a, T: HeapBytes>(
        &mut self,
        cell: &'a OnceLock<T>,
        build: impl FnOnce(&mut Work) -> Done<T>,
    ) -> Done<&'a T> {
        if let Some(known) = cell.get() {
            return Ok(known);
        }
        let built = build(self)?;
        self.keep(built.heap_bytes())?;
        Ok(cell.get_or_init(|| built))
    }

    /// Caches `value` under `key`, keeping its slot, its key and the `bytes` it holds.
    pub fn keep_entry<K: HeapBytes + Eq + Hash, V, S: BuildHasher>(
        &mut self,
        table: &mut HashMap<K, V, S>,
        key: K,
        value: V,
        bytes: usize,
    ) -> Done<()> {
        self.keep_room(table, 1, key.heap_bytes() + bytes)?;
        table.insert(key, value);
        Ok(())
    }

    /// Makes room for `more` entries, keeping the slots it adds and `bytes` besides.
    pub fn keep_room<K: Eq + Hash, V, S: BuildHasher>(
        &mut self,
        table: &mut HashMap<K, V, S>,
        more: usize,
        bytes: usize,
    ) -> Done<()> {
        let capacity = table.capacity();
        table.reserve(more);
        let slots = table_bytes::<(K, V)>(table.capacity()) - table_bytes::<(K, V)>(capacity);
        if let Err(fail) = self.keep(slots + bytes) {
            table.shrink_to(capacity);
            return Err(fail);
        }
        Ok(())
    }

    pub fn take(&mut self, bytes: usize) -> Done<Ticket> {
        let mut ticket = Ticket {
            live: self.live.clone(),
            bytes: 0,
        };
        ticket.resize(self, bytes)?;
        Ok(ticket)
    }

    fn peaked(&mut self) -> Done<()> {
        let now = self.kept + self.live.load(Ordering::Relaxed) as f64;
        self.held = self.held.max(now);
        if now > self.memory_limit {
            return Err(budget_error(
                &self.operator,
                self.memory_limit,
                Budget::Memory,
            ));
        }
        Ok(())
    }

    pub fn step(&mut self, count: f64) -> Done<()> {
        self.spent += count;
        if self.spent > self.limit {
            return Err(budget_error(&self.operator, self.limit, Budget::Steps));
        }
        if self.spent >= self.clock_at {
            self.clock_at = self.spent + STEPS_PER_CLOCK;
            if self.ms() > self.time_limit_ms {
                return Err(budget_error(
                    &self.operator,
                    self.time_limit_ms,
                    Budget::Time,
                ));
            }
        }
        Ok(())
    }

    pub fn steps(&mut self, count: usize) -> Done<()> {
        self.step(count as f64)
    }

    pub fn one(&mut self) -> Done<()> {
        self.step(1.0)
    }

    pub fn ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    pub fn left(&self) -> f64 {
        (self.limit - self.spent).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::{Meter, Work};

    fn work(memory_limit: f64) -> Work {
        Work::new(
            "test",
            &Meter {
                budget: f64::INFINITY,
                time_limit_ms: f64::INFINITY,
                memory_limit,
                asked: Instant::now(),
            },
        )
    }

    #[test]
    fn holds_the_most_kept_and_live_at_once() {
        let mut work = work(f64::INFINITY);
        work.keep(10).expect("keep");
        let mut first = work.take(100).expect("take");
        let second = work.take(50).expect("take");
        assert_eq!(work.held, 160.0);
        drop(second);
        first.resize(&mut work, 120).expect("resize");
        assert_eq!(work.held, 160.0);
        first.resize(&mut work, 200).expect("resize");
        assert_eq!(work.held, 210.0);
        drop(first);
        work.take(30).expect("take");
        assert_eq!(work.held, 210.0);
        assert_eq!(work.stats().held, 210.0);
    }

    #[test]
    fn fails_past_the_limit_and_gives_back_what_failed() {
        let mut work = work(100.0);
        let kept = work.take(60).expect("take");
        assert!(work.take(41).is_err());
        drop(kept);
        assert!(work.take(100).is_ok());
    }

    #[test]
    fn counts_a_ticket_toward_its_own_run_only() {
        let mut first = work(f64::INFINITY);
        let ticket = first.take(70).expect("take");
        drop(first);
        let mut second = work(f64::INFINITY);
        second.take(5).expect("take");
        drop(ticket);
        assert_eq!(second.take(0).map(|ticket| ticket.bytes()).ok(), Some(0));
        assert_eq!(second.held, 5.0);
    }
}
