use serde_json::json;

use crate::facts::predicates::{
    DEPENDS_ON, DIRECT, GROUP, MEMBER, MEMBER_PACKAGE, NAME, PACKAGE, ROOT, UNRESOLVED, WRITTEN_AT,
};
use crate::facts::{Builder, Document, Place, Sort, Term, Union};
use crate::work::unmetered;

fn text_of(document: &Document) -> String {
    super::write::text(document, &mut unmetered()).unwrap()
}

fn read_back(text: &str) -> Document {
    read_text(text).unwrap()
}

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
            &[Sort::Union(Union::NODE)],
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
        .filter(|&predicate| document.predicates()[predicate as usize].place == Place::Define)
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
fn documents_round_trip() {
    let document = sample();
    let text = text_of(&document);
    let read = read_back(&text);
    assert_eq!(shape(&read), shape(&document), "{text}");
    assert_eq!(text_of(&read), text);
    assert!(read.skipped().is_empty());
}

#[test]
fn readers_skip_what_they_do_not_know() {
    let document = sample();
    let text = text_of(&document);
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["later"] = json!(1);
    json["f"]["later"] = json!("0");
    json["g"][0]["later"] = json!("0");
    let read = read_back(&json.to_string());
    assert_eq!(shape(&read), shape(&document));
    assert_eq!(read.skipped().len(), 3);
}

#[test]
fn the_spec_example_is_canonical() {
    let text = text_of(&sample());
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
    text_of(&builder.finish(&mut unmetered()).unwrap())
}

#[test]
fn bytes_depend_only_on_facts() {
    let text = stated_in_order(false, false);
    assert!(text.contains("\"test.a/\""), "{text}");
    assert_eq!(stated_in_order(true, false), text);
    assert_eq!(stated_in_order(false, true), text);
    let read = read_back(&text);
    assert_eq!(text_of(&read), text);
}

fn round_trips(document: &Document) -> String {
    let text = text_of(document);
    let read = read_back(&text);
    assert_eq!(shape(&read), shape(document), "{text}");
    assert!(read.skipped().is_empty(), "{text}");
    text
}

fn stated_with_unions(reverse: bool) -> Document {
    let mut builder = Builder::new(&mut unmetered());
    let union = |sorts: &[Sort]| Sort::Union(Union::of(sorts).unwrap());
    let named = builder
        .declare(
            "test.named",
            &[union(&[Sort::Word, Sort::Dependency])],
            None,
            &[],
        )
        .unwrap();
    let held = builder
        .declare(
            "test.held",
            &[union(&[Sort::Workspace, Sort::Group])],
            None,
            &[],
        )
        .unwrap();
    let mut terms = Vec::new();
    for at in 0..4 {
        let dependency = builder.dependency().unwrap();
        let word = builder.word(&format!("pkg:npm/p{at}@1")).unwrap();
        builder
            .define(PACKAGE, &[Term::Node(dependency), Term::Word(word)])
            .unwrap();
        let group = builder.group().unwrap();
        let name = builder.word(&format!("g{at}")).unwrap();
        builder
            .define(NAME, &[Term::Node(group), Term::Word(name)])
            .unwrap();
        terms.push((
            at,
            dependency,
            word,
            group,
            builder.word(&format!("k{at}")).unwrap(),
        ));
    }
    if reverse {
        terms.reverse();
    }
    let mut graph = builder.graph();
    let mut workspaces = Vec::new();
    for &(at, dependency, word, group, key) in &terms {
        let workspace = graph.workspace();
        if at < 2 {
            workspaces.push(workspace);
        }
        graph
            .state(ROOT, &[Term::Workspace(workspace), Term::Word(key)])
            .unwrap();
        for term in [Term::Node(dependency), Term::Word(word)] {
            graph.state(named, &[term]).unwrap();
        }
        graph.state(held, &[Term::Node(group)]).unwrap();
    }
    let only_held = graph.workspace();
    graph.state(held, &[Term::Workspace(only_held)]).unwrap();
    for &workspace in &workspaces {
        graph.state(held, &[Term::Workspace(workspace)]).unwrap();
    }
    assert!(graph.state(named, &[Term::Node(terms[0].3)]).is_err());
    assert!(graph.state(held, &[Term::Node(terms[0].1)]).is_err());
    builder.finish(&mut unmetered()).unwrap()
}

