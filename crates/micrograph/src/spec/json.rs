use std::fmt;

use rustc_hash::FxHashSet;
use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};

/// A JSON value with its members in the order the text gives them.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

pub type Members = [(String, Json)];

impl Json {
    /// Refuses lone surrogates and noncharacters (§2.1), numbers beyond binary64's range (§2.2)
    /// and duplicate member names (§2.3), as RFC 7493 (I-JSON) asks.
    pub fn parse(text: &str) -> Result<Json, String> {
        if has_lone_surrogate(text) {
            return Err("has a lone surrogate".to_string());
        }
        let mut deserializer = serde_json::Deserializer::from_str(text);
        deserializer.disable_recursion_limit();
        let json = Json::deserialize(serde_stacker::Deserializer::new(&mut deserializer))
            .and_then(|json| deserializer.end().map(|()| json))
            .map_err(|problem| problem.to_string())?;
        match json.noncharacter() {
            Some(point) => Err(format!("has noncharacter U+{point:04X}")),
            None => Ok(json),
        }
    }

    fn noncharacter(&self) -> Option<u32> {
        enum Part<'a> {
            Text(&'a str),
            Value(&'a Json),
        }
        let mut pending = vec![Part::Value(self)];
        while let Some(part) = pending.pop() {
            match part {
                Part::Text(text) => {
                    if let Some(point) = text.chars().map(u32::from).find(|&point| {
                        (0xFDD0..=0xFDEF).contains(&point) || point & 0xFFFE == 0xFFFE
                    }) {
                        return Some(point);
                    }
                }
                Part::Value(Json::String(text)) => pending.push(Part::Text(text)),
                Part::Value(Json::Array(elements)) => {
                    pending.extend(elements.iter().rev().map(Part::Value));
                }
                Part::Value(Json::Object(members)) => {
                    for (key, value) in entries(members).into_iter().rev() {
                        pending.push(Part::Value(value));
                        pending.push(Part::Text(key));
                    }
                }
                Part::Value(_) => {}
            }
        }
        None
    }
}

/// Text holds no raw surrogates, only escaped ones.
fn has_lone_surrogate(text: &str) -> bool {
    let bytes = text.as_bytes();
    let unit = |at: usize| -> Option<u32> {
        let digits = bytes.get(at..at + 6)?.strip_prefix(b"\\u")?;
        u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
    };
    let (mut at, mut in_string) = (0, false);
    while at < bytes.len() {
        match (in_string, bytes[at]) {
            (_, b'"') => in_string = !in_string,
            (true, b'\\') => match unit(at) {
                Some(0xD800..=0xDBFF) => match unit(at + 6) {
                    Some(0xDC00..=0xDFFF) => at += 11,
                    _ => return true,
                },
                Some(0xDC00..=0xDFFF) => return true,
                Some(_) => at += 5,
                None => at += 1,
            },
            _ => {}
        }
        at += 1;
    }
    false
}

// JSON.parse takes any depth, so dropping one never recurses.
impl Drop for Json {
    fn drop(&mut self) {
        let mut pending = Vec::new();
        let take = |value: &mut Json, pending: &mut Vec<Json>| match value {
            Json::Array(elements) => pending.append(elements),
            Json::Object(members) => pending.extend(members.drain(..).map(|(_, value)| value)),
            _ => {}
        };
        take(self, &mut pending);
        while let Some(mut value) = pending.pop() {
            take(&mut value, &mut pending);
        }
    }
}

pub fn member<'a>(members: &'a Members, name: &str) -> Option<&'a Json> {
    members
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

/// Members in the order JavaScript enumerates them: array indexes ascending, then the rest as written.
pub fn entries(members: &Members) -> Vec<(&str, &Json)> {
    let mut indexed: Vec<(u32, &str, &Json)> = Vec::new();
    let mut named: Vec<(&str, &Json)> = Vec::new();
    for (key, value) in members {
        match array_index(key) {
            Some(index) => indexed.push((index, key, value)),
            None => named.push((key, value)),
        }
    }
    indexed.sort_by_key(|&(index, ..)| index);
    indexed
        .into_iter()
        .map(|(_, key, value)| (key, value))
        .chain(named)
        .collect()
}

