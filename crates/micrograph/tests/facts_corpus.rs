//! Corpus cases of W13 and §7's projection, run on fact documents through the bridge.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use serde_json::value::RawValue;
use serde_json::{Value, json};

use micrograph::bridge::{Bridged, Overlaid, Stated, bridge};
use micrograph::facts::Document;
use micrograph::workspace::{
    Completeness, FormBreakKind, Projector, RecordOf, lockfile_form_breaks, project_workspace,
};
use micrograph::{Done, LoadOptions, Meter, Records, Refusal, Registry, Spec, Work, load_overlays};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus() -> PathBuf {
    std::env::var_os("MICROGRAPH_CORPUS")
        .map_or_else(|| root().join("corpus"), |dir| root().join(dir))
}

fn read(path: &str) -> String {
    let at = corpus().join(path);
    fs::read_to_string(&at).unwrap_or_else(|problem| panic!("{}: {problem}", at.display()))
}

fn source(path: &str) -> String {
    let at = root().join(path);
    fs::read_to_string(&at).unwrap_or_else(|problem| panic!("{}: {problem}", at.display()))
}

fn work() -> Work {
    let meter = Meter {
        budget: f64::INFINITY,
        time_limit_ms: f64::INFINITY,
        memory_limit: f64::INFINITY,
        asked: Instant::now(),
    };
    Work::new("test", &meter)
}

fn spec() -> Arc<Spec> {
    Arc::new(Spec::compile(&read("specs/micro-sbom.json")).expect("a spec"))
}

fn compiled(spec: &Spec, sets: &[String]) -> Registry {
    let subjects: Vec<String> = spec
        .subjects
        .iter()
        .map(|subject| subject.name.clone())
        .collect();
    let sets: Vec<&str> = sets.iter().map(String::as_str).collect();
    Registry::compile(&sets, &subjects).expect("a registry")
}

fn registry(spec: &Spec, name: &str) -> Registry {
    let mut sets = vec![source("src/overlay/micro-sbom-overlays.json")];
    if name != "micro-sbom" {
        sets.push(read(&format!("registries/{name}.json")));
    }
    compiled(spec, &sets)
}

fn built_ins(spec: &Spec) -> Registry {
    let sets = [
        "src/overlay/micro-sbom-overlays.json",
        "src/cyclonedx/cyclonedx-overlays.json",
        "src/spdx/spdx-overlays.json",
    ];
    compiled(spec, &sets.map(source))
}

fn cases(path: &str) -> Vec<(Value, String)> {
    read(path)
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let case: Value = serde_json::from_str(line).expect("a case is JSON");
            let raw: RawCase = serde_json::from_str(line).expect("a case is JSON");
            let document = raw
                .document
                .map_or_else(String::new, |raw| raw.get().to_string());
            (case, document)
        })
        .collect()
}

// A case's document as written: its blocks' order is part of it.
#[derive(serde::Deserialize)]
struct RawCase<'a> {
    #[serde(borrow)]
    document: Option<&'a RawValue>,
}

// The first position of each block, by the kinds' names.
fn starts(spec: &Spec, records: &Records) -> BTreeMap<String, usize> {
    let mut starts = BTreeMap::new();
    for at in (0..records.size).rev() {
        let kind = records.kind_of(at as i32);
        if let Some(kind) = spec.kind(kind) {
            starts.insert(kind.name.clone(), at);
        }
    }
    starts
}

// A document's micrograph with its overlays, as facts.
fn bridged_with(
    text: &str,
    overlays: Option<&mut dyn Overlaid>,
) -> (Arc<Spec>, Arc<Records>, Bridged) {
    bridged_in(text, overlays, "micro-sbom")
}

fn bridged_in(
    text: &str,
    overlays: Option<&mut dyn Overlaid>,
    registry_name: &str,
) -> (Arc<Spec>, Arc<Records>, Bridged) {
    let spec = spec();
    let records = Arc::new(Records::parse(&spec, text.as_bytes()).expect("records"));
    let mut work = work();
    let bridged = match overlays {
        Some(overlays) => bridge(&spec, &records, overlays, &mut work),
        None => {
            let registry = registry(&spec, registry_name);
            let mut loaded = load_overlays(
                spec.clone(),
                text.as_bytes(),
                records.clone(),
                &registry,
                built_ins(&spec),
                LoadOptions::default(),
            )
            .unwrap_or_else(|refusal| panic!("the overlays do not load: {refusal:?}"));
            bridge(&spec, &records, &mut loaded, &mut work)
        }
    };
    let bridged = bridged.unwrap_or_else(|_| panic!("the bridge refused"));
    (spec, records, bridged)
}

