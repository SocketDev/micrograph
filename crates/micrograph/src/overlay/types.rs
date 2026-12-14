use std::sync::{Arc, LazyLock};

use crate::overlay::json::{Id, Values, View};
use crate::overlay::ordered::Json;
use crate::util::bytes::{HeapBytes, shared_bytes};
use crate::util::js::compare_code_units;
use crate::util::stack::deeper;

/// An overlay value's type (§8 Registry).
#[derive(Debug)]
pub enum ValueType {
    /// A named type by `ref`; `shared`, an item of the type's own space (§8 Items).
    Named {
        name: String,
        shared: bool,
        value: Arc<ValueType>,
    },
    String,
    /// Lowercase hex digits, a byte's two at a time, of `bytes` bytes where
    /// given; written base64.
    Hex {
        bytes: Option<f64>,
    },
    Natural,
    True,
    Null,
    Boolean,
    Enum(Vec<String>),
    /// `min_items` is 0 where the type leaves it out.
    Map {
        values: Arc<ValueType>,
        min_items: f64,
    },
    List {
        items: Arc<ValueType>,
        min_items: f64,
    },
    Json,
    /// Alternatives in code-unit order; a value is written as the first that accepts it.
    Union(Vec<(String, Arc<ValueType>)>),
    Object {
        /// In code-unit order.
        properties: Vec<(String, Arc<ValueType>)>,
        /// As written.
        required: Vec<String>,
        /// Which properties `required` names, and how many.
        needed: Vec<bool>,
        needs: usize,
    },
}

/// An object type, its properties put in code-unit order.
pub fn object_type(
    mut properties: Vec<(String, Type)>,
    required: Vec<String>,
) -> Option<ValueType> {
    properties.sort_by(|(x, _), (y, _)| compare_code_units(x, y));
    let mut needed = vec![false; properties.len()];
    for name in &required {
        needed[property_at(&properties, name)?] = true;
    }
    let needs = needed.iter().filter(|&&needed| needed).count();
    Some(ValueType::Object {
        properties,
        required,
        needed,
        needs,
    })
}

pub fn property_at(properties: &[(String, Type)], name: &str) -> Option<usize> {
    properties
        .binary_search_by(|(property, _)| compare_code_units(property, name))
        .ok()
}

pub type Type = Arc<ValueType>;

// A type shared by several holders counts once for each: an upper bound.
impl HeapBytes for ValueType {
    fn heap_bytes(&self) -> usize {
        let named = |pairs: &Vec<(String, Type)>| {
            pairs.capacity() * size_of::<(String, Type)>()
                + pairs
                    .iter()
                    .map(|(name, value)| name.capacity() + shared_bytes(value))
                    .sum::<usize>()
        };
        match self {
            ValueType::Named { name, value, .. } => name.capacity() + shared_bytes(value),
            ValueType::Enum(values) => values.heap_bytes(),
            ValueType::Map { values: inner, .. } | ValueType::List { items: inner, .. } => {
                shared_bytes(inner)
            }
            ValueType::Union(alternatives) => named(alternatives),
            ValueType::Object {
                properties,
                required,
                needed,
                ..
            } => named(properties) + required.heap_bytes() + needed.capacity(),
            ValueType::String
            | ValueType::Hex { .. }
            | ValueType::Natural
            | ValueType::True
            | ValueType::Null
            | ValueType::Boolean
            | ValueType::Json => 0,
        }
    }
}

static LEAF: LazyLock<Type> = LazyLock::new(|| Arc::new(ValueType::Json));

fn take_below(type_: &mut ValueType, below: &mut Vec<Type>) {
    match type_ {
        ValueType::Named { value, .. }
        | ValueType::Map { values: value, .. }
        | ValueType::List { items: value, .. } => {
            let value = std::mem::replace(value, LEAF.clone());
            if !Arc::ptr_eq(&value, &LEAF) {
                below.push(value);
            }
        }
        ValueType::Union(named)
        | ValueType::Object {
            properties: named, ..
        } => {
            below.extend(std::mem::take(named).into_iter().map(|(_, type_)| type_));
        }
        _ => {}
    }
}

