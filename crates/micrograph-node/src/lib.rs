// The system allocator may keep a run's freed buffers instead of reusing them.
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

mod copied;
pub mod cyclonedx;
pub mod fact_engine;
pub mod facts;
mod held;
pub mod loaded;
pub mod lockfile;
pub mod macrograph;
pub mod overlay;
pub mod pool;

use std::any::Any;
use std::collections::HashMap;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, TryLockError, Weak};
use std::time::{Duration, Instant};

use napi::bindgen_prelude::BufferSlice;
use napi::{Env, Error, Status, Task};
use napi_derive::napi;
use serde::Deserialize;

use crate::copied::Copied;
use crate::pool::Queued;

mod store;

use micrograph::{
    Budget, Chunk, Cursor, Done, Drawn, Engine, Fail, HeapBytes, HostMarks, LIMITS, Ledger, Limits,
    Memory, Meter, Node, Numbering, OverlayValues, Overlays, ParamValue, Params, Plan, Problem,
    RUN_CHUNK_BYTES, Records, Refusal, Registry, Rule, RunOptions, Spec, SubjectSet, Table,
    Universe, Unknown, UnknownParts, ValuesBuilder, compile, core_problems, js_number,
    read_optional_number, shared_bytes,
};

// V8's String::kMaxLength on 64-bit hosts, in UTF-16 code units; a string has
// no more of those than UTF-8 bytes.
pub(crate) const LARGEST_STRING: usize = (1 << 29) - 24;

pub(crate) fn bytes(count: f64) -> napi::Result<usize> {
    if count.is_nan() || count < 0.0 {
        return Err(invalid(format!("A chunk cannot hold {count} bytes")));
    }
    Ok(count as usize)
}

#[napi]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[napi]
pub fn query_rules() -> Vec<&'static str> {
    Rule::ALL.iter().map(|rule| rule.name()).collect()
}

/// What the whole engine draws against its memory limit, every engine's,
/// store's and import's in every JS thread together, and how often it
/// refused to draw more.
#[napi(object, object_from_js = false)]
pub struct NativeEngineMemory {
    pub limit: f64,
    pub used: f64,
    pub refused: f64,
}

/// The most bytes the engine draws at once: what stores, documents and
/// engines hold, and every run's, kept cache entry's, build step's and
/// import's. Takes effect at the next draw.
#[napi]
pub fn set_engine_memory_limit(bytes: f64) -> napi::Result<()> {
    if bytes.is_nan() || bytes < 0.0 {
        return Err(thrown(Fail::Type(format!(
            "An engine memory limit is a number of bytes, not {bytes}"
        ))));
    }
    Memory::engine().set_limit(bytes);
    Ok(())
}

#[napi]
pub fn engine_memory() -> NativeEngineMemory {
    let drawing = Memory::engine().drawing();
    NativeEngineMemory {
        limit: drawing.limit,
        used: drawing.used as f64,
        refused: drawing.refused as f64,
    }
}

fn budget_thrown(budget: &str, limit: f64) -> Error {
    Error::new(
        Status::GenericFailure,
        format!("budget:{budget}\n{}", js_number(limit)),
    )
}

// Short of the engine's memory, as a build step is; any other failure as it is.
pub(crate) fn drawing(fail: Fail) -> Error {
    match fail {
        Fail::Budget {
            budget: Budget::Memory,
            ..
        } => budget_thrown("engineMemory", Memory::engine().limit()),
        fail => thrown(fail),
    }
}

pub(crate) const BUILD_STEP: &str = "A build step";

/// `bytes` a build step or import draws from the engine.
pub(crate) fn draw(bytes: usize) -> napi::Result<Drawn> {
    Memory::engine().draw(BUILD_STEP, bytes).map_err(drawing)
}

pub(crate) fn draw_more(drawn: &mut Drawn, more: usize) -> napi::Result<()> {
    drawn.grow(BUILD_STEP, more).map_err(drawing)
}

pub(crate) fn drawn_values(values: OverlayValues) -> napi::Result<Arc<OverlayValues>> {
    let values = Arc::new(values);
    values.draw(Memory::engine(), BUILD_STEP).map_err(drawing)?;
    Ok(values)
}

