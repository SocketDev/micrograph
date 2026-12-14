use std::sync::Arc;

use crate::facts::codec;
use crate::facts::value::Values;
use crate::overlay::types::ValueType;
use crate::work::{Done, Work};

pub type WordId = u32;
/// Dependencies are `0..D`, groups `D..D + G`.
pub type NodeId = u32;
pub type WorkspaceId = u32;
pub type ValueId = u32;
pub type PredicateId = u32;

#[derive(Clone, Debug)]
pub enum Sort {
    Word,
    Dependency,
    Group,
    /// A dependency or a group.
    Node,
    Workspace,
    Value(Arc<ValueType>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Define,
    Graph,
}

#[derive(Clone, Debug)]
pub struct Predicate {
    pub name: Box<str>,
    pub columns: Box<[Sort]>,
    pub place: Place,
    pub built_in: bool,
}

/// A part of a document a lenient read did not know.
#[derive(Clone, Debug)]
pub struct Skipped {
    pub at: Box<str>,
}

pub struct Words {
    texts: Vec<Box<str>>,
}

impl Words {
    pub fn len(&self) -> usize {
        self.texts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.texts.is_empty()
    }

    pub fn get(&self, word: WordId) -> &str {
        &self.texts[word as usize]
    }

    pub fn find(&self, text: &str) -> Option<WordId> {
        todo!()
    }
}

struct Stored {
    len: usize,
    columns: Vec<Vec<u32>>,
}

pub struct Graph {
    workspaces: u32,
    relations: Vec<(PredicateId, Stored)>,
}

impl Graph {
    pub fn workspaces(&self) -> u32 {
        self.workspaces
    }

    pub fn relation(&self, predicate: PredicateId) -> Option<Relation<'_>> {
        todo!()
    }

    pub fn relations(&self) -> impl Iterator<Item = (PredicateId, Relation<'_>)> {
        self.relations
            .iter()
            .map(|(predicate, stored)| (*predicate, Relation { stored }))
    }
}

/// A set of facts, sorted by tuple.
#[derive(Clone, Copy)]
pub struct Relation<'d> {
    stored: &'d Stored,
}

impl<'d> Relation<'d> {
    pub fn len(&self) -> usize {
        self.stored.len
    }

    pub fn is_empty(&self) -> bool {
        self.stored.len == 0
    }

    pub fn column(&self, at: usize) -> &'d [u32] {
        &self.stored.columns[at]
    }

    pub fn tuple(&self, at: usize) -> impl Iterator<Item = u32> + 'd {
        let columns = &self.stored.columns;
        columns.iter().map(move |column| column[at])
    }
}

pub struct Document {
    words: Words,
    dependencies: u32,
    groups: u32,
    predicates: Vec<Predicate>,
    define: Vec<Stored>,
    graphs: Vec<Graph>,
    values: Values,
    skipped: Vec<Skipped>,
}

impl Document {
    pub fn read(bytes: &[u8], work: &mut Work) -> Done<Document> {
        codec::read(bytes, work)
    }

    pub fn write(&self, out: &mut impl std::io::Write, work: &mut Work) -> Done<()> {
        codec::write(self, out, work)
    }

    pub fn words(&self) -> &Words {
        &self.words
    }

    pub fn dependencies(&self) -> u32 {
        self.dependencies
    }

    pub fn groups(&self) -> u32 {
        self.groups
    }

    pub fn predicates(&self) -> &[Predicate] {
        &self.predicates
    }

    pub fn predicate(&self, name: &str) -> Option<PredicateId> {
        todo!()
    }

    /// Empty for a predicate whose place is a graph.
    pub fn define(&self, predicate: PredicateId) -> Relation<'_> {
        todo!()
    }

    pub fn graphs(&self) -> &[Graph] {
        &self.graphs
    }

    pub fn values(&self) -> &Values {
        &self.values
    }

    pub fn skipped(&self) -> &[Skipped] {
        &self.skipped
    }
}