// A chain of named types is as long as a document makes it; dropping it
// recursively would overflow the stack.
impl Drop for ValueType {
    fn drop(&mut self) {
        let mut below = Vec::new();
        take_below(self, &mut below);
        while let Some(type_) = below.pop() {
            if let Some(mut type_) = Arc::into_inner(type_) {
                take_below(&mut type_, &mut below);
            }
        }
    }
}

/// A type or registry that does not compile, as `GraphSpecError` gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeError(pub String);

pub fn fail<T>(place: &str, detail: &str) -> Result<T, TypeError> {
    Err(TypeError(format!("Spec {place}: {detail}")))
}

pub fn object<'a>(value: &'a Json, place: &str) -> Result<&'a [(String, Json)], TypeError> {
    match value {
        Json::Object(members) => Ok(members),
        _ => fail(place, "is no object"),
    }
}

pub fn text<'a>(value: Option<&'a Json>, place: &str) -> Result<&'a str, TypeError> {
    match value {
        Some(Json::String(text)) => Ok(text),
        _ => fail(place, "is no string"),
    }
}

fn positive(value: Option<&Json>, place: &str) -> Result<Option<f64>, TypeError> {
    match value {
        None => Ok(None),
        Some(Json::Number(number)) if *number >= 1.0 && number.fract() == 0.0 => Ok(Some(*number)),
        Some(_) => fail(place, "is no whole number of 1 or more"),
    }
}

pub fn texts(value: Option<&Json>, place: &str) -> Result<Vec<String>, TypeError> {
    let Some(Json::Array(elements)) = value else {
        return fail(place, "is no list");
    };
    elements
        .iter()
        .enumerate()
        .map(|(at, element)| text(Some(element), &format!("{place}[{at}]")).map(str::to_string))
        .collect()
}

pub fn refuse_slash(name: &str, place: &str) -> Result<(), TypeError> {
    if name.contains('/') {
        return fail(place, "has a / in its name");
    }
    Ok(())
}

/// Resolves a type's name to the type, as its set or declaration names it.
pub type Resolver<'a> = dyn Fn(&str, &str) -> Result<Type, TypeError> + 'a;

/// The value types `value_type` reads (§8).
pub const VALUE_TYPES: [&str; 12] = [
    "string", "hex", "natural", "true", "null", "boolean", "json", "enum", "list", "map", "object",
    "union",
];

