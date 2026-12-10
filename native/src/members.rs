#![allow(dead_code)]

use std::rc::Rc;

use num_bigint::BigUint;

use crate::counts::{Count, affords};
use crate::hits::{Hits, Lists};
use crate::js::number;
use crate::model::{Model, for_each_strongly_connected};
use crate::paths::{
    Condensed, Cone, Subgraph, condense, listing_bound, paths_with, sized, unrewritten_cone,
    walk_cone,
};
use crate::spec::Walk;
use crate::work::{Done, Fail, Work, error};
use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};

/// Which walk sources a crossing continues from: every one its `into`
/// lists, or only those whose `match` field equals the crossing source's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Entry {
    All,
    Matching,
}

impl Entry {
    pub fn named(name: &str) -> Option<Entry> {
        match name {
            "all" => Some(Entry::All),
            "matching" => Some(Entry::Matching),
            _ => None,
        }
    }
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

    pub fn has(&self, identity: i32) -> bool {
        self.index.contains_key(&identity)
    }

    pub fn identities(&self) -> &[i32] {
        &self.hits.identities
    }

    pub fn iter(&self) -> impl Iterator<Item = (i32, &[i32])> {
        self.hits
            .identities
            .iter()
            .enumerate()
            .map(|(at, &identity)| (identity, self.nodes_at(at)))
    }

    pub fn len(&self) -> usize {
        self.hits.identities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.hits.identities.is_empty()
    }
}

/// A crossing node one walk identity reaches.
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
    pub fn held(&self) -> f64 {
        let mut held = 0;
        for (_, uses) in &self.by_into {
            held += 2 * uses.len() + 1;
        }
        for (_, nodes) in self.by_identity.iter() {
            held += nodes.len() + 1;
        }
        held as f64
    }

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

fn enter_of(model: &Model, into: i32) -> &[i32] {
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

/// The walk sources that reach a target, through their own walk or through
/// crossings into sources that do: a fixpoint over the crossings, so
/// answers compose across them.
fn leading_sources(
    model: &Model,
    crossings: &Crossings,
    targets: &[i32],
    work: &mut Work,
    entry: Entry,
) -> Done<FxSet<i32>> {
    let mut leading: FxSet<i32> = FxSet::default();
    let mut pending = Vec::new();
    let hits = model.hits(targets, work)?;
    for &identity in &hits.identities {
        for &source in model.sources_of(identity) {
            if leading.insert(source) {
                pending.push(source);
            }
        }
    }
    while let Some(source) = pending.pop() {
        let owners = model
            .owners
            .as_ref()
            .map_or(&[][..], |owners| owners.of(source));
        for &into in owners {
            for used in crossings.by_into(into) {
                work.one()?;
                for &reader in model.sources_of(used.identity) {
                    if !leading.contains(&reader)
                        && entered_from(model, subject_of(model, used.node), reader, entry)
                            .contains(&source)
                    {
                        leading.insert(reader);
                        pending.push(reader);
                    }
                }
            }
        }
    }
    Ok(leading)
}

/// Whether an `into` reaches the targets, and the unresolved nodes its
/// walks pass.
pub struct IntoAnswer {
    pub into: i32,
    pub reaches: bool,
    pub unresolved: Vec<i32>,
}

/// The walk nodes whose steps are not known: those the spec flags, and any
/// a host marks. Each may hide paths no answer can hold.
pub struct Unresolved {
    pub nodes: Vec<i32>,
    pub hits: IdentityHits,
}

impl Unresolved {
    pub fn held(&self) -> f64 {
        let mut held = self.nodes.len();
        for (_, hit) in self.hits.iter() {
            held += hit.len() + 1;
        }
        held as f64
    }

    pub fn load(model: &Model, work: &mut Work, marked: &[i32]) -> Done<Unresolved> {
        let mut nodes: Vec<i32> = (0..model.size)
            .filter(|&at| model.unresolved[at] != 0)
            .map(|at| at as i32)
            .collect();
        nodes.extend_from_slice(marked);
        nodes.sort_unstable();
        nodes.dedup();
        let hits = IdentityHits::new(model.hits(&nodes, work)?);
        Ok(Unresolved { nodes, hits })
    }
}

fn crosses_nothing<T>(walk: &Walk) -> Done<T> {
    error(format!("Walk {} crosses into nothing", walk.name))
}

/// Per `into` of the walk's crossing, a yes or no, with the unresolved nodes
/// its walks pass through crossings as entered.
pub fn into_answers(
    model: &Model,
    walk: &Walk,
    crossings: &Crossings,
    unresolved: &Unresolved,
    targets: &[i32],
    work: &mut Work,
    entry: Entry,
) -> Done<Vec<IntoAnswer>> {
    let Some(cross) = walk.cross else {
        return crosses_nothing(walk);
    };
    let leading = leading_sources(model, crossings, targets, work, entry)?;
    let mut answers = Vec::new();
    for into in model.positions_of(cross.into) {
        let sources = enter_of(model, into);
        answers.push(IntoAnswer {
            into,
            reaches: sources.iter().any(|source| leading.contains(source)),
            unresolved: passed_from(model, crossings, unresolved, sources, work, entry)?,
        });
    }
    Ok(answers)
}

/// The unresolved nodes the walks of `sources` pass, through crossings as
/// entered.
pub fn passed_from(
    model: &Model,
    crossings: &Crossings,
    unresolved: &Unresolved,
    sources: &[i32],
    work: &mut Work,
    entry: Entry,
) -> Done<Vec<i32>> {
    let mut marks = vec![false; model.size];
    let mut passed: FxSet<i32> = FxSet::default();
    let mut pending: Vec<i32> = sources.to_vec();
    for &source in sources {
        if let Some(mark) = usize::try_from(source)
            .ok()
            .and_then(|at| marks.get_mut(at))
        {
            *mark = true;
        }
    }
    let mut at = 0;
    while at < pending.len() {
        let source = pending[at];
        at += 1;
        let identity = usize::try_from(source)
            .ok()
            .and_then(|at| model.identity_of.get(at))
            .copied()
            .unwrap_or(-1);
        work.one()?;
        passed.extend(unresolved.hits.get(identity).iter().copied());
        for &node in crossings.by_identity.get(identity) {
            for next in entered_from(model, subject_of(model, node), source, entry) {
                match usize::try_from(next).ok().and_then(|at| marks.get_mut(at)) {
                    Some(true) => {}
                    Some(mark) => {
                        *mark = true;
                        pending.push(next);
                    }
                    None => pending.push(next),
                }
            }
        }
    }
    let mut passed: Vec<i32> = passed.into_iter().collect();
    passed.sort_unstable();
    Ok(passed)
}

/// An `into`'s paths to the targets: its count is exact, or 0 when not
/// counted.
pub struct IntoPaths {
    pub into: i32,
    pub count: Count,
    pub roots: Vec<i64>,
}

pub fn into_paths_error(into: i32, count: &Count, bound: &BigUint, budget: f64) -> Fail {
    Fail::Steps(format!(
        "Record {into} has {} paths, which need up to {} steps; {} are left",
        sized(&count.big()),
        sized(bound),
        number(budget)
    ))
}

/// A run of one walk source's walk, entered from `into`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub into: i32,
    pub source: i32,
    pub nodes: Vec<i32>,
}

