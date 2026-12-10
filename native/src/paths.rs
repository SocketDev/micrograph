#![allow(dead_code)]

use std::rc::Rc;

use num_bigint::BigUint;

use crate::counts::{Count, affords};
use crate::hits::Lists;
use crate::js::number;
use crate::model::{Model, for_each_strongly_connected};
use crate::work::{Done, Fail, Work};
use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};

/// The part of one walk source's walk on a path from its roots to a target:
/// edges as its context reads them, and a path ends at the first target it
/// meets. Ids are positions, or the wider ids of a crossing path graph.
#[derive(Default)]
pub struct Subgraph {
    pub source: i64,
    pub roots: Vec<i64>,
    pub nodes: Vec<i64>,
    pub targets: Vec<i64>,
    // In the order a Map would hold them.
    pub edges: Vec<(i64, Vec<i64>)>,
    edge_at: FxMap<i64, usize>,
}

impl Subgraph {
    pub fn new(source: i64, roots: Vec<i64>, nodes: Vec<i64>, targets: Vec<i64>) -> Subgraph {
        Subgraph {
            source,
            roots,
            nodes,
            targets,
            edges: Vec::new(),
            edge_at: FxMap::default(),
        }
    }

    pub fn edges_of(&self, node: i64) -> &[i64] {
        self.edge_at
            .get(&node)
            .map_or(&[], |&at| self.edges[at].1.as_slice())
    }

    pub fn has_edges(&self, node: i64) -> bool {
        self.edge_at.contains_key(&node)
    }

    pub fn set_edges(&mut self, node: i64, out: Vec<i64>) {
        match self.edge_at.get(&node) {
            Some(&at) => self.edges[at].1 = out,
            None => {
                self.edge_at.insert(node, self.edges.len());
                self.edges.push((node, out));
            }
        }
    }
}

pub struct PathCount {
    pub count: Count,
    pub longest: usize,
}

// Decimal formatting is superlinear in the digits; huge counts are shown by
// bit length.
pub fn sized(count: &BigUint) -> String {
    if count.bits() <= 64 {
        count.to_string()
    } else {
        format!("about 2^{}", count.bits() - 1)
    }
}

pub fn listing_bound(count: &Count, longest: usize) -> BigUint {
    count.big() * BigUint::from(2 * longest as u128 + 1)
}

/// Listing every path could cost more than the budget left.
pub fn paths_error(from: i64, count: &Count, bound: &BigUint, budget: f64) -> Fail {
    Fail::Steps(format!(
        "Record {from} has {} paths, which need up to {} steps; {} are left",
        sized(&count.big()),
        sized(bound),
        number(budget)
    ))
}

/// Sub-graphs of one query share the cone of each context.
pub type ConeCache = FxMap<Option<usize>, Rc<FxSet<i32>>>;

/// A context's `to` and `from` maps, filled from its pairs in order.
fn context_maps(model: &Model, context: Option<usize>) -> (FxMap<i32, i32>, FxMap<i32, i32>) {
    let mut to = FxMap::default();
    let mut from = FxMap::default();
    if let Some(context) = context.and_then(|context| model.contexts.get(context)) {
        for &[source, target] in context.pairs.as_chunks::<2>().0 {
            to.insert(source, target);
            from.insert(target, source);
        }
    }
    (to, from)
}

/// The nodes that reach a target under the context.
pub fn context_cone(
    model: &Model,
    context: Option<usize>,
    targets: &[i32],
    work: &mut Work,
) -> Done<FxSet<i32>> {
    let (to, from) = context_maps(model, context);
    let mut cone: FxSet<i32> = targets.iter().copied().collect();
    let mut pending: Vec<i32> = targets.to_vec();
    while let Some(node) = pending.pop() {
        if !to.contains_key(&node) {
            let parents = model.reverse_step.of(node);
            work.steps(parents.len() + 1)?;
            for &parent in parents {
                if cone.insert(parent) {
                    pending.push(parent);
                }
            }
        }
        if let Some(&source) = from.get(&node) {
            let parents = model.reverse_step.of(source);
            work.steps(parents.len())?;
            for &parent in parents {
                if cone.insert(parent) {
                    pending.push(parent);
                }
            }
        }
    }
    Ok(cone)
}