/// A type's JSON compiled; `canonical` takes a union's alternatives in any
/// order, as a declaration's canonical JSON keeps none.
pub fn value_type(
    value: &Json,
    named: &Resolver,
    place: &str,
    canonical: bool,
) -> Result<Type, TypeError> {
    object(value, place)?;
    let member = |name: &str| value.get(name);
    if let Some(reference) = member("ref") {
        return named(text(Some(reference), &format!("{place}.ref"))?, place);
    }
    let below = |member: &Json, at: &str| value_type(member, named, at, canonical);
    let min_items =
        || positive(member("minItems"), &format!("{place}.minItems")).map(|min| min.unwrap_or(0.0));
    let kind = match member("type") {
        Some(Json::String(kind)) => kind.as_str(),
        _ => return fail(place, "has no value type"),
    };
    Ok(Arc::new(match kind {
        "string" => ValueType::String,
        "hex" => ValueType::Hex {
            bytes: positive(member("bytes"), &format!("{place}.bytes"))?,
        },
        "natural" => ValueType::Natural,
        "true" => ValueType::True,
        "null" => ValueType::Null,
        "boolean" => ValueType::Boolean,
        "json" => ValueType::Json,
        "union" => {
            let at = format!("{place}.alternatives");
            let Some(alternatives) = member("alternatives") else {
                return fail(&at, "is no object");
            };
            let mut listed: Vec<&(String, Json)> = object(alternatives, &at)?.iter().collect();
            if canonical {
                listed.sort_by(|(x, _), (y, _)| compare_code_units(x, y));
            } else if listed
                .windows(2)
                .any(|pair| compare_code_units(&pair[0].0, &pair[1].0).is_gt())
            {
                return fail(&at, "are not in code-unit order");
            }
            let mut compiled = Vec::with_capacity(listed.len());
            for (name, alternative) in listed {
                refuse_slash(name, &format!("{place}.alternatives.{name}"))?;
                compiled.push((
                    name.clone(),
                    below(alternative, &format!("{place}.{name}"))?,
                ));
            }
            if compiled.len() < 2 {
                return fail(&at, "names fewer than two");
            }
            ValueType::Union(compiled)
        }
        "enum" => ValueType::Enum(texts(member("values"), &format!("{place}.values"))?),
        "map" => ValueType::Map {
            values: below(
                member("values").unwrap_or(&Json::Null),
                &format!("{place}.values"),
            )?,
            min_items: min_items()?,
        },
        "list" => ValueType::List {
            items: below(
                member("items").unwrap_or(&Json::Null),
                &format!("{place}.items"),
            )?,
            min_items: min_items()?,
        },
        "object" => {
            let at = format!("{place}.properties");
            let properties = object(member("properties").unwrap_or(&Json::Null), &at)?;
            let mut compiled: Vec<(String, Type)> = Vec::with_capacity(properties.len());
            for (name, property) in properties {
                compiled.push((name.clone(), below(property, &format!("{place}.{name}"))?));
            }
            let required = match member("required") {
                None => Vec::new(),
                Some(required) => texts(Some(required), &format!("{place}.required"))?,
            };
            let Some(object) = object_type(compiled.clone(), required.clone()) else {
                let missing = required
                    .iter()
                    .find(|name| !compiled.iter().any(|(property, _)| property == *name))
                    .expect("a required name no property has");
                return fail(
                    &format!("{place}.required"),
                    &format!("names no property {missing}"),
                );
            };
            object
        }
        _ => return fail(place, "has no value type"),
    }))
}

impl ValueType {
    /// Through named types to the type they name.
    pub fn resolved(self: &Arc<Self>) -> &Arc<ValueType> {
        let mut at = self;
        while let ValueType::Named {
            value,
            shared: false,
            ..
        } = &**at
        {
            at = value;
        }
        at
    }

    pub fn is_union(&self) -> bool {
        let mut at = self;
        while let ValueType::Named {
            value,
            shared: false,
            ..
        } = at
        {
            at = value;
        }
        matches!(at, ValueType::Union(_))
    }

    /// Whether a value of the type may be a list.
    pub fn may_list(&self) -> bool {
        match self.named() {
            ValueType::List { .. } | ValueType::Json => true,
            ValueType::Union(alternatives) => alternatives
                .iter()
                .any(|(_, each)| deeper(|| each.may_list())),
            _ => false,
        }
    }

    pub(crate) fn named(&self) -> &ValueType {
        let mut at = self;
        while let ValueType::Named { value, .. } = at {
            at = value;
        }
        at
    }

