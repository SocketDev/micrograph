use std::hash::{BuildHasher, Hash};

use foldhash::fast::RandomState;
use hashbrown::HashTable;

use crate::facts::column::{Packed, Packer};
use crate::facts::model::ValueId;
use crate::overlay::json::write_string;
use crate::overlay::types::{ValueType, is_hex, property_at};
use crate::util::bytes::{HeapBytes, table_bytes};
use crate::util::i_json::first_noncharacter;
use crate::util::js::{compare_code_units, number};
use crate::util::seeded::HashMap;
use crate::util::stack::deeper;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Null,
    False,
    True,
    Number,
    Text,
    List,
    Object,
}

const KINDS: [Kind; 7] = [
    Kind::Null,
    Kind::False,
    Kind::True,
    Kind::Number,
    Kind::Text,
    Kind::List,
    Kind::Object,
];

/// Numbers, packed once values stop growing.
enum Arena {
    Open(Vec<u32>),
    Packed(Packed),
}

impl Arena {
    #[inline(always)]
    fn get(&self, at: usize) -> u32 {
        match self {
            Arena::Open(numbers) => numbers[at],
            Arena::Packed(column) => column.get(at),
        }
    }

    fn len(&self) -> usize {
        match self {
            Arena::Open(numbers) => numbers.len(),
            Arena::Packed(column) => column.len(),
        }
    }

    fn open(&mut self) -> &mut Vec<u32> {
        if let Arena::Packed(column) = self {
            *self = Arena::Open(column.to_vec());
        }
        match self {
            Arena::Open(numbers) => numbers,
            Arena::Packed(_) => unreachable!("opened"),
        }
    }
}

/// An item as interned: its kind, its words (a list's ids, an object's
/// shape then ids) and its text.
#[derive(Hash, PartialEq, Eq)]
struct Draft<'a> {
    kind: Kind,
    words: &'a [u32],
    text: &'a str,
}

/// The document's values, one item per distinct value. Item `i`'s words
/// are `words[at[i]..at[i + 1]]`: a list's ids, an object's shape then its
/// members' ids in the order of the shape's names, which is code-unit
/// order. Its text, a number's or a string's, is
/// `texts[text_at[i]..text_at[i + 1]]`.
pub struct Values {
    kinds: Arena,
    at: Arena,
    words: Arena,
    text_at: Arena,
    texts: String,
    names: Vec<Box<str>>,
    name_at: HashMap<Box<str>, u32>,
    /// Each a list of name ids.
    shapes: Vec<Box<[u32]>>,
    shape_at: HashMap<Box<[u32]>, u32>,
    buffer: Vec<u32>,
    copied: Vec<ValueId>,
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
    start: usize,
    len: usize,
}

#[derive(Clone, Copy)]
pub struct ValueObject<'d> {
    values: &'d Values,
    names: &'d [u32],
    start: usize,
}

impl Default for Values {
    fn default() -> Self {
        Values {
            kinds: Arena::Open(Vec::new()),
            at: Arena::Open(vec![0]),
            words: Arena::Open(Vec::new()),
            text_at: Arena::Open(vec![0]),
            texts: String::new(),
            names: Vec::new(),
            name_at: HashMap::default(),
            shapes: Vec::new(),
            shape_at: HashMap::default(),
            buffer: Vec::new(),
            copied: Vec::new(),
            index: HashTable::new(),
            hasher: RandomState::default(),
        }
    }
}

fn string_len(text: &str) -> usize {
    2 + text
        .bytes()
        .map(|byte| match byte {
            b'"' | b'\\' | 0x08 | 0x0c | b'\n' | b'\r' | b'\t' => 2,
            0..0x20 => 6,
            _ => 1,
        })
        .sum::<usize>()
}

fn offset(len: usize) -> u32 {
    u32::try_from(len).expect("values within 2^32 words")
}

impl HeapBytes for Arena {
    fn heap_bytes(&self) -> usize {
        match self {
            Arena::Open(numbers) => numbers.heap_bytes(),
            Arena::Packed(column) => column.heap_bytes(),
        }
    }
}

