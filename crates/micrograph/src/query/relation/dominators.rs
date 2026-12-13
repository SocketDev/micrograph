use rustc_hash::FxHashMap as FxMap;

use super::depth::grouped;
use super::{Chain, Chained, Listing, NONE, Relation};
use crate::query::hits::Lists;
use crate::query::subjects::charge_sort;
use crate::util::bytes::{HeapBytes, table_bytes_for};
use crate::work::{Done, Ticket, Work};

const INT: usize = size_of::<u32>();

pub type Dominated = (Option<i32>, i32);

// §1 enters a read at all its roots at once, so a vertex put before them, its entry, dominates
// the read, and a state of it dominates within it what it does from the entry. Each read is
// searched apart, and only its entry and the states above its crossings join the graph that
// orders the reads.

// Numbered in depth-first order from vertex 0, as Lengauer and Tarjan's steps 2 to 4 need.
struct Flow {
    parent: Vec<u32>,
    before: Lists,
    _held: Ticket,
}

struct Reads {
    slot: FxMap<i32, u32>,
    read: Vec<i32>,
    roots: Vec<(u32, u32)>,
    states: Vec<i32>,
    entry: Vec<u32>,
    held: Ticket,
}

// Vertex 0, each read's entry as `(read, -1)`, and the states above a read's crossings, with
// edges from a state to those it immediately dominates within its read and to the entries its
// crossings reach.
struct Entries {
    of: Vec<(i32, i32)>,
    edges: Vec<(u32, u32)>,
    kept: FxMap<(i32, i32), u32>,
    held: Ticket,
}

struct Local {
    id: Vec<u32>,
    states: Vec<i32>,
    parent: Vec<u32>,
    edges: Vec<(u32, u32)>,
    walk: Vec<(u32, usize)>,
    exits: Vec<(u32, i32, i32)>,
    held: Ticket,
}

struct Graph {
    reads: Reads,
    entries: Entries,
    targeted: Vec<usize>,
    _held: Ticket,
}

struct Anchored {
    anchors: Vec<Anchor>,
    reached: Vec<u32>,
    path: Vec<i32>,
    held: Ticket,
}

#[derive(Clone, Copy)]
enum Anchor {
    Unreached,
    At(u32),
    // Only one read holds the target: its states up to a kept vertex, nearest first.
    Below {
        read: i32,
        path: (u32, u32),
        at: u32,
    },
}

impl Relation {
    /// §4.4's `dominators`: per target, and per source with `by_source`, the states other than
    /// the target's that every path to it passes, nearest first, as chains (§6).
    pub fn dominators(&self, by_source: bool, work: &mut Work) -> Done<Chained<Dominated>> {
        let (target_of, _target_of) = self.target_of(work)?;
        let mut listing = Listing::new(0, false, work)?;
        let mut local = Local::new(self.nodes.len(), work)?;
        let mut anchored = Anchored::new(self.targets.len(), work)?;
        let scratch = (&mut local, &mut anchored);
        if by_source {
            let (local, anchored) = scratch;
            for (source, roots) in &self.roots {
                let scratch = (&mut *local, &mut *anchored);
                self.dominated(
                    Some(*source),
                    roots,
                    &target_of,
                    scratch,
                    &mut listing,
                    work,
                )?;
            }
        } else {
            let all: usize = self.roots.iter().map(|(_, roots)| roots.len()).sum();
            work.steps(self.roots.len() + all)?;
            let _roots = work.take(all * size_of::<(i32, i32)>())?;
            let mut roots: Vec<(i32, i32)> = Vec::with_capacity(all);
            roots.extend(
                self.roots
                    .iter()
                    .flat_map(|(_, roots)| roots.iter().copied()),
            );
            self.dominated(None, &roots, &target_of, scratch, &mut listing, work)?;
        }
        listing.chained(work)
    }

    fn target_of(&self, work: &mut Work) -> Done<(Vec<u32>, Ticket)> {
        let size = self.nodes.len();
        work.steps(self.targets.len() + size)?;
        let mut held = work.take(table_bytes_for::<(i32, u32)>(self.targets.len()))?;
        let index: FxMap<i32, u32> = self.targets.iter().copied().zip(0..).collect();
        held.add(size * INT)?;
        let target_of = self
            .nodes
            .iter()
            .map(|node| index.get(node).copied().unwrap_or(NONE))
            .collect();
        drop(index);
        held.shrink(size * INT);
        Ok((target_of, held))
    }

