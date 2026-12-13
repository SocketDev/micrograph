//! The query and validation cases of the language-neutral corpus (`corpus/`), run natively.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use serde::Deserialize;
use serde::de::{Deserializer as _, Error as _, MapAccess, Visitor};
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};

use micrograph::encode::Handles;
use micrograph::{
    Beneath, Builder, Declaration, DocumentText, Engine, Fail, HeapBytes, Held, HostMarks, LIMITS,
    Limits, LoadOptions, Loaded, MacrographRefused, Meter, Node, Numbering, OverlayTreeMeter,
    Overlays, ParamValue, Params, Pieces, Problem, RUN_CHUNK_BYTES, Records, Refusal, Registry,
    RunOptions, Spec, Store, Unknown, UnknownParts, ValidateOptions, ValueCopies, ValueId,
    ValuesBuilder, compile, core_problems, document_overlays, load_overlays, read_document,
    validate, write_loaded,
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
    let registry = corpus_registry("query");
    for (overlay, held) in hosted {
        let mut values = ValuesBuilder::default();
        for pair in held["values"].as_array().into_iter().flatten() {
            let path: Vec<i32> = pair[0]
                .as_array()
                .expect("a subject path")
                .iter()
                .map(|at| {
                    at.as_i64()
                        .and_then(|at| i32::try_from(at).ok())
                        .expect("a position")
                })
                .collect();
            values.push_text(&path, text(&pair[1]));
        }
        let kind = text(&held["kind"]);
        let Some(Declaration::Overlay { subject, value, .. }) = registry.get(&overlay) else {
            panic!("the query registry declares no overlay {overlay}");
        };
        assert_eq!(subject, kind, "host overlay {overlay} is of {kind}");
        overlays
            .declared
            .insert(overlay.clone(), (subject.clone(), value.clone()));
        overlays.values.insert(overlay, Arc::new(values.done()));
    }
    overlays
}

fn listed(json: &str) -> Value {
    let mut listing: Value = serde_json::from_str(json).expect("a listing is JSON");
    assert_eq!(listing["ok"], true, "a listing failed: {listing}");
    listing["value"].take()
}

fn corpus_value(mut value: Value, handles: &Handles, engine: &Engine) -> Result<Value, String> {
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
    answer_over(case, inputs, spec, records)
}

fn answer_over(
    case: &Value,
    inputs: &mut Inputs,
    spec: Arc<Spec>,
    records: Arc<Records>,
) -> Result<Value, String> {
    let host = &case["host"];
    let overlays = inputs.host(host["overlays"].as_str());
    let registered = |name: &str| overlays.declared.contains_key(name);
    let registry: Option<&dyn Fn(&str) -> bool> = overlays.present.then_some(&registered);
    let marks = match HostMarks::new(texts(&host["unresolvedOverlays"]), registry) {
        Ok(marks) => marks,
        Err(fail) => return Ok(json!({ "refusedAtBuild": rule(fail)? })),
    };
    let engine = Engine::new(spec, records, marks).map_err(unexpected)?;
    answer_on(case, &engine, overlays)
}

fn answer_on(case: &Value, engine: &Engine, overlays: Overlays) -> Result<Value, String> {
    let spec = &engine.spec;
    let options = &case["options"];
    let node = Node::parse(&case["query"].to_string()).expect("a query");
    let limits: Limits = if options["limits"].is_null() {
        LIMITS
    } else {
        serde_json::from_value(options["limits"].clone()).expect("limits")
    };
    let declared = |name: &str| overlays.declared.get(name).cloned();
    let plan = match compile(spec, &node, &declared, limits) {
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
            .next(engine, max_bytes, usize::MAX)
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
        let value = corpus_value(joined.expect("an items chunk"), &handles, engine)?;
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

fn query_cases() -> Vec<Value> {
    let mut files: Vec<PathBuf> = fs::read_dir(corpus().join("queries"))
        .expect("the corpus has queries")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
        })
        .collect();
    files.sort();
    let mut cases = Vec::new();
    for file in files {
        let lines = fs::read_to_string(&file).expect("a query file");
        for line in lines.lines().filter(|line| !line.is_empty()) {
            cases.push(serde_json::from_str(line).expect("a case is JSON"));
        }
    }
    cases
}

fn differs(case: &Value, found: Result<Value, String>) -> Option<String> {
    let expected = &case["expected"];
    let mut found = match found {
        Ok(found) => found,
        Err(problem) => return Some(format!("{}\n  {problem}", text(&case["name"]))),
    };
    if expected.get("ok").is_some() && expected.get("problems").is_none() {
        found.as_object_mut().map(|found| found.remove("problems"));
    }
    (&found != expected).then(|| {
        format!(
            "{}\n  expected {expected}\n  found    {found}",
            text(&case["name"])
        )
    })
}

