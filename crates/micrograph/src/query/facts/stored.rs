use std::ops::Range;

use crate::facts::{Document, Graph, PredicateId, Relation, Tuples};

/// A relation's facts as the engine reads them: the one place that reaches the document's
/// columns, so their layout can change here alone.
#[derive(Clone, Copy)]
pub struct Facts<'d> {
    relation: Relation<'d>,
}

/// One column of the facts no cover stands for, its rows ascending by their tuples.
#[derive(Clone, Copy)]
pub struct Column<'d> {
    terms: crate::facts::Column<'d>,
}

impl<'d> Facts<'d> {
    pub fn define(document: &'d Document, predicate: PredicateId) -> Facts<'d> {
        Facts {
            relation: document.define(predicate),
        }
    }

    pub fn stated(graph: Graph<'d>, predicate: PredicateId) -> Option<Facts<'d>> {
        graph.relation(predicate).map(|relation| Facts { relation })
    }

    /// Every fact, a covered one once per term its cover stands for.
    pub fn len(&self) -> usize {
        self.relation.len()
    }

    fn tuples(&self) -> Tuples<'d> {
        self.relation.stated()
    }

    /// A column of the facts stated as they are: all of them where nothing is covered, as in
    /// `define` and the core's graph predicates.
    pub fn column(&self, at: usize) -> Column<'d> {
        Column {
            terms: self.tuples().column(at),
        }
    }

    pub fn rows(&self) -> usize {
        self.tuples().len()
    }
}

/// Calls `fact` with each fact of each relation, a covered one once per term it stands for.
pub fn each_fact<'d>(
    document: &'d Document,
    relations: &[(usize, Facts<'d>)],
    mut fact: impl FnMut(usize, &[u32]),
) {
    let mut expander = document.expander();
    for &(graph, facts) in relations {
        expander.each_fact(facts.relation, |tuple| fact(graph, tuple));
    }
}

impl<'d> Column<'d> {
    pub fn len(&self) -> usize {
        self.terms.len()
    }

    #[inline]
    pub fn get(&self, row: usize) -> u32 {
        self.terms.get(row)
    }

    pub fn iter(&self) -> impl Iterator<Item = u32> + 'd {
        self.terms.iter()
    }

    /// The first row from `from` where `before` fails, `before` holding and then failing.
    pub fn seek(&self, from: usize, before: impl Fn(u32) -> bool) -> usize {
        self.terms.partition_point(from..self.len(), before)
    }

    /// The rows holding `term`, of a column sorted ascending.
    pub fn equal(&self, term: u32) -> Range<usize> {
        let low = self.seek(0, |at| at < term);
        low..self.seek(low, |at| at <= term)
    }

    pub fn rows(&self, rows: Range<usize>) -> impl Iterator<Item = u32> + 'd {
        let terms = self.terms;
        rows.map(move |row| terms.get(row))
    }
}