    fn dominated(
        &self,
        source: Option<i32>,
        roots: &[(i32, i32)],
        target_of: &[u32],
        (local, anchored): (&mut Local, &mut Anchored),
        listing: &mut Listing<Dominated>,
        work: &mut Work,
    ) -> Done<()> {
        let graph = self.entered(roots, target_of, local, work)?;
        let (above, _tree) = tree(graph.entries.of.len(), &graph.entries.edges, work)?;
        let ancestry = Ancestry::new(&above, work)?;
        self.anchored(&graph, &ancestry, target_of, (local, &mut *anchored), work)?;
        drop(ancestry);
        let entries = (graph.entries.of.as_slice(), above.as_slice());
        self.listed((source, listing), anchored, entries, target_of, work)
    }

    fn entered(
        &self,
        roots: &[(i32, i32)],
        target_of: &[u32],
        local: &mut Local,
        work: &mut Work,
    ) -> Done<Graph> {
        let mut reads = Reads::new(work);
        let mut entries = Entries::new(work)?;
        let mut sourced = Vec::new();
        let mut holding = work.ticket();
        work.steps(roots.len())?;
        for &(read, state) in roots {
            if self.on_path(state) {
                holding.room(&mut sourced, 1)?;
                sourced.push((read, state));
            }
        }
        charge_sort(sourced.len(), work)?;
        sourced.sort_unstable();
        sourced.dedup();
        let mut states = Vec::new();
        for group in sourced.chunk_by(|a, b| a.0 == b.0) {
            holding.room(&mut states, group.len())?;
            states.clear();
            states.extend(group.iter().map(|&(_, state)| state));
            let entry = reads.enter(group[0].0, &states, &mut entries, work)?;
            entries.edge(0, entry)?;
        }
        drop((sourced, states, holding));
        let mut targeted = Vec::new();
        let mut marking = work.ticket();
        let mut slot = 0;
        while slot < reads.read.len() {
            let read = reads.read[slot];
            let idom = local.read(self, reads.roots_of(slot), work)?;
            let entry = reads.entry[slot];
            entries.keep((read, entry), local, &idom, &mut reads, work)?;
            work.steps(local.states.len())?;
            let mut states = local.states.iter().skip(1);
            if states.any(|&state| target_of[state as usize] != NONE) {
                marking.room(&mut targeted, 1)?;
                targeted.push(slot);
            }
            slot += 1;
        }
        Ok(Graph {
            reads,
            entries,
            targeted,
            _held: marking,
        })
    }

    // Per target, the nearest common dominator of its states: a kept vertex, or below one the
    // states of the only read that holds the target.
    fn anchored(
        &self,
        graph: &Graph,
        ancestry: &Ancestry,
        target_of: &[u32],
        (local, anchored): (&mut Local, &mut Anchored),
        work: &mut Work,
    ) -> Done<()> {
        let Anchored {
            anchors,
            reached,
            path,
            held,
        } = anchored;
        let mut found: FxMap<u32, u32> = FxMap::default();
        let mut finding = work.ticket();
        for &slot in &graph.targeted {
            let read = graph.reads.read[slot];
            let (idom, _idom) = local.read(self, graph.reads.roots_of(slot), work)?;
            let size = idom.len();
            work.steps(size)?;
            let _lifts = work.take(size * INT)?;
            let mut lift = vec![graph.reads.entry[slot]; size];
            for vertex in 1..size {
                let up = idom[vertex] as usize;
                let state = local.states[vertex];
                lift[vertex] = match graph.entries.kept.get(&(read, state)) {
                    Some(&kept) => kept,
                    None => lift[up],
                };
            }
            let mut within: Option<Ancestry> = None;
            for vertex in 1..size {
                let target = target_of[local.states[vertex] as usize];
                if target == NONE {
                    continue;
                }
                let anchor = &mut anchors[target as usize];
                if let Anchor::At(was) | Anchor::Below { at: was, .. } = *anchor {
                    *anchor = Anchor::At(ancestry.common(was, lift[vertex], work)?);
                    continue;
                }
                let nearest = match found.get(&target) {
                    Some(&at) => {
                        let within = match &mut within {
                            Some(within) => within,
                            None => within.insert(Ancestry::new(&idom, work)?),
                        };
                        within.common(at, vertex as u32, work)?
                    }
                    None => vertex as u32,
                };
                finding.room(&mut found, 1)?;
                found.insert(target, nearest);
            }
            charge_sort(found.len(), work)?;
            let _nearest = work.take(found.len() * size_of::<(u32, u32)>())?;
            let mut nearest: Vec<(u32, u32)> = found.drain().collect();
            nearest.sort_unstable();
            for (target, mut at) in nearest {
                let kept = lift[at as usize];
                let start = path.len() as u32;
                while at != 0 {
                    work.one()?;
                    let state = local.states[at as usize];
                    if graph.entries.kept.contains_key(&(read, state)) {
                        break;
                    }
                    held.room(path, 1)?;
                    path.push(state);
                    at = idom[at as usize];
                }
                let end = path.len() as u32;
                held.room(reached, 1)?;
                reached.push(target);
                anchors[target as usize] = if start == end {
                    Anchor::At(kept)
                } else {
                    Anchor::Below {
                        read,
                        path: (start, end),
                        at: kept,
                    }
                };
            }
        }
        drop((found, finding));
        Ok(())
    }

