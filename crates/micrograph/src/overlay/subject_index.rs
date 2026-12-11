use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::sync::Arc;

use crate::graph::spec::{Level, PathTrie, Spec, UnionPart, Walk};
use crate::overlay::subject_graph::Graph;
use crate::util::bytes::arc_slice_bytes;
use crate::work::{Cache, Done, Work, error};

#[derive(Clone)]
pub struct List(Arc<[i32]>);

impl List {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = i32> + '_ {
        self.0.iter().copied()
    }

    pub fn at_each(
        &self,
        positions: impl Iterator<Item = u32>,
    ) -> impl Iterator<Item = (u32, i32)> {
        positions.map(|at| (at, self.0[at as usize]))
    }

    /// Whether both are one list, not just equal ones.
    pub fn same(&self, other: &List) -> bool {
        self.address() == other.address()
    }

    /// An address no other list has while this one lives.
    pub fn address(&self) -> usize {
        Arc::as_ptr(&self.0).cast::<i32>() as usize
    }

    pub fn bytes(&self) -> usize {
        arc_slice_bytes(&self.0)
    }
}

impl From<Vec<i32>> for List {
    fn from(nodes: Vec<i32>) -> List {
        List(nodes.into())
    }
}

impl From<&[i32]> for List {
    fn from(nodes: &[i32]) -> List {
        List(nodes.into())
    }
}

/// The lists of `GraphSubjectIndex` the engine reads: each distinct tree
/// listed once.
pub struct SubjectIndex {
    // A list below the top is kept by the prefix's last position, which alone
    // fixes it, but a union's, which the level above fixes too.
    lists: Cache<String, Cache<i32, List>>,
    union_lists: Cache<String, Cache<(i32, i32), List>>,
    walks: Cache<String, Cache<i32, List>>,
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
                return Ok(found.clone());
            }
            let list = self.union(spec, graph, parts, above, key, work)?;
            // `unions` holds this list's bytes.
            self.union_lists
                .keep_within(work, memo_key, (above, key), list.clone(), 0)?;
            return Ok(list);
        }
        if let Some(found) = self.lists.get(memo_key).and_then(|memo| memo.get(&key)) {
            return Ok(found.clone());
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
        Ok(list)
    }

    fn walk_of(
        &mut self,
        graph: &mut Graph,
        node: i32,
        walk: &Walk,
        work: &mut Work,
    ) -> Done<List> {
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
        self.walks
            .keep_within(work, walk.name.as_str(), node, found.clone(), found.bytes())?;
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
