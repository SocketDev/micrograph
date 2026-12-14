use foldhash::HashSet;

use crate::work::{Done, Fail};

pub fn is_noncharacter(point: u32) -> bool {
    (0xFDD0..=0xFDEF).contains(&point) || point & 0xFFFE == 0xFFFE
}

pub fn first_noncharacter(text: &str) -> Option<u32> {
    // Every noncharacter's UTF-8 leads with a byte from 0xEF.
    if text.bytes().all(|byte| byte < 0xEF) {
        return None;
    }
    text.chars()
        .map(u32::from)
        .find(|&point| is_noncharacter(point))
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
    unit_digits(bytes.get(at..at + 6)?.strip_prefix(b"\\u")?)
}

/// The deepest a document nests: each array or object one deeper than what holds it, the
/// outermost at 1 (MicroSBOM §3).
pub const GRAPH_MAX_DEPTH: usize = 64;

pub fn nests_too_deep(json: &[u8]) -> bool {
    let (mut depth, mut in_string, mut escaped) = (0, false, false);
    for &byte in json {
        match (in_string, byte) {
            (true, _) if escaped => escaped = false,
            (true, b'\\') => escaped = true,
            (_, b'"') => in_string = !in_string,
            (false, b'[' | b'{') => {
                depth += 1;
                if depth > GRAPH_MAX_DEPTH {
                    return true;
                }
            }
            (false, b']' | b'}') => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    false
}

// Most records are small objects, so they scan their names rather than allocate a set.
const SCANNED: usize = 16;

// Past this many names, a block's further record members go uncounted.
const CENSUS_KEYS: usize = 64;

/// Per member of a document's outermost object: the objects its value holds
/// one level in, and the numbers under each member name of those objects.
#[derive(Default)]
pub(crate) struct Census {
    blocks: Vec<CensusBlock>,
}

struct CensusBlock {
    name: Vec<u8>,
    objects: usize,
    keys: Vec<(Vec<u8>, usize)>,
}

impl Census {
    /// The objects the member `name` holds one level in, and how many
    /// numbers their member `key` holds; zero for those not counted.
    pub(crate) fn of(&self, name: &str) -> Option<(usize, impl Fn(&str) -> usize)> {
        let block = self
            .blocks
            .iter()
            .find(|block| block.name == name.as_bytes())?;
        let numbers = |key: &str| {
            block
                .keys
                .iter()
                .find(|(name, _)| name == key.as_bytes())
                .map_or(0, |&(_, numbers)| numbers)
        };
        Some((block.objects, numbers))
    }

    fn count_name(&mut self, depth: usize, name: &[u8], counted: &mut Option<usize>) {
        match depth {
            1 => {
                *counted = None;
                self.blocks.push(CensusBlock {
                    name: name.to_vec(),
                    objects: 0,
                    keys: Vec::new(),
                });
            }
            3 => {
                let Some(block) = self.blocks.last_mut() else {
                    return;
                };
                *counted = block.keys.iter().position(|(key, _)| key == name);
                if counted.is_none() && block.keys.len() < CENSUS_KEYS {
                    *counted = Some(block.keys.len());
                    block.keys.push((name.to_vec(), 0));
                }
            }
            _ => {}
        }
    }
}

/// The text, or the first thing in it that I-JSON (RFC 7493) refuses, in text order:
/// bytes that are not UTF-8, a lone surrogate or noncharacter (§2.1), a number
/// past binary64's range (§2.2's SHOULD NOT, required here) or a repeated member
/// name (§2.3); or nesting past `GRAPH_MAX_DEPTH`. Text that is no JSON may break
/// here before its parser fails.
pub(crate) fn i_json_text(json: &[u8]) -> Result<&str, String> {
    scanned(json, None).map(|(text, _)| text)
}

/// As `i_json_text`, with the text's census.
pub(crate) fn i_json_census(json: &[u8]) -> Result<(&str, Census), String> {
    scanned(json, Some(Census::default())).map(|(text, census)| (text, census.unwrap_or_default()))
}

fn scanned(json: &[u8], census: Option<Census>) -> Result<(&str, Option<Census>), String> {
    let Ok(text) = std::str::from_utf8(json) else {
        return Err("is not UTF-8".into());
    };
    let mut breaks = Breaks {
        census,
        ..Breaks::default()
    };
    breaks.feed(json);
    let census = breaks.census.take();
    breaks.finish().map(|()| (text, census))
}

/// What `i_json_text` finds past UTF-8, in text given a piece at a time.
#[derive(Default)]
pub(crate) struct Breaks {
    objects: Vec<Open>,
    // The names of open objects, by where they are in `text`.
    names: Vec<std::ops::Range<usize>>,
    text: Vec<u8>,
    // The number being read.
    token: Vec<u8>,
    depth: usize,
    state: Scanning,
    // `Some(Ok)` once the text is no JSON, which ends the search.
    found: Option<Result<(), String>>,
    census: Option<Census>,
    // The member of the record being read whose numbers count.
    counted: Option<usize>,
}

// The bytes outside strings that `Breaks::between` acts on.
const MARKS: [bool; 256] = {
    let mut marks = [false; 256];
    let mut at = 0;
    while at < 256 {
        marks[at] = matches!(
            at as u8,
            b'{' | b'}' | b'[' | b']' | b',' | b':' | b'"' | b'-' | b'0'..=b'9'
        );
        at += 1;
    }
    marks
};

// Arrays hold no names, so an object counts those open in it rather than
// keeping a frame each: memory follows object depth only.
struct Open {
    first: usize,
    arrays: usize,
    set: Option<Box<HashSet<Vec<u8>>>>,
    name_next: bool,
}

#[derive(Default)]
enum Scanning {
    #[default]
    Between,
    String {
        // Where a member name starts in `Breaks::text`, which collects it.
        name: Option<usize>,
        escaped: bool,
        at: Escape,
    },
    Number,
}

enum Escape {
    No,
    Backslash,
    Unit(Vec<u8>),
    Low {
        high: u32,
        unit: Vec<u8>,
    },
    Char {
        bytes: [u8; 4],
        len: usize,
        need: usize,
    },
}

impl Breaks {
    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        let mut at = 0;
        while at < bytes.len() && self.found.is_none() {
            at = match self.state {
                Scanning::Between => {
                    match bytes[at..].iter().position(|&byte| MARKS[byte as usize]) {
                        Some(skipped) => self.between(bytes[at + skipped], at + skipped),
                        None => bytes.len(),
                    }
                }
                Scanning::Number => self.number(bytes, at),
                Scanning::String { .. } => self.string(bytes, at),
            };
        }
    }

    /// The first break, of the text given whole.
    pub(crate) fn finish(mut self) -> Result<(), String> {
        if self.found.is_none() {
            match std::mem::take(&mut self.state) {
                Scanning::Number => self.number_end(),
                Scanning::String {
                    at: Escape::Low { .. },
                    ..
                } => self.found = Some(Err("has a lone surrogate".into())),
                _ => {}
            }
        }
        self.found.unwrap_or(Ok(()))
    }

    fn between(&mut self, byte: u8, at: usize) -> usize {
        let open = self.objects.last_mut().filter(|object| object.arrays == 0);
        match byte {
            b'{' | b'[' if self.depth == GRAPH_MAX_DEPTH => {
                self.found = Some(Err(format!("nests deeper than {GRAPH_MAX_DEPTH}")));
            }
            b'{' => {
                if self.depth == 2
                    && let Some(block) = self.census_block()
                {
                    block.objects += 1;
                    self.counted = None;
                }
                self.depth += 1;
                self.objects.push(Open {
                    first: self.names.len(),
                    arrays: 0,
                    set: None,
                    name_next: true,
                });
            }
            b'}' => {
                self.depth = self.depth.saturating_sub(1);
                if let Some(object) = self.objects.pop() {
                    if let Some(first) = self.names.get(object.first) {
                        self.text.truncate(first.start);
                    }
                    self.names.truncate(object.first);
                }
            }
            b'[' => {
                if self.depth == 2 {
                    self.counted = None;
                }
                self.depth += 1;
                if let Some(object) = self.objects.last_mut() {
                    object.arrays += 1;
                }
            }
            b']' => {
                self.depth = self.depth.saturating_sub(1);
                if let Some(object) = self.objects.last_mut() {
                    object.arrays = object.arrays.saturating_sub(1);
                }
            }
            b',' | b':' => {
                if let Some(object) = open {
                    object.name_next = byte == b',';
                }
            }
            b'"' => {
                let name = open.is_some_and(|object| object.name_next);
                self.state = Scanning::String {
                    name: name.then_some(self.text.len()),
                    escaped: false,
                    at: Escape::No,
                };
            }
            b'-' | b'0'..=b'9' => {
                if self.depth >= 3
                    && let Some(key) = self.counted
                    && let Some(block) = self.census_block()
                {
                    block.keys[key].1 += 1;
                }
                self.token.clear();
                self.token.push(byte);
                self.state = Scanning::Number;
            }
            _ => {}
        }
        at + 1
    }

    fn census_block(&mut self) -> Option<&mut CensusBlock> {
        self.census.as_mut()?.blocks.last_mut()
    }

    fn number(&mut self, bytes: &[u8], at: usize) -> usize {
        let Some(length) = bytes[at..]
            .iter()
            .position(|byte| !matches!(byte, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'))
        else {
            self.token.extend_from_slice(&bytes[at..]);
            return bytes.len();
        };
        self.token.extend_from_slice(&bytes[at..at + length]);
        self.state = Scanning::Between;
        self.number_end();
        at + length
    }

    fn number_end(&mut self) {
        let Ok(token) = std::str::from_utf8(&self.token) else {
            return;
        };
        // Without an exponent, only more than 308 digits reach past binary64.
        if (token.len() > 308 || token.contains(['e', 'E']))
            && token.parse::<f64>().is_ok_and(f64::is_infinite)
        {
            self.found = Some(Err("has a number beyond binary64's range".into()));
        }
    }

    fn string(&mut self, bytes: &[u8], at: usize) -> usize {
        let Scanning::String {
            name,
            escaped,
            at: escape,
        } = &mut self.state
        else {
            return at;
        };
        let byte = bytes[at];
        if matches!(escape, Escape::No) {
            let plain = bytes[at..]
                .iter()
                .position(|&byte| byte == b'"' || byte == b'\\' || byte >= 0x80)
                .unwrap_or(bytes.len() - at);
            if plain > 0 {
                if name.is_some() {
                    self.text.extend_from_slice(&bytes[at..at + plain]);
                }
                return at + plain;
            }
        }
        if name.is_some() && (byte != b'"' || !matches!(escape, Escape::No)) {
            self.text.push(byte);
        }
        let next = match escape {
            Escape::No => match byte {
                b'"' => {
                    let (name, escaped) = (name.take(), *escaped);
                    self.state = Scanning::Between;
                    if let Some(name) = name {
                        self.name(name, escaped);
                    }
                    return at + 1;
                }
                b'\\' => {
                    *escaped = true;
                    Escape::Backslash
                }
                0xC0..=0xDF => Escape::Char {
                    bytes: [byte, 0, 0, 0],
                    len: 1,
                    need: 2,
                },
                0xE0..=0xEF => Escape::Char {
                    bytes: [byte, 0, 0, 0],
                    len: 1,
                    need: 3,
                },
                0xF0..=0xF7 => Escape::Char {
                    bytes: [byte, 0, 0, 0],
                    len: 1,
                    need: 4,
                },
                0x80.. => return self.no_json(at),
                _ => Escape::No,
            },
            Escape::Backslash => match byte {
                b'u' => Escape::Unit(Vec::with_capacity(4)),
                0x80.. => return self.no_json(at),
                _ => Escape::No,
            },
            Escape::Char { bytes, len, need } => {
                bytes[*len] = byte;
                *len += 1;
                if *len < *need {
                    return at + 1;
                }
                let Some(char) = std::str::from_utf8(&bytes[..*need])
                    .ok()
                    .and_then(|text| text.chars().next())
                else {
                    return self.no_json(at);
                };
                if let Err(problem) = noncharacter(char.into()) {
                    self.found = Some(Err(problem));
                }
                Escape::No
            }
            Escape::Unit(digits) => {
                digits.push(byte);
                if digits.len() < 4 {
                    return at + 1;
                }
                match unit_digits(digits) {
                    Some(high @ 0xD800..=0xDBFF) => Escape::Low {
                        high,
                        unit: Vec::with_capacity(6),
                    },
                    Some(0xDC00..=0xDFFF) => {
                        self.found = Some(Err("has a lone surrogate".into()));
                        Escape::No
                    }
                    Some(point) => {
                        if let Err(problem) = noncharacter(point) {
                            self.found = Some(Err(problem));
                        }
                        Escape::No
                    }
                    None => return self.no_json(at),
                }
            }
            Escape::Low { high, unit } => {
                unit.push(byte);
                if unit.len() < 6 {
                    return at + 1;
                }
                match self::unit(unit, 0) {
                    Some(low @ 0xDC00..=0xDFFF) => {
                        let point = 0x10000 + ((*high - 0xD800) << 10) + (low - 0xDC00);
                        if let Err(problem) = noncharacter(point) {
                            self.found = Some(Err(problem));
                        }
                    }
                    _ => self.found = Some(Err("has a lone surrogate".into())),
                }
                Escape::No
            }
        };
        *escape = next;
        at + 1
    }

    fn no_json(&mut self, at: usize) -> usize {
        self.found = Some(Ok(()));
        at + 1
    }

    fn name(&mut self, from: usize, escaped: bool) {
        if escaped {
            let Some(name) = unescaped(&self.text[from..]) else {
                self.found = Some(Ok(()));
                return;
            };
            self.text.truncate(from);
            self.text.extend(name);
        }
        let Some(object) = self.objects.last_mut() else {
            return;
        };
        let text = &self.text;
        let name = &text[from..];
        let members = &self.names[object.first..];
        let repeated = match &mut object.set {
            Some(set) => !set.insert(name.to_vec()),
            None if members.len() < SCANNED => {
                members.iter().any(|member| &text[member.clone()] == name)
            }
            None => {
                let mut set: HashSet<Vec<u8>> = members
                    .iter()
                    .map(|member| text[member.clone()].to_vec())
                    .collect();
                let repeated = !set.insert(name.to_vec());
                object.set = Some(Box::new(set));
                repeated
            }
        };
        if repeated {
            let name = String::from_utf8_lossy(name);
            self.found = Some(match serde_json::to_string(&name) {
                Ok(name) => Err(format!("duplicate member {name}")),
                Err(_) => Ok(()),
            });
            return;
        }
        if let Some(census) = &mut self.census {
            census.count_name(self.depth, name, &mut self.counted);
        }
        if object.set.is_none() {
            self.names.push(from..self.text.len());
        } else {
            self.text.truncate(from);
        }
    }
}

/// Whether bytes given a piece at a time are UTF-8.
#[derive(Default)]
pub(crate) struct Utf8 {
    broken: bool,
    // A character's first bytes, ending the last piece.
    carry: Vec<u8>,
}

impl Utf8 {
    pub(crate) fn feed(&mut self, mut bytes: &[u8]) {
        if self.broken {
            return;
        }
        while !self.carry.is_empty() {
            let Some((&byte, rest)) = bytes.split_first() else {
                return;
            };
            self.carry.push(byte);
            bytes = rest;
            match std::str::from_utf8(&self.carry) {
                Ok(_) => self.carry.clear(),
                Err(problem) if problem.error_len().is_none() => {}
                Err(_) => {
                    self.broken = true;
                    return;
                }
            }
        }
        if let Err(problem) = std::str::from_utf8(bytes) {
            match problem.error_len() {
                Some(_) => self.broken = true,
                None => self.carry = bytes[problem.valid_up_to()..].to_vec(),
            }
        }
    }

    pub(crate) fn finish(&self) -> bool {
        !self.broken && self.carry.is_empty()
    }
}

fn unit_digits(digits: &[u8]) -> Option<u32> {
    let digits: &[u8; 4] = digits.try_into().ok()?;
    u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
}

/// The text, unless I-JSON refuses it.
pub(crate) fn text_break(json: &[u8]) -> Done<&str> {
    i_json_text(json).map_err(text_refused)
}

pub(crate) fn text_refused(problem: impl std::fmt::Display) -> Fail {
    Fail::Text(format!("Document text: {problem}"))
}

/// What `read` reads of the text, refused unless the text is one JSON value.
pub(crate) fn whole<'de, T>(
    text: &'de str,
    read: impl FnOnce(
        &mut serde_json::Deserializer<serde_json::de::StrRead<'de>>,
    ) -> serde_json::Result<T>,
) -> Done<T> {
    let mut deserializer = serde_json::Deserializer::from_str(text);
    read(&mut deserializer)
        .and_then(|value| deserializer.end().map(|()| value))
        .map_err(|problem| text_refused(format!("is no JSON: {problem}")))
}

/// A string's UTF-16, decoded into `into` unless I-JSON refuses it (§2.1).
pub(crate) fn i_json_utf16(units: &[u16], into: &mut String) -> Done<()> {
    let refused = |broken: String| Fail::Error(format!("A string that {broken} is not I-JSON"));
    into.clear();
    for char in char::decode_utf16(units.iter().copied()) {
        let char = char.map_err(|_| refused("has a lone surrogate".into()))?;
        noncharacter(char.into()).map_err(refused)?;
        into.push(char);
    }
    Ok(())
}

/// The string these UTF-16 units spell, refused unless it is I-JSON.
pub fn i_json_string(units: &[u16]) -> Done<String> {
    let mut text = String::new();
    i_json_utf16(units, &mut text)?;
    Ok(text)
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
    use super::{Breaks, GRAPH_MAX_DEPTH, Utf8, i_json_census, i_json_text};

    #[test]
    fn counts_each_blocks_records_and_the_numbers_under_their_members() {
        let text =
            br#"{"v": 1, "a": [{"x": [1, 2, {"y": 3}], "z": "4"}, {"x": 5}, [6]], "b": {"x": 7}}"#;
        let (_, census) = i_json_census(text).expect("I-JSON");
        let (objects, numbers) = census.of("a").expect("a block");
        assert_eq!(
            (objects, numbers("x"), numbers("y"), numbers("z")),
            (2, 4, 0, 0)
        );
        let (objects, numbers) = census.of("b").expect("a member");
        assert_eq!((objects, numbers("x")), (0, 0));
        assert!(census.of("v").is_some_and(|(objects, _)| objects == 0));
        assert!(census.of("c").is_none());
    }

    fn i_json_break(json: &[u8]) -> Option<String> {
        i_json_text(json).err()
    }

    fn streamed(json: &[u8], pieces: impl Iterator<Item = usize>) -> Option<String> {
        let (mut breaks, mut utf8) = (Breaks::default(), Utf8::default());
        let mut from = 0;
        for cut in pieces.chain([json.len()]) {
            breaks.feed(&json[from..cut]);
            utf8.feed(&json[from..cut]);
            from = cut;
        }
        if !utf8.finish() {
            return Some("is not UTF-8".into());
        }
        breaks.finish().err()
    }

    #[test]
    fn finds_the_same_breaks_in_text_given_in_pieces() {
        let many = (0..20)
            .map(|at| format!(r#""m{at}": [1, {{"m{at}": 2}}]"#))
            .collect::<Vec<_>>()
            .join(", ");
        let texts: Vec<Vec<u8>> = [
            r#"{"a": 1, "\u0061": 2}"#,
            r#"{"a\"b": "x\\", "c": ["\ud83d\ude00", -1.5e3, 1e400]}"#,
            r#"["a\ud800", "\udc00", "\ud800\u0041", "\uZZZZ"]"#,
            "[\"\u{fdd0}\", \"\u{10ffff}\", \"é😀\"]",
            r#"{"é": 1, "\u00e9": 2}"#,
            r#"[{"a": [[1], {"a": 1}], "a": 2}, 123456789012345678901234567890]"#,
            r#"{"a": "\é", "b": 1, "b": 2}"#,
            r#"{"x": "\u+0a1", "y": 1}"#,
            r#"{"\ud800": 1}"#,
            r#"{"a\udc00b": 1}"#,
            r#"{"\ud83d\ude00": 1, "😀": 2}"#,
            r#"{"x\"": 1, "x\u0022": 2}"#,
            r#"[1.7976931348623157e308, -0, 0.5E-3, "\udbff\udfff"]"#,
            &format!("{{{many}, \"m7\": 0}}"),
            &format!(
                "{}1{}",
                "[".repeat(GRAPH_MAX_DEPTH + 1),
                "]".repeat(GRAPH_MAX_DEPTH + 1)
            ),
        ]
        .iter()
        .map(|text| text.as_bytes().to_vec())
        .chain([
            b"[\"\xed\xa0\x80\", {\"a\": 1, \"a\": 2}]".to_vec(),
            b"[\"a\xe2\x82\"]".to_vec(),
            b"{\"a\": 1, \"a\": \xff}".to_vec(),
        ])
        .collect();
        for text in &texts {
            for end in 0..=text.len() {
                let text = &text[..end];
                let whole = i_json_break(text);
                assert_eq!(streamed(text, 1..text.len()), whole, "{text:?} by bytes");
                for cut in 0..=text.len() {
                    assert_eq!(
                        streamed(text, [cut].into_iter()),
                        whole,
                        "{text:?} cut at {cut}"
                    );
                }
            }
        }
    }

    #[test]
    fn refuses_nesting_past_the_limit() {
        let nested = |depth: usize, open: &str, close: &str| {
            format!("{}1{}", open.repeat(depth), close.repeat(depth))
        };
        let deep = format!("nests deeper than {GRAPH_MAX_DEPTH}");
        let below = nested(GRAPH_MAX_DEPTH - 1, "[", "]");
        for (text, problem) in [
            (nested(GRAPH_MAX_DEPTH, "[", "]"), None),
            (nested(GRAPH_MAX_DEPTH + 1, "[", "]"), Some(deep.as_str())),
            (nested(GRAPH_MAX_DEPTH, r#"{"a":"#, "}"), None),
            (
                nested(GRAPH_MAX_DEPTH + 1, r#"{"a":"#, "}"),
                Some(deep.as_str()),
            ),
            (format!("[{below},{below}]"), None),
            (format!(r#"["{}"]"#, "[".repeat(GRAPH_MAX_DEPTH)), None),
        ] {
            assert_eq!(i_json_break(text.as_bytes()).as_deref(), problem, "{text}");
        }
    }

    #[test]
    fn finds_the_first_break_in_text_order() {
        for (text, problem) in [
            (r#"["a\ud800"]"#, Some("has a lone surrogate")),
            (r#"["\udc00"]"#, Some("has a lone surrogate")),
            (r#"["😀", "😀"]"#, None),
            ("[\"\u{fdd0}\"]", Some("has noncharacter U+FDD0")),
            ("[\"\u{ffff}\"]", Some("has noncharacter U+FFFF")),
            ("[\"\u{10ffff}\"]", Some("has noncharacter U+10FFFF")),
            ("{\"\u{fdef}\": 1}", Some("has noncharacter U+FDEF")),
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
            (r#"{"a": ["a", "a"], "b": [[{"a": 1}]]}"#, None),
            (
                r#"{"a": [[1], {"a": 1}], "a": 2}"#,
                Some(r#"duplicate member "a""#),
            ),
            (r#"["\udbff\udfff"]"#, Some("has noncharacter U+10FFFF")),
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
    fn refuses_bytes_that_are_not_utf8_wherever_they_are() {
        for bytes in [
            &b"[\"\xed\xa0\x80\", {\"a\": 1, \"a\": 2}]"[..],
            b"[\"\xc0\x80\"]",
            b"[\"a\xe2\x82\"]",
            b"[1, \xff]",
        ] {
            assert_eq!(i_json_break(bytes).as_deref(), Some("is not UTF-8"));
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
            (format!("[1{}]", "0".repeat(308)), None),
            (
                format!("[-{}.5]", digits(309)),
                Some("has a number beyond binary64's range"),
            ),
        ] {
            assert_eq!(i_json_break(text.as_bytes()).as_deref(), problem, "{text}");
        }
    }
}
