use std::sync::Arc;

use serde_json::{Value as Json, json};

use crate::facts::predicates::{INCOMPLETE, UNRESOLVED};
use crate::facts::{BNode, Builder, Document, Place, Predicate, Sort, Term, Union};
use crate::memory::Memory;
use crate::query::engine::{Failure, ParamValue, Params};
use crate::query::facts::ast::Query;
use crate::query::facts::engine::FactEngine;
use crate::query::facts::plan::{VSort, declarations};
use crate::query::facts::spec::FactSpec;
use crate::query::facts::stream::Flagged;
use crate::query::node::LIMITS;
use crate::util::bytes::{HeapBytes, shared_bytes};
use crate::work::{Budget, Done, Fail, Meter, Rule, unmetered};

const SPEC: &str = include_str!("micro-sbom.spec.json");

const FA1: &str = "pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar";
const FA2: &str = "pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar";
const GUAVA: &str = "pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar";
const JIMFS: &str = "pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar";

/// The example of `docs/micro-sbom.md` §10: a Maven reactor of members `a`, `b` and `parent`.
pub fn example() -> Document {
    example_numbered().0
}

/// The example and where its nodes, staged in the order §10 lists them, were numbered.
pub fn example_numbered() -> (Document, Vec<u32>) {
    example_of(false, false)
}

/// With `open`, the example also states failureaccess 1.0.1 and `b`'s main group unresolved
/// and the first guava incomplete; with `twice`, `b` also replaces the second guava by failureaccess 1.0.2.
fn example_of(open: bool, twice: bool) -> (Document, Vec<u32>) {
    let mut work = unmetered();
    let mut builder = Builder::new(&mut work);
    let predicate = |builder: &Builder, name: &str| builder.predicate(name).expect("a predicate");
    let (environment, defined_at, declared_at) = (
        predicate(&builder, "environment"),
        predicate(&builder, "definedAt"),
        predicate(&builder, "declaredAt"),
    );
    let (package, module, depends_on) = (
        predicate(&builder, "package"),
        predicate(&builder, "module"),
        predicate(&builder, "dependsOn"),
    );
    let (name, direct, replaced) = (
        predicate(&builder, "name"),
        predicate(&builder, "direct"),
        predicate(&builder, "replaced"),
    );
    let word = |builder: &mut Builder, text: &str| Term::Word(builder.word(text).expect("a word"));
    let dependencies: Vec<BNode> = (0..6)
        .map(|_| builder.dependency().expect("a node"))
        .collect();
    let groups: Vec<BNode> = (0..3).map(|_| builder.group().expect("a node")).collect();
    let node = |at: BNode| Term::Node(at);
    for (at, id) in [(0, FA1), (1, FA2), (2, GUAVA), (3, GUAVA), (4, JIMFS)] {
        let id = word(&mut builder, id);
        builder
            .define(package, &[node(dependencies[at]), id])
            .expect("a fact");
    }
    let a = word(&mut builder, "org.example:a");
    builder
        .define(module, &[node(dependencies[5]), a])
        .expect("a fact");
    for (parent, child) in [(2, 0), (3, 1), (4, 3), (5, 3)] {
        builder
            .define(
                depends_on,
                &[node(dependencies[parent]), node(dependencies[child])],
            )
            .expect("a fact");
    }
    for (group, named) in [(0, "main"), (1, "main"), (2, "test")] {
        let named = word(&mut builder, named);
        builder
            .define(name, &[node(groups[group]), named])
            .expect("a fact");
    }
    for (group, dependency) in [(0, 3), (1, 4), (1, 5), (2, 3)] {
        builder
            .define(
                direct,
                &[node(groups[group]), node(dependencies[dependency])],
            )
            .expect("a fact");
    }
    builder
        .define(
            replaced,
            &[
                node(groups[1]),
                node(dependencies[3]),
                node(dependencies[2]),
            ],
        )
        .expect("a fact");
    if twice {
        builder
            .define(
                replaced,
                &[
                    node(groups[1]),
                    node(dependencies[3]),
                    node(dependencies[1]),
                ],
            )
            .expect("a fact");
    }
    if open {
        builder
            .define(UNRESOLVED, &[node(dependencies[0])])
            .expect("a fact");
        builder
            .define(UNRESOLVED, &[node(groups[1])])
            .expect("a fact");
        builder
            .define(INCOMPLETE, &[node(dependencies[2])])
            .expect("a fact");
    }
    let words: Vec<(&str, Term)> = [
        "maven",
        "pom.xml",
        "org.example:a",
        "org.example:b",
        "org.example:parent",
        "pkg:maven/org.example/a@1.0",
    ]
    .into_iter()
    .map(|text| (text, word(&mut builder, text)))
    .collect();
    let named = |text: &str| match words.iter().find(|(known, _)| *known == text) {
        Some((_, Term::Word(word))) => Term::Word(*word),
        _ => panic!("no word {text}"),
    };
    let ids: Vec<u32> = ["tool", "source", "root", "member", "memberPackage", "group"]
        .iter()
        .map(|name| predicate(&builder, name))
        .collect();
    let values = [
        json!({"java": "21.0.3", "maven": "3.9.9"}),
        json!({"file": "a/pom.xml"}),
        json!({"file": "b/pom.xml"}),
        json!({"file": "pom.xml"}),
        json!({"file": "a/pom.xml", "start": 812, "end": 961}),
    ];
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    let ws = || Term::Workspace(workspace);
    let facts: Vec<(u32, Vec<Term>)> = vec![
        (ids[0], vec![named("maven")]),
        (ids[1], vec![named("pom.xml")]),
        (ids[2], vec![ws(), named("org.example:parent")]),
        (ids[3], vec![ws(), named("org.example:a")]),
        (ids[3], vec![ws(), named("org.example:b")]),
        (ids[3], vec![ws(), named("org.example:parent")]),
        (
            ids[4],
            vec![
                ws(),
                named("org.example:a"),
                named("pkg:maven/org.example/a@1.0"),
            ],
        ),
        (ids[5], vec![ws(), named("org.example:a"), node(groups[0])]),
        (ids[5], vec![ws(), named("org.example:a"), node(groups[2])]),
        (ids[5], vec![ws(), named("org.example:b"), node(groups[1])]),
        (environment, vec![ws(), Term::Value(&values[0])]),
        (
            defined_at,
            vec![ws(), named("org.example:a"), Term::Value(&values[1])],
        ),
        (
            defined_at,
            vec![ws(), named("org.example:b"), Term::Value(&values[2])],
        ),
        (
            defined_at,
            vec![ws(), named("org.example:parent"), Term::Value(&values[3])],
        ),
        (
            declared_at,
            vec![
                ws(),
                named("org.example:a"),
                node(dependencies[3]),
                Term::Value(&values[4]),
            ],
        ),
    ];
    for (predicate, terms) in facts {
        graph.state(predicate, &terms).expect("a fact");
    }
    let (document, numbering) = builder.finish_numbered(&mut work).expect("a document");
    let nodes = numbering
        .nodes
        .into_iter()
        .map(|node| node.expect("every staged node is named"))
        .collect();
    (document, nodes)
}

pub fn engine_of(document: Document) -> Arc<FactEngine> {
    FactEngine::new(Arc::new(document), FactSpec::micro_sbom(), None).expect("an engine")
}

fn engine_declaring(document: Document, declarations: Json) -> Arc<FactEngine> {
    let spec = FactSpec::micro_sbom()
        .declaring(&declarations)
        .expect("a spec");
    FactEngine::new(Arc::new(document), Arc::new(spec), None).expect("an engine")
}

fn free() -> Meter {
    Meter {
        budget: f64::INFINITY,
        time_limit_ms: f64::INFINITY,
        memory_limit: f64::INFINITY,
        asked: std::time::Instant::now(),
    }
}

pub fn ask(engine: &FactEngine, query: Json) -> Done<Json> {
    ask_with(engine, query, &Params::default(), &free())
}

fn ask_with(engine: &FactEngine, query: Json, params: &Params, meter: &Meter) -> Done<Json> {
    let query = Query::parse(&query.to_string())?;
    let compiled = engine.compile(&query, LIMITS)?;
    let mut items = Vec::new();
    let answer = engine.run(&compiled, params, meter, &mut |chunk| {
        let json: Json = serde_json::from_str(&chunk.json).expect("a chunk's JSON");
        if json["chunk"] == "items" {
            items.extend(
                json["value"]["items"]
                    .as_array()
                    .expect("items")
                    .iter()
                    .cloned(),
            );
        }
    })?;
    answer.outcome.map_err(unreported)?;
    Ok(Json::Array(items))
}

fn unreported(failure: Failure) -> Fail {
    let message = failure.message;
    match failure.kind {
        "query" => Fail::Query {
            rule: Rule::ALL
                .into_iter()
                .find(|rule| Some(rule.name()) == failure.rule)
                .expect("a rule"),
            message,
        },
        "unanswerable" => Fail::Unanswerable(message),
        kind => Fail::Budget {
            budget: [Budget::Steps, Budget::Time, Budget::Memory]
                .into_iter()
                .find(|budget| budget.name() == kind)
                .expect("a budget"),
            message,
        },
    }
}

fn var(name: &str) -> Json {
    json!(name)
}

fn fact(name: &str, terms: &[Json]) -> Json {
    json!({"fact": name, "terms": terms})
}

fn word(text: &str) -> Json {
    json!({"word": {"arg": "literal", "value": text}})
}

#[test]
fn reads_a_groups_reading_as_rows() {
    let (document, nodes) = example_numbered();
    let d = |staged: usize| nodes[staged];
    let engine = engine_of(document);
    let query = json!({
        "op": "match",
        "patterns": [
            fact("group", &[var("?w"), var("?k"), var("?grp")]),
            fact("name", &[var("?grp"), word("test")]),
            {"walk": "group", "source": "?grp", "node": "?d"},
        ],
        "select": ["?w", "?k", "?grp", "?d"],
    });
    assert_eq!(
        ask(&engine, query).expect("rows"),
        json!([[0, 0, 2, 2, d(1)], [0, 0, 2, 2, d(3)]])
    );
}