    fn listed(
        &self,
        (source, listing): (Option<i32>, &mut Listing<Dominated>),
        anchored: &mut Anchored,
        (of, above): (&[(i32, i32)], &[u32]),
        target_of: &[u32],
        work: &mut Work,
    ) -> Done<()> {
        let mut held = work.take(of.len() * INT)?;
        let mut chain_of = vec![NONE; of.len()];
        let mut chained: FxMap<(i32, i32), u32> = FxMap::default();
        let mut climb: Vec<Vertex> = Vec::new();
        charge_sort(anchored.reached.len(), work)?;
        anchored.reached.sort_unstable();
        for &target in &anchored.reached {
            let target = target as usize;
            work.one()?;
            let mut up = match anchored.anchors[target] {
                Anchor::Unreached => continue,
                Anchor::At(at) => Up::new(of, above, &[], 0, at),
                Anchor::Below {
                    read,
                    path: (start, end),
                    at,
                } => Up::new(
                    of,
                    above,
                    &anchored.path[start as usize..end as usize],
                    read,
                    at,
                ),
            };
            let mut nearest = up.next();
            if let Some((_, state, _)) = nearest
                && target_of[state as usize] == target as u32
            {
                nearest = up.next();
            }
            if let Some(nearest) = nearest {
                let mut at = Some(nearest);
                while let Some(vertex) = at
                    && known(&chain_of, &chained, vertex) == NONE
                {
                    work.one()?;
                    held.room(&mut climb, 1)?;
                    climb.push(vertex);
                    at = up.next();
                }
                let mut next = at.map(|vertex| known(&chain_of, &chained, vertex));
                while let Some((read, state, vertex)) = climb.pop() {
                    let chain = Chain::new(read, self.nodes[state as usize], next);
                    let id = listing.chains.id(chain, work)?;
                    match vertex {
                        Some(vertex) => chain_of[vertex as usize] = id,
                        None => {
                            held.room(&mut chained, 1)?;
                            chained.insert((read, state), id);
                        }
                    }
                    next = Some(id);
                }
                listing
                    .chains
                    .path(known(&chain_of, &chained, nearest), 1, work)?;
            }
            listing.close((source, self.targets[target]))?;
        }
        anchored.clear();
        Ok(())
    }
}

fn known(chain_of: &[u32], chained: &FxMap<(i32, i32), u32>, vertex: Vertex) -> u32 {
    match vertex {
        (_, _, Some(vertex)) => chain_of[vertex as usize],
        (read, state, None) => chained.get(&(read, state)).copied().unwrap_or(NONE),
    }
}

type Vertex = (i32, i32, Option<u32>);

// A target's dominators nearest first: the states of `path`, then the kept vertices above `at`.
struct Up<'a> {
    of: &'a [(i32, i32)],
    above: &'a [u32],
    path: std::slice::Iter<'a, i32>,
    read: i32,
    at: u32,
}

impl<'a> Up<'a> {
    fn new(of: &'a [(i32, i32)], above: &'a [u32], path: &'a [i32], read: i32, at: u32) -> Self {
        Up {
            of,
            above,
            path: path.iter(),
            read,
            at,
        }
    }
}

impl Iterator for Up<'_> {
    type Item = Vertex;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(&state) = self.path.next() {
            return Some((self.read, state, None));
        }
        while self.at != 0 {
            let vertex = self.at;
            let (read, state) = self.of[vertex as usize];
            self.at = self.above[vertex as usize];
            if state != -1 {
                return Some((read, state, Some(vertex)));
            }
        }
        None
    }
}

// A tree rooted at vertex 0: spans in a preorder, each holding its descendants', and ancestors
// by powers of two.
struct Ancestry {
    first: Vec<u32>,
    last: Vec<u32>,
    up: Vec<u32>,
    _held: Ticket,
}

