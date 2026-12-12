use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};

use super::Relation;
use crate::query::hits::Lists;
use crate::query::subjects::{charge_sort, sorted_unique};
use crate::util::bytes::HeapBytes;
use crate::work::{Done, Held, Ticket, Work};

/// One item of `dropped` (query language §5).
pub struct Dropped {
    pub source: Option<i32>,
    pub nodes: Vec<i32>,
    pub packages: Vec<i32>,
    pub unresolved: Vec<i32>,
    pub incomplete: Vec<i32>,
}

impl HeapBytes for Dropped {
    fn heap_bytes(&self) -> usize {
        self.nodes.heap_bytes()
            + self.packages.heap_bytes()
            + self.unresolved.heap_bytes()
            + self.incomplete.heap_bytes()
    }
}

// Per state; nodes by their index among the relation's distinct nodes.
struct Search<'a> {
    edges: &'a Lists,
    nodes: &'a [i32],
    removed: Vec<bool>,
    // States with a path to a removed state or to a watched node's state.
    relevant: Vec<bool>,
    node_of: Vec<u32>,
    // Nodes below a removed state, or naming a package one or a removed node names.
    watched: Vec<bool>,
    packages_of: Lists,
    kept: Vec<u32>,
    seen: Vec<u32>,
    kept_node: Vec<u32>,
    listed_node: Vec<u32>,
    epoch: u32,
    queue: Vec<i32>,
    seeds: Vec<i32>,
    _held: Ticket,
}

impl HeapBytes for Search<'_> {
    fn heap_bytes(&self) -> usize {
        self.removed.heap_bytes()
            + self.relevant.heap_bytes()
            + self.node_of.heap_bytes()
            + self.watched.heap_bytes()
            + self.packages_of.heap_bytes()
            + self.kept.heap_bytes()
            + self.seen.heap_bytes()
            + self.kept_node.heap_bytes()
            + self.listed_node.heap_bytes()
            + self.queue.heap_bytes()
            + self.seeds.heap_bytes()
    }
}

impl Relation {
    /// §5's `dropped`, the targets' states removed: an item per answer source with
    /// `by_source`, else one for all. `named` gives the packages a node names.
    pub fn dropped(
        &self,
        by_source: bool,
        asked: &[i32],
        named: impl FnMut(i32, &mut Work) -> Done<Vec<i32>>,
        split: impl Fn(Vec<i32>) -> (Vec<i32>, Vec<i32>),
        work: &mut Work,
    ) -> Done<Held<Dropped>> {
        let mut found = Held::new(work);
        let Some(mut search) = self.search(asked, named, work)? else {
            return Ok(found);
        };
        let reads: Vec<(Option<i32>, Vec<i32>)> = if by_source {
            self.roots
                .iter()
                .map(|(source, roots)| {
                    (Some(*source), roots.iter().map(|&(_, root)| root).collect())
                })
                .collect()
        } else {
            let roots = self
                .roots
                .iter()
                .flat_map(|(_, roots)| roots.iter().map(|&(_, root)| root));
            vec![(None, roots.collect())]
        };
        let (caveats, mut counted) = if by_source {
            let (reaches, held) = self.reaches(work, &split)?.into_parts();
            let caveats = reaches
                .into_iter()
                .map(|reach| (reach.unresolved, reach.incomplete))
                .collect();
            (caveats, held)
        } else {
            let caveat: Vec<i32> = self.caveat().collect();
            charge_sort(caveat.len(), work)?;
            (vec![split(sorted_unique(caveat))], work.ticket())
        };
        let mut left = counted.bytes();
        for ((source, roots), (unresolved, incomplete)) in reads.into_iter().zip(caveats) {
            left = left.saturating_sub(unresolved.heap_bytes() + incomplete.heap_bytes());
            counted.resize(work, left)?;
            if let Some((nodes, packages)) = search.item(&roots, work)? {
                let item = Dropped {
                    source,
                    nodes,
                    packages,
                    unresolved,
                    incomplete,
                };
                found.push(item, work)?;
            }
        }
        Ok(found)
    }

