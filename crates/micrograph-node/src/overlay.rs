use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;

use napi::bindgen_prelude::{AsyncTask, Buffer};
use napi::{Env, Task};
use napi_derive::napi;

use micrograph::{DocumentOverlays, Fail, Registry, Spec, document_overlays};

use crate::{NativeSpec, failed, overlay_refused, thrown};

/// A registry of overlays and shared types, compiled once for a spec.
#[napi]
pub struct NativeRegistry {
    pub(crate) spec: Arc<Spec>,
    pub(crate) registry: Arc<Registry>,
}

#[napi]
impl NativeRegistry {
    /// `declarations`: the registry as a declaration block's JSON text, its
    /// records by their members' names; `unwritten`, the overlays writers leave out.
    #[napi(constructor, catch_unwind)]
    pub fn new(
        spec: &NativeSpec,
        declarations: String,
        unwritten: Vec<String>,
    ) -> napi::Result<Self> {
        let subjects: Vec<String> = spec
            .spec
            .subjects
            .iter()
            .map(|subject| subject.name.clone())
            .collect();
        let registry = Registry::declared(&declarations, &subjects, &unwritten)
            .map_err(|error| thrown(Fail::Error(error.0)))?;
        Ok(NativeRegistry {
            spec: spec.spec.clone(),
            registry: Arc::new(registry),
        })
    }
}

/// `registry` and `built_ins`, refused unless both are of `spec`.
pub(crate) fn registries(
    spec: &Arc<Spec>,
    registry: &NativeRegistry,
    built_ins: &NativeRegistry,
) -> napi::Result<(Arc<Registry>, Arc<Registry>)> {
    if !Arc::ptr_eq(spec, &registry.spec) || !Arc::ptr_eq(spec, &built_ins.spec) {
        return Err(thrown(Fail::Error("A registry is of another spec".into())));
    }
    Ok((registry.registry.clone(), built_ins.registry.clone()))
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
    registry: Arc<Registry>,
    built_ins: Arc<Registry>,
}

impl Task for DocumentOverlaysTask {
    type Output = DocumentOverlays;
    type JsValue = NativeDocumentOverlays;

    fn compute(&mut self) -> napi::Result<DocumentOverlays> {
        match panic::catch_unwind(AssertUnwindSafe(|| {
            document_overlays(
                &self.spec,
                &self.document,
                &self.registry,
                Registry::clone(&self.built_ins),
            )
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
/// records' names and declarations.
#[napi(ts_return_type = "Promise<NativeDocumentOverlays>")]
pub fn document_overlays_of(
    spec: &NativeSpec,
    document: Buffer,
    registry: &NativeRegistry,
    built_ins: &NativeRegistry,
) -> napi::Result<AsyncTask<DocumentOverlaysTask>> {
    let (registry, built_ins) = registries(&spec.spec, registry, built_ins)?;
    Ok(AsyncTask::new(DocumentOverlaysTask {
        spec: spec.spec.clone(),
        document,
        registry,
        built_ins,
    }))
}
