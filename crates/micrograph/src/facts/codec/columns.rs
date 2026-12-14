use crate::facts::codec::layout::{is_reference, is_unit};
use crate::facts::codec::numbers::{Nat, numbers_json, read_numbers};
use crate::facts::model::{Skipped, ValueId};
use crate::facts::value::{EXACT, Value, Values};
use crate::overlay::chunks::hex;
use crate::overlay::items::canonical_base64;
use crate::overlay::json::write_string;
use crate::overlay::types::{Type, ValueType, property_at};
use crate::overlay::write::items::hex_base64;
use crate::util::js::compare_code_units;
use crate::util::seeded::HashMap;
use crate::util::stack::deeper;
use crate::work::{Done, Ticket, error};
use std::cell::RefCell;

pub struct Writing<'a> {
    pub values: &'a Values,
    pub pool: Option<&'a HashMap<Box<str>, Nat>>,
    pub counted: Option<&'a mut HashMap<Box<str>, usize>>,
    pub code: &'a dyn Fn(&Type, ValueId) -> Nat,
}

pub fn scalar_code(values: &Values, value_type: &ValueType, value: ValueId) -> Nat {
    match (value_type.named(), values.get(value)) {
        (ValueType::Natural, Value::Number(text)) => {
            text.parse().expect("a natural a numeral holds")
        }
        (ValueType::Boolean, Value::Bool(bool)) => Nat::from(bool),
        (ValueType::Enum(names), Value::Text(text)) => names
            .iter()
            .position(|name| name == text)
            .expect("an enum's value")
            as Nat,
        _ => unreachable!("a scalar's value"),
    }
}

pub fn scalar_id(values: &mut Values, value_type: &ValueType, code: Nat) -> Done<ValueId> {
    Ok(match value_type.named() {
        ValueType::Natural => values.number(&code.to_string()),
        ValueType::Boolean if code < 2 => values.boolean(code == 1),
        ValueType::Enum(names) => match names.get(index(code)) {
            Some(name) => values.string(name),
            None => return error("An enum's index is out of range"),
        },
        _ => return error("A value is out of its type's range"),
    })
}

