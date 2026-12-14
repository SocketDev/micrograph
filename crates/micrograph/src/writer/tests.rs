use std::collections::BTreeSet;
use std::sync::Arc;
use std::thread;

use serde_json::json;

use crate::facts::predicates::{
    DECLARED_AT, DEPENDS_ON, DIRECT, GROUP, INCOMPLETE, MEMBER, MEMBER_PACKAGE, MODULE, NAME,
    PACKAGE, REPLACED, ROOT, TOOL, UNREACHED, UNRESOLVED,
};
use crate::facts::{Document, PredicateId, Values};
use crate::memory::Memory;
use crate::util::bytes::{HeapBytes, shared_bytes};
use crate::work::{Done, Fail};
use crate::writer::{Shape, Statements, Tag, WorkspaceInput, Writer};

/// A workspace input built by name.
#[derive(Default)]
struct Input(WorkspaceInput);

impl Input {
    fn word(&mut self, text: &str) -> u32 {
        self.0.words.push(text.into());
        self.0.words.len() as u32 - 1
    }

    fn dependency(&mut self, id: &str) -> u32 {
        let word = self.word(id);
        self.0.entries.push(word as i32);
        self.0.entry_flags.push(0);
        self.0.entries.len() as u32 - 1
    }

    fn member(&mut self, key: &str) -> u32 {
        let word = self.word(key);
        self.0.members.push(word);
        self.0.members.len() as u32 - 1
    }

    fn module(&mut self, member: u32) -> u32 {
        self.0.entries.push(!(member as i32));
        self.0.entry_flags.push(0);
        self.0.entries.len() as u32 - 1
    }

    fn group(&mut self, member: u32, name: &str, direct: &[u32]) -> u32 {
        let word = self.word(name);
        self.0.groups.extend([member, word]);
        self.0.group_flags.push(0);
        let group = self.0.group_flags.len() as u32 - 1;
        for &entry in direct {
            self.0.direct.extend([group, entry]);
        }
        group
    }

    fn depends_on(&mut self, parent: u32, children: &[u32]) {
        for &child in children {
            self.0.depends_on.extend([parent, child]);
        }
    }

    fn state(
        &mut self,
        predicate: PredicateId,
        shape: Shape,
        a: u32,
        b: u32,
        value: Option<serde_json::Value>,
    ) {
        let taken = u32::from(value.is_some());
        if let Some(value) = value {
            self.0.statements.value(&value.to_string());
        }
        self.0
            .statements
            .rows
            .extend([predicate, shape as u32, a, b, taken]);
    }

    fn terms(&mut self, predicate: PredicateId, terms: &[[u32; 3]], values: &[serde_json::Value]) {
        stated(&mut self.0.statements, predicate, terms, values);
    }
}

fn stated(
    statements: &mut Statements,
    predicate: PredicateId,
    terms: &[[u32; 3]],
    values: &[serde_json::Value],
) {
    let start = statements.terms.len() as u32 / 3;
    statements.terms.extend(terms.iter().flatten());
    for value in values {
        statements.value(&value.to_string());
    }
    statements.rows.extend([
        predicate,
        Shape::Terms as u32,
        start,
        terms.len() as u32,
        values.len() as u32,
    ]);
}

fn word(at: u32) -> [u32; 3] {
    [Tag::Word as u32, at, 0]
}

const WORKSPACE: [u32; 3] = [Tag::Workspace as u32, 0, 0];

fn group(at: u32) -> [u32; 3] {
    [Tag::Group as u32, at, 0]
}

fn of_member(member: u32, entry: u32) -> [u32; 3] {
    [Tag::MemberDependency as u32, member, entry]
}

fn of_group(group: u32, entry: u32) -> [u32; 3] {
    [Tag::GroupDependency as u32, group, entry]
}

fn declare(declarations: serde_json::Value) -> Done<(Writer, Vec<PredicateId>)> {
    Writer::new(&declarations.to_string(), Memory::new(f64::INFINITY))
}

fn xy() -> [String; 2] {
    ["x".into(), "y".into()]
}

fn declared() -> (Writer, Vec<PredicateId>) {
    declare(json!([
        ["test.scope", {"context": ["workspace", "word", "group", "dependency"], "value": {"type": "string"}}],
        ["test.at", {"context": ["workspace", "word", "dependency"], "value": {"type": "string"}}],
        ["test.registry", {"context": ["word"], "value": {"type": "string"}}],
    ]))
    .unwrap()
}