#[test]
fn joins_across_columns_and_tests_values() {
    let (document, nodes) = example_numbered();
    let engine = engine_of(document);
    let packages = json!({
        "op": "match",
        "patterns": [fact("package", &[var("_"), var("?x")])],
        "select": ["?x"],
    });
    assert_eq!(
        ask(&engine, packages).expect("rows"),
        json!([[5], [6], [7], [8]])
    );
    let defined = json!({
        "op": "match",
        "patterns": [fact("definedAt", &[var("?w"), var("?k"), var("?v")])],
        "tests": [{"var": "?v", "test": {"pred": "field", "name": "file", "test": {"pred": "glob", "match": {"arg": "literal", "value": "*/pom.xml"}}}}],
        "select": ["?k", "?v"],
    });
    assert_eq!(
        ask(&engine, defined).expect("rows"),
        json!([[2, {"file": "a/pom.xml"}], [3, {"file": "b/pom.xml"}]])
    );
    let parents = json!({
        "op": "match",
        "patterns": [
            {"closure": "dependsOn", "from": "?a", "to": "?b"},
            fact("package", &[var("?b"), word(FA2)]),
        ],
        "select": ["?a"],
    });
    let mut numbered: Vec<u32> = [3, 4, 5].map(|staged| nodes[staged]).to_vec();
    numbered.sort_unstable();
    let rows: Vec<Json> = numbered.iter().map(|&node| json!([node])).collect();
    assert_eq!(ask(&engine, parents).expect("rows"), Json::Array(rows));
}

#[test]
fn refuses_what_does_not_compile() {
    let engine = engine_of(example());
    let refused = |query: Json| match ask(&engine, query) {
        Err(Fail::Query { rule, .. }) => rule.name(),
        other => panic!("not refused: {:?}", other.map(|json| json.to_string())),
    };
    let unknown =
        json!({"op": "match", "patterns": [fact("nothing", &[var("?x")])], "select": ["?x"]});
    assert_eq!(refused(unknown), "predicate");
    let clash = json!({
        "op": "match",
        "patterns": [fact("package", &[var("?x"), var("?y")]), fact("name", &[var("?x"), var("_")])],
        "select": ["?x"],
    });
    assert_eq!(refused(clash), "sort");
    let unbound = json!({"op": "match", "patterns": [fact("package", &[var("?x"), var("_")])], "select": ["?y"]});
    assert_eq!(refused(unbound), "sort");
    let word_by = json!({
        "op": "countBy",
        "input": {"op": "terms", "sort": "group"},
        "patterns": [fact("name", &[var("?group"), var("?n")])],
        "key": "?n",
        "by": ["x"],
    });
    assert_eq!(refused(word_by), "sort");
    let on_node = json!({
        "op": "match",
        "patterns": [fact("package", &[var("?x"), var("_")])],
        "tests": [{"var": "?x", "test": {"pred": "exists"}}],
        "select": ["?x"],
    });
    assert_eq!(refused(on_node), "value");
    for (first, second) in [
        ("cyclonedx.name", "cyclonedx.isExternal"),
        ("cyclonedx.isExternal", "cyclonedx.name"),
    ] {
        let joined = json!({
            "op": "match",
            "patterns": [fact(first, &[var("_"), var("?v")]), fact(second, &[var("_"), var("?v")])],
            "tests": [{"var": "?v", "test": {"pred": "glob", "match": {"arg": "literal", "value": "x*"}}}],
            "select": ["?v"],
        });
        assert_eq!(refused(joined), "value");
    }
    let anonymous = json!({"op": "match", "patterns": [fact("package", &[var("?x"), var("_")])], "select": [""]});
    assert_eq!(refused(anonymous), "sort");
    assert_eq!(refused(group_paths()), "sort");
    let by_package = json!({
        "op": "set",
        "operation": "union",
        "left": {"op": "introducedBy", "packages": packages_named("x"), "byPackage": true},
        "right": {"op": "introducedBy", "packages": packages_named("x")},
    });
    assert_eq!(refused(by_package), "sort");
    let walk = "\"unreached\": { \"from\": \"workspace\"";
    let twice = SPEC.replacen(walk, &format!("{walk} }}, {walk}"), 1);
    assert!(
        matches!(FactSpec::compile(&twice), Err(Fail::Query { message, .. }) if message.contains("unreached"))
    );
    let location = "{ \"ref\": \"location\" }";
    let nowhere = SPEC.replacen(location, "{ \"ref\": \"nowhere\" }", 1);
    assert!(nowhere != SPEC && FactSpec::compile(&nowhere).is_err());
    let after = SPEC.replacen(location, &format!("{location}, \"word\""), 1);
    assert!(after != SPEC && FactSpec::compile(&after).is_err());
    let looped = SPEC
        .replacen(
            "\"location\": {",
            "\"loop\": { \"ref\": \"loop\" }, \"location\": {",
            1,
        )
        .replacen(location, "{ \"ref\": \"loop\" }", 1);
    assert!(looped != SPEC && FactSpec::compile(&looped).is_err());
    let second = SPEC.replacen(location, &format!("{location}, {location}"), 1);
    assert!(second != SPEC && FactSpec::compile(&second).is_err());
    let retyped = SPEC.replacen(location, "{ \"type\": \"string\" }", 1);
    let spec = Arc::new(FactSpec::compile(&retyped).expect("a spec"));
    let engine = FactEngine::new(Arc::new(example()), spec, None).expect("an engine");
    let defined = json!({"op": "match", "patterns": [fact("definedAt", &[var("?w"), var("?k"), var("?v")])], "select": ["?w"]});
    assert_eq!(ask(&engine, defined).expect("rows"), json!([]));
}

/// Every variable is bound by a stated fact, recursion is only the built-in closure, `except`
/// takes a finished sub-query, no query creates a term, and every query ends in one answer.
#[test]
fn refuses_what_is_unsafe_or_unstratified() {
    let engine = engine_of(example());
    let refused = |query: Json| match ask(&engine, query) {
        Err(Fail::Query { rule, .. }) => rule.name(),
        other => panic!("not refused: {:?}", other.map(|json| json.to_string())),
    };
    let packages = || fact("package", &[var("?d"), var("?x")]);
    let tested = json!({
        "op": "match",
        "patterns": [packages()],
        "tests": [{"var": "?y", "test": {"pred": "exists"}}],
        "select": ["?x"],
    });
    assert_eq!(refused(tested), "sort");
    let keyed = json!({
        "op": "countBy",
        "input": {"op": "terms", "sort": "workspace"},
        "patterns": [fact("environment", &[var("?workspace"), var("_")])],
        "key": "?v",
    });
    assert_eq!(refused(keyed), "sort");
    let attached = json!({
        "op": "explain",
        "packages": packages_named(FA2),
        "attach": [{"name": "at", "patterns": [fact("definedAt", &[var("?workspace"), var("?key"), var("_")])], "value": "?v"}],
    });
    assert_eq!(refused(attached), "sort");
    let recursive = json!({
        "op": "let",
        "name": "p",
        "value": {"op": "set", "operation": "except", "left": {"op": "terms", "sort": "dependency"}, "right": {"op": "ref", "name": "p"}},
        "body": {"op": "ref", "name": "p"},
    });
    assert_eq!(refused(recursive), "ref");
    for pattern in [
        json!({"closure": {"op": "terms", "sort": "dependency"}, "from": "?a", "to": "?b"}),
        json!({"walk": {"op": "terms", "sort": "group"}, "source": "?a", "node": "?b"}),
    ] {
        let unread = json!({"op": "match", "patterns": [pattern], "select": ["?b"]});
        assert!(matches!(ask(&engine, unread), Err(Fail::Error(_))));
    }
    assert_eq!(refused(group_paths()), "sort");
    let absent = json!({
        "op": "match",
        "patterns": [fact("package", &[var("?d"), json!({"word": {"arg": "literal", "value": "absent"}, "var": "?x"})])],
        "select": ["?x"],
    });
    assert_eq!(ask(&engine, absent).expect("rows"), json!([]));
}

fn group_paths() -> Json {
    json!({
        "op": "paths",
        "walk": "group",
        "sources": {"op": "terms", "sort": "group"},
        "targets": {"op": "terms", "sort": "dependency"},
    })
}

#[test]
fn kinds_a_let_by_what_its_body_refers_to() {
    let engine = engine_of(example());
    let count =
        |query: Json| ask(&engine, json!({"op": "count", "input": query})).expect("a count");
    let direct = count(group_paths());
    let bound = json!({"op": "let", "name": "p", "value": group_paths(), "body": {"op": "ref", "name": "p"}});
    assert_eq!(count(bound.clone()), direct);
    let nested = json!({"op": "let", "name": "q", "value": group_paths(), "body": bound});
    assert_eq!(count(nested), direct);
    let shadowed = json!({
        "op": "let",
        "name": "p",
        "value": {"op": "terms", "sort": "group"},
        "body": {"op": "let", "name": "p", "value": group_paths(), "body": {"op": "ref", "name": "p"}},
    });
    assert_eq!(count(shadowed), direct);
}

fn packages_named(text: &str) -> Json {
    json!({
        "op": "match",
        "patterns": [fact("package", &[var("_"), var("?x")])],
        "tests": [{"var": "?x", "test": {"pred": "eq", "value": text}}],
        "select": ["?x"],
    })
}

/// The example queries' answers, with nodes numbered as the document numbers them.
#[test]
fn answers_the_example_queries() {
    let (document, nodes) = example_numbered();
    let dependencies = document.dependencies() as usize;
    let d = |staged: usize| nodes[staged];
    let g = |staged: usize| nodes[dependencies + staged] - dependencies as u32;
    let engine = engine_of(document);
    let answer = |query: Json| ask(&engine, query).expect("an answer");
    assert_eq!(
        answer(
            json!({"op": "why", "packages": packages_named(FA2), "k": 3, "total": true, "bySource": true})
        ),
        json!([{"package": 6, "source": [0, 0, 2], "chains": [[g(0), d(1)], [g(0), d(3), 0], [g(2), d(1)], [g(2), d(3), 2]], "paths": [1, 3], "total": 2}])
    );
    let uses = json!([[0, 0, 2, g(0), d(3)], [0, 0, 2, g(2), d(3)]]);
    assert_eq!(
        answer(json!({"op": "introducedBy", "packages": packages_named(FA2)})),
        uses
    );
    assert_eq!(
        answer(json!({"op": "introducedBy", "packages": packages_named(FA2), "byPackage": true})),
        json!([{"package": 6, "uses": uses}])
    );
    assert_eq!(
        answer(json!({"op": "dependents", "packages": packages_named(FA1)})),
        json!([[7], [8]])
    );
    assert_eq!(
        answer(json!({"op": "dependencies", "packages": packages_named(JIMFS)})),
        json!([[5], [7]])
    );
    assert_eq!(
        answer(json!({"op": "dropped", "packages": packages_named(GUAVA), "bySource": true})),
        json!([
            {"source": [0, 0, 2], "dependencies": [d(1)], "packages": [6]},
            {"source": [0, 0, 3], "dependencies": [d(0)], "packages": [5]},
        ])
    );
    assert_eq!(
        answer(json!({"op": "variants"})),
        json!([{"workspace": [0, 0], "package": 7, "dependencies": [d(2), d(3)]}])
    );
    let environment = fact("environment", &[var("?workspace"), var("?v")]);
    assert_eq!(
        answer(
            json!({"op": "countBy", "input": {"op": "terms", "sort": "workspace"}, "patterns": [environment], "key": "?v", "by": ["java"]})
        ),
        json!([{"count": 1, "key": "21.0.3"}])
    );
    let attach = json!([
        {"name": "declaredAt", "patterns": [fact("declaredAt", &[var("?workspace"), var("?key"), var("?dependency"), var("?v")])], "value": "?v"},
        {"name": "definedAt", "patterns": [fact("definedAt", &[var("?workspace"), var("?key"), var("?v")])], "value": "?v"},
    ]);
    let declared = json!({"file": "a/pom.xml", "start": 812, "end": 961});
    let defined = json!({"file": "a/pom.xml"});
    let attributed = |state: usize| {
        [
            json!({"state": state, "name": "declaredAt", "value": declared}),
            json!({"state": state, "name": "definedAt", "value": defined}),
        ]
    };
    let mut attributions: Vec<Json> = attributed(1).to_vec();
    attributions.extend(attributed(3));
    assert_eq!(
        answer(json!({"op": "explain", "packages": packages_named(FA2), "attach": attach})),
        json!([{
            "package": 6,
            "states": [[g(0), d(1)], [g(0), d(3)], [g(2), d(1)], [g(2), d(3)]],
            "edges": [[1, 0], [3, 2]],
            "attributions": attributions,
        }])
    );
}