impl Writing<'_> {
    /// Returns whether the column tells its item count.
    pub fn column(
        &mut self,
        value_type: &Type,
        values: &[ValueId],
        top: bool,
        out: &mut String,
    ) -> bool {
        if !top && is_reference(value_type) {
            let codes: Vec<Nat> = values
                .iter()
                .map(|&value| (self.code)(value_type, value))
                .collect();
            numbers_json(&codes, out);
            return true;
        }
        match value_type.named() {
            ValueType::Named { .. } => unreachable!("resolved"),
            ValueType::String => {
                let texts: Vec<&str> = values
                    .iter()
                    .map(|&value| text(self.values.get(value)))
                    .collect();
                self.strings(&texts, out);
            }
            ValueType::Natural | ValueType::Boolean | ValueType::Enum(_) => {
                let codes: Vec<Nat> = values
                    .iter()
                    .map(|&value| scalar_code(self.values, value_type, value))
                    .collect();
                numbers_json(&codes, out);
            }
            ValueType::True | ValueType::Null => out.push_str("\"\""),
            ValueType::Hex { .. } => {
                out.push('[');
                for (at, &value) in values.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    out.push('"');
                    out.push_str(&hex_base64(text(self.values.get(value))));
                    out.push('"');
                }
                out.push(']');
            }
            ValueType::Json => {
                out.push('[');
                for (at, &value) in values.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    self.values.write_canonical(value, out);
                }
                out.push(']');
            }
            ValueType::List { items, .. } => {
                let mut lengths = Vec::with_capacity(values.len());
                let mut flat = Vec::new();
                for &value in values {
                    let Value::List(list) = self.values.get(value) else {
                        unreachable!("a list's value");
                    };
                    lengths.push(list.len() as Nat);
                    flat.extend(list.ids());
                }
                out.push('[');
                numbers_json(&lengths, out);
                out.push(',');
                deeper(|| self.column(items, &flat, false, out));
                out.push(']');
            }
            ValueType::Map { values: below, .. } => {
                let mut lengths = Vec::with_capacity(values.len());
                let (mut names, mut flat) = (Vec::new(), Vec::new());
                for &value in values {
                    let Value::Object(object) = self.values.get(value) else {
                        unreachable!("a map's value");
                    };
                    lengths.push(object.len() as Nat);
                    for (name, member) in object.ids() {
                        names.push(name);
                        flat.push(member);
                    }
                }
                out.push('[');
                numbers_json(&lengths, out);
                out.push(',');
                self.strings(&names, out);
                out.push(',');
                deeper(|| self.column(below, &flat, false, out));
                out.push(']');
            }
            ValueType::Object {
                properties, needed, ..
            } => {
                let mut present: Vec<Vec<Nat>> = vec![Vec::new(); properties.len()];
                let mut held: Vec<Vec<ValueId>> = vec![Vec::new(); properties.len()];
                for (item, &value) in values.iter().enumerate() {
                    let Value::Object(object) = self.values.get(value) else {
                        unreachable!("an object's value");
                    };
                    for (member, id) in object.ids() {
                        if let Some(at) = properties.iter().position(|(name, _)| name == member) {
                            present[at].push(item as Nat);
                            held[at].push(id);
                        }
                    }
                }
                let mut counts = false;
                out.push('{');
                let mut first = true;
                for (at, ((name, property), (present, held))) in
                    properties.iter().zip(present.iter().zip(&held)).enumerate()
                {
                    if present.is_empty() {
                        continue;
                    }
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    write_string(name, out);
                    out.push(':');
                    let every = present.len() == values.len();
                    if needed[at] {
                        let tells = deeper(|| self.column(property, held, false, out));
                        counts |= tells && !is_unit(property);
                    } else {
                        out.push('[');
                        if every {
                            out.push_str("\"\"");
                        } else {
                            numbers_json(&gaps(present), out);
                        }
                        out.push(',');
                        let tells = deeper(|| self.column(property, held, false, out));
                        counts |= every && tells && !is_unit(property);
                        out.push(']');
                    }
                }
                out.push('}');
                return counts;
            }
            ValueType::Union(alternatives) => {
                let mut tags = Vec::with_capacity(values.len());
                let mut held: Vec<Vec<ValueId>> = vec![Vec::new(); alternatives.len()];
                for &value in values {
                    let tag = alternatives
                        .iter()
                        .position(|(_, alternative)| self.values.accepts(alternative, value))
                        .expect("a union's value");
                    tags.push(tag as Nat);
                    held[tag].push(value);
                }
                out.push('[');
                numbers_json(&tags, out);
                out.push_str(",{");
                let mut first = true;
                for ((name, alternative), held) in alternatives.iter().zip(&held) {
                    if held.is_empty() {
                        continue;
                    }
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    write_string(name, out);
                    out.push(':');
                    deeper(|| self.column(alternative, held, false, out));
                }
                out.push_str("}]");
            }
        }
        true
    }

    fn strings(&mut self, texts: &[&str], out: &mut String) {
        if let Some(counted) = self.counted.as_deref_mut() {
            for &text in texts {
                *counted.entry(text.into()).or_default() += 1;
            }
        }
        let pool = self.pool.filter(|pool| !pool.is_empty());
        let codes: Option<Vec<Nat>> = texts
            .iter()
            .map(|&text| pool.and_then(|pool| pool.get(text)).copied())
            .collect();
        if let Some(codes) = codes {
            numbers_json(&codes, out);
            return;
        }
        out.push('[');
        for (at, &text) in texts.iter().enumerate() {
            if at > 0 {
                out.push(',');
            }
            match pool.and_then(|pool| pool.get(text)) {
                Some(index) => out.push_str(&index.to_string()),
                None => write_string(text, out),
            }
        }
        out.push(']');
    }
}

fn text(value: Value<'_>) -> &str {
    match value {
        Value::Text(text) => text,
        _ => unreachable!("a string's value"),
    }
}

pub fn gaps(sorted: &[Nat]) -> Vec<Nat> {
    let mut previous = 0;
    sorted
        .iter()
        .map(|&at| {
            let gap = at - previous;
            previous = at;
            gap
        })
        .collect()
}

pub struct Reading<'a> {
    pub values: &'a mut Values,
    pub strings: &'a [String],
    pub ticket: &'a RefCell<Ticket>,
    pub item: &'a mut dyn FnMut(&mut Values, &Type, Nat) -> Done<ValueId>,
    /// None while a column is read only for its count.
    pub path: String,
    pub skipped: Option<&'a RefCell<Vec<Skipped>>>,
}

