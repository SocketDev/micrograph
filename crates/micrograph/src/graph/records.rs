use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use crate::spec::{Arity, ParseStep, Slot, Spec};
use crate::util::i_json::i_json_break;
use crate::util::interner::{Interner, Symbol};
use crate::util::js::number;
use crate::work::{Done, Fail, error};

/// A document's records by position, flat: the header and records of no
/// node kind left as no record.
pub struct Records {
    pub size: usize,
    kinds: Vec<i32>,
    forms: Vec<u32>,
    list_at: Vec<u32>,
    list_start: Vec<u32>,
    targets: Vec<i32>,
    string_at: Vec<u32>,
    strings: Vec<Option<Symbol>>,
    interner: Interner,
}

impl Default for Records {
    fn default() -> Self {
        Records {
            size: 0,
            kinds: Vec::new(),
            forms: Vec::new(),
            list_at: vec![0],
            list_start: vec![0],
            targets: Vec::new(),
            string_at: vec![0],
            strings: Vec::new(),
            interner: Interner::default(),
        }
    }
}

/// A record of a node kind as its form reads it.
pub(crate) struct Parsed {
    kind: usize,
    form: usize,
    strings: Vec<Option<Symbol>>,
    lists: Vec<Vec<i32>>,
    /// Targets no 32-bit position holds, by slot and index, kept as `i32::MIN`.
    pub far: Vec<(usize, usize, f64)>,
    /// Slots the record writes as an empty list.
    pub empty: Vec<usize>,
}

impl Records {
    pub fn kind_of(&self, at: i32) -> i32 {
        usize::try_from(at)
            .ok()
            .and_then(|at| self.kinds.get(at).copied())
            .unwrap_or(-1)
    }

    pub fn has(&self, at: i32) -> bool {
        self.kind_of(at) >= 0
    }

    pub fn form_of(&self, at: i32) -> Option<usize> {
        self.has(at).then(|| self.forms[at as usize] as usize)
    }

    /// The targets a record lists in a slot of its form; none past its slots.
    pub fn list(&self, at: i32, slot: usize) -> &[i32] {
        let Ok(at) = usize::try_from(at) else {
            return &[];
        };
        if at >= self.size {
            return &[];
        }
        let first = self.list_at[at] as usize;
        let count = self.list_at[at + 1] as usize - first;
        if slot >= count {
            return &[];
        }
        let start = self.list_start[first + slot] as usize;
        let end = self.list_start[first + slot + 1] as usize;
        &self.targets[start..end]
    }

    pub fn symbol(&self, at: i32, column: usize) -> Option<Symbol> {
        let at = usize::try_from(at).ok().filter(|&at| at < self.size)?;
        let first = self.string_at[at] as usize;
        let count = self.string_at[at + 1] as usize - first;
        if column >= count {
            return None;
        }
        self.strings[first + column]
    }

    pub fn strings_of(&self, at: i32) -> &[Option<Symbol>] {
        match usize::try_from(at) {
            Ok(at) if at < self.size => {
                &self.strings[self.string_at[at] as usize..self.string_at[at + 1] as usize]
            }
            _ => &[],
        }
    }

    #[cfg(feature = "measure")]
    pub fn into_interner(self) -> Interner {
        self.interner
    }

    pub fn resolve(&self, symbol: Symbol) -> &str {
        self.interner.resolve(symbol)
    }

    /// The symbol of a string; none for one no record holds, unless it is empty.
    pub fn symbol_of(&self, text: &str) -> Option<Symbol> {
        self.interner.get(text)
    }

    pub fn parse(spec: &Spec, json: &[u8]) -> Done<Records> {
        text_break(json)?;
        let mut records = Records::default();
        let mut failed = None;
        let mut deserializer = serde_json::Deserializer::from_slice(json);
        // JSON.parse takes any depth; the stack grows on the heap to match.
        deserializer.disable_recursion_limit();
        let read = serde_stacker::Deserializer::new(&mut deserializer)
            .deserialize_seq(RecordsVisitor {
                spec,
                records: &mut records,
                failed: &mut failed,
            })
            .and_then(|()| deserializer.end());
        // A record the spec refuses stops the read before the array ends.
        if let Some(fail) = failed {
            return Err(fail);
        }
        if let Err(problem) = read {
            return Err(Fail::Error(format!(
                "The document is no JSON array: {problem}"
            )));
        }
        records.check_targets(spec)?;
        Ok(records)
    }