#[test]
fn reports_the_open_lists_a_run_reads() {
    let (document, nodes) = example_of(true, false);
    let dependencies = document.dependencies();
    let engine = engine_of(document);
    let query = json!({
        "op": "match",
        "patterns": [{"walk": "group", "source": "?grp", "node": "?d"}],
        "select": ["?grp", "?d"],
    });
    let query = Query::parse(&query.to_string()).expect("a query");
    let compiled = engine.compile(&query, LIMITS).expect("compiled");
    let mut end = Json::Null;
    let answer = engine
        .run(&compiled, &Params::default(), &free(), &mut |chunk| {
            end = serde_json::from_str(&chunk.json).expect("a chunk's JSON");
        })
        .expect("an answer");
    let unresolved = Flagged {
        dependencies: vec![nodes[0]],
        groups: vec![nodes[dependencies as usize + 1] - dependencies],
    };
    assert_eq!(answer.unresolved, unresolved);
    let incomplete = Flagged {
        dependencies: vec![nodes[2]],
        groups: Vec::new(),
    };
    assert_eq!(answer.incomplete, incomplete);
    assert_eq!(
        end["problems"],
        json!([
            {"kind": "unresolved", "dependencies": unresolved.dependencies, "groups": unresolved.groups},
            {"kind": "incomplete", "dependencies": incomplete.dependencies},
        ])
    );
    let reaches = ask(
        &engine,
        json!({"op": "reaches", "input": {
            "op": "paths",
            "walk": "group",
            "sources": {"op": "terms", "sort": "group"},
            "targets": {"op": "terms", "sort": "dependency"},
        }}),
    )
    .expect("an answer");
    let g = |staged: usize| nodes[dependencies as usize + staged] - dependencies;
    let flagged: Vec<Json> = reaches
        .as_array()
        .expect("items")
        .iter()
        .filter(|item| item.get("unresolved").is_some() || item.get("incomplete").is_some())
        .cloned()
        .collect();
    assert_eq!(
        flagged,
        [json!({
            "incomplete": {"dependencies": incomplete.dependencies},
            "reaches": true,
            "source": g(1),
            "unresolved": {"dependencies": unresolved.dependencies, "groups": unresolved.groups},
        })]
    );
}

#[test]
fn closures_and_fact_patterns_read_open_lists() {
    let (document, nodes) = example_of(true, false);
    let dependencies = document.dependencies();
    let engine = engine_of(document);
    let caveat = |patterns: Json| {
        let query = json!({"op": "match", "patterns": patterns, "select": ["?x"]});
        let query = Query::parse(&query.to_string()).expect("a query");
        let compiled = engine.compile(&query, LIMITS).expect("compiled");
        let answer = engine
            .run(&compiled, &Params::default(), &free(), &mut |_| {})
            .expect("an answer");
        (answer.unresolved, answer.incomplete)
    };
    let flagged = |dependencies: &[usize], groups: &[u32]| Flagged {
        dependencies: dependencies.iter().map(|&staged| nodes[staged]).collect(),
        groups: groups.to_vec(),
    };
    let closure = |from: &str, to: &str| json!({"closure": "dependsOn", "from": from, "to": to});

    let below = |id: &str| json!([fact("package", &[var("?a"), word(id)]), closure("?a", "?x")]);
    assert_eq!(
        caveat(below(GUAVA)),
        (flagged(&[0], &[]), flagged(&[2], &[]))
    );
    assert_eq!(
        caveat(below(JIMFS)),
        (Flagged::default(), Flagged::default())
    );
    let above = json!([
        fact("package", &[var("?b"), word(FA1)]),
        closure("?x", "?b")
    ]);
    assert_eq!(caveat(above), (flagged(&[0], &[]), flagged(&[2], &[])));
    let between = json!([
        fact("package", &[var("?a"), word(JIMFS)]),
        fact("package", &[var("?x"), word(FA1)]),
        closure("?a", "?x"),
    ]);
    assert_eq!(caveat(between), (Flagged::default(), Flagged::default()));

    let children = |id: &str| {
        json!([
            fact("package", &[var("?a"), word(id)]),
            fact("dependsOn", &[var("?a"), var("?x")])
        ])
    };
    assert_eq!(
        caveat(children(FA1)),
        (flagged(&[0], &[]), Flagged::default())
    );
    assert_eq!(
        caveat(children(GUAVA)),
        (Flagged::default(), flagged(&[2], &[]))
    );
    assert_eq!(
        caveat(children(JIMFS)),
        (Flagged::default(), Flagged::default())
    );
    let parents = json!([
        fact("dependsOn", &[var("?a"), var("?x")]),
        fact("package", &[var("?x"), word(JIMFS)]),
    ]);
    assert_eq!(caveat(parents), (flagged(&[0], &[]), flagged(&[2], &[])));
    let any = json!([fact("dependsOn", &[var("_"), var("?x")])]);
    assert_eq!(caveat(any), (flagged(&[0], &[]), flagged(&[2], &[])));
    let main = json!([
        fact("name", &[var("?g"), word("main")]),
        fact("direct", &[var("?g"), var("?x")]),
    ]);
    let g1 = nodes[dependencies as usize + 1] - dependencies;
    assert_eq!(caveat(main), (flagged(&[], &[g1]), Flagged::default()));
    let test = json!([
        fact("name", &[var("?g"), word("test")]),
        fact("direct", &[var("?g"), var("?x")]),
    ]);
    assert_eq!(caveat(test), (Flagged::default(), Flagged::default()));
}

#[test]
fn matches_edge_shapes() {
    let (document, nodes) = example_numbered();
    let every: Vec<Json> = (0..document.dependencies())
        .map(|node| json!([node]))
        .collect();
    let engine = engine_of(document);
    let rows = |query: Json| ask(&engine, query).expect("rows");
    let mut children: Vec<u32> = [0, 1, 3].map(|staged| nodes[staged]).to_vec();
    children.sort_unstable();
    let children: Vec<Json> = children.iter().map(|&node| json!([node])).collect();
    assert_eq!(
        rows(
            json!({"op": "match", "patterns": [{"closure": "dependsOn", "from": "_", "to": "?x"}], "select": ["?x"]})
        ),
        Json::Array(children)
    );
    assert_eq!(
        rows(
            json!({"op": "match", "patterns": [{"closure": "dependsOn", "from": "?x", "to": "?x"}], "select": ["?x"]})
        ),
        json!([])
    );
    assert_eq!(
        rows(
            json!({"op": "match", "patterns": [{"closure": "dependsOn", "from": "?x", "to": "?x", "reflexive": true}], "select": ["?x"]})
        ),
        Json::Array(every)
    );
    assert_eq!(
        rows(
            json!({"op": "match", "patterns": [fact("incomplete", &[var("_")]), fact("package", &[var("_"), var("?x")])], "select": ["?x"]})
        ),
        json!([])
    );
}

#[test]
fn refuses_to_number_values_past_its_memory() {
    let document = Arc::new(example());
    let limit = shared_bytes(&document);
    let memory = Memory::new(limit as f64);
    let built = FactEngine::drawing(document, FactSpec::micro_sbom(), None, memory.clone());
    assert!(built.is_err());
    assert!(memory.drawing().used <= limit);
}

#[test]
fn draws_its_document_and_kept_entries_from_one_memory_and_frees_them() {
    let memory = Memory::new(f64::INFINITY);
    let engine = FactEngine::drawing(
        Arc::new(example()),
        FactSpec::micro_sbom(),
        None,
        memory.clone(),
    )
    .expect("an engine");
    let held = memory.drawing().used;
    assert_eq!(
        held,
        shared_bytes(&engine.document) + engine.space.heap_bytes()
    );
    let walk = json!({"op": "match", "patterns": [{"walk": "group", "source": "?grp", "node": "?d"}], "select": ["?grp", "?d"]});
    let answer = ask(&engine, walk.clone()).expect("an answer");
    let kept = memory.drawing().used - held;
    assert!(kept > 0 && kept <= engine.ledger().bytes());
    memory.set_limit((held + kept) as f64);
    let drawn = memory.draw("A build step", kept).expect("room once freed");
    assert_eq!(engine.ledger().bytes(), 0);
    drop(drawn);
    memory.set_limit(f64::INFINITY);
    assert_eq!(ask(&engine, walk).expect("an answer"), answer);
    drop(engine);
    assert_eq!(memory.drawing().used, 0);
}

