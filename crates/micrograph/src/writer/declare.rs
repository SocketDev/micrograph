use serde_json::{Map, Value};

use crate::facts::{Builder, PredicateId, Sort, TypeId, Union};
use crate::util::seeded::HashMap;
use crate::work::{Done, error};

/// Declares `[name, entry]` pairs: a predicate `{ context, value?, written? }`
/// or `{ context, values, written? }`, its context the sorts of its term
/// columns and `values` the types of its value columns, or a named type
/// `{ value }`. A value type names a named type as `{ "type": "ref", "name": … }`,
/// which may carry the type as `value`. Gives the predicates' ids in order,
/// and those declared `written: false`.
pub(crate) fn declare(
    builder: &mut Builder,
    declarations: &Value,
) -> Done<(Vec<PredicateId>, Vec<PredicateId>)> {
    let Some(entries) = declarations.as_array() else {
        return error("Declarations are a list of [name, entry] pairs");
    };
    let mut named: HashMap<String, Value> = HashMap::default();
    let mut predicates = Vec::new();
    for pair in entries {
        let (Some(name), Some(entry)) = (pair.get(0).and_then(Value::as_str), pair.get(1)) else {
            return error("A declaration is a [name, entry] pair");
        };
        let Some(keys) = entry.as_object() else {
            return error(format!("Declaration {name} is no object"));
        };
        let known: &[&str] = match (entry.get("context"), entry.get("value")) {
            (Some(_), _) => {
                predicates.push((name, entry));
                &["context", "value", "values", "written"]
            }
            (None, Some(value)) => {
                define(&mut named, name, value)?;
                &["value"]
            }
            (None, None) => {
                return error(format!("Declaration {name} has neither context nor value"));
            }
        };
        if let Some(key) = keys.keys().find(|key| !known.contains(&key.as_str())) {
            return error(format!("Declaration {name} takes no key {key}"));
        }
    }
    let mut types = Types {
        named,
        declared: HashMap::default(),
        declaring: Vec::new(),
    };
    let mut ids = Vec::with_capacity(predicates.len());
    let mut unwritten = Vec::new();
    let mut writes = Vec::with_capacity(predicates.len());
    for (name, entry) in predicates {
        let mut sorts = context(name, entry.get("context"))?;
        let values = match (entry.get("value"), entry.get("values")) {
            (None, None) => &[][..],
            (Some(value), None) => std::slice::from_ref(value),
            (None, Some(Value::Array(values))) => values.as_slice(),
            (None, Some(_)) => return error(format!("Predicate {name}'s values are a list")),
            (Some(_), Some(_)) => {
                return error(format!("Predicate {name} has both value and values"));
            }
        };
        for value in values {
            let (value, uses) = types.plain(builder, value)?;
            sorts.push(Sort::Value(builder.compile(&value, name, &uses)?));
        }
        let id = builder.declare_sorts(name, sorts)?;
        let built_in = builder.predicates()[id as usize].built_in;
        if !built_in
            && builder
                .predicates()
                .iter()
                .any(|known| known.built_in && &*known.name == name)
        {
            return error(format!("Predicate {name} is built in, with other columns"));
        }
        let written = match entry.get("written") {
            None | Some(Value::Bool(true)) => true,
            Some(Value::Bool(false)) => false,
            Some(_) => return error(format!("Predicate {name}'s written is true or false")),
        };
        if !written && built_in {
            return error(format!("Predicate {name} is built in, so it is written"));
        }
        match ids.iter().position(|&known| known == id) {
            Some(at) if writes[at] != written => {
                return error(format!("Predicate {name} is declared written and not"));
            }
            Some(_) => {}
            None if !written => unwritten.push(id),
            None => {}
        }
        ids.push(id);
        writes.push(written);
    }
    Ok((ids, unwritten))
}

