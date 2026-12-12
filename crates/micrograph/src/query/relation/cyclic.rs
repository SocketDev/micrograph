use std::collections::hash_map::Entry;

use rustc_hash::FxHashMap as FxMap;

use super::Relation;
use crate::query::hits::Lists;
use crate::query::subjects::{charge_sort, sorted_unique};
use crate::util::bytes::HeapBytes;
use crate::work::{Done, Held, Ticket, Work};

/// One item of `components` (query language §4.4): a strongly connected component of the
/// sources' graphs with a cycle.
pub enum Cyclic {
    /// In each read, the states of these nodes.
    Within { reads: Vec<i32>, nodes: Vec<i32> },
    /// States `(read, node)` of several reads, joined by crossings.
    Across { states: Vec<(i32, i32)> },
}

impl Cyclic {
    fn size(&self) -> usize {
        match self {
            Cyclic::Within { nodes, .. } => nodes.len(),
            Cyclic::Across { states } => states.len(),
        }
    }

    fn first(&self) -> (i32, i32) {
        match self {
            Cyclic::Within { reads, nodes } => (reads[0], nodes[0]),
            Cyclic::Across { states } => states[0],
        }
    }
}

impl HeapBytes for Cyclic {
    fn heap_bytes(&self) -> usize {
        match self {
            Cyclic::Within { reads, nodes } => reads.heap_bytes() + nodes.heap_bytes(),
            Cyclic::Across { states } => states.heap_bytes(),
        }
    }
}

const INT: usize = size_of::<i32>();

// Against the edges that keep a read: per state, the states before it, and the reads that
// enter it at a root state or by a crossing.
struct Entering {
    before: Lists,
    reads: Lists,
}

impl Relation {
    /// §4.4's `components`: the strongly connected components of the sources' graphs as one
    /// with more than one state or an edge from a state to itself.
    // A shared component stands for one per read that reaches it; one with a crossing inside
    // holds only states of a source's own class, whose read is that source (`Reading::read`).
    pub fn cyclic(&self, work: &mut Work) -> Done<Held<Cyclic>> {
        let mut found = Held::new(work);
        let mut within: FxMap<Vec<i32>, Vec<i32>> = FxMap::default();
        let mut grouping = work.ticket();
        let mut search: Option<Search> = None;
        for component in 0..self.components.members.count() {
            work.one()?;
            if !self.hit[component] {
                continue;
            }
            let members = self.components.members.of(component as i32);
            work.steps(members.len())?;
            let cyclic = match members {
                [one] => {
                    let next = self.edges.of(*one);
                    work.steps(next.len())?;
                    next.contains(one)
                }
                _ => true,
            };
            if !cyclic {
                continue;
            }
            let own = |state: i32| self.own[state as usize];
            let first = own(members[0]);
            let (reads, listed) = if members.iter().all(|&state| own(state) == first) {
                if first == -1 {
                    let search = match &mut search {
                        Some(search) => search,
                        none => none.insert(Search::new(self, &mut grouping, work)?),
                    };
                    search.reads(members, work)?
                } else {
                    let mut listed = work.ticket();
                    let mut reads = Vec::new();
                    listed.room(&mut reads, 1)?;
                    reads.push(first);
                    (reads, listed)
                }
            } else if members.iter().all(|&state| own(state) != -1) {
                charge_sort(members.len(), work)?;
                found.push_with(size_of_val(members) * 2, || {
                    let mut states: Vec<(i32, i32)> = members
                        .iter()
                        .map(|&state| (own(state), self.nodes[state as usize]))
                        .collect();
                    states.sort_unstable();
                    Cyclic::Across { states }
                })?;
                continue;
            } else {
                return crate::work::error("A component joins shared states with a source's own");
            };
            charge_sort(members.len(), work)?;
            let keyed = work.take(size_of_val(members))?;
            let nodes = sorted_unique(members.iter().map(|&state| self.nodes[state as usize]));
            grouping.room(&mut within, 1)?;
            let joined = match within.entry(nodes) {
                Entry::Occupied(joined) => joined.into_mut(),
                Entry::Vacant(vacant) => {
                    grouping.join(keyed);
                    vacant.insert(Vec::new())
                }
            };
            grouping.room(joined, reads.len())?;
            joined.extend(reads);
            drop(listed);
        }
        for (nodes, mut reads) in within {
            work.steps(nodes.len() + reads.len())?;
            charge_sort(reads.len(), work)?;
            reads.sort_unstable();
            reads.dedup();
            let item = Cyclic::Within { reads, nodes };
            let bytes = item.heap_bytes();
            grouping.release(bytes);
            found.push_with(bytes, || item)?;
        }
        drop(grouping);
        charge_sort(found.len(), work)?;
        found.sort_unstable_by_key(|item| (std::cmp::Reverse(item.size()), item.first()));
        Ok(found)
    }
}

