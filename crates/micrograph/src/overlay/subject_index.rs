use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

use std::sync::Arc;

use crate::overlay::subject_graph::Graph;
use crate::spec::{Level, PathTrie, Spec, UnionPart, Walk};
use crate::util::bytes::arc_slice_bytes;
use crate::util::order::sort_cost;
use crate::util::packed::Packed;
use crate::work::{Cache, Done, Work, error};

pub type List = Packed;

/// Where a walk first lists each of its roots, by root.
pub type RootsAt = Arc<[(i32, u32)]>;

#[derive(Clone)]
struct Walked {
    list: List,
    roots: RootsAt,
}

/// The lists of `GraphSubjectIndex` the engine reads: each distinct tree
/// listed once.
pub struct SubjectIndex {
    // A list below the top is kept by the prefix's last position, which alone
    // fixes it, but a union's, which the level above fixes too.
    lists: Cache<String, Cache<i32, List>>,
    union_lists: Cache<String, Cache<(i32, i32), List>>,
    walks: Cache<String, Cache<i32, Walked>>,
    unions: Cache<String, List>,
    marks: Vec<u32>,
    turn: u32,
}

impl SubjectIndex {
    pub fn new(size: usize) -> SubjectIndex {
        SubjectIndex {
            lists: Cache::default(),
            union_lists: Cache::default(),
            walks: Cache::default(),
            unions: Cache::default(),
            marks: vec![0; size],
            turn: 0,
        }
    }

    pub fn drop_run(&mut self, run: u64) {
        self.lists.drop_run_within(run);
        self.union_lists.drop_run_within(run);
        self.walks.drop_run_within(run);
        self.unions.drop_run(run);
    }

    /// The positions one level below `prefix`, listed and charged on first use.
    pub fn list_below(
        &mut self,
        spec: &Spec,
        graph: &mut Graph,
        kind: &str,
        prefix: &[i32],
        work: &mut Work,
    ) -> Done<List> {
        Ok(self
            .list_and_roots_below(spec, graph, kind, prefix, work)?
            .0)
    }

    /// The list below `prefix`, and when a walk lists it, where it lists its
    /// roots.
    pub fn list_and_roots_below(
        &mut self,
        spec: &Spec,
        graph: &mut Graph,
        kind: &str,
        prefix: &[i32],
        work: &mut Work,
    ) -> Done<(List, Option<RootsAt>)> {
        let level = prefix.len();
        let Some(subject) = spec.subject(kind) else {
            return error(format!("No subject kind {kind}"));
        };
        let Some(at) = subject.levels.get(level) else {
            return error(format!("{kind} has no level {level}"));
        };
        if let Level::Block { kind } = at {
            work.steps(graph.block(*kind).len())?;
            // Copied on every read, so not worth packing.
            return Ok((List::plain(graph.block(*kind)), None));
        }
        let key = level
            .checked_sub(1)
            .and_then(|above| prefix.get(above))
            .copied()
            .unwrap_or(-1);
        if let Level::Walk { walk, .. } = at {
            let walk = spec.walk_named(walk)?;
            let walked = self.walk_of(graph, key, walk, work)?;
            return Ok((walked.list, Some(walked.roots)));
        }
        let memo_key = subject.keys.get(level).map_or("", String::as_str);
        let above = level
            .checked_sub(2)
            .and_then(|at| prefix.get(at))
            .copied()
            .unwrap_or(-1);
        if let Level::Union { parts, .. } = at {
            if let Some(found) = self
                .union_lists
                .get(memo_key)
                .and_then(|memo| memo.get(&(above, key)))
            {
                return Ok((found.clone(), None));
            }
            let list = self.union(spec, graph, parts, above, key, work)?;
            // `unions` holds this list's bytes.
            self.union_lists
                .keep_within(work, memo_key, (above, key), list.clone(), 0)?;
            return Ok((list, None));
        }
        if let Some(found) = self.lists.get(memo_key).and_then(|memo| memo.get(&key)) {
            return Ok((found.clone(), None));
        }
        let list: List = match at {
            Level::Slot { slot, .. } => {
                let targets = graph.targets(key, *slot)?;
                work.steps(targets.len())?;
                targets.into()
            }
            Level::Reach {
                roots,
                step,
                collect,
                reached,
                kind,
            } => self.reach(graph, roots, *step, collect, *reached, *kind, key, work)?,
            Level::Block { .. } | Level::Walk { .. } | Level::Union { .. } => unreachable!(),
        };
        self.lists
            .keep_within(work, memo_key, key, list.clone(), list.bytes())?;
        Ok((list, None))
    }

