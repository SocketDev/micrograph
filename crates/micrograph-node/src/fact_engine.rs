use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, TryLockError, Weak};
use std::time::Instant;

use napi::{Env, Task};
use napi_derive::napi;

use micrograph::facts::Document;
use micrograph::{
    Done, FactCursor, FactEngine, FactQuery, FactSpec, Fail, LIMITS, RUN_CHUNK_BYTES,
};

use crate::facts::NativeFactDocument;
use crate::pool::{Queued, in_background};
use crate::{LARGEST_STRING, Options, bytes, closed, drawing, failed, invalid, locked, thrown};

// An engine and the cursors of its runs, all dropped once it closes; a run in
// flight holds the engine until it ends.
struct Slot {
    engine: RwLock<Option<Arc<FactEngine>>>,
    document: Arc<Document>,
    spec: Arc<FactSpec>,
    marks: Option<String>,
    closed: AtomicBool,
    cursors: Mutex<Vec<Weak<Held>>>,
}

// A run's cursor with the engine that started it. Closing never waits on a
// chunk being written: that chunk's task drops the cursor as it ends.
pub struct Held {
    run: Mutex<Option<(Arc<FactEngine>, FactCursor)>>,
    engine: usize,
    closed: AtomicBool,
}

impl Held {
    // A run that ends early leaves the cache to settle (§8 B6), off the JS
    // thread; one being written ends in its own task.
    fn release(&self) {
        self.closed.store(true, Ordering::Release);
        let taken = match self.run.try_lock() {
            Ok(mut run) => run.take(),
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner().take(),
            Err(TryLockError::WouldBlock) => None,
        };
        if let Some(run) = taken {
            let _ = in_background(move || ended_early(run));
        }
    }

    fn closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
}

impl Slot {
    fn closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn engine(&self) -> napi::Result<Arc<FactEngine>> {
        if self.closed() {
            return Err(closed("engine"));
        }
        self.engine
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .ok_or_else(|| closed("engine"))
    }

    // Registered before checking its engine is current: `guarded` closes the
    // engine's cursors again once it is replaced, so one of the two closes it.
    fn cursor(&self, engine: Arc<FactEngine>, cursor: FactCursor) -> Arc<Held> {
        let held = Arc::new(Held {
            engine: Arc::as_ptr(&engine).addr(),
            run: Mutex::new(Some((engine, cursor))),
            closed: AtomicBool::new(false),
        });
        {
            let mut cursors = locked(&self.cursors);
            if cursors.len() == cursors.capacity() {
                cursors.retain(|cursor| cursor.strong_count() > 0);
            }
            cursors.push(Arc::downgrade(&held));
        }
        let current = self
            .engine
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|current| Arc::as_ptr(current).addr() == held.engine);
        if !current {
            held.release();
        }
        held
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.engine
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        for cursor in std::mem::take(&mut *locked(&self.cursors)) {
            if let Some(cursor) = cursor.upgrade() {
                cursor.release();
            }
        }
    }

    fn release_on(&self, engine: &Arc<FactEngine>) {
        let engine = Arc::as_ptr(engine).addr();
        for cursor in locked(&self.cursors).iter().filter_map(Weak::upgrade) {
            if cursor.engine == engine {
                cursor.release();
            }
        }
    }

    // A panic may leave the engine half changed: its cursors close, and later
    // runs get a fresh engine with its cache limit, or the slot closes.
    fn guarded<T>(
        &self,
        engine: &Arc<FactEngine>,
        call: impl FnOnce(&FactEngine) -> Done<T>,
    ) -> napi::Result<T> {
        let cause = match panic::catch_unwind(AssertUnwindSafe(|| call(engine))) {
            Ok(done) => return done.map_err(thrown),
            Err(cause) => cause,
        };
        self.release_on(engine);
        let renewed = panic::catch_unwind(AssertUnwindSafe(|| {
            built(
                self.document.clone(),
                self.spec.clone(),
                self.marks.as_deref(),
            )
        }));
        let mut held = self
            .engine
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if held
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, engine))
        {
            match renewed {
                Ok(Ok(fresh)) => {
                    fresh.ledger().set_limit(engine.ledger().limit());
                    *held = Some(fresh);
                }
                _ => {
                    drop(held);
                    self.close();
                }
            }
        }
        // Again once replaced, for a run that registered while it was rebuilt.
        self.release_on(engine);
        Err(failed("engine", cause))
    }
}