// A case's `declarations` paths, each with a location.
struct Declared {
    paths: Vec<Vec<i32>>,
}

impl Overlaid for Declared {
    fn stated(&self) -> Done<Vec<Stated>> {
        Ok(vec![Stated {
            name: "declarations".into(),
            subject: "memberDependency".into(),
            declared: None,
        }])
    }

    fn each_value(
        &mut self,
        _: usize,
        visit: &mut dyn FnMut(&[i32], &serde_json::Value) -> Done<()>,
    ) -> Result<(), Refusal> {
        let location = json!({"file": "declared"});
        for path in &self.paths {
            visit(path, &location).map_err(Refusal::Fail)?;
        }
        Ok(())
    }
}

// The kind of break the old store's wording names.
fn kind_of(detail: &str) -> FormBreakKind {
    let kinds = [
        ("its trees are written as", FormBreakKind::Unwritten),
        ("has direct dependencies", FormBreakKind::Direct),
        ("has replacements", FormBreakKind::Replacements),
        ("which a group reads alike", FormBreakKind::Listed),
        ("which none of its groups reaches", FormBreakKind::Unlisted),
    ];
    match kinds.iter().find(|(wording, _)| detail.contains(wording)) {
        Some(&(_, kind)) => kind,
        None => panic!("no kind of break: {detail}"),
    }
}

fn broken_at(case: &Value) -> BTreeMap<i64, FormBreakKind> {
    case["expected"]
        .as_array()
        .expect("expected problems")
        .iter()
        .map(|problem| {
            let at = problem["at"].as_i64().expect("a workspace");
            (at, kind_of(problem["detail"].as_str().expect("a detail")))
        })
        .collect()
}

const UNDECLARED: &str = ", no declarations overlay";