fn array_index(key: &str) -> Option<u32> {
    let canonical = key == "0" || (!key.starts_with('0') && !key.is_empty());
    if !canonical || !key.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    key.parse::<u32>().ok().filter(|&index| index != u32::MAX)
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Json, D::Error> {
        from.deserialize_any(JsonVisitor)
    }
}

struct JsonVisitor;

impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Json;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_unit<E: Error>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }

    fn visit_bool<E: Error>(self, value: bool) -> Result<Json, E> {
        Ok(Json::Bool(value))
    }

    fn visit_i64<E: Error>(self, value: i64) -> Result<Json, E> {
        Ok(Json::Number(value as f64))
    }

    fn visit_u64<E: Error>(self, value: u64) -> Result<Json, E> {
        Ok(Json::Number(value as f64))
    }

    fn visit_f64<E: Error>(self, value: f64) -> Result<Json, E> {
        Ok(Json::Number(value))
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<Json, E> {
        Ok(Json::String(value.to_string()))
    }

    fn visit_string<E: Error>(self, value: String) -> Result<Json, E> {
        Ok(Json::String(value))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
        let mut elements = Vec::new();
        while let Some(element) = seq.next_element()? {
            elements.push(element);
        }
        Ok(Json::Array(elements))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
        let mut members = Vec::new();
        let mut seen = FxHashSet::default();
        while let Some(key) = map.next_key::<String>()? {
            if !seen.insert(key.clone()) {
                return Err(A::Error::custom(format_args!("duplicate member {key:?}")));
            }
            let value = map.next_value()?;
            members.push((key, value));
        }
        Ok(Json::Object(members))
    }
}

#[cfg(test)]
mod tests {
    use super::{Json, entries};

    #[test]
    fn enumerates_members_as_javascript_does() {
        let Ok(Json::Object(ref members)) = Json::parse(r#"{"b":1,"10":2,"a":3,"2":4,"01":5}"#)
        else {
            panic!("an object");
        };
        let keys: Vec<&str> = entries(members).into_iter().map(|(key, _)| key).collect();
        assert_eq!(keys, ["2", "10", "b", "a", "01"]);
    }

    #[test]
    fn refuses_what_i_json_refuses() {
        for text in [r#"{"a":1,"a":2}"#, "1e400"] {
            assert!(Json::parse(text).is_err(), "{text}");
        }
        for (text, problem) in [
            (r#"["\\ud800", "\ufffe"]"#, "has noncharacter U+FFFE"),
            (r#"{"a\udc00b":1}"#, "has a lone surrogate"),
            (r#""\ud800\ud800\udc00""#, "has a lone surrogate"),
            (r#"{"a":"\uFDD0","\ufffe":1}"#, "has noncharacter U+FDD0"),
            (r#"{"b":"\uFDD0","0":"\ufffe"}"#, "has noncharacter U+FFFE"),
            ("{\"\u{10FFFF}\":\"\u{FDD0}\"}", "has noncharacter U+10FFFF"),
            (r#""\ud83f\udffe""#, "has noncharacter U+1FFFE"),
        ] {
            assert_eq!(Json::parse(text), Err(problem.to_string()), "{text}");
        }
        for text in [
            r#""\\ud800""#,
            r#""\ud83d\ude00""#,
            r#""\ufdcf\ufdf0\ufffd""#,
        ] {
            assert!(Json::parse(text).is_ok(), "{text}");
        }
    }

    #[test]
    fn reads_and_drops_any_depth() {
        let depth = 200_000;
        let text = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        assert!(Json::parse(&text).is_ok());
    }
}
