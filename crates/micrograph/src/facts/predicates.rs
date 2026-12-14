use std::sync::{Arc, LazyLock};

use crate::facts::model::{Place, Predicate, PredicateId, Sort, Union};
use crate::overlay::ordered::Json;
use crate::overlay::types::{Type, TypeError, ValueType, fail, value_type};

pub const PACKAGE: PredicateId = 0;
pub const MODULE: PredicateId = 1;
pub const DEPENDS_ON: PredicateId = 2;
pub const NAME: PredicateId = 3;
pub const DIRECT: PredicateId = 4;
pub const REPLACED: PredicateId = 5;
pub const UNRESOLVED: PredicateId = 6;
pub const INCOMPLETE: PredicateId = 7;
pub const TOOL: PredicateId = 8;
pub const SOURCE: PredicateId = 9;
pub const RUN: PredicateId = 10;
pub const MEMBER: PredicateId = 11;
pub const ROOT: PredicateId = 12;
pub const MEMBER_PACKAGE: PredicateId = 13;
pub const GROUP: PredicateId = 14;
pub const UNREACHED: PredicateId = 15;
pub const GENERATED_BY: PredicateId = 16;
pub const ENVIRONMENT: PredicateId = 17;
pub const DEFINED_AT: PredicateId = 18;
pub const DECLARED_AT: PredicateId = 19;
pub const WRITTEN_AT: PredicateId = 20;

const REGISTRIES: [&str; 3] = [
    include_str!("../../../../src/overlay/micro-sbom-overlays.json"),
    include_str!("../../../../src/cyclonedx/cyclonedx-overlays.json"),
    include_str!("../../../../src/spdx/spdx-overlays.json"),
];

fn named_type(types: &Json, name: &str, place: &str) -> Result<Type, TypeError> {
    let Some(found) = types.get(name) else {
        return fail(place, &format!("names no type {name}"));
    };
    let named = |name: &str, place: &str| named_type(types, name, place);
    Ok(Arc::new(ValueType::Named {
        name: name.to_string(),
        shared: false,
        value: value_type(found, &named, name, true)?,
    }))
}

/// The fact model's names for built-in overlays it renames.
pub(crate) const RENAMED: [(&str, &str); 2] =
    [("declarations", "declaredAt"), ("producer", "generatedBy")];

pub(crate) fn renamed(overlay: &str) -> &str {
    RENAMED
        .iter()
        .find(|(name, _)| *name == overlay)
        .map_or(overlay, |(_, predicate)| predicate)
}

/// The columns that place a fact about an overlay subject of kind `subject`.
pub(crate) fn context(subject: &str) -> Option<&'static [Sort]> {
    use Sort::{Dependency, Group, Word, Workspace};
    Some(match subject {
        "package" | "producerPackage" => &[Word],
        "producer" => &[],
        "workspace" => &[Workspace],
        "member" => &[Workspace, Word],
        "group" => &[Workspace, Word, Group],
        "use" => &[Workspace, Word, Group, Dependency],
        "memberDependency" => &[Workspace, Word, Dependency],
        _ => return None,
    })
}

fn registered(text: &str) -> Vec<Predicate> {
    let registry: Json = serde_json::from_str(text).expect("a built-in registry is JSON");
    let types = registry
        .get("types")
        .cloned()
        .unwrap_or(Json::Object(Vec::new()));
    let named = |name: &str, place: &str| named_type(&types, name, place);
    let Some(Json::Array(overlays)) = registry.get("overlays") else {
        panic!("a built-in registry lists overlays");
    };
    overlays
        .iter()
        .map(|overlay| {
            let text = |member: &str| {
                overlay
                    .get(member)
                    .and_then(Json::as_str)
                    .expect("a built-in's name and subject")
            };
            let name = renamed(text("name"));
            let value = overlay.get("value").expect("a built-in's value type");
            let subject = text("subject");
            let Some(context) = context(subject) else {
                panic!("a built-in registry names subject {subject}");
            };
            let mut columns = context.to_vec();
            columns.push(Sort::Value(
                value_type(value, &named, name, true).expect("a built-in type compiles"),
            ));
            predicate(name, columns, Place::Graph)
        })
        .collect()
}

fn predicate(name: &str, columns: Vec<Sort>, place: Place) -> Predicate {
    Predicate {
        name: name.into(),
        columns: columns.into(),
        place,
        built_in: true,
    }
}

static BUILT_INS: LazyLock<Vec<Predicate>> = LazyLock::new(|| {
    use Place::{Define, Graph};
    use Sort::{Dependency, Group, Word, Workspace};
    let node = || Sort::Union(Union::NODE);
    let mut predicates = vec![
        predicate("package", vec![Dependency, Word], Define),
        predicate("module", vec![Dependency, Word], Define),
        predicate("dependsOn", vec![Dependency, Dependency], Define),
        predicate("name", vec![Group, Word], Define),
        predicate("direct", vec![Group, Dependency], Define),
        predicate("replaced", vec![Group, Dependency, Dependency], Define),
        predicate("unresolved", vec![node()], Define),
        predicate("incomplete", vec![node()], Define),
        predicate("tool", vec![Word], Graph),
        predicate("source", vec![Word], Graph),
        predicate("run", vec![Word], Graph),
        predicate("member", vec![Workspace, Word], Graph),
        predicate("root", vec![Workspace, Word], Graph),
        predicate("memberPackage", vec![Workspace, Word, Word], Graph),
        predicate("group", vec![Workspace, Word, Group], Graph),
        predicate("unreached", vec![Workspace, Dependency], Graph),
    ];
    for registry in REGISTRIES {
        predicates.extend(registered(registry));
    }
    predicates
});

/// §1's graph predicates, which a graph states before any other.
pub fn structural(predicate: PredicateId) -> bool {
    (TOOL..=UNREACHED).contains(&predicate)
}

pub fn built_ins() -> Vec<Predicate> {
    BUILT_INS.clone()
}