// The wrapper reads only Status::GenericFailure errors, by the kind on their first
// line: `query:<rule>`, `record:<rule>`, `overlay:<rule>`, `macrograph:<rule>`,
// `budget:<budget>`, `spec:`, `text:` or `error:`.
pub(crate) fn thrown(fail: Fail) -> Error {
    match fail {
        Fail::Query { rule, message } => Error::new(
            Status::GenericFailure,
            format!("query:{}\n{message}", rule.name()),
        ),
        Fail::Record { rule, message } => {
            Error::new(Status::GenericFailure, format!("record:{rule}\n{message}"))
        }
        Fail::Text(message) => Error::new(Status::GenericFailure, format!("text:\n{message}")),
        Fail::Type(message) => Error::new(Status::GenericFailure, format!("type:\n{message}")),
        Fail::Budget { message, .. }
        | Fail::Steps(message)
        | Fail::Unanswerable(message)
        | Fail::Error(message) => Error::new(Status::GenericFailure, format!("error:\n{message}")),
    }
}

pub(crate) fn closed(what: &str) -> Error {
    thrown(Fail::Error(format!("The {what} is closed")))
}

pub(crate) fn invalid(message: String) -> Error {
    Error::new(Status::InvalidArg, message)
}

pub(crate) fn refused(error: impl std::fmt::Display) -> Error {
    Error::new(Status::GenericFailure, format!("spec:\n{error}"))
}

// The overlay's name and the detail follow as a JSON pair: a name may hold a newline.
pub(crate) fn overlay_refused(refusal: Refusal) -> Error {
    match refusal {
        Refusal::Overlay(error) => Error::new(
            Status::GenericFailure,
            format!(
                "overlay:{}\n{}",
                error.rule,
                serde_json::json!([error.overlay, error.detail])
            ),
        ),
        Refusal::Budget { budget, limit } => budget_thrown(budget.name(), limit),
        Refusal::Fail(fail) => thrown(fail),
    }
}

#[napi]
pub struct NativeSpec {
    pub(crate) spec: Arc<Spec>,
}

#[napi]
impl NativeSpec {
    #[napi(constructor, catch_unwind)]
    pub fn new(json: String) -> napi::Result<Self> {
        Ok(NativeSpec {
            spec: Arc::new(Spec::compile(&json).map_err(refused)?),
        })
    }

    #[napi]
    pub fn compiled(&self) -> String {
        self.spec.describe()
    }
}

/// A part of a document its reader does not know: `part` is `block` (by
/// `key`), `member` (by `block` and `key`), `overlay` (by `name`) or
/// `declaration` (by `at` and `name`).
#[napi(object, object_from_js = false)]
pub struct NativeUnknown {
    pub part: String,
    pub block: Option<String>,
    pub key: Option<String>,
    pub name: Option<String>,
    pub at: Option<f64>,
}

impl From<&Unknown> for NativeUnknown {
    fn from(part: &Unknown) -> Self {
        let mut native = NativeUnknown {
            part: String::new(),
            block: None,
            key: None,
            name: None,
            at: None,
        };
        match part {
            Unknown::Block(key) => {
                native.part = "block".into();
                native.key = Some(key.clone());
            }
            Unknown::Member { block, key } => {
                native.part = "member".into();
                native.block = Some(block.clone());
                native.key = Some(key.clone());
            }
            Unknown::Overlay(name) => {
                native.part = "overlay".into();
                native.name = Some(name.clone());
            }
            Unknown::Declaration { at, name } => {
                native.part = "declaration".into();
                native.at = Some(*at as f64);
                native.name = Some(name.clone());
            }
        }
        native
    }
}

pub(crate) fn native_unknown(parts: &UnknownParts) -> Vec<NativeUnknown> {
    parts.parts().iter().map(NativeUnknown::from).collect()
}

#[napi(object, object_from_js = false)]
pub struct NativeProblem {
    pub rule: String,
    pub block: Option<String>,
    pub at: Option<f64>,
    pub detail: String,
}

impl From<Problem> for NativeProblem {
    fn from(
        Problem {
            rule,
            block,
            at,
            detail,
        }: Problem,
    ) -> Self {
        NativeProblem {
            rule,
            block,
            at: at.map(|at| at as f64),
            detail,
        }
    }
}

pub struct CoreProblemsTask {
    spec: Arc<Spec>,
    document: Vec<u8>,
}

impl Task for CoreProblemsTask {
    type Output = Vec<Problem>;
    type JsValue = Vec<NativeProblem>;

    fn compute(&mut self) -> napi::Result<Vec<Problem>> {
        match panic::catch_unwind(AssertUnwindSafe(|| {
            core_problems(&self.spec, std::mem::take(&mut self.document))
        })) {
            Ok(done) => done.map_err(thrown),
            Err(cause) => Err(failed("validator", cause)),
        }
    }

