use std::cmp::Ordering;
use std::ops::Range;

use rustc_hash::FxHashSet;

/// Nodes with ordered or set edge lists, ranked by partition refinement.
pub struct Rankable {
    pub size: usize,
    /// Node n's lists are `lists_at[n]..lists_at[n + 1]`.
    pub lists_at: Vec<u32>,
    pub ordered: Vec<bool>,
    /// List l's targets are `targets_at[l]..targets_at[l + 1]`.
    pub targets_at: Vec<u32>,
    /// `!value` for a fixed value, which ranks before every ranked node.
    pub targets: Vec<i32>,
}

impl Rankable {
    pub fn new() -> Self {
        Rankable {
            size: 0,
            lists_at: vec![0],
            ordered: Vec::new(),
            targets_at: vec![0],
            targets: Vec::new(),
        }
    }

    pub fn target(&mut self, target: i32) {
        self.targets.push(target);
    }

    pub fn end_list(&mut self, ordered: bool) {
        self.ordered.push(ordered);
        self.targets_at.push(self.targets.len() as u32);
    }

    pub fn end_node(&mut self) {
        self.lists_at.push(self.ordered.len() as u32);
        self.size += 1;
    }
}

const FIXED: u64 = 1;
const RANKED: u64 = (1 << 31) + 1;

// A split's parts follow the previous split's, up to `end` in `Splits::part_at`.
struct Split {
    id: u32,
    end: u32,
    // The part of the members not compared, if any were not.
    rest: Option<u32>,
}

struct Splits {
    list: Vec<Split>,
    nodes: Vec<u32>,
    // Part p's nodes are `nodes[part_at[p]..part_at[p + 1]]`.
    part_at: Vec<u32>,
}

impl Splits {
    fn new() -> Self {
        Splits {
            list: Vec::new(),
            nodes: Vec::new(),
            part_at: vec![0],
        }
    }

    fn span(&self, parts: Range<usize>) -> &[u32] {
        &self.nodes[self.part_at[parts.start] as usize..self.part_at[parts.end] as usize]
    }

    fn part(&self, at: usize) -> &[u32] {
        self.span(at..at + 1)
    }

    fn open(&self) -> usize {
        self.part_at.len() - 1
    }

    fn end_part(&mut self) {
        self.part_at.push(self.nodes.len() as u32);
    }

    fn end_round(&mut self) {
        self.list.clear();
        self.nodes.clear();
        self.part_at.truncate(1);
    }
}

// Buffers one round's splits reuse, dropped before its splits apply.
#[derive(Default)]
struct Keys {
    keys: Vec<u64>,
    key_at: Vec<usize>,
    sorted: Vec<usize>,
    seen: FxHashSet<u64>,
}

struct State<'a> {
    nodes: &'a Rankable,
    class_of: Vec<u32>,
    class_at: Vec<u32>,
    class_size: Vec<u32>,
    // A class's members are a slice of `members`, those compared this round at its tail.
    member_from: Vec<u32>,
    members: Vec<u32>,
    member_at: Vec<u32>,
    compared: Vec<bool>,
    compared_count: Vec<u32>,
    classes: usize,
    requeued: Vec<u32>,
}

/// Each node's rank, the position of its class: nodes alike by `compare_first`
/// and by their lists' ranks share one.
pub fn rank_in_order(nodes: &Rankable, compare_first: impl Fn(u32, u32) -> Ordering) -> Vec<u32> {
    let (members, starts) = sorted_by(nodes.size, compare_first);
    refine(nodes, members, starts)
}

// Takes the comparator, so keys it owns are freed before refinement.
fn sorted_by(size: usize, compare: impl Fn(u32, u32) -> Ordering) -> (Vec<u32>, Vec<bool>) {
    let mut members: Vec<u32> = (0..size as u32).collect();
    members.sort_unstable_by(|&a, &b| compare(a, b).then(a.cmp(&b)));
    let starts = (0..members.len())
        .map(|at| at == 0 || compare(members[at - 1], members[at]).is_ne())
        .collect();
    (members, starts)
}

