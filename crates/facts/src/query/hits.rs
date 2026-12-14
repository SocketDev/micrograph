use std::sync::Arc;

use crate::query::model::{Contexts, Identities, Keyed, Model, components_of};
use crate::util::bytes::HeapBytes;
pub use crate::util::lists::Lists;
use crate::util::order::NodeOrder;
use crate::work::{Done, Ticket, Work};

const ABSENT: i32 = -2;
const MANY: i32 = -1;
const NONE: i32 = -2;

pub struct Components {
    pub of: Vec<i32>,
    pub members: Lists,
}

/// One context's rewrites, sorted by the node rewritten.
#[derive(Default)]
pub struct Replace(Vec<(i32, i32)>);

impl Replace {
    // The last pair for a node wins, as when the pairs fill a map in order.
    pub fn new(pairs: &[i32]) -> Self {
        let mut sorted: Vec<(i32, i32)> = pairs
            .as_chunks::<2>()
            .0
            .iter()
            .rev()
            .map(|&[from, to]| (from, to))
            .collect();
        sorted.sort_by_key(|&(from, _)| from);
        sorted.dedup_by_key(|&mut (from, _)| from);
        Replace(sorted)
    }

    /// Every pair, a node read as each node it is replaced by.
    pub fn every(pairs: &[i32]) -> Self {
        let mut sorted: Vec<(i32, i32)> = pairs
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[from, to]| (from, to))
            .collect();
        sorted.sort_unstable();
        sorted.dedup();
        Replace(sorted)
    }

    /// The nodes replaced, each once.
    pub fn nodes(&self) -> impl Iterator<Item = i32> + '_ {
        let mut last = None;
        self.0.iter().filter_map(move |&(from, _)| {
            let fresh = last != Some(from);
            last = Some(from);
            fresh.then_some(from)
        })
    }

    pub fn pairs(&self) -> &[(i32, i32)] {
        &self.0
    }

    /// What `node` is read as: each node it is replaced by, or itself.
    pub fn get(&self, node: i32) -> impl Iterator<Item = i32> + '_ {
        let start = self.0.partition_point(|&(from, _)| from < node);
        let count = self.0[start..].partition_point(|&(from, _)| from == node);
        let own = (count == 0).then_some(node);
        own.into_iter()
            .chain(self.0[start..start + count].iter().map(|&(_, to)| to))
    }
}

fn at<T: Copy>(values: &[T], index: i32) -> Option<T> {
    usize::try_from(index)
        .ok()
        .and_then(|index| values.get(index).copied())
}

fn cut_at(cut: Option<&Contexts>, node: i32) -> bool {
    cut.is_some_and(|cut| cut.is_from(node))
}

struct Marks {
    marks: Vec<u32>,
    tag: u32,
    _held: Ticket,
}

impl Marks {
    fn new(size: usize, work: &mut Work) -> Done<Self> {
        let held = work.take(size * size_of::<u32>())?;
        Ok(Marks {
            marks: vec![0; size],
            tag: 0,
            _held: held,
        })
    }

    fn next(&mut self) {
        if self.tag == u32::MAX {
            self.marks.fill(0);
            self.tag = 0;
        }
        self.tag += 1;
    }

    fn has(&self, node: i32) -> bool {
        at(&self.marks, node) == Some(self.tag)
    }

    // A node outside the graph is never marked, as a typed array drops the write.
    fn mark(&mut self, node: i32) -> bool {
        match usize::try_from(node)
            .ok()
            .and_then(|node| self.marks.get_mut(node))
        {
            Some(mark) if *mark == self.tag => false,
            Some(mark) => {
                *mark = self.tag;
                true
            }
            None => true,
        }
    }
}

/// Nodes in the order first marked.
struct Marked {
    marks: Marks,
    list: Vec<i32>,
    order: NodeOrder,
    held: Ticket,
}

impl Marked {
    fn new(size: usize, work: &mut Work) -> Done<Self> {
        Ok(Marked {
            marks: Marks::new(size, work)?,
            list: Vec::new(),
            order: NodeOrder::new(size),
            held: work.ticket(),
        })
    }