fn define(named: &mut HashMap<String, Value>, name: &str, value: &Value) -> Done<()> {
    match named.get(name) {
        Some(known) if known != value => error(format!("Type {name} is defined twice apart")),
        Some(_) => Ok(()),
        None => {
            named.insert(name.to_string(), value.clone());
            Ok(())
        }
    }
}

fn context(name: &str, context: Option<&Value>) -> Done<Vec<Sort>> {
    let Some(Value::Array(sorts)) = context else {
        return error(format!("Predicate {name}'s context is a list of sorts"));
    };
    let sort = |sort: &Value| match sort.as_str() {
        Some("word") => Ok(Sort::Word),
        Some("workspace") => Ok(Sort::Workspace),
        Some("group") => Ok(Sort::Group),
        Some("dependency") => Ok(Sort::Dependency),
        _ => error(format!("Predicate {name} names no sort {sort}")),
    };
    sorts
        .iter()
        .map(|column| match column {
            Value::Array(union) => {
                let sorts = union.iter().map(sort).collect::<Done<Vec<Sort>>>()?;
                match Union::of(&sorts) {
                    Some(union) => Ok(Sort::Union(union)),
                    None => error(format!(
                        "Predicate {name} has a union of {column}, not of two or more distinct sorts"
                    )),
                }
            }
            column => sort(column),
        })
        .collect()
}

struct Types {
    named: HashMap<String, Value>,
    declared: HashMap<String, TypeId>,
    declaring: Vec<String>,
}

impl Types {
    /// `value` with each ref as `{ "ref": name }`, and the named types it uses.
    fn plain(&mut self, builder: &mut Builder, value: &Value) -> Done<(Value, Vec<TypeId>)> {
        let mut uses = Vec::new();
        let plain = self.rewrite(builder, value, &mut uses)?;
        uses.sort_unstable();
        uses.dedup();
        Ok((plain, uses))
    }

    fn rewrite(
        &mut self,
        builder: &mut Builder,
        value: &Value,
        uses: &mut Vec<TypeId>,
    ) -> Done<Value> {
        let Value::Object(members) = value else {
            return Ok(value.clone());
        };
        if members.get("type").and_then(Value::as_str) == Some("ref") {
            let Some(name) = members.get("name").and_then(Value::as_str) else {
                return error("A ref names no type");
            };
            uses.push(self.named_type(builder, name, members.get("value"))?);
            let mut plain = Map::new();
            plain.insert("ref".into(), Value::String(name.into()));
            return Ok(Value::Object(plain));
        }
        let mut plain = Map::with_capacity(members.len());
        for (key, member) in members {
            let member = match key.as_str() {
                "properties" | "alternatives" => match member {
                    Value::Object(inner) => {
                        let mut rewritten = Map::with_capacity(inner.len());
                        for (name, inner) in inner {
                            rewritten.insert(name.clone(), self.rewrite(builder, inner, uses)?);
                        }
                        Value::Object(rewritten)
                    }
                    _ => member.clone(),
                },
                "items" | "values" => self.rewrite(builder, member, uses)?,
                _ => member.clone(),
            };
            plain.insert(key.clone(), member);
        }
        Ok(Value::Object(plain))
    }

    fn named_type(
        &mut self,
        builder: &mut Builder,
        name: &str,
        given: Option<&Value>,
    ) -> Done<TypeId> {
        if let Some(given) = given {
            define(&mut self.named, name, given)?;
        }
        if let Some(&found) = self.declared.get(name) {
            return Ok(found);
        }
        if self.declaring.iter().any(|declaring| declaring == name) {
            return error(format!("Type {name} holds itself"));
        }
        let Some(value) = self.named.get(name).cloned() else {
            return error(format!("No type {name}"));
        };
        self.declaring.push(name.to_string());
        let (plain, uses) = self.plain(builder, &value)?;
        self.declaring.pop();
        let id = builder.declare_type(name, &plain, &uses)?;
        self.declared.insert(name.to_string(), id);
        Ok(id)
    }
}