#[derive(PartialEq, Eq, Hash)]
enum StateKey {
    Cyclic(i32),
    Shared(i32, String),
}

struct State {
    context: i32,
    sources: Vec<i32>,
}

type PlainCone = (Rc<Vec<u8>>, Rc<FxSet<i32>>);

struct Portals {
    list: Vec<i32>,
    set: FxSet<i32>,
}

/// Every `into`'s paths to the targets, over one path graph of the walk
/// states that lead to them, as `GraphIntoPathsIndex` builds it.
pub struct IntoPathsIndex {
    pub graph: Subgraph,
    pub condensed: Condensed,
    // In the order of the intos' positions.
    pub answers: Vec<IntoPaths>,
    pub sources: usize,
    pub entry_base: i64,
    pub entry_sources: Vec<i32>,
    pub counted: bool,
    size: i64,
}

impl IntoPathsIndex {
    pub fn build(
        model: &Model,
        walk: &Walk,
        crossings: &Crossings,
        targets: &[i32],
        work: &mut Work,
        entry: Entry,
        counted: bool,
    ) -> Done<IntoPathsIndex> {
        let Some(cross) = walk.cross else {
            return crosses_nothing(walk);
        };
        let sinks: FxSet<i32> = targets.iter().copied().collect();
        let leading = leading_sources(model, crossings, targets, work, entry)?;
        let mut sorted: Vec<i32> = leading.iter().copied().collect();
        sorted.sort_unstable();
        let key_of = |source: i32| -> String {
            match entry {
                Entry::Matching => model.name(source).unwrap_or("").to_string(),
                Entry::All => String::new(),
            }
        };
        let mut portal_sets: FxMap<String, Rc<Portals>> = FxMap::default();
        let mut portals_for = |source: i32| -> Rc<Portals> {
            let key = key_of(source);
            if let Some(found) = portal_sets.get(&key) {
                return found.clone();
            }
            let mut list = Vec::new();
            for node in 0..model.size as i32 {
                if model.crossing[node as usize] != 0
                    && entered_from(model, subject_of(model, node), source, entry)
                        .iter()
                        .any(|other| leading.contains(other))
                {
                    list.push(node);
                }
            }
            let set = list.iter().copied().collect();
            let found = Rc::new(Portals { list, set });
            portal_sets.insert(key, found.clone());
            found
        };
        let entered_by = |source: i32, node: i32| -> Vec<i32> {
            entered_from(model, subject_of(model, node), source, entry)
                .into_iter()
                .filter(|other| leading.contains(other))
                .collect()
        };
        let local_of: FxMap<i32, i32> = sorted
            .iter()
            .enumerate()
            .map(|(at, &source)| (source, at as i32))
            .collect();
        let mut crossing_edges: Vec<Vec<i32>> = Vec::with_capacity(sorted.len());
        for &source in &sorted {
            let portals = portals_for(source);
            let mut found: Vec<i32> = Vec::new();
            let mut seen: FxSet<i32> = FxSet::default();
            let identity = model
                .identity_of
                .get(source as usize)
                .copied()
                .unwrap_or(-1);
            for &node in crossings.by_identity.get(identity) {
                if portals.set.contains(&node) {
                    for other in entered_by(source, node) {
                        let local = local_of.get(&other).copied().unwrap_or(-1);
                        if seen.insert(local) {
                            found.push(local);
                        }
                    }
                }
            }
            crossing_edges.push(found);
        }
        let mut lists = Lists {
            start: vec![0],
            targets: Vec::new(),
        };
        for edges in &crossing_edges {
            // A source outside the leading ones cannot be met; the TS walk
            // skips such an edge as a node it never opens.
            lists
                .targets
                .extend(edges.iter().copied().filter(|&local| local >= 0));
            lists.start.push(lists.targets.len() as i32);
        }
        let mut cyclic: FxSet<i32> = FxSet::default();
        for_each_strongly_connected(&lists, &mut |members| {
            let only = members.first().copied();
            if members.len() > 1
                || only.is_some_and(|only| crossing_edges[only as usize].contains(&only))
            {
                for &at in members.iter() {
                    cyclic.insert(sorted[at as usize]);
                }
            }
        });
        let mut state_keys: FxMap<StateKey, usize> = FxMap::default();
        let mut state_of: FxMap<i32, usize> = FxMap::default();
        let mut states: Vec<State> = Vec::new();
        for &source in &sorted {
            let identity = model
                .identity_of
                .get(source as usize)
                .copied()
                .unwrap_or(-1);
            let context = usize::try_from(identity)
                .ok()
                .and_then(|at| model.identity_context.get(at))
                .copied()
                .unwrap_or(0);
            let key = if cyclic.contains(&source) {
                StateKey::Cyclic(source)
            } else {
                StateKey::Shared(context, key_of(source))
            };
            let state = *state_keys.entry(key).or_insert_with(|| {
                states.push(State {
                    context,
                    sources: Vec::new(),
                });
                states.len() - 1
            });
            states[state].sources.push(source);
            state_of.insert(source, state);
        }
        let size = model.size as i64;
        let at = |state: usize, node: i32| state as i64 * size + i64::from(node);
        let entry_base = states.len() as i64 * size;
        let mut entry_sources: Vec<i32> = Vec::new();
        let mut entries_of: Vec<(i32, Vec<i64>)> = Vec::new();
        let mut entries_at: FxMap<i32, usize> = FxMap::default();
        let mut graph = Subgraph::new(-1, Vec::new(), Vec::new(), Vec::new());
        let mut nodes: Vec<i64> = Vec::new();
        let mut hits: Vec<i64> = Vec::new();
        let mut plain_by_key: FxMap<String, PlainCone> = FxMap::default();
        let mut cones: Vec<Cone> = Vec::with_capacity(states.len());
        for state in &states {
            let first = state.sources.first().copied().unwrap_or(-1);
            let key = key_of(first);
            let (plain, ends) = match plain_by_key.get(&key) {
                Some(found) => found.clone(),
                None => {
                    let portals = portals_for(first);
                    let mut listed: Vec<i32> = Vec::new();
                    let mut ends: FxSet<i32> = FxSet::default();
                    for &node in targets.iter().chain(&portals.list) {
                        if ends.insert(node) {
                            listed.push(node);
                        }
                    }
                    let found = (
                        Rc::new(unrewritten_cone(model, listed, work)?),
                        Rc::new(ends),
                    );
                    plain_by_key.insert(key, found.clone());
                    found
                }
            };
            let mut roots = Vec::new();
            for &source in &state.sources {
                roots.extend_from_slice(model.roots.of(source));
            }
            cones.push(walk_cone(
                model,
                plain,
                &ends,
                state.context as usize,
                &roots,
                &sinks,
                work,
            )?);
        }
        for &source in &sorted {
            let state = state_of.get(&source).copied().unwrap_or(0);
            let mut entries = Vec::new();
            for &root in model.roots.of(source) {
                if cones
                    .get(state)
                    .is_some_and(|cone| cone.has(i64::from(root)))
                {
                    let id = entry_base + entry_sources.len() as i64;
                    entry_sources.push(source);
                    entries.push(id);
                    nodes.push(id);
                    graph.set_edges(id, vec![at(state, root)]);
                }
            }
            entries_at.insert(source, entries_of.len());
            entries_of.push((source, entries));
        }
        let entries_for = |source: i32| -> &[i64] {
            entries_at
                .get(&source)
                .map_or(&[][..], |&at| entries_of[at].1.as_slice())
        };
        for (state, State { context, sources }) in states.iter().enumerate() {
            let Some(&first) = sources.first() else {
                continue;
            };
            let context = *context as usize;
            let cone = &cones[state];
            let portals = portals_for(first);
            let mut seen: FxSet<i32> = FxSet::default();
            let mut walk: Vec<i32> = Vec::new();
            for &source in sources {
                for &root in model.roots.of(source) {
                    if cone.has(i64::from(root)) && seen.insert(root) {
                        walk.push(root);
                    }
                }
            }
            walk.reverse();
            while let Some(node) = walk.pop() {
                let here = at(state, node);
                nodes.push(here);
                if sinks.contains(&node) {
                    hits.push(here);
                    graph.set_edges(here, Vec::new());
                    continue;
                }
                let mut out = Vec::new();
                for &child in model.step.of(node) {
                    work.one()?;
                    let next = model.rewritten(context, child);
                    if cone.has(i64::from(next)) {
                        out.push(at(state, next));
                        if seen.insert(next) {
                            walk.push(next);
                        }
                    }
                }
                if portals.set.contains(&node) {
                    for other in entered_by(first, node) {
                        out.extend_from_slice(entries_for(other));
                    }
                }
                graph.set_edges(here, out);
            }
        }
        graph.nodes = nodes;
        graph.targets = hits;
        let keep: Vec<i64> = entries_of
            .iter()
            .flat_map(|(_, entries)| entries.iter().copied())
            .collect();
        let condensed = condense(&graph, work, Some(&keep), counted)?;
        let mut answers = Vec::new();
        for into in model.positions_of(cross.into) {
            let mut roots: Vec<i64> = Vec::new();
            for &source in enter_of(model, into) {
                roots.extend_from_slice(entries_for(source));
            }
            let mut count = Count::zero();
            for &root in &roots {
                count = count.add(&condensed.count_of(root));
            }
            if if counted {
                !count.is_zero()
            } else {
                !roots.is_empty()
            } {
                answers.push(IntoPaths { into, count, roots });
            }
        }
        Ok(IntoPathsIndex {
            graph,
            condensed,
            answers,
            sources: leading.len(),
            entry_base,
            entry_sources,
            counted,
            size,
        })
    }