    fn walk_of(
        &mut self,
        graph: &mut Graph,
        node: i32,
        walk: &Walk,
        work: &mut Work,
    ) -> Done<Walked> {
        if let Some(found) = self
            .walks
            .get(walk.name.as_str())
            .and_then(|memo| memo.get(&node))
        {
            return Ok(found.clone());
        }
        let replaced = match walk.rewrite {
            Some(_) => Some(graph.rewrites(node, walk, work)?),
            None => None,
        };
        let roots = graph.targets(node, walk.roots)?.to_vec();
        let found = self.walk(graph, &roots, replaced.as_deref(), walk, work)?;
        let bytes = found.list.bytes() + arc_slice_bytes(&found.roots);
        self.walks
            .keep_within(work, walk.name.as_str(), node, found.clone(), bytes)?;
        Ok(found)
    }

    // Parents that list the same nodes in every part share their union.
    fn union(
        &mut self,
        spec: &Spec,
        graph: &mut Graph,
        parts: &[UnionPart],
        above: i32,
        node: i32,
        work: &mut Work,
    ) -> Done<List> {
        let mut keys = vec![above.to_string()];
        for part in parts {
            match part {
                UnionPart::Each { each, walk } => {
                    let listed: Vec<String> = graph
                        .targets(node, *each)?
                        .iter()
                        .map(i32::to_string)
                        .collect();
                    keys.push(format!("{walk}:{}", listed.join(",")));
                }
                UnionPart::Level { walk, .. } => keys.push(walk.clone()),
            }
        }
        let key = keys.join("|");
        if let Some(known) = self.unions.get(&key) {
            return Ok(known.clone());
        }
        let mut lists = Vec::new();
        for part in parts {
            match part {
                UnionPart::Each { each, walk } => {
                    let walk = spec.walk_named(walk)?;
                    for each in graph.targets(node, *each)?.to_vec() {
                        lists.push(self.walk_of(graph, each, walk, work)?.list);
                    }
                }
                UnionPart::Level { walk, .. } => {
                    let walk = spec.walk_named(walk)?;
                    lists.push(self.walk_of(graph, above, walk, work)?.list);
                }
            }
        }
        let turn = self.next_turn();
        let mut union = Vec::new();
        for list in &lists {
            work.steps(list.len())?;
            for dependency in list.iter() {
                if self.mark(dependency, turn) {
                    union.push(dependency);
                }
            }
        }
        let union = List::from(union);
        self.unions.keep(work, key, union.clone(), union.bytes())?;
        Ok(union)
    }

    fn next_turn(&mut self) -> u32 {
        if self.turn == u32::MAX {
            self.marks.fill(0);
            self.turn = 0;
        }
        self.turn += 1;
        self.turn
    }

    // Out-of-range positions mark as the typed array would: never, so always new.
    fn mark(&mut self, node: i32, turn: u32) -> bool {
        match usize::try_from(node)
            .ok()
            .and_then(|at| self.marks.get_mut(at))
        {
            Some(mark) if *mark == turn => false,
            Some(mark) => {
                *mark = turn;
                true
            }
            None => true,
        }
    }