// Settling an engine a panic left half changed may panic again; that engine
// is being replaced, so its cache need not settle.
fn ended_early((engine, cursor): (Arc<FactEngine>, FactCursor)) {
    drop(cursor);
    let _ = panic::catch_unwind(AssertUnwindSafe(|| engine.settle()));
}

fn stream_closed() -> napi::Error {
    thrown(Fail::Error("The query's stream is closed".into()))
}

fn built(
    document: Arc<Document>,
    spec: Arc<FactSpec>,
    marks: Option<&str>,
) -> Done<Arc<FactEngine>> {
    let marks = marks.map(FactQuery::parse).transpose()?;
    FactEngine::new(document, spec, marks.as_ref())
}

/// A document's fact query engine, which runs share at once.
#[napi]
pub struct NativeFactEngine {
    slot: Arc<Slot>,
}

#[napi]
impl NativeFactEngine {
    /// Drops the engine and every cursor of its runs, now or, for a run in
    /// flight, as it ends; every later query or chunk refuses.
    #[napi]
    pub fn close(&self) {
        self.slot.close();
    }

    #[napi]
    pub fn cache_limit(&self) -> napi::Result<f64> {
        Ok(self.slot.engine()?.ledger().limit())
    }

    /// The bytes the engine keeps cached between runs, which takes effect as
    /// a run starts or ends.
    #[napi]
    pub fn set_cache_limit(&self, bytes: f64) -> napi::Result<()> {
        if bytes.is_nan() || bytes < 0.0 {
            return Err(thrown(Fail::Type(format!(
                "A cache limit is a number of bytes, not {bytes}"
            ))));
        }
        self.slot.engine()?.ledger().set_limit(bytes);
        Ok(())
    }

    /// Compiles `query` and runs it on the engine's threads, keeping its
    /// answer to write in chunks.
    #[napi(ts_return_type = "Promise<NativeFactCursor>")]
    pub fn start(&self, query: String, options: String) -> Queued<FactStartTask> {
        Queued::new(FactStartTask {
            slot: self.slot.clone(),
            query,
            options,
            asked: Instant::now(),
        })
    }
}

pub struct FactEngineTask {
    document: Arc<Document>,
    predicates: Option<String>,
    marks: Option<String>,
}

impl Task for FactEngineTask {
    type Output = NativeFactEngine;
    type JsValue = NativeFactEngine;

    fn compute(&mut self) -> napi::Result<NativeFactEngine> {
        let spec = match &self.predicates {
            Some(predicates) => {
                let predicates: serde_json::Value = serde_json::from_str(predicates)
                    .map_err(|problem| invalid(format!("Predicates are no JSON: {problem}")))?;
                FactSpec::micro_sbom().declaring(&predicates)
            }
            None => FactSpec::micro_sbom().declaring_from(&self.document),
        };
        let spec = Arc::new(spec.map_err(thrown)?);
        let engine =
            built(self.document.clone(), spec.clone(), self.marks.as_deref()).map_err(drawing)?;
        Ok(NativeFactEngine {
            slot: Arc::new(Slot {
                engine: RwLock::new(Some(engine)),
                document: self.document.clone(),
                spec,
                marks: self.marks.take(),
                closed: AtomicBool::new(false),
                cursors: Mutex::new(Vec::new()),
            }),
        })
    }

    fn resolve(&mut self, _: Env, engine: NativeFactEngine) -> napi::Result<NativeFactEngine> {
        Ok(engine)
    }
}

/// The fact query engine of `document`, built on the engine's threads, over
/// MicroSBOM's predicates and `predicates`, a client's declarations in the
/// writer's form, or else those `document` declares; `marks`, a query of one
/// column of dependencies, names those the host could not resolve.
#[napi(ts_return_type = "Promise<NativeFactEngine>")]
pub fn fact_engine_of(
    document: &NativeFactDocument,
    predicates: Option<String>,
    marks: Option<String>,
) -> Queued<FactEngineTask> {
    Queued::new(FactEngineTask {
        document: document.document(),
        predicates,
        marks,
    })
}

pub struct FactStartTask {
    slot: Arc<Slot>,
    query: String,
    options: String,
    asked: Instant,
}

impl Task for FactStartTask {
    type Output = Arc<Held>;
    type JsValue = NativeFactCursor;