/// Which items of an object column a member holds.
enum Present {
    Every(usize),
    At(Vec<usize>),
}

impl Present {
    fn len(&self) -> usize {
        match self {
            Present::Every(count) => *count,
            Present::At(items) => items.len(),
        }
    }

    fn get(&self, at: usize) -> Option<usize> {
        match self {
            Present::Every(count) => (at < *count).then_some(at),
            Present::At(items) => items.get(at).copied(),
        }
    }
}

impl Reading<'_> {
    fn below<T>(&mut self, segment: &str, read: impl FnOnce(&mut Self) -> T) -> T {
        let length = self.path.len();
        self.path.push('.');
        self.path.push_str(segment);
        let read = deeper(|| read(self));
        self.path.truncate(length);
        read
    }

    fn charge(&self, count: usize) -> Done<()> {
        match count.checked_mul(size_of::<ValueId>()) {
            Some(bytes) => self.ticket.borrow_mut().add(bytes),
            None => error("A column's count is past what memory holds"),
        }
    }

    pub fn column(
        &mut self,
        value_type: &Type,
        column: &serde_json::Value,
        count: Option<usize>,
        top: bool,
    ) -> Done<Vec<ValueId>> {
        use serde_json::Value as J;
        if !top && is_reference(value_type) {
            let codes = read_numbers(column, &mut self.ticket.borrow_mut())?;
            return codes
                .into_iter()
                .map(|code| (self.item)(self.values, value_type, code))
                .collect();
        }
        let at = value_type.named();
        let ticket = self.ticket;
        let numbers = |column: &J| read_numbers(column, &mut ticket.borrow_mut());
        Ok(match at {
            ValueType::Named { .. } => unreachable!("resolved"),
            ValueType::String => self.strings(column)?,
            ValueType::Natural | ValueType::Boolean | ValueType::Enum(_) => numbers(column)?
                .into_iter()
                .map(|code| scalar_id(self.values, value_type, code))
                .collect::<Done<Vec<ValueId>>>()?,
            ValueType::True | ValueType::Null => {
                let Some(count) = count else {
                    return error("a unit column does not tell its count");
                };
                let unit = if matches!(at, ValueType::True) {
                    self.values.boolean(true)
                } else {
                    self.values.null()
                };
                self.charge(count)?;
                let mut units = Vec::new();
                if units.try_reserve_exact(count).is_err() {
                    return error("A column's count is past what memory holds");
                }
                units.resize(count, unit);
                units
            }
            ValueType::Hex { .. } => match column {
                J::Array(items) => items
                    .iter()
                    .map(|item| match item {
                        J::String(text) => canonical_base64(text)
                            .map(|bytes| self.values.string(&hex(&bytes)))
                            .map_or_else(|| error("a hex value is no base64"), Ok),
                        _ => error("a hex value is no string"),
                    })
                    .collect::<Done<Vec<ValueId>>>()?,
                _ => return error("a hex column is no array"),
            },
            ValueType::Json => match column {
                J::Array(items) => items
                    .iter()
                    .map(|item| self.values.read_json(item))
                    .collect(),
                _ => return error("a json column is no array"),
            },
            ValueType::List { items, .. } => {
                let J::Array(parts) = column else {
                    return error("a list column is no array");
                };
                let [lengths, elements] = parts.as_slice() else {
                    return error("a list column is not [lengths, elements]");
                };
                let lengths = numbers(lengths)?;
                let total = total_of(&lengths)?;
                let elements =
                    self.below("1", |at| at.column(items, elements, Some(total), false))?;
                if elements.len() != total {
                    return error("a list column's items do not fit its lengths");
                }
                let mut start = 0;
                lengths
                    .iter()
                    .map(|&length| {
                        let end = start + length as usize;
                        let list = self.values.list(&elements[start..end]);
                        start = end;
                        list
                    })
                    .collect()
            }
            ValueType::Map { values, .. } => {
                let J::Array(parts) = column else {
                    return error("a map column is no array");
                };
                let [lengths, names, held] = parts.as_slice() else {
                    return error("a map column is not [lengths, keys, values]");
                };
                let lengths = numbers(lengths)?;
                let total = total_of(&lengths)?;
                let names = texts(self.strings, self.ticket, names)?;
                let held = self.below("2", |at| at.column(values, held, Some(total), false))?;
                if names.len() != total || held.len() != total {
                    return error("a map column's entries do not fit its lengths");
                }
                let mut start = 0;
                let mut entries = Vec::with_capacity(lengths.len());
                for &length in &lengths {
                    let end = start + length as usize;
                    let mut entry: Vec<(&str, ValueId)> = names[start..end]
                        .iter()
                        .copied()
                        .zip(held[start..end].iter().copied())
                        .collect();
                    entry.sort_unstable_by(|(x, _), (y, _)| compare_code_units(x, y));
                    if entry.windows(2).any(|pair| pair[0].0 == pair[1].0) {
                        return error("a map entry repeats a key");
                    }
                    entries.push(self.values.object(entry));
                    start = end;
                }
                entries
            }
            ValueType::Object {
                properties, needed, ..
            } => {
                let path = self.path.len();
                let (count, members) = match column {
                    J::Array(parts) if parts.len() == 2 && top => match (&parts[0], &parts[1]) {
                        (J::Number(written), J::Object(members)) => {
                            let Some(written) = written
                                .as_u64()
                                .and_then(|written| usize::try_from(written).ok())
                            else {
                                return error("an object column's count is no natural");
                            };
                            if count.is_some_and(|count| count != written) {
                                return error("an object column's count is not its relation's");
                            }
                            self.path.push_str(".1");
                            (Some(written), members)
                        }
                        _ => return error("an object column is not [count, members]"),
                    },
                    J::Object(members) => (count, members),
                    _ => return error("an object column is no object"),
                };
                let count = match count {
                    Some(count) => count,
                    None => self.count_of(properties, needed, members)?,
                };
                self.charge(count)?;
                let mut held_members: Vec<(&str, Present, Vec<ValueId>)> = Vec::new();
                for (name, member) in members {
                    let Some(at) = property_at(properties, name) else {
                        if let Some(skipped) = self.skipped {
                            skipped.borrow_mut().push(Skipped {
                                at: format!("{}.{name}", self.path).into(),
                            });
                        }
                        continue;
                    };
                    let property = &properties[at].1;
                    let (present, held, segment) = if needed[at] {
                        (Present::Every(count), member, name.clone())
                    } else {
                        let J::Array(pair) = member else {
                            return error("an optional member is not [presence, column]");
                        };
                        let [presence, held] = pair.as_slice() else {
                            return error("an optional member is not [presence, column]");
                        };
                        let present = if presence.as_str() == Some("") {
                            Present::Every(count)
                        } else {
                            let mut present: Vec<usize> = Vec::new();
                            for mark in numbers(presence)? {
                                let mark = index(mark);
                                let at = present
                                    .last()
                                    .map_or(mark, |&last| last.saturating_add(mark));
                                if present.last().is_some_and(|&last| at <= last) {
                                    return error(format!("member {name}'s items do not increase"));
                                }
                                present.push(at);
                            }
                            Present::At(present)
                        };
                        (present, held, format!("{name}.1"))
                    };
                    let values = self.below(&segment, |at| {
                        at.column(property, held, Some(present.len()), false)
                    })?;
                    let outside = match &present {
                        Present::Every(_) => false,
                        Present::At(items) => items.last().is_some_and(|&item| item >= count),
                    };
                    if values.len() != present.len() || outside {
                        return error(format!("member {name} does not fit its items"));
                    }
                    held_members.push((name.as_str(), present, values));
                }
                self.path.truncate(path);
                let mut next = vec![0; held_members.len()];
                let mut objects = Vec::new();
                if objects.try_reserve_exact(count).is_err() {
                    return error("A column's count is past what memory holds");
                }
                for item in 0..count {
                    let mut object = Vec::new();
                    for ((name, present, values), next) in held_members.iter().zip(&mut next) {
                        if present.get(*next) == Some(item) {
                            object.push((*name, values[*next]));
                            *next += 1;
                        }
                    }
                    objects.push(self.values.object(object));
                }
                objects
            }
            ValueType::Union(alternatives) => {
                let J::Array(parts) = column else {
                    return error("a union column is no array");
                };
                let [tags, held] = parts.as_slice() else {
                    return error("a union column is not [tags, alternatives]");
                };
                let J::Object(held) = held else {
                    return error("a union's alternatives are no object");
                };
                let tags = numbers(tags)?;
                let mut by: Vec<std::vec::IntoIter<ValueId>> =
                    Vec::with_capacity(alternatives.len());
                for (at, (name, alternative)) in alternatives.iter().enumerate() {
                    let count = tags.iter().filter(|&&tag| tag == at as Nat).count();
                    let values = match held.get(name) {
                        Some(column) => self.below(&format!("1.{name}"), |at| {
                            at.column(alternative, column, Some(count), false)
                        })?,
                        None if count == 0 => Vec::new(),
                        None => return error(format!("alternative {name} has no column")),
                    };
                    if values.len() != count {
                        return error(format!("alternative {name} does not fit its tags"));
                    }
                    by.push(values.into_iter());
                }
                tags.iter()
                    .map(|&tag| by.get_mut(index(tag)).and_then(Iterator::next))
                    .collect::<Option<Vec<ValueId>>>()
                    .map_or_else(|| error("a union's tag is out of range"), Ok)?
            }
        })
    }

    fn count_of(
        &mut self,
        properties: &[(String, Type)],
        needed: &[bool],
        members: &serde_json::Map<String, serde_json::Value>,
    ) -> Done<usize> {
        let mut names: Vec<&String> = members.keys().collect();
        names.sort_by(|x, y| compare_code_units(x, y));
        for name in names {
            let Some(at) = property_at(properties, name) else {
                continue;
            };
            let property = &properties[at].1;
            let Some(held) = counting(property, needed[at], &members[name.as_str()]) else {
                continue;
            };
            let skipped = self.skipped.take();
            let read = deeper(|| self.column(property, held, None, false));
            self.skipped = skipped;
            return Ok(read?.len());
        }
        error("an object column does not tell its count")
    }

    fn strings(&mut self, column: &serde_json::Value) -> Done<Vec<ValueId>> {
        let texts = texts(self.strings, self.ticket, column)?;
        Ok(texts
            .into_iter()
            .map(|text| self.values.string(text))
            .collect())
    }
}