#[test]
fn marks_count_for_walks_the_marks_query_built() {
    let (document, nodes) = example_numbered();
    let spec = Arc::new(FactSpec::compile(SPEC).expect("the spec"));
    let marks = Query::parse(
        &json!({
            "op": "match",
            "patterns": [{"walk": "group", "source": "_", "node": "?d"}, fact("package", &[var("?d"), word(FA1)])],
            "select": ["?d"],
        })
        .to_string(),
    )
    .expect("a query");
    let engine = FactEngine::new(Arc::new(document), spec, Some(&marks)).expect("an engine");
    assert!(engine.ledger().bytes() > 0);
    engine.ledger().set_limit(0.0);
    engine.settle();
    assert_eq!(engine.ledger().bytes(), 0);
    let query = Query::parse(
        &json!({"op": "match", "patterns": [{"walk": "group", "source": "?grp", "node": "?d"}], "select": ["?grp", "?d"]})
            .to_string(),
    )
    .expect("a query");
    let compiled = engine.compile(&query, LIMITS).expect("compiled");
    let answer = engine
        .run(&compiled, &Params::default(), &free(), &mut |_| {})
        .expect("an answer");
    assert_eq!(
        answer.unresolved,
        Flagged {
            dependencies: vec![nodes[0]],
            groups: Vec::new()
        }
    );
}

#[test]
fn introduces_through_sources_that_end_in_a_value() {
    let mut spec: Json = serde_json::from_str(SPEC).expect("the spec");
    spec["state"].as_array_mut().expect("state").push(json!({
        "name": "placed",
        "columns": ["workspace", "word", "group", {"type": "string"}],
        "roles": ["workspace", "key", "group", "value"],
    }));
    spec["domain"]["sources"] = json!("placed");
    let spec = Arc::new(FactSpec::compile(&spec.to_string()).expect("a spec"));
    let mut work = unmetered();
    let mut builder = Builder::new(&mut work);
    let package = builder.predicate("package").expect("a predicate");
    let direct = builder.predicate("direct").expect("a predicate");
    let placed = builder
        .declare(
            "placed",
            &[Sort::Workspace, Sort::Word, Sort::Group],
            Some(&json!({"type": "string"})),
            &[],
        )
        .expect("a predicate");
    let dependency = builder.dependency().expect("a node");
    let group = builder.group().expect("a node");
    let id = Term::Word(builder.word(FA1).expect("a word"));
    let key = builder.word("a").expect("a word");
    builder
        .define(package, &[Term::Node(dependency), id])
        .expect("a fact");
    builder
        .define(direct, &[Term::Node(group), Term::Node(dependency)])
        .expect("a fact");
    let (here, there) = (json!("here"), json!("there"));
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    for value in [&here, &there] {
        graph
            .state(
                placed,
                &[
                    Term::Workspace(workspace),
                    Term::Word(key),
                    Term::Node(group),
                    Term::Value(value),
                ],
            )
            .expect("a fact");
    }
    let document = builder.finish(&mut work).expect("a document");
    let engine = FactEngine::new(Arc::new(document), spec, None).expect("an engine");
    let rows = ask(
        &engine,
        json!({"op": "introducedBy", "packages": packages_named(FA1)}),
    )
    .expect("an answer");
    assert_eq!(rows, json!([[0, 0, 0, 0, 0]]));
}

#[test]
fn checks_params_and_limits() {
    let engine = engine_of(example());
    let named = json!({
        "op": "match",
        "patterns": [fact("package", &[var("_"), var("?x")])],
        "tests": [{"var": "?x", "test": {"pred": "glob", "match": {"arg": "param", "name": "ids"}}}],
        "select": ["?x"],
    });
    let rule =
        |params: &Params, meter: &Meter| match ask_with(&engine, named.clone(), params, meter) {
            Err(Fail::Query { rule, .. }) => rule.name(),
            other => panic!("not refused: {:?}", other.map(|json| json.to_string())),
        };
    assert_eq!(rule(&Params::default(), &free()), "param");
    let many = ParamValue::Many(
        (0..=LIMITS.max_param_values as usize)
            .map(|at| at.to_string())
            .collect(),
    );
    assert_eq!(
        rule(&Params::from_iter([("ids".to_string(), many)]), &free()),
        "limit"
    );
    let one = Params::from_iter([("ids".to_string(), ParamValue::One(FA1.into()))]);
    let nan = Meter {
        budget: f64::NAN,
        ..free()
    };
    assert_eq!(rule(&one, &nan), "limit");
    let tight = Meter {
        budget: 1.0,
        ..free()
    };
    assert!(matches!(
        ask_with(&engine, named.clone(), &one, &tight),
        Err(Fail::Budget { .. })
    ));
    let answer = ask(&engine, packages_named(FA1)).expect("an answer");
    assert_eq!(
        ask_with(&engine, named, &one, &free()).expect("an answer"),
        answer
    );
    let other = engine_of(example());
    let query = Query::parse(&packages_named(FA1).to_string()).expect("a query");
    let compiled = other.compile(&query, LIMITS).expect("compiled");
    assert!(matches!(
        engine.run(&compiled, &Params::default(), &free(), &mut |_| {}),
        Err(Fail::Error(_))
    ));
}

#[test]
fn keeps_set_operations_over_mixed_rows() {
    let engine = engine_of(example());
    let reach = json!({
        "op": "match",
        "patterns": [{"closure": "dependsOn", "from": "?a", "to": "?b"}],
        "select": ["?a", "?b"],
    });
    let direct = json!({"op": "match", "patterns": [fact("dependsOn", &[var("?a"), var("?b")])], "select": ["?a", "?b"]});
    let set = |operation: &str, left: &Json, right: &Json| {
        ask(
            &engine,
            json!({"op": "set", "operation": operation, "left": left, "right": right}),
        )
        .expect("rows")
    };
    let (reached, stepped) = (
        ask(&engine, reach.clone()).expect("rows"),
        ask(&engine, direct.clone()).expect("rows"),
    );
    assert_ne!(reached, stepped);
    assert_eq!(set("union", &reach, &direct), reached);
    assert_eq!(set("union", &direct, &reach), reached);
    assert_eq!(set("intersect", &reach, &direct), stepped);
    assert_eq!(set("except", &direct, &reach), json!([]));
}

#[test]
fn answers_after_a_run_that_ran_out() {
    let engine = engine_of(example());
    let query = json!({"op": "why", "packages": packages_named(FA1), "k": 3, "total": true, "bySource": true});
    let fresh = ask(&engine_of(example()), query.clone()).expect("an answer");
    for meter in [
        Meter {
            memory_limit: 1.0,
            ..free()
        },
        Meter {
            budget: 3.0,
            ..free()
        },
    ] {
        assert!(ask_with(&engine, query.clone(), &Params::default(), &meter).is_err());
        engine.ledger().set_limit(0.0);
        engine.settle();
        assert_eq!(engine.ledger().bytes(), 0);
        engine.ledger().set_limit(f64::INFINITY);
        assert_eq!(ask(&engine, query.clone()).expect("an answer"), fresh);
    }
}

#[test]
fn follows_every_replacement_a_group_states() {
    let answers = |twice: bool| {
        let engine = engine_of(example_of(false, twice).0);
        let read = json!({
            "op": "match",
            "patterns": [{"walk": "group", "source": "?g", "node": "?d"}, fact("package", &[var("?d"), word(FA2)])],
            "select": ["?g"],
        });
        let dependents = json!({"op": "dependents", "packages": packages_named(FA2)});
        let counts = |answer: Json| answer.as_array().map(Vec::len);
        (
            counts(ask(&engine, read).expect("rows")),
            counts(ask(&engine, dependents).expect("rows")),
        )
    };
    let (once, twice) = (answers(false), answers(true));
    assert_eq!(twice.0, once.0.map(|count| count + 1));
    assert_eq!(twice.1, once.1.map(|count| count + 1));
}

/// Two declarations of `label`, the first `(dependency, word)`, the second
/// `(workspace, word)`, each with one fact.
fn labelled() -> Document {
    let mut work = unmetered();
    let mut builder = Builder::new(&mut work);
    let package = builder.predicate("package").expect("a predicate");
    let on_node = builder
        .declare("label", &[Sort::Dependency, Sort::Word], None, &[])
        .expect("a predicate");
    let on_workspace = builder
        .declare("label", &[Sort::Workspace, Sort::Word], None, &[])
        .expect("a predicate");
    assert_ne!(on_node, on_workspace);
    let dependency = builder.dependency().expect("a node");
    let id = Term::Word(builder.word(FA1).expect("a word"));
    let (node_label, workspace_label) = (
        Term::Word(builder.word("node label").expect("a word")),
        Term::Word(builder.word("workspace label").expect("a word")),
    );
    builder
        .define(package, &[Term::Node(dependency), id])
        .expect("a fact");
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    graph
        .state(on_node, &[Term::Node(dependency), node_label])
        .expect("a fact");
    graph
        .state(on_workspace, &[Term::Workspace(workspace), workspace_label])
        .expect("a fact");
    builder.finish(&mut work).expect("a document")
}

#[test]
fn binds_a_name_to_its_declarations_of_the_registry_signature() {
    let document = labelled();
    let label = |text: &str| document.words().find(text).expect("a word");
    let workspace_label = label("workspace label");
    let labels = |engine: &FactEngine, name: &str| {
        ask(
            engine,
            json!({"op": "match", "patterns": [fact(name, &[var("?s"), var("?l")])], "select": ["?s", "?l"]}),
        )
    };
    let refused = |answer: Done<Json>| matches!(answer, Err(Fail::Query { rule, .. }) if rule.name() == "predicate");
    let declaring = |sort: &str| json!([["label", {"context": [sort, "word"]}]]);
    let on_workspace = engine_declaring(labelled(), declaring("workspace"));
    assert_eq!(
        labels(&on_workspace, "label").expect("rows"),
        json!([[0, 0, workspace_label]])
    );
    assert!(refused(labels(&on_workspace, "label#1")));
    assert!(refused(labels(&engine_of(labelled()), "label")));
    let on_group = engine_declaring(labelled(), declaring("group"));
    assert_eq!(labels(&on_group, "label").expect("rows"), json!([]));

    let held = |sort: Sort| Predicate {
        name: "label".into(),
        columns: vec![sort, Sort::Word].into(),
        place: Place::Graph,
        built_in: false,
    };
    let held = [
        held(Sort::Workspace),
        held(Sort::Dependency),
        held(Sort::Workspace),
    ];
    let registry = [VSort::Workspace, VSort::Word];
    assert_eq!(declarations(&held, "label", false, &registry), vec![0, 2]);
    assert!(declarations(&held, "label", true, &registry).is_empty());
    assert!(declarations(&held, "note", false, &registry).is_empty());
}

