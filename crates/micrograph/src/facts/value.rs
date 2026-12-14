use std::cmp::Ordering;
use std::hash::BuildHasher;

use foldhash::fast::RandomState;
use hashbrown::HashTable;

use crate::facts::model::ValueId;
use crate::overlay::json::write_string;
use crate::overlay::types::{ValueType, is_hex, property_at};
use crate::util::js::{compare_code_units, number};
use crate::util::stack::deeper;

#[derive(Clone, PartialEq, Eq, Hash)]
enum Item {
    Null,
    Bool(bool),
    /// Integers exactly as written; other numbers as JavaScript writes them.
    Number(Box<str>),
    Text(Box<str>),
    List(Box<[ValueId]>),
    /// Members in code-unit order of their names.
    Object(Box<[(Box<str>, ValueId)]>),
}

/// The document's values, one item per distinct value.
pub struct Values {
    items: Vec<Item>,
    index: HashTable<ValueId>,
    hasher: RandomState,
}

/// A value as JSON; its column's type says what it is.
#[derive(Clone, Copy)]
pub enum Value<'d> {
    Null,
    Bool(bool),
    /// The number's text, exact for integers.
    Number(&'d str),
    Text(&'d str),
    List(ValueList<'d>),
    Object(ValueObject<'d>),
}

#[derive(Clone, Copy)]
pub struct ValueList<'d> {
    values: &'d Values,
    items: &'d [ValueId],
}

#[derive(Clone, Copy)]
pub struct ValueObject<'d> {
    values: &'d Values,
    members: &'d [(Box<str>, ValueId)],
}

impl Default for Values {
    fn default() -> Self {
        Values {
            items: Vec::new(),
            index: HashTable::new(),
            hasher: RandomState::default(),
        }
    }
}

impl Values {
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn get(&self, value: ValueId) -> Value<'_> {
        match &self.items[value as usize] {
            Item::Null => Value::Null,
            Item::Bool(bool) => Value::Bool(*bool),
            Item::Number(text) => Value::Number(text),
            Item::Text(text) => Value::Text(text),
            Item::List(items) => Value::List(ValueList {
                values: self,
                items,
            }),
            Item::Object(members) => Value::Object(ValueObject {
                values: self,
                members,
            }),
        }
    }

    fn intern(&mut self, item: Item) -> ValueId {
        let hash = self.hasher.hash_one(&item);
        let items = &self.items;
        if let Some(&found) = self.index.find(hash, |&id| items[id as usize] == item) {
            return found;
        }
        let id = self.items.len() as ValueId;
        self.items.push(item);
        let (items, hasher) = (&self.items, &self.hasher);
        self.index
            .insert_unique(hash, id, |&id| hasher.hash_one(&items[id as usize]));
        id
    }

    pub fn json(&mut self, value: &serde_json::Value) -> ValueId {
        let item = match value {
            serde_json::Value::Null => Item::Null,
            serde_json::Value::Bool(bool) => Item::Bool(*bool),
            serde_json::Value::Number(written) => Item::Number(number_text(written).into()),
            serde_json::Value::String(text) => Item::Text(text.as_str().into()),
            serde_json::Value::Array(items) => Item::List(
                items
                    .iter()
                    .map(|item| deeper(|| self.json(item)))
                    .collect(),
            ),
            serde_json::Value::Object(members) => {
                let mut members: Vec<(Box<str>, ValueId)> = members
                    .iter()
                    .map(|(name, member)| (name.as_str().into(), deeper(|| self.json(member))))
                    .collect();
                members.sort_by(|(x, _), (y, _)| compare_code_units(x, y));
                Item::Object(members.into())
            }
        };
        self.intern(item)
    }

    /// `from`'s value `value`, as an item of these values.
    pub fn copy(&mut self, from: &Values, value: ValueId) -> ValueId {
        let item = match &from.items[value as usize] {
            Item::List(items) => Item::List(
                items
                    .iter()
                    .map(|&item| deeper(|| self.copy(from, item)))
                    .collect(),
            ),
            Item::Object(members) => Item::Object(
                members
                    .iter()
                    .map(|(name, member)| (name.clone(), deeper(|| self.copy(from, *member))))
                    .collect(),
            ),
            item => item.clone(),
        };
        self.intern(item)
    }

    pub fn write_canonical(&self, value: ValueId, out: &mut String) {
        match &self.items[value as usize] {
            Item::Null => out.push_str("null"),
            Item::Bool(bool) => out.push_str(if *bool { "true" } else { "false" }),
            Item::Number(text) => out.push_str(text),
            Item::Text(text) => write_string(text, out),
            Item::List(items) => {
                out.push('[');
                for (at, &item) in items.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    deeper(|| self.write_canonical(item, out));
                }
                out.push(']');
            }
            Item::Object(members) => {
                out.push('{');
                for (at, (name, member)) in members.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    write_string(name, out);
                    out.push(':');
                    deeper(|| self.write_canonical(*member, out));
                }
                out.push('}');
            }
        }
    }

    pub fn canonical(&self, value: ValueId) -> String {
        let mut out = String::new();
        self.write_canonical(value, &mut out);
        out
    }

    /// The values `used` holds or reaches, renumbered in canonical JSON
    /// order; `order[old]` is a value's new id, `u32::MAX` for one dropped.
    pub fn into_canonical(self, used: &[bool]) -> (Values, Vec<ValueId>) {
        let mut kept = used.to_vec();
        kept.resize(self.items.len(), false);
        for value in (0..self.items.len()).rev() {
            if !kept[value] {
                continue;
            }
            match &self.items[value] {
                Item::List(items) => items.iter().for_each(|&item| kept[item as usize] = true),
                Item::Object(members) => members
                    .iter()
                    .for_each(|(_, member)| kept[*member as usize] = true),
                _ => {}
            }
        }
        let texts: Vec<Option<String>> = (0..self.items.len())
            .map(|value| kept[value].then(|| self.canonical(value as ValueId)))
            .collect();
        let mut sorted: Vec<ValueId> = (0..self.items.len() as ValueId)
            .filter(|&value| kept[value as usize])
            .collect();
        sorted.sort_by(|&x, &y| {
            compare_code_units(
                texts[x as usize].as_deref().unwrap_or_default(),
                texts[y as usize].as_deref().unwrap_or_default(),
            )
        });
        drop(texts);
        let mut order = vec![ValueId::MAX; self.items.len()];
        for (new, &old) in sorted.iter().enumerate() {
            order[old as usize] = new as ValueId;
        }
        let mut items: Vec<Option<Item>> = self.items.into_iter().map(Some).collect();
        let mut renumbered = Values::default();
        for &old in &sorted {
            let item = match items[old as usize].take().expect("each value once") {
                Item::List(list) => {
                    Item::List(list.iter().map(|&item| order[item as usize]).collect())
                }
                Item::Object(members) => Item::Object(
                    members
                        .into_vec()
                        .into_iter()
                        .map(|(name, member)| (name, order[member as usize]))
                        .collect(),
                ),
                item => item,
            };
            renumbered.intern(item);
        }
        (renumbered, order)
    }

    pub fn accepts(&self, value_type: &ValueType, id: ValueId) -> bool {
        let value_type = named(value_type);
        let value = self.get(id);
        match value_type {
            ValueType::Named { .. } => unreachable!("named types are followed"),
            ValueType::String => matches!(value, Value::Text(_)),
            ValueType::Hex { bytes } => matches!(value, Value::Text(text)
                if is_hex(text) && bytes.is_none_or(|bytes| text.len() as f64 == 2.0 * bytes)),
            ValueType::Natural => {
                matches!(value, Value::Number(text) if text.bytes().all(|byte| byte.is_ascii_digit()))
            }
            ValueType::True => matches!(value, Value::Bool(true)),
            ValueType::Null => matches!(value, Value::Null),
            ValueType::Boolean => matches!(value, Value::Bool(_)),
            ValueType::Enum(names) => {
                matches!(value, Value::Text(text) if names.iter().any(|name| name == text))
            }
            ValueType::Json => true,
            ValueType::Map { values, min_items } => match value {
                Value::Object(members) => {
                    members.len() as f64 >= *min_items
                        && members
                            .ids()
                            .all(|(_, member)| deeper(|| self.accepts(values, member)))
                }
                _ => false,
            },
            ValueType::List { items, min_items } => match value {
                Value::List(list) => {
                    list.len() as f64 >= *min_items
                        && list
                            .ids()
                            .iter()
                            .all(|&item| deeper(|| self.accepts(items, item)))
                }
                _ => false,
            },
            ValueType::Union(alternatives) => alternatives
                .iter()
                .any(|(_, alternative)| deeper(|| self.accepts(alternative, id))),
            ValueType::Object {
                properties,
                needed,
                needs,
                ..
            } => match value {
                Value::Object(members) => {
                    let mut present = 0;
                    for (name, member) in members.ids() {
                        let Some(at) = property_at(properties, name) else {
                            return false;
                        };
                        if !deeper(|| self.accepts(&properties[at].1, member)) {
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
}

fn named(mut value_type: &ValueType) -> &ValueType {
    while let ValueType::Named { value, .. } = value_type {
        value_type = value;
    }
    value_type
}

fn number_text(written: &serde_json::Number) -> String {
    if let Some(natural) = written.as_u64() {
        return natural.to_string();
    }
    if let Some(integer) = written.as_i64() {
        return integer.to_string();
    }
    number(written.as_f64().expect("a JSON number is finite"))
}

impl<'d> ValueList<'d> {
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn ids(&self) -> &'d [ValueId] {
        self.items
    }

    pub fn get(&self, at: usize) -> Option<Value<'d>> {
        self.items.get(at).map(|&item| self.values.get(item))
    }

    pub fn iter(&self) -> impl Iterator<Item = Value<'d>> + 'd {
        let values = self.values;
        self.items.iter().map(move |&item| values.get(item))
    }
}

impl<'d> ValueObject<'d> {
    pub fn len(&self) -> usize {
        self.members.len()
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// Members in code-unit order of their names.
    pub fn ids(&self) -> impl Iterator<Item = (&'d str, ValueId)> + 'd {
        self.members.iter().map(|(name, member)| (&**name, *member))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&'d str, Value<'d>)> + 'd {
        let values = self.values;
        self.ids()
            .map(move |(name, member)| (name, values.get(member)))
    }

    pub fn get(&self, name: &str) -> Option<Value<'d>> {
        self.members
            .binary_search_by(|(member, _)| compare_code_units(member, name))
            .ok()
            .map(|at| self.values.get(self.members[at].1))
    }
}

pub fn compare_canonical(values: &Values, x: ValueId, y: ValueId) -> Ordering {
    compare_code_units(&values.canonical(x), &values.canonical(y))
}
