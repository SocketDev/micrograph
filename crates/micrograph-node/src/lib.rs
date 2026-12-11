// The system allocator may keep a run's freed buffers instead of reusing them.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::collections::HashMap;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use napi::bindgen_prelude::{AsyncTask, Buffer, Int32Array, Uint32Array};
use napi::{Env, Error, Status, Task};
use napi_derive::napi;
use serde::Deserialize;

use micrograph::encode::Handles;
use micrograph::{
    Done, Engine, Fail, HostMarks, LIMITS, Limits, Meter, Node, OverlayValues, Overlays,
    ParamValue, Plan, Records, Rule, RunOptions, Spec, SpecError, SubjectSet, Universe, compile,
    encode, read_optional_number,
};

#[napi]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[napi]
pub fn query_rules() -> Vec<&'static str> {
    Rule::ALL.iter().map(|rule| rule.name()).collect()
}

// The wrapper reads the kind from the first line: `query:<rule>`, `record:<rule>` or `error:`.
fn thrown(fail: Fail) -> Error {
    match fail {
        Fail::Query { rule, message } => Error::new(
            Status::GenericFailure,
            format!("query:{}\n{message}", rule.name()),
        ),
        Fail::Record { rule, message } => {
            Error::new(Status::GenericFailure, format!("record:{rule}\n{message}"))
        }
        Fail::Budget { message, .. }
        | Fail::Steps(message)
        | Fail::Unanswerable(message)
        | Fail::Error(message) => Error::new(Status::GenericFailure, format!("error:\n{message}")),
    }
}

fn refused(error: SpecError) -> Error {
    Error::new(Status::GenericFailure, format!("spec:\n{error}"))
}

#[napi]
pub struct NativeSpec {
    spec: Arc<Spec>,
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

#[derive(Deserialize)]
#[serde(untagged)]
enum Param {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Options {
    #[serde(default)]
    params: HashMap<String, Param>,
    #[serde(default, deserialize_with = "read_optional_number")]
    budget: Option<f64>,
    #[serde(default, deserialize_with = "read_optional_number")]
    time_limit_ms: Option<f64>,
    #[serde(default, deserialize_with = "read_optional_number")]
    memory_limit: Option<f64>,
    limits: Option<Limits>,
    #[serde(default, deserialize_with = "read_optional_number")]
    waited_ms: Option<f64>,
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
    overlays: Mutex<Overlays>,
    engine: Arc<Mutex<Engine>>,
}

fn locked<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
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
        document: Buffer,
        has_overlays: bool,
        unresolved_overlays: Vec<String>,
        unresolved_kinds: HashMap<String, String>,
    ) -> napi::Result<Self> {
        let spec = spec.spec.clone();
        let records = Arc::new(Records::parse(&spec, &document).map_err(thrown)?);
        let registered = |name: &str| unresolved_kinds.contains_key(name);
        let registry: Option<&dyn Fn(&str) -> bool> = has_overlays.then_some(&registered);
        let marks = HostMarks::new(unresolved_overlays, registry).map_err(thrown)?;
        let engine = Engine::new(spec.clone(), records, marks).map_err(thrown)?;
        let mut overlays = Overlays {
            present: has_overlays,
            ..Overlays::default()
        };
        overlays.kinds.extend(unresolved_kinds);
        Ok(NativeEngine {
            spec,
            overlays: Mutex::new(overlays),
            engine: Arc::new(Mutex::new(engine)),
        })
    }

    /// The subject kinds of overlays a query names, as the host gives them.
    #[napi]
    pub fn overlay_kinds(&self, kinds: HashMap<String, String>) {
        locked(&self.overlays).kinds.extend(kinds);
    }

    #[napi]
    pub fn overlay_revision(&self, revision: f64) {
        locked(&self.overlays).revision = revision;
    }

    /// One overlay's subject paths and canonical value texts, in the host's order.
    #[napi]
    pub fn overlay_values(
        &self,
        name: String,
        starts: Uint32Array,
        paths: Int32Array,
        texts: Vec<String>,
    ) -> napi::Result<()> {
        let starts = starts.to_vec();
        let ordered = starts.first() == Some(&0)
            && starts.windows(2).all(|pair| pair[0] <= pair[1])
            && starts.len() == texts.len() + 1
            && starts.last().copied() == u32::try_from(paths.len()).ok();
        if !ordered {
            return Err(Error::new(
                Status::InvalidArg,
                format!("The values of {name} do not start where their paths do"),
            ));
        }
        let values = OverlayValues {
            starts,
            paths: paths.to_vec(),
            texts,
        };
        locked(&self.overlays).values.insert(name, Arc::new(values));
        Ok(())
    }

    #[napi(catch_unwind)]
    pub fn compile(&self, node: String, limits: Option<String>) -> napi::Result<NativeCompiled> {
        let node = Node::parse(&node).map_err(thrown)?;
        let limits = match limits {
            Some(limits) => serde_json::from_str(&limits)
                .map_err(|problem| Error::new(Status::InvalidArg, problem.to_string()))?,
            None => LIMITS,
        };
        let overlays = locked(&self.overlays);
        let kind_of = |name: &str| overlays.kind_of(name).map(str::to_string);
        let plan = compile(&self.spec, &node, &kind_of, limits).map_err(thrown)?;
        Ok(NativeCompiled {
            sort: plan.sort,
            params: plan.params,
        })
    }

    /// Runs on the threadpool over the overlays as sent so far; the wrapper
    /// asks for one run at a time. The answer is JSON naming its sets and
    /// universes by their index in `sets` and `universes`.
    #[napi(ts_return_type = "Promise<NativeRun>")]
    pub fn run(&self, node: String, params: Vec<String>, options: String) -> AsyncTask<RunTask> {
        AsyncTask::new(RunTask {
            engine: self.engine.clone(),
            overlays: locked(&self.overlays).clone(),
            node,
            params,
            options,
            asked: Instant::now(),
        })
    }
}

