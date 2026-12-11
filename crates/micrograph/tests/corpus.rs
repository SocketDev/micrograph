//! The query and validation cases of the language-neutral corpus (`corpus/`), run natively.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use serde_json::{Map, Value, json};

use micrograph::encode::Handles;
use micrograph::{
    Engine, Fail, HostMarks, LIMITS, Limits, Meter, Node, OverlayValues, Overlays, ParamValue,
    Params, RUN_CHUNK_BYTES, Records, RunOptions, Spec, compile, core_problems,
};

// cargo runs tests from the crate, so a relative path is taken from the repository root as vitest does.
fn corpus() -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::env::var_os("MICROGRAPH_CORPUS").map_or_else(|| root.join("corpus"), |dir| root.join(dir))
}

fn read(path: &str) -> String {
    let at = corpus().join(path);
    fs::read_to_string(&at).unwrap_or_else(|problem| panic!("{}: {problem}", at.display()))
}

fn text(value: &Value) -> &str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("{value} is no string"))
}

fn texts(value: &Value) -> Vec<String> {
    if value.is_null() {
        return Vec::new();
    }
    value
        .as_array()
        .unwrap_or_else(|| panic!("{value} is no list"))
        .iter()
        .map(|item| text(item).to_string())
        .collect()
}

fn unmetered() -> Meter {
    Meter {
        budget: f64::INFINITY,
        time_limit_ms: f64::INFINITY,
        memory_limit: f64::INFINITY,
        asked: Instant::now(),
    }
}

fn unexpected(fail: Fail) -> String {
    format!("the engine failed: {fail:?}")
}

fn rule(fail: Fail) -> Result<&'static str, String> {
    match fail {
        Fail::Query { rule, .. } => Ok(rule.name()),
        other => Err(unexpected(other)),
    }
}

fn host_overlays(name: &str) -> Overlays {
    let hosted: Map<String, Value> =
        serde_json::from_str(&read(&format!("hosts/{name}.json"))).expect("a host file is JSON");
    let mut overlays = Overlays {
        present: true,
        ..Overlays::default()
    };
    for (overlay, held) in hosted {
        let mut values = OverlayValues {
            starts: vec![0],
            paths: Vec::new(),
            texts: Vec::new(),
        };
        for pair in held["values"].as_array().into_iter().flatten() {
            let path = pair[0].as_array().expect("a subject path");
            values.paths.extend(path.iter().map(|at| {
                at.as_i64()
                    .and_then(|at| i32::try_from(at).ok())
                    .expect("a position")
            }));
            values
                .starts
                .push(u32::try_from(values.paths.len()).expect("few positions"));
            values.texts.push(text(&pair[1]).to_string());
        }
        overlays
            .kinds
            .insert(overlay.clone(), text(&held["kind"]).to_string());
        overlays.values.insert(overlay, Arc::new(values));
    }
    overlays
}

fn listed(json: &str) -> Value {
    let mut listing: Value = serde_json::from_str(json).expect("a listing is JSON");
    assert_eq!(listing["ok"], true, "a listing failed: {listing}");
    listing["value"].take()
}

fn corpus_value(mut value: Value, handles: &Handles, engine: &mut Engine) -> Result<Value, String> {
    Ok(match text(&value["sort"]) {
        "nodes" => {
            let nodes = value["nodes"].take();
            if value["complemented"] != true {
                return Ok(json!({ "sort": "nodes", "nodes": nodes }));
            }
            let handle = value["universe"]["handle"].as_u64().expect("a universe");
            let universe = &handles.universes[usize::try_from(handle).expect("a handle")];
            let listing = engine
                .universe_listing(universe, &unmetered(), usize::MAX)
                .map_err(unexpected)?;
            let all = listed(&listing);
            let out: HashSet<u64> = nodes
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .collect();
            let kept: Vec<Value> = all
                .as_array()
                .into_iter()
                .flatten()
                .filter(|node| !node.as_u64().is_some_and(|node| out.contains(&node)))
                .cloned()
                .collect();
            json!({ "sort": "nodes", "nodes": kept })
        }
        "subjects" => {
            let set = &value["set"];
            let handle = set["handle"].as_u64().expect("a subject set");
            let found = &handles.sets[usize::try_from(handle).expect("a handle")];
            let listing = engine
                .subject_paths(found, &unmetered(), usize::MAX)
                .map_err(unexpected)?;
            json!({ "sort": "subjects", "kind": set["kind"], "subjects": listed(&listing) })
        }
        _ => value,
    })
}