    fn check_targets(&self, spec: &Spec) -> Done<()> {
        for at in 0..self.size {
            let Some(kind) = spec.kind(self.kinds[at]) else {
                continue;
            };
            let form = &kind.forms[self.forms[at] as usize];
            for (slot, declared) in form.slots.iter().enumerate() {
                let targets = self.list(at as i32, slot);
                if targets.is_empty() {
                    continue;
                }
                if spec.kind(declared.target_kind).is_none() {
                    return error(format!("Slot {} names no kind", declared.name));
                }
                let Some(&to) = targets
                    .iter()
                    .find(|&&to| self.kind_of(to) != declared.target_kind)
                else {
                    continue;
                };
                return Err(no_record(spec, at, declared, to));
            }
        }
        Ok(())
    }

    pub(crate) fn push_none(&mut self) {
        self.kinds.push(-1);
        self.forms.push(0);
        self.close();
    }

    fn close(&mut self) {
        self.size += 1;
        self.list_at.push((self.list_start.len() - 1) as u32);
        self.string_at.push(self.strings.len() as u32);
    }

    fn push(&mut self, spec: &Spec, record: &Value, at: usize) -> Done<()> {
        let rules = &spec.rules;
        let Value::Object(record) = record else {
            return Err(Fail::Record {
                rule: rules.record.clone(),
                message: no_object(spec, at),
            });
        };
        match kind_of(spec, record) {
            Some(kind) => {
                let parsed = self.read(spec, record, kind, at, true)?;
                self.add(parsed);
            }
            None => self.push_none(),
        }
        Ok(())
    }

    /// A record of `kind` parsed by its form; a target past 32 bits fails when `far_fails`.
    pub(crate) fn read(
        &mut self,
        spec: &Spec,
        record: &Map<String, Value>,
        kind: usize,
        at: usize,
        far_fails: bool,
    ) -> Done<Parsed> {
        let rules = &spec.rules;
        let kind = &spec.kinds[kind];
        let has = |member: &str| record.contains_key(member);
        let is_true = |member: &str| record.get(member) == Some(&Value::Bool(true));
        let Some(form) = kind.form_of(has, is_true) else {
            return Err(Fail::Record {
                rule: rules.form.clone(),
                message: format!(
                    "{}: record {at} {}",
                    rules.form,
                    kind.form_failure(has, is_true)
                ),
            });
        };
        let missing = |member: &str| Fail::Record {
            rule: rules.member.clone(),
            message: format!("Record {at} has no {member} as its form gives it"),
        };
        let mut parsed = Parsed {
            kind: kind.index,
            form: form.index,
            strings: vec![None; kind.strings.len()],
            lists: vec![Vec::new(); form.slots.len()],
            far: Vec::new(),
            empty: Vec::new(),
        };
        let target =
            |parsed: &mut Parsed, slot: usize, declared: &Slot, value: &Value| match integer(value)
            {
                Some(Ok(target)) => Ok(target),
                Some(Err(far)) if far_fails => Err(no_record(spec, at, declared, number(far))),
                Some(Err(far)) => {
                    parsed.far.push((slot, parsed.lists[slot].len(), far));
                    Ok(i32::MIN)
                }
                None => Err(missing(&declared.name)),
            };
        for step in &form.parse {
            match *step {
                ParseStep::String { string } => {
                    let Some(field) = kind.strings.get(string) else {
                        continue;
                    };
                    match record.get(&field.name) {
                        None if field.optional => parsed.strings[string] = None,
                        Some(Value::String(value)) => {
                            parsed.strings[string] = Some(self.interner.intern(value)?);
                        }
                        _ => return Err(missing(&field.name)),
                    }
                }
                ParseStep::Slot { slot } => {
                    let Some(declared) = form.slots.get(slot) else {
                        continue;
                    };
                    let value = record.get(&declared.name);
                    if matches!(declared.arity, Arity::One | Arity::Optional) {
                        if value.is_none() && declared.arity == Arity::Optional {
                            continue;
                        }
                        let Some(value) = value else {
                            return Err(missing(&declared.name));
                        };
                        let one = target(&mut parsed, slot, declared, value)?;
                        parsed.lists[slot] = vec![one];
                        continue;
                    }
                    let Some(value) = value else {
                        continue;
                    };
                    let Value::Array(entries) = value else {
                        return Err(missing(&declared.name));
                    };
                    if entries.is_empty() {
                        parsed.empty.push(slot);
                    }
                    parsed.lists[slot] = Vec::with_capacity(entries.len());
                    for entry in entries {
                        let next = target(&mut parsed, slot, declared, entry)?;
                        parsed.lists[slot].push(next);
                    }
                }
            }
        }
        Ok(parsed)
    }

