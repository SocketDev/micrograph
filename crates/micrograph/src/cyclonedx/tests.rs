use serde_json::json;

use crate::cyclonedx::{Bom, Tool, export};
use crate::facts::Document;
use crate::work::{Fail, unmetered};
use crate::workspace::Completeness;
use crate::workspace::tests::{Facts, Stated};

fn boms(doc: &Document) -> Vec<Bom<'_>> {
    export(doc, 0, &mut unmetered()).expect("exported")
}

// Each component as `ref -> refs`, `?` for no entry, with its files.
fn shown(bom: &Bom<'_>) -> Vec<String> {
    bom.components
        .iter()
        .map(|component| {
            let below = component
                .depends_on
                .as_ref()
                .map_or("?".to_string(), |below| below.join(","));
            format!(
                "{} -> {below} [{}]",
                component.bom_ref,
                component.files.join(",")
            )
        })
        .collect()
}

fn refused(doc: &Document) -> String {
    match export(doc, 0, &mut unmetered()) {
        Err(Fail::Record { rule, .. }) => rule,
        Err(_) => panic!("failed otherwise"),
        Ok(_) => panic!("exported"),
    }
}

fn application(facts: &mut Facts) {
    let c = facts.package("c");
    let b = facts.package("b");
    facts.on(b, &[c]);
    let main = facts.group("main", &[b], &[]);
    facts.member("app", &[main]);
    facts.state("root", &[Stated::Word("app")]);
    facts.state(
        "definedAt",
        &[
            Stated::Word("app"),
            Stated::Value(json!({"file": "app.toml", "start": 1, "end": 9})),
        ],
    );
    facts.state(
        "writtenAt",
        &[
            Stated::Word("app"),
            Stated::Node(b),
            Stated::Value(json!({"file": "app.lock"})),
        ],
    );
    facts.state(
        "declaredAt",
        &[
            Stated::Word("app"),
            Stated::Node(b),
            Stated::Value(json!({"file": "app.toml"})),
        ],
    );
}

#[test]
fn writes_the_root_as_metadata_component_and_files_as_evidence() {
    let mut facts = Facts::new();
    application(&mut facts);
    facts.state_graph(
        "generatedBy",
        &[Stated::Value(json!({"name": "resolver", "version": "2.0"}))],
    );
    facts.state_graph("generatedBy", &[Stated::Value(json!({"name": "host"}))]);
    let doc = facts.finish();
    let boms = boms(&doc);
    assert_eq!(boms.len(), 1);
    let bom = &boms[0];
    assert_eq!(bom.root, Some("app"));
    assert_eq!(
        shown(bom),
        ["app -> b [app.toml]", "b -> c [app.lock]", "c ->  []"]
    );
    assert_eq!(
        bom.compositions,
        [(Completeness::Complete, vec!["app", "b", "c"])]
    );
    assert_eq!(
        bom.tools,
        [
            Tool {
                name: "host",
                version: None
            },
            Tool {
                name: "resolver",
                version: Some("2.0")
            },
            Tool {
                name: "test",
                version: None
            },
        ]
    );
}

#[test]
fn writes_one_tool_for_a_tool_and_a_program_alike() {
    let mut facts = Facts::new();
    application(&mut facts);
    facts.state_graph("generatedBy", &[Stated::Value(json!({"name": "test"}))]);
    let doc = facts.finish();
    assert_eq!(
        boms(&doc)[0].tools,
        [Tool {
            name: "test",
            version: None
        }]
    );
}

#[test]
fn gives_each_package_the_first_claim_of_each_member_its_graph_states() {
    let mut facts = Facts::new();
    application(&mut facts);
    for (name, word, value) in [
        ("cyclonedx.version", "b", json!("2")),
        ("cyclonedx.version", "b", json!("10")),
        ("cyclonedx.purl", "b", json!("pkg:x/b")),
        ("cyclonedx.purlIsRef", "c", json!(true)),
        ("cyclonedx.purl", "c", json!("pkg:x/c")),
        ("cyclonedx.parent", "c", json!("b")),
        ("cyclonedx.name", "app", json!("app")),
    ] {
        facts.state_graph(name, &[Stated::Word(word), Stated::Value(value)]);
    }
    let doc = facts.finish();
    let stated: Vec<(&str, Vec<(&str, String)>)> = boms(&doc)[0]
        .components
        .iter()
        .map(|component| (component.bom_ref, component.stated.clone()))
        .collect();
    assert_eq!(
        stated,
        [
            ("app", vec![]),
            (
                "b",
                vec![
                    ("purl", "\"pkg:x/b\"".to_string()),
                    ("version", "\"10\"".to_string())
                ]
            ),
            ("c", vec![("purl", "\"c\"".to_string())]),
        ]
    );
}

#[test]
fn writes_one_bom_per_workspace() {
    let mut facts = Facts::new();
    application(&mut facts);
    facts.workspace = 1;
    let d = facts.package("d");
    let main = facts.group("main", &[d], &[]);
    facts.member("tool", &[main]);
    facts.state("root", &[Stated::Word("tool")]);
    let doc = facts.finish();
    let boms = boms(&doc);
    assert_eq!(
        boms.iter()
            .map(|bom| (bom.workspace, bom.root))
            .collect::<Vec<_>>(),
        [(0, Some("app")), (1, Some("tool"))]
    );
    assert_eq!(shown(&boms[1]), ["d ->  []", "tool -> d []"]);
}