impl Ancestry {
    fn new(above: &[u32], work: &mut Work) -> Done<Ancestry> {
        let size = above.len();
        work.steps(size)?;
        let mut held = work.take(4 * size * INT)?;
        let children = above.iter().enumerate().skip(1);
        let by_parent = || children.clone().map(|(at, &up)| (up as usize, at as i32));
        let below = grouped((size, size.saturating_sub(1)), by_parent, &mut held, work)?;
        let mut first = vec![0u32; size];
        let mut last = vec![0u32; size];
        let mut walk: Vec<(u32, u32)> = Vec::with_capacity(size);
        walk.push((0, 0));
        let (mut at, mut deepest) = (0, 0);
        while let Some(top) = walk.last_mut() {
            let (vertex, next) = *top;
            let Some(&child) = below.of(vertex as i32).get(next as usize) else {
                last[vertex as usize] = at;
                walk.pop();
                continue;
            };
            top.1 += 1;
            at += 1;
            first[child as usize] = at;
            walk.push((child as u32, 0));
            deepest = deepest.max(walk.len());
        }
        drop((below, walk));
        let levels = (usize::BITS - deepest.leading_zeros()) as usize;
        work.steps(levels * size)?;
        held.resize((2 + levels) * size * INT)?;
        let mut up = Vec::with_capacity(levels * size);
        up.extend_from_slice(above);
        for level in 1..levels {
            let below = (level - 1) * size;
            for vertex in 0..size {
                let half = up[below + vertex] as usize;
                up.push(up[below + half]);
            }
        }
        Ok(Ancestry {
            first,
            last,
            up,
            _held: held,
        })
    }

    fn holds(&self, above: u32, below: u32) -> bool {
        let (above, below) = (above as usize, below as usize);
        self.first[above] <= self.first[below] && self.last[below] <= self.last[above]
    }

    fn common(&self, mut at: u32, of: u32, work: &mut Work) -> Done<u32> {
        work.one()?;
        if self.holds(at, of) {
            return Ok(at);
        }
        let size = self.first.len();
        for level in (0..self.up.len() / size).rev() {
            work.one()?;
            let up = self.up[level * size + at as usize];
            if !self.holds(up, of) {
                at = up;
            }
        }
        Ok(self.up[at as usize])
    }
}

impl Anchored {
    fn new(targets: usize, work: &mut Work) -> Done<Anchored> {
        let held = work.take(targets * size_of::<Anchor>())?;
        Ok(Anchored {
            anchors: vec![Anchor::Unreached; targets],
            reached: Vec::new(),
            path: Vec::new(),
            held,
        })
    }

    fn clear(&mut self) {
        for &target in &self.reached {
            self.anchors[target as usize] = Anchor::Unreached;
        }
        self.reached.clear();
        self.path.clear();
    }
}

impl Reads {
    fn new(work: &mut Work) -> Reads {
        Reads {
            slot: FxMap::default(),
            read: Vec::new(),
            roots: Vec::new(),
            states: Vec::new(),
            entry: Vec::new(),
            held: work.ticket(),
        }
    }

    fn roots_of(&self, slot: usize) -> &[i32] {
        let (start, len) = self.roots[slot];
        &self.states[start as usize..(start + len) as usize]
    }

    fn enter(
        &mut self,
        read: i32,
        states: &[i32],
        entries: &mut Entries,
        work: &mut Work,
    ) -> Done<u32> {
        work.steps(states.len())?;
        if let Some(&slot) = self.slot.get(&read) {
            if self.roots_of(slot as usize) != states {
                return crate::work::error("A read is entered at different states");
            }
            return Ok(self.entry[slot as usize]);
        }
        let entry = entries.vertex((read, -1))?;
        let slot = self.read.len() as u32;
        self.held.room(&mut self.slot, 1)?;
        self.slot.insert(read, slot);
        self.held.room(&mut self.read, 1)?;
        self.read.push(read);
        self.held.room(&mut self.roots, 1)?;
        self.roots
            .push((self.states.len() as u32, states.len() as u32));
        self.held.room(&mut self.states, states.len())?;
        self.states.extend_from_slice(states);
        self.held.room(&mut self.entry, 1)?;
        self.entry.push(entry);
        Ok(entry)
    }
}

impl Entries {
    fn new(work: &mut Work) -> Done<Entries> {
        let mut entries = Entries {
            of: Vec::new(),
            edges: Vec::new(),
            kept: FxMap::default(),
            held: work.ticket(),
        };
        entries.vertex((-1, -1))?;
        Ok(entries)
    }

