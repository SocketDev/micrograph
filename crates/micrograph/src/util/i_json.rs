use std::borrow::Cow;

use rustc_hash::FxHashSet;

use crate::work::{Done, Fail};

pub fn is_noncharacter(point: u32) -> bool {
    (0xFDD0..=0xFDEF).contains(&point) || point & 0xFFFE == 0xFFFE
}

/// Text holds no raw surrogates, only escaped ones.
pub fn has_lone_surrogate(bytes: &[u8]) -> bool {
    let (mut at, mut in_string) = (0, false);
    while at < bytes.len() {
        match (in_string, bytes[at]) {
            (_, b'"') => in_string = !in_string,
            (true, b'\\') => match unit(bytes, at) {
                Some(0xD800..=0xDBFF) => match unit(bytes, at + 6) {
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

fn unit(bytes: &[u8], at: usize) -> Option<u32> {
    let digits = bytes.get(at..at + 6)?.strip_prefix(b"\\u")?;
    u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
}

// Objects past this many members look names up in a set; smaller ones scan.
const SCANNED: usize = 16;

enum Frame<'a> {
    Array,
    Object {
        first: usize,
        set: Option<FxHashSet<Cow<'a, [u8]>>>,
        name_next: bool,
    },
}

/// The first thing in a JSON text that I-JSON (RFC 7493) refuses, in text order:
/// a lone surrogate or noncharacter (§2.1), a number past binary64's range (§2.2)
/// or a repeated member name (§2.3). Text that is no JSON is left to its parser.
pub fn i_json_break(json: &[u8]) -> Option<String> {
    let mut frames: Vec<Frame> = Vec::new();
    let mut names: Vec<Cow<[u8]>> = Vec::new();
    let mut at = 0;
    while at < json.len() {
        match json[at] {
            b'{' => frames.push(Frame::Object {
                first: names.len(),
                set: None,
                name_next: true,
            }),
            b'[' => frames.push(Frame::Array),
            b'}' | b']' => {
                if let Some(Frame::Object { first, .. }) = frames.pop() {
                    names.truncate(first);
                }
            }
            b',' | b':' => {
                if let Some(Frame::Object { name_next, .. }) = frames.last_mut() {
                    *name_next = json[at] == b',';
                }
            }
            b'"' => {
                let (end, escaped) = match string_end(json, at + 1) {
                    Ok(Some(found)) => found,
                    Ok(None) => return None,
                    Err(problem) => return Some(problem),
                };
                if let Some(Frame::Object {
                    first,
                    set,
                    name_next: true,
                }) = frames.last_mut()
                {
                    let raw = &json[at + 1..end];
                    let name = if escaped {
                        Cow::Owned(unescaped(raw)?)
                    } else {
                        Cow::Borrowed(raw)
                    };
                    let members = &names[*first..];
                    let repeated = match set {
                        Some(set) => !set.insert(name.clone()),
                        None if members.len() < SCANNED => members.contains(&name),
                        None => {
                            let mut found: FxHashSet<_> = members.iter().cloned().collect();
                            let repeated = !found.insert(name.clone());
                            *set = Some(found);
                            repeated
                        }
                    };
                    if repeated {
                        let name = String::from_utf8_lossy(&name);
                        return Some(format!(
                            "duplicate member {}",
                            serde_json::to_string(&name).ok()?
                        ));
                    }
                    if set.is_none() {
                        names.push(name);
                    }
                }
                at = end;
            }
            b'-' | b'0'..=b'9' => {
                let end = json[at..]
                    .iter()
                    .position(|byte| {
                        !matches!(byte, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
                    })
                    .map_or(json.len(), |length| at + length);
                let token = &json[at..end];
                // Without an exponent, only more than 308 digits reach past binary64.
                if (token.len() > 308 || token.iter().any(|byte| matches!(byte, b'e' | b'E')))
                    && std::str::from_utf8(token)
                        .ok()?
                        .parse::<f64>()
                        .is_ok_and(f64::is_infinite)
                {
                    return Some("has a number beyond binary64's range".into());
                }
                at = end - 1;
            }
            _ => {}
        }
        at += 1;
    }
    None
}

pub(crate) fn text_break(json: &[u8]) -> Done<()> {
    match i_json_break(json) {
        Some(problem) => Err(Fail::Text(format!("Document text: {problem}"))),
        None => Ok(()),
    }
}

// Where a string's closing quote is, and whether it has escapes; `None` for text
// that is no JSON.
fn string_end(json: &[u8], mut at: usize) -> Result<Option<(usize, bool)>, String> {
    let mut escaped = false;
    loop {
        let Some(&byte) = json.get(at) else {
            return Ok(None);
        };
        match byte {
            b'"' => return Ok(Some((at, escaped))),
            b'\\' => {
                escaped = true;
                if json.get(at + 1) != Some(&b'u') {
                    at += 2;
                    continue;
                }
                let point = match unit(json, at) {
                    Some(high @ 0xD800..=0xDBFF) => match unit(json, at + 6) {
                        Some(low @ 0xDC00..=0xDFFF) => {
                            at += 6;
                            0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00)
                        }
                        _ => return Err("has a lone surrogate".into()),
                    },
                    Some(0xDC00..=0xDFFF) => return Err("has a lone surrogate".into()),
                    Some(point) => point,
                    None => return Ok(None),
                };
                noncharacter(point)?;
                at += 6;
            }
            byte if byte < 0x80 => at += 1,
            byte => {
                let width = match byte {
                    0xF0.. => 4,
                    0xE0.. => 3,
                    _ => 2,
                };
                let Some(point) = json
                    .get(at..at + width)
                    .and_then(|bytes| std::str::from_utf8(bytes).ok())
                    .and_then(|text| text.chars().next())
                else {
                    return Ok(None);
                };
                noncharacter(point.into())?;
                at += width;
            }
        }
    }
}

fn noncharacter(point: u32) -> Result<(), String> {
    if is_noncharacter(point) {
        return Err(format!("has noncharacter U+{point:04X}"));
    }
    Ok(())
}

// A name's UTF-8 with its escapes read; names are compared as read, not as written.
fn unescaped(raw: &[u8]) -> Option<Vec<u8>> {
    let quoted = [b"\"", raw, b"\""].concat();
    let name: String = serde_json::from_slice(&quoted).ok()?;
    Some(name.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::i_json_break;

    #[test]
    fn finds_the_first_break_in_text_order() {
        for (text, problem) in [
            (r#"["a\ud800"]"#, Some("has a lone surrogate")),
            (r#"["\udc00"]"#, Some("has a lone surrogate")),
            (r#"["😀", "😀"]"#, None),
            ("[\"\u{fdd0}\"]", Some("has noncharacter U+FDD0")),
            (r#"["￿"]"#, Some("has noncharacter U+FFFF")),
            (r#"["􏿿"]"#, Some("has noncharacter U+10FFFF")),
            (r#"{"﷯": 1}"#, Some("has noncharacter U+FDEF")),
            ("[1e400]", Some("has a number beyond binary64's range")),
            ("[-1e400]", Some("has a number beyond binary64's range")),
            ("[1e-400, 1.7976931348623157e308]", None),
            (
                r#"[1e400, "\ud800"]"#,
                Some("has a number beyond binary64's range"),
            ),
            (r#"{"a": 1, "a": 2}"#, Some(r#"duplicate member "a""#)),
            (r#"{"a": 1, "\u0061": 2}"#, Some(r#"duplicate member "a""#)),
            (
                "{\"a\u{7f}\": 1, \"a\u{7f}\": 2}",
                Some("duplicate member \"a\u{7f}\""),
            ),
            (r#"{"a": {"a": 1}, "b": [{"a": 1}, {"a": 2}]}"#, None),
            (r#"{"a": "a", "b": "a"}"#, None),
            ("[\"\\\"\", \"\\\\\"]", None),
            ("[\"\u{fffd}\"]", None),
            (
                r#"[{"a": 1e400"#,
                Some("has a number beyond binary64's range"),
            ),
        ] {
            assert_eq!(i_json_break(text.as_bytes()).as_deref(), problem, "{text}");
        }
    }

    #[test]
    fn finds_repeats_among_many_members_and_long_numbers() {
        let members = |count: usize| {
            (0..count)
                .map(|at| format!(r#""m{at}": 1"#))
                .collect::<Vec<_>>()
        };
        let many = members(40).join(", ");
        let digits = |count: usize| "9".repeat(count);
        for (text, problem) in [
            (format!("{{{many}}}"), None),
            (
                format!(r#"{{{many}, "m3": 2}}"#),
                Some(r#"duplicate member "m3""#),
            ),
            (
                format!(r#"{{{many}, "m39": 2}}"#),
                Some(r#"duplicate member "m39""#),
            ),
            (format!(r#"[{{{many}}}, {{{many}}}]"#), None),
            (format!("[{}]", digits(308)), None),
            (
                format!("[-{}.5]", digits(309)),
                Some("has a number beyond binary64's range"),
            ),
        ] {
            assert_eq!(i_json_break(text.as_bytes()).as_deref(), problem, "{text}");
        }
    }
}
