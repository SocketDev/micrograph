mod hits;

use std::sync::Arc;
use std::time::Instant;

use napi::bindgen_prelude::{AsyncTask, Int32Array, Uint8Array};
use napi::{Env, Task};
use napi_derive::napi;

use hits::{Components, Hits, Lists, Meter, Model, Replace, Stop};

#[napi]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[napi(object)]
pub struct NativeLists {
    pub start: Int32Array,
    pub targets: Int32Array,
}

#[napi(object)]
pub struct NativeComponents {
    pub of: Int32Array,
    pub members: NativeLists,
}

/// A walk model's arrays, copied; `contexts` lists each context's `from, to` pairs.
#[napi(object)]
pub struct NativeModelArrays {
    pub step: NativeLists,
    pub reverse_step: NativeLists,
    pub root_listers: NativeLists,
    pub identity_of: Int32Array,
    pub identity_roots: NativeLists,
    pub identity_context: Int32Array,
    pub full: NativeComponents,
    pub cut: NativeComponents,
    pub is_from: Uint8Array,
    pub frontiers: NativeLists,
    pub frontier_many: Uint8Array,
    pub contexts: NativeLists,
    pub replacing_to: NativeLists,
}

#[napi(object)]
pub struct NativeHits {
    pub over: Option<String>,
    pub steps: f64,
    pub identities: Int32Array,
    pub start: Int32Array,
    pub targets: Int32Array,
}

fn lists(lists: &NativeLists) -> Lists {
    Lists {
        start: lists.start.to_vec(),
        targets: lists.targets.to_vec(),
    }
}

fn components(components: &NativeComponents) -> Components {
    Components {
        of: components.of.to_vec(),
        members: lists(&components.members),
    }
}

#[napi]
pub struct NativeModel {
    model: Arc<Model>,
}

#[napi]
impl NativeModel {
    #[napi(constructor)]
    pub fn new(arrays: NativeModelArrays) -> Self {
        let contexts = lists(&arrays.contexts);
        let replace = (0..contexts.count() as i32)
            .map(|context| Replace::new(contexts.of(context)))
            .collect();
        NativeModel {
            model: Arc::new(Model {
                step: lists(&arrays.step),
                reverse_step: lists(&arrays.reverse_step),
                root_listers: lists(&arrays.root_listers),
                identity_of: arrays.identity_of.to_vec(),
                identity_roots: lists(&arrays.identity_roots),
                identity_context: arrays.identity_context.to_vec(),
                full: components(&arrays.full),
                cut: components(&arrays.cut),
                is_from: arrays.is_from.to_vec(),
                frontiers: lists(&arrays.frontiers),
                frontier_many: arrays.frontier_many.to_vec(),
                replace,
                replacing_to: lists(&arrays.replacing_to),
            }),
        }
    }

    /// Runs off the main thread, checking the time where the run's own clock
    /// would; `stepsLeft`, `msLeft` and `stepsToClock` may be `Infinity`.
    #[napi]
    pub fn hits(
        &self,
        targets: Int32Array,
        steps_left: f64,
        ms_left: f64,
        steps_to_clock: f64,
    ) -> AsyncTask<HitsTask> {
        AsyncTask::new(HitsTask {
            model: Arc::clone(&self.model),
            targets: targets.to_vec(),
            steps_left,
            ms_left,
            steps_to_clock,
            asked: Instant::now(),
        })
    }
}

// `asked` is when the run called, so time queued for a worker counts against it.
pub struct HitsTask {
    model: Arc<Model>,
    targets: Vec<i32>,
    steps_left: f64,
    ms_left: f64,
    steps_to_clock: f64,
    asked: Instant,
}

pub struct HitsOutput {
    answer: Result<Hits, Stop>,
    steps: u64,
}

impl Task for HitsTask {
    type Output = HitsOutput;
    type JsValue = NativeHits;

    fn compute(&mut self) -> napi::Result<HitsOutput> {
        let mut meter = Meter::new(
            self.steps_left,
            self.asked,
            self.ms_left,
            self.steps_to_clock,
        );
        let answer = self.model.hits(&self.targets, &mut meter);
        Ok(HitsOutput {
            answer,
            steps: meter.spent,
        })
    }

    fn resolve(&mut self, _env: Env, output: HitsOutput) -> napi::Result<NativeHits> {
        let steps = output.steps as f64;
        Ok(match output.answer {
            Ok(hits) => NativeHits {
                over: None,
                steps,
                identities: hits.identities.into(),
                start: hits.start.into(),
                targets: hits.targets.into(),
            },
            Err(stop) => NativeHits {
                over: Some(String::from(match stop {
                    Stop::Steps => "steps",
                    Stop::Time => "time",
                })),
                steps,
                identities: Vec::new().into(),
                start: Vec::new().into(),
                targets: Vec::new().into(),
            },
        })
    }
}
