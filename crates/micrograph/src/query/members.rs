use crate::query::hits::Hits;
use crate::query::model::Model;
use crate::query::subjects::{charge_sort, sorted_unique};
use crate::util::bytes::{HeapBytes, flat};
use crate::work::{Done, Work};
use rustc_hash::FxHashMap as FxMap;

/// Which walk sources a crossing continues from: every one its `into`
/// lists, or only those whose `match` field equals the crossing source's.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Entry {
    All,
    Matching,
}

/// An identity's hit nodes by identity, in the order the hits list them.
pub struct IdentityHits {
    hits: Hits,
    index: FxMap<i32, usize>,
}

impl IdentityHits {
    pub fn new(hits: Hits) -> IdentityHits {
        let index = hits
            .identities
            .iter()
            .enumerate()
            .map(|(at, &identity)| (identity, at))
            .collect();
        IdentityHits { hits, index }
    }

    fn nodes_at(&self, at: usize) -> &[i32] {
        let start = self.hits.start[at] as usize;
        let end = self.hits.start[at + 1] as usize;
        &self.hits.targets[start..end]
    }

    pub fn get(&self, identity: i32) -> &[i32] {
        self.index
            .get(&identity)
            .map_or(&[], |&at| self.nodes_at(at))
    }

    pub fn iter(&self) -> impl Iterator<Item = (i32, &[i32])> {
        self.hits
            .identities
            .iter()
            .enumerate()
            .map(|(at, &identity)| (identity, self.nodes_at(at)))
    }
}

#[derive(Clone, Copy)]
pub struct CrossingUse {
    pub identity: i32,
    pub node: i32,
}

/// Each walk identity's crossings, and where each `into` is crossed into.
pub struct Crossings {
    by_into: Vec<(i32, Vec<CrossingUse>)>,
    into_at: FxMap<i32, usize>,
    pub by_identity: IdentityHits,
}

impl Crossings {
    pub fn by_into(&self, into: i32) -> &[CrossingUse] {
        self.into_at
            .get(&into)
            .map_or(&[], |&at| self.by_into[at].1.as_slice())
    }

    pub fn build(model: &Model, work: &mut Work) -> Done<Crossings> {
        let crossings: Vec<i32> = (0..model.size)
            .filter(|&at| model.crossing[at] != 0)
            .map(|at| at as i32)
            .collect();
        let hits = IdentityHits::new(model.hits(&crossings, work)?);
        let mut by_into: Vec<(i32, Vec<CrossingUse>)> = Vec::new();
        let mut into_at: FxMap<i32, usize> = FxMap::default();
        for (identity, nodes) in hits.iter() {
            for &node in nodes {
                let into = subject_of(model, node);
                let at = *into_at.entry(into).or_insert_with(|| {
                    by_into.push((into, Vec::new()));
                    by_into.len() - 1
                });
                by_into[at].1.push(CrossingUse { identity, node });
            }
        }
        Ok(Crossings {
            by_into,
            into_at,
            by_identity: hits,
        })
    }
}

fn subject_of(model: &Model, node: i32) -> i32 {
    usize::try_from(node)
        .ok()
        .and_then(|at| model.subject_of.get(at))
        .copied()
        .unwrap_or(-1)
}

pub fn enter_of(model: &Model, into: i32) -> &[i32] {
    model.enter.as_ref().map_or(&[], |enter| enter.of(into))
}

pub fn entered_from(model: &Model, into: i32, source: i32, entry: Entry) -> Vec<i32> {
    let sources = enter_of(model, into);
    if entry == Entry::All {
        return sources.to_vec();
    }
    let name = model.name(source);
    sources
        .iter()
        .copied()
        .filter(|&other| model.name(other) == name)
        .collect()
}

/// The walk nodes and sources whose lists may not be all: those the spec flags,
/// and nodes a host marks. Each may hide paths no answer can hold.
pub struct Unresolved {
    pub nodes: Vec<i32>,
    pub sources: Vec<i32>,
    pub hits: IdentityHits,
}

impl Unresolved {
    pub fn load(model: &Model, work: &mut Work, marked: &[i32]) -> Done<Unresolved> {
        let count = model.unresolved_nodes.len() + marked.len();
        work.steps(count + model.unresolved_sources.len())?;
        charge_sort(count, work)?;
        let nodes = sorted_unique(model.unresolved_nodes.iter().chain(marked).copied());
        let hits = IdentityHits::new(model.hits(&nodes, work)?);
        Ok(Unresolved {
            nodes,
            sources: model.unresolved_sources.clone(),
            hits,
        })
    }
}

impl HeapBytes for IdentityHits {
    fn heap_bytes(&self) -> usize {
        self.hits.heap_bytes() + self.index.heap_bytes()
    }
}

flat!(CrossingUse);

impl HeapBytes for Crossings {
    fn heap_bytes(&self) -> usize {
        self.by_into.heap_bytes() + self.into_at.heap_bytes() + self.by_identity.heap_bytes()
    }
}

impl HeapBytes for Unresolved {
    fn heap_bytes(&self) -> usize {
        self.nodes.heap_bytes() + self.sources.heap_bytes() + self.hits.heap_bytes()
    }
}