    pub(crate) fn add(&mut self, parsed: Parsed) {
        self.kinds.push(parsed.kind as i32);
        self.forms.push(parsed.form as u32);
        for list in parsed.lists {
            self.targets.extend_from_slice(&list);
            self.list_start.push(self.targets.len() as u32);
        }
        self.strings.extend(parsed.strings);
        self.close();
    }
}

pub(crate) fn text_break(json: &[u8]) -> Done<()> {
    match i_json_break(json) {
        Some(problem) => Err(Fail::Text(format!("Document text: {problem}"))),
        None => Ok(()),
    }
}

pub(crate) fn no_object(spec: &Spec, at: usize) -> String {
    format!("{}: record {at} is no JSON object", spec.rules.record)
}

/// Reads a value as `Value` does, releasing what a failed read built so far
/// and what a repeated name replaces, which serde would drop recursively.
pub(crate) struct Releasing;

impl<'de> DeserializeSeed<'de> for Releasing {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Releasing {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_string()))
    }

    fn visit_string<E>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        loop {
            match seq.next_element_seed(Releasing) {
                Ok(Some(item)) => items.push(item),
                Ok(None) => return Ok(Value::Array(items)),
                Err(problem) => {
                    release(Value::Array(items));
                    return Err(problem);
                }
            }
        }
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut members = Map::new();
        loop {
            let read = match map.next_key::<String>() {
                Ok(Some(name)) => map
                    .next_value_seed(Releasing)
                    .map(|value| Some((name, value))),
                Ok(None) => Ok(None),
                Err(problem) => Err(problem),
            };
            match read {
                Ok(Some((name, value))) => {
                    if let Some(replaced) = members.insert(name, value) {
                        release(replaced);
                    }
                }
                Ok(None) => return Ok(Value::Object(members)),
                Err(problem) => {
                    release(Value::Object(members));
                    return Err(problem);
                }
            }
        }
    }
}

/// Drops a value without recursing, as the reader takes any depth.
pub(crate) fn release(value: Value) {
    let flat = |value: &Value| !matches!(value, Value::Array(_) | Value::Object(_));
    let shallow = match &value {
        Value::Object(members) => members.values().all(|member| match member {
            Value::Array(items) => items.iter().all(flat),
            member => flat(member),
        }),
        _ => false,
    };
    if shallow {
        return;
    }
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        match value {
            Value::Array(items) => pending.extend(items),
            Value::Object(members) => pending.extend(members.into_iter().map(|(_, value)| value)),
            _ => {}
        }
    }
}

/// The node kind a record's type names, if it is one.
pub(crate) fn kind_of(spec: &Spec, record: &Map<String, Value>) -> Option<usize> {
    match record.get(&spec.type_member) {
        Some(Value::String(name)) => spec.kind_named(name),
        _ => None,
    }
}

// A JSON integer, as `Number.isInteger` takes it; positions are 32-bit.
// A whole number past 32 bits is the position of no record.
fn integer(value: &Value) -> Option<Result<i32, f64>> {
    let Value::Number(number) = value else {
        return None;
    };
    let float = number.as_f64()?;
    if float.fract() != 0.0 {
        return None;
    }
    Some(
        match number.as_i64().and_then(|whole| i32::try_from(whole).ok()) {
            Some(whole) => Ok(whole),
            None if float >= i32::MIN as f64 && float <= i32::MAX as f64 => Ok(float as i32),
            None => Err(float),
        },
    )
}

fn no_record(spec: &Spec, at: usize, slot: &Slot, to: impl fmt::Display) -> Fail {
    let Some(target) = spec.kind(slot.target_kind) else {
        return Fail::Error(format!("Slot {} names no kind", slot.name));
    };
    let rule = &spec.rules.target;
    Fail::Record {
        rule: rule.clone(),
        message: format!(
            "{rule}: record {at}'s {} names no {} at {to}",
            slot.name, target.name
        ),
    }
}

struct RecordsVisitor<'a> {
    spec: &'a Spec,
    records: &'a mut Records,
    failed: &'a mut Option<Fail>,
}

impl<'de> Visitor<'de> for RecordsVisitor<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a JSON array of records")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        if seq.next_element::<IgnoredAny>()?.is_none() {
            return Ok(());
        }
        self.records.push_none();
        let mut at = 1;
        while let Some(record) = seq.next_element_seed(Releasing)? {
            let pushed = self.records.push(self.spec, &record, at);
            release(record);
            if let Err(fail) = pushed {
                *self.failed = Some(fail);
                return Ok(());
            }
            at += 1;
        }
        Ok(())
    }
}
