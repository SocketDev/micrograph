use crate::facts::model::{Predicate, PredicateId, Sort, Union};
use crate::overlay::ordered::Json;
use crate::overlay::types::{Type, ValueType, named_types, same_type};
use crate::util::seeded::HashMap;
use crate::work::{Done, error};

const DEFINE_KEYS: [&str; 8] = ["p", "m", "d", "n", "i", "r", "u", "c"];
const GRAPH_KEYS: [&str; 8] = ["t", "s", "n", "m", "r", "p", "g", "e"];
pub const CONTEXTS: &str = "#";

pub fn define_key(predicate: PredicateId) -> &'static str {
    DEFINE_KEYS[predicate as usize]
}

pub struct DeclarationKeys {
    pub block: &'static str,
    pub name: &'static str,
    pub columns: &'static str,
    pub value: &'static str,
    pub uses: &'static str,
}

pub const DECLARATION_KEYS: DeclarationKeys = DeclarationKeys {
    block: "e",
    name: "n",
    columns: "c",
    value: "v",
    uses: "u",
};

/// The built-ins' keys, then the declared predicates': a spec predicate's
/// letter, a built-in's name, a declared predicate's name or, where a
/// built-in or another declared predicate has the name or it is a letter,
/// `name#i`, built-ins first then in declaration order.
pub fn keys(built_ins: &[Predicate], declared: &[&str]) -> Vec<String> {
    let mut keys = Vec::with_capacity(built_ins.len() + declared.len());
    for (at, predicate) in built_ins.iter().enumerate() {
        keys.push(if at < DEFINE_KEYS.len() {
            DEFINE_KEYS[at].to_string()
        } else if at < DEFINE_KEYS.len() + GRAPH_KEYS.len() {
            GRAPH_KEYS[at - DEFINE_KEYS.len()].to_string()
        } else {
            predicate.name.to_string()
        });
    }
    let names: Vec<&str> = built_ins
        .iter()
        .map(|predicate| &*predicate.name)
        .chain(declared.iter().copied())
        .collect();
    keys.extend(numbered(&names, is_letter).skip(built_ins.len()));
    keys
}

fn is_letter(name: &str) -> bool {
    DEFINE_KEYS.contains(&name) || GRAPH_KEYS.contains(&name)
}

pub(crate) fn numbered<'n>(
    names: &'n [&'n str],
    always: impl Fn(&str) -> bool + 'n,
) -> impl Iterator<Item = String> + 'n {
    let mut total: HashMap<&str, usize> = HashMap::default();
    for name in names {
        *total.entry(name).or_default() += 1;
    }
    let mut seen: HashMap<&str, usize> = HashMap::default();
    names.iter().map(move |&name| {
        let place = seen.entry(name).or_default();
        *place += 1;
        if total[name] == 1 && !always(name) {
            name.to_string()
        } else {
            format!("{name}#{}", *place - 1)
        }
    })
}

/// `None` keeps the place of a declaration a reader skips, so later keys do not shift.
pub fn named_tables(
    built_ins: &[Predicate],
    declared: &[(&str, Option<Type>)],
) -> Vec<(String, Option<Type>)> {
    let mut found: Vec<(String, Type)> = Vec::new();
    for predicate in built_ins {
        for sort in predicate.columns.iter() {
            if let Sort::Value(value_type) = sort {
                named_types(value_type, &mut found);
            }
        }
    }
    let mut tables: Vec<(String, Option<Type>)> = Vec::new();
    for (name, value) in found {
        let named: Type = std::sync::Arc::new(ValueType::Named {
            name: name.clone(),
            shared: false,
            value,
        });
        if !tables
            .iter()
            .any(|(_, known)| known.as_ref().is_some_and(|known| same_type(known, &named)))
        {
            tables.push((name, Some(named)));
        }
    }
    let built_in_types = tables.len();
    for (name, named) in declared {
        let of_built_in = named.as_ref().is_some_and(|named| {
            tables[..built_in_types]
                .iter()
                .any(|(_, known)| known.as_ref().is_some_and(|known| same_type(known, named)))
        });
        if !of_built_in {
            tables.push((name.to_string(), named.clone()));
        }
    }
    let names: Vec<&str> = tables.iter().map(|(name, _)| name.as_str()).collect();
    numbered(&names, |_| false)
        .zip(tables.iter().map(|(_, named)| named.clone()))
        .collect()
}