    pub fn answer(&self, into: i32) -> Option<&IntoPaths> {
        self.answers.iter().find(|answer| answer.into == into)
    }

    /// Every path of the `into`, as segments; refused up front, with the
    /// exact count, past the budget.
    pub fn paths(
        &self,
        model: &Model,
        into: i32,
        work: &mut Work,
        visit: &mut dyn FnMut(Vec<Segment>) -> Done<()>,
    ) -> Done<()> {
        if !self.counted {
            return error("Listing every path needs the counts this index was built without");
        }
        let Some(answer) = self.answer(into) else {
            return Ok(());
        };
        let mut longest = 0;
        for &root in &answer.roots {
            longest = longest.max(self.condensed.longest_of(root).unwrap_or(1) as i64 - 1);
        }
        let longest = longest.max(0) as usize;
        let bound = listing_bound(&answer.count, longest);
        if !affords(work, &bound) {
            return Err(into_paths_error(into, &answer.count, &bound, work.left()));
        }
        let size = self.size;
        paths_with(
            &self.graph,
            &self.condensed,
            &answer.roots,
            f64::INFINITY,
            work,
            &mut |path| {
                let mut segments: Vec<Segment> = Vec::new();
                for node in path {
                    if node >= self.entry_base {
                        let through = segments.last().and_then(|last| last.nodes.last()).copied();
                        segments.push(Segment {
                            into: through.map_or(into, |through| subject_of(model, through)),
                            source: self
                                .entry_sources
                                .get((node - self.entry_base) as usize)
                                .copied()
                                .unwrap_or(-1),
                            nodes: Vec::new(),
                        });
                    } else if let Some(last) = segments.last_mut() {
                        last.nodes.push((node % size) as i32);
                    }
                }
                visit(segments)
            },
        )
    }
}