    fn compute(&mut self) -> napi::Result<Arc<Held>> {
        let query = FactQuery::parse(&self.query).map_err(thrown)?;
        let mut options: Options =
            serde_json::from_str(&self.options).map_err(|problem| invalid(problem.to_string()))?;
        let params = options.params();
        let engine = self.slot.engine()?;
        let meter = options.meter(self.asked);
        let limits = options.limits.unwrap_or(LIMITS);
        let cursor = self.slot.guarded(&engine, |engine| {
            let compiled = engine.compile(&query, limits)?;
            engine.start(&compiled, &params, &meter)
        })?;
        let held = self.slot.cursor(engine, cursor);
        if self.slot.closed() {
            held.release();
            return Err(closed("engine"));
        }
        if held.closed() {
            return Err(stream_closed());
        }
        Ok(held)
    }

    fn resolve(&mut self, _: Env, held: Arc<Held>) -> napi::Result<NativeFactCursor> {
        if self.slot.closed() {
            held.release();
            return Err(closed("engine"));
        }
        Ok(NativeFactCursor {
            slot: self.slot.clone(),
            held,
        })
    }
}

/// A started fact run's answer, written a chunk at a time.
#[napi]
pub struct NativeFactCursor {
    slot: Arc<Slot>,
    held: Arc<Held>,
}

#[napi]
impl NativeFactCursor {
    /// The next chunk's JSON: items of at most `max_bytes`, or one item, then
    /// the end. A chunk longer than a JS string can be fails the run `memory`.
    /// A throw closes the cursor.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn next(&self, max_bytes: Option<f64>) -> napi::Result<Queued<FactNextTask>> {
        Ok(Queued::new(FactNextTask {
            slot: self.slot.clone(),
            held: self.held.clone(),
            max_bytes: max_bytes.map_or(Ok(RUN_CHUNK_BYTES), bytes)?,
        }))
    }

    /// Releases the answer, now or as a chunk being written ends; the cursor
    /// refuses any later chunk.
    #[napi]
    pub fn close(&self) {
        self.held.release();
    }
}

pub struct FactNextTask {
    slot: Arc<Slot>,
    held: Arc<Held>,
    max_bytes: usize,
}

impl Task for FactNextTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
        if self.slot.closed() {
            return Err(closed("engine"));
        }
        let mut run = locked(&self.held.run);
        if self.held.closed() {
            if let Some(early) = run.take() {
                ended_early(early);
            }
            return Err(stream_closed());
        }
        let Some((engine, cursor)) = run.as_mut() else {
            return Err(stream_closed());
        };
        let chunk = self.slot.guarded(engine, |engine| {
            cursor.next(engine, self.max_bytes, LARGEST_STRING)
        });
        if chunk.as_ref().is_ok_and(|chunk| chunk.end) {
            *run = None;
        } else if (chunk.is_err() || self.held.closed() || self.slot.closed())
            && let Some(early) = run.take()
        {
            ended_early(early);
        }
        drop(run);
        // A close that found the run locked left it to this task.
        if self.held.closed() {
            self.held.release();
        }
        chunk.map(|chunk| chunk.json)
    }

    fn resolve(&mut self, _: Env, json: String) -> napi::Result<String> {
        Ok(json)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex, RwLock};
    use std::time::Instant;

    use micrograph::facts::Builder;
    use micrograph::{Done, FactQuery, FactSpec, LIMITS, Meter, Params, Work};

    use super::{Slot, built};

    fn meter() -> Meter {
        Meter {
            budget: f64::INFINITY,
            time_limit_ms: f64::INFINITY,
            memory_limit: f64::INFINITY,
            asked: Instant::now(),
        }
    }

    fn slot() -> Slot {
        let mut work = Work::new("test", &meter());
        let document = Arc::new(
            Builder::new(&mut work)
                .finish(&mut work)
                .expect("a document"),
        );
        let spec = FactSpec::micro_sbom();
        Slot {
            engine: RwLock::new(Some(
                built(document.clone(), spec.clone(), None).expect("an engine"),
            )),
            document,
            spec,
            marks: None,
            closed: AtomicBool::new(false),
            cursors: Mutex::new(Vec::new()),
        }
    }

    #[test]
    fn a_run_started_before_another_panics_reads_no_damaged_engine() {
        let slot = slot();
        let engine = slot.engine().expect("an engine");
        let query = FactQuery::parse(r#"{"op":"graphs"}"#).expect("a query");
        let cursor = slot
            .guarded(&engine, |engine| {
                let compiled = engine.compile(&query, LIMITS)?;
                engine.start(&compiled, &Params::default(), &meter())
            })
            .expect("a cursor");
        let panicked = slot.guarded(&engine, |_| -> Done<()> { panic!("a run panics") });
        assert!(panicked.is_err());
        let held = slot.cursor(engine, cursor);
        assert!(held.closed());
    }
}
