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
use std::sync::{Arc, Mutex};
use std::time::Instant;

use napi::bindgen_prelude::{AsyncTask, Buffer, Int32Array, Uint32Array};
use napi::{Env, Error, Status, Task};
use napi_derive::napi;
use serde::Deserialize;

use engine::{Engine, ParamValue, RunOptions};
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
    budget: Option<f64>,
    time_limit_ms: Option<f64>,
    memory_limit: Option<f64>,
    limits: Option<Limits>,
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
    #[napi(constructor)]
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
    ) {
        let values = OverlayValues {
            starts: starts.to_vec(),
            paths: paths.to_vec(),
            texts,
        };
        locked(&self.overlays).values.insert(name, Arc::new(values));
    }

    #[napi]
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

    /// Runs on the threadpool, one run at a time; the result is JSON.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn run(&self, node: String, params: Vec<String>, options: String) -> AsyncTask<RunTask> {
        AsyncTask::new(RunTask {
            engine: self.engine.clone(),
            overlays: self.overlays.clone(),
            node,
            params,
            options,
            asked: Instant::now(),
        })
    }
}

pub struct RunTask {
    engine: Arc<Mutex<Engine>>,
    overlays: Arc<Mutex<Overlays>>,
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
            asked: self.asked,
        };
        let plan = query::Plan {
            sort: String::new(),
            params: std::mem::take(&mut self.params),
        };
        let overlays = locked(&self.overlays).clone();
        let answer = locked(&self.engine)
            .run(&node, &plan, &run, overlays)
            .map_err(thrown)?;
        Ok(encode::answer(&answer))
    }

    fn resolve(&mut self, _: Env, output: String) -> napi::Result<String> {
        Ok(output)
    }
}
