use serde_json::Value as Json;

use crate::facts::{
    BNode, BWord, Builder, Predicate, PredicateId, Sort, Term, TypeId, ValueId, Values,
};
use crate::work::Done;

#[derive(Clone, Copy)]
pub enum Of<'a, W> {
    Word(W),
    Node(BNode),
    Workspace(u32),
    Value(&'a Json),
    Natural(u128),
    Held(&'a Values, ValueId),
}

/// What the bridge writes facts into: `facts::Builder`, graphs by number.
pub trait Sink {
    type Word: Copy;

    fn predicates(&self) -> &[Predicate];
    fn predicate(&self, name: &str) -> Option<PredicateId>;
    fn declare_type(&mut self, name: &str, value_type: &Json, uses: &[TypeId]) -> Done<TypeId>;
    fn declare(
        &mut self,
        name: &str,
        columns: &[Sort],
        value_type: &Json,
        uses: &[TypeId],
    ) -> Done<PredicateId>;
    fn word(&mut self, text: &str) -> Done<Self::Word>;
    fn dependency(&mut self) -> Done<BNode>;
    fn group(&mut self) -> Done<BNode>;
    fn define(&mut self, predicate: PredicateId, terms: &[Of<'_, Self::Word>]) -> Done<()>;
    fn graph(&mut self) -> u32;
    fn workspace(&mut self, graph: u32) -> u32;
    fn state(
        &mut self,
        graph: u32,
        predicate: PredicateId,
        terms: &[Of<'_, Self::Word>],
    ) -> Done<()>;
}

fn term<'a>(of: &Of<'a, BWord>) -> Term<'a> {
    match *of {
        Of::Word(word) => Term::Word(word),
        Of::Node(node) => Term::Node(node),
        Of::Workspace(workspace) => Term::Workspace(workspace),
        Of::Value(value) => Term::Value(value),
        Of::Natural(natural) => Term::Natural(natural),
        Of::Held(values, value) => Term::Held(values, value),
    }
}

fn with_terms<T>(of: &[Of<'_, BWord>], then: impl FnOnce(&[Term<'_>]) -> T) -> T {
    match of {
        [a] => then(&[term(a)]),
        [a, b] => then(&[term(a), term(b)]),
        [a, b, c] => then(&[term(a), term(b), term(c)]),
        [a, b, c, d] => then(&[term(a), term(b), term(c), term(d)]),
        [a, b, c, d, e] => then(&[term(a), term(b), term(c), term(d), term(e)]),
        _ => then(&of.iter().map(term).collect::<Vec<_>>()),
    }
}

impl Sink for Builder {
    type Word = BWord;

    fn predicates(&self) -> &[Predicate] {
        Builder::predicates(self)
    }

    fn predicate(&self, name: &str) -> Option<PredicateId> {
        Builder::predicate(self, name)
    }

    fn declare_type(&mut self, name: &str, value_type: &Json, uses: &[TypeId]) -> Done<TypeId> {
        Builder::declare_type(self, name, value_type, uses)
    }

    fn declare(
        &mut self,
        name: &str,
        columns: &[Sort],
        value_type: &Json,
        uses: &[TypeId],
    ) -> Done<PredicateId> {
        Builder::declare(self, name, columns, Some(value_type), uses)
    }

    fn word(&mut self, text: &str) -> Done<BWord> {
        Builder::word(self, text)
    }

    fn dependency(&mut self) -> Done<BNode> {
        Builder::dependency(self)
    }

    fn group(&mut self) -> Done<BNode> {
        Builder::group(self)
    }

    fn define(&mut self, predicate: PredicateId, of: &[Of<'_, BWord>]) -> Done<()> {
        with_terms(of, |terms| Builder::define(self, predicate, terms))
    }

    fn graph(&mut self) -> u32 {
        Builder::graph(self).at()
    }

    fn workspace(&mut self, graph: u32) -> u32 {
        self.graph_at(graph).workspace()
    }

    fn state(&mut self, graph: u32, predicate: PredicateId, of: &[Of<'_, BWord>]) -> Done<()> {
        with_terms(of, |terms| self.graph_at(graph).state(predicate, terms))
    }
}