    pub fn accepts(&self, pool: &impl Values, value: Id) -> bool {
        match self.named() {
            ValueType::Named { .. } => unreachable!("named types are followed"),
            ValueType::String => matches!(pool.view(value), View::Text(_)),
            ValueType::Hex { bytes } => {
                matches!(pool.view(value), View::Text(text) if is_hex(text) && bytes.is_none_or(|bytes| text.len() as f64 == 2.0 * bytes))
            }
            ValueType::Natural => {
                matches!(pool.view(value), View::Number(number) if number >= 0.0 && number.fract() == 0.0)
            }
            ValueType::True => matches!(pool.view(value), View::Bool(true)),
            ValueType::Null => matches!(pool.view(value), View::Null),
            ValueType::Boolean => matches!(pool.view(value), View::Bool(_)),
            ValueType::Enum(values) => {
                matches!(pool.view(value), View::Text(text) if values.iter().any(|each| each == text))
            }
            ValueType::Map { values, min_items } => match pool.view(value) {
                View::Object(members) => {
                    members.len() as f64 >= *min_items
                        && members
                            .iter()
                            .all(|(_, member)| values.accepts(pool, member))
                }
                _ => false,
            },
            ValueType::List { items, min_items } => match pool.view(value) {
                View::Array(elements) => {
                    elements.len() as f64 >= *min_items
                        && elements.iter().all(|element| items.accepts(pool, element))
                }
                _ => false,
            },
            // A json value is read as written, so it meets an absent only as a map's value.
            ValueType::Json => !pool.is_absent(value),
            ValueType::Union(alternatives) => alternatives
                .iter()
                .any(|(_, alternative)| alternative.accepts(pool, value)),
            ValueType::Object {
                properties,
                needed,
                needs,
                ..
            } => match pool.view(value) {
                View::Object(members) => {
                    let mut present = 0;
                    for (name, member) in members {
                        let Some(at) = property_at(properties, pool.name(name)) else {
                            return false;
                        };
                        if !properties[at].1.accepts(pool, member) {
                            return false;
                        }
                        present += usize::from(needed[at]);
                    }
                    present == *needs
                }
                _ => false,
            },
        }
    }

    /// The first of a union's alternatives that accepts `value` (§8 Items).
    pub fn alternative_of(&self, pool: &impl Values, value: Id) -> Option<usize> {
        match self.named() {
            ValueType::Union(alternatives) => alternatives
                .iter()
                .position(|(_, alternative)| alternative.accepts(pool, value)),
            _ => None,
        }
    }

    /// Its JSON in the one spelling a declaration writes, and the named types
    /// it names, by name; none where it names two types one name.
    pub fn json(self: &Arc<Self>) -> Option<(Json, Vec<(String, Type)>)> {
        let mut named: Vec<(String, Type)> = Vec::new();
        let json = type_json(self, &mut named, None).ok()?;
        Some((json, named))
    }

    /// As `json`, but as the writer's declarations name a named type, with
    /// its type within, counting down `room` for each type written.
    pub fn writer_json(
        self: &Arc<Self>,
        room: &mut usize,
    ) -> Result<(Json, Vec<(String, Type)>), Unwritten> {
        let mut named: Vec<(String, Type)> = Vec::new();
        let json = type_json(self, &mut named, Some(room))?;
        Ok((json, named))
    }
}

/// Why a type's JSON is not written.
#[derive(Debug, PartialEq, Eq)]
pub enum Unwritten {
    TwoOfOneName,
    NoRoom,
}

