use crate::facts::model::{Document, Predicate, PredicateId, Sort};
use crate::work::{Done, Work};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BWord(u32);

/// A dependency or group before §5 settles its identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BNode {
    Dependency(u32),
    Group(u32),
}

pub enum Term<'a> {
    Word(BWord),
    Node(BNode),
    Workspace(u32),
    Value(&'a serde_json::Value),
}

pub struct Builder {
    predicates: Vec<Predicate>,
    words: Vec<Box<str>>,
    dependencies: u32,
    groups: u32,
    graphs: Vec<Staged>,
}

struct Staged {
    workspaces: u32,
}

pub struct GraphBuilder<'b> {
    builder: &'b mut Builder,
    at: u32,
}

impl Builder {
    pub fn new(work: &mut Work) -> Builder {
        todo!()
    }

    /// A named type, for the `{"ref": name}` value types of later declarations.
    pub fn declare_type(&mut self, name: &str, value_type: &serde_json::Value) -> Done<()> {
        todo!()
    }

    pub fn declare(
        &mut self,
        name: &str,
        columns: &[Sort],
        value_type: Option<&serde_json::Value>,
    ) -> Done<PredicateId> {
        todo!()
    }

    /// Indexed by `PredicateId`, as `Document::predicates`.
    pub fn predicates(&self) -> &[Predicate] {
        &self.predicates
    }

    pub fn predicate(&self, name: &str) -> Option<PredicateId> {
        todo!()
    }

    pub fn word(&mut self, text: &str) -> Done<BWord> {
        todo!()
    }

    pub fn dependency(&mut self) -> Done<BNode> {
        todo!()
    }

    pub fn group(&mut self) -> Done<BNode> {
        todo!()
    }

    /// An identifying fact: `dependsOn` facts may form cycles.
    pub fn define(&mut self, predicate: PredicateId, terms: &[Term]) -> Done<()> {
        todo!()
    }

    /// Graphs are numbered in the order they are made.
    pub fn graph(&mut self) -> GraphBuilder<'_> {
        self.graphs.push(Staged { workspaces: 0 });
        let at = self.graphs.len() as u32 - 1;
        GraphBuilder { builder: self, at }
    }

    /// Reopens graph `at`; its workspaces keep their numbers.
    pub fn graph_at(&mut self, at: u32) -> GraphBuilder<'_> {
        assert!((at as usize) < self.graphs.len(), "graph {at} was not made");
        GraphBuilder { builder: self, at }
    }

    pub fn finish(self, work: &mut Work) -> Done<Document> {
        todo!()
    }
}

impl GraphBuilder<'_> {
    pub fn at(&self) -> u32 {
        self.at
    }

    pub fn workspace(&mut self) -> u32 {
        let staged = &mut self.builder.graphs[self.at as usize];
        staged.workspaces += 1;
        staged.workspaces - 1
    }

    /// Checks sorts and value types; a second value is a second fact.
    pub fn state(&mut self, predicate: PredicateId, terms: &[Term]) -> Done<()> {
        todo!()
    }
}