    fn vertex(&mut self, of: (i32, i32)) -> Done<u32> {
        let id = self.of.len() as u32;
        if id == NONE {
            return crate::work::error("More states than an index can name");
        }
        self.held.room(&mut self.of, 1)?;
        self.of.push(of);
        Ok(id)
    }

    fn edge(&mut self, from: u32, to: u32) -> Done<()> {
        self.held.room(&mut self.edges, 1)?;
        self.edges.push((from, to));
        Ok(())
    }

    fn keep(
        &mut self,
        (read, entry): (i32, u32),
        local: &mut Local,
        (idom, _idom): &(Vec<u32>, Ticket),
        reads: &mut Reads,
        work: &mut Work,
    ) -> Done<()> {
        let size = idom.len();
        work.steps(size + local.exits.len())?;
        let _marks = work.take(size * INT)?;
        let mut vertex_of = vec![NONE; size];
        vertex_of[0] = entry;
        for &(from, _, _) in &local.exits {
            let mut at = from;
            while at != 0 && vertex_of[at as usize] == NONE {
                work.one()?;
                vertex_of[at as usize] = 0;
                at = idom[at as usize];
            }
        }
        for at in 1..size {
            if vertex_of[at] == 0 {
                let state = local.states[at];
                let vertex = self.vertex((read, state))?;
                self.held.room(&mut self.kept, 1)?;
                self.kept.insert((read, state), vertex);
                vertex_of[at] = vertex;
                self.edge(vertex_of[idom[at] as usize], vertex)?;
            }
        }
        charge_sort(local.exits.len(), work)?;
        local.exits.sort_unstable();
        local.exits.dedup();
        let mut states = Vec::new();
        let mut holding = work.ticket();
        for group in local.exits.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
            let (from, entered, _) = group[0];
            holding.room(&mut states, group.len())?;
            states.clear();
            states.extend(group.iter().map(|&(_, _, to)| to));
            let to = reads.enter(entered, &states, self, work)?;
            self.edge(vertex_of[from as usize], to)?;
        }
        Ok(())
    }
}

impl Local {
    fn new(size: usize, work: &mut Work) -> Done<Local> {
        let held = work.take(size * INT)?;
        Ok(Local {
            id: vec![NONE; size],
            states: Vec::new(),
            parent: Vec::new(),
            edges: Vec::new(),
            walk: Vec::new(),
            exits: Vec::new(),
            held,
        })
    }

    // Lengauer and Tarjan's step 1 from a read's entry, which leads to `roots`, the search's stack
    // in place of their recursion; crossings end it, kept in `exits`.
    fn read(
        &mut self,
        relation: &Relation,
        roots: &[i32],
        work: &mut Work,
    ) -> Done<(Vec<u32>, Ticket)> {
        for &state in self.states.iter().skip(1) {
            self.id[state as usize] = NONE;
        }
        self.states.clear();
        self.parent.clear();
        self.edges.clear();
        self.exits.clear();
        self.number(NONE, -1)?;
        for &root in roots {
            work.one()?;
            self.reach(0, root)?;
            while let Some(top) = self.walk.last_mut() {
                let (vertex, at) = *top;
                let state = self.states[vertex as usize];
                let next = relation.edges.of(state);
                let Some(&to) = next.get(at) else {
                    self.walk.pop();
                    continue;
                };
                top.1 += 1;
                work.one()?;
                if !relation.on_path(to) {
                    continue;
                }
                let edge = relation.edges.start[state as usize] as usize + at;
                match relation.enters[edge] {
                    -1 => self.reach(vertex, to)?,
                    entered => {
                        self.held.room(&mut self.exits, 1)?;
                        self.exits.push((vertex, entered, to));
                    }
                }
            }
        }
        let flow = flow(&self.parent, &self.edges, work)?;
        idoms(&flow, work)
    }

    fn reach(&mut self, from: u32, state: i32) -> Done<()> {
        let to = match self.id[state as usize] {
            NONE => {
                let to = self.number(from, state)?;
                self.id[state as usize] = to;
                self.held.room(&mut self.walk, 1)?;
                self.walk.push((to, 0));
                to
            }
            to => to,
        };
        self.held.room(&mut self.edges, 1)?;
        self.edges.push((from, to));
        Ok(())
    }

