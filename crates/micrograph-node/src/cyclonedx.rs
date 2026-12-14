use std::sync::Arc;
use std::time::Instant;

use napi::{Env, Task};
use napi_derive::napi;

use micrograph::Work;
use micrograph::cyclonedx::export;
use micrograph::facts::Document;
use micrograph::workspace::{Completeness, RecordOf};

use crate::facts::NativeFactDocument;
use crate::pool::Queued;
use crate::{Options, invalid, thrown};

#[napi(object)]
pub struct NativeCycloneDXComponent {
    pub bom_ref: String,
    /// A package's, else a member's.
    pub package: bool,
    pub depends_on: Option<Vec<String>>,
    pub files: Vec<String>,
    /// The graph's claims of the package's `cyclonedx.<member>`s, a JSON
    /// object by member.
    pub stated: String,
}

#[napi(object)]
pub struct NativeCycloneDXComposition {
    pub aggregate: String,
    pub dependencies: Vec<String>,
}

#[napi(object)]
pub struct NativeCycloneDXTool {
    pub name: String,
    pub version: Option<String>,
}

/// A workspace's CycloneDX BOM but what the host states of its components.
#[napi(object)]
pub struct NativeCycloneDXBom {
    pub graph: u32,
    pub workspace: u32,
    pub root: Option<String>,
    pub components: Vec<NativeCycloneDXComponent>,
    pub compositions: Vec<NativeCycloneDXComposition>,
    pub tools: Vec<NativeCycloneDXTool>,
}

/// The BOM of each workspace of `graph`, within `options`' budgets.
#[napi(
    js_name = "factCycloneDX",
    ts_return_type = "Promise<NativeCycloneDXBom[]>"
)]
pub fn fact_cyclonedx(
    document: &NativeFactDocument,
    graph: u32,
    options: String,
) -> napi::Result<Queued<CycloneDXTask>> {
    let options: Options =
        serde_json::from_str(&options).map_err(|problem| invalid(problem.to_string()))?;
    Ok(Queued::new(CycloneDXTask {
        document: document.document(),
        graph,
        options,
        asked: Instant::now(),
    }))
}

pub struct CycloneDXTask {
    document: Arc<Document>,
    graph: u32,
    options: Options,
    asked: Instant,
}

impl Task for CycloneDXTask {
    type Output = Vec<NativeCycloneDXBom>;
    type JsValue = Vec<NativeCycloneDXBom>;

    fn compute(&mut self) -> napi::Result<Vec<NativeCycloneDXBom>> {
        let meter = self.options.meter(self.asked);
        meter.checked().map_err(thrown)?;
        let boms =
            export(&self.document, self.graph, &mut Work::new("export", &meter)).map_err(thrown)?;
        let texts = |refs: Vec<&str>| refs.into_iter().map(str::to_string).collect();
        Ok(boms
            .into_iter()
            .map(|bom| NativeCycloneDXBom {
                graph: bom.graph,
                workspace: bom.workspace,
                root: bom.root.map(str::to_string),
                components: bom
                    .components
                    .into_iter()
                    .map(|component| NativeCycloneDXComponent {
                        bom_ref: component.bom_ref.to_string(),
                        package: matches!(component.of, RecordOf::Package(_)),
                        depends_on: component.depends_on.map(texts),
                        files: texts(component.files),
                        stated: object_of(&component.stated),
                    })
                    .collect(),
                compositions: bom
                    .compositions
                    .into_iter()
                    .map(|(completeness, refs)| NativeCycloneDXComposition {
                        aggregate: match completeness {
                            Completeness::Complete => "complete",
                            Completeness::Unknown => "unknown",
                            Completeness::Incomplete => "incomplete",
                        }
                        .to_string(),
                        dependencies: texts(refs),
                    })
                    .collect(),
                tools: bom
                    .tools
                    .into_iter()
                    .map(|tool| NativeCycloneDXTool {
                        name: tool.name.to_string(),
                        version: tool.version.map(str::to_string),
                    })
                    .collect(),
            })
            .collect())
    }

    fn resolve(
        &mut self,
        _: Env,
        boms: Vec<NativeCycloneDXBom>,
    ) -> napi::Result<Vec<NativeCycloneDXBom>> {
        Ok(boms)
    }
}

fn object_of(members: &[(&str, String)]) -> String {
    let members: Vec<String> = members
        .iter()
        .map(|(member, value)| format!("{}:{value}", serde_json::Value::from(*member)))
        .collect();
    format!("{{{}}}", members.join(","))
}
