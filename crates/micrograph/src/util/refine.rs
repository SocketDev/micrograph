use std::cmp::Ordering;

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

struct Split {
    id: usize,
    parts: Vec<Vec<u32>>,
    // The part of the members not compared, if any were not.
    rest: Option<usize>,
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
// A split requeues the dependents of every part but the largest: the parts were
// alike before, so those dependents split no differently, and each node is
// requeued O(log n) times.
pub fn rank_in_order(nodes: &Rankable, compare_first: impl Fn(u32, u32) -> Ordering) -> Vec<u32> {
    let size = nodes.size;
    let mut members: Vec<u32> = (0..size as u32).collect();
    members.sort_by(|&a, &b| compare_first(a, b).then(a.cmp(&b)));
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
        while next < size
            && compare_first(state.members[at], state.members[next]) == Ordering::Equal
        {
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
    let (dependents_at, dependents) = dependents_of(nodes);
    let mut first = true;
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
        let splits: Vec<Split> = dirty.into_iter().map(|id| state.split_of(id)).collect();
        for split in splits {
            state.apply(split);
        }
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

    fn split_of(&self, id: usize) -> Split {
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
        let mut keys: Vec<u64> = Vec::new();
        let mut key_at = Vec::with_capacity(keyed + 1);
        key_at.push(0);
        for at in 0..keyed {
            let node = node_of(at) as usize;
            for list in nodes.lists_at[node] as usize..nodes.lists_at[node + 1] as usize {
                let start = keys.len();
                let targets = &nodes.targets
                    [nodes.targets_at[list] as usize..nodes.targets_at[list + 1] as usize];
                keys.extend(targets.iter().map(|&target| self.value_of(target)));
                if nodes.ordered[list] {
                    distinct_in_order(&mut keys, start);
                } else {
                    distinct_sorted(&mut keys, start);
                }
                keys.push(0);
            }
            key_at.push(keys.len());
        }
        let key = |at: usize| &keys[key_at[at]..key_at[at + 1]];
        let mut sorted: Vec<usize> = (0..keyed).collect();
        sorted.sort_by(|&x, &y| key(x).cmp(key(y)).then(x.cmp(&y)));
        let mut parts: Vec<Vec<u32>> = Vec::new();
        let mut rest = None;
        for (at, &position) in sorted.iter().enumerate() {
            if at == 0 || key(position) != key(sorted[at - 1]) {
                parts.push(Vec::new());
            }
            if position == touched {
                rest = Some(parts.len() - 1);
            } else if let Some(part) = parts.last_mut() {
                part.push(node_of(position));
            }
        }
        Split { id, parts, rest }
    }

    fn apply(&mut self, Split { id, parts, rest }: Split) {
        let from = self.member_from[id] as usize;
        let untouched = (self.class_size[id] - self.compared_count[id]) as usize;
        for &node in parts.iter().flatten() {
            self.compared[node as usize] = false;
        }
        self.compared_count[id] = 0;
        if parts.len() < 2 {
            return;
        }
        let kept = rest.unwrap_or(0);
        let sizes: Vec<usize> = parts
            .iter()
            .enumerate()
            .map(|(at, part)| part.len() + if Some(at) == rest { untouched } else { 0 })
            .collect();
        let mut largest = 0;
        for (at, &part_size) in sizes.iter().enumerate() {
            if part_size > sizes[largest] {
                largest = at;
            }
        }
        // The kept part first in the slice, its untouched members in place.
        let mut member = from + if Some(kept) == rest { untouched } else { 0 };
        for &node in &parts[kept] {
            self.members[member] = node;
            self.member_at[node as usize] = member as u32;
            member += 1;
        }
        let mut position = self.class_at[id];
        for (at, part) in parts.iter().enumerate() {
            let part_size = sizes[at] as u32;
            if at == kept {
                self.class_at[id] = position;
                self.class_size[id] = part_size;
            } else {
                let created = self.classes;
                self.classes += 1;
                self.class_at[created] = position;
                self.class_size[created] = part_size;
                self.member_from[created] = member as u32;
                for &node in part {
                    self.class_of[node as usize] = created as u32;
                    self.members[member] = node;
                    self.member_at[node as usize] = member as u32;
                    member += 1;
                }
            }
            position += part_size;
        }
        for (at, part) in parts.iter().enumerate() {
            if at == largest {
                continue;
            }
            if at == kept {
                self.requeued
                    .extend_from_slice(&self.members[from..from + sizes[at]]);
            } else {
                self.requeued.extend_from_slice(part);
            }
        }
    }
}

// Alike targets end as one node, so a list keeps each value once.
fn distinct_in_order(keys: &mut Vec<u64>, from: usize) {
    let mut seen = FxHashSet::default();
    let mut write = from;
    for at in from..keys.len() {
        let value = keys[at];
        if seen.insert(value) {
            keys[write] = value;
            write += 1;
        }
    }
    keys.truncate(write);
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
    use super::{Rankable, rank_in_order};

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
        rank_in_order(&nodes, |a, b| labels[a as usize].cmp(&labels[b as usize]))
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