    fn resolve(&mut self, _: Env, problems: Vec<Problem>) -> napi::Result<Vec<NativeProblem>> {
        Ok(problems.into_iter().map(NativeProblem::from).collect())
    }
}

/// The spec's own rules on a document's JSON text, on the engine's threads.
#[napi(ts_return_type = "Promise<NativeProblem[]>")]
pub fn core_problems_of(spec: &NativeSpec, document: Copied<u8>) -> Queued<CoreProblemsTask> {
    Queued::new(CoreProblemsTask {
        spec: spec.spec.clone(),
        document: document.into_vec(),
    })
}

/// A document's node records as read, each target its position, and the
/// texts of their string ids.
#[napi(object, object_from_js = false)]
pub struct NativeDocumentRecords {
    pub rows: store::NativeRows,
    pub texts: Vec<String>,
}

pub struct DocumentRecordsTask {
    spec: Arc<Spec>,
    document: Vec<u8>,
}

impl Task for DocumentRecordsTask {
    type Output = (store::Rows, Vec<String>);
    type JsValue = NativeDocumentRecords;

    fn compute(&mut self) -> napi::Result<Self::Output> {
        let records = match panic::catch_unwind(AssertUnwindSafe(|| {
            Records::parse(&self.spec, std::mem::take(&mut self.document))
        })) {
            Ok(done) => done.map_err(thrown)?,
            Err(cause) => return Err(failed("reader", cause)),
        };
        let rows = store::rows_of(&self.spec, &records, 0)?;
        Ok((rows, records.texts(1).map(str::to_string).collect()))
    }

    fn resolve(
        &mut self,
        _: Env,
        (rows, texts): Self::Output,
    ) -> napi::Result<NativeDocumentRecords> {
        Ok(NativeDocumentRecords {
            rows: rows.into(),
            texts,
        })
    }
}