/// `rank_in_order` comparing nodes by `firsts`, one per node.
// Sorting keys beside their nodes spares a comparator's lookups of both nodes.
pub fn rank_by_first<K: Ord>(nodes: &Rankable, firsts: impl Iterator<Item = K>) -> Vec<u32> {
    let mut sorted: Vec<(K, u32)> = firsts.zip(0..).collect();
    assert_eq!(sorted.len(), nodes.size, "one first per node");
    sorted.sort_unstable();
    let starts = (0..sorted.len())
        .map(|at| at == 0 || sorted[at - 1].0 != sorted[at].0)
        .collect();
    let members = sorted.iter().map(|&(_, node)| node).collect();
    drop(sorted);
    refine(nodes, members, starts)
}

// A split requeues the dependents of every part but the largest: the parts were
// alike before, so those dependents split no differently, and each node is
// requeued O(log n) times.
fn refine(nodes: &Rankable, members: Vec<u32>, starts: Vec<bool>) -> Vec<u32> {
    let size = nodes.size;
    let mut state = State {
        nodes,
        class_of: vec![0; size],
        class_at: vec![0; size],
        class_size: vec![0; size],
        member_from: vec![0; size],
        members,
        member_at: vec![0; size],
        compared: vec![false; size],
        compared_count: vec![0; size],
        classes: 0,
        requeued: Vec::new(),
    };
    let mut at = 0;
    while at < size {
        let mut next = at + 1;
        while next < size && !starts[next] {
            next += 1;
        }
        let id = state.classes;
        state.classes += 1;
        state.class_at[id] = at as u32;
        state.class_size[id] = (next - at) as u32;
        state.member_from[id] = at as u32;
        for member in at..next {
            let node = state.members[member] as usize;
            state.class_of[node] = id as u32;
            state.member_at[node] = member as u32;
            state.requeued.push(node as u32);
        }
        at = next;
    }
    drop(starts);
    let (dependents_at, dependents) = dependents_of(nodes);
    let mut first = true;
    let mut splits = Splits::new();
    while !state.requeued.is_empty() {
        let mut dirty = Vec::new();
        let requeued = std::mem::take(&mut state.requeued);
        for node in requeued {
            if first {
                state.compare(node, &mut dirty);
                continue;
            }
            let from = dependents_at[node as usize] as usize;
            let to = dependents_at[node as usize + 1] as usize;
            for &dependent in &dependents[from..to] {
                state.compare(dependent, &mut dirty);
            }
        }
        first = false;
        let mut keys = Keys::default();
        for id in dirty {
            state.split_of(id, &mut keys, &mut splits);
        }
        drop(keys);
        let mut start = 0;
        for split in &splits.list {
            state.apply(split, start..split.end as usize, &splits);
            start = split.end as usize;
        }
        splits.end_round();
    }
    (0..size)
        .map(|node| state.class_at[state.class_of[node] as usize])
        .collect()
}