    // What any item may drop or keep: none when no node lies below a removed state.
    fn search(
        &self,
        asked: &[i32],
        mut named: impl FnMut(i32, &mut Work) -> Done<Vec<i32>>,
        work: &mut Work,
    ) -> Done<Option<Search<'_>>> {
        let size = self.nodes.len();
        let below = self.onward(None, work)?;
        work.steps(2 * size + self.targets.len() + asked.len())?;
        let mut ids: FxMap<i32, u32> = FxMap::default();
        let mut distinct = Vec::new();
        let node_of: Vec<u32> = self
            .nodes
            .iter()
            .map(|&node| {
                *ids.entry(node).or_insert_with(|| {
                    distinct.push(node);
                    distinct.len() as u32 - 1
                })
            })
            .collect();
        let mut held =
            work.take(ids.heap_bytes() + node_of.heap_bytes() + distinct.heap_bytes())?;
        let targets: FxSet<i32> = self.targets.iter().copied().collect();
        let mut watched = vec![false; distinct.len()];
        for node in below.iter().filter(|node| !targets.contains(node)) {
            watched[ids[node] as usize] = true;
        }
        if !watched.contains(&true) {
            return Ok(None);
        }
        let asked: FxSet<i32> = asked.iter().copied().collect();
        let mut packages_of = Lists::default();
        for &node in &distinct {
            let packages = named(node, work)?;
            packages_of.targets.extend(
                packages
                    .into_iter()
                    .filter(|package| !asked.contains(package)),
            );
            packages_of.start.push(packages_of.targets.len() as i32);
        }
        let mut dropping: FxSet<i32> = FxSet::default();
        for (id, &node) in distinct.iter().enumerate() {
            if watched[id] || targets.contains(&node) {
                dropping.extend(packages_of.of(id as i32));
            }
        }
        let live = ids.heap_bytes()
            + node_of.heap_bytes()
            + distinct.heap_bytes()
            + below.heap_bytes()
            + targets.heap_bytes()
            + asked.heap_bytes()
            + packages_of.heap_bytes()
            + dropping.heap_bytes();
        held.resize(work, live)?;
        work.steps(distinct.len() + 2 * packages_of.targets.len())?;
        for (id, watched) in watched.iter_mut().enumerate() {
            if packages_of
                .of(id as i32)
                .iter()
                .any(|package| dropping.contains(package))
            {
                *watched = true;
            }
        }
        let hit = super::reaching(
            &self.components,
            &self.below,
            &self.nodes,
            |node| targets.contains(&node) || watched[ids[&node] as usize],
            work,
        )?;
        let relevant: Vec<bool> = (0..size as i32)
            .map(|state| hit[self.component(state)])
            .collect();
        let removed: Vec<bool> = self
            .nodes
            .iter()
            .map(|node| targets.contains(node))
            .collect();
        let count = distinct.len();
        drop((ids, distinct, below, targets, asked, dropping, hit));
        let search = Search {
            edges: &self.edges,
            nodes: &self.nodes,
            removed,
            relevant,
            node_of,
            watched,
            packages_of,
            kept: vec![0; size],
            seen: vec![0; size],
            kept_node: vec![0; count],
            listed_node: vec![0; count],
            epoch: 0,
            queue: Vec::with_capacity(size),
            seeds: Vec::with_capacity(size),
            _held: work.ticket(),
        };
        held.resize(work, search.heap_bytes())?;
        Ok(Some(Search {
            _held: held,
            ..search
        }))
    }
}

