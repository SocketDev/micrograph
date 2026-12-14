use std::cell::Cell;
use std::io::{self, BufReader};
use std::rc::Rc;

use crate::graph::unknown::UnknownParts;
use crate::overlay::trees::TreeMeter;
use crate::overlay::write::held::Held;
use crate::readable::read::{Encoding, Importer, Reading, Refused};
use crate::store::Store;
use crate::util::i_json::{Breaks, Utf8, text_refused};
use crate::work::Fail;

/// A readable form read into a store and its values: the text they write,
/// and the parts its reader skipped.
pub struct Imported {
    pub document: String,
    pub skipped: UnknownParts,
}

/// A document's text: the text itself, kept whole if asked, or a readable form read.
pub enum DocumentText {
    Text(Option<Vec<u8>>),
    Readable(Imported),
}

/// Reads the text `input` gives, refusing what I-JSON or JSON refuses unless it
/// is the text (§3), and what is neither encoding. Holds a piece of the text
/// at a time and, if `keep`, all of it until its object names an encoding.
/// A readable form it reads into the empty `store` and `held` as it goes,
/// refusing a part it does not know unless `drop_unknown` (E8), and one other
/// than its graph and values write (§3a), found with at most `tree_limit`
/// dependency reads, which it counts in `tree_reads` whether or not it refuses.
pub fn read_document(
    input: impl io::Read,
    keep: bool,
    store: &mut Store,
    held: &mut Held,
    drop_unknown: bool,
    tree_limit: f64,
    tree_reads: &mut f64,
) -> Reading<DocumentText> {
    let encoding = Rc::new(Cell::new(false));
    let mut scanned = Scanned {
        input,
        utf8: Utf8::default(),
        breaks: Breaks::default(),
        kept: keep.then(Vec::new),
        encoding: encoding.clone(),
    };
    let importer = Importer::new(store, held, encoding)?;
    let read = {
        let mut deserializer =
            serde_json::Deserializer::from_reader(BufReader::with_capacity(1 << 16, &mut scanned));
        importer
            .read(&mut deserializer)
            .and_then(|read| deserializer.end().map(|()| read))
    };
    io::copy(&mut scanned, &mut io::sink())
        .map_err(|problem| Fail::Error(format!("The text cannot be read: {problem}")))?;
    let Scanned {
        utf8, breaks, kept, ..
    } = scanned;
    if !utf8.finish() {
        return Err(text_refused("is not UTF-8").into());
    }
    if let Ok(read) = &read
        && read.object
        && read.encoding == Encoding::Missing
    {
        return Ok(DocumentText::Text(kept.map(|kept| kept.concat())));
    }
    drop(kept);
    breaks.finish().map_err(text_refused)?;
    let read = read.map_err(|problem| {
        if problem.is_data() {
            Fail::Error(format!("The readable form cannot be read: {problem}"))
        } else {
            text_refused(format!("is no JSON: {problem}"))
        }
    })?;
    if !matches!(&read.encoding, Encoding::Named(name) if read.object && name == "readable") {
        return Err(Refused::Readable {
            rule: "encoding",
            message: "The text is neither a document nor a readable form".into(),
        });
    }
    if let Some(fault) = read.fault {
        return Err(fault);
    }
    let unknown = &store.spec().rules.unknown;
    if !drop_unknown && let Some(refused) = read.skipped.refusal(unknown) {
        return Err(refused.into());
    }
    if !read.merged {
        let given = read
            .digest
            .expect("a readable form read whole has a digest");
        let (mut written, reads) =
            held.readable(store, TreeMeter::new(tree_limit), None, Some(read.order))?;
        *tree_reads = reads;
        if written.digest(held, None)? != given {
            return Err(Refused::Readable {
                rule: "notCanonical",
                message: "The readable form is not the one its graph writes".into(),
            });
        }
    }
    let document = held.document(store)?;
    Ok(DocumentText::Readable(Imported {
        document,
        skipped: read.skipped,
    }))
}

// The text as it is read, checked as it passes, and kept until it names an encoding.
struct Scanned<R> {
    input: R,
    utf8: Utf8,
    breaks: Breaks,
    kept: Option<Vec<Vec<u8>>>,
    encoding: Rc<Cell<bool>>,
}

impl<R: io::Read> io::Read for Scanned<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let read = self.input.read(into)?;
        let piece = &into[..read];
        self.utf8.feed(piece);
        self.breaks.feed(piece);
        if self.encoding.get() {
            self.kept = None;
        } else if let Some(kept) = &mut self.kept {
            kept.push(piece.to_vec());
        }
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{DocumentText, read_document};
    use crate::overlay::error::Refusal;
    use crate::overlay::registry::Registry;
    use crate::overlay::write::held::Held;
    use crate::readable::read::{Reading, Refused};
    use crate::spec::Spec;
    use crate::store::Store;
    use crate::work::Fail;

    fn document(text: &str, keep: bool) -> Reading<DocumentText> {
        let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/");
        let spec =
            std::fs::read_to_string(format!("{corpus}specs/facts-sbom.json")).expect("a spec");
        let mut store = Store::new(Arc::new(Spec::compile(&spec).expect("a spec")));
        let mut held = Held::new(&Registry::default(), Registry::default()).expect("held");
        read_document(
            text.as_bytes(),
            keep,
            &mut store,
            &mut held,
            false,
            f64::INFINITY,
            &mut 0.0,
        )
    }

    #[test]
    fn tells_the_encodings_apart() {
        for (text, is_text) in [
            (r#"{"spec":"facts-sbom","version":1}"#, true),
            ("{}", true),
            (r#"{"a":[{"encoding":1}],"encoding":"readable"}"#, false),
        ] {
            match document(text, true) {
                Ok(DocumentText::Text(kept)) => {
                    assert!(is_text, "{text}");
                    assert_eq!(kept.as_deref(), Some(text.as_bytes()));
                }
                Ok(DocumentText::Readable(_)) => assert!(!is_text, "{text}"),
                Err(Refused::Read(Refusal::Fail(Fail::Record { .. }))) => {
                    assert!(!is_text, "{text}")
                }
                Err(_) => panic!("{text}"),
            }
        }
        for text in [
            r#"{"encoding":"text"}"#,
            r#"{"encoding":null}"#,
            r#"{"encoding":["readable"]}"#,
            r#"[{"encoding":"readable"}]"#,
            r#""readable""#,
            "null",
        ] {
            assert!(
                matches!(
                    document(text, false),
                    Err(Refused::Readable {
                        rule: "encoding",
                        ..
                    })
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn refuses_no_json_and_readable_forms_no_i_json() {
        for text in [
            "",
            "{",
            "{} {}",
            r#"{"encoding":"readable","encoding":"readable"}"#,
            r#"{"encoding":"readable","encoding":1}"#,
            r#"{"encoding":1,"encoding":"readable"}"#,
            &format!(
                r#"{{"encoding":"readable","a":{}{}}}"#,
                "[".repeat(64),
                "]".repeat(64)
            ),
            "{\"encoding\":\"readable\",\"a\":\"\\ud800\"}",
        ] {
            assert!(
                matches!(
                    document(text, false),
                    Err(Refused::Read(Refusal::Fail(Fail::Text(message))))
                        if message.starts_with("Document text: ")
                ),
                "{text}"
            );
        }
    }
}
