use std::ops::Range;

use crate::facts::{Document, Graph, PredicateId, Relation};

/// A relation's facts as the engine reads them: the one place that reaches the document's
/// columns, so their layout can change here alone.
#[derive(Clone, Copy)]
pub struct Facts<'d> {
    relation: Relation<'d>,
}

/// One column of a relation, its rows ascending by the relation's tuples.
#[derive(Clone, Copy)]
pub struct Column<'d> {
    terms: &'d [u32],
}

impl<'d> Facts<'d> {
    pub fn define(document: &'d Document, predicate: PredicateId) -> Facts<'d> {
        Facts {
            relation: document.define(predicate),
        }
    }

    pub fn stated(graph: &'d Graph, predicate: PredicateId) -> Option<Facts<'d>> {
        graph.relation(predicate).map(|relation| Facts { relation })
    }

    pub fn len(&self) -> usize {
        self.relation.len()
    }

    pub fn column(&self, at: usize) -> Column<'d> {
        Column {
            terms: match self.relation.is_empty() {
                true => &[],
                false => self.relation.column(at),
            },
        }
    }

    /// Per term of the first column, the rows that start with it.
    pub fn runs(&self) -> impl Iterator<Item = (u32, Range<usize>)> + 'd {
        let terms = self.column(0).terms;
        let mut at = 0;
        std::iter::from_fn(move || {
            let &term = terms.get(at)?;
            let end = at + terms[at..].partition_point(|&next| next == term);
            let run = (term, at..end);
            at = end;
            Some(run)
        })
    }
}

impl<'d> Column<'d> {
    #[inline]
    pub fn get(&self, row: usize) -> u32 {
        self.terms[row]
    }

    pub fn iter(&self) -> impl Iterator<Item = u32> + 'd {
        self.terms.iter().copied()
    }

    pub fn rows(&self, rows: Range<usize>) -> impl Iterator<Item = u32> + 'd {
        self.terms[rows].iter().copied()
    }

    /// The rows holding `term`, of a column sorted ascending.
    pub fn equal(&self, term: u32) -> Range<usize> {
        let low = self.terms.partition_point(|&at| at < term);
        low..low + self.terms[low..].partition_point(|&at| at == term)
    }

    /// The rows' node or source numbers, which are below 2^31, as the walk model lists them.
    pub fn nodes(&self, rows: Range<usize>) -> &'d [i32] {
        let list = &self.terms[rows];
        // SAFETY: u32 and i32 share size and alignment, and every bit pattern is valid in both.
        unsafe { std::slice::from_raw_parts(list.as_ptr().cast::<i32>(), list.len()) }
    }
}
