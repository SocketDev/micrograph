use std::cell::Cell;
use std::io::{self, BufReader};
use std::rc::Rc;

use crate::graph::unknown::UnknownParts;
use crate::macrograph::read::{Encoding, Importer, Reading, Refused};
use crate::overlay::trees::TreeMeter;
use crate::overlay::write::held::Held;
use crate::store::Store;
use crate::util::i_json::{Breaks, Utf8, text_refused};
use crate::work::Fail;

/// A macrograph read into a store and its values: the micrograph they write,
/// and the parts its reader skipped.
pub struct Imported {
    pub document: String,
    pub skipped: UnknownParts,
}

/// A document's text: a micrograph, kept whole if asked, or a macrograph read.
pub enum DocumentText {
    Micrograph(Option<Vec<u8>>),
    Macrograph(Imported),
}

/// Reads the text `input` gives, refusing what I-JSON or JSON refuses unless it
/// is a micrograph (§3), and what is neither encoding. Holds a piece of the text
/// at a time and, if `keep`, all of it until its object names an encoding.
/// A macrograph it reads into the empty `store` and `held` as it goes,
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
        return Ok(DocumentText::Micrograph(kept.map(|kept| kept.concat())));
    }
    drop(kept);
    breaks.finish().map_err(text_refused)?;
    let read = read.map_err(|problem| {
        if problem.is_data() {
            Fail::Error(format!("The macrograph cannot be read: {problem}"))
        } else {
            text_refused(format!("is no JSON: {problem}"))
        }
    })?;
    if !matches!(&read.encoding, Encoding::Named(name) if read.object && name == "macrograph") {
        return Err(Refused::Macrograph {
            rule: "encoding",
            message: "The text is neither a micrograph nor a macrograph".into(),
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
        let given = read.digest.expect("a macrograph read whole has a digest");
        let (mut written, reads) =
            held.macrograph(store, TreeMeter::new(tree_limit), None, Some(read.order))?;
        *tree_reads = reads;
        if written.digest(held, None)? != given {
            return Err(Refused::Macrograph {
                rule: "notCanonical",
                message: "The macrograph is not the one its graph writes".into(),
            });
        }
    }
    let document = held.document(store)?;
    Ok(DocumentText::Macrograph(Imported {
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
    use crate::macrograph::read::{Reading, Refused};
    use crate::overlay::error::Refusal;
    use crate::overlay::registry::Registry;
    use crate::overlay::write::held::Held;
    use crate::spec::Spec;
    use crate::store::Store;
    use crate::work::Fail;

    fn document(text: &str, keep: bool) -> Reading<DocumentText> {
        let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/");
        let spec =
            std::fs::read_to_string(format!("{corpus}specs/micro-sbom.json")).expect("a spec");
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
        for (text, micrograph) in [
            (r#"{"spec":"micro-sbom","version":1}"#, true),
            ("{}", true),
            (r#"{"a":[{"encoding":1}],"encoding":"macrograph"}"#, false),
        ] {
            match document(text, true) {
                Ok(DocumentText::Micrograph(kept)) => {
                    assert!(micrograph, "{text}");
                    assert_eq!(kept.as_deref(), Some(text.as_bytes()));
                }
                Ok(DocumentText::Macrograph(_)) => assert!(!micrograph, "{text}"),
                Err(Refused::Read(Refusal::Fail(Fail::Record { .. }))) => {
                    assert!(!micrograph, "{text}")
                }
                Err(_) => panic!("{text}"),
            }
        }
        for text in [
            r#"{"encoding":"micrograph"}"#,
            r#"{"encoding":null}"#,
            r#"{"encoding":["macrograph"]}"#,
            r#"[{"encoding":"macrograph"}]"#,
            r#""macrograph""#,
            "null",
        ] {
            assert!(
                matches!(
                    document(text, false),
                    Err(Refused::Macrograph {
                        rule: "encoding",
                        ..
                    })
                ),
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
