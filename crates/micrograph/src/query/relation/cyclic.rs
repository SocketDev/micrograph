use std::collections::hash_map::Entry;

use rustc_hash::FxHashMap as FxMap;

use super::Relation;
use crate::query::hits::Lists;
use crate::query::subjects::{charge_sort, sorted_unique};
use crate::util::bytes::HeapBytes;
use crate::util::lists::{has_bit, set_bit};
use crate::work::{Done, Held, Ticket, Work};

/// One item of `components` (query language §4.4): a strongly connected component of the
/// sources' graphs with a cycle, the states of `nodes` in each of `reads`.
pub struct Cyclic {
    pub reads: Vec<i32>,
    pub nodes: Vec<i32>,
}

impl HeapBytes for Cyclic {
    fn heap_bytes(&self) -> usize {
        self.reads.heap_bytes() + self.nodes.heap_bytes()
    }
}

const INT: usize = size_of::<i32>();

const WORD: usize = size_of::<u64>();

// Over the states with a path to a cyclic component: per state, the states before it, and the
// reads with it as a root state.
struct Entering {
    before: Lists,
    reads: Lists,
}

struct Region {
    bits: Vec<u64>,
    before: Vec<u32>,
}

impl Region {
    fn index(&self, state: i32) -> Option<i32> {
        let at = state as usize;
        if !has_bit(&self.bits, at) {
            return None;
        }
        let lower = self.bits[at / 64] & ((1u64 << (at % 64)) - 1);
        Some((self.before[at / 64] + lower.count_ones()) as i32)
    }

    fn states(&self) -> impl Iterator<Item = i32> + '_ {
        self.bits.iter().enumerate().flat_map(|(at, &word)| {
            let mut left = word;
            std::iter::from_fn(move || {
                (left != 0).then(|| {
                    let bit = left.trailing_zeros() as usize;
                    left &= left - 1;
                    (at * 64 + bit) as i32
                })
            })
        })
    }
}

impl Relation {
    /// §4.4's `components`: the strongly connected components of the sources' graphs as one
    /// with more than one state or an edge from a state to itself.
    // States are shared by the reads that reach them, so a component stands for one per read.
    pub fn cyclic(&self, work: &mut Work) -> Done<Held<Cyclic>> {
        let mut found = Held::new(work);
        let mut within: FxMap<Vec<i32>, Vec<i32>> = FxMap::default();
        let mut grouping = work.ticket();
        let count = self.components.members.count();
        let marking = work.take(count.div_ceil(64) * WORD)?;
        let mut cyclic = vec![0u64; count.div_ceil(64)];
        let mut any = false;
        for component in 0..count {
            work.one()?;
            if !self.hit[component] {
                continue;
            }
            let members = self.components.members.of(component as i32);
            work.steps(members.len())?;
            let looped = match members {
                [one] => {
                    let next = self.edges.of(*one);
                    work.steps(next.len())?;
                    next.contains(one)
                }
                _ => true,
            };
            if looped {
                set_bit(&mut cyclic, component);
                any = true;
            }
        }
        if !any {
            return Ok(found);
        }
        let mut search = Search::new(self, &cyclic, work)?;
        work.steps(count)?;
        for component in (0..count).filter(|&component| has_bit(&cyclic, component)) {
            let members = self.components.members.of(component as i32);
            let (reads, listed) = search.reads(members, work)?;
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
            let item = Cyclic { reads, nodes };
            let bytes = item.heap_bytes();
            grouping.release(bytes);
            found.push_with(bytes, || item)?;
        }
        drop((grouping, search, cyclic, marking));
        charge_sort(found.len(), work)?;
        found.sort_unstable_by_key(|item| {
            (
                std::cmp::Reverse(item.nodes.len()),
                (item.reads[0], item.nodes[0]),
            )
        });
        Ok(found)
    }
}

struct Search {
    region: Region,
    entering: Entering,
    seen: Vec<u32>,
    epoch: u32,
    walk: Vec<i32>,
    held: Ticket,
}