#[test]
fn union_columns_round_trip_and_depend_only_on_facts() {
    let document = stated_with_unions(false);
    assert_eq!(document.graphs().next().unwrap().workspaces(), 5);
    let text = round_trips(&document);
    assert!(text.contains(r#"["word","dependency"]"#), "{text}");
    assert!(text.contains(r#"["group","workspace"]"#), "{text}");
    assert_eq!(text_of(&stated_with_unions(true)), text);
    assert_eq!(text_of(&read_back(&text)), text);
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
    let text = text_of(&document);
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let declarations = json["e"].as_array_mut().unwrap();
    let first = declarations
        .iter_mut()
        .find(|declaration| declaration["n"] == "foo")
        .unwrap();
    let skipped = first["c"][0].as_str().unwrap().to_string();
    first["c"][0] = json!("later");
    let read = read_back(&json.to_string());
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
    super::read(text.as_bytes(), &mut unmetered())
}

#[test]
fn integers_are_exact_whatever_their_size() {
    let mut natural = String::from("0");
    crate::facts::codec::numbers::numeral((1 << 64) + 1, &mut natural);
    let text = format!(
        r#"{{"spec":"micro-sbom","version":1,"w":["k0"],"e":[{{"c":["word",{{"type":"json"}}],"n":"test.json"}},{{"c":["word",{{"type":"natural"}}],"n":"test.natural"}}],"f":{{}},"g":[{{"test.json":["0",[[18446744073709551617,-18446744073709551617,1.5,1e300,{{"a":[123456789012345678901234567890]}}]]],"test.natural":"{natural}"}}]}}"#
    );
    let written = text_of(&read_back(&text));
    for integer in [
        "18446744073709551617",
        "-18446744073709551617",
        "123456789012345678901234567890",
    ] {
        assert!(written.contains(integer), "{written}");
    }
    assert!(written.contains(&natural[1..]), "{written}");
    assert_eq!(text_of(&read_back(&written)), written);
    let numbered = r#"{"spec":"micro-sbom","version":1,"w":["k0"],"e":[{"c":["word",{"type":"string"}],"n":"test.held"}],"f":{},"g":[{"test.held":["0",[18446744073709551617]]}]}"#;
    assert!(read_text(numbered).is_err());
}

#[test]
fn malformed_texts_are_refused_before_marking_integers() {
    for text in [
        r#"{"v":["abc"#,
        r#"{"v":["abc\"#,
        r#"{"v":"\"#,
        "]",
        "}{",
        r#"{"g":[18446744073709551617]]}"#,
        r#"{"g":[18446744073709551617,"x"#,
        r#"{"g":[1]}]"#,
    ] {
        assert!(read_text(text).is_err(), "{text}");
    }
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
    let listed = |column: &str| {
        format!(
            r##"{{"spec":"micro-sbom","version":1,"w":["k0"],"e":[{{"c":[{column}],"n":"test.held"}}],"f":{{}},"g":[{{"#":["0"],"test.held":[0,"0"]}}]}}"##
        )
    };
    let good = held("011", "02", "35", r#"0,"b",0"#);
    assert!(read_text(&text("1", declaration, &good)).is_ok());
    let counted = good.replacen("{", "[3,{", 1).replacen("]]}]", "]]}]]", 1);
    assert!(read_text(&text("1", declaration, &counted)).is_ok());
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
        listed(r#"{"type":"natural"}"#),
        listed(r#""word""#),
    ] {
        assert!(read_text(&wrong).is_err(), "{wrong}");
    }
}

/// What a group reaches, found apart from the codec.
fn reached(depends_on: &[Vec<usize>], direct: &[usize], replaced: &[(usize, usize)]) -> Vec<usize> {
    let mut seen = vec![false; depends_on.len()];
    let mut stack = Vec::new();
    let mut push = |node: usize, stack: &mut Vec<usize>| {
        let to: Vec<usize> = replaced
            .iter()
            .filter(|(from, _)| *from == node)
            .map(|&(_, to)| to)
            .collect();
        for node in if to.is_empty() { vec![node] } else { to } {
            if !seen[node] {
                seen[node] = true;
                stack.push(node);
            }
        }
    };
    for &node in direct {
        push(node, &mut stack);
    }
    while let Some(node) = stack.pop() {
        for &child in &depends_on[node] {
            push(child, &mut stack);
        }
    }
    (0..depends_on.len()).filter(|&node| seen[node]).collect()
}

#[test]
fn positions_expand_to_the_facts_they_stand_for() {
    use crate::facts::predicates::UNREACHED;
    use crate::testing::Random;
    let mut used = std::collections::BTreeSet::new();
    for seed in 1..=120u64 {
        let mut random = Random(seed * 2_654_435_761);
        let count = 2 + random.index(90);
        let mut builder = Builder::new(&mut unmetered());
        let nodes: Vec<_> = (0..count)
            .map(|at| {
                let node = builder.dependency().unwrap();
                let word = builder.word(&format!("p{}", at % (1 + count / 2))).unwrap();
                if seed % 3 > 0 || at % 7 != 3 {
                    builder
                        .define(PACKAGE, &[Term::Node(node), Term::Word(word)])
                        .unwrap();
                }
                node
            })
            .collect();
        let depends_on: Vec<Vec<usize>> = (0..count)
            .map(|_| match random.index(4) {
                0 => (0..1 + random.index(2))
                    .map(|_| random.index(count))
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        for (at, children) in depends_on.iter().enumerate() {
            for &child in children {
                builder
                    .define(
                        DEPENDS_ON,
                        &[Term::Node(nodes[at]), Term::Node(nodes[child])],
                    )
                    .unwrap();
            }
        }
        let mut groups = Vec::new();
        for at in 0..1 + random.index(3) {
            let group = builder.group().unwrap();
            let name = builder.word(&format!("g{at}")).unwrap();
            builder
                .define(NAME, &[Term::Node(group), Term::Word(name)])
                .unwrap();
            let direct: Vec<usize> = (0..1 + random.index(8))
                .map(|_| random.index(count))
                .collect();
            for &node in &direct {
                builder
                    .define(DIRECT, &[Term::Node(group), Term::Node(nodes[node])])
                    .unwrap();
            }
            let replaced: Vec<(usize, usize)> = match random.index(3) {
                0 => vec![(random.index(count), random.index(count))],
                _ => Vec::new(),
            };
            for &(from, to) in &replaced {
                builder
                    .define(
                        crate::facts::predicates::REPLACED,
                        &[
                            Term::Node(group),
                            Term::Node(nodes[from]),
                            Term::Node(nodes[to]),
                        ],
                    )
                    .unwrap();
            }
            groups.push((group, reached(&depends_on, &direct, &replaced)));
        }
        let string = json!({"type": "string"});
        let license = builder
            .declare("test.license", &[Sort::Word], Some(&string), &[])
            .unwrap();
        let range = builder
            .declare(
                "test.range",
                &[Sort::Workspace, Sort::Word, Sort::Dependency],
                Some(&string),
                &[],
            )
            .unwrap();
        let note = builder
            .declare(
                "test.note",
                &[Sort::Workspace, Sort::Word, Sort::Dependency],
                Some(&json!({"type": "natural"})),
                &[],
            )
            .unwrap();
        let used_by = builder
            .declare(
                "test.use",
                &[Sort::Workspace, Sort::Word, Sort::Group, Sort::Dependency],
                Some(&string),
                &[],
            )
            .unwrap();
        let keys = [builder.word("m0").unwrap(), builder.word("m1").unwrap()];
        let packages: Vec<_> = (0..count)
            .map(|at| builder.word(&format!("p{}", at % (1 + count / 2))).unwrap())
            .collect();
        let notes = random.index(2) == 0;
        let mut graph = builder.graph();
        for _ in 0..1 + random.index(2) {
            let workspace = graph.workspace();
            let mut member_reach: Vec<Vec<usize>> = vec![Vec::new(); 2];
            for (group, reach) in &groups {
                let key = random.index(2);
                graph
                    .state(
                        GROUP,
                        &[
                            Term::Workspace(workspace),
                            Term::Word(keys[key]),
                            Term::Node(*group),
                        ],
                    )
                    .unwrap();
                member_reach[key].extend(reach);
                for &node in reach {
                    if random.index(2) == 0 {
                        let value = json!(format!("r{}", random.index(3)));
                        graph
                            .state(
                                used_by,
                                &[
                                    Term::Workspace(workspace),
                                    Term::Word(keys[key]),
                                    Term::Node(*group),
                                    Term::Node(nodes[node]),
                                    Term::Value(&value),
                                ],
                            )
                            .unwrap();
                    }
                }
            }
            let unreached: Vec<usize> = (0..random.index(3)).map(|_| random.index(count)).collect();
            for &node in &unreached {
                graph
                    .state(
                        UNREACHED,
                        &[Term::Workspace(workspace), Term::Node(nodes[node])],
                    )
                    .unwrap();
            }
            for (key, reach) in member_reach.iter().enumerate() {
                for &node in reach.iter().chain(&unreached) {
                    let mut state = |predicate, value: &serde_json::Value| {
                        let terms = [
                            Term::Workspace(workspace),
                            Term::Word(keys[key]),
                            Term::Node(nodes[node]),
                            Term::Value(value),
                        ];
                        graph.state(predicate, &terms).unwrap();
                    };
                    if random.index(3) > 0 {
                        state(range, &json!(format!("^{}", random.index(4))));
                    }
                    if notes && random.index(3) == 0 {
                        state(note, &json!(random.index(5)));
                    }
                }
                for &node in reach.iter().chain(&unreached) {
                    if random.index(2) == 0 {
                        let value = json!(["MIT", "ISC"][random.index(2)]);
                        graph
                            .state(license, &[Term::Word(packages[node]), Term::Value(&value)])
                            .unwrap();
                    }
                }
            }
            if random.index(4) == 0 {
                let value = json!("outside");
                graph
                    .state(license, &[Term::Word(keys[0]), Term::Value(&value)])
                    .unwrap();
            }
        }
        let document = builder.finish(&mut unmetered()).unwrap();
        let text = text_of(&document);
        let read = read_back(&text);
        assert_eq!(shape(&read), shape(&document), "seed {seed}: {text}");
        assert_eq!(text_of(&read), text, "seed {seed}");
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        for graph in json["g"].as_array().unwrap() {
            for (key, relation) in graph.as_object().unwrap() {
                let marked = |value: &serde_json::Value| {
                    value.as_str().is_some_and(|text| text.starts_with('&'))
                };
                let lists = relation.as_array().map_or(&[][..], Vec::as_slice);
                if marked(relation) || lists.iter().any(marked) {
                    used.insert(key.clone());
                }
            }
        }
    }
    assert_eq!(
        used.into_iter().collect::<Vec<_>>(),
        ["#", "test.license", "test.range", "test.use"]
    );
}

#[test]
fn positions_are_refused_where_no_universe_holds_them() {
    let text = text_of(&sample());
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["g"][1]["#"], json!(["0.611"]), "{text}");
    let marked = |path: &[&str], numbers: &str| {
        let mut json = json.clone();
        let mut at = &mut json;
        for step in path {
            at = match step.parse::<usize>() {
                Ok(index) => &mut at[index],
                Err(_) => &mut at[*step],
            };
        }
        *at = json!(numbers);
        json.to_string()
    };
    let mut good = json.clone();
    good["g"][1]["#"][0] = json!("&0.611");
    assert!(read_text(&good.to_string()).is_ok());
    for wrong in [
        marked(&["f", "p"], "&00"),
        marked(&["g", "1", "t"], "&2"),
        marked(&["g", "1", "#", "0"], "&0.61v"),
    ] {
        assert!(read_text(&wrong).is_err(), "{wrong}");
    }
}

fn spec_example() -> Document {
    use crate::facts::predicates::{
        DECLARED_AT, DEFINED_AT, ENVIRONMENT, GENERATED_BY, MODULE, REPLACED, SOURCE, TOOL,
    };
    let mut builder = Builder::new(&mut unmetered());
    let maven = |name: &str| format!("pkg:maven/{name}?type=jar");
    let package = |builder: &mut Builder, name: &str| {
        let node = builder.dependency().unwrap();
        let word = builder.word(&maven(name)).unwrap();
        builder
            .define(PACKAGE, &[Term::Node(node), Term::Word(word)])
            .unwrap();
        node
    };
    let failureaccess_1 = package(&mut builder, "com.google.guava/failureaccess@1.0.1");
    let failureaccess_2 = package(&mut builder, "com.google.guava/failureaccess@1.0.2");
    let guava_1 = package(&mut builder, "com.google.guava/guava@33.0.0-jre");
    let guava_2 = package(&mut builder, "com.google.guava/guava@33.0.0-jre");
    let jimfs = package(&mut builder, "com.google.jimfs/jimfs@1.3.0");
    let module = builder.dependency().unwrap();
    let a = builder.word("org.example:a").unwrap();
    let b = builder.word("org.example:b").unwrap();
    let parent = builder.word("org.example:parent").unwrap();
    builder
        .define(MODULE, &[Term::Node(module), Term::Word(a)])
        .unwrap();
    for (from, to) in [
        (guava_1, failureaccess_1),
        (guava_2, failureaccess_2),
        (jimfs, guava_2),
        (module, guava_2),
    ] {
        builder
            .define(DEPENDS_ON, &[Term::Node(from), Term::Node(to)])
            .unwrap();
    }
    let group = |builder: &mut Builder, name: &str, direct: &[crate::facts::BNode]| {
        let group = builder.group().unwrap();
        let name = builder.word(name).unwrap();
        builder
            .define(NAME, &[Term::Node(group), Term::Word(name)])
            .unwrap();
        for &node in direct {
            builder
                .define(DIRECT, &[Term::Node(group), Term::Node(node)])
                .unwrap();
        }
        group
    };
    let a_main = group(&mut builder, "main", &[guava_2]);
    let a_test = group(&mut builder, "test", &[guava_2]);
    let b_main = group(&mut builder, "main", &[jimfs, module]);
    builder
        .define(
            REPLACED,
            &[Term::Node(b_main), Term::Node(guava_2), Term::Node(guava_1)],
        )
        .unwrap();
    let tool = builder.word("maven").unwrap();
    let source = builder.word("pom.xml").unwrap();
    let a_package = builder.word("pkg:maven/org.example/a@1.0").unwrap();
    let mut graph = builder.graph();
    let workspace = graph.workspace();
    let w = Term::Workspace;
    graph.state(TOOL, &[Term::Word(tool)]).unwrap();
    graph.state(SOURCE, &[Term::Word(source)]).unwrap();
    graph
        .state(
            GENERATED_BY,
            &[Term::Value(
                &json!({"name": "example-tool", "version": "1.0.0"}),
            )],
        )
        .unwrap();
    graph
        .state(ROOT, &[w(workspace), Term::Word(parent)])
        .unwrap();
    for key in [a, b, parent] {
        graph
            .state(MEMBER, &[w(workspace), Term::Word(key)])
            .unwrap();
    }
    graph
        .state(
            MEMBER_PACKAGE,
            &[w(workspace), Term::Word(a), Term::Word(a_package)],
        )
        .unwrap();
    for (key, group) in [(a, a_main), (a, a_test), (b, b_main)] {
        graph
            .state(GROUP, &[w(workspace), Term::Word(key), Term::Node(group)])
            .unwrap();
    }
    graph
        .state(
            ENVIRONMENT,
            &[
                w(workspace),
                Term::Value(&json!({"java": "21.0.3", "maven": "3.9.9"})),
            ],
        )
        .unwrap();
    for (key, file) in [(a, "a/pom.xml"), (b, "b/pom.xml"), (parent, "pom.xml")] {
        graph
            .state(
                DEFINED_AT,
                &[
                    w(workspace),
                    Term::Word(key),
                    Term::Value(&json!({"file": file})),
                ],
            )
            .unwrap();
    }
    graph
        .state(
            DECLARED_AT,
            &[
                w(workspace),
                Term::Word(a),
                Term::Node(guava_2),
                Term::Value(&json!({"file": "a/pom.xml", "start": 812, "end": 961})),
            ],
        )
        .unwrap();
    builder.finish(&mut unmetered()).unwrap()
}

#[test]
fn the_spec_shows_its_example_as_written() {
    let spec = include_str!("../../../../../docs/micro-sbom.md");
    let example = spec
        .split("## 10. Example")
        .nth(1)
        .and_then(|section| section.split("```json\n").nth(1))
        .and_then(|block| block.split("\n```").next())
        .expect("§10 shows a document");
    let shown: String = example.lines().map(str::trim_start).collect();
    let text = text_of(&spec_example());
    assert_eq!(shown, text);
    assert_eq!(shape(&read_back(&text)), shape(&spec_example()));
}

fn read_metered(text: &str, budget: f64, memory_limit: f64) -> crate::work::Done<Document> {
    let mut work = crate::work::Work::new(
        "test",
        &crate::work::Meter {
            budget,
            time_limit_ms: f64::INFINITY,
            memory_limit,
            asked: std::time::Instant::now(),
        },
    );
    super::read(text.as_bytes(), &mut work)
}

fn refused_for(read: crate::work::Done<Document>, budget: crate::work::Budget) -> bool {
    matches!(read, Err(crate::work::Fail::Budget { budget: found, .. }) if found == budget)
}

/// `rows` of two columns as a `Numbers` string after `marker`.
fn pairs(marker: Option<char>, rows: &[[u128; 2]]) -> String {
    let mut out = String::new();
    super::numbers::tuples_json(
        marker,
        rows.len(),
        2,
        |at, column| rows[at][column],
        &mut out,
    );
    out
}

#[test]
fn positions_cost_the_walks_they_take() {
    let (dependencies, groups) = (2000u128, 2000u128);
    let depends_on: Vec<[u128; 2]> = (1..=dependencies).map(|child| [0, child]).collect();
    let packages: Vec<[u128; 2]> = (0..=dependencies).map(|node| [node, 0]).collect();
    let direct: Vec<[u128; 2]> = (0..groups).map(|group| [group, 0]).collect();
    let text = format!(
        r#"{{"spec":"micro-sbom","version":1,"w":["a"],"e":[{{"c":["group","dependency"],"n":"test.uses"}}],"f":{{"d":{},"i":{},"p":{}}},"g":[{{"test.uses":{}}}]}}"#,
        pairs(None, &depends_on),
        pairs(None, &direct),
        pairs(None, &packages),
        pairs(Some('&'), &direct),
    );
    assert!(refused_for(
        read_metered(&text, 1e6, f64::INFINITY),
        crate::work::Budget::Steps
    ));
    let read = read_metered(&text, f64::INFINITY, 64e6).unwrap();
    assert_eq!(text_of(&read), text_of(&read_back(&text_of(&read))));
}

#[test]
fn counts_past_memory_are_refused_not_panics() {
    let object = r#"{"spec":"micro-sbom","version":1,"w":[],"f":{},"g":[{"generatedBy":["",[2305843009213693952,{}]]}]}"#;
    assert!(read_text(object).is_err());
    let mut run = String::new();
    super::numbers::numeral(1 << 59, &mut run);
    let runs = format!(
        r#"{{"spec":"micro-sbom","version":1,"w":["a"],"f":{{}},"g":[{{"t":"0.{run}"}}]}}"#
    );
    assert!(read_text(&runs).is_err());
    let unled = runs.replace("\"0.", "\".");
    let read = read_metered(&unled, f64::INFINITY, 1e6);
    assert!(read.is_err() && !refused_for(read, crate::work::Budget::Memory));
    let units = format!(
        r#"{{"spec":"micro-sbom","version":1,"w":["a"],"e":[{{"c":["word",{{"type":"list","items":{{"type":"true"}}}}],"n":"test.units"}}],"f":{{}},"g":[{{"test.units":["0",["{run}",""]]}}]}}"#
    );
    assert!(read_text(&units).is_err());
}

#[test]
fn every_number_read_is_charged() {
    let numerals = "0".repeat(200_000);
    let text = format!(
        r#"{{"spec":"micro-sbom","version":1,"w":["a"],"f":{{}},"g":[{{"t":"0{numerals}"}}]}}"#
    );
    assert!(refused_for(
        read_metered(&text, f64::INFINITY, 1e6),
        crate::work::Budget::Memory
    ));
    read_metered(&text, f64::INFINITY, 16e6).unwrap();
}

/// Types `t0` … `t{count-1}`, each a list of the next, the last a string,
/// declared from the last back so each follows what it uses.
fn type_chain(count: usize) -> Vec<String> {
    (0..count)
        .map(|back| {
            let name = count - 1 - back;
            match back {
                0 => format!(r#"{{"n":"t{name}","v":{{"type":"string"}}}}"#),
                _ => format!(
                    r#"{{"n":"t{name}","u":[{}],"v":{{"items":{{"ref":"t{}"}},"type":"list"}}}}"#,
                    back - 1,
                    name + 1
                ),
            }
        })
        .collect()
}

fn chained(declarations: &[String], uses: usize) -> String {
    format!(
        r#"{{"spec":"micro-sbom","version":1,"w":["a"],"e":[{},{{"c":["word",{{"ref":"t0"}}],"n":"test.chain","u":[{uses}]}}],"f":{{}},"g":[{{"test.chain":["0",["0",""]]}}]}}"#,
        declarations.join(",")
    )
}

#[test]
fn long_type_chains_write_in_the_order_they_use() {
    let count = 300;
    let text = chained(&type_chain(count), count - 1);
    assert_eq!(text_of(&read_back(&text)), text);
}

#[test]
fn declarations_read_in_any_order() {
    let count = 300;
    let forward = chained(&type_chain(count), count - 1);
    let reversed: Vec<String> = type_chain(count)
        .into_iter()
        .rev()
        .enumerate()
        .map(|(at, declaration)| match at + 1 < count {
            true => declaration.replace(
                &format!(r#""u":[{}]"#, count - 2 - at),
                &format!(r#""u":[{}]"#, at + 1),
            ),
            false => declaration,
        })
        .collect();
    let read = read_back(&chained(&reversed, 0));
    assert!(read.skipped().is_empty());
    assert_eq!(shape(&read), shape(&read_back(&forward)));
    assert_eq!(text_of(&read), forward);
}

#[test]
fn members_a_reader_does_not_know_are_listed() {
    let text = r#"{"spec":"micro-sbom","version":1,"w":["a"],"e":[{"c":["word",{"properties":{"name":{"type":"string"},"tags":{"items":{"properties":{"k":{"type":"string"}},"required":["k"],"type":"object"},"type":"list"}},"required":["name"],"type":"object"}],"later":1,"n":"test.held"}],"f":{},"g":[{"test.held":["0",{"later":["x"],"name":["n"],"tags":["",["1",{"k":["k"],"more":["m"]}]]}]}]}"#;
    let read = read_back(text);
    let skipped: Vec<&str> = read.skipped().iter().map(|skipped| &*skipped.at).collect();
    assert_eq!(
        skipped,
        [
            "e.0.later",
            "g.0.test.held.1.later",
            "g.0.test.held.1.tags.1.1.more"
        ]
    );
}