#[napi(object, object_from_js = false)]
pub struct NativeRun {
    pub json: String,
    pub sets: Vec<NativeSubjects>,
    pub universes: Vec<NativeUniverse>,
}

/// A run's subject set, listed by the engine that found it.
#[napi]
pub struct NativeSubjects {
    engine: Arc<Mutex<Engine>>,
    set: SubjectSet,
}

#[napi]
impl NativeSubjects {
    /// Every subject's path, in order, as JSON.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn paths(&self, options: NativeListOptions) -> AsyncTask<ListTask> {
        ListTask::new(&self.engine, Listed::Paths(self.set.clone()), options)
    }
}

/// A run's universe, listed by the engine that found it.
#[napi]
pub struct NativeUniverse {
    engine: Arc<Mutex<Engine>>,
    universe: Arc<Universe>,
}

#[napi]
impl NativeUniverse {
    /// Every node of the universe, as JSON.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn nodes(&self, options: NativeListOptions) -> AsyncTask<ListTask> {
        ListTask::new(&self.engine, Listed::Nodes(self.universe.clone()), options)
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
fn asked_before(now: Instant, waited_ms: f64) -> Instant {
    Some(waited_ms)
        .filter(|waited| waited.is_finite() && *waited > 0.0)
        .and_then(|waited| now.checked_sub(Duration::from_secs_f64(waited / 1000.0)))
        .unwrap_or(now)
}

// Caches a panic left half built must not answer a later call.
fn guarded<T>(
    engine: &Mutex<Engine>,
    call: impl FnOnce(&mut Engine) -> Done<T>,
) -> napi::Result<T> {
    let mut engine = locked(engine);
    match panic::catch_unwind(AssertUnwindSafe(|| call(&mut engine))) {
        Ok(done) => done.map_err(thrown),
        Err(cause) => {
            if let Ok(fresh) = engine.fresh() {
                *engine = fresh;
            }
            let cause = cause
                .downcast_ref::<&str>()
                .map(|cause| cause.to_string())
                .or_else(|| cause.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            Err(thrown(Fail::Error(format!(
                "The native engine failed: {cause}"
            ))))
        }
    }
}

pub struct RunTask {
    engine: Arc<Mutex<Engine>>,
    overlays: Overlays,
    node: String,
    params: Vec<String>,
    options: String,
    asked: Instant,
}

impl Task for RunTask {
    type Output = (String, Handles);
    type JsValue = NativeRun;

    fn compute(&mut self) -> napi::Result<Self::Output> {
        let node = Node::parse(&self.node).map_err(thrown)?;
        let options: Options = serde_json::from_str(&self.options)
            .map_err(|problem| Error::new(Status::InvalidArg, problem.to_string()))?;
        let params = options
            .params
            .into_iter()
            .map(|(name, value)| {
                let value = match value {
                    Param::One(value) => ParamValue::One(value),
                    Param::Many(values) => ParamValue::Many(values),
                };
                (name, value)
            })
            .collect();
        let run = RunOptions {
            params,
            limits: options.limits.unwrap_or(LIMITS),
            meter: Meter {
                budget: options.budget.unwrap_or(f64::INFINITY),
                time_limit_ms: options.time_limit_ms.unwrap_or(f64::INFINITY),
                memory_limit: options.memory_limit.unwrap_or(f64::INFINITY),
                asked: asked_before(self.asked, options.waited_ms.unwrap_or(0.0)),
            },
        };
        let plan = Plan {
            sort: String::new(),
            params: std::mem::take(&mut self.params),
        };
        let overlays = std::mem::take(&mut self.overlays);
        let answer = guarded(&self.engine, |engine| {
            engine.run(&node, &plan, &run, overlays)
        })?;
        let mut handles = Handles::default();
        let json = encode::answer(&answer, &mut handles);
        Ok((json, handles))
    }

    fn resolve(&mut self, _: Env, (json, handles): Self::Output) -> napi::Result<NativeRun> {
        let engine = &self.engine;
        Ok(NativeRun {
            json,
            sets: handles
                .sets
                .into_iter()
                .map(|set| NativeSubjects {
                    engine: engine.clone(),
                    set,
                })
                .collect(),
            universes: handles
                .universes
                .into_iter()
                .map(|universe| NativeUniverse {
                    engine: engine.clone(),
                    universe,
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
    engine: Arc<Mutex<Engine>>,
    listed: Listed,
    meter: Meter,
}

impl ListTask {
    fn new(
        engine: &Arc<Mutex<Engine>>,
        listed: Listed,
        options: NativeListOptions,
    ) -> AsyncTask<ListTask> {
        AsyncTask::new(ListTask {
            engine: engine.clone(),
            listed,
            meter: Meter {
                budget: options.budget,
                time_limit_ms: options.time_limit_ms.unwrap_or(f64::INFINITY),
                memory_limit: options.memory_limit.unwrap_or(f64::INFINITY),
                asked: asked_before(Instant::now(), options.waited_ms),
            },
        })
    }
}

impl Task for ListTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
        let meter = &self.meter;
        match &self.listed {
            Listed::Paths(set) => guarded(&self.engine, |engine| {
                Ok(encode::listing(&engine.subject_paths(set, meter)?))
            }),
            Listed::Nodes(universe) => guarded(&self.engine, |engine| {
                Ok(encode::universe(&engine.universe_listing(universe, meter)?))
            }),
        }
    }

    fn resolve(&mut self, _: Env, output: String) -> napi::Result<String> {
        Ok(output)
    }
}