#[test]
fn declares_a_hosts_predicates_in_the_writers_form() {
    let mut work = unmetered();
    let mut builder = Builder::new(&mut work);
    let place = json!({"type": "object", "properties": {"file": {"type": "string"}}});
    let place_type = builder.declare_type("place", &place, &[]).expect("a type");
    let placed = builder
        .declare(
            "test.placed",
            &[Sort::Dependency],
            Some(&json!({"ref": "place"})),
            &[place_type],
        )
        .expect("a predicate");
    let dependency = builder.dependency().expect("a node");
    let package = builder.predicate("package").expect("a predicate");
    let id = Term::Word(builder.word(FA1).expect("a word"));
    builder
        .define(package, &[Term::Node(dependency), id])
        .expect("a fact");
    let at = json!({"file": "pom.xml"});
    builder
        .graph()
        .state(placed, &[Term::Node(dependency), Term::Value(&at)])
        .expect("a fact");
    let document = builder.finish(&mut work).expect("a document");
    let declarations = json!([
        ["place", {"value": place}],
        ["test.placed", {"context": ["dependency"], "value": {"type": "ref", "name": "place"}}],
    ]);
    let engine = engine_declaring(document, declarations);
    let rows = ask(
        &engine,
        json!({"op": "match", "patterns": [fact("test.placed", &[var("?d"), var("?v")])], "select": ["?d", "?v"]}),
    );
    assert_eq!(rows.expect("rows"), json!([[0, {"file": "pom.xml"}]]));

    let spec = FactSpec::micro_sbom();
    let refused = |declarations: Json| {
        matches!(
            spec.declaring(&declarations),
            Err(Fail::Query { rule, .. }) if rule.name() == "spec"
        )
    };
    let note = json!({"context": ["dependency"], "value": {"type": "string"}});
    assert!(refused(json!([["package", note]])));
    assert!(refused(json!([["note", note], ["note", note]])));
    assert!(refused(json!([["note", {"context": ["nowhere"]}]])));
    assert!(refused(json!([["note", {}]])));
    let carried = |value: Json| json!({"type": "ref", "name": "t", "value": value});
    assert!(refused(json!([
        ["one", {"context": ["dependency"], "value": carried(json!({"type": "string"}))}],
        ["two", {"context": ["dependency"], "value": carried(json!({"type": "natural"}))}],
    ])));
}

#[test]
fn joins_and_tests_any_value_column() {
    let mut work = unmetered();
    let mut builder = Builder::new(&mut work);
    let typed = |text: Json| {
        let type_ = builder.compile(&text, "example.pair", &[]).expect("a type");
        Sort::Value(type_)
    };
    let (string, natural) = (
        typed(json!({"type": "string"})),
        typed(json!({"type": "natural"})),
    );
    let pair = builder
        .declare_sorts(
            "example.pair",
            vec![Sort::Word, Sort::Word, string, natural],
        )
        .expect("a predicate");
    let mut word = |text: &str| builder.word(text).expect("a word");
    let (a, b, c) = (word("a"), word("b"), word("c"));
    let mut graph = builder.graph();
    for (x, y, s, n) in [
        (a, b, "x", 1),
        (b, c, "x", 2),
        (c, a, "y", 3),
        (a, c, "y", 4),
    ] {
        let (s, n) = (json!(s), json!(n));
        graph
            .state(
                pair,
                &[
                    Term::Word(x),
                    Term::Word(y),
                    Term::Value(&s),
                    Term::Value(&n),
                ],
            )
            .expect("a fact");
    }
    let document = builder.finish(&mut work).expect("a document");
    let declarations = json!([
        ["example.pair", {"context": ["word", "word"], "values": [{"type": "string"}, {"type": "natural"}]}],
    ]);
    let engine = engine_declaring(document, declarations);
    let chained = json!({
        "op": "match",
        "patterns": [
            fact("example.pair", &[var("?x"), var("?y"), var("?s"), var("_")]),
            fact("example.pair", &[var("?y"), var("?z"), var("?s"), var("?n")]),
        ],
        "tests": [{"var": "?n", "test": {"pred": "cmp", "op": ">", "value": 2}}],
        "select": ["?s", "?n"],
    });
    assert_eq!(
        ask(&engine, chained).expect("rows"),
        json!([["y", 3], ["y", 4]])
    );
    let by = |key: &str| {
        json!({
            "op": "countBy",
            "input": {"op": "match", "patterns": [fact("example.pair", &[var("?x"), var("_"), var("_"), var("_")])], "select": ["?x"]},
            "patterns": [fact("example.pair", &[var("?x"), var("_"), var("?s"), var("?n")])],
            "key": key,
        })
    };
    assert_eq!(
        ask(&engine, by("?s")).expect("counts"),
        json!([{"count": 2, "key": "x"}, {"count": 2, "key": "y"}])
    );
    assert_eq!(
        ask(&engine, by("?n")).expect("counts"),
        json!([{"count": 1, "key": 1}, {"count": 1, "key": 2}, {"count": 1, "key": 3}, {"count": 1, "key": 4}])
    );

    let spec = FactSpec::micro_sbom();
    let roles = |declarations: Json| {
        let spec = spec.declaring(&declarations).expect("a spec");
        let at = spec.predicate("example").expect("declared");
        spec.predicates[at].roles.clone()
    };
    assert_eq!(
        roles(json!([["example", {"context": ["dependency", "dependency"]}]])),
        ["dependency", "dependency2"]
    );
    assert_eq!(
        roles(json!([["example", {
            "context": [["dependency", "group"], "word", ["dependency", "group"], "dependency"],
            "values": [{"type": "string"}, {"type": "string"}, {"type": "natural"}],
        }]])),
        [
            "dependencyOrGroup",
            "word",
            "dependencyOrGroup2",
            "dependency",
            "value",
            "value2",
            "value3"
        ]
    );
    let mut written: Json = serde_json::from_str(SPEC).expect("the spec");
    let mut predicate = json!({"columns": ["word", {"type": "string"}, "word"]});
    predicate["name"] = json!("example");
    written["state"]
        .as_array_mut()
        .expect("state predicates")
        .push(predicate);
    assert!(matches!(
        FactSpec::compile(&written.to_string()),
        Err(Fail::Query { message, .. }) if message.contains("term column after a value column")
    ));
}

#[test]
fn reads_any_union_of_term_sorts() {
    let mut work = unmetered();
    let mut builder = Builder::new(&mut work);
    let union = |sorts: &[Sort]| Sort::Union(Union::of(sorts).expect("a union"));
    let tag = builder
        .declare_sorts(
            "example.tag",
            vec![union(&[Sort::Word, Sort::Group]), Sort::Word],
        )
        .expect("a predicate");
    let link = builder
        .declare_sorts("example.link", vec![union(&[Sort::Word, Sort::Group]); 2])
        .expect("a predicate");
    let at = builder
        .declare_sorts(
            "example.at",
            vec![union(&[Sort::Dependency, Sort::Workspace]), Sort::Word],
        )
        .expect("a predicate");
    let (name, package, member) = (
        builder.predicate("name").expect("a predicate"),
        builder.predicate("package").expect("a predicate"),
        builder.predicate("member").expect("a predicate"),
    );
    let mut intern = |text: &str| builder.word(text).expect("a word");
    let [a, x, y, w, main] = ["a", "x", "y", "w", "main"].map(&mut intern);
    let keys = ["k0", "k1", "k2"].map(&mut intern);
    let dependency = builder.dependency().expect("a node");
    let groups = [
        builder.group().expect("a node"),
        builder.group().expect("a node"),
    ];
    builder
        .define(name, &[Term::Node(groups[1]), Term::Word(main)])
        .expect("a fact");
    builder
        .define(package, &[Term::Node(dependency), Term::Word(a)])
        .expect("a fact");
    let mut stated = Vec::new();
    for (graph, key) in keys.into_iter().enumerate() {
        let mut facts = builder.graph();
        let workspaces = [facts.workspace(), facts.workspace()];
        let ws = workspaces[graph % 2];
        facts
            .state(member, &[Term::Workspace(ws), Term::Word(key)])
            .expect("a fact");
        facts
            .state(at, &[Term::Workspace(ws), Term::Word(w)])
            .expect("a fact");
        if graph == 0 {
            facts
                .state(at, &[Term::Node(dependency), Term::Word(w)])
                .expect("a fact");
            for (from, to) in [
                (Term::Word(a), Term::Node(groups[1])),
                (Term::Node(groups[1]), Term::Word(x)),
            ] {
                facts.state(link, &[from, to]).expect("a fact");
            }
            for (term, label) in [
                (Term::Word(a), x),
                (Term::Node(groups[1]), x),
                (Term::Node(groups[0]), y),
            ] {
                facts
                    .state(tag, &[term, Term::Word(label)])
                    .expect("a fact");
            }
        }
        stated.push((graph, ws));
    }
    let (document, numbering) = builder.finish_numbered(&mut work).expect("a document");
    let [word_a, word_x, word_main] =
        ["a", "x", "main"].map(|text| document.words().find(text).expect("a word"));
    let dependencies = document.dependencies();
    let group = |at: usize| numbering.nodes[at + 1].expect("numbered") - dependencies;
    let d = numbering.nodes[0].expect("numbered");
    let graph_of = |graph: usize| numbering.graphs[graph].expect("numbered") as usize;
    let mut starts = vec![0];
    for graph in document.graphs() {
        starts.push(starts.last().copied().unwrap_or(0) + graph.workspaces());
    }
    let declarations = json!([
        ["example.tag", {"context": [["word", "group"], "word"]}],
        ["example.at", {"context": [["dependency", "workspace"], "word"]}],
        ["example.link", {"context": [["word", "group"], ["word", "group"]]}],
    ]);
    let roles = |name: &str| {
        let spec = FactSpec::micro_sbom()
            .declaring(&declarations)
            .expect("a spec");
        spec.predicates[spec.predicate(name).expect("declared")]
            .roles
            .clone()
    };
    assert_eq!(roles("example.tag"), ["wordOrGroup", "word"]);
    assert_eq!(roles("example.at"), ["dependencyOrWorkspace", "word"]);
    let engine = engine_declaring(document, declarations);
    let rows = |patterns: Json, select: &[&str]| {
        ask(
            &engine,
            json!({"op": "match", "patterns": patterns, "select": select}),
        )
        .expect("rows")
    };

    let tagged = rows(
        json!([fact("example.tag", &[var("?t"), word("x")])]),
        &["?t"],
    );
    let mut expected = [2 * word_a, 2 * group(1) + 1];
    expected.sort_unstable();
    assert_eq!(tagged, json!(expected.map(|term| [term])));
    let as_words = rows(
        json!([
            fact("example.tag", &[var("?t"), var("?l")]),
            fact("package", &[var("_"), var("?t")])
        ]),
        &["?t"],
    );
    assert_eq!(as_words, json!([[word_a]]));
    let as_word = rows(
        json!([fact("example.tag", &[word("a"), var("?l")])]),
        &["?l"],
    );
    assert_eq!(as_word, json!([[word_x]]));
    let as_groups = rows(
        json!([
            fact("example.tag", &[var("?g"), var("?l")]),
            fact("name", &[var("?g"), var("_")])
        ]),
        &["?g", "?l"],
    );
    assert_eq!(as_groups, json!([[group(1), word_x]]));
    let counted = ask(
        &engine,
        json!({
            "op": "countBy",
            "input": {"op": "match", "patterns": [fact("example.tag", &[var("?t"), var("_")])], "select": ["?t"]},
            "patterns": [fact("name", &[var("?t"), var("?n")])],
            "key": "?n",
            "subjects": true,
        }),
    )
    .expect("counts");
    assert_eq!(
        counted,
        json!([
            {"count": 1, "key": word_main, "subjects": [[2 * group(1) + 1]]},
            {"none": 2, "subjects": [[2 * word_a], [2 * group(0) + 1]]},
        ])
    );
    let from_a = json!({"closure": "example.link", "from": word("a"), "to": "?t"});
    let mut expected = [2 * word_x, 2 * group(1) + 1];
    expected.sort_unstable();
    assert_eq!(
        rows(json!([from_a]), &["?t"]),
        json!(expected.map(|term| [term]))
    );
    assert_eq!(
        rows(
            json!([from_a, fact("name", &[var("?t"), var("_")])]),
            &["?t"]
        ),
        json!([[group(1)]])
    );

    let placed = rows(json!([fact("example.at", &[var("?p"), var("_")])]), &["?p"]);
    let mut expected: Vec<u32> = stated
        .iter()
        .map(|&(graph, ws)| {
            let local = numbering.workspaces[graph][ws as usize].expect("numbered");
            2 * (starts[graph_of(graph)] + local) + 1
        })
        .chain([2 * d])
        .collect();
    expected.sort_unstable();
    assert_eq!(
        placed,
        json!(expected.iter().map(|&term| [term]).collect::<Vec<_>>())
    );
    for &(graph, ws) in &stated {
        let local = numbering.workspaces[graph][ws as usize].expect("numbered");
        let term = 2 * (starts[graph_of(graph)] + local) + 1;
        let n = term / 2;
        let decoded = starts.partition_point(|&start| start <= n) - 1;
        assert_eq!(
            (term % 2, decoded, n - starts[decoded]),
            (1, graph_of(graph), local)
        );
    }
    let as_workspaces = rows(
        json!([
            fact("example.at", &[var("?p"), var("_")]),
            fact("member", &[var("?p"), var("_")])
        ]),
        &["?p"],
    );
    let mut workspaces: Vec<[u32; 2]> = stated
        .iter()
        .map(|&(graph, ws)| {
            [
                graph_of(graph) as u32,
                numbering.workspaces[graph][ws as usize].expect("numbered"),
            ]
        })
        .collect();
    workspaces.sort_unstable();
    assert_eq!(as_workspaces, json!(workspaces));
    let as_dependencies = rows(
        json!([
            fact("example.at", &[var("?p"), var("_")]),
            fact("package", &[var("?p"), var("_")])
        ]),
        &["?p"],
    );
    assert_eq!(as_dependencies, json!([[d]]));
}

