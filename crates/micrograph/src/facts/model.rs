use std::sync::Arc;

use crate::facts::codec;
use crate::facts::value::Values;
use crate::overlay::types::{ValueType, same_type};
use crate::util::js::compare_code_units;
use crate::work::{Done, Work};

pub type WordId = u32;
/// Dependencies are `0..D`, groups `D..D + G`, in every node, dependency and group column.
pub type NodeId = u32;
pub type WorkspaceId = u32;
pub type ValueId = u32;
pub type PredicateId = u32;
/// A named type a builder declares.
pub type TypeId = u32;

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

impl Sort {
    pub fn same(&self, other: &Sort) -> bool {
        match (self, other) {
            (Sort::Value(x), Sort::Value(y)) => same_type(x, y),
            (Sort::Value(_), _) | (_, Sort::Value(_)) => false,
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

/// Words in code-unit order.
#[derive(Default)]
pub struct Words {
    texts: Vec<Box<str>>,
}

impl Words {
    pub(crate) fn sorted(texts: Vec<Box<str>>) -> Words {
        debug_assert!(
            texts
                .windows(2)
                .all(|pair| compare_code_units(&pair[0], &pair[1]).is_lt())
        );
        Words { texts }
    }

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
        self.texts
            .binary_search_by(|word| compare_code_units(word, text))
            .ok()
            .map(|at| at as WordId)
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.texts.iter().map(|text| &**text)
    }
}

/// A relation's tuples, distinct and sorted, one column per sort.
#[derive(Default)]
pub(crate) struct Stored {
    pub len: usize,
    pub columns: Vec<Vec<u32>>,
}

impl Stored {
    /// Rows of `width` numbers, sorted and made distinct.
    pub fn from_rows(width: usize, mut flat: Vec<u32>) -> Stored {
        if width == 0 {
            return Stored {
                len: usize::from(!flat.is_empty()),
                columns: Vec::new(),
            };
        }
        let count = flat.len() / width;
        let mut order: Vec<usize> = (0..count).collect();
        order
            .sort_unstable_by(|&x, &y| flat[x * width..][..width].cmp(&flat[y * width..][..width]));
        order.dedup_by(|x, y| flat[*x * width..][..width] == flat[*y * width..][..width]);
        let mut columns = vec![Vec::with_capacity(order.len()); width];
        for &row in &order {
            for (column, values) in columns.iter_mut().enumerate() {
                values.push(flat[row * width + column]);
            }
        }
        flat.clear();
        Stored {
            len: order.len(),
            columns,
        }
    }
}

pub struct Graph {
    pub(crate) workspaces: u32,
    /// By predicate.
    pub(crate) relations: Vec<(PredicateId, Stored)>,
}

impl Graph {
    pub fn workspaces(&self) -> u32 {
        self.workspaces
    }

    pub fn relation(&self, predicate: PredicateId) -> Option<Relation<'_>> {
        self.relations
            .binary_search_by_key(&predicate, |(id, _)| *id)
            .ok()
            .map(|at| Relation {
                stored: &self.relations[at].1,
            })
    }

    pub fn relations(&self) -> impl Iterator<Item = (PredicateId, Relation<'_>)> {
        self.relations
            .iter()
            .map(|(predicate, stored)| (*predicate, Relation { stored }))
    }
}

/// A set of facts, sorted by tuple, so grouped by its first column.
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
    pub(crate) words: Words,
    pub(crate) dependencies: u32,
    pub(crate) groups: u32,
    pub(crate) predicates: Vec<Predicate>,
    /// By predicate; empty for a graph's predicates.
    pub(crate) define: Vec<Stored>,
    pub(crate) graphs: Vec<Graph>,
    pub(crate) values: Values,
    pub(crate) skipped: Vec<Skipped>,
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

    /// The first predicate of that name; built-ins come first.
    pub fn predicate(&self, name: &str) -> Option<PredicateId> {
        self.predicates
            .iter()
            .position(|predicate| &*predicate.name == name)
            .map(|at| at as PredicateId)
    }

    /// Empty for a predicate whose place is a graph.
    pub fn define(&self, predicate: PredicateId) -> Relation<'_> {
        Relation {
            stored: &self.define[predicate as usize],
        }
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