fn facts(document: &Document, graph: Option<usize>, predicate: PredicateId) -> BTreeSet<String> {
    let text = |sorts: &[crate::facts::Sort], tuple: &[u32]| -> String {
        sorts
            .iter()
            .zip(tuple)
            .map(|(sort, &number)| match sort {
                crate::facts::Sort::Word => document.words().get(number).to_string(),
                crate::facts::Sort::Value(_) => document.values().canonical(number),
                _ => number.to_string(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    let sorts = document.predicates()[predicate as usize].columns.clone();
    let relation = match graph {
        None => Some(document.define(predicate)),
        Some(at) => document.graph(at).relation(predicate),
    };
    let mut found = BTreeSet::new();
    if let Some(relation) = relation {
        document.each_fact(relation, |tuple| {
            found.insert(text(&sorts, tuple));
        });
    }
    found
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|item| item.to_string()).collect()
}

fn bytes(document: &Document) -> Vec<u8> {
    let mut text = Vec::new();
    document
        .write(&mut text, &mut crate::work::unmetered())
        .unwrap();
    text
}

#[test]
fn a_project_becomes_its_facts() {
    let (writer, _) = declared();
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut input = Input::default();
    let [alpha, beta, gamma] =
        ["alpha@1.0.0", "beta@2.0.0", "gamma@3.0.0"].map(|id| input.dependency(id));
    input.depends_on(alpha, &[gamma]);
    input.depends_on(beta, &[gamma]);
    let project = input.member(".");
    input.0.roots.push(project);
    input.group(project, "main", &[alpha, beta]);
    assert!(writer.commit(producer, input.0).unwrap().is_empty());
    let document = writer.finish().unwrap().document;
    assert_eq!(
        facts(&document, None, PACKAGE),
        set(&["0 alpha@1.0.0", "1 beta@2.0.0", "2 gamma@3.0.0"])
    );
    assert_eq!(facts(&document, None, DEPENDS_ON), set(&["0 2", "1 2"]));
    assert_eq!(facts(&document, None, DIRECT), set(&["3 0", "3 1"]));
    assert_eq!(facts(&document, Some(0), MEMBER), set(&["0 ."]));
    assert_eq!(facts(&document, Some(0), ROOT), set(&["0 ."]));
    assert_eq!(facts(&document, Some(0), GROUP), set(&["0 . 3"]));
    assert!(facts(&document, Some(0), UNREACHED).is_empty());
}

#[test]
fn members_resolved_apart_are_replacements() {
    let (writer, _) = declared();
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut input = Input::default();
    let [alpha, beta, gamma1] =
        ["alpha@1.0.0", "beta@2.0.0", "gamma@1.0.0"].map(|id| input.dependency(id));
    input.depends_on(alpha, &[beta]);
    input.depends_on(beta, &[gamma1]);
    let [lib_alpha, lib_beta, gamma2] =
        ["alpha@1.0.0", "beta@2.0.0", "gamma@2.0.0"].map(|id| input.dependency(id));
    input.depends_on(lib_alpha, &[lib_beta]);
    input.depends_on(lib_beta, &[gamma2]);
    for key in ["app", "cli"] {
        let member = input.member(key);
        input.group(member, "main", &[alpha]);
    }
    let lib = input.member("lib");
    input.group(lib, "main", &[lib_alpha]);
    assert!(writer.commit(producer, input.0).unwrap().is_empty());
    let document = writer.finish().unwrap().document;
    assert_eq!(document.groups(), 2);
    assert_eq!(facts(&document, None, REPLACED).len(), 1);
    assert_eq!(facts(&document, None, NAME), set(&["5 main", "6 main"]));
    assert_eq!(facts(&document, None, PACKAGE).len(), 5);
}

#[test]
fn cycles_members_and_flags_reach_the_facts() {
    let (writer, _) = declared();
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut input = Input::default();
    let lib = input.member("lib");
    let app = input.member("app");
    let [alpha, beta] = ["alpha@1.0.0", "beta@2.0.0"].map(|id| input.dependency(id));
    input.depends_on(alpha, &[beta]);
    input.depends_on(beta, &[alpha]);
    input.0.entry_flags[beta as usize] = 1;
    let uses_lib = input.module(lib);
    input.depends_on(uses_lib, &[alpha]);
    input.group(app, "main", &[uses_lib]);
    input.group(lib, "main", &[alpha]);
    let orphan = input.dependency("orphan@1.0.0");
    let _ = orphan;
    assert!(writer.commit(producer, input.0).unwrap().is_empty());
    let document = writer.finish().unwrap().document;
    assert_eq!(facts(&document, None, MODULE).len(), 1);
    assert_eq!(facts(&document, None, UNRESOLVED).len(), 1);
    assert_eq!(facts(&document, Some(0), UNREACHED).len(), 1);
    let cyclic = facts(&document, None, DEPENDS_ON);
    assert!(cyclic.len() >= 3, "{cyclic:?}");
}

#[test]
fn a_reference_naming_nothing_is_reported_and_the_rest_stated() {
    let (writer, ids) = declared();
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut input = Input::default();
    let [alpha, beta] = ["alpha@1.0.0", "beta@2.0.0"].map(|id| input.dependency(id));
    let app = input.member("app");
    let main = input.group(app, "main", &[alpha]);
    input.state(ids[0], Shape::GroupDependency, main, beta, Some(json!("x")));
    input.state(
        ids[0],
        Shape::GroupDependency,
        main,
        alpha,
        Some(json!("y")),
    );
    input.state(ids[1], Shape::MemberDependency, app, beta, Some(json!("z")));
    let unnamed = writer.commit(producer, input.0).unwrap();
    assert_eq!(
        unnamed,
        [
            "test.scope: Group main of member app reaches no entry 1 (beta@2.0.0)",
            "test.at: Member app reaches no entry 1 (beta@2.0.0)"
        ]
    );
    let document = writer.finish().unwrap().document;
    assert_eq!(facts(&document, Some(0), ids[0]), set(&["0 app 2 0 \"y\""]));
}

#[test]
fn a_statement_at_a_group_covers_its_dependencies() {
    let (writer, ids) = declared();
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut input = Input::default();
    let [alpha, beta] = ["alpha@1.0.0", "beta@2.0.0"].map(|id| input.dependency(id));
    input.depends_on(alpha, &[beta]);
    let app = input.member("app");
    let main = input.group(app, "main", &[alpha]);
    input.state(ids[0], Shape::Group, main, 0, Some(json!("test")));
    input.state(
        ids[1],
        Shape::MemberDependency,
        app,
        beta,
        Some(json!("lock")),
    );
    writer.commit(producer, input.0).unwrap();
    let mut packages = Statements::default();
    packages.value("\"npm\"");
    packages.rows.extend([ids[2], Shape::One as u32, 0, 0, 1]);
    writer
        .state(producer, &["alpha@1.0.0".into()], &packages)
        .unwrap();
    let document = writer.finish().unwrap().document;
    let relation = document.graph(0).relation(ids[0]).unwrap();
    assert!(relation.covered().is_some());
    assert_eq!(
        facts(&document, Some(0), ids[0]),
        set(&["0 app 2 0 \"test\"", "0 app 2 1 \"test\""])
    );
    assert_eq!(
        facts(&document, Some(0), ids[1]),
        set(&["0 app 1 \"lock\""])
    );
    assert_eq!(
        facts(&document, Some(0), ids[2]),
        set(&["alpha@1.0.0 \"npm\""])
    );
}

fn workspace(seed: u32) -> WorkspaceInput {
    let mut input = Input::default();
    let entries: Vec<u32> = (0..20)
        .map(|at| input.dependency(&format!("p{}@1.0.{}", (at * 7 + seed) % 11, at % 3)))
        .collect();
    for (at, &entry) in entries.iter().enumerate() {
        let children: Vec<u32> = entries
            .iter()
            .enumerate()
            .filter(|&(child, _)| (child * 13 + at * 5 + seed as usize).is_multiple_of(9))
            .map(|(_, &child)| child)
            .collect();
        input.depends_on(entry, &children);
    }
    for key in 0..3 {
        let member = input.member(&format!("m{key}"));
        input.group(member, "main", &[entries[(key * 3 + seed as usize) % 20]]);
        input.group(member, "test", &[entries[(key * 5 + 1) % 20]]);
    }
    input.0
}

#[test]
fn producers_commit_at_once_as_they_would_in_turn() {
    let one_by_one = {
        let (writer, _) = declared();
        for seed in 0..8 {
            let producer = writer.producer(&[format!("tool{seed}")], &[], &[]).unwrap();
            for part in 0..3 {
                writer.commit(producer, workspace(seed * 3 + part)).unwrap();
            }
        }
        bytes(&writer.finish().unwrap().document)
    };
    let (writer, _) = declared();
    let writer = Arc::new(writer);
    let producers: Vec<u32> = (0..8)
        .map(|seed| writer.producer(&[format!("tool{seed}")], &[], &[]).unwrap())
        .collect();
    let threads: Vec<_> = producers
        .into_iter()
        .rev()
        .map(|producer| {
            let writer = writer.clone();
            thread::spawn(move || {
                for part in 0..3 {
                    writer
                        .commit(producer, workspace(producer * 3 + part))
                        .unwrap();
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let writer = Arc::into_inner(writer).unwrap();
    assert_eq!(bytes(&writer.finish().unwrap().document), one_by_one);
}

fn hidden(stated: bool) -> crate::writer::Built {
    let (writer, ids) = declare(json!([
        ["test.hidden", {"context": ["word"], "value": {"type": "string"}, "written": false}],
    ]))
    .unwrap();
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut input = Input::default();
    let alpha = input.dependency("alpha@1.0.0");
    let app = input.member("app");
    input.group(app, "main", &[alpha]);
    writer.commit(producer, input.0).unwrap();
    if stated {
        let mut packages = Statements::default();
        packages.value("\"kept\"");
        packages.rows.extend([ids[0], Shape::One as u32, 0, 0, 1]);
        writer
            .state(producer, &["only-hidden@1.0.0".into()], &packages)
            .unwrap();
    }
    writer.finish().unwrap()
}

#[test]
fn an_unwritten_predicate_is_held_and_left_out_of_the_text() {
    let built = hidden(true);
    let id = built
        .document
        .predicates()
        .iter()
        .position(|predicate| &*predicate.name == "test.hidden")
        .unwrap() as PredicateId;
    assert_eq!(
        facts(&built.document, Some(0), id),
        set(&["only-hidden@1.0.0 \"kept\""])
    );
    let text = |built: &crate::writer::Built| {
        let mut text = Vec::new();
        built.write(&mut text).unwrap();
        text
    };
    assert_eq!(text(&built), bytes(&hidden(false).document));
    let composed =
        crate::writer::compose_documents(&[&built, &hidden(false)], Memory::new(f64::INFINITY))
            .unwrap();
    assert_eq!(text(&composed), bytes(&hidden(false).document));
}

#[test]
fn a_refused_commit_states_nothing() {
    let (writer, ids) = declared();
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut input = Input::default();
    let alpha = input.dependency("alpha@1.0.0");
    let app = input.member("app");
    let main = input.group(app, "main", &[alpha]);
    input.state(ids[0], Shape::Group, main, 0, Some(json!(1)));
    assert!(writer.commit(producer, input.0).is_err());
    let mut refused = Input::default();
    let app = refused.member("app");
    refused.state(ids[0], Shape::One, app, 0, Some(json!("test")));
    assert!(writer.commit(producer, refused.0).is_err());
    let bad: [fn(&mut WorkspaceInput); 4] = [
        |input| input.roots.push(7),
        |input| input.member_packages.extend([7, 0]),
        |input| input.member_packages.push(0),
        |input| input.entry_flags[0] = 4,
    ];
    for bad in bad {
        let mut input = Input::default();
        let alpha = input.dependency("alpha@1.0.0");
        let app = input.member("app");
        input.group(app, "main", &[alpha]);
        bad(&mut input.0);
        assert!(writer.commit(producer, input.0).is_err());
    }
    let document = writer.finish().unwrap().document;
    assert_eq!(document.dependencies(), 0);
    assert!(facts(&document, Some(0), MEMBER).is_empty());
}

#[test]
fn a_value_text_reads_as_its_parsed_value() {
    for text in [
        r#"{"file":"a","start":1,"end":2}"#,
        r#"{"b":1,"a":[true,false,null]}"#,
        r#"[1.0,-0,0.5,-3,0,-9223372036854775808,18446744073709551615,1e3,1E20,2.5e-7]"#,
        r#""é😀\n""#,
        r#""\u00e9\ud83d\ude00\n""#,
        r#"{"a":{"":[]},"a ":{}}"#,
        r#"{"\u0061":{"":[]},"b":1,"a\n":{}}"#,
        " 7 ",
    ] {
        let mut read = Values::default();
        let id = super::json::read(&mut super::json::Reading::new(&mut read), text).unwrap();
        let mut parsed = Values::default();
        let expected = parsed.json(&serde_json::from_str(text).unwrap());
        assert_eq!(read.canonical(id), parsed.canonical(expected), "{text}");
    }
    for (text, exact) in [
        ("18446744073709551616", "18446744073709551616"),
        ("-9223372036854775809", "-9223372036854775809"),
        (
            r#"{"a\"1":[1.5,"2",123456789012345678901234567890]}"#,
            r#"{"a\"1":[1.5,"2",123456789012345678901234567890]}"#,
        ),
        ("100000000000000000000.0", "100000000000000000000"),
    ] {
        let mut read = Values::default();
        let id = super::json::read(&mut super::json::Reading::new(&mut read), text).unwrap();
        assert_eq!(read.canonical(id), exact, "{text}");
    }
    for text in [
        r#"{"b":1,"a":2,"b":"last"}"#,
        r#"[{"a":1},{"a":1,"a":1}]"#,
        r#"{"\u0061":{"":[]},"a":1}"#,
    ] {
        assert!(serde_json::from_str::<serde_json::Value>(text).is_ok());
        let mut values = Values::default();
        let mut reading = super::json::Reading::new(&mut values);
        assert!(super::json::read(&mut reading, text).is_err(), "{text}");
    }
    for text in ["", "{", "[1,]", "1 2", r#""\ud800""#, "1e400", "nul"] {
        assert!(
            serde_json::from_str::<serde_json::Value>(text).is_err(),
            "{text}"
        );
        let mut values = Values::default();
        let mut reading = super::json::Reading::new(&mut values);
        assert!(super::json::read(&mut reading, text).is_err(), "{text}");
    }
    for text in [
        r#""\ufdd0""#,
        r#"{"\uffff":1}"#,
        "\"\u{10FFFE}\"",
        "{\"\u{FDEF}\":1}",
    ] {
        let mut values = Values::default();
        let mut reading = super::json::Reading::new(&mut values);
        assert!(super::json::read(&mut reading, text).is_err(), "{text}");
    }
}

#[test]
fn a_value_out_of_its_texts_is_refused() {
    let statements = Statements {
        texts: b"\"a\"".to_vec(),
        ends: vec![3, 2, 9],
        ..Statements::default()
    };
    assert_eq!(statements.text(0).ok(), Some("\"a\""));
    assert!(statements.text(1).is_err());
    assert!(statements.text(2).is_err());
    assert!(statements.text(3).is_err());
    let trailing = Statements {
        texts: b"\"a\"\"b\"".to_vec(),
        ends: vec![3],
        ..Statements::default()
    };
    assert!(trailing.parsed().is_err());
}

fn generic() -> (Writer, Vec<PredicateId>) {
    declare(json!([
        ["test.pair", {"context": ["word", "word"], "values": [{"type": "string"}, {"type": "natural"}]}],
        ["test.node", {"context": ["workspace", ["dependency", "group"]]}],
        ["test.uses", {"context": ["dependency", "dependency"], "value": {"type": "string"}}],
        ["test.in", {"context": [["dependency", "group"], "dependency"]}],
    ]))
    .unwrap()
}

#[test]
fn terms_name_any_signature_and_values_fill_each_value_column() {
    let (writer, ids) = generic();
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut statements = Statements::default();
    stated(
        &mut statements,
        ids[0],
        &[word(0), word(1)],
        &[json!("a"), json!(3)],
    );
    writer.state(producer, &xy(), &statements).unwrap();
    let mut input = Input::default();
    let [alpha, beta] = ["alpha@1.0.0", "beta@2.0.0"].map(|id| input.dependency(id));
    input.depends_on(alpha, &[beta]);
    let app = input.member("app");
    let main = input.group(app, "main", &[alpha]);
    input.terms(ids[1], &[WORKSPACE, group(main)], &[]);
    input.terms(ids[1], &[WORKSPACE, of_member(app, beta)], &[]);
    input.terms(
        ids[2],
        &[of_member(app, alpha), of_group(main, beta)],
        &[json!("u")],
    );
    assert!(writer.commit(producer, input.0).unwrap().is_empty());
    let document = writer.finish().unwrap().document;
    assert_eq!(facts(&document, Some(0), ids[0]), set(&["x y \"a\" 3"]));
    assert_eq!(facts(&document, Some(0), ids[1]).len(), 2);
    assert_eq!(facts(&document, Some(0), ids[2]), set(&["0 1 \"u\""]));
}

#[test]
fn a_tuple_crosses_only_the_readings_it_names() {
    let (writer, ids) = generic();
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut input = Input::default();
    let [alpha, beta] = ["alpha@1.0.0", "beta@2.0.0"].map(|id| input.dependency(id));
    let app = input.member("app");
    let lib = input.member("lib");
    let main = input.group(app, "main", &[alpha]);
    input.group(lib, "main", &[beta]);
    input.terms(
        ids[2],
        &[of_member(app, alpha), of_member(lib, beta)],
        &[json!("u")],
    );
    input.terms(
        ids[2],
        &[of_member(app, alpha), of_member(app, beta)],
        &[json!("v")],
    );
    input.terms(ids[3], &[group(main), of_group(main, beta)], &[]);
    assert_eq!(
        writer.commit(producer, input.0).unwrap(),
        [
            "test.uses: Member app reaches no entry 1 (beta@2.0.0)",
            "test.in: Group main of member app reaches no entry 1 (beta@2.0.0)",
        ]
    );
    let document = writer.finish().unwrap().document;
    assert_eq!(facts(&document, Some(0), ids[2]), set(&["0 1 \"u\""]));
    assert!(facts(&document, Some(0), ids[3]).is_empty());
}

#[test]
fn terms_and_values_out_of_their_signature_are_refused() {
    let (writer, ids) = generic();
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let refused = |terms: &[[u32; 3]], values: &[serde_json::Value]| {
        let mut statements = Statements::default();
        stated(&mut statements, ids[0], terms, values);
        writer.state(producer, &xy(), &statements).is_err()
    };
    let words = [word(0), word(1)];
    let mut shifted = Statements::default();
    stated(&mut shifted, ids[0], &words, &[json!("b"), json!(5)]);
    stated(&mut shifted, ids[0], &words, &[json!(3)]);
    assert!(writer.state(producer, &xy(), &shifted).is_err());
    assert!(refused(&words, &[json!("a")]));
    assert!(refused(&words, &[json!("a"), json!(3), json!(4)]));
    assert!(refused(&words, &[json!(3), json!("a")]));
    assert!(refused(&[word(0)], &[json!("a"), json!(3)]));
    assert!(refused(&[word(0), word(2)], &[json!("a"), json!(3)]));
    assert!(refused(&[word(0), group(0)], &[json!("a"), json!(3)]));
    assert!(refused(&[word(0), [9, 0, 0]], &[json!("a"), json!(3)]));
    assert!(!refused(&words, &[json!("a"), json!(3)]));
    for terms in [
        [[Tag::Workspace as u32, 1, 0], of_member(0, 0)],
        [WORKSPACE, of_member(0, 1)],
    ] {
        let mut input = Input::default();
        let alpha = input.dependency("alpha@1.0.0");
        let app = input.member("app");
        input.group(app, "main", &[alpha]);
        input.terms(ids[1], &terms, &[]);
        assert!(writer.commit(producer, input.0).is_err());
    }
    let document = writer.finish().unwrap().document;
    assert_eq!(facts(&document, Some(0), ids[0]), set(&["x y \"a\" 3"]));
    assert!(
        declare(json!([["test.both", {"context": [], "value": {"type": "string"}, "values": []}]]))
            .is_err()
    );
}

#[test]
fn the_builders_own_predicates_are_refused_of_terms() {
    let (writer, _) = generic();
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut input = Input::default();
    let alpha = input.dependency("alpha@1.0.0");
    let app = input.member("app");
    input.group(app, "main", &[alpha]);
    let key = input.word("app");
    input.terms(
        DECLARED_AT,
        &[WORKSPACE, word(key), of_member(app, alpha)],
        &[json!({"file": "pom.xml"})],
    );
    assert!(writer.commit(producer, input.0).is_err());
    let mut input = Input::default();
    let app = input.member("app");
    let main = input.group(app, "main", &[]);
    let ghost = input.word("ghost");
    input.terms(GROUP, &[WORKSPACE, word(ghost), group(main)], &[]);
    assert!(writer.commit(producer, input.0).is_err());
}

#[test]
fn a_declared_entry_is_read_where_it_is_declared() {
    let (writer, ids) = declared();
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut input = Input::default();
    let [alpha, beta, gamma] =
        ["alpha@1.0.0", "beta@2.0.0", "gamma@3.0.0"].map(|id| input.dependency(id));
    input.depends_on(alpha, &[beta]);
    let app = input.member("app");
    let main = input.group(app, "main", &[alpha]);
    for (entry, at) in [(gamma, "g"), (alpha, "a")] {
        input.state(
            DECLARED_AT,
            Shape::MemberDependency,
            app,
            entry,
            Some(json!({"file": "pom.xml"})),
        );
        input.state(ids[1], Shape::MemberDependency, app, entry, Some(json!(at)));
    }
    input.state(
        ids[0],
        Shape::GroupDependency,
        main,
        alpha,
        Some(json!("s")),
    );
    assert!(writer.commit(producer, input.0).unwrap().is_empty());
    let document = writer.finish().unwrap().document;
    assert_eq!(facts(&document, Some(0), DECLARED_AT).len(), 2);
    let node = |text: &str| text.split(' ').rev().nth(1).unwrap().to_string();
    let at: BTreeSet<String> = facts(&document, Some(0), ids[1])
        .iter()
        .map(|fact| node(fact))
        .collect();
    let scoped: Vec<String> = facts(&document, Some(0), ids[0])
        .iter()
        .map(|fact| node(fact))
        .collect();
    assert_eq!(at.len(), 2);
    assert!(at.contains(&scoped[0]));
}

#[test]
fn flags_and_member_packages_reach_the_facts() {
    let (writer, _) = declared();
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut input = Input::default();
    let alpha = input.dependency("alpha@1.0.0");
    input.0.entry_flags[alpha as usize] = 2;
    let app = input.member("app");
    let main = input.group(app, "main", &[alpha]);
    input.0.group_flags[main as usize] = 1;
    let package = input.word("app@1.0.0");
    input.0.member_packages.extend([app, package]);
    assert!(writer.commit(producer, input.0).unwrap().is_empty());
    let document = writer.finish().unwrap().document;
    assert_eq!(facts(&document, None, INCOMPLETE).len(), 1);
    assert_eq!(facts(&document, None, UNRESOLVED).len(), 1);
    assert_eq!(
        facts(&document, Some(0), MEMBER_PACKAGE),
        set(&["0 app app@1.0.0"])
    );
}

#[test]
fn declarations_refuse_unknown_keys_and_a_type_defined_apart() {
    let refused = |declarations: serde_json::Value| declare(declarations).err().unwrap();
    let text = json!({"type": "string"});
    let number = json!({"type": "number"});
    for declarations in [
        json!([["x", {"context": ["word"], "writen": false}]]),
        json!([["t", {"value": text, "context2": []}]]),
        json!([["t", {"value": text}], ["t", {"value": number}]]),
        json!([
            ["t", {"value": text}],
            ["x", {"context": ["word"], "value": {"type": "ref", "name": "t", "value": number}}]
        ]),
        json!([
            ["x", {"context": ["word"], "value": {"type": "ref", "name": "t", "value": text}}],
            ["y", {"context": ["word"], "value": {"type": "ref", "name": "t", "value": number}}]
        ]),
    ] {
        refused(declarations);
    }
    assert!(
        declare(json!([
            ["t", {"value": text}],
            ["x", {"context": ["word"], "value": {"type": "ref", "name": "t", "value": text}}]
        ]))
        .is_ok()
    );
}

#[test]
fn words_with_a_noncharacter_are_refused() {
    let (writer, ids) = declared();
    assert!(writer.producer(&["tool\u{FDD0}".into()], &[], &[]).is_err());
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut statements = Statements::default();
    stated(&mut statements, ids[2], &[word(0)], &[json!("a")]);
    assert!(
        writer
            .state(producer, &["alpha\u{FFFE}".into()], &statements)
            .is_err()
    );
    assert!(
        writer
            .state(producer, &["alpha".into()], &statements)
            .is_ok()
    );
    let mut input = Input::default();
    input.member("app\u{FFFF}");
    assert!(writer.commit(producer, input.0).is_err());
    assert!(writer.commit(producer, Input::default().0).is_ok());
}

#[test]
fn a_column_takes_any_union_of_two_or_more_sorts() {
    assert!(declare(json!([["x", {"context": [["workspace", "word"]]}]])).is_ok());
    assert!(declare(json!([["x", {"context": [["word", "dependency", "group"]]}]])).is_ok());
    for union in [
        json!(["word"]),
        json!(["word", "word"]),
        json!(["word", "node"]),
    ] {
        assert!(declare(json!([["x", {"context": [union]}]])).is_err());
    }
}

#[test]
fn declarations_refuse_types_too_many_written_out() {
    let mut declarations = vec![json!(["t0", {"value": {"type": "string"}}])];
    for at in 1..=20 {
        let below = json!({"type": "ref", "name": format!("t{}", at - 1)});
        let value = json!({"type": "object", "properties": {"a": below, "b": below}});
        declarations.push(json!([format!("t{at}"), {"value": value}]));
    }
    let deep = json!({"context": ["word"], "value": {"type": "ref", "name": "t20"}});
    declarations.push(json!(["test.deep", deep]));
    let (writer, _) = declare(json!(declarations)).unwrap();
    let built = writer.finish().unwrap();
    let Err(Fail::Error(message)) = built.declarations() else {
        panic!("written out");
    };
    assert!(
        message.starts_with("The declarations hold more than"),
        "{message}"
    );
}

#[test]
fn a_built_in_redeclared_unwritten_or_apart_is_refused() {
    for declarations in [
        json!([["member", {"context": ["workspace", "word"], "written": false}]]),
        json!([["group", {"context": ["workspace", "word", "group"], "written": false}]]),
        json!([["x", {"context": ["word"]}], ["x", {"context": ["word"], "written": false}]]),
        json!([["x", {"context": ["word"], "written": false}], ["x", {"context": ["word"]}]]),
        json!([["member", {"context": ["workspace", "word", "word"]}]]),
        json!([["package", {"context": ["word"]}]]),
    ] {
        assert!(declare(declarations.clone()).is_err(), "{declarations}");
    }
    let (writer, ids) = declare(json!([
        ["x", {"context": ["word"], "written": false}],
        ["x", {"context": ["word"], "written": false}],
        ["member", {"context": ["workspace", "word"]}],
    ]))
    .unwrap();
    assert_eq!(ids[0], ids[1]);
    assert_eq!(ids[2], MEMBER);
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut input = Input::default();
    input.member("app");
    writer.commit(producer, input.0).unwrap();
    let built = writer.finish().unwrap();
    let mut text = Vec::new();
    built.write(&mut text).unwrap();
    let read = Document::read(&text, &mut crate::work::unmetered()).unwrap();
    assert_eq!(facts(&read, Some(0), MEMBER), set(&["0 app"]));
}

#[test]
fn declarations_that_are_no_i_json_are_refused() {
    for text in [
        r#"[["x﷐",{"context":["word"]}]]"#,
        r#"[["t﷐",{"value":{"type":"string"}}],["x",{"context":["word"],"value":{"type":"ref","name":"t﷐"}}]]"#,
        r#"[["x",{"context":["word"],"value":{"type":"enum","values":["a﷐"]}}]]"#,
        r#"[["x",{"context":["word"],"value":{"type":"object","properties":{"a﷐":{"type":"string"}}}}]]"#,
        "[[\"x\u{FDD0}\",{\"context\":[\"word\"]}]]",
        r#"[["x",{"context":["word"],"context":["word","word"]}]]"#,
    ] {
        let Err(Fail::Text(_)) = Writer::new(text, Memory::new(f64::INFINITY)) else {
            panic!("{text}");
        };
    }
    assert!(
        Writer::new(
            r#"[["x",{"context":["word"]}]]"#,
            Memory::new(f64::INFINITY)
        )
        .is_ok()
    );
}

fn round_trip(value: &str) -> Done<String> {
    let (writer, ids) = declare(json!([
        ["test.value", {"context": ["word"], "value": {"type": "json"}}],
    ]))?;
    let producer = writer.producer(&["example-tool".into()], &[], &[])?;
    let mut statements = Statements::default();
    statements.value(value);
    statements.rows.extend([ids[0], Shape::One as u32, 0, 0, 1]);
    writer.state(producer, &["alpha@1.0.0".into()], &statements)?;
    let mut text = Vec::new();
    writer.finish()?.write(&mut text)?;
    let read = Document::read(&text, &mut crate::work::unmetered())?;
    let id = read.predicate("test.value").unwrap();
    Ok(facts(&read, Some(0), id).into_iter().next().unwrap())
}

#[test]
fn an_integer_past_64_bits_is_written_as_stated() {
    for integer in [
        "18446744073709551616",
        "-9223372036854775809",
        "123456789012345678901234567890",
    ] {
        let value = format!(r#"{{"n":[{integer}]}}"#);
        assert_eq!(round_trip(&value).unwrap(), format!("alpha@1.0.0 {value}"));
    }
    let (writer, ids) = declare(json!([
        ["test.count", {"context": ["word"], "value": {"type": "natural"}}],
    ]))
    .unwrap();
    let producer = writer.producer(&[], &[], &[]).unwrap();
    let mut statements = Statements::default();
    statements.value("18446744073709551616");
    statements.rows.extend([ids[0], Shape::One as u32, 0, 0, 1]);
    writer
        .state(producer, &["alpha@1.0.0".into()], &statements)
        .unwrap();
    let document = writer.finish().unwrap().document;
    assert_eq!(
        facts(&document, Some(0), ids[0]),
        set(&["alpha@1.0.0 18446744073709551616"])
    );
}

#[test]
fn a_value_too_deep_to_write_is_refused_at_write() {
    let nested = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));
    let mut deepest = 0;
    for depth in 1..64 {
        match round_trip(&nested(depth)) {
            Ok(fact) => {
                assert_eq!(fact, format!("alpha@1.0.0 {}", nested(depth)));
                deepest = depth;
            }
            Err(fail) => {
                assert!(format!("{fail:?}").contains("deeper than 64"), "{fail:?}");
                break;
            }
        }
    }
    assert!((1..63).contains(&deepest), "{deepest}");
}

#[test]
fn a_refusal_names_the_statement_and_its_producer() {
    let (writer, ids) = declared();
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut statements = Statements::default();
    statements.value("1");
    statements.rows.extend([ids[2], Shape::One as u32, 0, 0, 1]);
    let refused = writer
        .state(producer, &["alpha@1.0.0".into()], &statements)
        .unwrap_err();
    assert_eq!(
        format!("{refused:?}"),
        format!(
            "{:?}",
            Fail::Error(
                "Producer 0 (example-tool): Package \"alpha@1.0.0\": test.registry does not take 1"
                    .into()
            )
        )
    );
    let mut input = Input::default();
    let alpha = input.dependency("alpha@1.0.0");
    let app = input.member("app");
    let main = input.group(app, "main", &[alpha]);
    input.state(ids[0], Shape::GroupDependency, main, alpha, Some(json!(2)));
    let refused = writer.commit(producer, input.0).unwrap_err();
    assert!(
        format!("{refused:?}").contains(
            "Group \\\"main\\\" of member \\\"app\\\", entry 0 (\\\"alpha@1.0.0\\\"): test.scope does not take 2"
        ),
        "{refused:?}"
    );
    let mut input = Input::default();
    input.member("app");
    input.state(ids[1], Shape::MemberDependency, 3, 0, Some(json!("a")));
    let refused = writer.commit(producer, input.0).unwrap_err();
    assert!(
        format!("{refused:?}").contains("No member 3"),
        "{refused:?}"
    );
}

#[test]
fn a_producer_is_numbered_while_a_write_holds_the_builder() {
    let (writer, ids) = declared();
    let first = writer.producer(&["first".into()], &[], &[]).unwrap();
    let held = writer.held.lock().unwrap();
    let second = writer.producer(&["second".into()], &[], &[]).unwrap();
    drop(held);
    assert_eq!((first, second), (0, 1));
    let mut statements = Statements::default();
    statements.value("\"npm\"");
    statements.rows.extend([ids[2], Shape::One as u32, 0, 0, 1]);
    writer
        .state(second, &["alpha@1.0.0".into()], &statements)
        .unwrap();
    assert!(
        writer
            .state(2, &["alpha@1.0.0".into()], &statements)
            .is_err()
    );
    let document = writer.finish().unwrap().document;
    assert_eq!(document.graphs().len(), 2);
    assert_eq!(facts(&document, Some(0), TOOL), set(&["first"]));
    assert_eq!(facts(&document, Some(1), TOOL), set(&["second"]));
    assert_eq!(
        facts(&document, Some(1), ids[2]),
        set(&["alpha@1.0.0 \"npm\""])
    );
}

#[test]
fn the_builder_and_its_documents_draw_from_their_memory_while_held() {
    let memory = Memory::new(f64::INFINITY);
    let declarations = json!([
        ["test.registry", {"context": ["word"], "value": {"type": "string"}}],
    ])
    .to_string();
    let (writer, _) = Writer::new(&declarations, memory.clone()).unwrap();
    let declared = memory.drawing().used;
    assert!(declared > 0);
    let producer = writer.producer(&["example-tool".into()], &[], &[]).unwrap();
    let mut input = Input::default();
    let alpha = input.dependency("alpha@1.0.0");
    let app = input.member("app");
    input.group(app, "main", &[alpha]);
    writer.commit(producer, input.0).unwrap();
    assert!(memory.drawing().used > declared);
    let built = writer.finish().unwrap();
    let held = memory.drawing().used;
    assert!(held > 0);
    let mut text = Vec::new();
    built.write(&mut text).unwrap();
    assert_eq!(memory.drawing().used, held);
    drop(built);
    assert_eq!(memory.drawing().used, 0);
    let read = crate::writer::read_document(&text, memory.clone()).unwrap();
    assert!(memory.drawing().used > 0);
    let composed = crate::writer::compose_documents(&[&read, &read], memory.clone()).unwrap();
    drop((read, composed));
    assert_eq!(memory.drawing().used, 0);
    let short = Memory::new(64.0);
    let Err(Fail::Budget { .. }) = crate::writer::read_document(&text, short.clone()) else {
        panic!("a read past the limit is refused");
    };
    assert!(Writer::new(&declarations, short).is_err());
    let (writer, _) = Writer::new(&declarations, memory.clone()).unwrap();
    memory.set_limit(memory.drawing().used as f64);
    let Err(Fail::Budget { .. }) = writer.finish() else {
        panic!("a document past the limit is refused");
    };
    assert_eq!(memory.drawing().used, 0);
}

#[test]
fn declared_types_producers_and_unwritten_predicates_draw_too() {
    let memory = Memory::new(f64::INFINITY);
    let declared = |values: Vec<String>| {
        let declarations = json!([
            ["test.tier", {"context": ["word"], "value": {"type": "enum", "values": values}, "written": false}],
        ])
        .to_string();
        let (writer, _) = Writer::new(&declarations, memory.clone()).unwrap();
        (writer, memory.drawing().used)
    };
    let (_, few) = declared(vec!["a".into()]);
    let (writer, many) = declared((0..1000).map(|at| format!("tier-{at}")).collect());
    assert!(many > few + 1000 * "tier-0".len(), "{few} {many}");
    let before = memory.drawing().used;
    let producer = writer.producer(&["t".repeat(4096)], &[], &[]).unwrap();
    assert!(memory.drawing().used >= before + 4096);
    memory.set_limit(memory.drawing().used as f64);
    let Err(Fail::Budget { .. }) = writer.producer(&["example-tool".into()], &[], &[]) else {
        panic!("a producer past the limit is refused");
    };
    memory.set_limit(f64::INFINITY);
    writer.state(producer, &[], &Statements::default()).unwrap();
    let built = writer.finish().unwrap();
    let unwritten = built.unwritten.heap_bytes();
    assert!(unwritten > 1000 * "tier-0".len());
    assert_eq!(
        memory.drawing().used,
        shared_bytes(&built.document) + unwritten
    );
}