impl State<'_> {
    fn compare(&mut self, node: u32, dirty: &mut Vec<usize>) {
        let id = self.class_of[node as usize] as usize;
        let count = self.class_size[id];
        if self.compared[node as usize] || count < 2 {
            return;
        }
        self.compared[node as usize] = true;
        let already = self.compared_count[id];
        if already == 0 {
            dirty.push(id);
        }
        self.compared_count[id] = already + 1;
        let tail = (self.member_from[id] + count - already - 1) as usize;
        let other = self.members[tail];
        let at = self.member_at[node as usize] as usize;
        self.members[at] = other;
        self.member_at[other as usize] = at as u32;
        self.members[tail] = node;
        self.member_at[node as usize] = tail as u32;
    }

    fn value_of(&self, target: i32) -> u64 {
        if target < 0 {
            FIXED + u64::from(!target as u32)
        } else {
            RANKED + u64::from(self.class_at[self.class_of[target as usize] as usize])
        }
    }

    fn split_of(&self, id: usize, keys: &mut Keys, splits: &mut Splits) {
        let nodes = self.nodes;
        let count = self.class_size[id] as usize;
        let touched = self.compared_count[id] as usize;
        let from = self.member_from[id] as usize;
        let untouched = count - touched;
        // Members not compared are alike, so one stands for all of them.
        let keyed = touched + usize::from(untouched > 0);
        let node_of = |at: usize| {
            if at < touched {
                self.members[from + untouched + at]
            } else {
                self.members[from]
            }
        };
        let Keys {
            keys,
            key_at,
            sorted,
            seen,
        } = keys;
        keys.clear();
        key_at.clear();
        key_at.push(0);
        for at in 0..keyed {
            let node = node_of(at) as usize;
            for list in nodes.lists_at[node] as usize..nodes.lists_at[node + 1] as usize {
                let start = keys.len();
                let targets = &nodes.targets
                    [nodes.targets_at[list] as usize..nodes.targets_at[list + 1] as usize];
                keys.extend(targets.iter().map(|&target| self.value_of(target)));
                if nodes.ordered[list] {
                    distinct_in_order(keys, start, seen);
                } else {
                    distinct_sorted(keys, start);
                }
                keys.push(0);
            }
            key_at.push(keys.len());
        }
        let key = |at: usize| &keys[key_at[at]..key_at[at + 1]];
        sorted.clear();
        sorted.extend(0..keyed);
        sorted.sort_unstable_by(|&x, &y| key(x).cmp(key(y)).then(x.cmp(&y)));
        let first_part = splits.open();
        let mut rest = None;
        for (at, &position) in sorted.iter().enumerate() {
            if at > 0 && key(position) != key(sorted[at - 1]) {
                splits.end_part();
            }
            if position == touched {
                rest = Some((splits.open() - first_part) as u32);
            } else {
                splits.nodes.push(node_of(position));
            }
        }
        splits.end_part();
        splits.list.push(Split {
            id: id as u32,
            end: splits.open() as u32,
            rest,
        });
    }

    fn apply(&mut self, split: &Split, parts: Range<usize>, splits: &Splits) {
        let id = split.id as usize;
        let rest = split.rest.map(|rest| rest as usize);
        let count = parts.len();
        let part = |at: usize| splits.part(parts.start + at);
        let from = self.member_from[id] as usize;
        let untouched = (self.class_size[id] - self.compared_count[id]) as usize;
        for &node in splits.span(parts.clone()) {
            self.compared[node as usize] = false;
        }
        self.compared_count[id] = 0;
        if count < 2 {
            return;
        }
        let kept = rest.unwrap_or(0);
        let size = |at: usize| part(at).len() + if Some(at) == rest { untouched } else { 0 };
        let mut largest = 0;
        for at in 0..count {
            if size(at) > size(largest) {
                largest = at;
            }
        }
        // The kept part first in the slice, its untouched members in place.
        let mut member = from + if Some(kept) == rest { untouched } else { 0 };
        for &node in part(kept) {
            self.members[member] = node;
            self.member_at[node as usize] = member as u32;
            member += 1;
        }
        let mut position = self.class_at[id];
        for at in 0..count {
            let part_size = size(at) as u32;
            if at == kept {
                self.class_at[id] = position;
                self.class_size[id] = part_size;
            } else {
                let created = self.classes;
                self.classes += 1;
                self.class_at[created] = position;
                self.class_size[created] = part_size;
                self.member_from[created] = member as u32;
                for &node in part(at) {
                    self.class_of[node as usize] = created as u32;
                    self.members[member] = node;
                    self.member_at[node as usize] = member as u32;
                    member += 1;
                }
            }
            position += part_size;
        }
        for at in 0..count {
            if at == largest {
                continue;
            }
            if at == kept {
                self.requeued
                    .extend_from_slice(&self.members[from..from + size(at)]);
            } else {
                self.requeued.extend_from_slice(part(at));
            }
        }
    }
}

// Alike targets end as one node, so a list keeps each value once. A short
// list scans what it kept, sparing the set.
fn distinct_in_order(keys: &mut Vec<u64>, from: usize, seen: &mut FxHashSet<u64>) {
    const SHORT: usize = 16;
    let long = keys.len() - from > SHORT;
    if long {
        seen.clear();
    }
    let mut write = from;
    for at in from..keys.len() {
        let value = keys[at];
        let first = if long {
            seen.insert(value)
        } else {
            !keys[from..write].contains(&value)
        };
        if first {
            keys[write] = value;
            write += 1;
        }
    }
    keys.truncate(write);
    // A set one long list grew is not held for the rest of the round.
    if long && seen.capacity() > 1 << 12 {
        *seen = FxHashSet::default();
    }
}