#[test]
fn query_corpus() {
    let cases = query_cases();
    let run = cases.len();
    let mut inputs = Inputs::default();
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|case| differs(case, answer(case, &mut inputs)))
        .collect();
    assert!(run > 0, "the corpus has no query cases");
    assert!(
        failed.is_empty(),
        "{} of {run} cases differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

// B6 keeps each answer, failures included, independent of what a shared
// engine's cache holds while other threads run other cases on it.
#[test]
fn query_corpus_on_shared_engines_from_threads_at_once() {
    let cases = query_cases();
    let mut inputs = Inputs::default();
    let mut engines: HashMap<String, Arc<Engine>> = HashMap::new();
    let mut shared = Vec::new();
    for case in &cases {
        let host = &case["host"];
        let overlays = inputs.host(host["overlays"].as_str());
        let registered = |name: &str| overlays.declared.contains_key(name);
        let registry: Option<&dyn Fn(&str) -> bool> = overlays.present.then_some(&registered);
        let Ok(marks) = HostMarks::new(texts(&host["unresolvedOverlays"]), registry) else {
            continue;
        };
        let key = format!("{} {} {host}", case["spec"], case["document"]);
        let engine = match engines.get(&key) {
            Some(engine) => engine.clone(),
            None => {
                let spec_name = text(&case["spec"]);
                let spec = inputs.spec(spec_name);
                let records = inputs.records(&spec, spec_name, text(&case["document"]));
                let engine = Arc::new(Engine::new(spec, records, marks).expect("an engine"));
                engines.insert(key, engine.clone());
                engine
            }
        };
        shared.push((case, engine, overlays));
    }
    let threads = 4;
    let failed: Vec<String> = std::thread::scope(|scope| {
        let running: Vec<_> = (0..threads)
            .map(|at| {
                let shared = &shared;
                scope.spawn(move || {
                    let first = at * shared.len() / threads;
                    (0..shared.len())
                        .map(|offset| &shared[(first + offset) % shared.len()])
                        .filter_map(|(case, engine, overlays)| {
                            differs(case, answer_on(case, engine, overlays.clone()))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        running
            .into_iter()
            .flat_map(|running| running.join().expect("a thread"))
            .collect()
    });
    assert!(!shared.is_empty(), "the corpus has no query cases");
    for engine in engines.values() {
        let waits = engine.ledger().waits();
        assert!(waits.deduplicated <= waits.waited);
    }
    assert!(
        failed.is_empty(),
        "{} of {} runs differ:\n{}",
        failed.len(),
        shared.len() * threads,
        failed.join("\n")
    );
}

// A Value sorts members, and a micrograph's block order is a rule (W11).
#[derive(serde::Deserialize)]
struct RawCase<'a> {
    #[serde(borrow)]
    document: &'a serde_json::value::RawValue,
}

fn source(path: &str) -> String {
    let at = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    fs::read_to_string(&at).unwrap_or_else(|problem| panic!("{}: {problem}", at.display()))
}

fn subjects() -> Vec<String> {
    let described: Value =
        serde_json::from_str(&read("specs/micro-sbom.json")).expect("a spec is JSON");
    described["subjects"]
        .as_object()
        .expect("a spec names its subjects")
        .keys()
        .cloned()
        .collect()
}

fn corpus_registry(name: &str) -> Registry {
    let mut sets = vec![source("src/overlay/micro-sbom-overlays.json")];
    if name != "micro-sbom" {
        sets.push(read(&format!("registries/{name}.json")));
    }
    let sets: Vec<&str> = sets.iter().map(String::as_str).collect();
    Registry::compile(&sets, &subjects()).expect("a corpus registry")
}

fn built_ins() -> Registry {
    let sets = [
        source("src/overlay/micro-sbom-overlays.json"),
        source("src/cyclonedx/cyclonedx-overlays.json"),
        source("src/spdx/spdx-overlays.json"),
    ];
    let sets: Vec<&str> = sets.iter().map(String::as_str).collect();
    Registry::compile(&sets, &subjects()).expect("the built-in overlays")
}

fn refusal(refusal: Refusal) -> String {
    match refusal {
        Refusal::Overlay(error) => error.message(),
        Refusal::Budget { budget, limit } => format!("{} {limit}", budget.name()),
        Refusal::Fail(Fail::Record { message, .. }) => message,
        Refusal::Fail(fail) => panic!("loading failed: {fail:?}"),
    }
}

#[test]
fn validate_corpus() {
    let spec = Arc::new(Spec::compile(&read("specs/micro-sbom.json")).expect("a spec"));
    let built_ins = built_ins();
    let mut failed = Vec::new();
    let mut run = 0;
    for line in read("format/validate.jsonl")
        .lines()
        .filter(|line| !line.is_empty())
    {
        let case: Value = serde_json::from_str(line).expect("a case is JSON");
        run += 1;
        let raw: RawCase = serde_json::from_str(line).expect("a case is JSON");
        let registry = corpus_registry(text(&case["registry"]));
        let options = ValidateOptions {
            lockfile_form: case["options"]["lockfileForm"].as_bool().unwrap_or(true),
            item_budget: None,
            tree_budget: f64::INFINITY,
        };
        let problems = validate(
            &spec,
            raw.document.get().as_bytes(),
            &registry,
            built_ins.clone(),
            options,
        )
        .unwrap_or_else(|stopped| panic!("{}: {}", text(&case["name"]), refusal(stopped)));
        let problems = problems.problems;
        let found: BTreeSet<&str> = problems
            .iter()
            .map(|problem| problem.rule.as_str())
            .collect();
        let expected: BTreeSet<String> = texts(&case["expected"]).into_iter().collect();
        if found.iter().ne(expected.iter()) {
            failed.push(format!(
                "{}\n  expected {expected:?}\n  found    {found:?}",
                text(&case["name"])
            ));
            continue;
        }
        let places = match &case["problems"] {
            Value::Null => continue,
            Value::Array(places) => places,
            _ => panic!("{}: problems is no list", text(&case["name"])),
        };
        let detailed = places.iter().any(|place| place.get("detail").is_some());
        let found: Vec<Value> = problems
            .into_iter()
            .map(|problem| placed(problem, detailed))
            .collect();
        if &found != places {
            failed.push(format!(
                "{}\n  expected {places:?}\n  found    {found:?}",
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

fn list_answer(spec: &Spec, document: &str, registry: &Registry, built_ins: &Registry) -> Value {
    match document_overlays(spec, document.as_bytes(), registry, built_ins.clone()) {
        Ok(listed) => serde_json::from_str(&listed.json()).expect("a listing is JSON"),
        Err(stopped) => json!({ "refused": refusal(stopped) }),
    }
}

fn load_answer(
    spec: &Arc<Spec>,
    document: &str,
    registry: &Registry,
    built_ins: &Registry,
) -> Value {
    let records = match Records::parse(spec, document.as_bytes()) {
        Ok(records) => records,
        Err(Fail::Record { message, .. }) => return json!({ "refused": message }),
        Err(fail) => panic!("reading failed: {fail:?}"),
    };
    let loaded = load_overlays(
        spec.clone(),
        document.as_bytes(),
        Arc::new(records),
        registry,
        built_ins.clone(),
        LoadOptions::default(),
    );
    let mut loaded = match loaded {
        Ok(loaded) => loaded,
        Err(stopped) => return json!({ "refused": refusal(stopped) }),
    };
    let valued: Vec<(String, String)> = loaded
        .overlays
        .iter()
        .filter(|overlay| overlay.valued > 0)
        .map(|overlay| (overlay.key.clone(), overlay.kind.clone()))
        .collect();
    let owned: Vec<&str> = valued.iter().map(|(key, ..)| key.as_str()).collect();
    let written = loaded.owners.document_keys(&owned);
    let mut keys: Vec<_> = written.into_iter().zip(valued).collect();
    keys.sort_by(|(x, _), (y, _)| x.encode_utf16().cmp(y.encode_utf16()));
    let mut overlays = Vec::new();
    for (written, (key, kind)) in keys {
        let mut found: Vec<(Vec<i32>, Vec<ValueId>)> = Vec::new();
        loaded
            .each(&key, &mut |path, values| {
                found.push((path.to_vec(), values.to_vec()));
                Ok(())
            })
            .unwrap_or_else(|stopped| panic!("{key}: {}", refusal(stopped)));
        let values: Vec<Value> = found
            .into_iter()
            .map(|(path, values)| {
                let texts: Vec<String> = values
                    .iter()
                    .map(|&value| loaded.values.canonical(value))
                    .collect();
                json!([path, format!("[{}]", texts.join(","))])
            })
            .collect();
        overlays.push(json!({ "key": written, "kind": kind, "values": values }));
    }
    json!({ "overlays": overlays })
}

// A document loaded with its overlays beneath a held set, each loaded overlay paired with a held one.
struct Holding {
    store: Store,
    held: Held,
    loaded: Loaded,
    numbering: Arc<Numbering>,
    pairs: Vec<(usize, usize)>,
}

// A document loaded into a store, with the numbering it was read at, and its overlays.
fn loaded_store(
    spec: &Arc<Spec>,
    document: &str,
    registry: &Registry,
) -> Result<(Store, Arc<Numbering>, Loaded), String> {
    let mut store = Store::new(spec.clone());
    let numbering = store.load(document.as_bytes()).map_err(unexpected)?;
    let records = Records::parse(spec, document.as_bytes()).map_err(unexpected)?;
    let loaded = load_overlays(
        spec.clone(),
        document.as_bytes(),
        Arc::new(records),
        registry,
        built_ins(),
        LoadOptions::default(),
    )
    .map_err(refusal)?;
    Ok((store, numbering, loaded))
}

fn holding(spec: &Arc<Spec>, document: &str, registry: &Registry) -> Result<Holding, String> {
    let (store, numbering, loaded) = loaded_store(spec, document, registry)?;
    let mut held = Held::new(registry, built_ins())?;
    // Its declaration block by members' names, as declared overlays are owned.
    let named = |record: &Value| -> Value {
        let record = record.as_object().expect("a declaration is an object");
        let names = &spec.declarations.keys;
        Value::Object(
            record
                .iter()
                .map(|(key, value)| {
                    let (name, _) = names
                        .iter()
                        .find(|(_, of)| of == key)
                        .expect("a declaration member the spec keys");
                    (name.clone(), value.clone())
                })
                .collect(),
        )
    };
    let document_json: Value = serde_json::from_str(document).expect("a document is JSON");
    let block = match &document_json[&spec.declarations.key] {
        Value::Array(records) => Value::Array(records.iter().map(named).collect()).to_string(),
        _ => "[]".to_string(),
    };
    let keys: Vec<String> = loaded
        .overlays
        .iter()
        .map(|overlay| overlay.key.clone())
        .collect();
    let mut pairs = Vec::new();
    for (at, key) in keys.iter().enumerate() {
        let owner = loaded
            .owners
            .owner(key)
            .expect("a loaded overlay has an owner");
        let overlay = match owner.registered {
            true => held.overlay(key).expect("a registered overlay"),
            false => {
                let declaration = owner
                    .declared
                    .as_ref()
                    .and_then(|declared| loaded.owners.declaration_index(declared));
                held.own(
                    key,
                    &owner.name.clone(),
                    declaration.map(|at| (block.as_str(), at)),
                    &store,
                )
                .map_err(unexpected)?
            }
        };
        pairs.push((overlay, at));
    }
    Ok(Holding {
        store,
        held,
        loaded,
        numbering,
        pairs,
    })
}

// The micrograph a document in §6's order writes again with its loaded overlays.
fn rewritten_answer(
    spec: &Arc<Spec>,
    document: &str,
    registry: &Registry,
) -> Result<String, String> {
    let (mut store, read, mut loaded) = loaded_store(spec, document, registry)?;
    store.refuse_unknown().map_err(|fail| match fail {
        Fail::Record { message, .. } => message,
        other => unexpected(other),
    })?;
    let numbering = store
        .canonical_numbering(store.size())
        .map_err(unexpected)?;
    if !Arc::ptr_eq(&numbering, &read) {
        return Err("the document is not in §6's order".into());
    }
    let blocks = write_loaded(&mut loaded).map_err(refusal)?.blocks(spec);
    Ok(Pieces::new(spec.clone(), numbering, blocks).text(store.records()))
}

// The micrograph a document's loaded overlays write beneath a held set, as a host writes them.
fn held_rewritten_answer(
    spec: &Arc<Spec>,
    document: &str,
    registry: &Registry,
) -> Result<String, String> {
    let Holding {
        mut store,
        mut held,
        mut loaded,
        numbering,
        pairs,
    } = holding(spec, document, registry)?;
    let mut pieces = held
        .write(
            &mut store,
            Some(Beneath {
                loaded: &mut loaded,
                numbering: &numbering,
                overlays: &pairs,
            }),
        )
        .map_err(refusal)?;
    Ok(pieces.text(store.records()))
}

// The macrograph a document's loaded overlays write, held as a host holds them.
fn macrograph_answer(
    spec: &Arc<Spec>,
    document: &str,
    registry: &Registry,
) -> Result<String, String> {
    let Holding {
        mut store,
        mut held,
        mut loaded,
        numbering,
        pairs,
    } = holding(spec, document, registry)?;
    let (mut text, _) = held
        .macrograph(
            &mut store,
            OverlayTreeMeter::new(f64::INFINITY),
            Some(Beneath {
                loaded: &mut loaded,
                numbering: &numbering,
                overlays: &pairs,
            }),
            None,
        )
        .map_err(refusal)?;
    let beneath = text.text(&mut held, Some(&mut loaded)).map_err(refusal)?;
    for &(overlay, at) in &pairs {
        let mut copies = ValueCopies::default();
        loaded
            .each_at(at, &mut |pool, path, values| {
                let nodes: Vec<i32> = path
                    .iter()
                    .map(|&position| {
                        numbering
                            .node(spec, position as usize)
                            .expect("a position the store numbers")
                    })
                    .collect();
                held.adopt(&store, overlay, &nodes, pool, values, &mut copies)
            })
            .map_err(refusal)?;
    }
    let (mut text, _) = held
        .macrograph(&mut store, OverlayTreeMeter::new(f64::INFINITY), None, None)
        .map_err(refusal)?;
    let written = text.text(&mut held, None).map_err(refusal)?;
    assert_eq!(
        beneath, written,
        "loaded values beneath none held write as held ones"
    );
    Ok(written)
}

// Text read a few bytes at a time, as a stream may give it.
struct Trickle<'t>(&'t [u8]);

impl std::io::Read for Trickle<'_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let read = into.len().min(self.0.len()).min(7);
        into[..read].copy_from_slice(&self.0[..read]);
        self.0 = &self.0[read..];
        Ok(read)
    }
}

// A JSON text with every object's members in reverse order, as a writer free to order them may give them.
fn reversed(text: &str) -> String {
    enum Ordered {
        Scalar(Box<RawValue>),
        List(Vec<Ordered>),
        Object(Vec<(String, Ordered)>),
    }

    impl<'de> Deserialize<'de> for Ordered {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            let raw = Box::<RawValue>::deserialize(deserializer)?;
            let ordered = match raw.get().as_bytes().first() {
                Some(b'[') => {
                    Ordered::List(serde_json::from_str(raw.get()).map_err(D::Error::custom)?)
                }
                Some(b'{') => {
                    struct Members;
                    impl<'de> Visitor<'de> for Members {
                        type Value = Vec<(String, Ordered)>;

                        fn expecting(
                            &self,
                            formatter: &mut std::fmt::Formatter,
                        ) -> std::fmt::Result {
                            formatter.write_str("an object")
                        }

                        fn visit_map<A: MapAccess<'de>>(
                            self,
                            mut object: A,
                        ) -> Result<Self::Value, A::Error> {
                            let mut members = Vec::new();
                            while let Some(member) = object.next_entry()? {
                                members.push(member);
                            }
                            Ok(members)
                        }
                    }
                    let mut members = serde_json::Deserializer::from_str(raw.get())
                        .deserialize_map(Members)
                        .map_err(D::Error::custom)?;
                    members.reverse();
                    Ordered::Object(members)
                }
                _ => Ordered::Scalar(raw),
            };
            Ok(ordered)
        }
    }

    fn write(ordered: &Ordered, out: &mut String) {
        match ordered {
            Ordered::Scalar(raw) => out.push_str(raw.get()),
            Ordered::List(elements) => {
                out.push('[');
                for (at, element) in elements.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    write(element, out);
                }
                out.push(']');
            }
            Ordered::Object(members) => {
                out.push('{');
                for (at, (name, member)) in members.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    out.push_str(&serde_json::to_string(name).expect("a name"));
                    out.push(':');
                    write(member, out);
                }
                out.push('}');
            }
        }
    }

    let mut out = String::new();
    write(&serde_json::from_str(text).expect("JSON"), &mut out);
    out
}

// The micrograph a macrograph's graph and values write, read as a host reads it.
fn imported_answer(
    spec: &Arc<Spec>,
    macrograph: &str,
    registry: &Registry,
    drop_unknown: bool,
) -> Result<String, String> {
    let mut store = Store::new(spec.clone());
    let mut held = Held::new(registry, built_ins())?;
    let refused = |refused: MacrographRefused| match refused {
        MacrographRefused::Macrograph { rule, message } => format!("{rule}: {message}"),
        MacrographRefused::Read(read) => refusal(read),
    };
    let read = read_document(
        Trickle(macrograph.as_bytes()),
        false,
        &mut store,
        &mut held,
        drop_unknown,
        f64::INFINITY,
        &mut 0.0,
    );
    match read.map_err(refused)? {
        DocumentText::Macrograph(imported) => Ok(imported.document),
        DocumentText::Micrograph(_) => Err("a micrograph".into()),
    }
}

#[test]
fn overlay_corpus() {
    let spec = Arc::new(Spec::compile(&read("specs/micro-sbom.json")).expect("a spec"));
    let built_ins = built_ins();
    let documents: HashMap<String, String> = read("format/validate.jsonl")
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let case: Value = serde_json::from_str(line).expect("a case is JSON");
            let raw: RawCase = serde_json::from_str(line).expect("a case is JSON");
            (
                text(&case["name"]).to_string(),
                raw.document.get().to_string(),
            )
        })
        .collect();
    let mut failed = Vec::new();
    let mut run = 0;
    for line in read("format/overlays.jsonl")
        .lines()
        .filter(|line| !line.is_empty())
    {
        let case: Value = serde_json::from_str(line).expect("a case is JSON");
        run += 1;
        let document = match case["micrograph"].as_str() {
            Some(name) => read(&format!("format/micrographs/{name}.json")),
            None => documents[text(&case["validate"])].clone(),
        };
        let registry = corpus_registry(text(&case["registry"]));
        let found = load_answer(&spec, &document, &registry, &built_ins);
        if found != case["expected"] {
            failed.push(format!(
                "{}\n  expected {}\n  found    {found}",
                text(&case["name"]),
                case["expected"]
            ));
        }
        let expected = match (case["rewritten"].as_str(), case["rewriteRefused"].as_str()) {
            (Some(rewritten), _) => Some(Ok(rewritten)),
            (None, Some(refused)) => Some(Err(refused)),
            (None, None) => None,
        };
        if let Some(rewritten) = expected {
            let found = rewritten_answer(&spec, &document, &registry);
            if found.as_deref().map_err(String::as_str) != rewritten {
                failed.push(format!(
                    "{} rewritten\n  expected {rewritten:?}\n  found    {found:?}",
                    text(&case["name"])
                ));
            }
        }
        let listed = list_answer(&spec, &document, &registry, &built_ins);
        if listed != case["listed"] {
            failed.push(format!(
                "{} listed\n  expected {}\n  found    {listed}",
                text(&case["name"]),
                case["listed"]
            ));
        }
    }
    assert!(run > 0, "the corpus has no overlay cases");
    assert!(
        failed.is_empty(),
        "{} of {run} cases differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

fn unknown_parts(parts: &UnknownParts) -> Value {
    Value::Array(
        parts
            .parts()
            .iter()
            .map(|part| match part {
                Unknown::Block(key) => json!({ "part": "block", "key": key }),
                Unknown::Member { block, key } => {
                    json!({ "part": "member", "block": block, "key": key })
                }
                Unknown::Overlay(name) => json!({ "part": "overlay", "name": name }),
                Unknown::Declaration { at, name } => {
                    json!({ "part": "declaration", "at": at, "name": name })
                }
            })
            .collect(),
    )
}

// What a reader of the current spec makes of a document of a later grammar (§9).
fn extension_answer(
    spec: &Arc<Spec>,
    document: &str,
    registry: &Registry,
    built_ins: &Registry,
) -> Value {
    let validation = validate(
        spec,
        document.as_bytes(),
        registry,
        built_ins.clone(),
        ValidateOptions {
            lockfile_form: true,
            item_budget: None,
            tree_budget: f64::INFINITY,
        },
    )
    .unwrap_or_else(|stopped| panic!("{}", refusal(stopped)));
    let all = |problems: Vec<Problem>| -> Vec<Value> {
        problems
            .into_iter()
            .map(|problem| placed(problem, true))
            .collect()
    };
    let rewrite = match rewritten_answer(spec, document, registry) {
        Ok(text) => json!({ "text": text }),
        Err(refused) => json!({ "refused": refused }),
    };
    let mut store = Store::new(spec.clone());
    let dropped = match store
        .add_document(document.as_bytes(), true)
        .and_then(|dropped| Ok((dropped, store.document()?)))
    {
        Ok((dropped, text)) => json!({ "dropped": unknown_parts(&dropped), "text": text }),
        Err(Fail::Record { message, .. }) => json!({ "refused": message }),
        Err(other) => panic!("{}", unexpected(other)),
    };
    json!({
        "validation": {
            "problems": all(validation.problems),
            "unknown": unknown_parts(&validation.unknown),
            "unchecked": all(validation.unchecked),
        },
        "loaded": load_answer(spec, document, registry, built_ins),
        "rewrite": rewrite,
        "dropped": dropped,
    })
}

#[derive(serde::Deserialize)]
struct ExtensionCase<'a> {
    #[serde(borrow)]
    document: &'a serde_json::value::RawValue,
    #[serde(borrow)]
    base: Option<&'a serde_json::value::RawValue>,
}

#[test]
fn extension_corpus() {
    let mut inputs = Inputs::default();
    let spec = inputs.spec("micro-sbom");
    let built_ins = built_ins();
    let mut failed = Vec::new();
    let mut run = 0;
    for line in read("format/extension.jsonl")
        .lines()
        .filter(|line| !line.is_empty())
    {
        let case: Value = serde_json::from_str(line).expect("a case is JSON");
        let raw: ExtensionCase = serde_json::from_str(line).expect("a case is JSON");
        run += 1;
        let name = text(&case["name"]);
        let registry = corpus_registry(text(&case["registry"]));
        let found = extension_answer(&spec, raw.document.get(), &registry, &built_ins);
        if found != case["expected"] {
            failed.push(format!(
                "{name}\n  expected {}\n  found    {found}",
                case["expected"]
            ));
        }
        if let Some(base) = raw.base {
            let read = extension_answer(&spec, base.get(), &registry, &built_ins);
            for path in ["/validation/problems", "/loaded", "/dropped/text"] {
                if read.pointer(path) != found.pointer(path) {
                    failed.push(format!("{name}: its base reads otherwise at {path}"));
                }
            }
        }
        if let Some(newer) = case["newer"].as_str() {
            let problems = core_problems(&inputs.spec(newer), raw.document.get().as_bytes());
            if !matches!(problems.as_deref(), Ok([])) {
                failed.push(format!("{name}: {newer} reads {problems:?}"));
            }
        }
    }
    assert!(run > 0, "the corpus has no extension cases");
    assert!(
        failed.is_empty(),
        "{} of {run} cases differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

fn placed(problem: Problem, detailed: bool) -> Value {
    let mut placed = Map::new();
    placed.insert("rule".into(), json!(problem.rule));
    if let Some(block) = problem.block {
        placed.insert("block".into(), json!(block));
    }
    if let Some(at) = problem.at {
        placed.insert("at".into(), json!(at));
    }
    if detailed {
        placed.insert("detail".into(), json!(problem.detail));
    }
    Value::Object(placed)
}

#[derive(serde::Deserialize)]
struct CoreCase<'a> {
    name: String,
    spec: String,
    #[serde(borrow)]
    document: &'a serde_json::value::RawValue,
    expected: Value,
}

#[test]
fn core_corpus() {
    let mut inputs = Inputs::default();
    let mut failed = Vec::new();
    let mut run = 0;
    for line in read("format/core.jsonl")
        .lines()
        .filter(|line| !line.is_empty())
    {
        let case: CoreCase = serde_json::from_str(line).expect("a case is JSON");
        run += 1;
        let spec = inputs.spec(&case.spec);
        let found = match core_problems(&spec, case.document.get().as_bytes()) {
            Ok(problems) => Value::Array(
                problems
                    .into_iter()
                    .map(|problem| placed(problem, true))
                    .collect(),
            ),
            Err(fail) => json!({ "failed": unexpected(fail) }),
        };
        if found != case.expected {
            failed.push(format!(
                "{}\n  expected {}\n  found    {found}",
                case.name, case.expected
            ));
        }
    }
    assert!(run > 0, "the corpus has no core cases");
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
    let registry = corpus_registry("micro-sbom");
    let built_ins = built_ins();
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
        let listed = match document_overlays(&spec, json, &registry, built_ins.clone()) {
            Err(Refusal::Fail(Fail::Text(message))) => Some(message),
            _ => None,
        };
        if found != case["expected"] || parsed.as_deref() != refused || listed.as_deref() != refused
        {
            failed.push(format!(
                "{}\n  expected {}\n  found    {found}, parsing refused {parsed:?}, listing refused {listed:?}",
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

#[derive(serde::Deserialize)]
struct StoreSteps {
    load: Option<String>,
    #[serde(default)]
    documents: Vec<String>,
    #[serde(default)]
    batches: Vec<Vec<Map<String, Value>>>,
}

#[derive(serde::Deserialize)]
struct StoreCase {
    name: String,
    spec: String,
    stores: Vec<StoreSteps>,
    expected: Value,
}

// A batch as `Store::commit` takes it; a target in the batch is its ref, one
// of an earlier batch the node that input gave.
fn store_inputs(
    spec: &Spec,
    inputs: &[Map<String, Value>],
    first: usize,
    nodes: &[i32],
) -> (Vec<i32>, Vec<u16>) {
    let (mut wire, mut units) = (Vec::new(), Vec::new());
    for input in inputs {
        let name = text(&input[&spec.input_type_member]);
        let kind = &spec.kinds[spec.kind_named(name).expect("a kind")];
        wire.push(kind.index as i32);
        for field in &kind.strings {
            match input.get(&field.name).and_then(Value::as_str) {
                Some(value) => {
                    let encoded: Vec<u16> = value.encode_utf16().collect();
                    wire.push(encoded.len() as i32);
                    units.extend(encoded);
                }
                None => wire.push(Builder::ABSENT),
            }
        }
        for member in &kind.input_members {
            let targets: Vec<usize> = match input.get(member) {
                None | Some(Value::Null) => {
                    wire.push(Builder::ABSENT);
                    continue;
                }
                Some(Value::Bool(true)) => {
                    wire.push(Builder::TRUE);
                    continue;
                }
                Some(Value::Array(entries)) => entries
                    .iter()
                    .map(|entry| entry.as_u64().expect("an input") as usize)
                    .collect(),
                Some(value) => match value.as_u64() {
                    Some(target) => vec![target as usize],
                    None => {
                        wire.push(Builder::OTHER);
                        continue;
                    }
                },
            };
            wire.push(targets.len() as i32);
            wire.extend(targets.into_iter().map(|at| {
                if at >= first {
                    !((at - first) as i32)
                } else {
                    nodes[at]
                }
            }));
        }
    }
    (wire, units)
}

fn made(spec: &Arc<Spec>, steps: &StoreSteps) -> Result<Store, Fail> {
    let mut store = Store::new(spec.clone());
    if let Some(load) = &steps.load {
        store.load(load.as_bytes())?;
    }
    for document in &steps.documents {
        store.add_document(document.as_bytes(), false)?;
    }
    let mut nodes = Vec::new();
    for inputs in &steps.batches {
        let (wire, units) = store_inputs(spec, inputs, nodes.len(), &nodes);
        nodes.extend(store.commit(&wire, &units)?);
    }
    Ok(store)
}

fn store_answer(spec: &Arc<Spec>, stores: &[StoreSteps]) -> Value {
    let written = || -> Result<String, Fail> {
        let mut built = stores
            .iter()
            .map(|steps| made(spec, steps))
            .collect::<Result<Vec<_>, _>>()?;
        let mut store = if built.len() > 1 {
            let mut composed = Store::new(spec.clone());
            for part in &built {
                composed.add_store(&part.reached(part.size(), false)?)?;
            }
            composed
        } else {
            built.pop().expect("a case makes a store")
        };
        store.document()
    };
    match written() {
        Ok(text) => json!({ "text": text }),
        Err(Fail::Record { rule, message }) => {
            json!({ "refused": { "kind": "record", "rule": rule, "message": message } })
        }
        Err(Fail::Text(message)) => json!({ "refused": { "kind": "text", "message": message } }),
        Err(Fail::Error(message)) => json!({ "refused": { "kind": "error", "message": message } }),
        Err(other) => json!({ "failed": unexpected(other) }),
    }
}

#[test]
fn store_corpus() {
    let mut specs: HashMap<String, Arc<Spec>> = HashMap::new();
    let mut failed = Vec::new();
    let mut run = 0;
    for line in read("format/store.jsonl")
        .lines()
        .filter(|line| !line.is_empty())
    {
        let case: StoreCase = serde_json::from_str(line).expect("a case is JSON");
        run += 1;
        let spec = specs.entry(case.spec.clone()).or_insert_with(|| {
            let source = read(&format!("specs/{}.json", case.spec));
            Arc::new(Spec::compile(&source).expect("a spec"))
        });
        let found = store_answer(spec, &case.stores);
        if let Some(text) = found["text"].as_str() {
            match core_problems(spec, text) {
                Ok(mut problems) => {
                    // The store leaves the reachedWithin rule to its host (§4, W3b).
                    problems.retain(|problem| {
                        spec.reached_within
                            .as_ref()
                            .is_none_or(|within| within.rule != problem.rule)
                    });
                    if !problems.is_empty() {
                        failed.push(format!("{} writes {problems:?}", case.name));
                    }
                }
                Err(fail) => failed.push(format!("{} writes no document: {fail:?}", case.name)),
            }
        }
        if found != case.expected {
            failed.push(format!(
                "{}\n  expected {}\n  found    {found}",
                case.name, case.expected
            ));
        }
    }
    assert!(run > 0, "the corpus has no store cases");
    assert!(
        failed.is_empty(),
        "{} of {run} cases differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

// Rows equal as a reader sees them, string ids included.
fn same_records(spec: &Spec, found: &Records, expected: &Records) -> Result<(), String> {
    if found.size != expected.size || found.heap_bytes() != expected.heap_bytes() {
        return Err(format!(
            "{} rows in {} bytes, not {} in {}",
            found.size,
            found.heap_bytes(),
            expected.size,
            expected.heap_bytes()
        ));
    }
    let row = |records: &Records, node: i32| {
        let kind = records.kind_of(node);
        let form = records.form_of(node);
        let strings: Vec<_> = records
            .strings_of(node)
            .iter()
            .map(|string| {
                string.map(|symbol| (symbol.first_seen(), records.resolve(symbol).to_string()))
            })
            .collect();
        let slots = form.map_or(0, |form| spec.slots(kind as usize, form).len());
        let lists: Vec<Vec<i32>> = (0..slots)
            .map(|slot| records.list(node, slot).to_vec())
            .collect();
        (kind, form, strings, lists)
    };
    for node in 0..found.size as i32 {
        let (found, expected) = (row(found, node), row(expected, node));
        if found != expected {
            return Err(format!("row {node} is {found:?}, not {expected:?}"));
        }
    }
    Ok(())
}

type NumberedAndWritten = (Arc<Records>, Arc<Records>);

// What a store numbers as it writes, and what the engine reads from the document it writes.
fn numbered_and_written(store: &mut Store) -> Result<NumberedAndWritten, Fail> {
    let prefix = store.prefix(store.size())?;
    let numbering = prefix.canonical_numbering()?;
    let numbered = prefix.numbered_records(&numbering)?;
    let document = store.document()?;
    let written = Records::parse(store.spec(), document.as_bytes())?;
    Ok((numbered, Arc::new(written)))
}

#[test]
fn query_corpus_from_store() {
    let mut inputs = Inputs::default();
    let mut stores: HashMap<(String, String), [NumberedAndWritten; 2]> = HashMap::new();
    let (mut failed, mut run) = (Vec::new(), 0);
    for entry in fs::read_dir(corpus().join("queries")).expect("the corpus has queries") {
        let path = entry.expect("an entry").path();
        if path
            .extension()
            .is_none_or(|extension| extension != "jsonl")
        {
            continue;
        }
        let lines = fs::read_to_string(&path).expect("a query file");
        for line in lines.lines().filter(|line| !line.is_empty()) {
            let case: Value = serde_json::from_str(line).expect("a case is JSON");
            let name = text(&case["name"]);
            let spec_name = text(&case["spec"]);
            let spec = inputs.spec(spec_name);
            let document = text(&case["document"]);
            let stores = stores
                .entry((spec_name.to_string(), document.to_string()))
                .or_insert_with(|| {
                    let text = read(&format!("documents/{document}.json"));
                    let mut loaded = Store::new(spec.clone());
                    loaded
                        .load(text.as_bytes())
                        .expect("a corpus document loads");
                    let mut added = Store::new(spec.clone());
                    added
                        .add_document(text.as_bytes(), false)
                        .expect("a loaded document adds");
                    let prefix = loaded.prefix(loaded.size()).expect("a prefix");
                    let numbering = prefix.numbering().expect("a numbering");
                    let as_loaded = (
                        prefix.numbered_records(&numbering).expect("records"),
                        inputs.records(&spec, spec_name, document),
                    );
                    let stores = [
                        as_loaded,
                        numbered_and_written(&mut added).expect("a store writes"),
                    ];
                    for (numbered, written) in &stores {
                        same_records(&spec, numbered, written).expect("numbered as written");
                    }
                    stores
                })
                .clone();
            run += 1;
            for (numbered, written) in stores {
                let from_text = answer_over(&case, &mut inputs, spec.clone(), written);
                let from_store = answer_over(&case, &mut inputs, spec.clone(), numbered);
                if from_store != from_text {
                    failed.push(format!(
                        "{name}\n  store {from_store:?}\n  text  {from_text:?}"
                    ));
                }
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

#[test]
fn store_corpus_numbers_as_written() {
    let mut specs: HashMap<String, Arc<Spec>> = HashMap::new();
    let (mut failed, mut run) = (Vec::new(), 0);
    for line in read("format/store.jsonl")
        .lines()
        .filter(|line| !line.is_empty())
    {
        let case: StoreCase = serde_json::from_str(line).expect("a case is JSON");
        let spec = specs.entry(case.spec.clone()).or_insert_with(|| {
            Arc::new(Spec::compile(&read(&format!("specs/{}.json", case.spec))).expect("a spec"))
        });
        let [steps] = case.stores.as_slice() else {
            continue;
        };
        let Ok(mut store) = made(spec, steps) else {
            continue;
        };
        if store.document().is_err() {
            continue;
        }
        run += 1;
        let checked = numbered_and_written(&mut store)
            .map_err(unexpected)
            .and_then(|(numbered, written)| same_records(spec, &numbered, &written));
        if let Err(problem) = checked {
            failed.push(format!("{}\n  {problem}", case.name));
        }
    }
    assert!(run > 0, "the corpus has no store cases");
    assert!(
        failed.is_empty(),
        "{} of {run} cases differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

// A corpus micrograph, one record per line, as its writer gives it on one.
fn compact(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .map(|line| match line.starts_with('"') {
            true => line.replacen("\": ", "\":", 1),
            false => line.to_string(),
        })
        .collect()
}

#[test]
fn roundtrip_corpus() {
    let spec = Arc::new(Spec::compile(&read("specs/micro-sbom.json")).expect("a spec"));
    let mut failed = Vec::new();
    let mut run = 0;
    for line in read("format/roundtrip.jsonl")
        .lines()
        .filter(|line| !line.is_empty())
    {
        let case: Value = serde_json::from_str(line).expect("a case is JSON");
        run += 1;
        let micrograph_of = |field: &str| {
            compact(&read(&format!(
                "format/micrographs/{}.json",
                text(&case[field])
            )))
        };
        let micrograph = micrograph_of("micrograph");
        let canonical = micrograph_of("macrograph");
        let registry = corpus_registry(text(&case["registry"]));
        match held_rewritten_answer(&spec, &micrograph, &registry) {
            Ok(document) if document == canonical => {}
            Ok(document) => failed.push(format!(
                "{}\n  expected {canonical}\n  found    {document}",
                text(&case["name"])
            )),
            Err(stopped) => failed.push(format!("{}: {stopped}", text(&case["name"]))),
        }
        let macrograph = read(&format!(
            "format/macrographs/{}.json",
            text(&case["macrograph"])
        ));
        match macrograph_answer(&spec, &micrograph, &registry) {
            Ok(written) if written == macrograph => {}
            Ok(written) => failed.push(format!(
                "{}\n  expected {macrograph}\n  found    {written}",
                text(&case["name"])
            )),
            Err(stopped) => failed.push(format!("{}: {stopped}", text(&case["name"]))),
        }
        for (given, how) in [
            (macrograph.clone(), ""),
            (reversed(&macrograph), " reversed"),
        ] {
            for drop_unknown in [false, true] {
                match imported_answer(&spec, &given, &registry, drop_unknown) {
                    Ok(document) if document == canonical => {}
                    Ok(document) => failed.push(format!(
                        "{} imported{how}\n  expected {canonical}\n  found    {document}",
                        text(&case["name"])
                    )),
                    Err(stopped) => {
                        failed.push(format!("{} imported{how}: {stopped}", text(&case["name"])))
                    }
                }
            }
        }
    }
    assert!(run > 0, "the corpus has no round trips");
    assert!(
        failed.is_empty(),
        "{} of {run} cases differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

#[test]
fn write_corpus() {
    let spec = Arc::new(Spec::compile(&read("specs/micro-sbom.json")).expect("a spec"));
    let mut failed = Vec::new();
    let mut run = 0;
    for line in read("format/write.jsonl")
        .lines()
        .filter(|line| !line.is_empty())
    {
        let case: Value = serde_json::from_str(line).expect("a case is JSON");
        run += 1;
        let input = &case["input"];
        let written = || -> Result<String, String> {
            // Its nodes name their kind by `type`.
            let inputs: Vec<Map<String, Value>> = input["nodes"]
                .as_array()
                .expect("nodes are a list")
                .iter()
                .map(|node| {
                    let mut node = node.as_object().expect("a node is an object").clone();
                    let kind = node.remove("type").expect("a node names its kind");
                    node.insert(spec.input_type_member.clone(), kind);
                    node
                })
                .collect();
            let registry = corpus_registry(text(&case["registry"]));
            let mut held = Held::new(&registry, built_ins())?;
            let mut store = Store::new(spec.clone());
            let mut nodes = Vec::new();
            let mut opened = None;
            if let Some(document) = input["document"].as_str() {
                let numbering = store.load(document.as_bytes()).map_err(unexpected)?;
                let records = Records::parse(&spec, document.as_bytes()).map_err(unexpected)?;
                let loaded = load_overlays(
                    spec.clone(),
                    document.as_bytes(),
                    Arc::new(records),
                    &registry,
                    built_ins(),
                    LoadOptions::default(),
                )
                .map_err(refusal)?;
                nodes.extend(numbering.order(&spec));
                let pairs: Vec<(usize, usize)> = (loaded.overlays.iter().enumerate())
                    .map(|(at, overlay)| (held.overlay(&overlay.key).expect("an overlay"), at))
                    .collect();
                opened = Some((numbering, loaded, pairs));
            }
            let read = nodes.len();
            let (wire, units) = store_inputs(&spec, &inputs, nodes.len(), &nodes);
            nodes.extend(store.commit(&wire, &units).map_err(unexpected)?);
            for value in input["values"].as_array().expect("values are a list") {
                let positions: Vec<i32> = value["subject"]
                    .as_array()
                    .expect("a subject is a list")
                    .iter()
                    .map(|at| at.as_u64().expect("an input") as i32)
                    .collect();
                let path: Vec<i32> = positions.iter().map(|&at| nodes[at as usize]).collect();
                let overlay = held.overlay(text(&value["overlay"])).expect("an overlay");
                // A host holds a subject's loaded values before it sets one.
                if let Some((_, loaded, pairs)) = &mut opened
                    && positions.iter().all(|&at| (at as usize) < read)
                    && let Some(&(_, at)) = pairs.iter().find(|&&(held, _)| held == overlay)
                    && let Some(values) = loaded.values(at, &positions).map_err(refusal)?
                {
                    held.pull(
                        &store,
                        overlay,
                        &path,
                        &loaded.values,
                        &values,
                        &mut ValueCopies::default(),
                    )
                    .map_err(refusal)?;
                }
                held.set_at(&store, overlay, &path, &value["value"].to_string())
                    .map_err(refusal)?;
            }
            let beneath = opened.as_mut().map(|(numbering, loaded, pairs)| Beneath {
                loaded,
                numbering,
                overlays: pairs,
            });
            let mut pieces = held.write(&mut store, beneath).map_err(refusal)?;
            Ok(pieces.text(store.records()))
        };
        match written() {
            Ok(document) if document == text(&case["expected"]) => {}
            Ok(document) => failed.push(format!(
                "{}\n  expected {}\n  found    {document}",
                text(&case["name"]),
                text(&case["expected"])
            )),
            Err(stopped) => failed.push(format!("{}: {stopped}", text(&case["name"]))),
        }
    }
    assert!(run > 0, "the corpus has no write cases");
    assert!(
        failed.is_empty(),
        "{} of {run} cases differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

#[test]
fn refuses_a_macrograph_that_is_no_json_as_text() {
    assert!(matches!(
        read_document(
            Trickle(br#"{"encoding":"macrograph","#),
            false,
            &mut Store::new(Arc::new(
                Spec::compile(&read("specs/micro-sbom.json")).expect("a spec")
            )),
            &mut Held::new(&Registry::default(), built_ins()).expect("held"),
            false,
            f64::INFINITY,
            &mut 0.0,
        ),
        Err(MacrographRefused::Read(Refusal::Fail(Fail::Text(message))))
            if message.starts_with("Document text: is no JSON")
    ));
}
