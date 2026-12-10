#![allow(dead_code)]

use std::cmp::Ordering;
use std::rc::Rc;

use num_bigint::BigUint;

use crate::js::number;
use crate::members::{Crossings, Entry, IntoPathsIndex, Segment};
use crate::model::Model;
use crate::paths::{Condensed, Subgraph};
use crate::spec::Walk;
use crate::work::{Done, Fail, Work};
use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};

/// Listing the first paths could cost more than the budget left.
pub fn shortest_paths_error(bound: &BigUint, budget: f64) -> Fail {
    Fail::Steps(format!(
        "The first paths need up to {bound} steps; {} are left",
        number(budget)
    ))
}

#[derive(Clone, Copy)]
struct Choice {
    exit: i64,
    next: Option<i64>,
    times: u128,
}

struct Item {
    into: i32,
    at: i64,
    length: i64,
    bound: i64,
    tokens: Vec<i32>,
    // The into and tokens, then an entry's root: entries of one source part there.
    key: Vec<i64>,
    times: u128,
    done: bool,
    order: u64,
}

/// Canonical path order: fewer nodes first, then the lower `into`, then by
/// the path read from it, a segment's walk source before its nodes.
pub fn compare_shortest(a: &[Segment], b: &[Segment]) -> Ordering {
    node_count(a)
        .cmp(&node_count(b))
        .then_with(|| first_into(a).cmp(&first_into(b)))
        .then_with(|| compare_tokens(&tokens_of(a), &tokens_of(b)))
}

fn first_into(path: &[Segment]) -> i64 {
    path.first().map_or(-1, |segment| i64::from(segment.into))
}

fn node_count(path: &[Segment]) -> usize {
    path.iter().map(|segment| segment.nodes.len()).sum()
}

fn tokens_of(path: &[Segment]) -> Vec<i64> {
    path.iter()
        .flat_map(|segment| {
            std::iter::once(-1 - i64::from(segment.source))
                .chain(segment.nodes.iter().map(|&node| i64::from(node)))
        })
        .collect()
}

fn compare_tokens(x: &[i64], y: &[i64]) -> Ordering {
    for (a, b) in x.iter().zip(y) {
        match a.cmp(b) {
            Ordering::Equal => {}
            order => return order,
        }
    }
    x.len().cmp(&y.len())
}

fn before(a: &Item, b: &Item) -> bool {
    a.bound
        .cmp(&b.bound)
        .then_with(|| compare_tokens(&a.key, &b.key))
        .then_with(|| a.order.cmp(&b.order))
        == Ordering::Less
}

fn push(heap: &mut Vec<Item>, item: Item) {
    heap.push(item);
    let mut at = heap.len() - 1;
    while at > 0 {
        let up = (at - 1) >> 1;
        if !before(&heap[at], &heap[up]) {
            break;
        }
        heap.swap(at, up);
        at = up;
    }
}

fn pop(heap: &mut Vec<Item>) -> Option<Item> {
    if heap.len() <= 1 {
        return heap.pop();
    }
    let last = heap.len() - 1;
    heap.swap(0, last);
    let top = heap.pop();
    let mut at = 0;
    loop {
        let left = 2 * at + 1;
        let right = left + 1;
        let mut least = at;
        if left < heap.len() && before(&heap[left], &heap[least]) {
            least = left;
        }
        if right < heap.len() && before(&heap[right], &heap[least]) {
            least = right;
        }
        if least == at {
            break;
        }
        heap.swap(at, least);
        at = least;
    }
    top
}

/// One target's paths from each `into`: the paths of the full listing,
/// under the same cycle restrictor, found shortest first without listing
/// the rest.
pub struct ShortestPaths {
    graph: Subgraph,
    condensed: Condensed,
    // By `into`, in the order the index answered them.
    starts: Vec<(i32, Vec<i64>)>,
    starts_at: FxMap<i32, usize>,
    entry_base: i64,
    entry_sources: Vec<i32>,
    pub counted: bool,
    size: i64,
    trees: FxMap<i64, Rc<FxMap<i64, i64>>>,
    choices: FxMap<Option<usize>, Rc<Vec<Choice>>>,
    rest: FxMap<i64, i64>,
    sinks: FxSet<i64>,
    widest: usize,
}