    fn walk(
        &mut self,
        graph: &Graph,
        roots: &[i32],
        replaced: Option<&HashMap<i32, i32>>,
        walk: &Walk,
        work: &mut Work,
    ) -> Done<Walked> {
        // `step` is a slot of the walk's node kind, so a node of another kind
        // has no steps; a position the document lacks is no node (QL §1).
        let steps = |node: i32| -> Done<&[i32]> {
            match graph.kind_of(node) {
                kind if kind == walk.node => graph.targets(node, walk.step),
                kind if kind >= 0 => Ok(&[]),
                _ => error(format!("The document has no node at {node}")),
            }
        };
        let replaced = replaced.filter(|map| !map.is_empty());
        let turn = self.next_turn();
        work.steps(roots.len())?;
        let mut listed = Vec::new();
        let mut first_at = Vec::with_capacity(roots.len());
        let mut seen_roots = Vec::new();
        let mut stack: Vec<std::slice::Iter<i32>> = Vec::new();
        for &root in roots {
            if self.mark(root, turn) {
                first_at.push((root, listed.len() as u32));
                listed.push(root);
                let next = steps(root)?;
                work.steps(next.len())?;
                stack.push(next.iter());
            } else {
                seen_roots.push(root);
            }
            while let Some(top) = stack.last_mut() {
                let Some(&child) = top.next() else {
                    stack.pop();
                    continue;
                };
                let child = replaced
                    .and_then(|map| map.get(&child))
                    .copied()
                    .unwrap_or(child);
                if self.mark(child, turn) {
                    listed.push(child);
                    let next = steps(child)?;
                    work.steps(next.len())?;
                    stack.push(next.iter());
                }
            }
        }
        let roots = roots_at(&listed, first_at, seen_roots, work)?;
        Ok(Walked {
            list: listed.into(),
            roots,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn reach(
        &mut self,
        graph: &Graph,
        roots: &[PathTrie],
        step: usize,
        collect: &[PathTrie],
        reached: usize,
        kind: i32,
        from: i32,
        work: &mut Work,
    ) -> Done<List> {
        let turn = self.next_turn();
        let mut found = HashSet::default();
        let mut pending = Vec::new();
        let mut starts = Vec::new();
        each_leaf(graph, from, roots, &mut |targets| {
            starts.extend_from_slice(targets)
        })?;
        work.steps(starts.len())?;
        for node in starts {
            if self.mark(node, turn) {
                pending.push(node);
            }
        }
        each_leaf(graph, from, collect, &mut |targets| {
            found.extend(targets.iter().copied())
        })?;
        work.steps(found.len())?;
        while let Some(node) = pending.pop() {
            let collected = graph.targets(node, reached)?;
            let next = graph.targets(node, step)?;
            work.steps(1 + collected.len() + next.len())?;
            for &target in collected {
                if graph.kind_of(target) == kind {
                    found.insert(target);
                }
            }
            for &next in next {
                if self.mark(next, turn) {
                    pending.push(next);
                }
            }
        }
        let mut found: Vec<i32> = found.into_iter().collect();
        found.sort_unstable();
        Ok(found.into())
    }
}

fn each_leaf(
    graph: &Graph,
    from: i32,
    tries: &[PathTrie],
    visit: &mut dyn FnMut(&[i32]),
) -> Done<()> {
    for trie in tries {
        let targets = graph.targets(from, trie.slot)?;
        if trie.leaf {
            visit(targets);
        }
        if !trie.below.is_empty() {
            for &target in targets {
                each_leaf(graph, target, &trie.below, visit)?;
            }
        }
    }
    Ok(())
}

fn roots_at(
    listed: &[i32],
    mut first_at: Vec<(i32, u32)>,
    mut seen_roots: Vec<i32>,
    work: &mut Work,
) -> Done<RootsAt> {
    work.step(sort_cost(first_at.len()))?;
    first_at.sort_unstable();
    if !seen_roots.is_empty() {
        work.step(sort_cost(seen_roots.len()))?;
        seen_roots.sort_unstable();
        seen_roots.dedup();
        seen_roots.retain(|root| {
            first_at
                .binary_search_by_key(root, |&(listed, _)| listed)
                .is_err()
        });
        let (mut left, mut read) = (seen_roots.len(), 0);
        for (at, &node) in listed.iter().enumerate() {
            if left == 0 {
                break;
            }
            read += 1;
            if seen_roots.binary_search(&node).is_ok() {
                first_at.push((node, at as u32));
                left -= 1;
            }
        }
        work.steps(read)?;
        work.step(sort_cost(first_at.len()))?;
        first_at.sort_unstable();
    }
    Ok(first_at.into())
}