/// A document's node records, read on the engine's threads; refuses the
/// first record a reader refuses.
#[napi(ts_return_type = "Promise<NativeDocumentRecords>")]
pub fn records_of(spec: &NativeSpec, document: Copied<u8>) -> Queued<DocumentRecordsTask> {
    Queued::new(DocumentRecordsTask {
        spec: spec.spec.clone(),
        document: document.into_vec(),
    })
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Param {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Options {
    #[serde(default)]
    params: HashMap<String, Param>,
    #[serde(default, deserialize_with = "read_optional_number")]
    pub budget: Option<f64>,
    #[serde(default, deserialize_with = "read_optional_number")]
    pub time_limit_ms: Option<f64>,
    #[serde(default, deserialize_with = "read_optional_number")]
    pub memory_limit: Option<f64>,
    pub limits: Option<Limits>,
    #[serde(default, deserialize_with = "read_optional_number")]
    pub waited_ms: Option<f64>,
}

impl Options {
    pub(crate) fn meter(&self, asked: Instant) -> Meter {
        Meter {
            budget: self.budget.unwrap_or(f64::INFINITY),
            time_limit_ms: self.time_limit_ms.unwrap_or(f64::INFINITY),
            memory_limit: self.memory_limit.unwrap_or(f64::INFINITY),
            asked: asked_before(asked, self.waited_ms.unwrap_or(0.0)),
        }
    }

    pub(crate) fn params(&mut self) -> Params {
        std::mem::take(&mut self.params)
            .into_iter()
            .map(|(name, value)| {
                let value = match value {
                    Param::One(value) => ParamValue::One(value),
                    Param::Many(values) => ParamValue::Many(values),
                };
                (name, value)
            })
            .collect()
    }
}

#[napi(object)]
pub struct NativeCompiled {
    pub sort: String,
    pub params: Vec<String>,
}

// Compiling and sending overlays take their own lock, so the main thread
// never waits on a run.
#[napi]
pub struct NativeEngine {
    spec: Arc<Spec>,
    positions: Mutex<Positions>,
    overlays: Arc<Mutex<Overlays>>,
    default_cache_limit: f64,
    ledger: Arc<Ledger>,
    records_bytes: f64,
    index_bytes: f64,
    engine: Arc<Slot>,
}

// An engine and what its runs answered, all dropped once it closes: by
// `close`, or, where a run holds it, as that run ends.
pub(crate) struct Slot {
    engine: Mutex<Option<Arc<Engine>>>,
    closed: AtomicBool,
    answers: Mutex<Vec<Weak<dyn Release>>>,
}

pub(crate) trait Release: Send + Sync {
    fn release(&self);
}

impl<T: Send> Release for Mutex<Option<T>> {
    fn release(&self) {
        match self.try_lock() {
            Ok(mut held) => drop(held.take()),
            Err(TryLockError::Poisoned(poisoned)) => drop(poisoned.into_inner().take()),
            Err(TryLockError::WouldBlock) => {}
        }
    }
}

impl Slot {
    fn closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn open(&self) -> napi::Result<()> {
        if self.closed() {
            return Err(closed("engine"));
        }
        Ok(())
    }

    // An answer of a run, dropped when the engine closes.
    fn answer<T: Send + 'static>(&self, value: T) -> Arc<Mutex<Option<T>>> {
        let held = Arc::new(Mutex::new(Some(value)));
        let mut answers = locked(&self.answers);
        if answers.len() == answers.capacity() {
            answers.retain(|answer| answer.strong_count() > 0);
        }
        let release: Arc<dyn Release> = held.clone();
        answers.push(Arc::downgrade(&release));
        held
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.engine.release();
        for answer in std::mem::take(&mut *locked(&self.answers)) {
            if let Some(answer) = answer.upgrade() {
                answer.release();
            }
        }
    }
}

/// The bytes an engine holds: its records, the per-node tables over them and
/// the numbering it reads positions by, the overlay values sent to it, and
/// its model and every other cache entry.
#[napi(object, object_from_js = false)]
pub struct NativeEngineBytes {
    pub records: f64,
    pub index: f64,
    pub overlays: f64,
    pub caches: f64,
}

// What a position names: the node a store's numbering puts there, or the
// record of a document's text, whose blocks have these counts by kind.
enum Positions {
    Numbered(Arc<Numbering>),
    Read(Vec<usize>),
}

pub(crate) fn locked<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[napi]
impl NativeEngine {
    /// A document's engine: its spec, the document's JSON text, and the
    /// subject kinds of the host's marks that its registry names.
    #[napi(constructor, catch_unwind)]
    pub fn new(
        spec: &NativeSpec,
        document: BufferSlice,
        has_overlays: bool,
        unresolved_overlays: Vec<String>,
        unresolved_kinds: HashMap<String, String>,
    ) -> napi::Result<Self> {
        NativeEngine::read(
            spec.spec.clone(),
            &document,
            has_overlays,
            unresolved_overlays,
            unresolved_kinds,
        )
    }

    fn read(
        spec: Arc<Spec>,
        document: impl AsRef<[u8]>,
        has_overlays: bool,
        unresolved_overlays: Vec<String>,
        unresolved_kinds: HashMap<String, String>,
    ) -> napi::Result<Self> {
        let parsing = draw(document.as_ref().len())?;
        let records = Arc::new(Records::parse(&spec, document).map_err(thrown)?);
        drop(parsing);
        let mut counts = vec![0; spec.kinds.len()];
        for at in 0..records.size as i32 {
            counts[records.kind_of(at) as usize] += 1;
        }
        NativeEngine::of(
            spec,
            records,
            Positions::Read(counts),
            has_overlays,
            unresolved_overlays,
            unresolved_kinds,
        )
    }

    pub(crate) fn numbered(
        spec: Arc<Spec>,
        records: Arc<Records>,
        numbering: Arc<Numbering>,
        has_overlays: bool,
        unresolved_overlays: Vec<String>,
        unresolved_kinds: HashMap<String, String>,
    ) -> napi::Result<Self> {
        NativeEngine::of(
            spec,
            records,
            Positions::Numbered(numbering),
            has_overlays,
            unresolved_overlays,
            unresolved_kinds,
        )
    }

    fn of(
        spec: Arc<Spec>,
        records: Arc<Records>,
        positions: Positions,
        has_overlays: bool,
        unresolved_overlays: Vec<String>,
        unresolved_kinds: HashMap<String, String>,
    ) -> napi::Result<Self> {
        let registered = |name: &str| unresolved_kinds.contains_key(name);
        let registry: Option<&dyn Fn(&str) -> bool> = has_overlays.then_some(&registered);
        let marks = HostMarks::new(unresolved_overlays, registry).map_err(thrown)?;
        let records_bytes = shared_bytes(&records) as f64;
        if let Positions::Numbered(numbering) = &positions {
            store::drawn(numbering)?;
        }
        let engine = Engine::new(spec.clone(), records, marks).map_err(drawing)?;
        let numbering = match &positions {
            Positions::Numbered(numbering) => shared_bytes(numbering),
            Positions::Read(counts) => counts.heap_bytes(),
        };
        let index_bytes = (engine.index_bytes() + numbering) as f64;
        let overlays = Overlays {
            present: has_overlays,
            ..Overlays::default()
        };
        Ok(NativeEngine {
            spec,
            positions: Mutex::new(positions),
            overlays: Arc::new(Mutex::new(overlays)),
            default_cache_limit: engine.ledger().limit(),
            ledger: engine.ledger().clone(),
            records_bytes,
            index_bytes,
            engine: Arc::new(Slot {
                engine: Mutex::new(Some(engine)),
                closed: AtomicBool::new(false),
                answers: Mutex::new(Vec::new()),
            }),
        })
    }

    /// Drops its records, model, caches, overlay values and every answer its
    /// runs gave, now or, during a run, as the run ends; every later query,
    /// listing or chunk refuses.
    #[napi]
    pub fn close(&self) {
        self.engine.close();
        *locked(&self.overlays) = Overlays::default();
        *locked(&self.positions) = Positions::Read(Vec::new());
    }

    #[napi]
    pub fn default_cache_limit(&self) -> f64 {
        self.default_cache_limit
    }

    /// Without waiting for a run.
    #[napi]
    pub fn held_bytes(&self) -> NativeEngineBytes {
        let overlays = locked(&self.overlays)
            .values
            .values()
            .map(shared_bytes)
            .sum::<usize>();
        let (records, index) = if self.engine.closed() {
            (0.0, 0.0)
        } else {
            (self.records_bytes, self.index_bytes)
        };
        NativeEngineBytes {
            records,
            index,
            overlays: overlays as f64,
            caches: self.ledger.bytes() as f64,
        }
    }

    /// The bytes the engine keeps cached between runs, which takes effect as
    /// a run starts or ends.
    #[napi]
    pub fn set_cache_limit(&self, bytes: f64) -> napi::Result<()> {
        self.engine.open()?;
        if bytes.is_nan() || bytes < 0.0 {
            return Err(thrown(Fail::Type(format!(
                "A cache limit is a number of bytes, not {bytes}"
            ))));
        }
        self.ledger.set_limit(bytes);
        Ok(())
    }

    /// Overlays a query names, as the host's registry declares them: a
    /// declaration block's JSON text, its records by their members' names.
    #[napi(catch_unwind)]
    pub fn overlay_declarations(&self, declarations: String) -> napi::Result<()> {
        self.engine.open()?;
        let subjects: Vec<String> = self
            .spec
            .subjects
            .iter()
            .map(|subject| subject.name.clone())
            .collect();
        let registry = Registry::declared(&declarations, &subjects, &[])
            .map_err(|error| thrown(Fail::Error(error.0)))?;
        locked(&self.overlays).declare(&registry);
        Ok(())
    }

    #[napi]
    pub fn overlay_revision(&self, revision: f64) -> napi::Result<()> {
        self.engine.open()?;
        let mut overlays = locked(&self.overlays);
        if !revision.is_finite() || revision < overlays.revision {
            return Err(invalid(format!(
                "An overlays revision is a finite number that never decreases, not {revision} after {}",
                overlays.revision
            )));
        }
        overlays.revision = revision;
        Ok(())
    }

    /// One overlay's values as read from a document; refuses those of
    /// another overlay, or numbered apart from its own positions: another
    /// numbering than its store's, or for an engine of a document's text,
    /// one whose blocks' counts differ, the only check its records allow.
    #[napi]
    pub fn overlay_values_of(
        &self,
        name: String,
        values: &loaded::NativeOverlayValues,
    ) -> napi::Result<()> {
        self.engine.open()?;
        if values.key != name {
            return Err(invalid(format!(
                "The values are of {}, not {name}",
                values.key
            )));
        }
        let numbered = &values.numbering;
        let same = match &*locked(&self.positions) {
            Positions::Numbered(numbering) => Arc::ptr_eq(numbering, numbered),
            Positions::Read(counts) => counts
                .iter()
                .enumerate()
                .all(|(kind, &count)| numbered.tables.get(kind).map(Table::len) == Some(count)),
        };
        if !same {
            return Err(invalid(format!(
                "The values of {name} are numbered apart from the engine's positions"
            )));
        }
        locked(&self.overlays)
            .values
            .insert(name, values.values.clone());
        Ok(())
    }

    /// One overlay's subject paths and canonical value texts, in the host's
    /// order, read on the engine's threads.
    #[napi(ts_return_type = "Promise<void>")]
    pub fn overlay_values(
        &self,
        name: String,
        starts: Copied<u32>,
        paths: Copied<i32>,
        texts: Vec<String>,
    ) -> napi::Result<Queued<OverlayValuesTask>> {
        self.engine.open()?;
        Ok(Queued::new(OverlayValuesTask {
            engine: self.engine.clone(),
            overlays: self.overlays.clone(),
            name,
            listed: Some((starts, paths, texts)),
        }))
    }

    #[napi(catch_unwind)]
    pub fn overlays_in(&self, node: String) -> napi::Result<Vec<String>> {
        self.engine.open()?;
        Ok(Node::parse(&node).map_err(thrown)?.overlays())
    }

    #[napi(catch_unwind)]
    pub fn compile(&self, node: String, limits: Option<String>) -> napi::Result<NativeCompiled> {
        self.engine.open()?;
        let node = Node::parse(&node).map_err(thrown)?;
        let limits = match limits {
            Some(limits) => {
                serde_json::from_str(&limits).map_err(|problem| invalid(problem.to_string()))?
            }
            None => LIMITS,
        };
        let overlays = locked(&self.overlays);
        let declared = |name: &str| overlays.declared.get(name).cloned();
        let plan = compile(&self.spec, &node, &declared, limits).map_err(thrown)?;
        Ok(NativeCompiled {
            sort: plan.sort,
            params: plan.params,
        })
    }

    /// Runs on the engine's threads over the overlays as sent so far; the
    /// wrapper asks for one call at a time.
    #[napi(ts_return_type = "Promise<QueryCursor>")]
    pub fn start(&self, node: String, params: Vec<String>, options: String) -> Queued<StartTask> {
        Queued::new(StartTask {
            engine: self.engine.clone(),
            overlays: locked(&self.overlays).clone(),
            node,
            params,
            options,
            asked: Instant::now(),
        })
    }
}

pub struct OverlayValuesTask {
    engine: Arc<Slot>,
    overlays: Arc<Mutex<Overlays>>,
    name: String,
    listed: Option<(Copied<u32>, Copied<i32>, Vec<String>)>,
}

impl Task for OverlayValuesTask {
    type Output = Arc<OverlayValues>;
    type JsValue = ();

    fn compute(&mut self) -> napi::Result<Arc<OverlayValues>> {
        let (starts, paths, texts) = self
            .listed
            .take()
            .ok_or_else(|| thrown(Fail::Error("The overlay's values were read twice".into())))?;
        let values = ValuesBuilder::listed(&starts, &paths, &texts).ok_or_else(|| {
            invalid(format!(
                "The values of {} do not start where their paths do",
                self.name
            ))
        })?;
        drawn_values(values)
    }

    // On the JS thread, as `close` is, so a closed engine takes no values.
    fn resolve(&mut self, _: Env, values: Arc<OverlayValues>) -> napi::Result<()> {
        self.engine.open()?;
        locked(&self.overlays)
            .values
            .insert(std::mem::take(&mut self.name), values);
        Ok(())
    }
}

pub struct EngineTask {
    spec: Arc<Spec>,
    document: Vec<u8>,
    has_overlays: bool,
    unresolved_overlays: Vec<String>,
    unresolved_kinds: HashMap<String, String>,
}

impl Task for EngineTask {
    type Output = NativeEngine;
    type JsValue = NativeEngine;

    fn compute(&mut self) -> napi::Result<NativeEngine> {
        NativeEngine::read(
            self.spec.clone(),
            std::mem::take(&mut self.document),
            self.has_overlays,
            std::mem::take(&mut self.unresolved_overlays),
            std::mem::take(&mut self.unresolved_kinds),
        )
    }

    fn resolve(&mut self, _: Env, engine: NativeEngine) -> napi::Result<NativeEngine> {
        Ok(engine)
    }
}

/// A document's engine as `NativeEngine`'s constructor builds it, read on
/// the engine's threads.
#[napi(ts_return_type = "Promise<NativeEngine>")]
pub fn engine_of(
    spec: &NativeSpec,
    document: Copied<u8>,
    has_overlays: bool,
    unresolved_overlays: Vec<String>,
    unresolved_kinds: HashMap<String, String>,
) -> Queued<EngineTask> {
    Queued::new(EngineTask {
        spec: spec.spec.clone(),
        document: document.into_vec(),
        has_overlays,
        unresolved_overlays,
        unresolved_kinds,
    })
}

/// A started run's answer, written a chunk at a time.
#[napi]
pub struct QueryCursor {
    engine: Arc<Slot>,
    cursor: Arc<Mutex<Option<Cursor>>>,
}

#[napi]
impl QueryCursor {
    /// The next chunk of at most `max_bytes` of items, or one item, as JSON
    /// naming its sets and universes by their index in `sets` and `universes`.
    /// A chunk longer than `largest_bytes`, or than a JS string can be, fails
    /// the run `memory`, and throws if that failure cannot fit either. A throw
    /// closes the cursor.
    #[napi(ts_return_type = "Promise<NativeChunk>")]
    pub fn next(
        &self,
        max_bytes: Option<f64>,
        largest_bytes: Option<f64>,
    ) -> napi::Result<Queued<NextTask>> {
        Ok(Queued::new(NextTask {
            engine: self.engine.clone(),
            cursor: self.cursor.clone(),
            max_bytes: max_bytes.map_or(Ok(RUN_CHUNK_BYTES), bytes)?,
            largest: largest_bytes
                .map_or(Ok(LARGEST_STRING), bytes)?
                .min(LARGEST_STRING),
        }))
    }

    /// Releases the answer; the cursor refuses any later chunk.
    #[napi]
    pub fn close(&self) {
        locked(&self.cursor).take();
    }
}

fn taken<T: Clone>(held: &Mutex<Option<T>>, what: &str) -> napi::Result<T> {
    locked(held).clone().ok_or_else(|| closed(what))
}

#[napi(object, object_from_js = false)]
pub struct NativeChunk {
    pub json: String,
    pub sets: Vec<NativeSubjects>,
    pub universes: Vec<NativeUniverse>,
}

/// A run's subject set, listed by the engine that found it.
#[napi]
pub struct NativeSubjects {
    engine: Arc<Slot>,
    set: Arc<Mutex<Option<SubjectSet>>>,
}

#[napi]
impl NativeSubjects {
    /// Every subject's path, in order, as JSON.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn paths(&self, options: NativeListOptions) -> napi::Result<Queued<ListTask>> {
        let set = taken(&self.set, "engine")?;
        Ok(ListTask::new(&self.engine, Listed::Paths(set), options))
    }
}

