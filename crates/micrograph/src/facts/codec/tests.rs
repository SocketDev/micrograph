use serde_json::json;

use crate::facts::codec::{CHOSEN, Encoding, read_with, text_with};
use crate::facts::predicates::{
    DEPENDS_ON, DIRECT, GROUP, MEMBER, MEMBER_PACKAGE, NAME, PACKAGE, ROOT, UNRESOLVED, WRITTEN_AT,
};
use crate::facts::{Builder, Document, Sort, Term};
use crate::work::unmetered;

const ENCODINGS: [Encoding; 3] = [
    CHOSEN,
    Encoding {
        numerals: false,
        gaps: false,
        deltas: false,
        runs: false,
        pool: false,
    },
    Encoding {
        numerals: true,
        gaps: false,
        deltas: true,
        runs: false,
        pool: true,
    },
];

fn sample() -> Document {
    let mut builder = Builder::new(&mut unmetered());
    let package = |builder: &mut Builder, name: &str| {
        let node = builder.dependency().unwrap();
        let word = builder.word(name).unwrap();
        builder
            .define(PACKAGE, &[Term::Node(node), Term::Word(word)])
            .unwrap();
        node
    };
    let a = package(&mut builder, "pkg:npm/a@1");
    let b = package(&mut builder, "pkg:npm/b@2");
    let c = package(&mut builder, "pkg:npm/c@3");
    builder
        .define(DEPENDS_ON, &[Term::Node(a), Term::Node(b)])
        .unwrap();
    builder
        .define(DEPENDS_ON, &[Term::Node(b), Term::Node(a)])
        .unwrap();
    let group = builder.group().unwrap();
    let main = builder.word("main").unwrap();
    builder
        .define(NAME, &[Term::Node(group), Term::Word(main)])
        .unwrap();
    builder
        .define(DIRECT, &[Term::Node(group), Term::Node(a)])
        .unwrap();
    builder
        .define(DIRECT, &[Term::Node(group), Term::Node(c)])
        .unwrap();
    builder.define(UNRESOLVED, &[Term::Node(group)]).unwrap();
    let score = builder.declare_type("score", &json!({"type": "object", "properties": {"value": {"type": "natural"}, "note": {"type": "string"}, "tags": {"type": "list", "items": {"type": "string"}}}, "required": ["value"]}), &[]).unwrap();
    let scored = builder
        .declare(
            "test.score",
            &[Sort::Workspace, Sort::Word, Sort::Dependency],
            Some(&json!({"ref": "score"})),
            &[score],
        )
        .unwrap();
    let kind = builder
        .declare(
            "test.kind",
            &[Sort::Workspace, Sort::Word, Sort::Dependency],
            Some(&json!({"type": "enum", "values": ["x", "y"]})),
            &[],
        )
        .unwrap();
    let flag = builder
        .declare(
            "test.flag",
            &[Sort::Node],
            Some(&json!({"type": "true"})),
            &[],
        )
        .unwrap();
    let blob = builder.declare("test.blob", &[], Some(&json!({"type": "union", "alternatives": {"digest": {"type": "hex"}, "raw": {"type": "json"}}})), &[]).unwrap();
    let key = builder.word("app").unwrap();
    let tool = builder.word("npm").unwrap();
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    graph
        .state(crate::facts::predicates::TOOL, &[Term::Word(tool)])
        .unwrap();
    graph
        .state(ROOT, &[Term::Workspace(workspace), Term::Word(key)])
        .unwrap();
    graph
        .state(MEMBER, &[Term::Workspace(workspace), Term::Word(key)])
        .unwrap();
    graph
        .state(
            GROUP,
            &[
                Term::Workspace(workspace),
                Term::Word(key),
                Term::Node(group),
            ],
        )
        .unwrap();
    for (node, value, kind_value) in [
        (a, json!({"value": 3}), "x"),
        (
            b,
            json!({"value": 12345678901234567u64, "note": "big", "tags": ["t", "big"]}),
            "y",
        ),
        (c, json!({"value": 3}), "x"),
    ] {
        let kind_value = json!(kind_value);
        graph
            .state(
                scored,
                &[
                    Term::Workspace(workspace),
                    Term::Word(key),
                    Term::Node(node),
                    Term::Value(&value),
                ],
            )
            .unwrap();
        graph
            .state(
                kind,
                &[
                    Term::Workspace(workspace),
                    Term::Word(key),
                    Term::Node(node),
                    Term::Value(&kind_value),
                ],
            )
            .unwrap();
    }
    graph
        .state(flag, &[Term::Node(group), Term::Value(&json!(true))])
        .unwrap();
    graph.state(blob, &[Term::Value(&json!("00ff"))]).unwrap();
    graph
        .state(blob, &[Term::Value(&json!({"any": [1, null]}))])
        .unwrap();
    let location = json!({"file": "package.json", "start": 4, "end": 9});
    graph
        .state(
            WRITTEN_AT,
            &[
                Term::Workspace(workspace),
                Term::Word(key),
                Term::Node(c),
                Term::Value(&location),
            ],
        )
        .unwrap();
    let mut second = builder.graph();
    let other = second.workspace();
    second
        .state(ROOT, &[Term::Workspace(other), Term::Word(main)])
        .unwrap();
    builder.finish(&mut unmetered()).unwrap()
}