impl HeapBytes for Values {
    fn heap_bytes(&self) -> usize {
        self.kinds.heap_bytes()
            + self.at.heap_bytes()
            + self.words.heap_bytes()
            + self.text_at.heap_bytes()
            + self.texts.heap_bytes()
            + self.names.heap_bytes()
            + self.name_at.heap_bytes()
            + self.shapes.heap_bytes()
            + self.shape_at.heap_bytes()
            + self.buffer.heap_bytes()
            + self.copied.heap_bytes()
            + table_bytes::<ValueId>(self.index.capacity())
    }
}

impl Values {
    pub fn len(&self) -> usize {
        self.kinds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kinds.len() == 0
    }

    pub(crate) fn first_noncharacter(&self) -> Option<(&str, u32)> {
        let found = |text| first_noncharacter(text).map(|point| (text, point));
        (0..self.len() as ValueId).find_map(|value| match self.get(value) {
            Value::Text(text) => found(text),
            Value::Object(members) => members.ids().find_map(|(name, _)| found(name)),
            _ => None,
        })
    }

    #[inline(always)]
    fn kind(&self, value: ValueId) -> Kind {
        KINDS[self.kinds.get(value as usize) as usize]
    }

    #[inline(always)]
    fn span(&self, value: ValueId) -> (usize, usize) {
        let start = self.at.get(value as usize) as usize;
        (start, self.at.get(value as usize + 1) as usize)
    }

    #[inline(always)]
    fn text(&self, value: ValueId) -> &str {
        let at = value as usize;
        &self.texts[self.text_at.get(at) as usize..self.text_at.get(at + 1) as usize]
    }

