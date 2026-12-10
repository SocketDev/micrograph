// The system allocator may keep a run's freed buffers instead of reusing them.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod counts;
mod encode;
mod engine;
mod graph;
mod hits;
mod js;
mod members;
mod model;
mod overlays;
mod paths;
mod query;
mod records;
mod shortest;
mod spec;
mod subject_index;
mod subjects;
mod work;

use std::collections::HashMap;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use napi::bindgen_prelude::{AsyncTask, Buffer, Int32Array, Uint32Array};
use napi::{Env, Error, Status, Task};
use napi_derive::napi;
use serde::Deserialize;

use engine::{Engine, ParamValue, RunOptions};
use js::read_optional_number;
use overlays::{OverlayValues, Overlays};
use query::{LIMITS, Limits, Node};
use records::Records;
use spec::Spec;
use work::Fail;

#[napi]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

// The wrapper tells failures apart by the code: `query:<rule>`, `record:<rule>`.
fn thrown(fail: Fail) -> Error {
    match fail {
        Fail::Query { rule, message } => {
            Error::new(Status::GenericFailure, format!("query:{rule}\n{message}"))
        }
        Fail::Record { rule, message } => {
            Error::new(Status::GenericFailure, format!("record:{rule}\n{message}"))
        }
        Fail::Budget { message, .. }
        | Fail::Steps(message)
        | Fail::Unanswerable(message)
        | Fail::Error(message) => Error::new(Status::GenericFailure, format!("error:\n{message}")),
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
    overlays: Arc<Mutex<Overlays>>,
    engine: Arc<Mutex<Engine>>,
}

fn locked<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[napi]
impl NativeEngine {
    /// A document's engine: the spec as the wrapper compiles it, and the
    /// document's JSON text.
    #[napi(constructor, catch_unwind)]
    pub fn new(
        spec: String,
        document: Buffer,
        has_overlays: bool,
        unresolved_overlays: Vec<String>,
    ) -> napi::Result<Self> {
        let spec = Arc::new(Spec::parse(&spec).map_err(thrown)?);
        let records = Arc::new(Records::parse(&spec, &document).map_err(thrown)?);
        let engine = Engine::new(spec.clone(), records, unresolved_overlays).map_err(thrown)?;
        let overlays = Overlays {
            present: has_overlays,
            ..Overlays::default()
        };
        Ok(NativeEngine {
            spec,
            overlays: Arc::new(Mutex::new(overlays)),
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
        let plan = query::compile(&self.spec, &node, &kind_of, limits).map_err(thrown)?;
        Ok(NativeCompiled {
            sort: plan.sort,
            params: plan.params,
        })
    }

    /// Runs on the threadpool over the overlays as sent so far; the wrapper
    /// asks for one run at a time. The result is JSON.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn run(&self, node: String, params: Vec<String>, options: String) -> AsyncTask<RunTask> {
        AsyncTask::new(RunTask {
            engine: self.engine.clone(),
            overlays: Some(locked(&self.overlays).clone()),
            node,
            params,
            options,
            asked: Instant::now(),
        })
    }
}

pub struct RunTask {
    engine: Arc<Mutex<Engine>>,
    overlays: Option<Overlays>,
    node: String,
    params: Vec<String>,
    options: String,
    asked: Instant,
}

impl Task for RunTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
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
            budget: options.budget.unwrap_or(f64::INFINITY),
            time_limit_ms: options.time_limit_ms.unwrap_or(f64::INFINITY),
            memory_limit: options.memory_limit.unwrap_or(f64::INFINITY),
            limits: options.limits.unwrap_or(LIMITS),
            asked: options
                .waited_ms
                .filter(|waited| waited.is_finite() && *waited > 0.0)
                .and_then(|waited| {
                    self.asked
                        .checked_sub(Duration::from_secs_f64(waited / 1000.0))
                })
                .unwrap_or(self.asked),
        };
        let plan = query::Plan {
            sort: String::new(),
            params: std::mem::take(&mut self.params),
        };
        let overlays = self.overlays.take().unwrap_or_default();
        let mut engine = locked(&self.engine);
        let ran = panic::catch_unwind(AssertUnwindSafe(|| {
            engine.run(&node, &plan, &run, overlays)
        }));
        match ran {
            Ok(answer) => Ok(encode::answer(&answer.map_err(thrown)?)),
            Err(cause) => {
                // Caches a panic left half built must not answer a later run.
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

    fn resolve(&mut self, _: Env, output: String) -> napi::Result<String> {
        Ok(output)
    }
}