#[test]
fn writes_every_union_at_the_sorts_its_slots_share() {
    let mut work = unmetered();
    let mut builder = Builder::new(&mut work);
    let sorts = [Sort::Word, Sort::Dependency, Sort::Group, Sort::Workspace];
    let names = ["word", "dependency", "group", "workspace"];
    let members = |mask: usize| (0..4).filter(move |at| mask & (1 << at) != 0);
    let unions: Vec<usize> = (0..16usize).filter(|mask| mask.count_ones() >= 2).collect();
    assert_eq!(unions.len(), 11);
    let predicates: Vec<u32> = unions
        .iter()
        .map(|&mask| {
            let union: Vec<Sort> = members(mask).map(|at| sorts[at].clone()).collect();
            builder
                .declare_sorts(
                    &format!("example.u{mask}"),
                    vec![Sort::Union(Union::of(&union).expect("a union"))],
                )
                .expect("a predicate")
        })
        .collect();
    let (name, package, member) = (
        builder.predicate("name").expect("a predicate"),
        builder.predicate("package").expect("a predicate"),
        builder.predicate("member").expect("a predicate"),
    );
    let [a, main, key] = ["a", "main", "k"].map(|text| builder.word(text).expect("a word"));
    let dependency = builder.dependency().expect("a node");
    let group = builder.group().expect("a node");
    builder
        .define(name, &[Term::Node(group), Term::Word(main)])
        .expect("a fact");
    builder
        .define(package, &[Term::Node(dependency), Term::Word(a)])
        .expect("a fact");
    {
        let mut facts = builder.graph();
        for _ in 0..2 {
            let ws = facts.workspace();
            facts
                .state(member, &[Term::Workspace(ws), Term::Word(key)])
                .expect("a fact");
        }
    }
    let ws = {
        let mut facts = builder.graph();
        let [other, ws] = [facts.workspace(), facts.workspace()];
        for held in [other, ws] {
            facts
                .state(member, &[Term::Workspace(held), Term::Word(key)])
                .expect("a fact");
        }
        for (&mask, &predicate) in unions.iter().zip(&predicates) {
            let terms = [
                Term::Word(a),
                Term::Node(dependency),
                Term::Node(group),
                Term::Workspace(ws),
            ];
            for at in members(mask) {
                facts.state(predicate, &[terms[at]]).expect("a fact");
            }
        }
        ws
    };
    let (document, numbering) = builder.finish_numbered(&mut work).expect("a document");
    let graph = numbering.graphs[1].expect("numbered") as usize;
    let local = numbering.workspaces[1][ws as usize].expect("numbered");
    let start: u32 = document
        .graphs()
        .take(graph)
        .map(|graph| graph.workspaces())
        .sum();
    let numbers = [
        document.words().find("a").expect("a word"),
        numbering.nodes[0].expect("numbered"),
        numbering.nodes[1].expect("numbered") - document.dependencies(),
        start + local,
    ];
    let written = |mask: usize| -> Json {
        let held: Vec<usize> = members(mask).collect();
        match held.as_slice() {
            [3] => json!([[graph, local]]),
            [one] => json!([[numbers[*one]]]),
            _ => {
                let k = held.len() as u32;
                let mut terms: Vec<u32> = held
                    .iter()
                    .enumerate()
                    .map(|(j, &at)| numbers[at] * k + j as u32)
                    .collect();
                terms.sort_unstable();
                json!(terms.iter().map(|term| [term]).collect::<Vec<_>>())
            }
        }
    };
    let declarations: Vec<Json> = unions
        .iter()
        .map(|&mask| {
            let union: Vec<&str> = members(mask).map(|at| names[at]).collect();
            json!([format!("example.u{mask}"), {"context": [union]}])
        })
        .collect();
    let engine = engine_declaring(document, json!(declarations));
    let pattern = |mask: usize| match mask {
        1 => fact("package", &[var("_"), var("?t")]),
        2 => fact("package", &[var("?t"), var("_")]),
        4 => fact("name", &[var("?t"), var("_")]),
        8 => fact("member", &[var("?t"), var("_")]),
        _ => fact(&format!("example.u{mask}"), &[var("?t")]),
    };
    for &one in &unions {
        for other in unions.iter().copied().chain([1, 2, 4, 8]) {
            let query = json!({"op": "match", "patterns": [pattern(one), pattern(other)], "select": ["?t"]});
            let answer = ask(&engine, query);
            match one & other {
                0 => assert!(
                    matches!(answer, Err(Fail::Query { rule, message }) if rule.name() == "sort" && message.contains(" or ")),
                    "u{one} and u{other} share no sort"
                ),
                both => assert_eq!(answer.expect("rows"), written(both), "u{one} and u{other}"),
            }
        }
    }
}

fn ids(texts: &[&str]) -> Params {
    let texts = texts.iter().map(|text| text.to_string()).collect();
    Params::from_iter([("ids".to_string(), ParamValue::Many(texts))])
}

fn param_word(param: &str) -> Json {
    json!({"word": {"arg": "param", "name": param}})
}

fn bound_word(param: &str, name: &str) -> Json {
    let mut slot = param_word(param);
    slot["var"] = json!(name);
    slot
}

#[test]
fn binds_the_word_a_word_slot_matches() {
    let (document, nodes) = example_numbered();
    let found = |text: &str| document.words().find(text).expect("a word");
    let (fa1, guava) = (found(FA1), found(GUAVA));
    let engine = engine_of(document);
    let one = json!({
        "op": "match",
        "patterns": [fact("package", &[var("?d"), bound_word("ids", "?x")])],
        "select": ["?d", "?x"],
    });
    let twice = json!({
        "op": "match",
        "patterns": [
            fact("package", &[var("?d"), var("?x")]),
            fact("package", &[var("?d"), param_word("ids")]),
        ],
        "select": ["?d", "?x"],
    });
    let params = ids(&[GUAVA, "pkg:maven/org.example/absent@1.0", FA1]);
    let mut expected = [(nodes[0], fa1), (nodes[2], guava), (nodes[3], guava)];
    expected.sort_unstable();
    let expected: Vec<Json> = expected.iter().map(|&(d, x)| json!([d, x])).collect();
    let answer = ask_with(&engine, one.clone(), &params, &free()).expect("rows");
    assert_eq!(answer, Json::Array(expected));
    assert_eq!(
        ask_with(&engine, twice, &params, &free()).expect("rows"),
        answer
    );
    assert_eq!(
        ask_with(&engine, one, &ids(&["absent"]), &free()).expect("rows"),
        json!([])
    );
    let joined = json!({
        "op": "match",
        "patterns": [
            fact("package", &[var("?d"), bound_word("ids", "?x")]),
            fact("package", &[var("?e"), var("?x")]),
        ],
        "select": ["?e"],
    });
    let mut guavas = [nodes[2], nodes[3]];
    guavas.sort_unstable();
    assert_eq!(
        ask_with(&engine, joined, &ids(&[GUAVA]), &free()).expect("rows"),
        json!([[guavas[0]], [guavas[1]]])
    );
    let unnamed = json!({
        "op": "match",
        "patterns": [fact("package", &[var("?d"), bound_word("ids", "x")])],
        "select": ["?d"],
    });
    assert!(matches!(
        ask_with(&engine, unnamed, &ids(&[GUAVA]), &free()),
        Err(Fail::Query { rule, .. }) if rule.name() == "sort"
    ));
}

