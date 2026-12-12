use rustc_hash::FxHashMap;

use crate::graph::layout::{Layout, Sink, read_layout};
use crate::graph::members::Members;
use crate::graph::records::{Records, Refused};
use crate::spec::{RecordBlock, Spec};
use crate::util::i_json::text_break;
use crate::work::{Done, Fail};

/// A break, at the record of `block` it names by its index there.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub rule: String,
    pub block: Option<String>,
    pub at: Option<usize>,
    pub detail: String,
}

impl Problem {
    pub fn of(rule: &str, detail: impl Into<String>) -> Self {
        Problem {
            rule: rule.to_string(),
            block: None,
            at: None,
            detail: detail.into(),
        }
    }

    pub fn in_block(rule: &str, block: &str, at: usize, detail: impl Into<String>) -> Self {
        Problem {
            rule: rule.to_string(),
            block: Some(block.to_string()),
            at: Some(at),
            detail: detail.into(),
        }
    }
}

/// A break at a node, by its position.
pub struct NodeProblem {
    pub rule: String,
    pub at: usize,
    pub detail: String,
}

impl NodeProblem {
    pub fn at(rule: &str, at: usize, detail: impl Into<String>) -> Self {
        NodeProblem {
            rule: rule.to_string(),
            at,
            detail: detail.into(),
        }
    }

    pub fn placed(self, spec: &Spec, layout: &Layout) -> Problem {
        let (block, at) = layout.place(spec, self.at);
        Problem::in_block(&self.rule, block, at, self.detail)
    }
}

/// A document's node records as validation reads them, and the breaks reading finds.
pub struct Document {
    pub layout: Layout,
    pub records: Records,
    /// Slots records write as an empty list, by record.
    pub empty: Vec<(usize, usize)>,
    pub problems: Vec<NodeProblem>,
    /// Breaks of the chunk and overlay blocks' records, reported after the nodes'.
    pub unscoped: Vec<Problem>,
}

pub enum Read {
    Layout(Problem),
    Records(Box<Document>),
}

/// Reads every record, keeping going past a record its form refuses.
pub fn read_document(spec: &Spec, json: &[u8]) -> Done<Read> {
    let text = text_break(json)?;
    let mut reader = Reader {
        records: Records::default(),
        far: FxHashMap::default(),
        empty: Vec::new(),
        failed: Vec::new(),
        unscoped: Vec::new(),
        record_rule: spec.rules.record.clone(),
    };
    let layout = match read_layout(spec, text, &mut reader)? {
        Ok(layout) => layout,
        Err(broken) => return Ok(Read::Layout(Problem::of(&broken.rule, broken.detail))),
    };
    let Reader {
        mut records,
        far,
        empty,
        failed,
        unscoped,
        ..
    } = reader;
    let unbound = records.bind(spec, &layout, &far);
    let mut problems = Vec::with_capacity(failed.len() + unbound.len());
    let mut unbound = unbound.into_iter().peekable();
    for failure in failed {
        while let Some(target) = unbound.next_if(|target| target.at < failure.at) {
            let detail = target.detail(spec, &records);
            problems.push(NodeProblem::at(&spec.rules.target, target.at, detail));
        }
        problems.push(failure);
    }
    for target in unbound {
        let detail = target.detail(spec, &records);
        problems.push(NodeProblem::at(&spec.rules.target, target.at, detail));
    }
    Ok(Read::Records(Box::new(Document {
        layout,
        records,
        empty,
        problems,
        unscoped,
    })))
}

struct Reader {
    records: Records,
    far: FxHashMap<(usize, usize, usize), f64>,
    empty: Vec<(usize, usize)>,
    failed: Vec<NodeProblem>,
    unscoped: Vec<Problem>,
    record_rule: String,
}

impl Sink for Reader {
    fn node(
        &mut self,
        spec: &Spec,
        kind: usize,
        index: usize,
        record: Option<&Members>,
    ) -> Done<()> {
        let at = self.records.size;
        match self.records.read(spec, record, kind, index, false) {
            Ok(parsed) => {
                for &slot in &parsed.empty {
                    self.empty.push((at, slot));
                }
                self.records.add_read(parsed, &mut self.far);
            }
            Err(Refused {
                fail: Fail::Record { rule, message },
                ..
            }) => {
                self.records.push_none();
                self.failed.push(NodeProblem {
                    rule,
                    at,
                    detail: message,
                });
            }
            Err(Refused { fail, .. }) => return Err(fail),
        }
        Ok(())
    }

    fn unscoped(&mut self, block: &RecordBlock, index: usize, object: bool) {
        if object {
            return;
        }
        let block = &block.name;
        let rule = &self.record_rule;
        self.unscoped.push(Problem::in_block(
            rule,
            block,
            index,
            format!("{rule}: {block} {index} is no JSON object"),
        ));
    }
}