// Only a list's entries are cut into chunks; a value written whole is one chunk.
fn join(value: &mut Value, part: Value) {
    let Value::Object(part) = part else {
        panic!("a value is an object")
    };
    for (key, more) in part {
        if let (Some(list), Value::Array(more)) = (value[&key].as_array_mut(), more) {
            list.extend(more);
        }
    }
}

#[derive(Default)]
struct Inputs {
    specs: HashMap<String, Arc<Spec>>,
    records: HashMap<(String, String), Arc<Records>>,
    hosts: HashMap<String, Overlays>,
}

impl Inputs {
    fn spec(&mut self, name: &str) -> Arc<Spec> {
        self.specs
            .entry(name.to_string())
            .or_insert_with(|| {
                Arc::new(Spec::compile(&read(&format!("specs/{name}.json"))).expect("a spec"))
            })
            .clone()
    }

    fn records(&mut self, spec: &Arc<Spec>, spec_name: &str, document: &str) -> Arc<Records> {
        self.records
            .entry((spec_name.to_string(), document.to_string()))
            .or_insert_with(|| {
                let text = read(&format!("documents/{document}.json"));
                Arc::new(Records::parse(spec, text.as_bytes()).expect("a document"))
            })
            .clone()
    }

    fn host(&mut self, name: Option<&str>) -> Overlays {
        name.map_or_else(Overlays::default, |name| {
            self.hosts
                .entry(name.to_string())
                .or_insert_with(|| host_overlays(name))
                .clone()
        })
    }
}

fn answer(case: &Value, inputs: &mut Inputs) -> Result<Value, String> {
    let spec_name = text(&case["spec"]);
    let spec = inputs.spec(spec_name);
    let records = inputs.records(&spec, spec_name, text(&case["document"]));
    let host = &case["host"];
    let overlays = inputs.host(host["overlays"].as_str());
    let registered = |name: &str| overlays.kinds.contains_key(name);
    let registry: Option<&dyn Fn(&str) -> bool> = overlays.present.then_some(&registered);
    let marks = match HostMarks::new(texts(&host["unresolvedOverlays"]), registry) {
        Ok(marks) => marks,
        Err(fail) => return Ok(json!({ "refusedAtBuild": rule(fail)? })),
    };
    let mut engine = Engine::new(spec.clone(), records, marks).map_err(unexpected)?;
    let node = Node::parse(&case["query"].to_string()).expect("a query");
    let options = &case["options"];
    let limits: Limits = if options["limits"].is_null() {
        LIMITS
    } else {
        serde_json::from_value(options["limits"].clone()).expect("limits")
    };
    let kind_of = |name: &str| overlays.kind_of(name).map(str::to_string);
    let plan = match compile(&spec, &node, &kind_of, limits) {
        Ok(plan) => plan,
        Err(fail) => return Ok(json!({ "refused": rule(fail)? })),
    };
    let params: Params = case["params"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, given)| {
            let value = match given {
                Value::String(one) => ParamValue::One(one.clone()),
                _ => ParamValue::Many(texts(given)),
            };
            (name.clone(), value)
        })
        .collect();
    let run = RunOptions {
        params,
        limits,
        meter: Meter {
            budget: options["budget"].as_f64().unwrap_or(f64::INFINITY),
            ..unmetered()
        },
    };
    let max_bytes = options["maxChunkBytes"]
        .as_u64()
        .map_or(RUN_CHUNK_BYTES, |bytes| {
            usize::try_from(bytes).expect("a chunk size")
        });
    let mut cursor = engine
        .start(&node, &plan, &run, overlays)
        .map_err(unexpected)?;
    let (mut joined, mut handles) = (None, Handles::default());
    let mut end = loop {
        let chunk = cursor
            .next(&mut engine, max_bytes, usize::MAX)
            .map_err(unexpected)?;
        let mut written: Value = serde_json::from_str(&chunk.json).expect("a chunk is JSON");
        if chunk.end {
            break written;
        }
        let part = written["value"].take();
        match &mut joined {
            None => (joined, handles) = (Some(part), chunk.handles),
            Some(value) => join(value, part),
        }
    };
    let problems = end["problems"].take();
    if end["status"] == "ok" {
        let value = corpus_value(joined.expect("an items chunk"), &handles, &mut engine)?;
        return Ok(json!({ "ok": true, "value": value, "problems": problems }));
    }
    let error = &end["error"];
    let mut failed = Map::new();
    failed.insert("kind".into(), error["kind"].clone());
    if let Some(rule) = error.get("rule") {
        failed.insert("rule".into(), rule.clone());
    }
    Ok(json!({ "ok": false, "error": failed, "problems": problems }))
}

