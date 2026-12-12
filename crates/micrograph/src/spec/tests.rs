use std::path::PathBuf;

use super::compile::compile;
use super::json::{Json, member};
use crate::util::js::number;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap_or_else(|problem| panic!("{path}: {problem}"))
}

fn step<'a>(value: &'a mut Json, key: &Json) -> &'a mut Json {
    match (value, key) {
        (Json::Array(elements), Json::Number(at)) => &mut elements[*at as usize],
        (Json::Object(members), key) => {
            let key = key_text(key);
            let found = members
                .iter()
                .position(|(name, _)| *name == key)
                .unwrap_or_else(|| panic!("no member {key}"));
            &mut members[found].1
        }
        _ => panic!("no path"),
    }
}

fn key_text(key: &Json) -> String {
    match key {
        Json::String(key) => key.clone(),
        Json::Number(key) => number(*key),
        _ => panic!("no key"),
    }
}

/// `base` with an edit applied as the corpus states it; a member set anew goes last, and `-`
/// appends to a list.
fn edit(base: &mut Json, edit: &Json) {
    let Json::Object(edit) = edit else {
        panic!("an edit is an object");
    };
    let Some(Json::Array(path)) = member(edit, "path") else {
        panic!("an edit has a path");
    };
    let Some((last, parent_path)) = path.split_last() else {
        *base = member(edit, "value").cloned().expect("a value");
        return;
    };
    let parent = parent_path.iter().fold(base, step);
    let value = member(edit, "value").cloned();
    match (parent, value) {
        (Json::Object(members), None) => {
            let key = key_text(last);
            let found = members
                .iter()
                .position(|(name, _)| *name == key)
                .unwrap_or_else(|| panic!("no member {key} to delete"));
            members.remove(found);
        }
        (Json::Object(members), Some(value)) => {
            let key = key_text(last);
            match members.iter_mut().find(|(name, _)| *name == key) {
                Some((_, held)) => *held = value,
                None => members.push((key, value)),
            }
        }
        (Json::Array(elements), Some(value)) => match last {
            Json::String(append) if append == "-" => elements.push(value),
            Json::Number(at) => elements[*at as usize] = value,
            _ => panic!("no element {last:?}"),
        },
        _ => panic!("no edit"),
    }
}

#[test]
fn compiles_the_corpus_as_typescript_does() {
    let corpus = read("corpus/format/spec.jsonl");
    let mut cases = 0;
    for line in corpus.lines() {
        let Ok(Json::Object(ref case)) = Json::parse(line) else {
            panic!("a case is an object");
        };
        let Some(Json::String(name)) = member(case, "name") else {
            panic!("a case has a name");
        };
        let Some(Json::String(base)) = member(case, "base") else {
            panic!("{name}: no base");
        };
        let mut spec = Json::parse(&read(base)).expect("a base spec");
        if let Some(Json::Array(edits)) = member(case, "edits") {
            for each in edits {
                edit(&mut spec, each);
            }
        }
        let expected: serde_json::Value = serde_json::from_str(line).expect("json");
        let expected = &expected["expected"];
        match compile(&spec) {
            Ok(spec) => {
                let described: serde_json::Value =
                    serde_json::from_str(&spec.describe()).expect("json");
                assert_eq!(&described, &expected["compiled"], "{name}");
            }
            Err(error) => assert_eq!(error.to_string(), expected["refused"], "{name}"),
        }
        cases += 1;
    }
    assert!(cases > 0);
}

#[test]
fn compiles_paths_of_any_length() {
    let mut spec: serde_json::Value =
        serde_json::from_str(&read("test/helpers/test-atlas-spec.json")).expect("atlas");
    spec["kinds"][1]["slots"]
        .as_array_mut()
        .expect("slots")
        .push(serde_json::json!({ "role": "shortcut", "arity": "set", "target": "stop" }));
    spec["kinds"][1]["keys"]["shortcut"] = serde_json::json!("h");
    let mut path = vec!["regions", "routes", "starts"];
    path.extend(std::iter::repeat_n("next", 100_000));
    spec["subjects"]["mapPlace"] = serde_json::json!([
        { "block": "map" },
        { "reach": { "roots": [path], "step": "next", "collect": [["reached", "at"]], "kind": "place" } },
    ]);
    let spec = compile(&Json::parse(&spec.to_string()).expect("json")).expect("compiles");
    assert!(spec.describe().contains("\"depth\":100002"));
}