impl Search {
    // Only states with a path to a cyclic component lie before one, and components
    // reach only components numbered below them.
    fn new(relation: &Relation, cyclic: &[u64], work: &mut Work) -> Done<Search> {
        let count = relation.components.members.count();
        let size = relation.nodes.len();
        work.steps(count + relation.edges.targets.len())?;
        let mut held = work.take(count.div_ceil(64) * WORD)?;
        let mut reaching = vec![0u64; count.div_ceil(64)];
        for component in 0..count {
            if has_bit(cyclic, component)
                || relation
                    .leaving(component as i32)
                    .any(|to| has_bit(&reaching, to as usize))
            {
                set_bit(&mut reaching, component);
            }
        }
        let words = size.div_ceil(64);
        held.add(words * (WORD + INT))?;
        let mut bits = vec![0u64; words];
        let mut states = 0;
        for component in (0..count).filter(|&component| has_bit(&reaching, component)) {
            let members = relation.components.members.of(component as i32);
            work.steps(members.len())?;
            states += members.len();
            for &member in members {
                set_bit(&mut bits, member as usize);
            }
        }
        work.steps(words)?;
        let mut before = Vec::with_capacity(words);
        let mut below = 0;
        for word in &bits {
            before.push(below);
            below += word.count_ones();
        }
        drop(reaching);
        held.release(count.div_ceil(64) * WORD);
        let region = Region { bits, before };
        work.steps(relation.roots.len())?;
        held.add(2 * (states + 1) * INT)?;
        let mut kept = Grouping::new(states);
        let mut reads = Grouping::new(states);
        work.steps(words)?;
        for state in region.states() {
            work.steps(relation.edges.of(state).len())?;
            for &to in relation.edges.of(state) {
                if let Some(to) = region.index(to) {
                    kept.count(to);
                }
            }
        }
        let rooted = relation.roots.iter().flat_map(|(_, roots)| roots);
        for &(_, root) in rooted.clone() {
            work.one()?;
            if let Some(root) = region.index(root) {
                reads.count(root);
            }
        }
        held.add((2 * (states + 1) + kept.total + reads.total) * INT)?;
        kept.place();
        reads.place();
        work.steps(words)?;
        for (from, state) in region.states().enumerate() {
            work.steps(relation.edges.of(state).len())?;
            for &to in relation.edges.of(state) {
                if let Some(to) = region.index(to) {
                    kept.put(to, from as i32);
                }
            }
        }
        for &(read, root) in rooted {
            work.one()?;
            if let Some(root) = region.index(root) {
                reads.put(root, read);
            }
        }
        let entering = Entering {
            before: kept.done(),
            reads: reads.done(),
        };
        held.release(2 * (states + 1) * INT);
        held.add(states * INT)?;
        Ok(Search {
            region,
            entering,
            seen: vec![0; states],
            epoch: 0,
            walk: Vec::new(),
            held,
        })
    }

    // The reads with a root state before `members`.
    fn reads(&mut self, members: &[i32], work: &mut Work) -> Done<(Vec<i32>, Ticket)> {
        let mut held = work.ticket();
        self.epoch += 1;
        let epoch = self.epoch;
        self.held.room(&mut self.walk, members.len())?;
        for &member in members {
            let Some(member) = self.region.index(member) else {
                return crate::work::error("A cyclic component lies outside its search");
            };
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
                    self.held.room(&mut self.walk, 1)?;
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
    total: usize,
}

impl Grouping {
    fn new(keys: usize) -> Grouping {
        Grouping {
            start: vec![0; keys + 1],
            fill: Vec::new(),
            targets: Vec::new(),
            total: 0,
        }
    }

    fn count(&mut self, key: i32) {
        self.start[key as usize + 1] += 1;
        self.total += 1;
    }

    fn place(&mut self) {
        for at in 1..self.start.len() {
            self.start[at] += self.start[at - 1];
        }
        self.fill = self.start.clone();
        self.targets = vec![0; self.total];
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