    fn begin(&mut self) {
        self.marks.next();
        self.list.clear();
    }

    fn add(&mut self, node: i32) -> Done<()> {
        if self.marks.mark(node) {
            self.held.room(&mut self.list, 1)?;
            self.list.push(node);
        }
        Ok(())
    }

    fn sort(&mut self) -> Done<()> {
        self.held.add(self.order.scratch(self.list.len()))?;
        self.order.sort(&mut self.list);
        Ok(())
    }
}

// Each component's set, stored shifted by two so a fresh table is all zeroes
// and costs nothing until a component is written.
struct Below {
    of: Vec<u32>,
    sets: Vec<Vec<i32>>,
    held: Ticket,
}

impl Below {
    fn get(&self, component: i32) -> i32 {
        at(&self.of, component).map_or(ABSENT, |stored| stored as i32 + ABSENT)
    }

    fn set(&mut self, component: i32, set: i32) {
        if let Some(slot) = usize::try_from(component)
            .ok()
            .and_then(|component| self.of.get_mut(component))
        {
            *slot = (set - ABSENT) as u32;
        }
    }

    fn add_to(&self, set: i32, found: &mut Marked) -> Done<()> {
        if let Ok(set) = usize::try_from(set) {
            for &target in &self.sets[set] {
                found.add(target)?;
            }
        }
        Ok(())
    }
}

/// The condensation a walk reads, with what reaches a target in it.
struct Side<'a> {
    graph: Graph<'a>,
    cut: Option<&'a Contexts>,
    cone: Marked,
    below: Below,
}

struct Scratch {
    is_target: Marks,
    seen: Marks,
    found: Marked,
    stack: Vec<i32>,
    held: Ticket,
}

pub struct Hits {
    pub identities: Vec<i32>,
    pub start: Vec<i32>,
    pub targets: Vec<i32>,
}

pub type VisitHit<'a> = dyn FnMut(&mut Work, i32, &[i32]) -> Done<()> + 'a;

fn found_by(identity: i32, found: &mut Marked, work: &mut Work, visit: &mut VisitHit) -> Done<()> {
    if found.list.is_empty() {
        return Ok(());
    }
    found.sort()?;
    visit(work, identity, &found.list)
}

impl Model {
    /// The hits, and the ticket that counts them toward the run.
    pub fn hits(&self, targets: &[i32], work: &mut Work) -> Done<(Hits, Ticket)> {
        let mut hits = Hits {
            identities: Vec::new(),
            start: vec![0],
            targets: Vec::new(),
        };
        let mut held = work.take(hits.heap_bytes())?;
        self.each_hit(targets, work, &mut |_, identity, found| {
            held.room(&mut hits.identities, 1)?;
            held.room(&mut hits.targets, found.len())?;
            held.room(&mut hits.start, 1)?;
            hits.identities.push(identity);
            hits.targets.extend_from_slice(found);
            hits.start.push(hits.targets.len() as i32);
            Ok(())
        })?;
        Ok((hits, held))
    }

    /// Visits each identity that reaches a target with the targets it
    /// reaches, ascending.
    pub fn each_hit(&self, targets: &[i32], work: &mut Work, visit: &mut VisitHit) -> Done<()> {
        if targets.is_empty() {
            return Ok(());
        }
        let hitting = Hitting {
            model: self,
            reverse: self.reverse(work)?,
            listers: self.listers(work)?,
            contexts: self.contexts(work)?,
            identities: self.identities(work)?,
        };
        hitting.each_hit(targets, work, visit)
    }
}

struct Hitting<'a> {
    model: &'a Model,
    reverse: Arc<Keyed>,
    listers: Arc<Keyed>,
    contexts: Arc<Contexts>,
    identities: Arc<Identities>,
}

const ABSENT_AT: u32 = u32::MAX;

// Closed under predecessors in every reading, so its components are the whole graph's.
struct Region {
    at: Vec<u32>,
    nodes: Vec<i32>,
    full: Components,
    cut: Components,
    frontiers: Lists,
    frontier_of: Vec<i32>,
    _held: Ticket,
}