// W13's breaks by workspace record and kind, as the case expects them and
// the facts' through the bridge: a workspace two producers list breaks as
// either of its graphs' copies does. Every reader knows `declaredAt`,
// so a case read without the declarations overlay breaks as its twin with it.
#[test]
fn lockfile_form_corpus() {
    let mut failed = Vec::new();
    let mut run = 0;
    let all = cases("format/lockfile-form.jsonl");
    let by_name: BTreeMap<&str, &Value> = all
        .iter()
        .map(|(case, _)| (case["name"].as_str().expect("a name"), case))
        .collect();
    for (case, text) in &all {
        run += 1;
        let name = case["name"].as_str().expect("a name");
        let mut declared = Declared {
            paths: case["declared"]["paths"]
                .as_array()
                .map(|paths| {
                    paths
                        .iter()
                        .map(|path| serde_json::from_value(path.clone()).expect("a path"))
                        .collect()
                })
                .unwrap_or_default(),
        };
        let (spec, records, bridged) = bridged_with(text, Some(&mut declared));
        let start = starts(&spec, &records)["workspace"] as i32;
        let found = lockfile_form_breaks(&bridged.document, &mut work()).expect("checked");
        let mut kinds: BTreeMap<i64, Vec<FormBreakKind>> = BTreeMap::new();
        for (&(_, workspace), (graph, local)) in &bridged.workspaces {
            let copy = found
                .iter()
                .find(|at| at.graph == *graph && at.workspace == *local);
            if let Some(copy) = copy {
                kinds
                    .entry(i64::from(workspace - start))
                    .or_default()
                    .push(copy.kind);
            }
        }
        let expected = match name.strip_suffix(UNDECLARED) {
            Some(twin) => broken_at(by_name[twin]),
            None => broken_at(case),
        };
        let agree = kinds.len() == expected.len()
            && expected
                .iter()
                .all(|(at, kind)| kinds.get(at).is_some_and(|found| found.contains(kind)));
        if !agree {
            failed.push(format!(
                "{name}\n  expected {expected:?}\n  found    {kinds:?} {:?}",
                found.iter().map(|at| &at.detail).collect::<Vec<_>>()
            ));
        }
    }
    assert!(run > 0, "the corpus has no lockfile form cases");
    assert!(
        failed.is_empty(),
        "{} of {run} cases differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

fn named(doc: &Document, record: &RecordOf) -> Value {
    match *record {
        RecordOf::Package(word) => json!(["package", doc.words().get(word)]),
        RecordOf::Member(word) => json!(["member", doc.words().get(word)]),
    }
}

#[test]
fn projection_corpus() {
    let mut failed = Vec::new();
    let mut run = 0;
    for (case, _) in cases("format/projection.jsonl") {
        let path = case["document"].as_str().expect("a document");
        let text = read(path);
        let (spec, records, bridged) = bridged_with(&text, None);
        let starts = starts(&spec, &records);
        let doc = &bridged.document;
        let mut projector = Projector::new(doc, &mut work()).expect("indexed");
        for expected in case["expected"].as_array().expect("projections") {
            run += 1;
            let producer = starts["producer"] as i32
                + expected["producer"].as_i64().expect("a producer") as i32;
            let workspace = starts["workspace"] as i32
                + expected["workspace"].as_i64().expect("a workspace") as i32;
            let (graph, local) = bridged.workspaces[&(producer, workspace)];
            let projection = project_workspace(doc, graph, local, &mut work()).expect("projected");
            let indexed = projector.project(graph, &mut work()).expect("projected");
            assert_eq!(indexed[local as usize], projection, "{path} indexed");
            let found: Vec<Value> = projection
                .records
                .iter()
                .map(|record| {
                    json!({
                        "record": named(doc, &record.of),
                        "dependsOn": record.depends_on.as_ref().map(|below| {
                            below.iter().map(|at| named(doc, at)).collect::<Vec<_>>()
                        }),
                        "completeness": match record.completeness {
                            Completeness::Complete => "complete",
                            Completeness::Unknown => "unknown",
                            Completeness::Incomplete => "incomplete",
                        },
                        "files": record.files,
                    })
                })
                .collect();
            if found != *expected["records"].as_array().expect("records") {
                failed.push(format!(
                    "{path} {}/{}\n  expected {}\n  found    {}",
                    expected["producer"],
                    expected["workspace"],
                    expected["records"],
                    Value::Array(found)
                ));
            }
        }
    }
    assert!(run > 0, "the corpus has no projections");
    assert!(
        failed.is_empty(),
        "{} of {run} projections differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

// Every corpus micrograph is in lockfile form, and a validation case breaks
// W13 where the case expects it.
#[test]
fn lockfile_form_of_corpus_documents() {
    let mut failed = Vec::new();
    let mut run = 0;
    let mut documents: Vec<String> = Vec::new();
    for dir in ["documents", "format/micrographs"] {
        for entry in fs::read_dir(corpus().join(dir)).expect("a corpus directory") {
            let name = entry
                .expect("an entry")
                .file_name()
                .into_string()
                .expect("a name");
            if name.ends_with(".json") && !name.starts_with("atlas") {
                documents.push(format!("{dir}/{name}"));
            }
        }
    }
    documents.sort();
    for path in documents {
        run += 1;
        let (_, _, bridged) = bridged_with(&read(&path), None);
        let found = lockfile_form_breaks(&bridged.document, &mut work()).expect("checked");
        if !found.is_empty() {
            failed.push(format!("{path}: {found:?}"));
        }
    }
    for (case, text) in cases("format/validate.jsonl") {
        let expected: Vec<&str> = case["expected"]
            .as_array()
            .expect("expected rules")
            .iter()
            .map(|rule| rule.as_str().expect("a rule"))
            .collect();
        let checked = case["options"]["lockfileForm"].as_bool().unwrap_or(true);
        if !checked || expected.iter().any(|&rule| rule != "W13") {
            continue;
        }
        run += 1;
        let registry = case["registry"].as_str().expect("a registry");
        let (_, _, bridged) = bridged_in(&text, None, registry);
        let found = lockfile_form_breaks(&bridged.document, &mut work()).expect("checked");
        if found.is_empty() == expected.contains(&"W13") {
            failed.push(format!("{}: {found:?}", case["name"]));
        }
    }
    assert!(
        failed.is_empty(),
        "{} of {run} documents differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}