fn texts<'t>(
    strings: &'t [String],
    ticket: &RefCell<Ticket>,
    column: &'t serde_json::Value,
) -> Done<Vec<&'t str>> {
    let pooled = |at: Nat| {
        strings
            .get(index(at))
            .map(String::as_str)
            .map_or_else(|| error("a strings index is out of range"), Ok)
    };
    match column {
        serde_json::Value::Array(items)
            if items.iter().all(|item| item.is_string() || item.is_u64()) =>
        {
            items
                .iter()
                .map(|item| match item {
                    serde_json::Value::String(text) if text.starts_with(EXACT) => {
                        error("a string column holds a number")
                    }
                    serde_json::Value::String(text) => Ok(text.as_str()),
                    _ => pooled(item.as_u64().expect("an index") as Nat),
                })
                .collect()
        }
        _ => read_numbers(column, &mut ticket.borrow_mut())?
            .into_iter()
            .map(pooled)
            .collect(),
    }
}

/// A member's column where it tells the object column's count, as the writer decides it.
fn counting<'c>(
    property: &Type,
    needed: bool,
    member: &'c serde_json::Value,
) -> Option<&'c serde_json::Value> {
    let held = if needed {
        member
    } else {
        match member.as_array().map(Vec::as_slice) {
            Some([presence, held]) if presence.as_str() == Some("") => held,
            _ => return None,
        }
    };
    tells_count(property, held).then_some(held)
}

fn tells_count(value_type: &Type, column: &serde_json::Value) -> bool {
    if is_unit(value_type) {
        return false;
    }
    if is_reference(value_type) {
        return true;
    }
    match value_type.named() {
        ValueType::Object {
            properties, needed, ..
        } => column.as_object().is_some_and(|members| {
            members.iter().any(|(name, member)| {
                property_at(properties, name)
                    .is_some_and(|at| counting(&properties[at].1, needed[at], member).is_some())
            })
        }),
        _ => true,
    }
}

/// A number as an index; one past any vector where it does not fit.
pub fn index(number: Nat) -> usize {
    usize::try_from(number).unwrap_or(usize::MAX)
}

fn total_of(lengths: &[Nat]) -> Done<usize> {
    lengths
        .iter()
        .try_fold(0usize, |total, &length| {
            usize::try_from(length)
                .ok()
                .and_then(|length| total.checked_add(length))
        })
        .map_or_else(|| error("Lengths sum past what a column holds"), Ok)
}
