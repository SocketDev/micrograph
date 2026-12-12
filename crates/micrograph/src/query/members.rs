use std::sync::Arc;

use crate::query::hits::{Hits, Lists};
use crate::query::model::{Identities, Model, components_of};
use crate::query::subjects::{charge_sort, sorted_unique};
use crate::util::bytes::{HeapBytes, flat, table_bytes_for};
use crate::util::interner::Symbol;
use crate::work::{Done, Held, Ticket, Work};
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

    /// The crossings, and the ticket that counts them toward the run.
    pub fn build(model: &Model, work: &mut Work) -> Done<(Crossings, Ticket)> {
        let mut crossing = work.ticket();
        let mut crossings = Vec::new();
        let nodes = model.nodes();
        work.steps(nodes.len())?;
        for at in nodes {
            work.tick()?;
            if model.crossing(at) {
                crossing.room(&mut crossings, 1)?;
                crossings.push(at);
            }
        }
        let (hits, mut held) = model.hits(&crossings, work)?;
        drop((crossings, crossing));
        let hits = IdentityHits::new(hits, &mut held)?;
        let mut by_into: Vec<(i32, Vec<CrossingUse>)> = Vec::new();
        let mut into_at: FxMap<i32, usize> = FxMap::default();
        for (identity, nodes) in hits.iter() {
            for &node in nodes {
                work.tick()?;
                let into = model.subject_of(node);
                let at = match into_at.get(&into) {
                    Some(&at) => at,
                    None => {
                        held.room(&mut into_at, 1)?;
                        held.room(&mut by_into, 1)?;
                        into_at.insert(into, by_into.len());
                        by_into.push((into, Vec::new()));
                        by_into.len() - 1
                    }
                };
                held.room(&mut by_into[at].1, 1)?;
                by_into[at].1.push(CrossingUse { identity, node });
            }
        }
        let crossings = Crossings {
            by_into,
            into_at,
            by_identity: hits,
        };
        Ok((crossings, held))
    }
}