struct Search {
    entering: Entering,
    seen: Vec<u32>,
    epoch: u32,
    walk: Vec<i32>,
}

impl Search {
    fn new(relation: &Relation, held: &mut Ticket, work: &mut Work) -> Done<Search> {
        let size = relation.nodes.len();
        let total = relation.edges.targets.len();
        work.steps(relation.roots.len())?;
        let rooted: usize = relation.roots.iter().map(|(_, roots)| roots.len()).sum();
        work.steps(3 * size + 2 * total + 2 * rooted)?;
        held.add((4 * (size + 1) + total + rooted + 2 * size) * INT)?;
        let mut before = Grouping::new(size);
        let mut reads = Grouping::new(size);
        for state in 0..size {
            let start = relation.edges.start[state] as usize;
            for (at, &to) in relation.edges.of(state as i32).iter().enumerate() {
                match relation.enters[start + at] {
                    -1 => before.count(to),
                    _ => reads.count(to),
                }
            }
        }
        for &(_, root) in relation.roots.iter().flat_map(|(_, roots)| roots) {
            reads.count(root);
        }
        before.place();
        reads.place();
        for state in 0..size {
            let start = relation.edges.start[state] as usize;
            for (at, &to) in relation.edges.of(state as i32).iter().enumerate() {
                match relation.enters[start + at] {
                    -1 => before.put(to, state as i32),
                    read => reads.put(to, read),
                }
            }
        }
        for &(read, root) in relation.roots.iter().flat_map(|(_, roots)| roots) {
            reads.put(root, read);
        }
        let entering = Entering {
            before: before.done(),
            reads: reads.done(),
        };
        held.release(2 * (size + 1) * INT);
        Ok(Search {
            entering,
            seen: vec![0; size],
            epoch: 0,
            walk: Vec::with_capacity(size),
        })
    }

    // A crossing names the read it enters; other edges keep the read.
    fn reads(&mut self, members: &[i32], work: &mut Work) -> Done<(Vec<i32>, Ticket)> {
        let mut held = work.ticket();
        self.epoch += 1;
        let epoch = self.epoch;
        for &member in members {
            self.seen[member as usize] = epoch;
            self.walk.push(member);
        }
        let mut reads = Vec::new();
        while let Some(state) = self.walk.pop() {
            let entered = self.entering.reads.of(state);
            let before = self.entering.before.of(state);
            work.steps(1 + entered.len() + before.len())?;
            held.room(&mut reads, entered.len())?;
            reads.extend_from_slice(entered);
            for &from in before {
                if self.seen[from as usize] != epoch {
                    self.seen[from as usize] = epoch;
                    self.walk.push(from);
                }
            }
        }
        charge_sort(reads.len(), work)?;
        Ok((sorted_unique(reads), held))
    }
}

struct Grouping {
    start: Vec<i32>,
    fill: Vec<i32>,
    targets: Vec<i32>,
}

impl Grouping {
    fn new(keys: usize) -> Grouping {
        Grouping {
            start: vec![0; keys + 1],
            fill: Vec::new(),
            targets: Vec::new(),
        }
    }

    fn count(&mut self, key: i32) {
        self.start[key as usize + 1] += 1;
    }

    fn place(&mut self) {
        for at in 1..self.start.len() {
            self.start[at] += self.start[at - 1];
        }
        self.fill = self.start.clone();
        self.targets = vec![0; *self.start.last().unwrap_or(&0) as usize];
    }

    fn put(&mut self, key: i32, value: i32) {
        let slot = &mut self.fill[key as usize];
        self.targets[*slot as usize] = value;
        *slot += 1;
    }

    fn done(self) -> Lists {
        Lists {
            start: self.start,
            targets: self.targets,
        }
    }
}
