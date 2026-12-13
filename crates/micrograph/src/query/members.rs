use std::sync::Arc;

use crate::query::hits::Hits;
use crate::query::model::{Identities, Model};
use crate::query::subjects::{charge_sort, sorted_unique};
use crate::util::bytes::{HeapBytes, table_bytes_for};
use crate::work::{Done, Ticket, Work};
use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};

/// An identity's hit nodes by identity, in the order the hits list them.
pub struct IdentityHits {
    hits: Hits,
    index: FxMap<i32, usize>,
}

impl IdentityHits {
    /// Indexes `hits`, counting the index on `held`, which counts the hits.
    pub fn new(hits: Hits, held: &mut Ticket) -> Done<IdentityHits> {
        held.add(table_bytes_for::<(i32, usize)>(hits.identities.len()))?;
        let index = hits
            .identities
            .iter()
            .enumerate()
            .map(|(at, &identity)| (identity, at))
            .collect();
        Ok(IdentityHits { hits, index })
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
}

/// The walk nodes and sources whose lists may not be all: those the spec flags,
/// and nodes a host marks. Each may hide paths no answer can hold.
pub struct Unresolved {
    pub nodes: Vec<i32>,
    pub sources: Vec<i32>,
}

impl Unresolved {
    /// The unresolved nodes, and the ticket that counts them toward the run.
    pub fn load(model: &Model, work: &mut Work, marked: &[i32]) -> Done<(Unresolved, Ticket)> {
        let mut held = work.ticket();
        let (flagged, sources) = model.flagged(&mut held, work)?;
        let count = flagged.len() + marked.len();
        work.steps(count + sources.len())?;
        charge_sort(count, work)?;
        held.add(count * size_of::<i32>())?;
        let nodes = sorted_unique(flagged.iter().chain(marked).copied());
        let unresolved = Unresolved { nodes, sources };
        drop(flagged);
        held.shrink(unresolved.heap_bytes());
        Ok((unresolved, held))
    }

    pub fn hits(&self, model: &Model, work: &mut Work) -> Done<(IdentityHits, Ticket)> {
        let (hits, mut held) = model.hits(&self.nodes, work)?;
        let hits = IdentityHits::new(hits, &mut held)?;
        Ok((hits, held))
    }
}

/// What reading a walk from its sources reads (§7), source by source: each source's flag,
/// and the unresolved nodes its reading reaches.
pub struct Reads {
    pub model: Arc<Model>,
    pub unresolved: Arc<Unresolved>,
    // What the sources' readings reach, and how they share it: none when they reach no
    // unresolved node.
    pub reaching: Option<(Arc<Identities>, Arc<IdentityHits>)>,
}

impl Reads {
    fn each_walked(&self, source: i32, visit: &mut impl FnMut(i32) -> Done<()>) -> Done<()> {
        if self.model.is_source(source) {
            return visit(source);
        }
        let walked = self.model.owned(source);
        walked.iter().try_for_each(|&walked| visit(walked))
    }

    fn flagged(&self, source: i32) -> bool {
        self.unresolved.sources.binary_search(&source).is_ok()
    }

    // The unresolved nodes the reading of a source of `from` reaches, once per identity.
    fn reached(
        &self,
        source: i32,
        seen: &mut FxSet<i32>,
        found: &mut Vec<i32>,
        held: &mut Ticket,
        work: &mut Work,
    ) -> Done<()> {
        let Some((identities, hits)) = &self.reaching else {
            return Ok(());
        };
        let identity = identities.identity(source);
        if seen.contains(&identity) {
            return Ok(());
        }
        held.room(seen, 1)?;
        seen.insert(identity);
        let hits = hits.get(identity);
        work.steps(hits.len())?;
        held.room(found, hits.len())?;
        found.extend_from_slice(hits);
        Ok(())
    }

    // What reading the walk from `source` reads, unsorted.
    fn read(
        &self,
        source: i32,
        seen: &mut FxSet<i32>,
        found: &mut Vec<i32>,
        held: &mut Ticket,
        work: &mut Work,
    ) -> Done<()> {
        self.each_walked(source, &mut |walked| {
            work.one()?;
            if self.flagged(walked) {
                held.room(found, 1)?;
                found.push(walked);
            }
            self.reached(walked, seen, found, held, work)
        })
    }

    /// What reading the walk from every source in `sources` reads, ascending.
    pub fn caveat(&self, sources: &[i32], work: &mut Work) -> Done<(Vec<i32>, Ticket)> {
        let mut held = work.ticket();
        let (mut seen, mut found) = (FxSet::default(), Vec::new());
        for &source in sources {
            self.read(source, &mut seen, &mut found, &mut held, work)?;
        }
        charge_sort(found.len(), work)?;
        Ok((sorted_unique(found), held))
    }

    /// Each of `sources` with what reading the walk from it reads, ascending.
    pub fn each(
        &self,
        sources: &[i32],
        work: &mut Work,
        mut visit: impl FnMut(i32, Vec<i32>, &mut Work) -> Done<()>,
    ) -> Done<()> {
        for &source in sources {
            let mut finding = work.ticket();
            let (mut seen, mut found) = (FxSet::default(), Vec::new());
            self.read(source, &mut seen, &mut found, &mut finding, work)?;
            drop(seen);
            charge_sort(found.len(), work)?;
            visit(source, sorted_unique(found), work)?;
        }
        Ok(())
    }
}

impl HeapBytes for IdentityHits {
    fn heap_bytes(&self) -> usize {
        self.hits.heap_bytes() + self.index.heap_bytes()
    }
}

impl HeapBytes for Unresolved {
    fn heap_bytes(&self) -> usize {
        self.nodes.heap_bytes() + self.sources.heap_bytes()
    }
}