fn distinct_sorted(keys: &mut Vec<u64>, from: usize) {
    keys[from..].sort_unstable();
    let mut write = from;
    for at in from..keys.len() {
        if write == from || keys[write - 1] != keys[at] {
            keys[write] = keys[at];
            write += 1;
        }
    }
    keys.truncate(write);
}

fn dependents_of(nodes: &Rankable) -> (Vec<u32>, Vec<u32>) {
    let size = nodes.size;
    let targets_of = |node: usize| {
        let from = nodes.targets_at[nodes.lists_at[node] as usize] as usize;
        let to = nodes.targets_at[nodes.lists_at[node + 1] as usize] as usize;
        nodes.targets[from..to]
            .iter()
            .filter(|&&target| target >= 0)
    };
    let mut start = vec![0u32; size + 1];
    for node in 0..size {
        for &target in targets_of(node) {
            start[target as usize + 1] += 1;
        }
    }
    for node in 0..size {
        start[node + 1] += start[node];
    }
    let mut of = vec![0u32; start[size] as usize];
    let mut filled = start[..size].to_vec();
    for node in 0..size {
        for &target in targets_of(node) {
            let at = &mut filled[target as usize];
            of[*at as usize] = node as u32;
            *at += 1;
        }
    }
    (start, of)
}

#[cfg(test)]
mod tests {
    use super::{Rankable, rank_by_first, rank_in_order};

    fn ranks(labels: &[u32], lists: &[&[(bool, &[i32])]]) -> Vec<u32> {
        let mut nodes = Rankable::new();
        for node in lists {
            for &(ordered, targets) in *node {
                for &target in targets {
                    nodes.target(target);
                }
                nodes.end_list(ordered);
            }
            nodes.end_node();
        }
        let ranks = rank_in_order(&nodes, |a, b| labels[a as usize].cmp(&labels[b as usize]));
        assert_eq!(rank_by_first(&nodes, labels.iter().copied()), ranks);
        ranks
    }

    #[test]
    fn keeps_each_value_of_a_long_list_once() {
        let long: Vec<i32> = (0..40).map(|at| 2 + at % 2).collect();
        let ranks = ranks(
            &[0, 0, 1, 2],
            &[&[(true, &long)], &[(true, &[2, 3])], &[], &[]],
        );
        assert_eq!(ranks[0], ranks[1]);
    }

    #[test]
    fn ranks_alike_nodes_as_one() {
        // Two chains a -> b -> leaf, alike; a third ending in another leaf.
        let ranks = ranks(
            &[0, 0, 0, 0, 1, 1, 2],
            &[
                &[(true, &[1])],
                &[(true, &[4])],
                &[(true, &[3])],
                &[(true, &[5])],
                &[],
                &[],
                &[(true, &[6])],
            ],
        );
        assert_eq!(ranks[0], ranks[2]);
        assert_eq!(ranks[1], ranks[3]);
        assert_eq!(ranks[4], ranks[5]);
        assert_ne!(ranks[0], ranks[1]);
    }

    #[test]
    fn compares_sets_as_sets_and_lists_in_order() {
        let ranks = ranks(
            &[0, 0, 0, 0, 1, 2],
            &[
                &[(false, &[4, 5])],
                &[(false, &[5, 4, 4])],
                &[(true, &[4, 5])],
                &[(true, &[5, 4])],
                &[],
                &[],
            ],
        );
        assert_eq!(ranks[0], ranks[1]);
        assert_ne!(ranks[2], ranks[3]);
    }

    #[test]
    fn ranks_cycles_of_one_label_alike_whatever_their_length() {
        let ranks = ranks(
            &[0; 5],
            &[
                &[(true, &[1])],
                &[(true, &[0])],
                &[(true, &[3])],
                &[(true, &[4])],
                &[(true, &[2])],
            ],
        );
        assert!(ranks.iter().all(|&rank| rank == ranks[0]));
    }
}
