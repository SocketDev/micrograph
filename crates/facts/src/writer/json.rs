use std::borrow::Cow;
use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};

use crate::facts::{ValueId, Values, exact_integer};
use crate::util::i_json::first_noncharacter;
use crate::util::js::number;
use crate::work::{Done, error};

/// Where values are read into, with room that each object's members and
/// each list's items take while they are read.
pub(crate) struct Reading<'v, 'de> {
    values: &'v mut Values,
    members: Vec<(Cow<'de, str>, ValueId)>,
    items: Vec<ValueId>,
    numbers: Numbers<'de>,
}

/// The text's number literals, found in the order the parser reads them, so
/// an integer it gives as a binary64 keeps its digits.
struct Numbers<'de> {
    text: &'de str,
    read: usize,
    found: usize,
    at: usize,
}

impl<'de> Numbers<'de> {
    fn of(text: &'de str) -> Self {
        Numbers {
            text,
            read: 0,
            found: 0,
            at: 0,
        }
    }

    fn next(&mut self) {
        self.read += 1;
    }

    /// The literal of the number the parser read last.
    fn last(&mut self) -> Option<&'de str> {
        let bytes = self.text.as_bytes();
        loop {
            match *bytes.get(self.at)? {
                b'"' => {
                    self.at += 1;
                    while *bytes.get(self.at)? != b'"' {
                        self.at += if bytes[self.at] == b'\\' { 2 } else { 1 };
                    }
                    self.at += 1;
                }
                b'-' | b'0'..=b'9' => {
                    let start = self.at;
                    while bytes.get(self.at).is_some_and(|byte| {
                        matches!(byte, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
                    }) {
                        self.at += 1;
                    }
                    self.found += 1;
                    if self.found == self.read {
                        return Some(&self.text[start..self.at]);
                    }
                }
                _ => self.at += 1,
            }
        }
    }
}

impl<'v, 'de> Reading<'v, 'de> {
    pub fn new(values: &'v mut Values) -> Self {
        Reading {
            values,
            members: Vec::new(),
            items: Vec::new(),
            numbers: Numbers::of(""),
        }
    }
}

/// `text`'s JSON value, read as `Values::json` takes a parsed one.
pub(crate) fn read<'de>(
    reading: &mut Reading<'_, 'de>,
    text: &'de str,
) -> serde_json::Result<ValueId> {
    reading.numbers = Numbers::of(text);
    let mut json = serde_json::Deserializer::from_str(text);
    Into(reading)
        .deserialize(&mut json)
        .and_then(|id| json.end().map(|()| id))
}

struct Into<'r, 'v, 'de>(&'r mut Reading<'v, 'de>);

impl<'de> DeserializeSeed<'de> for Into<'_, '_, 'de> {
    type Value = ValueId;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<ValueId, D::Error> {
        json.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Into<'_, '_, 'de> {
    type Value = ValueId;

    fn expecting(&self, out: &mut fmt::Formatter) -> fmt::Result {
        out.write_str("a JSON value")
    }

    fn visit_unit<E: Error>(self) -> Result<ValueId, E> {
        Ok(self.0.values.null())
    }

    fn visit_bool<E: Error>(self, bool: bool) -> Result<ValueId, E> {
        Ok(self.0.values.boolean(bool))
    }

    fn visit_u64<E: Error>(self, natural: u64) -> Result<ValueId, E> {
        self.0.numbers.next();
        Ok(self.0.values.number(decimal(natural, false, &mut [0; 21])))
    }

    fn visit_i64<E: Error>(self, integer: i64) -> Result<ValueId, E> {
        self.0.numbers.next();
        let digits = &mut [0; 21];
        Ok(self
            .0
            .values
            .number(decimal(integer.unsigned_abs(), integer < 0, digits)))
    }

    fn visit_f64<E: Error>(self, float: f64) -> Result<ValueId, E> {
        self.0.numbers.next();
        if float.fract() == 0.0 {
            let Some(literal) = self.0.numbers.last() else {
                return Err(E::custom("a number is not in its text"));
            };
            if exact_integer(literal) {
                return Ok(self.0.values.number(literal));
            }
        }
        Ok(self.0.values.number(&number(float)))
    }

    fn visit_str<E: Error>(self, text: &str) -> Result<ValueId, E> {
        Ok(self.0.values.string(i_json(text)?))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<ValueId, A::Error> {
        let start = self.0.items.len();
        while let Some(id) = items.next_element_seed(Into(&mut *self.0))? {
            self.0.items.push(id);
        }
        let list = self.0.values.list(&self.0.items[start..]);
        self.0.items.truncate(start);
        Ok(list)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut members: A) -> Result<ValueId, A::Error> {
        let start = self.0.members.len();
        while let Some(name) = members.next_key_seed(Name)? {
            let id = members.next_value_seed(Into(&mut *self.0))?;
            self.0.members.push((name, id));
        }
        let Reading {
            values, members, ..
        } = &mut *self.0;
        let named = &mut members[start..];
        named.sort_by(|(x, _), (y, _)| x.cmp(y));
        if let Some([(name, _), _]) = named.array_windows().find(|[(x, _), (y, _)]| x == y) {
            return Err(A::Error::custom(format!(
                "an object repeats member name {name:?}"
            )));
        }
        let object = values.object(named.iter().map(|(name, id)| (&**name, *id)).collect());
        members.truncate(start);
        Ok(object)
    }
}

/// `magnitude`'s decimal text, written into `digits` so that no number allocates.
fn decimal(mut magnitude: u64, negative: bool, digits: &mut [u8; 21]) -> &str {
    let mut at = digits.len();
    loop {
        at -= 1;
        digits[at] = b'0' + (magnitude % 10) as u8;
        magnitude /= 10;
        if magnitude == 0 {
            break;
        }
    }
    if negative {
        at -= 1;
        digits[at] = b'-';
    }
    std::str::from_utf8(&digits[at..]).expect("ASCII digits")
}

struct Name;

impl<'de> DeserializeSeed<'de> for Name {
    type Value = Cow<'de, str>;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<Cow<'de, str>, D::Error> {
        json.deserialize_str(self)
    }
}

impl<'de> Visitor<'de> for Name {
    type Value = Cow<'de, str>;

    fn expecting(&self, out: &mut fmt::Formatter) -> fmt::Result {
        out.write_str("a member's name")
    }

    fn visit_borrowed_str<E: Error>(self, text: &'de str) -> Result<Cow<'de, str>, E> {
        Ok(Cow::Borrowed(i_json(text)?))
    }

    fn visit_str<E: Error>(self, text: &str) -> Result<Cow<'de, str>, E> {
        Ok(Cow::Owned(i_json(text)?.to_owned()))
    }
}

fn i_json<E: Error>(text: &str) -> Result<&str, E> {
    match first_noncharacter(text) {
        Some(char) => Err(E::custom(format!("a string has noncharacter U+{char:04X}"))),
        None => Ok(text),
    }
}

pub(crate) fn i_json_words<'w>(mut words: impl Iterator<Item = &'w String>) -> Done<()> {
    match words.find_map(|word| first_noncharacter(word)) {
        Some(char) => error(format!("A word has noncharacter U+{char:04X}")),
        None => Ok(()),
    }
}