fn shape(document: &Document) -> String {
    let mut graphs: Vec<String> = document
        .graphs()
        .map(|graph| {
            let mut relations: Vec<String> = graph
                .relations()
                .map(|(predicate, relation)| {
                    let mut tuples: Vec<Vec<String>> = Vec::new();
                    document.each_fact(relation, |tuple| {
                        tuples.push(
                            tuple
                                .iter()
                                .zip(document.predicates()[predicate as usize].columns.iter())
                                .map(|(&number, sort)| match sort {
                                    Sort::Value(_) => document.values().canonical(number),
                                    _ => number.to_string(),
                                })
                                .collect(),
                        )
                    });
                    tuples.sort();
                    format!(
                        "{}{tuples:?}",
                        document.predicates()[predicate as usize].name
                    )
                })
                .collect();
            relations.sort();
            format!("{}{relations:?}", graph.workspaces())
        })
        .collect();
    graphs.sort();
    let define: Vec<String> = (0..document.predicates().len() as u32)
        .map(|predicate| {
            let mut tuples: Vec<Vec<u32>> = Vec::new();
            document.each_fact(document.define(predicate), |tuple| {
                tuples.push(tuple.to_vec())
            });
            format!("{tuples:?}")
        })
        .collect();
    let words: Vec<&str> = document.words().iter().collect();
    format!("{words:?}{define:?}{graphs:?}")
}

#[test]
fn documents_round_trip_in_every_encoding() {
    let document = sample();
    for encoding in ENCODINGS {
        let text = text_with(&document, encoding).unwrap();
        let read = read_with(text.as_bytes(), encoding, &mut unmetered()).unwrap();
        assert_eq!(shape(&read), shape(&document), "{encoding:?}\n{text}");
        assert_eq!(text_with(&read, encoding).unwrap(), text, "{encoding:?}");
        assert!(read.skipped().is_empty());
    }
}

#[test]
fn readers_skip_what_they_do_not_know() {
    let document = sample();
    let text = text_with(&document, CHOSEN).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["later"] = json!(1);
    json["f"]["later"] = json!("0");
    json["g"][0]["later"] = json!("0");
    let read = read_with(json.to_string().as_bytes(), CHOSEN, &mut unmetered()).unwrap();
    assert_eq!(shape(&read), shape(&document));
    assert_eq!(read.skipped().len(), 3);
}

#[test]
fn the_spec_example_is_canonical() {
    let text = text_with(&sample(), CHOSEN).unwrap();
    assert!(text.starts_with("{\"spec\":\"micro-sbom\",\"version\":1,\"w\":["));
}