impl Search<'_> {
    // K is what the roots reach avoiding removed states; the rest of what they reach lies
    // below a removed state, so the second search starts at those K or the roots enter.
    fn item(&mut self, roots: &[i32], work: &mut Work) -> Done<Option<(Vec<i32>, Vec<i32>)>> {
        self.epoch += 1;
        let epoch = self.epoch;
        self.queue.clear();
        self.seeds.clear();
        work.steps(roots.len())?;
        for &root in roots {
            self.reach(root, epoch);
        }
        let mut kept = Vec::new();
        let mut head = 0;
        while let Some(&state) = self.queue.get(head) {
            head += 1;
            let id = self.node_of[state as usize] as usize;
            if self.watched[id] && self.kept_node[id] != epoch {
                self.kept_node[id] = epoch;
                kept.push(id);
            }
            let next = self.edges.of(state);
            work.steps(next.len() + 1)?;
            for &to in next {
                self.reach(to, epoch);
            }
        }
        let mut nodes = Vec::new();
        let mut packages: FxSet<i32> = FxSet::default();
        let mut head = 0;
        while let Some(&state) = self.seeds.get(head) {
            head += 1;
            let id = self.node_of[state as usize] as usize;
            let removed = self.removed[state as usize];
            if self.listed_node[id] != epoch && (removed || self.kept_node[id] != epoch) {
                self.listed_node[id] = epoch;
                if !removed {
                    nodes.push(self.nodes[state as usize]);
                }
                let named = self.packages_of.of(id as i32);
                work.steps(named.len())?;
                packages.extend(named);
            }
            let next = self.edges.of(state);
            work.steps(next.len() + 1)?;
            for &to in next {
                let to = to as usize;
                if self.kept[to] != epoch && self.seen[to] != epoch {
                    self.seen[to] = epoch;
                    self.seeds.push(to as i32);
                }
            }
        }
        if nodes.is_empty() {
            return Ok(None);
        }
        for id in kept {
            let named = self.packages_of.of(id as i32);
            work.steps(named.len())?;
            for package in named {
                packages.remove(package);
            }
        }
        charge_sort(nodes.len() + packages.len(), work)?;
        nodes.sort_unstable();
        Ok(Some((nodes, sorted_unique(packages))))
    }

    fn reach(&mut self, state: i32, epoch: u32) {
        let at = state as usize;
        if self.removed[at] {
            if self.seen[at] != epoch {
                self.seen[at] = epoch;
                self.seeds.push(state);
            }
        } else if self.relevant[at] && self.kept[at] != epoch {
            self.kept[at] = epoch;
            self.queue.push(state);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::Relation;
    use crate::graph::records::Records;
    use crate::query::model::Model;
    use crate::query::relation::Reading;
    use crate::spec::Spec;
    use crate::testing::{ROUTE_DOCUMENT, ROUTES};
    use crate::util::bytes::HeapBytes;
    use crate::work::unmetered;

    #[test]
    fn holds_each_caveat_once() {
        let spec = Spec::compile(ROUTES).expect("spec");
        let records = Records::parse(&spec, ROUTE_DOCUMENT).expect("records");
        let model = Model::load(&spec, "route", &records, &mut unmetered()).expect("model");
        let from = spec.walks[model.walk].from;
        let reading = Reading::read(&model, from, &[6, 7], None, &mut unmetered()).expect("read");
        let relation =
            Relation::build(Arc::new(reading), false, &[0], &[0, 2, 3], &mut unmetered())
                .expect("build");
        let held = |keep: bool| {
            let mut work = unmetered();
            let found = relation
                .dropped(
                    true,
                    &[],
                    |_, _| Ok(Vec::new()),
                    |caveat| (if keep { caveat } else { Vec::new() }, Vec::new()),
                    &mut work,
                )
                .expect("dropped");
            let caveats: usize = found.iter().map(|item| item.unresolved.heap_bytes()).sum();
            (work.held, caveats, found.len())
        };
        let (with, caveats, items) = held(true);
        let (without, _, _) = held(false);
        assert_eq!(items, 2);
        assert!(caveats > 0);
        assert!(
            with - without <= caveats as f64,
            "{with} - {without} > {caveats}"
        );
    }
}