/// The nodes that reach an end, unrewritten.
pub fn unrewritten_cone(
    model: &Model,
    ends: impl IntoIterator<Item = i32>,
    work: &mut Work,
) -> Done<Vec<u8>> {
    let mut plain = vec![0u8; model.size];
    let mut pending = Vec::new();
    for end in ends {
        if let Some(mark) = usize::try_from(end).ok().and_then(|at| plain.get_mut(at))
            && *mark == 0
        {
            *mark = 1;
            pending.push(end);
        }
    }
    while let Some(node) = pending.pop() {
        let parents = model.reverse_step.of(node);
        work.steps(parents.len() + 1)?;
        for &parent in parents {
            if let Some(mark) = plain.get_mut(parent as usize)
                && *mark == 0
            {
                *mark = 1;
                pending.push(parent);
            }
        }
    }
    Ok(plain)
}

/// Whether a node reaches an end under one context.
pub enum Cone<'a> {
    Plain(Rc<Vec<u8>>),
    Shadowed {
        plain: Rc<Vec<u8>>,
        shadow: &'a [i32],
        cone: FxSet<i32>,
    },
}

impl Cone<'_> {
    pub fn has(&self, node: i64) -> bool {
        let plain_has =
            |plain: &[u8]| usize::try_from(node).ok().and_then(|at| plain.get(at)) == Some(&1);
        match self {
            Cone::Plain(plain) => plain_has(plain),
            Cone::Shadowed {
                plain,
                shadow,
                cone,
            } => {
                if in_shadow(shadow, node) {
                    i32::try_from(node).is_ok_and(|node| cone.contains(&node))
                } else {
                    plain_has(plain)
                }
            }
        }
    }
}

fn in_shadow(shadow: &[i32], node: i64) -> bool {
    i32::try_from(node).is_ok_and(|node| shadow.binary_search(&node).is_ok())
}

/// The cone under a context as walks from `roots` meet it, stopping at
/// `stops`: outside the context's shadow it is the unrewritten cone, and
/// inside only the nodes the walks reach are read again.
pub fn walk_cone<'a>(
    model: &'a Model,
    plain: Rc<Vec<u8>>,
    ends: &FxSet<i32>,
    context: usize,
    roots: &[i32],
    stops: &FxSet<i32>,
    work: &mut Work,
) -> Done<Cone<'a>> {
    if model
        .contexts
        .get(context)
        .is_none_or(|context| context.to_keys.is_empty())
    {
        return Ok(Cone::Plain(plain));
    }
    let shadow = model.shadow(context, work)?;
    let mut seen: FxSet<i32> = FxSet::default();
    let mut parents: FxMap<i32, Vec<i32>> = FxMap::default();
    let mut cone: FxSet<i32> = FxSet::default();
    let mut pending = Vec::new();
    for &root in roots {
        if in_shadow(shadow, i64::from(root)) && seen.insert(root) {
            pending.push(root);
        }
    }
    let mut marked = Vec::new();
    let mark = |node: i32, cone: &mut FxSet<i32>, marked: &mut Vec<i32>| {
        if cone.insert(node) {
            marked.push(node);
        }
    };
    while let Some(node) = pending.pop() {
        if ends.contains(&node) {
            mark(node, &mut cone, &mut marked);
        }
        if stops.contains(&node) {
            continue;
        }
        let children = model.step.of(node);
        work.steps(children.len())?;
        for &child in children {
            let read = model.rewritten(context, child);
            if in_shadow(shadow, i64::from(read)) {
                parents.entry(read).or_default().push(node);
                if seen.insert(read) {
                    pending.push(read);
                }
            } else if plain.get(read as usize).copied().unwrap_or(0) != 0 {
                mark(node, &mut cone, &mut marked);
            }
        }
    }
    while let Some(node) = marked.pop() {
        if let Some(listed) = parents.get(&node) {
            for &parent in listed {
                mark(parent, &mut cone, &mut marked);
            }
        }
    }
    Ok(Cone::Shadowed {
        plain,
        shadow,
        cone,
    })
}