#[test]
fn query_corpus() {
    let mut files: Vec<PathBuf> = fs::read_dir(corpus().join("queries"))
        .expect("the corpus has queries")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
        })
        .collect();
    files.sort();
    let mut failed = Vec::new();
    let mut run = 0;
    let mut inputs = Inputs::default();
    for file in files {
        let lines = fs::read_to_string(&file).expect("a query file");
        for line in lines.lines().filter(|line| !line.is_empty()) {
            let case: Value = serde_json::from_str(line).expect("a case is JSON");
            let expected = &case["expected"];
            run += 1;
            let mut found = match answer(&case, &mut inputs) {
                Ok(found) => found,
                Err(problem) => {
                    failed.push(format!("{}\n  {problem}", text(&case["name"])));
                    continue;
                }
            };
            if expected.get("ok").is_some() && expected.get("problems").is_none() {
                found.as_object_mut().map(|found| found.remove("problems"));
            }
            if &found != expected {
                failed.push(format!(
                    "{}\n  expected {expected}\n  found    {found}",
                    text(&case["name"])
                ));
            }
        }
    }
    assert!(run > 0, "the corpus has no query cases");
    assert!(
        failed.is_empty(),
        "{} of {run} cases differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

// Overlays are the host's, so their rules are left to the host's validator.
#[derive(serde::Deserialize)]
struct RawCase<'a> {
    #[serde(borrow)]
    document: &'a serde_json::value::RawValue,
}

#[test]
fn validate_corpus_core_rules() {
    let spec = Spec::compile(&read("specs/micro-sbom.json")).expect("a spec");
    let mut failed = Vec::new();
    let mut run = 0;
    for line in read("format/validate.jsonl")
        .lines()
        .filter(|line| !line.is_empty())
    {
        let case: Value = serde_json::from_str(line).expect("a case is JSON");
        run += 1;
        // A Value sorts members, and a micrograph's block order is a rule (W11).
        let raw: RawCase = serde_json::from_str(line).expect("a case is JSON");
        let document = raw.document.get().as_bytes().to_vec();
        let problems = core_problems(&spec, &document).expect("a document of JSON");
        let found: BTreeSet<&str> = problems
            .iter()
            .map(|problem| problem.rule.as_str())
            .collect();
        let expected: BTreeSet<String> = texts(&case["expected"])
            .into_iter()
            .filter(|rule| !rule.starts_with('O'))
            .collect();
        if found.iter().ne(expected.iter()) {
            failed.push(format!(
                "{}\n  expected {expected:?}\n  found    {found:?}",
                text(&case["name"])
            ));
        }
    }
    assert!(run > 0, "the corpus has no validation cases");
    assert!(
        failed.is_empty(),
        "{} of {run} cases differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

#[test]
fn text_corpus() {
    let spec = Spec::compile(&read("specs/micro-sbom.json")).expect("a spec");
    let mut failed = Vec::new();
    let mut run = 0;
    for line in read("format/text.jsonl")
        .lines()
        .filter(|line| !line.is_empty())
    {
        let case: Value = serde_json::from_str(line).expect("a case is JSON");
        run += 1;
        let json = text(&case["text"]).as_bytes();
        let refused = case["expected"]["refused"].as_str();
        let found = match core_problems(&spec, json) {
            Ok(problems) => json!({ "rules": problems
                .iter()
                .map(|problem| problem.rule.as_str())
                .collect::<BTreeSet<_>>() }),
            Err(Fail::Text(message)) => json!({ "refused": message }),
            Err(other) => json!({ "failed": unexpected(other) }),
        };
        let parsed = match Records::parse(&spec, json) {
            Err(Fail::Text(message)) => Some(message),
            _ => None,
        };
        if found != case["expected"] || parsed.as_deref() != refused {
            failed.push(format!(
                "{}\n  expected {}\n  found    {found}, parsing refused {parsed:?}",
                text(&case["name"]),
                case["expected"]
            ));
        }
    }
    assert!(run > 0, "the corpus has no text cases");
    assert!(
        failed.is_empty(),
        "{} of {run} cases differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}
