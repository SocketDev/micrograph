use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex};

use napi::bindgen_prelude::{AsyncTask, Int32Array};
use napi::{Env, Task};
use napi_derive::napi;

use micrograph::{Fail, Held};

use crate::overlay::{NativeRegistry, registries};
use crate::store::{NativeStore, Shared, unbroken};
use crate::{failed, locked, overlay_refused, thrown};

struct Bound {
    held: Held,
    // A panic mid-write leaves the values neither as they were nor written.
    broken: bool,
}

/// Overlay values set on the subjects of one store's nodes.
#[napi]
pub struct NativeHeld {
    store: Shared,
    bound: Arc<Mutex<Bound>>,
}

fn unbroken_values(bound: &Bound) -> napi::Result<()> {
    if bound.broken {
        return Err(thrown(Fail::Error(
            "The overlay values failed in an earlier write".into(),
        )));
    }
    Ok(())
}

#[napi]
impl NativeHeld {
    #[napi(constructor, catch_unwind)]
    pub fn new(
        store: &NativeStore,
        registry: &NativeRegistry,
        built_ins: &NativeRegistry,
    ) -> napi::Result<Self> {
        let (registry, built_ins) = registries(store.spec(), registry, built_ins)?;
        let held =
            Held::new(&registry, built_ins).map_err(|problem| thrown(Fail::Error(problem)))?;
        Ok(NativeHeld {
            store: store.shared(),
            bound: Arc::new(Mutex::new(Bound {
                held,
                broken: false,
            })),
        })
    }

    /// A value, as JSON text, of the overlay `key` for the subject `path` names.
    #[napi(catch_unwind)]
    pub fn set(&self, key: String, path: Int32Array, value: String) -> napi::Result<()> {
        let store = locked(&self.store);
        unbroken(&store)?;
        let mut bound = locked(&self.bound);
        unbroken_values(&bound)?;
        let bound = &mut *bound;
        match panic::catch_unwind(AssertUnwindSafe(|| {
            bound.held.set(&store.store, &key, &path, &value)
        })) {
            Ok(set) => set.map_err(overlay_refused),
            Err(cause) => {
                bound.broken = true;
                Err(failed("overlay values", cause))
            }
        }
    }

    /// The store's micrograph text with the values set.
    #[napi(ts_return_type = "Promise<string>")]
    pub fn document(&self) -> AsyncTask<HeldDocumentTask> {
        AsyncTask::new(HeldDocumentTask {
            store: self.store.clone(),
            bound: self.bound.clone(),
        })
    }
}

pub struct HeldDocumentTask {
    store: Shared,
    bound: Arc<Mutex<Bound>>,
}

impl Task for HeldDocumentTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> napi::Result<String> {
        let mut store = locked(&self.store);
        unbroken(&store)?;
        let mut bound = locked(&self.bound);
        unbroken_values(&bound)?;
        let bound = &mut *bound;
        match panic::catch_unwind(AssertUnwindSafe(|| bound.held.document(&mut store.store))) {
            Ok(written) => written.map_err(overlay_refused),
            // The store changes only by caching its numbering, which a panic leaves whole.
            Err(cause) => {
                bound.broken = true;
                Err(failed("overlay writer", cause))
            }
        }
    }

    fn resolve(&mut self, _: Env, written: String) -> napi::Result<String> {
        Ok(written)
    }
}