/// A run's universe, listed by the engine that found it.
#[napi]
pub struct NativeUniverse {
    engine: Arc<Slot>,
    universe: Arc<Mutex<Option<Arc<Universe>>>>,
}

#[napi]
impl NativeUniverse {
    /// Every node of the universe, as JSON.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn nodes(&self, options: NativeListOptions) -> napi::Result<Queued<ListTask>> {
        let universe = taken(&self.universe, "engine")?;
        Ok(ListTask::new(
            &self.engine,
            Listed::Nodes(universe),
            options,
        ))
    }
}

#[napi(object)]
pub struct NativeListOptions {
    pub budget: f64,
    pub time_limit_ms: Option<f64>,
    pub memory_limit: Option<f64>,
    pub waited_ms: f64,
}

// Timed from when the wrapper was asked, not from when the engine was free.
pub(crate) fn asked_before(now: Instant, waited_ms: f64) -> Instant {
    Some(waited_ms)
        .filter(|waited| waited.is_finite() && *waited > 0.0)
        .and_then(|waited| now.checked_sub(Duration::from_secs_f64(waited / 1000.0)))
        .unwrap_or(now)
}

pub(crate) fn panicked(what: &str, cause: Box<dyn Any + Send>) -> Fail {
    let cause = cause
        .downcast_ref::<&str>()
        .map(|cause| cause.to_string())
        .or_else(|| cause.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    Fail::Error(format!("The native {what} failed: {cause}"))
}

pub(crate) fn failed(what: &str, cause: Box<dyn Any + Send>) -> Error {
    thrown(panicked(what, cause))
}

// Caches a panic left half built must not answer a later call.
fn guarded<T>(slot: &Slot, call: impl FnOnce(&Engine) -> Done<T>) -> napi::Result<T> {
    let answer = run_held(slot, call);
    // After unlocking: a close that found the engine locked set the flag first.
    if slot.closed() {
        slot.engine.release();
    }
    answer
}

fn run_held<T>(slot: &Slot, call: impl FnOnce(&Engine) -> Done<T>) -> napi::Result<T> {
    let mut held = locked(&slot.engine);
    let Some(engine) = held.as_mut().filter(|_| !slot.closed()) else {
        return Err(closed("engine"));
    };
    match panic::catch_unwind(AssertUnwindSafe(|| call(engine))) {
        Ok(done) => done.map_err(thrown),
        Err(cause) => {
            if let Ok(fresh) = engine.renewed() {
                *engine = fresh;
            }
            Err(failed("engine", cause))
        }
    }
}

pub struct StartTask {
    engine: Arc<Slot>,
    overlays: Overlays,
    node: String,
    params: Vec<String>,
    options: String,
    asked: Instant,
}

impl Task for StartTask {
    type Output = Cursor;
    type JsValue = QueryCursor;

    fn compute(&mut self) -> napi::Result<Cursor> {
        let node = Node::parse(&self.node).map_err(thrown)?;
        let mut options: Options =
            serde_json::from_str(&self.options).map_err(|problem| invalid(problem.to_string()))?;
        let params = options.params();
        let plan = Plan {
            sort: String::new(),
            params: std::mem::take(&mut self.params),
        };
        let overlays = std::mem::take(&mut self.overlays);
        guarded(&self.engine, |engine| {
            let run = RunOptions {
                params,
                limits: options.limits.unwrap_or(LIMITS),
                meter: options.meter(self.asked),
            };
            engine.start(&node, &plan, &run, overlays)
        })
    }

    fn resolve(&mut self, _: Env, cursor: Cursor) -> napi::Result<QueryCursor> {
        self.engine.open()?;
        Ok(QueryCursor {
            engine: self.engine.clone(),
            cursor: self.engine.answer(cursor),
        })
    }
}

pub struct NextTask {
    engine: Arc<Slot>,
    cursor: Arc<Mutex<Option<Cursor>>>,
    max_bytes: usize,
    largest: usize,
}

impl Task for NextTask {
    type Output = Chunk;
    type JsValue = NativeChunk;

    fn compute(&mut self) -> napi::Result<Chunk> {
        let mut slot = locked(&self.cursor);
        let Some(cursor) = slot.as_mut() else {
            return Err(thrown(Fail::Error("The query's stream is closed".into())));
        };
        let chunk = guarded(&self.engine, |engine| {
            cursor.next(engine, self.max_bytes, self.largest)
        });
        // A throw, or a panic mid-chunk, leaves no answer to go on with.
        if chunk.is_err() {
            *slot = None;
        }
        drop(slot);
        if self.engine.closed() {
            self.cursor.release();
        }
        chunk
    }

    fn resolve(&mut self, _: Env, chunk: Chunk) -> napi::Result<NativeChunk> {
        let engine = &self.engine;
        engine.open()?;
        Ok(NativeChunk {
            json: chunk.json,
            sets: chunk
                .handles
                .sets
                .into_iter()
                .map(|set| NativeSubjects {
                    engine: engine.clone(),
                    set: engine.answer(set),
                })
                .collect(),
            universes: chunk
                .handles
                .universes
                .into_iter()
                .map(|universe| NativeUniverse {
                    engine: engine.clone(),
                    universe: engine.answer(universe),
                })
                .collect(),
        })
    }
}

enum Listed {
    Paths(SubjectSet),
    Nodes(Arc<Universe>),
}

pub struct ListTask {
    engine: Arc<Slot>,
    listed: Listed,
    options: NativeListOptions,
    asked: Instant,
}

impl ListTask {
    fn new(engine: &Arc<Slot>, listed: Listed, options: NativeListOptions) -> Queued<ListTask> {
        let asked = asked_before(Instant::now(), options.waited_ms);
        Queued::new(ListTask {
            engine: engine.clone(),
            listed,
            options,
            asked,
        })
    }
}

impl Task for ListTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
        guarded(&self.engine, |engine| {
            let meter = Meter {
                budget: self.options.budget,
                time_limit_ms: self.options.time_limit_ms.unwrap_or(f64::INFINITY),
                memory_limit: self.options.memory_limit.unwrap_or(f64::INFINITY),
                asked: self.asked,
            };
            match &self.listed {
                Listed::Paths(set) => engine.subject_paths(set, &meter, LARGEST_STRING),
                Listed::Nodes(universe) => {
                    engine.universe_listing(universe, &meter, LARGEST_STRING)
                }
            }
        })
    }

    fn resolve(&mut self, _: Env, output: String) -> napi::Result<String> {
        Ok(output)
    }
}
