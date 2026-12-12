use std::fmt;

use serde::de::{IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::util::i_json::{text_break, whole};
use crate::work::Done;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentEncoding {
    Micrograph,
    Macrograph,
}

/// Which encoding a document's text is: a micrograph, an object with no
/// `encoding`, or a macrograph, one whose `encoding` is `"macrograph"`;
/// none for other JSON. Refuses text that is no I-JSON, but for a
/// micrograph's, which its reader checks.
pub fn document_encoding(json: &[u8]) -> Done<Option<DocumentEncoding>> {
    let read = |text| whole(text, |reader| reader.deserialize_any(EncodingOf));
    match std::str::from_utf8(json).ok().map(read) {
        Some(Ok(Some(DocumentEncoding::Micrograph))) => Ok(Some(DocumentEncoding::Micrograph)),
        Some(Ok(found)) => text_break(json).map(|_| found),
        _ => read(text_break(json)?),
    }
}

struct EncodingOf;

impl<'de> Visitor<'de> for EncodingOf {
    type Value = Option<DocumentEncoding>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("JSON")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut encoding = Some(DocumentEncoding::Micrograph);
        while let Some(key) = map.next_key::<String>()? {
            if key == "encoding" {
                let IsMacrograph(macrograph) = map.next_value()?;
                encoding = macrograph.then_some(DocumentEncoding::Macrograph);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(encoding)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(None)
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
}

struct IsMacrograph(bool);

impl<'de> Deserialize<'de> for IsMacrograph {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(MacrographOf)
    }
}

struct MacrographOf;

impl<'de> Visitor<'de> for MacrographOf {
    type Value = IsMacrograph;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("JSON")
    }

    fn visit_str<E>(self, text: &str) -> Result<IsMacrograph, E> {
        Ok(IsMacrograph(text == "macrograph"))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<IsMacrograph, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(IsMacrograph(false))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<IsMacrograph, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(IsMacrograph(false))
    }

    fn visit_bool<E>(self, _: bool) -> Result<IsMacrograph, E> {
        Ok(IsMacrograph(false))
    }

    fn visit_i64<E>(self, _: i64) -> Result<IsMacrograph, E> {
        Ok(IsMacrograph(false))
    }

    fn visit_u64<E>(self, _: u64) -> Result<IsMacrograph, E> {
        Ok(IsMacrograph(false))
    }

    fn visit_f64<E>(self, _: f64) -> Result<IsMacrograph, E> {
        Ok(IsMacrograph(false))
    }

    fn visit_unit<E>(self) -> Result<IsMacrograph, E> {
        Ok(IsMacrograph(false))
    }
}

#[cfg(test)]
mod tests {
    use super::{DocumentEncoding, document_encoding};
    use crate::work::Fail;

    #[test]
    fn tells_the_encodings_apart() {
        let cases: [(&str, Option<DocumentEncoding>); 9] = [
            (
                r#"{"spec":"micro-sbom","version":1}"#,
                Some(DocumentEncoding::Micrograph),
            ),
            ("{}", Some(DocumentEncoding::Micrograph)),
            (
                r#"{"a":[{"encoding":1}],"encoding":"macrograph"}"#,
                Some(DocumentEncoding::Macrograph),
            ),
            (r#"{"encoding":"micrograph"}"#, None),
            (r#"{"encoding":null}"#, None),
            (r#"{"encoding":["macrograph"]}"#, None),
            (r#"[{"encoding":"macrograph"}]"#, None),
            (r#""macrograph""#, None),
            ("null", None),
        ];
        for (text, expected) in cases {
            assert_eq!(
                document_encoding(text.as_bytes()).expect(text),
                expected,
                "{text}"
            );
        }
    }

    #[test]
    fn refuses_no_json_and_macrographs_no_i_json() {
        for text in [
            "",
            "{",
            "{} {}",
            r#"{"encoding":"macrograph","encoding":"macrograph"}"#,
            r#"{"encoding":"macrograph","encoding":1}"#,
            r#"{"encoding":1,"encoding":"macrograph"}"#,
            &format!(
                r#"{{"encoding":"macrograph","a":{}{}}}"#,
                "[".repeat(64),
                "]".repeat(64)
            ),
            "{\"encoding\":\"macrograph\",\"a\":\"\\ud800\"}",
        ] {
            assert!(
                matches!(document_encoding(text.as_bytes()), Err(Fail::Text(message)) if message.starts_with("Document text: ")),
                "{text}"
            );
        }
    }
}