pub fn type_name(named: &Type) -> &str {
    match &**named {
        ValueType::Named { name, .. } => name,
        _ => unreachable!("a named type"),
    }
}

/// A named table type, written nested as codes into its table.
pub fn is_reference(value_type: &Type) -> bool {
    matches!(&**value_type, ValueType::Named { .. }) && is_table_kind(value_type, false)
}

pub fn table_key(key: &str, column: usize, value_columns: usize) -> String {
    if value_columns > 1 {
        format!("{key}/{column}")
    } else {
        format!("{key}/")
    }
}

/// Whether values of the type are table items: by kind, and a string only as a fact's column.
pub fn is_table_kind(value_type: &ValueType, fact_column: bool) -> bool {
    match value_type.named() {
        ValueType::Object { .. }
        | ValueType::List { .. }
        | ValueType::Map { .. }
        | ValueType::Union(_)
        | ValueType::Json
        | ValueType::Hex { .. } => true,
        ValueType::String => fact_column,
        _ => false,
    }
}

pub fn is_unit(value_type: &ValueType) -> bool {
    matches!(value_type.named(), ValueType::True | ValueType::Null)
}

pub fn column_json(sort: &Sort) -> Option<(Json, Vec<(String, Type)>)> {
    let word = |name: &str| Json::String(name.to_string());
    Some(match sort {
        Sort::Word => (word("word"), Vec::new()),
        Sort::Dependency => (word("dependency"), Vec::new()),
        Sort::Group => (word("group"), Vec::new()),
        Sort::Workspace => (word("workspace"), Vec::new()),
        Sort::Union(union) => (
            Json::Array(
                union
                    .sorts()
                    .map(|sort| column_json(sort).expect("a term sort").0)
                    .collect(),
            ),
            Vec::new(),
        ),
        Sort::Value(value_type) => value_type.json()?,
    })
}

pub fn identity(predicate: &Predicate) -> Done<String> {
    let mut parts = vec![Json::String(predicate.name.to_string())];
    let mut pending: Vec<Type> = Vec::new();
    let mut seen: Vec<Type> = Vec::new();
    for sort in &predicate.columns {
        let Some((json, named)) = column_json(sort) else {
            return error(format!("{} names two types of one name", predicate.name));
        };
        parts.push(json);
        pending.extend(named.into_iter().map(|(_, named)| named));
    }
    while let Some(named) = pending.pop() {
        if seen.iter().any(|known| same_type(known, &named)) {
            continue;
        }
        let ValueType::Named { name, value, .. } = &*named else {
            unreachable!("a named type");
        };
        let Some((json, used)) = value.json() else {
            return error(format!("Type {name} names two types of one name"));
        };
        parts.push(Json::Array(vec![Json::String(name.to_string()), json]));
        pending.extend(used.into_iter().map(|(_, used)| used));
        seen.push(named);
    }
    Ok(Json::Array(parts).canonical())
}

pub fn term_sort(column: &Json) -> Option<Sort> {
    match column {
        Json::String(name) => match name.as_str() {
            "word" => Some(Sort::Word),
            "dependency" => Some(Sort::Dependency),
            "group" => Some(Sort::Group),
            "workspace" => Some(Sort::Workspace),
            _ => None,
        },
        Json::Array(sorts) => {
            let sorts: Option<Vec<Sort>> = sorts
                .iter()
                .map(|sort| match sort {
                    Json::String(_) => term_sort(sort),
                    _ => None,
                })
                .collect();
            Union::of(&sorts?).map(Sort::Union)
        }
        _ => None,
    }
}

pub fn context(predicate: &Predicate) -> &[Sort] {
    let end = predicate
        .columns
        .iter()
        .position(|sort| matches!(sort, Sort::Value(_)))
        .unwrap_or(predicate.columns.len());
    &predicate.columns[..end]
}

/// The context a relation may take from a contexts list: a value column follows it.
pub fn listed_context(predicate: &Predicate) -> Option<&[Sort]> {
    let context = context(predicate);
    (!context.is_empty() && context.len() < predicate.columns.len()).then_some(context)
}

pub fn same_context(x: &[Sort], y: &[Sort]) -> bool {
    x.len() == y.len() && x.iter().zip(y).all(|(x, y)| x.same(y))
}