    fn number(&mut self, parent: u32, state: i32) -> Done<u32> {
        let id = self.states.len() as u32;
        if id == NONE {
            return crate::work::error("More states than an index can name");
        }
        self.held.room(&mut self.states, 1)?;
        self.held.room(&mut self.parent, 1)?;
        self.states.push(state);
        self.parent.push(parent);
        Ok(id)
    }
}

fn flow(parent: &[u32], edges: &[(u32, u32)], work: &mut Work) -> Done<Flow> {
    let size = parent.len();
    let mut held = work.take(size * INT)?;
    let by_target = || edges.iter().map(|&(from, to)| (to as usize, from as i32));
    let before = grouped((size, edges.len()), by_target, &mut held, work)?;
    Ok(Flow {
        parent: parent.to_vec(),
        before,
        _held: held,
    })
}

// Per vertex, its immediate dominator from vertex 0, which reaches every vertex.
fn tree(size: usize, edges: &[(u32, u32)], work: &mut Work) -> Done<(Vec<u32>, Ticket)> {
    let mut held = work.take(3 * size * INT)?;
    let by_source = || edges.iter().map(|&(from, to)| (from as usize, to as i32));
    let next = grouped((size, edges.len()), by_source, &mut held, work)?;
    let mut number = vec![NONE; size];
    let mut order: Vec<u32> = Vec::with_capacity(size);
    let mut parent: Vec<u32> = Vec::with_capacity(size);
    let mut walk: Vec<(u32, usize)> = Vec::new();
    number[0] = 0;
    order.push(0);
    parent.push(NONE);
    walk.push((0, 0));
    let mut numbered: Vec<(u32, u32)> = Vec::new();
    while let Some(top) = walk.last_mut() {
        let (vertex, at) = *top;
        let Some(&to) = next.of(vertex as i32).get(at) else {
            walk.pop();
            continue;
        };
        top.1 += 1;
        work.one()?;
        let from = number[vertex as usize];
        if number[to as usize] == NONE {
            number[to as usize] = order.len() as u32;
            parent.push(from);
            order.push(to as u32);
            held.room(&mut walk, 1)?;
            walk.push((to as u32, 0));
        }
        held.room(&mut numbered, 1)?;
        numbered.push((from, number[to as usize]));
    }
    drop((next, walk));
    if order.len() != size {
        return crate::work::error("An entry no source reaches");
    }
    let flow = flow(&parent, &numbered, work)?;
    drop((parent, numbered));
    let (idom, _idom) = idoms(&flow, work)?;
    drop(flow);
    let mut above = vec![0u32; size];
    for (at, &vertex) in order.iter().enumerate().skip(1) {
        above[vertex as usize] = order[idom[at] as usize];
    }
    drop((order, number, idom));
    held.resize(above.heap_bytes())?;
    Ok((above, held))
}

// Lengauer and Tarjan's steps 2 to 4 with §4's simple LINK and EVAL: per vertex, its immediate
// dominator by number, 0 for vertex 0.
fn idoms(flow: &Flow, work: &mut Work) -> Done<(Vec<u32>, Ticket)> {
    let size = flow.parent.len();
    work.steps(size)?;
    let mut held = work.take(7 * size * INT)?;
    let mut semi: Vec<u32> = (0..size as u32).collect();
    let mut label = semi.clone();
    let mut ancestor = vec![NONE; size];
    let mut idom = vec![0u32; size];
    let mut bucket = vec![NONE; size];
    let mut next_in = vec![NONE; size];
    let mut path: Vec<u32> = Vec::with_capacity(size);
    for w in (1..size).rev() {
        let before = flow.before.of(w as i32);
        work.steps(1 + before.len())?;
        for &v in before {
            let u = eval(v as u32, &mut ancestor, &mut label, &semi, &mut path, work)?;
            semi[w] = semi[w].min(semi[u as usize]);
        }
        let dominated = semi[w] as usize;
        next_in[w] = bucket[dominated];
        bucket[dominated] = w as u32;
        let parent = flow.parent[w];
        ancestor[w] = parent;
        let mut v = std::mem::replace(&mut bucket[parent as usize], NONE);
        while v != NONE {
            work.one()?;
            let u = eval(v, &mut ancestor, &mut label, &semi, &mut path, work)?;
            idom[v as usize] = if semi[u as usize] < semi[v as usize] {
                u
            } else {
                parent
            };
            v = next_in[v as usize];
        }
    }
    work.steps(size)?;
    for w in 1..size {
        if idom[w] != semi[w] {
            idom[w] = idom[idom[w] as usize];
        }
    }
    drop((semi, label, ancestor, bucket, next_in, path));
    held.shrink(idom.heap_bytes());
    Ok((idom, held))
}