#[test]
fn drives_a_bound_word_slot_from_its_words() {
    let mut work = unmetered();
    let mut builder = Builder::new(&mut work);
    let package = builder.predicate("package").expect("a predicate");
    let texts: Vec<String> = (0..1 << 12).map(|at| format!("pkg:npm/p{at}@1")).collect();
    for text in &texts {
        let dependency = builder.dependency().expect("a node");
        let id = Term::Word(builder.word(text).expect("a word"));
        builder
            .define(package, &[Term::Node(dependency), id])
            .expect("a fact");
    }
    let engine = engine_of(builder.finish(&mut work).expect("a document"));
    let query = json!({
        "op": "match",
        "patterns": [fact("package", &[var("?d"), bound_word("ids", "?x")])],
        "select": ["?d", "?x"],
    });
    let params = ids(&[&texts[7], &texts[300], "pkg:npm/absent@1"]);
    let rows = ask_with(&engine, query.clone(), &params, &free()).expect("rows");
    assert_eq!(rows.as_array().map(Vec::len), Some(2));
    let scan = json!({
        "op": "match",
        "patterns": [fact("package", &[var("?d"), var("?x")])],
        "tests": [{"var": "?x", "test": {"pred": "in", "values": [&texts[7], &texts[300]]}}],
        "select": ["?d", "?x"],
    });
    assert_eq!(
        ask_with(&engine, scan, &params, &free()).expect("rows"),
        rows
    );
    let least = |query: &Json| {
        let (mut low, mut high) = (0.0, f64::from(1 << 24));
        while high - low > 1.0 {
            let budget = ((low + high) / 2.0_f64).floor();
            let meter = Meter { budget, ..free() };
            match ask_with(&engine, query.clone(), &params, &meter) {
                Ok(_) => high = budget,
                Err(Fail::Budget { .. }) => low = budget,
                Err(other) => panic!("not a budget: {other:?}"),
            }
        }
        high
    };
    let none = json!({
        "op": "match",
        "patterns": [fact("root", &[var("_"), var("?y")])],
        "select": ["?y"],
    });
    // Builds the same index and steps through no word.
    let indexed = json!({
        "op": "match",
        "patterns": [fact("package", &[var("?d"), var("?x")]), {"rows": none, "terms": ["?x"]}],
        "select": ["?d", "?x"],
    });
    assert!(least(&query) - least(&indexed) < texts.len() as f64 / 2.0);
}

#[test]
fn holds_a_chunk_of_an_answer_however_long() {
    let mut work = unmetered();
    let mut builder = Builder::new(&mut work);
    let note = builder
        .declare(
            "note",
            &[Sort::Dependency],
            Some(&json!({"type": "string"})),
            &[],
        )
        .expect("a predicate");
    let dependencies: Vec<BNode> = (0..1 << 12)
        .map(|_| builder.dependency().expect("a node"))
        .collect();
    let mut graph = builder.graph();
    for (at, &dependency) in dependencies.iter().enumerate() {
        let text = json!(format!("{at}{}", "n".repeat(1 << 10)));
        graph
            .state(note, &[Term::Node(dependency), Term::Value(&text)])
            .expect("a fact");
    }
    let engine = engine_declaring(
        builder.finish(&mut work).expect("a document"),
        json!([["note", {"context": ["dependency"], "value": {"type": "string"}}]]),
    );
    let query = json!({
        "op": "match",
        "patterns": [fact("note", &[var("?d"), var("?v")])],
        "select": ["?d", "?v"],
    });
    let compiled = engine
        .compile(&Query::parse(&query.to_string()).expect("a query"), LIMITS)
        .expect("compiled");
    let run = |memory_limit: f64| {
        let mut written = 0;
        let meter = Meter {
            memory_limit,
            ..free()
        };
        let answer = engine
            .run(&compiled, &Params::default(), &meter, &mut |chunk| {
                written += chunk.json.len();
            })
            .expect("an answer");
        (answer, written)
    };
    let limit = f64::from(1 << 20);
    let (answer, written) = run(limit);
    assert!(answer.outcome.is_ok());
    assert!(written as f64 > 2.0 * limit);
    assert!(answer.stats.held <= limit);
    let tight = f64::from(1 << 14);
    let (answer, _) = run(tight);
    assert!(matches!(answer.outcome, Err(failure) if failure.kind == "memory"));
    assert!(answer.stats.held <= tight);
}

fn covered_document(seed: u64) -> Document {
    let mut state = seed;
    let mut below = move |bound: u64| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) % bound
    };
    let mut work = unmetered();
    let mut builder = Builder::new(&mut work);
    let predicate = |builder: &Builder, name: &str| builder.predicate(name).expect("a predicate");
    let (package, depends_on, direct, replaced, group) = (
        predicate(&builder, "package"),
        predicate(&builder, "dependsOn"),
        predicate(&builder, "direct"),
        predicate(&builder, "replaced"),
        predicate(&builder, "group"),
    );
    let count = 3 + below(8) as usize;
    let nodes: Vec<BNode> = (0..count)
        .map(|at| {
            let node = builder.dependency().expect("a node");
            let id = Term::Word(builder.word(&format!("pkg:npm/p{at}@1")).expect("a word"));
            builder
                .define(package, &[Term::Node(node), id])
                .expect("a fact");
            node
        })
        .collect();
    for &from in &nodes {
        for &to in &nodes {
            if below(4) == 0 {
                builder
                    .define(depends_on, &[Term::Node(from), Term::Node(to)])
                    .expect("a fact");
            }
        }
    }
    let groups: Vec<BNode> = (0..1 + below(4))
        .map(|_| {
            let node = builder.group().expect("a node");
            for _ in 0..1 + below(2) {
                let to = nodes[below(count as u64) as usize];
                builder
                    .define(direct, &[Term::Node(node), Term::Node(to)])
                    .expect("a fact");
            }
            if below(3) == 0 {
                let (from, to) = (below(count as u64), below(count as u64));
                builder
                    .define(
                        replaced,
                        &[
                            Term::Node(node),
                            Term::Node(nodes[from as usize]),
                            Term::Node(nodes[to as usize]),
                        ],
                    )
                    .expect("a fact");
            }
            node
        })
        .collect();
    let value = Some(json!({"type": "string"}));
    let used = builder
        .declare(
            "test.use",
            &[Sort::Workspace, Sort::Word, Sort::Group, Sort::Dependency],
            value.as_ref(),
            &[],
        )
        .expect("a predicate");
    let written = builder
        .declare(
            "test.at",
            &[Sort::Workspace, Sort::Word, Sort::Dependency],
            value.as_ref(),
            &[],
        )
        .expect("a predicate");
    let keys = [
        builder.word("k0").expect("a word"),
        builder.word("k1").expect("a word"),
    ];
    let texts = [json!("a"), json!("b")];
    for _ in 0..1 + below(2) {
        let mut graph = builder.graph();
        let workspace = graph.workspace();
        for &key in &keys {
            for &node in &groups {
                if below(2) == 0 {
                    graph
                        .state(
                            group,
                            &[
                                Term::Workspace(workspace),
                                Term::Word(key),
                                Term::Node(node),
                            ],
                        )
                        .expect("a fact");
                }
                for &dependency in &nodes {
                    for text in &texts {
                        if below(3) > 0 {
                            graph
                                .state(
                                    used,
                                    &[
                                        Term::Workspace(workspace),
                                        Term::Word(key),
                                        Term::Node(node),
                                        Term::Node(dependency),
                                        Term::Value(text),
                                    ],
                                )
                                .expect("a fact");
                        }
                    }
                }
            }
            for &dependency in &nodes {
                for text in &texts {
                    if below(3) > 0 {
                        graph
                            .state(
                                written,
                                &[
                                    Term::Workspace(workspace),
                                    Term::Word(key),
                                    Term::Node(dependency),
                                    Term::Value(text),
                                ],
                            )
                            .expect("a fact");
                    }
                }
            }
        }
    }
    builder.finish(&mut work).expect("a document")
}

fn expanded(document: &Document, name: &str) -> Vec<String> {
    let predicate = document.predicate(name).expect("a predicate");
    let group = document.predicates()[predicate as usize]
        .columns
        .iter()
        .position(|sort| matches!(sort, Sort::Group));
    let mut rows = Vec::new();
    for (at, graph) in document.graphs().enumerate() {
        let Some(relation) = graph.relation(predicate) else {
            continue;
        };
        document.each_fact(relation, |tuple| {
            let (value, terms) = tuple.split_last().expect("a value");
            let mut row = vec![json!(at)];
            for (column, &term) in terms.iter().enumerate() {
                row.push(match Some(column) == group {
                    true => json!(term - document.dependencies()),
                    false => json!(term),
                });
            }
            let crate::facts::Value::Text(text) = document.values().get(*value) else {
                panic!("a string");
            };
            row.push(json!(text));
            rows.push(Json::Array(row).to_string());
        });
    }
    rows.sort();
    rows
}

#[test]
fn answers_covered_facts_as_the_facts_they_stand_for() {
    let mut universes = std::collections::BTreeSet::new();
    for seed in 1..64 {
        let document = covered_document(seed);
        for graph in document.graphs() {
            for (_, relation) in graph.relations() {
                if let Some(cover) = relation.covered().filter(|cover| !cover.tuples.is_empty()) {
                    universes.insert(format!("{:?}", cover.universe));
                }
            }
        }
        let expected = [
            expanded(&document, "test.use"),
            expanded(&document, "test.at"),
        ];
        let string = json!({"type": "string"});
        let engine = engine_declaring(
            document,
            json!([
                ["test.use", {"context": ["workspace", "word", "group", "dependency"], "value": string}],
                ["test.at", {"context": ["workspace", "word", "dependency"], "value": string}],
            ]),
        );
        let found = [
            ["?w", "?k", "?g", "?d", "?v"].as_slice(),
            ["?w", "?k", "?d", "?v"].as_slice(),
        ]
        .map(|vars| {
            let name = match vars.len() {
                5 => "test.use",
                _ => "test.at",
            };
            let terms: Vec<Json> = vars.iter().map(|&name| var(name)).collect();
            let rows = ask(
                &engine,
                json!({"op": "match", "patterns": [fact(name, &terms)], "select": vars}),
            )
            .expect("rows");
            let mut rows: Vec<String> = rows
                .as_array()
                .expect("rows")
                .iter()
                .map(Json::to_string)
                .collect();
            rows.sort();
            rows
        });
        assert_eq!(found, expected, "seed {seed}");
    }
    assert_eq!(universes.len(), 2, "{universes:?}");
}

