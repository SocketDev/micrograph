use std::sync::Arc;

use serde_json::{Value as Json, json};

use crate::facts::predicates::{INCOMPLETE, UNRESOLVED};
use crate::facts::{BNode, Builder, Document, Sort, Term};
use crate::query::engine::Params;
use crate::query::facts::ast::Query;
use crate::query::facts::engine::FactEngine;
use crate::query::facts::spec::FactSpec;
use crate::query::node::LIMITS;
use crate::work::{Done, Fail, unmetered};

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
    example_of(false)
}

/// With `open`, the example also states failureaccess 1.0.1 unresolved and the first
/// guava incomplete.
fn example_of(open: bool) -> (Document, Vec<u32>) {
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
    if open {
        builder
            .define(UNRESOLVED, &[node(dependencies[0])])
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

pub fn engine_of(document: Document) -> FactEngine {
    let spec = Arc::new(FactSpec::compile(SPEC).expect("the spec"));
    FactEngine::new(Arc::new(document), spec, None).expect("an engine")
}

pub fn ask(engine: &FactEngine, query: Json) -> Done<Json> {
    let query = Query::parse(&query.to_string())?;
    let compiled = engine.compile(&query, LIMITS)?;
    let mut work = unmetered();
    Ok(engine.run(&compiled, &Params::default(), &mut work)?.value)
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
            {"source": [0, 0, 2], "nodes": [d(1)], "packages": [6], "unresolved": [], "incomplete": []},
            {"source": [0, 0, 3], "nodes": [d(0)], "packages": [5], "unresolved": [], "incomplete": []},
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
    let (document, nodes) = example_of(true);
    let engine = engine_of(document);
    let query = json!({
        "op": "match",
        "patterns": [{"walk": "group", "source": "?grp", "node": "?d"}],
        "select": ["?grp", "?d"],
    });
    let query = Query::parse(&query.to_string()).expect("a query");
    let compiled = engine.compile(&query, LIMITS).expect("compiled");
    let answer = engine
        .run(&compiled, &Params::default(), &mut unmetered())
        .expect("an answer");
    assert_eq!(answer.unresolved, [nodes[0]]);
    assert_eq!(answer.incomplete, [nodes[2]]);
}

#[test]
fn matches_edge_shapes() {
    let (document, nodes) = example_numbered();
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
            json!({"op": "match", "patterns": [fact("incomplete", &[var("_")]), fact("package", &[var("_"), var("?x")])], "select": ["?x"]})
        ),
        json!([])
    );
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
    let query = Query::parse(
        &json!({"op": "match", "patterns": [{"walk": "group", "source": "?grp", "node": "?d"}], "select": ["?grp", "?d"]})
            .to_string(),
    )
    .expect("a query");
    let compiled = engine.compile(&query, LIMITS).expect("compiled");
    let answer = engine
        .run(&compiled, &Params::default(), &mut unmetered())
        .expect("an answer");
    assert_eq!(answer.unresolved, [nodes[0]]);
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
        let engine = engine_of(document);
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