fn type_json(
    at: &Type,
    named: &mut Vec<(String, Type)>,
    mut room: Option<&mut usize>,
) -> Result<Json, Unwritten> {
    if let Some(room) = room.as_deref_mut() {
        *room = room.checked_sub(1).ok_or(Unwritten::NoRoom)?;
    }
    let kind = |name: &str| ("type".to_string(), Json::String(name.to_string()));
    Ok(match &**at {
        ValueType::Named { name, value, .. } => {
            match named.iter().find(|(known, _)| known == name) {
                Some((_, known)) if !same_type(known, at) => return Err(Unwritten::TwoOfOneName),
                Some(_) => {}
                None => named.push((name.clone(), at.clone())),
            }
            match room {
                Some(room) => Json::Object(vec![
                    kind("ref"),
                    ("name".to_string(), Json::String(name.clone())),
                    ("value".to_string(), type_json(value, named, Some(room))?),
                ]),
                None => Json::Object(vec![("ref".to_string(), Json::String(name.clone()))]),
            }
        }
        ValueType::Enum(values) => Json::Object(vec![
            kind("enum"),
            (
                "values".to_string(),
                Json::Array(values.iter().cloned().map(Json::String).collect()),
            ),
        ]),
        ValueType::Map { values, min_items } => Json::Object(
            [
                vec![
                    kind("map"),
                    (
                        "values".to_string(),
                        type_json(values, named, room.as_deref_mut())?,
                    ),
                ],
                min_items_json(*min_items),
            ]
            .concat(),
        ),
        ValueType::List { items, min_items } => Json::Object(
            [
                vec![
                    kind("list"),
                    (
                        "items".to_string(),
                        type_json(items, named, room.as_deref_mut())?,
                    ),
                ],
                min_items_json(*min_items),
            ]
            .concat(),
        ),
        ValueType::Union(alternatives) => {
            let mut members = Vec::with_capacity(alternatives.len());
            for (name, alternative) in alternatives {
                members.push((
                    name.clone(),
                    type_json(alternative, named, room.as_deref_mut())?,
                ));
            }
            Json::Object(vec![
                kind("union"),
                ("alternatives".to_string(), Json::Object(members)),
            ])
        }
        ValueType::Object {
            properties,
            required,
            ..
        } => {
            let mut members = Vec::with_capacity(properties.len());
            for (name, property) in properties {
                members.push((
                    name.clone(),
                    type_json(property, named, room.as_deref_mut())?,
                ));
            }
            let mut sorted: Vec<String> = Vec::new();
            for name in required {
                if !sorted.contains(name) {
                    sorted.push(name.clone());
                }
            }
            sorted.sort_by(|x, y| compare_code_units(x, y));
            let mut object = vec![
                kind("object"),
                ("properties".to_string(), Json::Object(members)),
            ];
            if !sorted.is_empty() {
                object.push((
                    "required".to_string(),
                    Json::Array(sorted.into_iter().map(Json::String).collect()),
                ));
            }
            Json::Object(object)
        }
        ValueType::String => Json::Object(vec![kind("string")]),
        ValueType::Hex { bytes } => Json::Object(
            [
                vec![kind("hex")],
                bytes
                    .map(|bytes| ("bytes".to_string(), Json::Number(bytes)))
                    .into_iter()
                    .collect(),
            ]
            .concat(),
        ),
        ValueType::Null => Json::Object(vec![kind("null")]),
        ValueType::Natural => Json::Object(vec![kind("natural")]),
        ValueType::True => Json::Object(vec![kind("true")]),
        ValueType::Boolean => Json::Object(vec![kind("boolean")]),
        ValueType::Json => Json::Object(vec![kind("json")]),
    })
}

fn min_items_json(min_items: f64) -> Vec<(String, Json)> {
    (min_items > 0.0)
        .then(|| ("minItems".to_string(), Json::Number(min_items)))
        .into_iter()
        .collect()
}

pub fn same_type(x: &ValueType, y: &ValueType) -> bool {
    use ValueType as T;
    if std::ptr::eq(x, y) {
        return true;
    }
    match (x, y) {
        (
            T::Named {
                name: a,
                shared: s,
                value: v,
            },
            T::Named {
                name: b,
                shared: t,
                value: w,
            },
        ) => a == b && s == t && deeper(|| same_type(v, w)),
        (T::Enum(a), T::Enum(b)) => a == b,
        (
            T::Map {
                values: a,
                min_items: m,
            },
            T::Map {
                values: b,
                min_items: n,
            },
        )
        | (
            T::List {
                items: a,
                min_items: m,
            },
            T::List {
                items: b,
                min_items: n,
            },
        ) => m == n && same_type(a, b),
        (T::Hex { bytes: a }, T::Hex { bytes: b }) => a == b,
        (T::Union(a), T::Union(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|((x, v), (y, w))| x == y && same_type(v, w))
        }
        (
            T::Object {
                properties: a,
                required: r,
                ..
            },
            T::Object {
                properties: b,
                required: s,
                ..
            },
        ) => {
            a.len() == b.len()
                && r.len() == s.len()
                && r.iter().all(|name| s.contains(name))
                && a.iter().all(|(name, property)| {
                    b.iter()
                        .find(|(other, _)| other == name)
                        .is_some_and(|(_, other)| same_type(property, other))
                })
        }
        (T::String, T::String)
        | (T::Natural, T::Natural)
        | (T::True, T::True)
        | (T::Null, T::Null)
        | (T::Boolean, T::Boolean)
        | (T::Json, T::Json) => true,
        _ => false,
    }
}