/// The examples of `docs/query-language.md` §10, each with its answer.
#[test]
fn answers_the_documented_examples() {
    let doc = include_str!("../../../../../docs/query-language.md");
    let section = &doc[doc.find("## 10. Example").expect("an example section")..];
    let block = section
        .split("```json\n")
        .nth(1)
        .and_then(|rest| rest.split("```").next())
        .expect("a JSON block");
    let cases: Vec<Json> = serde_json::from_str(block).expect("the examples");
    let engine = engine_of(example());
    for case in cases {
        let mut params = Params::default();
        if let Some(given) = case["params"].as_object() {
            for (name, values) in given {
                let values = values
                    .as_array()
                    .expect("a list")
                    .iter()
                    .map(|value| value.as_str().expect("a string").to_string())
                    .collect();
                params.insert(name.clone(), ParamValue::Many(values));
            }
        }
        let answer = ask_with(&engine, case["query"].clone(), &params, &free()).expect("an answer");
        assert_eq!(answer, case["answer"], "{}", case["query"]);
    }
}

#[test]
fn writes_a_value_nested_deeper_than_the_stack() {
    const DEPTH: usize = 1 << 14;
    let mut work = unmetered();
    let mut builder = Builder::new(&mut work);
    let note = builder
        .declare(
            "note",
            &[Sort::Dependency],
            Some(&json!({"type": "json"})),
            &[],
        )
        .expect("a predicate");
    let dependency = builder.dependency().expect("a node");
    let mut deep = json!(0);
    for _ in 0..DEPTH {
        deep = Json::Array(vec![deep]);
    }
    let mut graph = builder.graph();
    graph
        .state(note, &[Term::Node(dependency), Term::Value(&deep)])
        .expect("a fact");
    // Dropping it would recurse as deep.
    std::mem::forget(deep);
    let engine = engine_declaring(
        builder.finish(&mut work).expect("a document"),
        json!([["note", {"context": ["dependency"], "value": {"type": "json"}}]]),
    );
    let query = json!({
        "op": "match",
        "patterns": [fact("note", &[var("_"), var("?v")])],
        "select": ["?v"],
    });
    let compiled = engine
        .compile(&Query::parse(&query.to_string()).expect("a query"), LIMITS)
        .expect("compiled");
    let mut written = String::new();
    let answer = engine
        .run(&compiled, &Params::default(), &free(), &mut |chunk| {
            if !chunk.end {
                written.push_str(&chunk.json);
            }
        })
        .expect("an answer");
    assert!(answer.outcome.is_ok());
    let value = format!("{}0{}", "[".repeat(DEPTH), "]".repeat(DEPTH));
    assert!(written.contains(&value));
}

/// Packages each named by one of `count` dependencies, which depend on their next in runs of
/// ten and on one far off; groups, each of one workspace's keys, on two of them directly.
fn wide_document(count: usize, groups: usize) -> Document {
    let mut work = unmetered();
    let mut builder = Builder::new(&mut work);
    let predicate = |builder: &Builder, name: &str| builder.predicate(name).expect("a predicate");
    let (package, depends_on, direct, group) = (
        predicate(&builder, "package"),
        predicate(&builder, "dependsOn"),
        predicate(&builder, "direct"),
        predicate(&builder, "group"),
    );
    let nodes: Vec<BNode> = (0..count)
        .map(|at| {
            let node = builder.dependency().expect("a node");
            let id = Term::Word(builder.word(&format!("pkg:npm/p{at}@1")).expect("a word"));
            builder
                .define(package, &[Term::Node(node), id])
                .expect("a fact");
            node
        })
        .collect();
    for at in 0..count {
        let mut to = vec![(at * 7919 + 13) % count];
        if at % 10 != 9 && at + 1 < count {
            to.push(at + 1);
        }
        for to in to {
            builder
                .define(depends_on, &[Term::Node(nodes[at]), Term::Node(nodes[to])])
                .expect("a fact");
        }
    }
    let grouped: Vec<BNode> = (0..groups)
        .map(|at| {
            let node = builder.group().expect("a node");
            for to in [(at * 31) % count, (at * 17 + 5) % count] {
                builder
                    .define(direct, &[Term::Node(node), Term::Node(nodes[to])])
                    .expect("a fact");
            }
            node
        })
        .collect();
    let keys: Vec<Term> = (0..groups)
        .map(|at| Term::Word(builder.word(&format!("k{at}")).expect("a word")))
        .collect();
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    for (key, &node) in keys.iter().zip(&grouped) {
        graph
            .state(group, &[Term::Workspace(workspace), *key, Term::Node(node)])
            .expect("a fact");
    }
    builder.finish(&mut work).expect("a document")
}

/// A run's `held`, and the most it allocated at once, which `held` must have counted.
fn allocated_beyond_held(engine: &FactEngine, query: &Json) -> (f64, usize) {
    let compiled = engine
        .compile(&Query::parse(&query.to_string()).expect("a query"), LIMITS)
        .expect("compiled");
    let (answer, peak) = crate::util::bytes::tests::peak_allocated(|| {
        engine
            .run(&compiled, &Params::default(), &free(), &mut |_| {})
            .expect("an answer")
    });
    assert!(answer.outcome.is_ok(), "{query}");
    (answer.stats.held, peak)
}

#[test]
fn counts_what_domain_operators_hold() {
    let engine = engine_of(wide_document(1 << 14, 1 << 10));
    let every = json!({"op": "match", "patterns": [fact("package", &[var("_"), var("?x")])], "select": ["?x"]});
    for query in [
        json!({"op": "dependents", "packages": every}),
        json!({"op": "dependencies", "packages": every}),
        json!({"op": "introducedBy", "packages": every}),
        json!({"op": "introducedBy", "packages": every, "byPackage": true}),
        json!({"op": "why", "packages": every, "k": 1, "total": false, "bySource": false}),
        json!({"op": "dropped", "packages": every, "bySource": false}),
    ] {
        let (held, peak) = allocated_beyond_held(&engine, &query);
        assert!(
            peak as f64 <= held + f64::from(1 << 17),
            "{query}: {peak} past {held}"
        );
    }
}

#[test]
fn forgets_closures_past_a_bound() {
    const HUBS: usize = 1000;
    let mut work = unmetered();
    let mut builder = Builder::new(&mut work);
    let predicate = |builder: &Builder, name: &str| builder.predicate(name).expect("a predicate");
    let (package, depends_on) = (
        predicate(&builder, "package"),
        predicate(&builder, "dependsOn"),
    );
    let nodes: Vec<BNode> = (0..HUBS << 10)
        .map(|at| {
            let node = builder.dependency().expect("a node");
            let id = Term::Word(
                builder
                    .word(&format!("pkg:npm/n{at:08}@1"))
                    .expect("a word"),
            );
            builder
                .define(package, &[Term::Node(node), id])
                .expect("a fact");
            node
        })
        .collect();
    // Hubs a chunk of terms apart, so each closure keeps a chunk per hub it reaches.
    let hubs: Vec<BNode> = nodes.iter().step_by(1 << 10).copied().collect();
    for pair in hubs.windows(2) {
        builder
            .define(depends_on, &[Term::Node(pair[0]), Term::Node(pair[1])])
            .expect("a fact");
    }
    let engine = engine_of(builder.finish(&mut work).expect("a document"));
    let cyclic = json!({
        "op": "match",
        "patterns": [{"closure": "dependsOn", "from": "?a", "to": "?a"}],
        "select": ["?a"],
    });
    let (held, _) = allocated_beyond_held(&engine, &cyclic);
    assert!(held < 96e6, "{held}");
}

fn items_of(json: &str, into: &mut Vec<Json>) {
    let chunk: Json = serde_json::from_str(json).expect("a chunk's JSON");
    match chunk["chunk"].as_str() {
        Some("items") => into.extend(chunk["value"]["items"].as_array().expect("items").clone()),
        _ => assert_eq!(chunk["status"], "ok", "{json}"),
    }
}

#[test]
fn answers_runs_in_flight_together_as_each_alone() {
    let engine = engine_of(wide_document(1 << 9, 1 << 5));
    let every = json!({"op": "match", "patterns": [fact("package", &[var("_"), var("?x")])], "select": ["?x"]});
    let compiled: Vec<_> = [
        json!({"op": "dependents", "packages": every}),
        json!({"op": "introducedBy", "packages": every, "byPackage": true}),
        json!({"op": "why", "packages": every, "k": 2, "total": true, "bySource": true}),
        json!({"op": "match", "patterns": [{"walk": "group", "source": "?g", "node": "?d"}, fact("package", &[var("?d"), var("?x")])], "select": ["?g", "?x"]}),
        json!({"op": "match", "patterns": [{"closure": "dependsOn", "from": "?a", "to": "?b"}], "select": ["?a", "?b"]}),
    ]
    .iter()
    .map(|query| {
        let query = Query::parse(&query.to_string()).expect("a query");
        engine.compile(&query, LIMITS).expect("compiled")
    })
    .collect();
    let alone: Vec<Vec<Json>> = compiled
        .iter()
        .map(|compiled| {
            let mut items = Vec::new();
            engine
                .run(compiled, &Params::default(), &free(), &mut |chunk| {
                    items_of(&chunk.json, &mut items)
                })
                .expect("an answer");
            items
        })
        .collect();
    // Every entry no run uses goes as soon as it may, so runs in flight build, share and
    // lose them between each other's chunks.
    engine.ledger().set_limit(0.0);
    let mut cursors: Vec<_> = compiled
        .iter()
        .map(|compiled| {
            engine
                .start(compiled, &Params::default(), &free())
                .expect("a cursor")
        })
        .collect();
    let mut together = vec![Vec::new(); cursors.len()];
    let mut open: Vec<usize> = (0..cursors.len()).collect();
    while !open.is_empty() {
        open.retain(|&at| {
            let chunk = cursors[at].next(&engine, 1, usize::MAX).expect("a chunk");
            items_of(&chunk.json, &mut together[at]);
            !chunk.end
        });
    }
    assert_eq!(together, alone);
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4)
            .map(|first| {
                let (engine, compiled) = (&engine, &compiled);
                scope.spawn(move || {
                    (0..compiled.len())
                        .map(|at| (first + at) % compiled.len())
                        .map(|at| {
                            let mut items = Vec::new();
                            engine
                                .run(&compiled[at], &Params::default(), &free(), &mut |chunk| {
                                    items_of(&chunk.json, &mut items)
                                })
                                .expect("an answer");
                            (at, items)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for thread in threads {
            for (at, items) in thread.join().expect("a thread") {
                assert_eq!(items, alone[at]);
            }
        }
    });
}