pub fn subgraph(
    model: &Model,
    source: i32,
    targets: &[i32],
    work: &mut Work,
    cones: &mut ConeCache,
) -> Done<Subgraph> {
    let context = model.context_of(source);
    let is_target: FxSet<i32> = targets.iter().copied().collect();
    let cone = match cones.get(&context) {
        Some(cone) => cone.clone(),
        None => {
            let cone = Rc::new(context_cone(model, context, targets, work)?);
            cones.insert(context, cone.clone());
            cone
        }
    };
    let roots: Vec<i32> = model
        .roots
        .of(source)
        .iter()
        .copied()
        .filter(|root| cone.contains(root))
        .collect();
    let mut nodes = Vec::new();
    let mut graph = Subgraph::new(i64::from(source), Vec::new(), Vec::new(), Vec::new());
    let mut seen: FxSet<i32> = roots.iter().copied().collect();
    let mut walk: Vec<i32> = roots.iter().rev().copied().collect();
    while let Some(node) = walk.pop() {
        nodes.push(node);
        if is_target.contains(&node) {
            continue;
        }
        let mut out = Vec::new();
        for &child in model.step.of(node) {
            work.one()?;
            let next = match context {
                Some(context) => model.rewritten(context, child),
                None => child,
            };
            if cone.contains(&next) {
                out.push(i64::from(next));
                if seen.insert(next) {
                    walk.push(next);
                }
            }
        }
        graph.set_edges(i64::from(node), out);
    }
    graph.targets = nodes
        .iter()
        .filter(|node| is_target.contains(node))
        .map(|&node| i64::from(node))
        .collect();
    graph.nodes = nodes.into_iter().map(i64::from).collect();
    graph.roots = roots.into_iter().map(i64::from).collect();
    Ok(graph)
}

pub fn shortest(graph: &Subgraph, work: &mut Work) -> Done<Option<Vec<i64>>> {
    let mut previous: FxMap<i64, i64> = FxMap::default();
    let mut queue = Vec::new();
    for &root in &graph.roots {
        if let std::collections::hash_map::Entry::Vacant(slot) = previous.entry(root) {
            slot.insert(-1);
            queue.push(root);
        }
    }
    let targets: FxSet<i64> = graph.targets.iter().copied().collect();
    let mut head = 0;
    while head < queue.len() {
        let node = queue[head];
        head += 1;
        work.one()?;
        if targets.contains(&node) {
            let mut path = Vec::new();
            let mut at = node;
            while at >= 0 {
                path.push(at);
                at = previous.get(&at).copied().unwrap_or(-1);
            }
            path.reverse();
            return Ok(Some(path));
        }
        for &next in graph.edges_of(node) {
            if let std::collections::hash_map::Entry::Vacant(slot) = previous.entry(next) {
                slot.insert(node);
                queue.push(next);
            }
        }
    }
    Ok(None)
}

pub struct Condensed {
    pub component_of: FxMap<i64, usize>,
    pub members: Vec<Vec<i64>>,
    // Path counts of the components holding the kept nodes.
    pub counts: FxMap<usize, Count>,
    pub longest: Vec<usize>,
}

impl Condensed {
    pub fn component(&self, node: i64) -> Option<usize> {
        self.component_of.get(&node).copied()
    }

    pub fn count_of(&self, node: i64) -> Count {
        self.component(node)
            .and_then(|component| self.counts.get(&component))
            .cloned()
            .unwrap_or_default()
    }

    pub fn longest_of(&self, node: i64) -> Option<usize> {
        self.component(node)
            .and_then(|component| self.longest.get(component).copied())
    }
}