pub fn is_hex(text: &str) -> bool {
    !text.is_empty()
        && text.len().is_multiple_of(2)
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// The shared types a type names, by name, as `graphSharedTypes` finds them.
pub fn shared_types(at: &Type, found: &mut Vec<(String, Type)>) {
    match &**at {
        ValueType::Named {
            name,
            shared: true,
            value,
        } => {
            if !found.iter().any(|(known, _)| known == name) {
                found.push((name.clone(), value.clone()));
                shared_types(value, found);
            }
        }
        ValueType::Named { value, .. } => shared_types(value, found),
        ValueType::Map { values: below, .. } | ValueType::List { items: below, .. } => {
            shared_types(below, found)
        }
        ValueType::Union(alternatives) => {
            for (_, alternative) in alternatives {
                shared_types(alternative, found);
            }
        }
        ValueType::Object { properties, .. } => {
            for (_, property) in properties {
                shared_types(property, found);
            }
        }
        _ => {}
    }
}

/// Every named type a type names, as `namedTypes(type, true)` finds them.
pub fn named_types(at: &Type, found: &mut Vec<(String, Type)>) {
    match &**at {
        ValueType::Named { name, value, .. } => {
            if !found.iter().any(|(known, _)| known == name) {
                found.push((name.clone(), value.clone()));
                named_types(value, found);
            }
        }
        ValueType::Map { values: below, .. } | ValueType::List { items: below, .. } => {
            named_types(below, found)
        }
        ValueType::Union(alternatives) => {
            for (_, alternative) in alternatives {
                named_types(alternative, found);
            }
        }
        ValueType::Object { properties, .. } => {
            for (_, property) in properties {
                named_types(property, found);
            }
        }
        _ => {}
    }
}

/// Whether a type's unions list their alternatives in code-unit order.
pub fn unions_in_order(at: &ValueType) -> bool {
    match at {
        ValueType::Union(alternatives) => {
            alternatives
                .windows(2)
                .all(|pair| compare_code_units(&pair[0].0, &pair[1].0).is_lt())
                && alternatives
                    .iter()
                    .all(|(_, alternative)| unions_in_order(alternative))
        }
        ValueType::Map { values: below, .. } | ValueType::List { items: below, .. } => {
            unions_in_order(below)
        }
        ValueType::Object { properties, .. } => properties
            .iter()
            .all(|(_, property)| unions_in_order(property)),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::{TypeError, VALUE_TYPES, value_type};
    use crate::overlay::ordered::Json;

    fn kind_of(name: &str) -> Result<(), TypeError> {
        let value = Json::Object(vec![("type".to_string(), Json::String(name.to_string()))]);
        let none = |_: &str, place: &str| super::fail(place, "names no type");
        value_type(&value, &none, "value", true).map(|_| ())
    }

    #[test]
    fn value_types_are_the_ones_value_type_reads() {
        let unread = |name: &str| {
            kind_of(name).is_err_and(|TypeError(message)| message.ends_with("has no value type"))
        };
        for name in VALUE_TYPES {
            assert!(!unread(name), "{name}");
        }
        assert!(unread("decimal"));
    }
}
