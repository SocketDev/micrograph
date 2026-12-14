use crate::facts::{Document, Graph, PredicateId, Relation, Tuples};
use crate::work::{Done, Ticket};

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

/// Calls `fact` with each fact of each relation, a covered one once per term it stands for,
/// until `fact` fails; what expanding holds counted by `held`.
pub fn each_fact<'d>(
    document: &'d Document,
    relations: &[(usize, Facts<'d>)],
    held: &mut Ticket,
    mut fact: impl FnMut(usize, &[u32]) -> Done<()>,
) -> Done<()> {
    let mut expander = document.expander();
    for &(graph, facts) in relations {
        expander.try_each_fact(facts.relation, |tuple| fact(graph, tuple), held)?;
    }
    Ok(())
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
}
