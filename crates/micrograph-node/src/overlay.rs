use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;

use napi::bindgen_prelude::{AsyncTask, Buffer};
use napi::{Env, Task};
use napi_derive::napi;

use micrograph::{DocumentOverlays, Fail, Registry, Spec, document_overlays};

use crate::{NativeSpec, failed, overlay_refused, thrown};

fn compiled(spec: &Spec, sets: &[String]) -> napi::Result<Registry> {
    let subjects: Vec<String> = spec
        .subjects
        .iter()
        .map(|subject| subject.name.clone())
        .collect();
    let sets: Vec<&str> = sets.iter().map(String::as_str).collect();
    Registry::compile(&sets, &subjects).map_err(|error| thrown(Fail::Error(error.0)))
}

#[napi(object, object_from_js = false)]
pub struct NativeDocumentOverlay {
    pub key: String,
    pub name: String,
    pub subject: String,
    pub repeatable: bool,
    /// As JSON text.
    pub value: String,
    pub uses: Vec<u32>,
    pub declared: bool,
    pub registered: bool,
}

#[napi(object, object_from_js = false)]
pub struct NativeDocumentType {
    pub name: String,
    pub shared: bool,
    /// As JSON text.
    pub value: String,
    pub uses: Vec<u32>,
}

#[napi(object, object_from_js = false)]
pub struct NativeDocumentOverlays {
    pub overlays: Vec<NativeDocumentOverlay>,
    pub types: Vec<NativeDocumentType>,
}

fn indices(uses: Vec<usize>) -> Vec<u32> {
    uses.into_iter()
        .map(|at| u32::try_from(at).expect("a type's index fits in u32"))
        .collect()
}

impl From<DocumentOverlays> for NativeDocumentOverlays {
    fn from(listed: DocumentOverlays) -> Self {
        NativeDocumentOverlays {
            overlays: listed
                .overlays
                .into_iter()
                .map(|overlay| NativeDocumentOverlay {
                    key: overlay.key,
                    name: overlay.name,
                    subject: overlay.subject,
                    repeatable: overlay.repeatable,
                    value: overlay.value.text(),
                    uses: indices(overlay.uses),
                    declared: overlay.declared,
                    registered: overlay.registered,
                })
                .collect(),
            types: listed
                .types
                .into_iter()
                .map(|type_| NativeDocumentType {
                    name: type_.name,
                    shared: type_.shared,
                    value: type_.value.text(),
                    uses: indices(type_.uses),
                })
                .collect(),
        }
    }
}

pub struct DocumentOverlaysTask {
    spec: Arc<Spec>,
    document: Buffer,
    registry: Vec<String>,
    built_ins: Vec<String>,
}

impl Task for DocumentOverlaysTask {
    type Output = DocumentOverlays;
    type JsValue = NativeDocumentOverlays;

    fn compute(&mut self) -> napi::Result<DocumentOverlays> {
        match panic::catch_unwind(AssertUnwindSafe(|| {
            let registry = compiled(&self.spec, &self.registry)?;
            let built_ins = compiled(&self.spec, &self.built_ins)?;
            document_overlays(&self.spec, &self.document, &registry, built_ins)
                .map_err(overlay_refused)
        })) {
            Ok(done) => done,
            Err(cause) => Err(failed("overlay reader", cause)),
        }
    }

    fn resolve(
        &mut self,
        _: Env,
        listed: DocumentOverlays,
    ) -> napi::Result<NativeDocumentOverlays> {
        Ok(listed.into())
    }
}

/// The overlays a document has records of, from its declarations and its
/// records' names and declarations; `registry` and `builtIns` are overlay sets.
#[napi(ts_return_type = "Promise<NativeDocumentOverlays>")]
pub fn document_overlays_of(
    spec: &NativeSpec,
    document: Buffer,
    registry: Vec<String>,
    built_ins: Vec<String>,
) -> AsyncTask<DocumentOverlaysTask> {
    AsyncTask::new(DocumentOverlaysTask {
        spec: spec.spec.clone(),
        document,
        registry,
        built_ins,
    })
}
