use std::sync::{Arc, LazyLock};

use crate::facts::model::{Place, Predicate, PredicateId, Sort};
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
pub const PRODUCER: PredicateId = 16;
pub const ENVIRONMENT: PredicateId = 17;
pub const DEFINED_AT: PredicateId = 18;
pub const DECLARED_AT: PredicateId = 19;
pub const WRITTEN_AT: PredicateId = 20;

/// Where `unresolved` and `incomplete` are stated: `Define` makes them identifying.
pub const OPEN_LISTS: Place = Place::Define;

const TYPES: &str = include_str!("../../../../src/overlay/micro-sbom-overlays.json");

fn named_type(name: &str) -> Type {
    let registry: Json = serde_json::from_str(TYPES).expect("the built-in registry is JSON");
    let Some(found) = registry.get("types").and_then(|types| types.get(name)) else {
        panic!("the built-in registry has no type {name}");
    };
    let none = |name: &str, place: &str| -> Result<Type, TypeError> {
        fail(place, &format!("names no type {name}"))
    };
    let value = value_type(found, &none, name, true).expect("a built-in type compiles");
    Arc::new(ValueType::Named {
        name: name.to_string(),
        shared: false,
        value,
    })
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
    use Sort::{Dependency, Group, Node, Value, Word, Workspace};
    let location = named_type("location");
    let environment = Arc::new(ValueType::Map {
        values: Arc::new(ValueType::String),
        min_items: 0.0,
    });
    vec![
        predicate("package", vec![Dependency, Word], Define),
        predicate("module", vec![Dependency, Word], Define),
        predicate("dependsOn", vec![Dependency, Dependency], Define),
        predicate("name", vec![Group, Word], Define),
        predicate("direct", vec![Group, Dependency], Define),
        predicate("replaced", vec![Group, Dependency, Dependency], Define),
        predicate("unresolved", vec![Node], OPEN_LISTS),
        predicate("incomplete", vec![Node], OPEN_LISTS),
        predicate("tool", vec![Word], Graph),
        predicate("source", vec![Word], Graph),
        predicate("run", vec![Word], Graph),
        predicate("member", vec![Workspace, Word], Graph),
        predicate("root", vec![Workspace, Word], Graph),
        predicate("memberPackage", vec![Workspace, Word, Word], Graph),
        predicate("group", vec![Workspace, Word, Group], Graph),
        predicate("unreached", vec![Workspace, Dependency], Graph),
        predicate("producer", vec![Value(named_type("generatedBy"))], Graph),
        predicate("environment", vec![Workspace, Value(environment)], Graph),
        predicate(
            "definedAt",
            vec![Workspace, Word, Value(location.clone())],
            Graph,
        ),
        predicate(
            "declaredAt",
            vec![Workspace, Word, Dependency, Value(location.clone())],
            Graph,
        ),
        predicate(
            "writtenAt",
            vec![Workspace, Word, Dependency, Value(location)],
            Graph,
        ),
    ]
});

pub fn built_ins() -> Vec<Predicate> {
    BUILT_INS.clone()
}
