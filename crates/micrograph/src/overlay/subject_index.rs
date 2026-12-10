use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::sync::Arc;

use crate::graph::spec::{Level, PathTrie, Spec, UnionPart, Walk};
use crate::overlay::subject_graph::Graph;
use crate::work::{Done, Work, error};

pub type List = Arc<[i32]>;

/// The lists of `GraphSubjectIndex` the engine reads: each distinct tree
/// listed once.
pub struct SubjectIndex {
    lists: HashMap<String, HashMap<i32, List>>,
    union_lists: HashMap<String, HashMap<i32, HashMap<i32, List>>>,
    walks: HashMap<String, HashMap<i32, List>>,
    unions: HashMap<String, List>,
    marks: Vec<u32>,
    turn: u32,
}

impl SubjectIndex {
    pub fn new(size: usize) -> SubjectIndex {
        SubjectIndex {
            lists: HashMap::default(),
            union_lists: HashMap::default(),
            walks: HashMap::default(),
            unions: HashMap::default(),
            marks: vec![0; size],
            turn: 0,
        }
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
        self.list(spec, graph, kind, prefix.len(), prefix, work)
    }

    fn list(
        &mut self,
        spec: &Spec,
        graph: &mut Graph,
        kind: &str,
        level: usize,
        prefix: &[i32],
        work: &mut Work,
    ) -> Done<List> {
        let Some(subject) = spec.subject(kind) else {
            return error(format!("No subject kind {kind}"));
        };
        let Some(at) = subject.levels.get(level) else {
            return error(format!("{kind} has no level {level}"));
        };
        if let Level::Block { kind } = at {
            work.steps(graph.block(*kind).len())?;
            return Ok(graph.block(*kind).into());
        }
        let key = level
            .checked_sub(1)
            .and_then(|above| prefix.get(above))
            .copied()
            .unwrap_or(-1);
        if let Level::Walk { walk, .. } = at {
            let walk = walk_named(spec, walk)?;
            return self.walk_of(graph, key, walk, work);
        }
        let memo_key = subject.keys.get(level).cloned().unwrap_or_default();
        let above = level
            .checked_sub(2)
            .and_then(|at| prefix.get(at))
            .copied()
            .unwrap_or(-1);
        if let Some(found) = self
            .memo(at, &memo_key, above)
            .and_then(|memo| memo.get(&key))
        {
            return Ok(found.clone());
        }
        let list: List = match at {
            Level::Slot { slot, .. } => {
                let targets = graph.targets(key, *slot)?;
                work.steps(targets.len())?;
                targets.into()
            }
            Level::Union { parts, .. } => self.union(spec, graph, parts, above, key, work)?,
            Level::Reach {
                roots,
                step,
                collect,
                reached,
                kind,
            } => self.reach(graph, roots, *step, collect, *reached, *kind, key, work)?,
            Level::Block { .. } | Level::Walk { .. } => unreachable!(),
        };
        let memo = match at {
            Level::Union { .. } => self
                .union_lists
                .entry(memo_key)
                .or_default()
                .entry(above)
                .or_default(),
            _ => self.lists.entry(memo_key).or_default(),
        };
        memo.insert(key, list.clone());
        Ok(list)
    }

    // A list below the top is kept by the prefix's last position, which alone
    // fixes it, but a union's, which the level above fixes too.
    fn memo(&self, level: &Level, key: &str, above: i32) -> Option<&HashMap<i32, List>> {
        match level {
            Level::Union { .. } => self.union_lists.get(key)?.get(&above),
            _ => self.lists.get(key),
        }
    }

    fn walk_of(
        &mut self,
        graph: &mut Graph,
        node: i32,
        walk: &Walk,
        work: &mut Work,
    ) -> Done<List> {
        if let Some(found) = self.walks.get(&walk.name).and_then(|memo| memo.get(&node)) {
            return Ok(found.clone());
        }
        let replaced = match walk.rewrite {
            Some(_) => Some(graph.rewrites(node, walk)?),
            None => None,
        };
        let roots = graph.targets(node, walk.roots)?.to_vec();
        let found = self.walk(graph, &roots, replaced.as_deref(), walk, work)?;
        self.walks
            .entry(walk.name.clone())
            .or_default()
            .insert(node, found.clone());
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
                    let walk = walk_named(spec, walk)?;
                    for each in graph.targets(node, *each)?.to_vec() {
                        lists.push(self.walk_of(graph, each, walk, work)?);
                    }
                }
                UnionPart::Level { walk, .. } => {
                    let walk = walk_named(spec, walk)?;
                    lists.push(self.walk_of(graph, above, walk, work)?);
                }
            }
        }
        let turn = self.next_turn();
        let mut union = Vec::new();
        for list in &lists {
            work.steps(list.len())?;
            for &dependency in list.iter() {
                if self.mark(dependency, turn) {
                    union.push(dependency);
                }
            }
        }
        let union: List = union.into();
        self.unions.insert(key, union.clone());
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
    ) -> Done<List> {
        // `step` is a slot of the walk's node kind, so a node of another kind
        // has no steps; a position the document lacks is no node (QL §1).
        let steps = |node: i32| -> Done<&[i32]> {
            match graph.kind_of(node) {
                kind if kind == walk.node => graph.targets(node, walk.step),
                kind if kind >= 0 => Ok(&[]),
                _ => error(format!("The document has no node at {node}")),
            }
        };
        let turn = self.next_turn();
        work.steps(roots.len())?;
        let mut listed = Vec::new();
        let mut stack: Vec<(&[i32], usize)> = Vec::new();
        for &root in roots {
            if self.mark(root, turn) {
                listed.push(root);
                stack.push((steps(root)?, 0));
            }
            while let Some(top) = stack.last_mut() {
                if top.1 == top.0.len() {
                    stack.pop();
                    continue;
                }
                let child = top.0[top.1];
                top.1 += 1;
                work.one()?;
                let child = replaced
                    .and_then(|map| map.get(&child))
                    .copied()
                    .unwrap_or(child);
                if self.mark(child, turn) {
                    listed.push(child);
                    stack.push((steps(child)?, 0));
                }
            }
        }
        Ok(listed.into())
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

fn walk_named<'a>(spec: &'a Spec, name: &str) -> Done<&'a Walk> {
    match spec.walk(name) {
        Some(walk) => Ok(walk),
        None => error(format!("The spec has no walk {name}")),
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