fn stated_in_order(reverse: bool, idle: bool) -> String {
    let mut builder = Builder::new(&mut unmetered());
    let object =
        json!({"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]});
    if idle {
        builder
            .declare("test.idle", &[Sort::Word], Some(&object), &[])
            .unwrap();
    }
    let mut names = ["test.b", "test.a"];
    if reverse {
        names.reverse();
    }
    let predicates: Vec<_> = names
        .iter()
        .map(|name| {
            let predicate = builder
                .declare(name, &[Sort::Workspace, Sort::Word], Some(&object), &[])
                .unwrap();
            (*name, predicate)
        })
        .collect();
    let keys: Vec<_> = (0..6)
        .map(|at| builder.word(&format!("member-{at}")).unwrap())
        .collect();
    let mut graph = builder.graph();
    let workspaces = [graph.workspace(), graph.workspace()];
    let mut facts = Vec::new();
    for (name, predicate) in &predicates {
        for (at, key) in keys.iter().enumerate() {
            let workspace = usize::from(*name == "test.a") ^ (at % 2);
            let value = json!({"text": format!("{name} shared {}", at % 2)});
            facts.push((*predicate, workspace, *key, value));
        }
    }
    if reverse {
        facts.reverse();
    }
    for (predicate, workspace, key, value) in &facts {
        let workspace = workspaces[if reverse { 1 - workspace } else { *workspace }];
        graph
            .state(
                *predicate,
                &[
                    Term::Workspace(workspace),
                    Term::Word(*key),
                    Term::Value(value),
                ],
            )
            .unwrap();
    }
    text_with(&builder.finish(&mut unmetered()).unwrap(), CHOSEN).unwrap()
}

#[test]
fn bytes_depend_only_on_facts() {
    let text = stated_in_order(false, false);
    assert!(text.contains("\"test.a/\""), "{text}");
    assert_eq!(stated_in_order(true, false), text);
    assert_eq!(stated_in_order(false, true), text);
    let read = read_with(text.as_bytes(), CHOSEN, &mut unmetered()).unwrap();
    assert_eq!(text_with(&read, CHOSEN).unwrap(), text);
}

fn round_trips(document: &Document) -> String {
    let mut text = String::new();
    for encoding in ENCODINGS {
        text = text_with(document, encoding).unwrap();
        let read = read_with(text.as_bytes(), encoding, &mut unmetered()).unwrap();
        assert_eq!(shape(&read), shape(document), "{encoding:?}\n{text}");
        assert!(read.skipped().is_empty(), "{encoding:?}\n{text}");
    }
    text
}

#[test]
fn nested_objects_tell_their_count_only_where_they_can() {
    let mut builder = Builder::new(&mut unmetered());
    let note = json!({"type": "object", "properties": {"info": {"type": "object", "properties": {"a": {"type": "string"}}}, "value": {"type": "natural"}}, "required": ["info"]});
    let noted = builder
        .declare("test.note", &[Sort::Word], Some(&note), &[])
        .unwrap();
    let keys: Vec<_> = (0..12)
        .map(|at| builder.word(&format!("k{at}")).unwrap())
        .collect();
    let values = [
        json!({"info": {"a": "one"}}),
        json!({"info": {}}),
        json!({"info": {}, "value": 2}),
    ];
    let mut graph = builder.graph();
    for (at, key) in keys.iter().enumerate() {
        graph
            .state(noted, &[Term::Word(*key), Term::Value(&values[at % 3])])
            .unwrap();
    }
    let text = round_trips(&builder.finish(&mut unmetered()).unwrap());
    assert!(text.contains("\"test.note/\""), "{text}");
}

#[test]
fn declared_names_never_take_a_spec_predicates_key() {
    let mut builder = Builder::new(&mut unmetered());
    let letter = builder
        .declare(
            "p",
            &[Sort::Workspace],
            Some(&json!({"type": "string"})),
            &[],
        )
        .unwrap();
    let key = builder.word("app").unwrap();
    let package = builder.word("pkg:npm/app@1").unwrap();
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    graph
        .state(
            MEMBER_PACKAGE,
            &[
                Term::Workspace(workspace),
                Term::Word(key),
                Term::Word(package),
            ],
        )
        .unwrap();
    graph
        .state(
            letter,
            &[Term::Workspace(workspace), Term::Value(&json!("v"))],
        )
        .unwrap();
    let text = round_trips(&builder.finish(&mut unmetered()).unwrap());
    assert!(text.contains("\"p#0\""), "{text}");
}

#[test]
fn keys_count_the_declarations_a_reader_skips() {
    let mut builder = Builder::new(&mut unmetered());
    let foos: Vec<_> = [Sort::Word, Sort::Workspace, Sort::Dependency]
        .into_iter()
        .map(|sort| {
            builder
                .declare("foo", &[sort], Some(&json!({"type": "string"})), &[])
                .unwrap()
        })
        .collect();
    let word = builder.word("w").unwrap();
    let node = builder.dependency().unwrap();
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    for (predicate, term, value) in [
        (foos[0], Term::Word(word), "word"),
        (foos[1], Term::Workspace(workspace), "workspace"),
        (foos[2], Term::Node(node), "dependency"),
    ] {
        graph
            .state(predicate, &[term, Term::Value(&json!(value))])
            .unwrap();
    }
    let document = builder.finish(&mut unmetered()).unwrap();
    let text = text_with(&document, CHOSEN).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let declarations = json["e"].as_array_mut().unwrap();
    let first = declarations
        .iter_mut()
        .find(|declaration| declaration["n"] == "foo")
        .unwrap();
    let skipped = first["c"][0].as_str().unwrap().to_string();
    first["c"][0] = json!("later");
    let read = read_with(json.to_string().as_bytes(), CHOSEN, &mut unmetered()).unwrap();
    assert_eq!(read.skipped().len(), 2);
    let mut values: Vec<String> = read
        .graphs()
        .flat_map(|graph| graph.relations())
        .filter(|(predicate, _)| &*read.predicates()[*predicate as usize].name == "foo")
        .map(|(predicate, relation)| {
            let sort = &read.predicates()[predicate as usize].columns[0];
            let value = read.values().canonical(relation.stated().column(1).get(0));
            format!("{sort:?} {value}")
        })
        .collect();
    values.sort();
    let mut expected: Vec<String> = [
        ("Word", "word"),
        ("Workspace", "workspace"),
        ("Dependency", "dependency"),
    ]
    .into_iter()
    .filter(|(_, value)| *value != skipped)
    .map(|(sort, value)| format!("{sort} \"{value}\""))
    .collect();
    expected.sort();
    assert_eq!(values, expected);
}

#[test]
fn naturals_past_two_to_the_64_round_trip() {
    let mut builder = Builder::new(&mut unmetered());
    let big = builder
        .declare(
            "test.big",
            &[Sort::Word],
            Some(&json!({"type": "natural"})),
            &[],
        )
        .unwrap();
    let key = builder.word("k").unwrap();
    let mut graph = builder.graph();
    graph
        .state(
            big,
            &[
                Term::Word(key),
                Term::Value(&json!(100000000000000000000.0)),
            ],
        )
        .unwrap();
    round_trips(&builder.finish(&mut unmetered()).unwrap());
}

#[test]
fn type_names_have_no_slash_or_hash() {
    let mut builder = Builder::new(&mut unmetered());
    for name in ["a/", "a#1", ""] {
        assert!(
            builder
                .declare_type(name, &json!({"type": "string"}), &[])
                .is_err()
        );
    }
}

fn read_text(text: &str) -> crate::work::Done<Document> {
    read_with(text.as_bytes(), CHOSEN, &mut unmetered())
}

#[test]
fn hostile_numbers_are_refused_or_cost_their_size() {
    let head = r#"{"spec":"micro-sbom","version":1,"w":["a","a","b"],"f":{"p":"#;
    assert!(
        read_text(&format!(
            r#"{head}"0zzzzzzzzzzzzzzzzzzzzzzzzzzzzz0"}},"g":[]}}"#
        ))
        .is_err()
    );
    assert!(
        read_text(&format!(
            r#"{head}"0wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww0"}},"g":[]}}"#
        ))
        .is_err()
    );
    let far = read_text(&format!(r#"{head}"ZZZZZ02"}},"g":[]}}"#)).unwrap();
    assert_eq!(far.dependencies(), 1);
    assert_eq!(
        far.words()
            .get(far.define(PACKAGE).stated().tuple(0).nth(1).unwrap()),
        "b"
    );
}

#[test]
fn named_items_nest_in_named_items() {
    let mut builder = Builder::new(&mut unmetered());
    let object = |member: serde_json::Value| json!({"type": "object", "properties": {"of": member}, "required": ["of"]});
    let inner = builder
        .declare_type("inner", &object(json!({"type": "string"})), &[])
        .unwrap();
    let outer = builder
        .declare_type("outer", &object(json!({"ref": "inner"})), &[inner])
        .unwrap();
    let held = builder
        .declare(
            "test.outer",
            &[Sort::Word],
            Some(&json!({"ref": "outer"})),
            &[outer],
        )
        .unwrap();
    let keys: Vec<_> = (0..6)
        .map(|at| builder.word(&format!("k{at}")).unwrap())
        .collect();
    let mut graph = builder.graph();
    for (at, key) in keys.iter().enumerate() {
        let value = json!({"of": {"of": format!("v{}", at % 2)}});
        graph
            .state(held, &[Term::Word(*key), Term::Value(&value)])
            .unwrap();
    }
    round_trips(&builder.finish(&mut unmetered()).unwrap());
}

#[test]
fn malformed_texts_are_refused() {
    let declaration = r#"{"c":["word",{"properties":{"size":{"type":"natural"},"tags":{"type":"map","values":{"type":"string"}}},"required":["tags"],"type":"object"}],"n":"test.held"}"#;
    let text = |version: &str, declaration: &str, relation: &str| {
        format!(
            r#"{{"spec":"micro-sbom","version":{version},"w":["k0","k1","k2"],"s":["a"],"e":[{declaration}],"f":{{}},"g":[{{"test.held":{relation}}}]}}"#
        )
    };
    let held = |count: &str, presence: &str, sizes: &str, names: &str| {
        format!(
            r#"["{count}",{{"size":["{presence}","{sizes}"],"tags":["201",[{names}],["x","y","z"]]}}]"#
        )
    };
    let good = held("011", "02", "35", r#"0,"b",0"#);
    assert!(read_text(&text("1", declaration, &good)).is_ok());
    let counted = good.replacen("{", "[3,{", 1).replacen("]]}]", "]]}]]", 1);
    assert!(read_text(&text("1", declaration, &counted)).is_ok());
    let mut inexact = String::new();
    crate::facts::codec::numbers::numeral((1 << 64) + 1, &mut inexact);
    inexact.push('5');
    for wrong in [
        text("2", declaration, &good),
        text("1,\"version\":1", declaration, &good),
        text(
            "1",
            &declaration.replace(r#""c":["word","#, r#""c":"word","x":["#),
            &good,
        ),
        text("1", declaration, &held("011", "02", "35", "0,0,0")),
        text("1", declaration, &held("011", "00", "35", r#"0,"b",0"#)),
        text(
            "1",
            declaration,
            &good.replacen("{", "[4,{", 1).replacen("]]}]", "]]}]]", 1),
        ),
        text("1", declaration, &held("01", "02", "35", r#"0,"b",0"#)),
        text("1", declaration, &held("011", "02", &inexact, r#"0,"b",0"#)),
        text(
            "1",
            r#"{"c":["word",{"type":"string"}],"n":"test.held"}"#,
            r#"["01",["x","y","z"]]"#,
        ),
        text(
            "1",
            r#"{"c":["word",{"type":"true"}],"n":"test.held"}"#,
            r#"["01",["x","y"]]"#,
        ),
    ] {
        assert!(read_text(&wrong).is_err(), "{wrong}");
    }
}