pub fn entered_from(model: &Model, into: i32, source: i32, entry: Entry) -> Vec<i32> {
    let sources = model.enter(into);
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
/// the unresolved nodes its reading reaches, and, crossed under `entry`, the sources its
/// crossings enter.
pub struct Reads {
    pub model: Arc<Model>,
    pub from: i32,
    pub unresolved: Arc<Unresolved>,
    // What the sources' readings reach, and how they share it: none when they reach no
    // unresolved node and cross nowhere.
    pub reaching: Option<(Arc<Identities>, Arc<IdentityHits>)>,
    pub crossings: Option<Arc<Crossings>>,
    pub entry: Option<Entry>,
}

// Sources whose readings read alike (§7): one identity, and under `matching` one name.
type Alike = (i32, Option<Symbol>);

// What reads alike from some sources walk, each with one of its sources, and per one the
// sources its crossings enter, as they are and as what they read alike.
struct Alikes {
    ids: FxMap<Alike, i32>,
    sources: Vec<i32>,
    edges: Lists,
    entered: Vec<i32>,
}

impl Reads {
    fn each_walked(&self, source: i32, visit: &mut impl FnMut(i32) -> Done<()>) -> Done<()> {
        if self.model.is_source(source) {
            return visit(source);
        }
        let walked = self.model.enter(source);
        walked.iter().try_for_each(|&walked| visit(walked))
    }

    fn alike(&self, source: i32) -> Alike {
        let name = match self.entry {
            Some(Entry::Matching) => self.model.name(source),
            _ => None,
        };
        (self.identity(source), name)
    }

    fn identity(&self, source: i32) -> i32 {
        self.reaching
            .as_ref()
            .map_or(-1, |(identities, _)| identities.identity(source))
    }

    fn flagged(&self, source: i32) -> bool {
        self.unresolved.sources.binary_search(&source).is_ok()
    }

    fn entered(
        &self,
        source: i32,
        work: &mut Work,
        visit: &mut impl FnMut(i32) -> Done<()>,
    ) -> Done<()> {
        let (Some(entry), Some(crossings)) = (self.entry, &self.crossings) else {
            return Ok(());
        };
        for &node in crossings.by_identity.get(self.identity(source)) {
            let into = self.model.subject_of(node);
            let entering = self.model.enter(into);
            work.steps(entering.len() + 1)?;
            let _entered = work.take(size_of_val(entering))?;
            for entered in entered_from(&self.model, into, source, entry) {
                visit(entered)?;
            }
        }
        Ok(())
    }

    fn alikes(&self, sources: &[i32], held: &mut Ticket, work: &mut Work) -> Done<Alikes> {
        let mut alikes = Alikes {
            ids: FxMap::default(),
            sources: Vec::new(),
            edges: Lists::default(),
            entered: Vec::new(),
        };
        let add = |alikes: &mut Alikes, source: i32, held: &mut Ticket| -> Done<i32> {
            let alike = self.alike(source);
            if let Some(&id) = alikes.ids.get(&alike) {
                return Ok(id);
            }
            held.room(&mut alikes.ids, 1)?;
            held.room(&mut alikes.sources, 1)?;
            let id = alikes.sources.len() as i32;
            alikes.ids.insert(alike, id);
            alikes.sources.push(source);
            Ok(id)
        };
        for &source in sources {
            work.one()?;
            self.each_walked(source, &mut |walked| {
                add(&mut alikes, walked, held).map(|_| ())
            })?;
        }
        let mut entering = held.split(0)?;
        let mut next = 0;
        while let Some(&source) = alikes.sources.get(next) {
            let mut entered = Vec::new();
            self.entered(source, work, &mut |source| {
                entering.room(&mut entered, 1)?;
                entered.push(source);
                Ok(())
            })?;
            held.room(&mut alikes.edges.targets, entered.len())?;
            held.room(&mut alikes.entered, entered.len())?;
            held.room(&mut alikes.edges.start, 1)?;
            for source in entered {
                let id = add(&mut alikes, source, held)?;
                alikes.edges.targets.push(id);
                alikes.entered.push(source);
            }
            entering.shrink(0);
            alikes.edges.start.push(alikes.edges.targets.len() as i32);
            next += 1;
        }
        Ok(alikes)
    }

    // What one that reads alike reads itself: the unresolved nodes its reading reaches, and
    // the flagged sources its crossings enter.
    fn own(
        &self,
        alikes: &Alikes,
        id: i32,
        found: &mut Vec<i32>,
        held: &mut Ticket,
        work: &mut Work,
    ) -> Done<()> {
        let identity = self.identity(alikes.sources[id as usize]);
        let hits = self
            .reaching
            .as_ref()
            .map_or(&[][..], |(_, hits)| hits.get(identity));
        let at = id as usize;
        let edges = &alikes.edges.start;
        let entered = &alikes.entered[edges[at] as usize..edges[at + 1] as usize];
        work.steps(hits.len() + entered.len() + 1)?;
        held.room(found, hits.len() + entered.len())?;
        found.extend_from_slice(hits);
        found.extend(
            entered
                .iter()
                .copied()
                .filter(|&source| self.flagged(source)),
        );
        Ok(())
    }

    /// What reading the walk from every source in `sources` reads, ascending.
    pub fn caveat(&self, sources: &[i32], work: &mut Work) -> Done<(Vec<i32>, Ticket)> {
        let mut graph = work.ticket();
        let alikes = match self.reaching {
            Some(_) => Some(self.alikes(sources, &mut graph, work)?),
            None => None,
        };
        let mut held = work.ticket();
        let mut found = Vec::new();
        for &source in sources {
            self.each_walked(source, &mut |walked| {
                work.one()?;
                if self.flagged(walked) {
                    held.room(&mut found, 1)?;
                    found.push(walked);
                }
                Ok(())
            })?;
        }
        if let Some(alikes) = &alikes {
            for id in 0..alikes.sources.len() as i32 {
                self.own(alikes, id, &mut found, &mut held, work)?;
            }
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
        if self.reaching.is_none() {
            for &source in sources {
                let mut found = Vec::new();
                let mut finding = work.ticket();
                self.each_walked(source, &mut |walked| {
                    work.one()?;
                    if self.flagged(walked) {
                        finding.room(&mut found, 1)?;
                        found.push(walked);
                    }
                    Ok(())
                })?;
                charge_sort(found.len(), work)?;
                visit(source, sorted_unique(found), work)?;
            }
            return Ok(());
        }
        let mut graph = work.ticket();
        let alikes = self.alikes(sources, &mut graph, work)?;
        let edges = &alikes.edges;
        let components = components_of(alikes.sources.len(), edges, 1, &mut graph, work)?;
        let count = components.members.count();
        let mut reached: Held<Vec<i32>> = Held::with_capacity(count, work)?;
        for component in 0..count as i32 {
            let mut found = Vec::new();
            let mut finding = work.ticket();
            for &member in components.members.of(component) {
                self.own(&alikes, member, &mut found, &mut finding, work)?;
                for &to in edges.of(member) {
                    let below = components.of[to as usize];
                    if below != component {
                        let more = &reached[below as usize];
                        work.steps(more.len() + 1)?;
                        finding.room(&mut found, more.len())?;
                        found.extend_from_slice(more);
                    }
                }
            }
            charge_sort(found.len(), work)?;
            reached.push_held(sorted_unique(found), finding)?;
        }
        for &source in sources {
            let mut found = Vec::new();
            let mut finding = work.ticket();
            self.each_walked(source, &mut |walked| {
                let id = alikes.ids[&self.alike(walked)];
                let more = &reached[components.of[id as usize] as usize];
                work.steps(more.len() + 1)?;
                finding.room(&mut found, more.len() + 1)?;
                found.extend_from_slice(more);
                if self.flagged(walked) {
                    found.push(walked);
                }
                Ok(())
            })?;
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

flat!(CrossingUse);

impl HeapBytes for Crossings {
    fn heap_bytes(&self) -> usize {
        self.by_into.heap_bytes() + self.into_at.heap_bytes() + self.by_identity.heap_bytes()
    }
}

impl HeapBytes for Unresolved {
    fn heap_bytes(&self) -> usize {
        self.nodes.heap_bytes() + self.sources.heap_bytes()
    }
}
