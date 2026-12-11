use std::fmt;

use rustc_hash::FxHashMap;
use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use crate::graph::members::{Light, Members};
use crate::graph::records::{Records, kind_of, no_object};
use crate::spec::Spec;
use crate::util::i_json::text_break;
use crate::util::js::number;
use crate::work::{Done, Fail};

#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub rule: String,
    pub at: usize,
    pub detail: String,
}

impl Problem {
    pub fn at(rule: &str, at: usize, detail: impl Into<String>) -> Self {
        Problem {
            rule: rule.to_string(),
            at,
            detail: detail.into(),
        }
    }
}

/// A document's records as validation reads them, and the breaks reading finds.
pub struct Document {
    pub records: Records,
    /// Each record's kind by its type, or -1.
    pub codes: Vec<i32>,
    /// Targets no 32-bit position holds, by record, slot and index.
    pub far: FxHashMap<(usize, usize, usize), f64>,
    /// Slots records write as an empty list, by record.
    pub empty: Vec<(usize, usize)>,
    pub problems: Vec<Problem>,
}

pub enum Read {
    Header(Problem),
    Records(Box<Document>),
}

/// Reads every record, keeping going past a record its form refuses.
pub fn read_document(spec: &Spec, json: &[u8]) -> Done<Read> {
    let text = text_break(json)?;
    let mut reader = Reader {
        spec,
        document: Document {
            records: Records::default(),
            codes: Vec::new(),
            far: FxHashMap::default(),
            empty: Vec::new(),
            problems: Vec::new(),
        },
        out_of_block: Vec::new(),
        header: None,
        block: 0,
        scoped: false,
        failed: None,
    };
    let mut deserializer = serde_json::Deserializer::from_str(text);
    let read = deserializer
        .deserialize_any(&mut reader)
        .and_then(|()| deserializer.end());
    if let Some(fail) = reader.failed {
        return Err(fail);
    }
    if let Err(problem) = read {
        return Err(Fail::Error(format!("The document is no JSON: {problem}")));
    }
    if let Some(header) = reader.header {
        return Ok(Read::Header(header));
    }
    let mut document = reader.document;
    let mut problems = reader.out_of_block;
    problems.append(&mut document.problems);
    document.problems = problems;
    Ok(Read::Records(Box::new(document)))
}

struct Reader<'a> {
    spec: &'a Spec,
    document: Document,
    out_of_block: Vec<Problem>,
    header: Option<Problem>,
    block: usize,
    scoped: bool,
    failed: Option<Fail>,
}

impl Reader<'_> {
    fn not_array(&mut self) {
        self.header = Some(Problem::at(
            &self.spec.rules.header,
            0,
            "the document is no array of records",
        ));
    }

    fn record(&mut self, object: Option<&Members>, at: usize) -> Done<()> {
        let spec = self.spec;
        let code = self.classify(object, at);
        self.document.codes.push(code);
        if at > 0
            && matches!(
                object.and_then(|object| object.get(&spec.type_member)),
                Some(Light::Str(name)) if *name == spec.header_type
            )
        {
            self.document
                .problems
                .push(Problem::at(&spec.rules.header, at, "a second header"));
        }
        let Some(object) = object else {
            self.document.records.push_none();
            self.document
                .problems
                .push(Problem::at(&spec.rules.record, at, no_object(spec, at)));
            return Ok(());
        };
        let Ok(kind) = usize::try_from(code) else {
            self.document.records.push_none();
            return Ok(());
        };
        match self.document.records.read(spec, object, kind, at, false) {
            Ok(parsed) => {
                for &(slot, index, far) in &parsed.far {
                    self.document.far.insert((at, slot, index), far);
                }
                for &slot in &parsed.empty {
                    self.document.empty.push((at, slot));
                }
                self.document.records.add(parsed);
            }
            Err(Fail::Record { rule, message }) => {
                self.document.records.push_none();
                self.document.problems.push(Problem {
                    rule,
                    at,
                    detail: message,
                });
            }
            Err(fail) => return Err(fail),
        }
        Ok(())
    }

    fn classify(&mut self, record: Option<&Members>, at: usize) -> i32 {
        let spec = self.spec;
        let kind_type = record.and_then(|record| record.get(&spec.type_member));
        let declarations = spec.blocks.len();
        if let (Some(_), Some(Light::Str(name))) = (record, kind_type)
            && *name == spec.declaration_type
        {
            if self.block > declarations {
                self.out_of_block.push(Problem::at(
                    &spec.rules.blocks,
                    at,
                    "a declaration after an overlay",
                ));
            }
            self.block = self.block.max(declarations);
            return -1;
        }
        if let (Some(record), Some(Light::Str(name))) = (record, kind_type)
            && *name == spec.overlay_type
        {
            self.block = declarations + 1;
            if record.has("scope") {
                self.scoped = true;
                return -1;
            }
            if self.scoped {
                self.out_of_block.push(Problem::at(
                    &spec.rules.blocks,
                    at,
                    "a chunk after a scoped overlay",
                ));
            }
            return -1;
        }
        let Some(kind) = record.and_then(|record| kind_of(spec, record)) else {
            return -1;
        };
        let order = spec.kinds[kind].block;
        if order < self.block
            && let Some(Light::Str(name)) = kind_type
        {
            self.out_of_block.push(Problem::at(
                &spec.rules.blocks,
                at,
                format!("a {name} out of its block"),
            ));
        }
        self.block = self.block.max(order);
        kind as i32
    }
}

fn header_break(spec: &Spec, first: Option<&Members>) -> Option<Problem> {
    let rules = &spec.rules;
    let broken = |rule: &str, detail: String| Some(Problem::at(rule, 0, detail));
    let header = match first {
        Some(header)
            if matches!(
                header.get(&spec.type_member),
                Some(Light::Str(name)) if *name == spec.header_type
            ) =>
        {
            header
        }
        _ => return broken(&rules.header, "the first record is no header".into()),
    };
    if !matches!(header.get("spec"), Some(Light::Str(name)) if *name == spec.name) {
        return broken(
            &rules.header,
            format!("the header's spec is not {}", spec.name),
        );
    }
    match header.get("version") {
        None => broken(&rules.version, "the header has no version".into()),
        Some(Light::Number(version)) if *version == spec.version => None,
        Some(Light::Number(version)) => broken(
            &rules.version,
            format!("no reader for version {}", number(*version)),
        ),
        Some(other) => broken(
            &rules.version,
            format!(
                "the header's version is {}, not a number",
                other.type_name()
            ),
        ),
    }
}

impl<'de> Visitor<'de> for &mut Reader<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let mut members = Members::default();
        let Some(first) = members.read_next(&mut seq)? else {
            self.header = header_break(self.spec, None);
            return Ok(());
        };
        self.header = header_break(self.spec, first);
        let mut read = match self.header {
            Some(_) => Ok(()),
            None => self.record(first, 0),
        };
        let mut at = 1;
        while self.header.is_none() && read.is_ok() {
            let Some(record) = members.read_next(&mut seq)? else {
                return Ok(());
            };
            read = self.record(record, at);
            at += 1;
        }
        if let Err(fail) = read {
            self.failed = Some(fail);
        }
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        self.not_array();
        Ok(())
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        self.not_array();
        Ok(())
    }

    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        self.not_array();
        Ok(())
    }

    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        self.not_array();
        Ok(())
    }

    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        self.not_array();
        Ok(())
    }

    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        self.not_array();
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        self.not_array();
        Ok(())
    }
}
