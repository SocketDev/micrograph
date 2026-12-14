use crate::facts::codec::layout::{is_reference, is_unit};
use crate::facts::model::ValueId;
use crate::facts::value::{Value, Values};
use crate::overlay::types::{Type, ValueType};
use crate::util::i_json::GRAPH_MAX_DEPTH;
use crate::util::stack::deeper;

/// Where a relation's column in place opens: document, `g`, graph, relation, column.
const IN_PLACE: usize = 5;
/// Where a table's column opens: document, `v`, table.
const IN_TABLE: usize = 3;

/// Whether `value` nests within `GRAPH_MAX_DEPTH` at its deepest place (§8 Depth).
pub fn fits(values: &Values, value_type: &Type, value: ValueId) -> bool {
    Depth { values }.top(value_type, value, IN_PLACE) <= GRAPH_MAX_DEPTH
}

struct Depth<'v> {
    values: &'v Values,
}

impl Depth<'_> {
    /// The deepest bracket of `value` alone in a top-level column opened at
    /// `level`, wrapped in `[count, …]` where its type lets the column not
    /// tell its count.
    fn top(&self, value_type: &Type, value: ValueId, level: usize) -> usize {
        if may_wrap(value_type) {
            level.max(self.column(value_type, Some(value), level + 1, true))
        } else {
            self.column(value_type, Some(value), level, true)
        }
    }

    /// The deepest bracket of a column holding `value` alone, or nothing,
    /// opened at `level`; `level - 1` where it opens none.
    fn column(&self, value_type: &Type, value: Option<ValueId>, level: usize, top: bool) -> usize {
        if !top && is_reference(value_type) {
            return match value {
                Some(value) => (level - 1).max(self.top(value_type, value, IN_TABLE)),
                None => level - 1,
            };
        }
        let get = |value: ValueId| self.values.get(value);
        match value_type.named() {
            ValueType::Named { .. } => unreachable!("resolved"),
            ValueType::String => level - usize::from(value.is_none()),
            ValueType::Natural
            | ValueType::Boolean
            | ValueType::Enum(_)
            | ValueType::True
            | ValueType::Null => level - 1,
            ValueType::Hex { .. } => level,
            ValueType::Json => level + value.map_or(0, |value| json_depth(get(value))),
            ValueType::List { items, .. } => {
                let held = match value.map(get) {
                    Some(Value::List(list)) => list.ids().collect(),
                    _ => Vec::new(),
                };
                level.max(self.items(items, &held, level + 1))
            }
            ValueType::Map { values, .. } => {
                let held: Vec<ValueId> = match value.map(get) {
                    Some(Value::Object(object)) => object.ids().map(|(_, member)| member).collect(),
                    _ => Vec::new(),
                };
                let keys = if held.is_empty() { level } else { level + 1 };
                keys.max(self.items(values, &held, level + 1))
            }
            ValueType::Object {
                properties, needed, ..
            } => {
                let Some(Value::Object(object)) = value.map(get) else {
                    return level;
                };
                let mut deepest = level;
                for (name, member) in object.ids() {
                    let Some(at) = properties.iter().position(|(known, _)| known == name) else {
                        continue;
                    };
                    let property = &properties[at].1;
                    deepest = deepest.max(if needed[at] {
                        deeper(|| self.column(property, Some(member), level + 1, false))
                    } else {
                        (level + 1).max(deeper(|| {
                            self.column(property, Some(member), level + 2, false)
                        }))
                    });
                }
                deepest
            }
            ValueType::Union(alternatives) => {
                let Some(value) = value else {
                    return level + 1;
                };
                let alternative = alternatives
                    .iter()
                    .find(|(_, alternative)| self.values.accepts(alternative, value))
                    .map(|(_, alternative)| alternative);
                match alternative {
                    Some(alternative) => (level + 1).max(deeper(|| {
                        self.column(alternative, Some(value), level + 2, false)
                    })),
                    None => level + 1,
                }
            }
        }
    }

    fn items(&self, value_type: &Type, held: &[ValueId], level: usize) -> usize {
        if held.is_empty() {
            return deeper(|| self.column(value_type, None, level, false));
        }
        held.iter()
            .map(|&item| deeper(|| self.column(value_type, Some(item), level, false)))
            .max()
            .unwrap_or(level - 1)
    }
}

fn json_depth(value: Value<'_>) -> usize {
    match value {
        Value::List(list) => {
            1 + list
                .iter()
                .map(|item| deeper(|| json_depth(item)))
                .max()
                .unwrap_or(0)
        }
        Value::Object(object) => {
            1 + object
                .iter()
                .map(|(_, member)| deeper(|| json_depth(member)))
                .max()
                .unwrap_or(0)
        }
        _ => 0,
    }
}

/// Whether a top-level column of the type may not tell its count, which
/// only an object column does where no member it requires tells it.
fn may_wrap(value_type: &Type) -> bool {
    match value_type.named() {
        ValueType::Object {
            properties, needed, ..
        } => !properties
            .iter()
            .zip(needed.iter())
            .any(|((_, property), &needed)| needed && tells(property)),
        _ => false,
    }
}

fn tells(value_type: &Type) -> bool {
    if is_unit(value_type) {
        return false;
    }
    if is_reference(value_type) {
        return true;
    }
    match value_type.named() {
        ValueType::Object {
            properties, needed, ..
        } => properties
            .iter()
            .zip(needed.iter())
            .any(|((_, property), &needed)| needed && deeper(|| tells(property))),
        _ => true,
    }
}