// A path crosses each strongly connected component once, entering and
// leaving it by the shortest way inside; so paths are finite and counted
// per route.
pub fn condense(
    graph: &Subgraph,
    work: &mut Work,
    keep: Option<&[i64]>,
    counted: bool,
) -> Done<Condensed> {
    let local: FxMap<i64, i32> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(at, &node)| (node, at as i32))
        .collect();
    let mut lists = Lists {
        start: vec![0],
        targets: Vec::new(),
    };
    for &node in &graph.nodes {
        for next in graph.edges_of(node) {
            lists.targets.push(local.get(next).copied().unwrap_or(0));
        }
        lists.start.push(lists.targets.len() as i32);
    }
    work.steps(graph.nodes.len())?;
    let mut component_of: FxMap<i64, usize> = FxMap::default();
    let mut members: Vec<Vec<i64>> = Vec::new();
    for_each_strongly_connected(&lists, &mut |component| {
        let index = members.len();
        members.push(
            component
                .iter()
                .map(|&at| graph.nodes[at as usize])
                .collect(),
        );
        for &at in component.iter() {
            component_of.insert(graph.nodes[at as usize], index);
        }
    });
    let targets: FxSet<i64> = graph.targets.iter().copied().collect();
    let mut kept: FxSet<usize> = FxSet::default();
    for &node in keep.unwrap_or(&graph.roots) {
        if let Some(&component) = component_of.get(&node) {
            kept.insert(component);
        }
    }
    // Counts can have as many bits as there are nodes: drop each once all its
    // parents added it.
    let mut waiting = vec![0i64; members.len()];
    for (node, edges) in &graph.edges {
        let from = component_of.get(node);
        for next in edges {
            let child = component_of.get(next);
            if let Some(&child) = child
                && Some(&child) != from
            {
                waiting[child] += 1;
            }
        }
    }
    let mut live: Vec<Count> = Vec::with_capacity(members.len());
    let mut counts: FxMap<usize, Count> = FxMap::default();
    let mut longest: Vec<usize> = Vec::with_capacity(members.len());
    for (index, component) in members.iter().enumerate() {
        let mut count = Count::zero();
        let mut below = 0;
        for &node in component {
            if counted && targets.contains(&node) {
                count = count.add(&Count::Small(1));
            }
            let edges = graph.edges_of(node);
            work.steps(edges.len())?;
            for next in edges {
                let child = component_of.get(next).copied().unwrap_or(index);
                if child != index {
                    if counted {
                        count = count.add(live.get(child).unwrap_or(&Count::zero()));
                    }
                    below = below.max(longest.get(child).copied().unwrap_or(0));
                    waiting[child] -= 1;
                    if waiting[child] == 0
                        && let Some(slot) = live.get_mut(child)
                    {
                        *slot = Count::zero();
                    }
                }
            }
        }
        if kept.contains(&index) {
            counts.insert(index, count.clone());
        }
        live.push(count);
        longest.push(component.len() + below);
    }
    Ok(Condensed {
        component_of,
        members,
        counts,
        longest,
    })
}

/// The exact number of paths, and the most nodes one of them crosses.
pub fn count_paths(graph: &Subgraph, work: &mut Work) -> Done<PathCount> {
    let condensed = condense(graph, work, None, true)?;
    let mut count = Count::zero();
    let mut most = 0;
    for &root in &graph.roots {
        count = count.add(&condensed.count_of(root));
        most = most.max(condensed.longest_of(root).unwrap_or(0));
    }
    Ok(PathCount {
        count,
        longest: most,
    })
}

fn inside(
    graph: &Subgraph,
    component_of: &FxMap<i64, usize>,
    from: i64,
    to: i64,
    work: &mut Work,
) -> Done<Vec<i64>> {
    if from == to {
        return Ok(vec![from]);
    }
    let component = component_of.get(&from);
    let mut previous: FxMap<i64, i64> = FxMap::default();
    previous.insert(from, -1);
    let mut queue = vec![from];
    let mut head = 0;
    while head < queue.len() {
        let node = queue[head];
        head += 1;
        work.one()?;
        for &next in graph.edges_of(node) {
            if component_of.get(&next) != component || previous.contains_key(&next) {
                continue;
            }
            previous.insert(next, node);
            if next == to {
                let mut path = Vec::new();
                let mut at = next;
                while at >= 0 {
                    path.push(at);
                    at = previous.get(&at).copied().unwrap_or(-1);
                }
                path.reverse();
                return Ok(path);
            }
            queue.push(next);
        }
    }
    Ok(vec![from])
}

/// Every path, streamed to `visit`; refused up front with the exact count
/// when listing them all could outrun the budget, so a listing is never cut
/// short.
pub fn all_paths(
    graph: &Subgraph,
    work: &mut Work,
    visit: &mut dyn FnMut(Vec<i64>) -> Done<()>,
) -> Done<()> {
    let PathCount { count, longest } = count_paths(graph, work)?;
    let bound = listing_bound(&count, longest);
    if !affords(work, &bound) {
        return Err(paths_error(graph.source, &count, &bound, work.left()));
    }
    let condensed = condense(graph, work, None, true)?;
    paths_with(graph, &condensed, &graph.roots, f64::INFINITY, work, visit)
}

