use serde_json::{Value, json};

use crate::lockfile::form::{LockfileForm, bind_extensions};
use crate::spec::Spec;
use crate::work::Fail;

const MICRO_SBOM: &str = include_str!("../../../../corpus/specs/micro-sbom.json");

fn with_params(params: Value) -> Spec {
    let mut spec: Value = serde_json::from_str(MICRO_SBOM).expect("the spec is JSON");
    let extension = &mut spec["extensions"][0]["params"];
    for (name, value) in params.as_object().expect("params") {
        extension[name] = value.clone();
    }
    Spec::compile(&spec.to_string()).expect("a spec")
}

fn refusal(spec: &Spec) -> String {
    match bind_extensions(spec) {
        Err(Fail::Error(message)) => message,
        Err(_) => panic!("refused otherwise than with an error"),
        Ok(_) => panic!("bound"),
    }
}

#[test]
fn binds_the_lockfile_form_to_the_walks_and_slots_the_spec_names() {
    let spec = Spec::compile(MICRO_SBOM).expect("a spec");
    let bound = bind_extensions(&spec).expect("bound");
    assert_eq!(bound.len(), 1);
    assert_eq!(bound[0].rule, "W13");
    assert_eq!(bound[0].declarations(), "declarations");
}

#[test]
fn refuses_parameters_that_do_not_fit_the_spec() {
    for (params, detail) in [
        (json!({ "walk": "nowhere" }), "names no walk for walk"),
        (
            json!({ "groups": "package" }),
            "walks from no group its members list",
        ),
        (json!({ "via": "origin" }), "names no slot origin"),
        (
            json!({ "unreached": "group" }),
            "reads its unreached otherwise than its groups",
        ),
        (
            json!({ "flags": ["unresolved", "dev"] }),
            "names no flag dev",
        ),
        (
            json!({ "labels": ["package", "nothing"] }),
            "names no kind nothing",
        ),
        (json!({ "scope": ["workspace"] }), "has no scope"),
        (json!({ "labels": "package" }), "has no list labels"),
    ] {
        assert_eq!(
            refusal(&with_params(params)),
            format!("Spec extension {}: {detail}", LockfileForm::NAME)
        );
    }
}

#[test]
fn refuses_an_extension_no_check_is_registered_for() {
    let mut spec: Value = serde_json::from_str(MICRO_SBOM).expect("the spec is JSON");
    spec["extensions"][0]["name"] = json!("elsewhere");
    let spec = Spec::compile(&spec.to_string()).expect("a spec");
    assert_eq!(
        refusal(&spec),
        "Spec extension elsewhere has no registered check"
    );
}