    #[inline(always)]
    pub fn get(&self, value: ValueId) -> Value<'_> {
        match self.kind(value) {
            Kind::Null => Value::Null,
            Kind::False => Value::Bool(false),
            Kind::True => Value::Bool(true),
            Kind::Number => Value::Number(self.text(value)),
            Kind::Text => Value::Text(self.text(value)),
            Kind::List => {
                let (start, end) = self.span(value);
                Value::List(ValueList {
                    values: self,
                    start,
                    len: end - start,
                })
            }
            Kind::Object => {
                let start = self.at.get(value as usize) as usize;
                Value::Object(ValueObject {
                    values: self,
                    names: &self.shapes[self.words.get(start) as usize],
                    start: start + 1,
                })
            }
        }
    }

    /// While open.
    #[inline(always)]
    fn draft(&self, value: ValueId) -> Draft<'_> {
        let kind = self.kind(value);
        match (kind, &self.words) {
            (Kind::Number | Kind::Text, _) => Draft {
                kind,
                words: &[],
                text: self.text(value),
            },
            (_, Arena::Open(words)) => {
                let (start, end) = self.span(value);
                Draft {
                    kind,
                    words: &words[start..end],
                    text: "",
                }
            }
            (_, Arena::Packed(_)) => unreachable!("drafts are of open values"),
        }
    }

    fn hash(&self, draft: &Draft) -> u64 {
        self.hasher.hash_one(draft)
    }

    fn intern(&mut self, kind: Kind, words: &[u32], text: &str) -> ValueId {
        self.kinds.open();
        self.at.open();
        self.words.open();
        self.text_at.open();
        if self.index.len() < self.len() {
            self.reindex();
        }
        let draft = Draft { kind, words, text };
        let hash = self.hash(&draft);
        if let Some(&found) = self.index.find(hash, |&id| self.draft(id) == draft) {
            return found;
        }
        let id = offset(self.len());
        self.kinds.open().push(kind as u32);
        let arena = self.words.open();
        arena.extend_from_slice(words);
        let end = offset(arena.len());
        self.at.open().push(end);
        self.texts.push_str(text);
        self.text_at.open().push(offset(self.texts.len()));
        let mut index = std::mem::take(&mut self.index);
        index.insert_unique(hash, id, |&id| self.hash(&self.draft(id)));
        self.index = index;
        id
    }

    fn reindex(&mut self) {
        let mut index = HashTable::with_capacity(self.len());
        for id in 0..self.len() as ValueId {
            let hash = self.hash(&self.draft(id));
            index.insert_unique(hash, id, |&id| self.hash(&self.draft(id)));
        }
        self.index = index;
    }

    fn name(&mut self, name: &str) -> u32 {
        if self.name_at.len() < self.names.len() {
            self.name_at = (0..)
                .zip(&self.names)
                .map(|(id, name)| (name.clone(), id))
                .collect();
        }
        if let Some(&id) = self.name_at.get(name) {
            return id;
        }
        let id = offset(self.names.len());
        self.names.push(name.into());
        self.name_at.insert(name.into(), id);
        id
    }

    fn shape(&mut self, names: &[u32]) -> u32 {
        if self.shape_at.len() < self.shapes.len() {
            self.shape_at = (0..)
                .zip(&self.shapes)
                .map(|(id, shape)| (shape.clone(), id))
                .collect();
        }
        if let Some(&id) = self.shape_at.get(names) {
            return id;
        }
        let id = offset(self.shapes.len());
        self.shapes.push(names.into());
        self.shape_at.insert(names.into(), id);
        id
    }

    pub(crate) fn null(&mut self) -> ValueId {
        self.intern(Kind::Null, &[], "")
    }

    pub(crate) fn boolean(&mut self, bool: bool) -> ValueId {
        self.intern(if bool { Kind::True } else { Kind::False }, &[], "")
    }

    /// `text` is a number's canonical text.
    pub(crate) fn number(&mut self, text: &str) -> ValueId {
        self.intern(Kind::Number, &[], text)
    }

    pub(crate) fn string(&mut self, text: &str) -> ValueId {
        self.intern(Kind::Text, &[], text)
    }

    pub(crate) fn list(&mut self, items: &[ValueId]) -> ValueId {
        self.intern(Kind::List, items, "")
    }

    /// `members` with distinct names.
    pub(crate) fn object(&mut self, mut members: Vec<(&str, ValueId)>) -> ValueId {
        members.sort_by(|(x, _), (y, _)| compare_code_units(x, y));
        let mut words = std::mem::take(&mut self.buffer);
        words.clear();
        for &(name, _) in &members {
            let name = self.name(name);
            words.push(name);
        }
        let shape = self.shape(&words);
        words.clear();
        words.push(shape);
        words.extend(members.iter().map(|&(_, member)| member));
        let id = self.intern(Kind::Object, &words, "");
        self.buffer = words;
        id
    }

    pub fn json(&mut self, value: &serde_json::Value) -> ValueId {
        self.json_of(value, false)
    }

    /// `value` as read, a string after `EXACT` the integer it marks.
    pub(crate) fn read_json(&mut self, value: &serde_json::Value) -> ValueId {
        self.json_of(value, true)
    }

    fn json_of(&mut self, value: &serde_json::Value, marked: bool) -> ValueId {
        match value {
            serde_json::Value::Null => self.intern(Kind::Null, &[], ""),
            serde_json::Value::Bool(bool) => {
                self.intern(if *bool { Kind::True } else { Kind::False }, &[], "")
            }
            serde_json::Value::Number(written) => {
                self.intern(Kind::Number, &[], &number_text(written))
            }
            serde_json::Value::String(text) => match text.strip_prefix(EXACT).filter(|_| marked) {
                Some(integer) => self.intern(Kind::Number, &[], integer),
                None => self.intern(Kind::Text, &[], text),
            },
            serde_json::Value::Array(items) => {
                let items: Vec<ValueId> = items
                    .iter()
                    .map(|item| deeper(|| self.json_of(item, marked)))
                    .collect();
                self.intern(Kind::List, &items, "")
            }
            serde_json::Value::Object(members) => {
                let members: Vec<(&str, ValueId)> = members
                    .iter()
                    .map(|(name, member)| (name.as_str(), deeper(|| self.json_of(member, marked))))
                    .collect();
                self.object(members)
            }
        }
    }

    /// `from`'s value `value`, as an item of these values.
    pub fn copy(&mut self, from: &Values, value: ValueId) -> ValueId {
        match from.get(value) {
            Value::Null => self.intern(Kind::Null, &[], ""),
            Value::Bool(bool) => self.intern(if bool { Kind::True } else { Kind::False }, &[], ""),
            Value::Number(text) => self.intern(Kind::Number, &[], text),
            Value::Text(text) => self.intern(Kind::Text, &[], text),
            Value::List(list) => {
                let start = self.copied.len();
                for item in list.ids() {
                    let item = deeper(|| self.copy(from, item));
                    self.copied.push(item);
                }
                let copied = std::mem::take(&mut self.copied);
                let id = self.intern(Kind::List, &copied[start..], "");
                self.copied = copied;
                self.copied.truncate(start);
                id
            }
            Value::Object(object) => {
                let start = self.copied.len();
                for (_, member) in object.ids() {
                    let member = deeper(|| self.copy(from, member));
                    self.copied.push(member);
                }
                let mut words = std::mem::take(&mut self.buffer);
                words.clear();
                for (name, _) in object.ids() {
                    let name = self.name(name);
                    words.push(name);
                }
                let shape = self.shape(&words);
                words.clear();
                words.push(shape);
                words.extend_from_slice(&self.copied[start..]);
                self.copied.truncate(start);
                let id = self.intern(Kind::Object, &words, "");
                self.buffer = words;
                id
            }
        }
    }

    pub fn write_canonical(&self, value: ValueId, out: &mut String) {
        match self.get(value) {
            Value::Null => out.push_str("null"),
            Value::Bool(bool) => out.push_str(if bool { "true" } else { "false" }),
            Value::Number(text) => out.push_str(text),
            Value::Text(text) => write_string(text, out),
            Value::List(list) => {
                out.push('[');
                for (at, item) in list.ids().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    deeper(|| self.write_canonical(item, out));
                }
                out.push(']');
            }
            Value::Object(object) => {
                out.push('{');
                for (at, (name, member)) in object.ids().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    write_string(name, out);
                    out.push(':');
                    deeper(|| self.write_canonical(member, out));
                }
                out.push('}');
            }
        }
    }

    /// Each value's canonical length; a value's items precede it.
    fn canonical_lens(&self) -> Vec<u32> {
        let mut lens: Vec<u32> = Vec::with_capacity(self.len());
        for value in 0..self.len() as ValueId {
            let len = match self.get(value) {
                Value::Null | Value::Bool(true) => 4,
                Value::Bool(false) => 5,
                Value::Number(text) => text.len(),
                Value::Text(text) => string_len(text),
                Value::List(list) => {
                    1 + list.len().max(1)
                        + list
                            .ids()
                            .map(|item| lens[item as usize] as usize)
                            .sum::<usize>()
                }
                Value::Object(object) => {
                    1 + object.len().max(1)
                        + object
                            .ids()
                            .map(|(name, member)| {
                                string_len(name) + 1 + lens[member as usize] as usize
                            })
                            .sum::<usize>()
                }
            };
            lens.push(offset(len));
        }
        lens
    }

    pub fn canonical(&self, value: ValueId) -> String {
        let mut out = String::new();
        self.write_canonical(value, &mut out);
        out
    }

    /// The values `used` holds or reaches, renumbered in canonical JSON
    /// order and packed; `order[old]` is a value's new id, `u32::MAX` for
    /// one dropped.
    pub(crate) fn into_canonical(mut self, used: &[bool]) -> (Values, Vec<ValueId>) {
        self.index = HashTable::new();
        self.name_at = HashMap::default();
        self.shape_at = HashMap::default();
        self.buffer = Vec::new();
        let mut kept = used.to_vec();
        kept.resize(self.len(), false);
        for value in (0..self.len()).rev() {
            if !kept[value] {
                continue;
            }
            match self.get(value as ValueId) {
                Value::List(list) => list.ids().for_each(|item| kept[item as usize] = true),
                Value::Object(object) => object
                    .ids()
                    .for_each(|(_, member)| kept[member as usize] = true),
                _ => {}
            }
        }
        let lens = self.canonical_lens();
        let total = (0..self.len())
            .filter(|&value| kept[value])
            .map(|value| lens[value] as usize)
            .sum();
        drop(lens);
        let mut canonical = String::with_capacity(total);
        let mut ends: Vec<u32> = Vec::with_capacity(self.len());
        for (value, &kept) in kept.iter().enumerate() {
            if kept {
                self.write_canonical(value as ValueId, &mut canonical);
            }
            ends.push(offset(canonical.len()));
        }
        debug_assert_eq!(canonical.len(), total);
        let text = |value: ValueId| {
            let at = value as usize;
            let start = if at == 0 { 0 } else { ends[at - 1] as usize };
            &canonical[start..ends[at] as usize]
        };
        let mut sorted: Vec<ValueId> = (0..self.len() as ValueId)
            .filter(|&value| kept[value as usize])
            .collect();
        sorted.sort_by(|&x, &y| compare_code_units(text(x), text(y)));
        drop(ends);
        drop(canonical);
        let mut order = vec![ValueId::MAX; self.len()];
        for (new, &old) in sorted.iter().enumerate() {
            order[old as usize] = new as ValueId;
        }
        let (mut kinds, mut at, mut words, mut text_at) = (
            Packer::default(),
            Packer::default(),
            Packer::default(),
            Packer::default(),
        );
        let mut texts = String::with_capacity(sorted.iter().map(|&old| self.text(old).len()).sum());
        let mut word_count = 0;
        at.push(0);
        text_at.push(0);
        for &old in &sorted {
            let kind = self.kind(old);
            kinds.push(kind as u32);
            let (start, end) = self.span(old);
            texts.push_str(self.text(old));
            text_at.push(offset(texts.len()));
            for word in start..end {
                let number = self.words.get(word);
                let shape = kind == Kind::Object && word == start;
                words.push(if shape {
                    number
                } else {
                    order[number as usize]
                });
            }
            word_count += end - start;
            at.push(offset(word_count));
        }
        let renumbered = Values {
            kinds: Arena::Packed(kinds.finish()),
            at: Arena::Packed(at.finish()),
            words: Arena::Packed(words.finish()),
            text_at: Arena::Packed(text_at.finish()),
            texts,
            names: self.names,
            name_at: HashMap::default(),
            shapes: self.shapes,
            shape_at: HashMap::default(),
            buffer: Vec::new(),
            copied: Vec::new(),
            index: HashTable::new(),
            hasher: self.hasher,
        };
        (renumbered, order)
    }

    pub fn accepts(&self, value_type: &ValueType, id: ValueId) -> bool {
        let value_type = value_type.named();
        let value = self.get(id);
        match value_type {
            ValueType::Named { .. } => unreachable!("named types are followed"),
            ValueType::String => matches!(value, Value::Text(_)),
            ValueType::Hex { bytes } => matches!(value, Value::Text(text)
                if is_hex(text) && bytes.is_none_or(|bytes| text.len() as f64 == 2.0 * bytes)),
            ValueType::Natural => {
                matches!(value, Value::Number(text) if text.bytes().all(|byte| byte.is_ascii_digit()) && text.parse::<u128>().is_ok())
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
                        && list.ids().all(|item| deeper(|| self.accepts(items, item)))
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

/// Marks an integer the reader's JSON cannot hold; I-JSON text has no noncharacter.
pub(crate) const EXACT: char = '\u{FFFF}';

/// Whether a number literal is an integer that 64 bits do not hold, which a
/// JSON parser gives as a binary64 though §8 keeps the integer written.
pub(crate) fn exact_integer(literal: &str) -> bool {
    !literal.contains(['.', 'e', 'E'])
        && literal.parse::<i64>().is_err()
        && literal.parse::<u64>().is_err()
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
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn ids(&self) -> impl Iterator<Item = ValueId> + 'd {
        let (values, start) = (self.values, self.start);
        (0..self.len).map(move |at| values.words.get(start + at))
    }

    pub fn get(&self, at: usize) -> Option<Value<'d>> {
        (at < self.len).then(|| self.values.get(self.values.words.get(self.start + at)))
    }

    pub fn iter(&self) -> impl Iterator<Item = Value<'d>> + 'd {
        let values = self.values;
        self.ids().map(move |item| values.get(item))
    }
}

impl<'d> ValueObject<'d> {
    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Members in code-unit order of their names.
    pub fn ids(&self) -> impl Iterator<Item = (&'d str, ValueId)> + 'd {
        let (values, start) = (self.values, self.start);
        self.names
            .iter()
            .enumerate()
            .map(move |(at, &name)| (&*values.names[name as usize], values.words.get(start + at)))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&'d str, Value<'d>)> + 'd {
        let values = self.values;
        self.ids()
            .map(move |(name, member)| (name, values.get(member)))
    }

    pub fn get(&self, name: &str) -> Option<Value<'d>> {
        let names = &self.values.names;
        self.names
            .binary_search_by(|&known| compare_code_units(&names[known as usize], name))
            .ok()
            .map(|at| self.values.get(self.values.words.get(self.start + at)))
    }
}