#[derive(Clone, Copy)]
struct Choice {
    exit: i64,
    next: Option<i64>,
}

struct Frame {
    base: usize,
    choices: Rc<Vec<Choice>>,
    at: usize,
}

/// Paths from `roots` over a condensation already built, so many root sets
/// share one.
pub fn paths_with(
    graph: &Subgraph,
    condensed: &Condensed,
    roots: &[i64],
    limit: f64,
    work: &mut Work,
    visit: &mut dyn FnMut(Vec<i64>) -> Done<()>,
) -> Done<()> {
    let Condensed {
        component_of,
        members,
        ..
    } = condensed;
    let targets: FxSet<i64> = graph.targets.iter().copied().collect();
    let mut left = limit;
    // Each component's exits, and each route inside one, are found once.
    let mut exits: FxMap<Option<usize>, Rc<Vec<Choice>>> = FxMap::default();
    let mut routes: FxMap<i64, FxMap<i64, Rc<Vec<i64>>>> = FxMap::default();
    let mut choices_of = |entry: i64| -> Rc<Vec<Choice>> {
        let component = component_of.get(&entry).copied();
        if let Some(known) = exits.get(&component) {
            return known.clone();
        }
        let mut choices = Vec::new();
        for &node in component
            .and_then(|at| members.get(at))
            .map_or(&[][..], Vec::as_slice)
        {
            if targets.contains(&node) {
                choices.push(Choice {
                    exit: node,
                    next: None,
                });
            }
            for &next in graph.edges_of(node) {
                if component_of.get(&next).copied() != component {
                    choices.push(Choice {
                        exit: node,
                        next: Some(next),
                    });
                }
            }
        }
        let choices = Rc::new(choices);
        exits.insert(component, choices.clone());
        choices
    };
    for &root in roots {
        let mut path: Vec<i64> = Vec::new();
        let mut stack = vec![Frame {
            base: 0,
            choices: choices_of(root),
            at: 0,
        }];
        let mut entries = vec![root];
        while let Some(frame) = stack.last_mut() {
            let entry = entries.last().copied().unwrap_or(0);
            if frame.at == frame.choices.len() {
                stack.pop();
                entries.pop();
                continue;
            }
            let choice = frame.choices[frame.at];
            frame.at += 1;
            let base = frame.base;
            path.truncate(base);
            let by_exit = routes.entry(entry).or_default();
            let route = match by_exit.get(&choice.exit) {
                Some(route) => route.clone(),
                None => {
                    let route = Rc::new(inside(graph, component_of, entry, choice.exit, work)?);
                    by_exit.insert(choice.exit, route.clone());
                    route
                }
            };
            path.extend_from_slice(&route);
            let Some(next) = choice.next else {
                let before = left;
                left -= 1.0;
                if before <= 0.0 {
                    return Ok(());
                }
                work.steps(path.len())?;
                visit(path.clone())?;
                continue;
            };
            stack.push(Frame {
                base: path.len(),
                choices: choices_of(next),
                at: 0,
            });
            entries.push(next);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::{Subgraph, all_paths, count_paths};
    use crate::counts::Count;
    use crate::work::Work;

    #[test]
    fn crosses_a_cycle_once() {
        let mut graph = Subgraph::new(0, vec![0], vec![0, 1, 2, 3], vec![3]);
        graph.set_edges(0, vec![1]);
        graph.set_edges(1, vec![2, 3]);
        graph.set_edges(2, vec![1]);
        let unlimited = f64::INFINITY;
        let mut work = Work::new("query", unlimited, unlimited, unlimited, Instant::now());
        let counted = count_paths(&graph, &mut work).unwrap();
        assert_eq!(counted.count, Count::Small(1));
        assert_eq!(counted.longest, 4);
        let mut paths = Vec::new();
        all_paths(&graph, &mut work, &mut |path| {
            paths.push(path);
            Ok(())
        })
        .unwrap();
        assert_eq!(paths, vec![vec![0, 1, 3]]);
    }
}