#[test]
fn states_completeness_as_compositions_and_no_entry_where_none_is_listed() {
    let mut facts = Facts::new();
    let b = facts.package("b");
    let a = facts.package("a");
    facts.on(a, &[b]);
    facts.flag(a, "unresolved");
    facts.flag(a, "incomplete");
    let c = facts.package("c");
    facts.flag(c, "unresolved");
    let main = facts.group("main", &[a, c], &[]);
    facts.flag(main, "unresolved");
    facts.member("app", &[main]);
    facts.state("root", &[Stated::Word("app")]);
    let doc = facts.finish();
    let bom = &boms(&doc)[0];
    assert_eq!(
        shown(bom),
        ["a -> b []", "app -> a,c []", "b ->  []", "c -> ? []"]
    );
    assert_eq!(
        bom.compositions,
        [
            (Completeness::Complete, vec!["b"]),
            (Completeness::Unknown, vec!["app", "c"]),
            (Completeness::Incomplete, vec!["a"]),
        ]
    );
}

#[test]
fn collapses_groups_and_replacements_into_the_union() {
    let mut facts = Facts::new();
    let c = facts.package("c");
    let d = facts.package("d");
    let b_on_c = facts.package("b");
    facts.on(b_on_c, &[c]);
    let b_on_d = facts.package("b");
    facts.on(b_on_d, &[d]);
    let a = facts.package("a");
    facts.on(a, &[b_on_c]);
    let main = facts.group("main", &[a], &[]);
    let test = facts.group("test", &[a], &[(b_on_c, b_on_d)]);
    facts.member("app", &[main, test]);
    facts.state("root", &[Stated::Word("app")]);
    let doc = facts.finish();
    assert_eq!(
        shown(&boms(&doc)[0]),
        [
            "a -> b []",
            "app -> a []",
            "b -> c,d []",
            "c ->  []",
            "d ->  []"
        ]
    );
}

#[test]
fn writes_a_member_as_its_package_and_a_module_as_its_member() {
    let mut facts = Facts::new();
    let x = facts.package("x");
    let lib_main = facts.group("main", &[x], &[]);
    let lib = facts.module("lib");
    facts.on(lib, &[x]);
    let app_main = facts.group("main", &[lib], &[]);
    facts.member("app", &[app_main]);
    facts.member("lib", &[lib_main]);
    facts.state("root", &[Stated::Word("app")]);
    facts.state(
        "memberPackage",
        &[Stated::Word("lib"), Stated::Word("pkg:lib")],
    );
    let doc = facts.finish();
    let bom = &boms(&doc)[0];
    assert_eq!(bom.root, Some("app"));
    assert_eq!(
        shown(bom),
        ["app -> pkg:lib []", "pkg:lib -> x []", "x ->  []"]
    );
}

#[test]
fn writes_no_metadata_component_without_one_root() {
    for roots in [&[][..], &["app", "lib"]] {
        let mut facts = Facts::new();
        let x = facts.package("x");
        let main = facts.group("main", &[x], &[]);
        facts.member("app", &[main]);
        facts.member("lib", &[]);
        for &root in roots {
            facts.state("root", &[Stated::Word(root)]);
        }
        let doc = facts.finish();
        let bom = &boms(&doc)[0];
        assert_eq!(bom.root, None);
        assert_eq!(shown(bom), ["app -> x []", "lib ->  []", "x ->  []"]);
    }
}

#[test]
fn writes_no_component_for_the_member_of_a_bom_without_one() {
    let mut facts = Facts::new();
    let x = facts.package("x");
    let main = facts.group("main", &[], &[]);
    facts.flag(main, "unresolved");
    facts.member("", &[main]);
    facts.state("root", &[Stated::Word("")]);
    facts.state("unreached", &[Stated::Node(x)]);
    let doc = facts.finish();
    let bom = &boms(&doc)[0];
    assert_eq!(bom.root, None);
    assert_eq!(shown(bom), ["x ->  []"]);
}

#[test]
fn refuses_refs_a_bom_cannot_hold() {
    for id in ["", "urn:cdx:x"] {
        let mut facts = Facts::new();
        let x = facts.package(id);
        let main = facts.group("main", &[x], &[]);
        facts.member("app", &[main]);
        facts.state("root", &[Stated::Word("app")]);
        assert_eq!(refused(&facts.finish()), "invalidRef");
    }
    let mut facts = Facts::new();
    let x = facts.package("lib");
    let main = facts.group("main", &[x], &[]);
    facts.member("app", &[main]);
    facts.member("lib", &[]);
    facts.state("root", &[Stated::Word("app")]);
    assert_eq!(refused(&facts.finish()), "duplicateBomRef");
}

#[test]
fn refuses_a_graph_read_from_a_bom() {
    let mut facts = Facts::new();
    application(&mut facts);
    facts.state_graph(
        "cyclonedx.bom",
        &[Stated::Value(json!({"bomFormat": "CycloneDX"}))],
    );
    assert_eq!(refused(&facts.finish()), "readBom");
}