fn eval(
    v: u32,
    ancestor: &mut [u32],
    label: &mut [u32],
    semi: &[u32],
    path: &mut Vec<u32>,
    work: &mut Work,
) -> Done<u32> {
    if ancestor[v as usize] == NONE {
        return Ok(v);
    }
    let mut at = v;
    while ancestor[ancestor[at as usize] as usize] != NONE {
        work.one()?;
        path.push(at);
        at = ancestor[at as usize];
    }
    while let Some(at) = path.pop() {
        let (at, up) = (at as usize, ancestor[at as usize] as usize);
        if semi[label[up] as usize] < semi[label[at] as usize] {
            label[at] = label[up];
        }
        ancestor[at] = ancestor[up];
    }
    Ok(label[v as usize])
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use super::{Chain, Relation};
    use crate::graph::records::Records;
    use crate::query::members::Entry;
    use crate::query::model::Model;
    use crate::query::relation::{Bounds, Reading};
    use crate::spec::Spec;
    use crate::testing::{LINES, ROUTES, Random};
    use crate::work::unmetered;

    fn listed(items: &[usize]) -> String {
        let items: Vec<String> = items.iter().map(usize::to_string).collect();
        items.join(",")
    }

    type State = (i32, i32);

    // The General Step Lengauer and Tarjan recount: what the roots reach avoiding a state.
    fn avoiding(relation: &Relation, roots: &[State], avoided: Option<State>) -> BTreeSet<State> {
        let mut seen = BTreeSet::new();
        let mut walk: Vec<State> = roots.to_vec();
        while let Some(state) = walk.pop() {
            if Some(state) != avoided && seen.insert(state) {
                walk.extend(
                    relation
                        .next(state.0, state.1)
                        .map(|(_, to, read)| (read, to)),
                );
            }
        }
        seen
    }

    fn expected(relation: &Relation, roots: &[State], target: i32) -> Option<Vec<State>> {
        let of_target = |&(_, state): &State| relation.nodes[state as usize] == target;
        let reached = avoiding(relation, roots, None);
        if !reached.iter().any(of_target) {
            return None;
        }
        let dominates = |by: State, of: &dyn Fn(&State) -> bool| {
            !avoiding(relation, roots, Some(by)).iter().any(of)
        };
        let dominators: Vec<State> = reached
            .iter()
            .copied()
            .filter(|state| !of_target(state) && dominates(*state, &of_target))
            .collect();
        let mut ranked: Vec<(usize, State)> = dominators
            .iter()
            .map(|&state| {
                let above = dominators
                    .iter()
                    .filter(|&&by| by != state && dominates(by, &|at| *at == state))
                    .count();
                (above, state)
            })
            .collect();
        ranked.sort_unstable_by_key(|&(above, _)| std::cmp::Reverse(above));
        let named = |(read, state): State| (read, relation.nodes[state as usize]);
        Some(ranked.into_iter().map(|(_, state)| named(state)).collect())
    }

    fn same(relation: &Relation, targets: &[i32], document: &str) {
        for by_source in [false, true] {
            let found = relation
                .dominators(by_source, &mut unmetered())
                .expect("dominators");
            let parts: Vec<(Option<i32>, Vec<State>)> = if by_source {
                let roots = relation.roots.iter();
                roots
                    .map(|(source, roots)| (Some(*source), roots.clone()))
                    .collect()
            } else {
                vec![(
                    None,
                    relation
                        .roots
                        .iter()
                        .flat_map(|(_, roots)| roots.clone())
                        .collect(),
                )]
            };
            let expected: Vec<_> = parts
                .iter()
                .flat_map(|(source, roots)| {
                    targets.iter().filter_map(|&target| {
                        expected(relation, roots, target).map(|found| (*source, target, found))
                    })
                })
                .collect();
            let mut chains = Vec::new();
            let mut actual = Vec::new();
            for at in 0..found.items.len() {
                let (&(source, target), listed, nearest) = found.item(at);
                chains.extend_from_slice(listed);
                let mut states = Vec::new();
                let mut chain = nearest.first().copied();
                while let Some(id) = chain {
                    let at: &Chain = &chains[id as usize];
                    states.push((at.read, at.node));
                    chain = at.next();
                }
                actual.push((source, target, states));
            }
            assert_eq!(actual, expected, "{document} by source {by_source}");
        }
    }

    #[test]
    fn finds_what_every_path_passes() {
        let spec = Arc::new(Spec::compile(ROUTES).expect("spec"));
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        for _ in 0..300 {
            let stops = 2 + random.index(8);
            let next: Vec<String> = (0..stops)
                .map(|_| {
                    let mut next: Vec<usize> =
                        (0..random.index(4)).map(|_| random.index(stops)).collect();
                    next.sort_unstable();
                    next.dedup();
                    if next.is_empty() {
                        "{}".to_string()
                    } else {
                        format!(r#"{{"n":[{}]}}"#, listed(&next))
                    }
                })
                .collect();
            let routes: Vec<String> = (0..1 + random.index(3))
                .map(|_| {
                    let mut starts: Vec<usize> = (0..1 + random.index(2))
                        .map(|_| random.index(stops))
                        .collect();
                    starts.sort_unstable();
                    starts.dedup();
                    format!(r#"{{"s":[{}]}}"#, listed(&starts))
                })
                .collect();
            let document = format!(
                r#"{{"spec":"routes","version":1,"s":[{}],"r":[{}]}}"#,
                next.join(","),
                routes.join(",")
            );
            let records = Records::parse(&spec, document.as_bytes()).expect("records");
            let model = Model::testing(&spec, "route", records);
            let from = spec.walks[model.walk].from;
            let sources: Vec<i32> = (0..routes.len()).map(|at| (stops + at) as i32).collect();
            let targets: Vec<i32> = (0..stops as i32).filter(|_| random.index(3) != 0).collect();
            let mut work = unmetered();
            let (reading, _held) =
                Reading::read(&model, from, &sources, Bounds::default(), &mut work).expect("read");
            let relation =
                Relation::build(Arc::new(reading), &targets, &[], &mut work).expect("build");
            same(&relation, &targets, &document);
        }
    }

    #[test]
    fn finds_what_every_path_passes_across_crossings() {
        let spec = Arc::new(Spec::compile(LINES).expect("spec"));
        let mut random = Random(0x2545_f491_4f6c_dd1d);
        for _ in 0..400 {
            let stops = 2 + random.index(8);
            let lines = 1 + random.index(2);
            let routes = 1 + random.index(4);
            let next: Vec<String> = (0..stops)
                .map(|_| {
                    let mut next: Vec<usize> =
                        (0..random.index(4)).map(|_| random.index(stops)).collect();
                    next.sort_unstable();
                    next.dedup();
                    let via = random.index(3) == 0;
                    let via = via.then(|| format!(r#""v":{}"#, random.index(lines)));
                    let next = (!next.is_empty()).then(|| format!(r#""n":[{}]"#, listed(&next)));
                    let fields: Vec<String> = next.into_iter().chain(via).collect();
                    format!("{{{}}}", fields.join(","))
                })
                .collect();
            let entered: Vec<String> = (0..lines)
                .map(|_| {
                    let mut routes: Vec<usize> = (0..1 + random.index(3))
                        .map(|_| random.index(routes))
                        .collect();
                    routes.sort_unstable();
                    routes.dedup();
                    format!(r#"{{"r":[{}]}}"#, listed(&routes))
                })
                .collect();
            let starts: Vec<String> = (0..routes)
                .map(|_| {
                    let mut starts: Vec<usize> = (0..1 + random.index(2))
                        .map(|_| random.index(stops))
                        .collect();
                    starts.sort_unstable();
                    starts.dedup();
                    let name = ["a", "b"][random.index(2)];
                    format!(r#"{{"m":"{name}","s":[{}]}}"#, listed(&starts))
                })
                .collect();
            let document = format!(
                r#"{{"spec":"lines","version":1,"s":[{}],"l":[{}],"r":[{}]}}"#,
                next.join(","),
                entered.join(","),
                starts.join(",")
            );
            let records = Records::parse(&spec, document.as_bytes()).expect("records");
            let model = Model::testing(&spec, "route", records);
            let from = spec.walks[model.walk].from;
            let first = (stops + lines) as i32;
            let sources: Vec<i32> = (0..routes as i32).map(|at| first + at).collect();
            let targets: Vec<i32> = (0..stops as i32).filter(|_| random.index(3) != 0).collect();
            let entry = [Entry::All, Entry::Matching][random.index(2)];
            let bounds = Bounds {
                entry: Some(entry),
                ..Bounds::default()
            };
            let mut work = unmetered();
            let (reading, _held) =
                Reading::read(&model, from, &sources, bounds, &mut work).expect("read");
            let relation =
                Relation::build(Arc::new(reading), &targets, &[], &mut work).expect("build");
            same(&relation, &targets, &document);
        }
    }
}