impl Region {
    fn local(&self, node: i32) -> Option<u32> {
        at(&self.at, node).filter(|&local| local != ABSENT_AT)
    }

    fn has(&self, node: i32) -> bool {
        self.local(node).is_some()
    }
}

#[derive(Clone, Copy)]
struct Graph<'a> {
    region: &'a Region,
    components: &'a Components,
}

impl Graph<'_> {
    fn of(&self, node: i32) -> i32 {
        self.region
            .local(node)
            .map_or(0, |local| self.components.of[local as usize])
    }

    fn count(&self) -> usize {
        self.components.members.count()
    }

    fn members(&self, component: i32) -> impl Iterator<Item = i32> + '_ {
        self.components
            .members
            .of(component)
            .iter()
            .map(|&local| self.region.nodes[local as usize])
    }
}

impl Hitting<'_> {
    fn each_hit(&self, targets: &[i32], work: &mut Work, visit: &mut VisitHit) -> Done<()> {
        let size = self.model.size;
        let mut scratch = Scratch {
            is_target: Marks::new(size, work)?,
            seen: Marks::new(size, work)?,
            found: Marked::new(size, work)?,
            stack: Vec::new(),
            held: work.ticket(),
        };
        scratch.is_target.next();
        for &target in targets {
            scratch.is_target.mark(target);
        }
        let cone = self.cone(targets, None, work)?;
        let (plain, rewritten, _reaching) = self.identities_reaching(&cone.list, work)?;
        work.steps(plain.len() + rewritten.len())?;
        let region = self.region(&cone, targets, !rewritten.is_empty(), work)?;
        let graph = Graph {
            region: &region,
            components: &region.full,
        };
        let full = self.side(graph, None, cone, &scratch.is_target, work)?;
        for &identity in &plain {
            scratch.seen.next();
            scratch.found.begin();
            for &root in self.model.roots(self.identities.first(identity)) {
                if full.cone.marks.has(root) {
                    self.collect(&full, root, &mut scratch, work)?;
                }
            }
            found_by(identity, &mut scratch.found, work, visit)?;
        }
        if rewritten.is_empty() {
            return Ok(());
        }
        drop(full);
        let is_from = Some(&*self.contexts);
        let graph = Graph {
            region: &region,
            components: &region.cut,
        };
        let cone = self.cone(targets, is_from, work)?;
        let cut = self.side(graph, is_from, cone, &scratch.is_target, work)?;
        let mut visited = Marks::new(graph.count(), work)?;
        let mut pending = Vec::new();
        let mut pending_held = work.ticket();
        let unreplaced = Replace::default();
        for &identity in &rewritten {
            let context = at(&self.identities.identity_context, identity).unwrap_or(0);
            let replace = usize::try_from(context)
                .ok()
                .and_then(|context| self.contexts.replace.get(context))
                .unwrap_or(&unreplaced);
            scratch.seen.next();
            scratch.found.begin();
            visited.next();
            // A node outside the region reaches no target, nor does what it reaches.
            let mut enter = |node: i32, pending: &mut Vec<i32>, work: &mut Work| {
                if region.has(node) && visited.mark(graph.of(node)) {
                    pending_held.room(pending, 1)?;
                    pending.push(node);
                    return work.steps(1);
                }
                Ok(())
            };
            for &root in self.model.roots(self.identities.first(identity)) {
                enter(root, &mut pending, work)?;
            }
            while let Some(node) = pending.pop() {
                if cut.cone.marks.has(node) {
                    self.collect(&cut, node, &mut scratch, work)?;
                }
                let component = graph.of(node);
                if at(&region.frontier_of, component) != Some(MANY) {
                    let frontier = region
                        .frontiers
                        .of(at(&region.frontier_of, component).unwrap_or(NONE));
                    work.steps(frontier.len())?;
                    for &source in frontier {
                        for node in replace.get(source) {
                            enter(node, &mut pending, work)?;
                        }
                    }
                    continue;
                }
                for member in graph.members(component) {
                    for &child in self.model.step(member) {
                        work.steps(1)?;
                        if cut_at(is_from, child) {
                            for next in replace.get(child) {
                                enter(next, &mut pending, work)?;
                            }
                        } else {
                            enter(child, &mut pending, work)?;
                        }
                    }
                }
            }
            found_by(identity, &mut scratch.found, work, visit)?;
        }
        Ok(())
    }

    // The cone, and with rewrites what reaches it through a rewritten node: each predecessor
    // of a node, and of each node some context rewrites into it.
    fn region(
        &self,
        cone: &Marked,
        targets: &[i32],
        rewrites: bool,
        work: &mut Work,
    ) -> Done<Region> {
        let size = self.model.size;
        let mut held = work.take(size * size_of::<u32>())?;
        let mut region = Region {
            at: vec![ABSENT_AT; size],
            nodes: Vec::new(),
            full: Components {
                of: Vec::new(),
                members: Lists::default(),
            },
            cut: Components {
                of: Vec::new(),
                members: Lists::default(),
            },
            frontiers: Lists::default(),
            frontier_of: Vec::new(),
            _held: work.ticket(),
        };
        let add = |node: i32, region: &mut Region, held: &mut Ticket| -> Done<()> {
            if let Some(slot) = usize::try_from(node)
                .ok()
                .and_then(|node| region.at.get_mut(node))
                && *slot == ABSENT_AT
            {
                held.room(&mut region.nodes, 1)?;
                *slot = region.nodes.len() as u32;
                region.nodes.push(node);
            }
            Ok(())
        };
        if !rewrites {
            work.steps(cone.list.len())?;
            for &node in &cone.list {
                add(node, &mut region, &mut held)?;
            }
        } else {
            work.steps(targets.len())?;
            for &target in targets {
                add(target, &mut region, &mut held)?;
            }
            let mut next = 0;
            while let Some(&node) = region.nodes.get(next) {
                next += 1;
                let mut from = |at: i32, region: &mut Region, work: &mut Work| -> Done<()> {
                    let sources = self.reverse.of(at);
                    work.steps(sources.len() + 1)?;
                    for &source in sources {
                        add(source, region, &mut held)?;
                    }
                    Ok(())
                };
                from(node, &mut region, work)?;
                for rewritten in self.contexts.rewritten_into(node) {
                    from(rewritten, &mut region, work)?;
                }
            }
        }
        let count = region.nodes.len();
        let local = |region: &Region, cut: bool, held: &mut Ticket, work: &mut Work| {
            let mut edges = Lists::default();
            held.room(&mut edges.start, count)?;
            for &node in &region.nodes {
                let children = self.model.step(node);
                work.steps(children.len() + 1)?;
                for &child in children {
                    if cut && self.contexts.is_from(child) {
                        continue;
                    }
                    if let Some(local) = region.local(child) {
                        held.room(&mut edges.targets, 1)?;
                        edges.targets.push(local as i32);
                    }
                }
                edges.start.push(edges.targets.len() as i32);
            }
            Ok::<Lists, crate::work::Fail>(edges)
        };
        let mut scratch = work.ticket();
        let edges = local(&region, false, &mut scratch, work)?;
        let full = components_of(count, &edges, 1, &mut held, work)?;
        let edge_count = edges.targets.len();
        drop(edges);
        scratch.shrink(0);
        region.full = full;
        if rewrites {
            let edges = local(&region, true, &mut scratch, work)?;
            region.cut = components_of(count, &edges, 1, &mut held, work)?;
            drop(edges);
            scratch.shrink(0);
            work.steps(count + edge_count)?;
            self.frontiers(&mut region, edge_count, &mut held, work)?;
        }
        region._held = held;
        Ok(region)
    }

    // Per component of the cut graph: the rewritten nodes first met below it. Sets are shared
    // where one stands for another; past a budget linear in the region a set is left to the walk.
    fn frontiers(
        &self,
        region: &mut Region,
        edges: usize,
        held: &mut Ticket,
        work: &mut Work,
    ) -> Done<()> {
        let count = region.cut.members.count();
        held.add(count * size_of::<i32>())?;
        let mut frontier_of = vec![NONE; count];
        let mut sets = Lists::default();
        held.add(sets.heap_bytes())?;
        let mut budget = 8 * (region.nodes.len() + edges) as i64;
        let before = held.bytes();
        let graph = Graph {
            region: &*region,
            components: &region.cut,
        };
        for component in 0..count {
            let (mut own, mut below) = (Vec::new(), Vec::new());
            for at in graph.members(component as i32) {
                work.tick()?;
                for &target in self.model.step(at) {
                    work.tick()?;
                    if self.contexts.is_from(target) {
                        held.room(&mut own, 1)?;
                        own.push(target);
                        continue;
                    }
                    if !region.has(target) {
                        continue;
                    }
                    let child = graph.of(target);
                    if child != component as i32 {
                        let known = frontier_of[child as usize];
                        let has = known == MANY || (known >= 0 && !sets.of(known).is_empty());
                        if has && !below.contains(&known) {
                            held.room(&mut below, 1)?;
                            below.push(known);
                        }
                    }
                }
            }
            frontier_of[component] = if below.contains(&MANY) {
                MANY
            } else if below.len() == 1
                && own
                    .iter()
                    .all(|node| sets.of(below[0]).binary_search(node).is_ok())
            {
                below[0]
            } else if own.is_empty() && below.is_empty() {
                NONE
            } else {
                let cost = own.len() as i64
                    + below
                        .iter()
                        .map(|&set| sets.of(set).len() as i64)
                        .sum::<i64>();
                if cost > budget {
                    MANY
                } else {
                    budget -= cost;
                    let mut all = own;
                    let more = cost as usize - all.len();
                    held.room(&mut all, more)?;
                    for &set in &below {
                        all.extend_from_slice(sets.of(set));
                    }
                    all.sort_unstable();
                    all.dedup();
                    held.room(&mut sets.targets, all.len())?;
                    held.room(&mut sets.start, 1)?;
                    sets.targets.extend_from_slice(&all);
                    sets.start.push(sets.targets.len() as i32);
                    sets.start.len() as i32 - 2
                }
            };
            held.shrink(before + sets.heap_bytes());
        }
        region.frontiers = sets;
        region.frontier_of = frontier_of;
        Ok(())
    }

    fn identities_reaching(
        &self,
        nodes: &[i32],
        work: &mut Work,
    ) -> Done<(Vec<i32>, Vec<i32>, Ticket)> {
        let mut plain = Vec::new();
        let mut rewritten = Vec::new();
        let mut held = work.ticket();
        for &node in nodes {
            work.tick()?;
            let listers = self.listers.of(node);
            let replacing = self.identities.replacing_to.of(node);
            held.room(&mut plain, listers.len())?;
            held.room(&mut rewritten, listers.len() + replacing.len())?;
            for &source in listers {
                let identity = self.identities.identity(source);
                if at(&self.identities.identity_context, identity) == Some(0) {
                    plain.push(identity);
                } else {
                    rewritten.push(identity);
                }
            }
            rewritten.extend_from_slice(replacing);
        }
        for list in [&mut plain, &mut rewritten] {
            list.sort_unstable();
            list.dedup();
        }
        Ok((plain, rewritten, held))
    }

    fn side<'a>(
        &self,
        graph: Graph<'a>,
        cut: Option<&'a Contexts>,
        cone: Marked,
        is_target: &Marks,
        work: &mut Work,
    ) -> Done<Side<'a>> {
        let below = self.below_sets(graph, &cone, is_target, cut, work)?;
        Ok(Side {
            graph,
            cut,
            cone,
            below,
        })
    }

    fn cone(&self, targets: &[i32], cut: Option<&Contexts>, work: &mut Work) -> Done<Marked> {
        let mut cone = Marked::new(self.model.size, work)?;
        cone.begin();
        for &target in targets {
            cone.add(target)?;
        }
        let mut next = 0;
        while let Some(&node) = cone.list.get(next) {
            next += 1;
            if cut_at(cut, node) {
                continue;
            }
            let sources = self.reverse.of(node);
            work.steps(sources.len() + 1)?;
            for &source in sources {
                cone.add(source)?;
            }
        }
        Ok(cone)
    }

    fn below_sets(
        &self,
        graph: Graph,
        cone: &Marked,
        is_target: &Marks,
        cut: Option<&Contexts>,
        work: &mut Work,
    ) -> Done<Below> {
        let count = graph.count();
        let mut held = work.take(cone.list.len() * size_of::<i32>())?;
        let mut order: Vec<i32> = cone.list.iter().map(|&node| graph.of(node)).collect();
        order.sort_unstable();
        order.dedup();
        work.steps(order.len())?;
        let mut budget = 8 * (cone.list.len() as i64 + 1) + 64;
        let mut below = Below {
            held: work.take(count * size_of::<u32>())?,
            of: vec![0; count],
            sets: Vec::new(),
        };
        let mut own = Vec::new();
        let mut sets: Vec<i32> = Vec::new();
        for &component in &order {
            own.clear();
            sets.clear();
            for member in graph.members(component) {
                work.tick()?;
                if is_target.has(member) {
                    held.room(&mut own, 1)?;
                    own.push(member);
                }
                for &target in self.model.step(member) {
                    if cut_at(cut, target) || !cone.marks.has(target) {
                        continue;
                    }
                    let child = graph.of(target);
                    if child != component {
                        let known = below.get(child);
                        if known != ABSENT && !sets.contains(&known) {
                            held.room(&mut sets, 1)?;
                            sets.push(known);
                        }
                    }
                }
            }
            own.sort_unstable();
            let set = if sets.contains(&MANY) {
                MANY
            } else if let [only] = sets[..]
                && own
                    .iter()
                    .all(|target| below.sets[only as usize].binary_search(target).is_ok())
            {
                only
            } else if !own.is_empty() || !sets.is_empty() {
                let cost = own.len()
                    + sets
                        .iter()
                        .map(|&set| below.sets[set as usize].len())
                        .sum::<usize>();
                work.steps(cost)?;
                if cost as i64 > budget {
                    MANY
                } else {
                    budget -= cost as i64;
                    below.held.room(&mut below.sets, 1)?;
                    below.held.add(cost * size_of::<i32>())?;
                    let mut union = Vec::with_capacity(cost);
                    union.extend_from_slice(&own);
                    for &set in &sets {
                        union.extend_from_slice(&below.sets[set as usize]);
                    }
                    union.sort_unstable();
                    union.dedup();
                    below.sets.push(union);
                    (below.sets.len() - 1) as i32
                }
            } else {
                ABSENT
            };
            below.set(component, set);
        }
        Ok(below)
    }

    fn collect(&self, side: &Side, root: i32, scratch: &mut Scratch, work: &mut Work) -> Done<()> {
        let known = side.below.get(side.graph.of(root));
        if known != MANY {
            return side.below.add_to(known, &mut scratch.found);
        }
        scratch.stack.clear();
        scratch.held.room(&mut scratch.stack, 1)?;
        scratch.stack.push(root);
        while let Some(node) = scratch.stack.pop() {
            if scratch.seen.has(node) {
                continue;
            }
            scratch.seen.mark(node);
            work.steps(1)?;
            if scratch.is_target.has(node) {
                scratch.found.add(node)?;
            }
            let set = side.below.get(side.graph.of(node));
            if set != MANY && node != root {
                side.below.add_to(set, &mut scratch.found)?;
                continue;
            }
            for &child in self.model.step(node) {
                if side.cone.marks.has(child)
                    && !cut_at(side.cut, child)
                    && !scratch.seen.has(child)
                {
                    scratch.held.room(&mut scratch.stack, 1)?;
                    scratch.stack.push(child);
                }
            }
        }
        Ok(())
    }
}

impl HeapBytes for Lists {
    fn heap_bytes(&self) -> usize {
        self.start.heap_bytes() + self.targets.heap_bytes()
    }
}

impl HeapBytes for Components {
    fn heap_bytes(&self) -> usize {
        self.of.heap_bytes() + self.members.heap_bytes()
    }
}

impl HeapBytes for Replace {
    fn heap_bytes(&self) -> usize {
        self.0.heap_bytes()
    }
}

impl HeapBytes for Hits {
    fn heap_bytes(&self) -> usize {
        self.identities.heap_bytes() + self.start.heap_bytes() + self.targets.heap_bytes()
    }
}