impl ShortestPaths {
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        model: &Model,
        walk: &Walk,
        crossings: &Crossings,
        targets: &[i32],
        work: &mut Work,
        entry: Entry,
        total: bool,
    ) -> Done<ShortestPaths> {
        let index = IntoPathsIndex::build(model, walk, crossings, targets, work, entry, total)?;
        let starts: Vec<(i32, Vec<i64>)> = index
            .answers
            .iter()
            .map(|answer| (answer.into, answer.roots.clone()))
            .collect();
        let starts_at = starts
            .iter()
            .enumerate()
            .map(|(at, (into, _))| (*into, at))
            .collect();
        let sinks = index.graph.targets.iter().copied().collect();
        let mut shortest = ShortestPaths {
            graph: index.graph,
            condensed: index.condensed,
            starts,
            starts_at,
            entry_base: index.entry_base,
            entry_sources: index.entry_sources,
            counted: total,
            size: model.size as i64,
            trees: FxMap::default(),
            choices: FxMap::default(),
            rest: FxMap::default(),
            sinks,
            widest: 0,
        };
        shortest.measure(work)?;
        Ok(shortest)
    }

    fn starts_of(&self, into: i32) -> &[i64] {
        self.starts_at
            .get(&into)
            .map_or(&[], |&at| self.starts[at].1.as_slice())
    }

    /// The intos with a path to the target, in order.
    pub fn intos(&self) -> Vec<i32> {
        let mut found: Vec<i32> = self
            .starts
            .iter()
            .filter(|(_, starts)| starts.iter().any(|start| self.rest.contains_key(start)))
            .map(|(into, _)| *into)
            .collect();
        found.sort_unstable();
        found
    }

    /// The exact number of the `into`'s paths, when built to count them.
    pub fn total(&self, into: i32) -> Option<BigUint> {
        if !self.counted {
            return None;
        }
        let mut total = BigUint::from(0u8);
        for &start in self.starts_of(into) {
            total += self.condensed.count_of(start).big();
        }
        Some(total)
    }

    /// The most steps listing the first `k` paths from `intos` can take.
    pub fn bound(&self, intos: &[i32], k: f64) -> BigUint {
        let mut most = 0usize;
        for &into in intos {
            for &start in self.starts_of(into) {
                most = most.max(self.condensed.longest_of(start).unwrap_or(0));
            }
        }
        let widened = 1.0 + self.widest as f64 * (2.0 * most as f64 + 1.0);
        BigUint::from(k as u128) * BigUint::from(most as u128) * BigUint::from(widened as u128)
    }

    /// The first `k` paths from any of `intos`, in canonical order.
    pub fn paths(
        &mut self,
        model: &Model,
        intos: &[i32],
        k: f64,
        work: &mut Work,
        visit: &mut dyn FnMut(Vec<Segment>) -> Done<()>,
    ) -> Done<()> {
        let mut heap: Vec<Item> = Vec::new();
        let mut order = 0u64;
        let cap = k as u128;
        let mut sorted: Vec<i32> = intos.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        for into in sorted {
            let mut seen: Vec<(i64, u128)> = Vec::new();
            let mut seen_at: FxMap<i64, usize> = FxMap::default();
            for &start in self.starts_of(into) {
                match seen_at.get(&start) {
                    Some(&at) => seen[at].1 += 1,
                    None => {
                        seen_at.insert(start, seen.len());
                        seen.push((start, 1));
                    }
                }
            }
            for (start, times) in seen {
                if let Some(&rest) = self.rest.get(&start) {
                    let tokens = vec![self.token(start)];
                    self.add(
                        &mut heap, &mut order, into, start, 0, rest, tokens, times, false,
                    );
                }
            }
        }
        let mut left = k;
        let mut next_item = pop(&mut heap);
        while let Some(item) = next_item {
            if left <= 0.0 {
                break;
            }
            work.one()?;
            if item.done {
                let mut copy = 0u128;
                while copy < item.times && left > 0.0 {
                    visit(self.segments(model, item.into, &item.tokens))?;
                    copy += 1;
                    left -= 1.0;
                }
                next_item = pop(&mut heap);
                continue;
            }
            let choices = self.choices_of(item.at, work)?;
            for choice in choices.iter() {
                let route = self.route_of(item.at, choice.exit, work)?;
                work.steps(route.len() + item.tokens.len())?;
                let mut tokens = item.tokens.clone();
                let mut length = item.length;
                for &id in route.iter().skip(1) {
                    tokens.push(self.token(id));
                    length += self.weight(id);
                }
                let copies = (item.times * choice.times).min(cap);
                let Some(next) = choice.next else {
                    self.add(
                        &mut heap,
                        &mut order,
                        item.into,
                        choice.exit,
                        length,
                        0,
                        tokens,
                        copies,
                        true,
                    );
                    continue;
                };
                let Some(&rest) = self.rest.get(&next) else {
                    continue;
                };
                tokens.push(self.token(next));
                length += self.weight(next);
                self.add(
                    &mut heap, &mut order, item.into, next, length, rest, tokens, copies, false,
                );
            }
            next_item = pop(&mut heap);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn add(
        &self,
        heap: &mut Vec<Item>,
        order: &mut u64,
        into: i32,
        at: i64,
        length: i64,
        rest: i64,
        tokens: Vec<i32>,
        times: u128,
        done: bool,
    ) {
        let mut key: Vec<i64> = Vec::with_capacity(tokens.len() + 2);
        key.push(i64::from(into));
        key.extend(tokens.iter().map(|&token| i64::from(token)));
        if at >= self.entry_base {
            key.push(self.root_of(at));
        }
        push(
            heap,
            Item {
                into,
                at,
                length,
                bound: length + rest,
                tokens,
                key,
                times,
                done,
                order: *order,
            },
        );
        *order += 1;
    }

    fn root_of(&self, entered: i64) -> i64 {
        self.graph.edges_of(entered).first().copied().unwrap_or(0) % self.size
    }

    fn token(&self, id: i64) -> i32 {
        if id >= self.entry_base {
            -1 - self
                .entry_sources
                .get((id - self.entry_base) as usize)
                .copied()
                .unwrap_or(0)
        } else {
            (id % self.size) as i32
        }
    }

    fn weight(&self, id: i64) -> i64 {
        if id >= self.entry_base { 0 } else { 1 }
    }

    fn segments(&self, model: &Model, into: i32, tokens: &[i32]) -> Vec<Segment> {
        let mut segments: Vec<Segment> = Vec::new();
        for &token in tokens {
            if token < 0 {
                let through = segments.last().and_then(|last| last.nodes.last()).copied();
                segments.push(Segment {
                    into: through.map_or(into, |through| {
                        usize::try_from(through)
                            .ok()
                            .and_then(|at| model.subject_of.get(at))
                            .copied()
                            .unwrap_or(-1)
                    }),
                    source: -1 - token,
                    nodes: Vec::new(),
                });
            } else if let Some(last) = segments.last_mut() {
                last.nodes.push(token);
            }
        }
        segments
    }

    fn choices_of(&mut self, entered: i64, work: &mut Work) -> Done<Rc<Vec<Choice>>> {
        let component = self.condensed.component(entered);
        if let Some(known) = self.choices.get(&component) {
            return Ok(known.clone());
        }
        let mut found = Vec::new();
        let members = component
            .and_then(|at| self.condensed.members.get(at))
            .map_or(&[][..], Vec::as_slice);
        for &node in members {
            let edges = self.graph.edges_of(node);
            work.steps(edges.len() + 1)?;
            if self.sinks.contains(&node) {
                found.push(Choice {
                    exit: node,
                    next: None,
                    times: 1,
                });
            }
            let mut times: Vec<(i64, u128)> = Vec::new();
            let mut times_at: FxMap<i64, usize> = FxMap::default();
            for &next in edges {
                if self.condensed.component(next) != component {
                    match times_at.get(&next) {
                        Some(&at) => times[at].1 += 1,
                        None => {
                            times_at.insert(next, times.len());
                            times.push((next, 1));
                        }
                    }
                }
            }
            for (next, count) in times {
                found.push(Choice {
                    exit: node,
                    next: Some(next),
                    times: count,
                });
            }
        }
        let found = Rc::new(found);
        self.choices.insert(component, found.clone());
        Ok(found)
    }

    // The first-found tree of the shortest routes inside the component, as
    // `inside` finds them one exit at a time.
    fn tree_of(&mut self, entered: i64, work: &mut Work) -> Done<Rc<FxMap<i64, i64>>> {
        if let Some(previous) = self.trees.get(&entered) {
            return Ok(previous.clone());
        }
        let component = self.condensed.component(entered);
        let mut previous: FxMap<i64, i64> = FxMap::default();
        previous.insert(entered, -1);
        let mut queue = vec![entered];
        let mut head = 0;
        while head < queue.len() {
            let node = queue[head];
            head += 1;
            work.one()?;
            for &next in self.graph.edges_of(node) {
                if self.condensed.component(next) == component && !previous.contains_key(&next) {
                    previous.insert(next, node);
                    queue.push(next);
                }
            }
        }
        let previous = Rc::new(previous);
        self.trees.insert(entered, previous.clone());
        Ok(previous)
    }

    fn route_of(&mut self, entered: i64, exit: i64, work: &mut Work) -> Done<Vec<i64>> {
        if entered == exit {
            return Ok(vec![entered]);
        }
        let previous = self.tree_of(entered, work)?;
        let mut route = Vec::new();
        let mut at = exit;
        while at >= 0 {
            route.push(at);
            at = previous.get(&at).copied().unwrap_or(-1);
        }
        route.reverse();
        Ok(route)
    }

    // Each entered node's fewest nodes to a target, components below first,
    // so the search widens only toward paths it will list.
    fn measure(&mut self, work: &mut Work) -> Done<()> {
        let mut entered: FxSet<i64> = FxSet::default();
        for (_, starts) in &self.starts {
            entered.extend(starts.iter().copied());
        }
        for (node, edges) in &self.graph.edges {
            for next in edges {
                if self.condensed.component(*next) != self.condensed.component(*node) {
                    entered.insert(*next);
                }
            }
        }
        for component in 0..self.condensed.members.len() {
            let first = self.condensed.members[component]
                .first()
                .copied()
                .unwrap_or(-1);
            let choices = self.choices_of(first, work)?;
            self.widest = self.widest.max(choices.len());
            let members = self.condensed.members[component].clone();
            for node in members {
                if !entered.contains(&node) {
                    continue;
                }
                let mut fewest: Option<i64> = None;
                for choice in choices.iter() {
                    let route = self.route_of(node, choice.exit, work)?;
                    let length: i64 = route.iter().skip(1).map(|&id| self.weight(id)).sum();
                    let below = match choice.next {
                        None => Some(0),
                        Some(next) => self.rest.get(&next).copied(),
                    };
                    if let Some(below) = below {
                        let weight = choice.next.map_or(0, |next| self.weight(next));
                        let candidate = length + weight + below;
                        fewest = Some(fewest.map_or(candidate, |fewest| fewest.min(candidate)));
                    }
                }
                if let Some(fewest) = fewest {
                    self.rest.insert(node, fewest);
                }
            }
        }
        Ok(())
    }
}
