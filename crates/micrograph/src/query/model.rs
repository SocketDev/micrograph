use std::sync::OnceLock;

use crate::graph::records::Records;
use crate::graph::spec::{Spec, Walk};
use crate::query::hits::{Components, Lists, Replace};
use crate::util::interner::Symbol;
use crate::work::{Done, Work, error};
use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};

pub const MANY: i32 = -1;
pub const NONE: i32 = -2;

fn lists(size: usize, of: impl Fn(usize) -> Option<Vec<i32>>) -> Lists {
    let mut start = Vec::with_capacity(size + 1);
    let mut targets = Vec::new();
    start.push(0);
    for at in 0..size {
        if let Some(list) = of(at) {
            targets.extend_from_slice(&list);
        }
        start.push(targets.len() as i32);
    }
    Lists { start, targets }
}

fn lists_of<'a>(size: usize, of: impl Fn(usize) -> Option<&'a [i32]>) -> Lists {
    let mut start = Vec::with_capacity(size + 1);
    let mut targets = Vec::new();
    start.push(0);
    for at in 0..size {
        if let Some(list) = of(at) {
            targets.extend_from_slice(list);
        }
        start.push(targets.len() as i32);
    }
    Lists { start, targets }
}

fn no_lists() -> Lists {
    Lists {
        start: vec![0],
        targets: Vec::new(),
    }
}

pub fn reverse_of(size: usize, forward: &Lists) -> Lists {
    let mut start = vec![0i32; size + 1];
    for &target in &forward.targets {
        if let Some(slot) = usize::try_from(target)
            .ok()
            .and_then(|at| start.get_mut(at + 1))
        {
            *slot += 1;
        }
    }
    for at in 0..size {
        start[at + 1] += start[at];
    }
    let mut fill: Vec<i32> = start[..size].to_vec();
    let mut sources = vec![0i32; forward.targets.len()];
    for from in 0..size.min(forward.count()) {
        for &target in forward.of(from as i32) {
            if let Some(next) = usize::try_from(target).ok().and_then(|at| fill.get_mut(at)) {
                if let Some(slot) = sources.get_mut(*next as usize) {
                    *slot = from as i32;
                }
                *next += 1;
            }
        }
    }
    Lists {
        start,
        targets: sources,
    }
}

fn keyed(size: usize, keys: &[i32]) -> Lists {
    let mut start = vec![0i32; size + 1];
    let keys_in = |key: i32| usize::try_from(key).ok().filter(|&key| key < size);
    for &key in keys {
        if let Some(key) = keys_in(key) {
            start[key + 1] += 1;
        }
    }
    for at in 0..size {
        start[at + 1] += start[at];
    }
    let mut fill: Vec<i32> = start[..size].to_vec();
    let mut values = vec![0i32; start[size] as usize];
    for (at, &key) in keys.iter().enumerate() {
        if let Some(key) = keys_in(key) {
            values[fill[key] as usize] = at as i32;
            fill[key] += 1;
        }
    }
    Lists {
        start,
        targets: values,
    }
}

// No recursion, as a walk can be deeper than the call stack allows. Each
// component comes after every component it reaches.
pub fn for_each_strongly_connected(edges: &Lists, visit: &mut dyn FnMut(&mut Vec<i32>)) {
    let size = edges.count();
    let mut order = vec![-1i32; size];
    let mut low = vec![0i32; size];
    let mut open = vec![false; size];
    let mut stack: Vec<i32> = Vec::new();
    let mut path: Vec<i32> = Vec::new();
    let mut next_edge: Vec<i32> = Vec::new();
    let mut visited = 0;
    let enter = |node: i32,
                 order: &mut Vec<i32>,
                 low: &mut Vec<i32>,
                 open: &mut Vec<bool>,
                 stack: &mut Vec<i32>,
                 path: &mut Vec<i32>,
                 next_edge: &mut Vec<i32>,
                 visited: &mut i32| {
        order[node as usize] = *visited;
        low[node as usize] = *visited;
        *visited += 1;
        stack.push(node);
        open[node as usize] = true;
        path.push(node);
        next_edge.push(edges.start[node as usize]);
    };
    let mut members = Vec::new();
    for root in 0..size as i32 {
        if order[root as usize] != -1 {
            continue;
        }
        enter(
            root,
            &mut order,
            &mut low,
            &mut open,
            &mut stack,
            &mut path,
            &mut next_edge,
            &mut visited,
        );
        while let Some(&node) = path.last() {
            let depth = path.len() - 1;
            let edge = next_edge[depth];
            if edge < edges.start[node as usize + 1] {
                next_edge[depth] = edge + 1;
                let target = edges.targets[edge as usize];
                // A dangling target names no node of the walk.
                let Some(&seen) = usize::try_from(target).ok().and_then(|at| order.get(at)) else {
                    continue;
                };
                if seen == -1 {
                    enter(
                        target,
                        &mut order,
                        &mut low,
                        &mut open,
                        &mut stack,
                        &mut path,
                        &mut next_edge,
                        &mut visited,
                    );
                } else if open[target as usize] {
                    low[node as usize] = low[node as usize].min(order[target as usize]);
                }
                continue;
            }
            path.pop();
            next_edge.pop();
            if let Some(&parent) = path.last() {
                low[parent as usize] = low[parent as usize].min(low[node as usize]);
            }
            if low[node as usize] == order[node as usize] {
                members.clear();
                loop {
                    let member = stack.pop().unwrap_or(node);
                    open[member as usize] = false;
                    members.push(member);
                    if member == node {
                        break;
                    }
                }
                members.sort_unstable();
                visit(&mut members);
            }
        }
    }
}

/// Strongly connected components, numbered so each comes after those it reaches.
fn components_of(size: usize, edges: &Lists) -> Components {
    let mut of = vec![-1i32; size];
    let mut order = Vec::new();
    let mut start = vec![0i32];
    for_each_strongly_connected(edges, &mut |component| {
        let index = start.len() as i32 - 1;
        for &member in component.iter() {
            of[member as usize] = index;
            order.push(member);
        }
        start.push(order.len() as i32);
    });
    Components {
        of,
        members: Lists {
            start,
            targets: order,
        },
    }
}

/// The rewrite of a walk source: each `from` read as its `to`, keys in the
/// order a Map built from the pairs would iterate them.
pub struct Context {
    pub pairs: Vec<i32>,
    pub to_keys: Vec<i32>,
    pub from_keys: Vec<i32>,
}

fn first_seen(values: impl Iterator<Item = i32>) -> Vec<i32> {
    let mut seen = FxSet::default();
    values.filter(|&value| seen.insert(value)).collect()
}

/// One declared walk of a document, laid out for queries, as
/// `GraphQueryModel` lays it out.
pub struct Model {
    pub size: usize,
    pub walk: usize,
    pub kinds: Vec<i32>,
    pub step: Lists,
    pub reverse_step: Lists,
    pub roots: Lists,
    pub root_listers: Lists,
    pub rewrites: Lists,
    pub pair_from: Vec<i32>,
    pub pair_to: Vec<i32>,
    pub subject_of: Vec<i32>,
    pub crossing: Vec<u8>,
    pub unresolved: Vec<u8>,
    pub enter: Option<Lists>,
    pub owners: Option<Lists>,
    names: Vec<Option<Symbol>>,
    pub by_subject: Lists,
    pub by_into: Lists,
    pub contexts: Vec<Context>,
    pub identity_of: Vec<i32>,
    pub identity_roots: Lists,
    pub identity_context: Vec<i32>,
    pub identity_sources: Lists,
    pub is_from: Vec<u8>,
    pub replace: Vec<Replace>,
    pub replacing_to: Lists,
    // The values `identitiesReplacingTo` holds, keys a pair leaves unset included.
    replacing_held: usize,
    pub full: Components,
    // Empty when the walk rewrites nothing, and the cut graph is the full one.
    pub cut: Components,
    pub frontiers: Lists,
    pub frontier_of: Vec<i32>,
    shadows: Vec<OnceLock<Vec<i32>>>,
}

impl Model {
    fn new(spec: &Spec, walk_at: usize, records: &Records) -> Model {
        let walk = &spec.walks[walk_at];
        let size = records.size;
        let kinds: Vec<i32> = (0..size as i32).map(|at| records.kind_of(at)).collect();
        let slot = |kind: i32, at: usize, of: Option<usize>| -> Option<&[i32]> {
            let of = of?;
            (kinds[at] == kind && kind >= 0).then(|| records.list(at as i32, of))
        };
        let step = lists_of(size, |at| slot(walk.node, at, Some(walk.step)));
        let reverse_step = reverse_of(size, &step);
        let roots = lists_of(size, |at| slot(walk.from, at, Some(walk.roots)));
        let root_listers = reverse_of(size, &roots);
        let rewrite = walk.rewrite;
        let rewrites = lists_of(size, |at| {
            slot(walk.from, at, rewrite.map(|rewrite| rewrite.slot))
        });
        let pair_kind = rewrite.map_or(-1, |rewrite| {
            spec.kind(walk.from)
                .and_then(|kind| kind.forms.get(kind.default_form))
                .and_then(|form| form.slots.get(rewrite.slot))
                .map_or(-1, |slot| slot.target_kind)
        });
        let pair = |of: Option<usize>| -> Vec<i32> {
            (0..size)
                .map(|at| {
                    slot(pair_kind, at, of)
                        .and_then(|list| list.first().copied())
                        .unwrap_or(-1)
                })
                .collect()
        };
        let pair_from = pair(rewrite.map(|rewrite| rewrite.from));
        let pair_to = pair(rewrite.map(|rewrite| rewrite.to));
        let mut subject_of = vec![-1; size];
        let mut crossing = vec![0u8; size];
        let mut unresolved = vec![0u8; size];
        let mut subject_keys = vec![-1; size];
        let mut into_keys = vec![-1; size];
        for at in 0..size {
            if kinds[at] != walk.node || kinds[at] < 0 {
                continue;
            }
            if let Some(flag) = walk.unresolved {
                let form = records.form_of(at as i32).unwrap_or(0);
                let flagged = spec
                    .kind(kinds[at])
                    .and_then(|kind| kind.forms.get(form))
                    .and_then(|form| form.flags.get(flag))
                    .copied()
                    .unwrap_or(false);
                if flagged {
                    unresolved[at] = 1;
                }
            }
            if let Some(cross) = walk.cross
                && let Some(&subject) = records.list(at as i32, cross.via).first()
            {
                subject_of[at] = subject;
                if records.kind_of(subject) == cross.into {
                    crossing[at] = 1;
                    into_keys[at] = subject;
                } else {
                    subject_keys[at] = subject;
                }
            }
        }
        let by_subject = keyed(size, &subject_keys);
        let by_into = keyed(size, &into_keys);
        let enter = walk
            .cross
            .map(|cross| lists_of(size, |at| slot(cross.into, at, Some(cross.enter))));
        let owners = enter.as_ref().map(|enter| reverse_of(size, enter));
        let names = (0..size)
            .map(|at| match walk.cross {
                Some(cross) if kinds[at] == walk.from && kinds[at] >= 0 => {
                    records.symbol(at as i32, cross.match_)
                }
                _ => None,
            })
            .collect();
        Model {
            size,
            walk: walk_at,
            kinds,
            step,
            reverse_step,
            roots,
            root_listers,
            rewrites,
            pair_from,
            pair_to,
            subject_of,
            crossing,
            unresolved,
            enter,
            owners,
            names,
            by_subject,
            by_into,
            contexts: Vec::new(),
            identity_of: vec![-1; size],
            identity_roots: no_lists(),
            identity_context: Vec::new(),
            identity_sources: no_lists(),
            is_from: vec![0; size],
            replace: Vec::new(),
            replacing_to: no_lists(),
            replacing_held: 0,
            full: Components {
                of: Vec::new(),
                members: no_lists(),
            },
            cut: Components {
                of: Vec::new(),
                members: no_lists(),
            },
            frontiers: no_lists(),
            frontier_of: Vec::new(),
            shadows: Vec::new(),
        }
    }

    /// The values `GraphQueryModel.held` counts at the same point of a load.
    fn held(&self, loaded: Loaded) -> f64 {
        let adjacency = |lists: &Lists| lists.start.len() + lists.targets.len();
        let size = self.size;
        let mut held = adjacency(&self.step)
            + adjacency(&self.reverse_step)
            + adjacency(&self.roots)
            + adjacency(&self.root_listers)
            + adjacency(&self.rewrites)
            + self.enter.as_ref().map_or(0, adjacency)
            + self.owners.as_ref().map_or(0, adjacency)
            + adjacency(&self.by_subject)
            + adjacency(&self.by_into)
            // kinds, pairFrom, pairTo, subjectOf, crossing, unresolved, identityOf, isFrom, names
            + 9 * size;
        if loaded.full {
            held += adjacency(&self.full.members) + self.full.of.len();
        }
        if loaded.cut {
            held += adjacency(&self.cut.members) + self.cut.of.len();
        }
        for context in &self.contexts {
            held += context.pairs.len() + 2 * (context.to_keys.len() + context.from_keys.len());
        }
        held += self.identity_roots.targets.len()
            + self.identity_sources.targets.len()
            + self.identity_context.len();
        held += self.replacing_held;
        held += self.frontiers.targets.len() + self.frontier_of.len();
        held as f64
    }

    pub fn has_rewrites(&self) -> bool {
        self.contexts.len() > 1
    }

    // Each phase is charged as it ends, so a run's limits stop a load midway.
    pub fn load(spec: &Spec, walk_name: &str, records: &Records, work: &mut Work) -> Done<Model> {
        let Some(walk_at) = spec.walks.iter().position(|walk| walk.name == walk_name) else {
            return error(format!("The spec has no walk {walk_name}"));
        };
        let mut model = Model::new(spec, walk_at, records);
        let mut charged = 0.0;
        let mut loaded = Loaded::default();
        let mut phase =
            |model: &Model, loaded: Loaded, steps: usize, work: &mut Work| -> Done<()> {
                work.steps(steps)?;
                let held = model.held(loaded);
                work.hold(held - charged)?;
                charged = held;
                Ok(())
            };
        let linear = model.size + model.step.targets.len();
        phase(
            &model,
            loaded,
            linear + model.roots.targets.len() + model.rewrites.targets.len(),
            work,
        )?;
        model.index_identities(&spec.walks[walk_at]);
        phase(&model, loaded, model.size, work)?;
        model.full = components_of(model.size, &model.step);
        loaded.full = true;
        phase(&model, loaded, linear, work)?;
        if model.has_rewrites() {
            model.cut = components_of(model.size, &model.cut_edges());
            loaded.cut = true;
            phase(&model, loaded, linear, work)?;
            model.index_frontiers();
        }
        phase(
            &model,
            loaded,
            if model.has_rewrites() { linear } else { 0 },
            work,
        )?;
        model.shadows = (0..model.contexts.len()).map(|_| OnceLock::new()).collect();
        Ok(model)
    }

    fn index_identities(&mut self, walk: &Walk) {
        let mut context_of: FxMap<Vec<i32>, usize> = FxMap::default();
        context_of.insert(Vec::new(), 0);
        self.contexts.push(Context {
            pairs: Vec::new(),
            to_keys: Vec::new(),
            from_keys: Vec::new(),
        });
        let mut identity_of_key: FxMap<(usize, Vec<i32>), usize> = FxMap::default();
        let mut roots: Vec<Vec<i32>> = Vec::new();
        let mut contexts: Vec<i32> = Vec::new();
        let mut sources: Vec<Vec<i32>> = Vec::new();
        for source in 0..self.size {
            if self.kinds[source] != walk.from {
                continue;
            }
            let mut pairs = Vec::new();
            for &rewrite in self.rewrites.of(source as i32) {
                pairs.push(self.pair_from.get(rewrite as usize).copied().unwrap_or(-1));
                pairs.push(self.pair_to.get(rewrite as usize).copied().unwrap_or(-1));
            }
            let context = match context_of.get(&pairs) {
                Some(&context) => context,
                None => {
                    let context = self.contexts.len();
                    for [to, _] in pairs.as_chunks::<2>().0 {
                        if let Some(mark) = usize::try_from(*to)
                            .ok()
                            .and_then(|at| self.is_from.get_mut(at))
                        {
                            *mark = 1;
                        }
                    }
                    self.contexts.push(Context {
                        to_keys: first_seen(pairs.as_chunks::<2>().0.iter().map(|[to, _]| *to)),
                        from_keys: first_seen(
                            pairs.as_chunks::<2>().0.iter().map(|[_, from]| *from),
                        ),
                        pairs: pairs.clone(),
                    });
                    context_of.insert(pairs, context);
                    context
                }
            };
            let listed = self.roots.of(source as i32).to_vec();
            let next = roots.len();
            let identity = *identity_of_key
                .entry((context, listed.clone()))
                .or_insert_with(|| {
                    roots.push(listed);
                    contexts.push(context as i32);
                    sources.push(Vec::new());
                    next
                });
            sources[identity].push(source as i32);
            self.identity_of[source] = identity as i32;
        }
        let mut replacing: FxMap<i32, Vec<i32>> = FxMap::default();
        for (identity, &context) in contexts.iter().enumerate() {
            for &to in &self.contexts[context as usize].from_keys {
                replacing.entry(to).or_default().push(identity as i32);
            }
        }
        self.replacing_held = replacing
            .values()
            .map(|identities| identities.len() + 1)
            .sum();
        self.replacing_to = lists_of(self.size, |at| {
            replacing.get(&(at as i32)).map(Vec::as_slice)
        });
        self.identity_roots = lists_of(roots.len(), |at| Some(&roots[at]));
        self.identity_sources = lists_of(sources.len(), |at| Some(&sources[at]));
        self.identity_context = contexts;
        self.replace = self
            .contexts
            .iter()
            .map(|context| Replace::new(&context.pairs))
            .collect();
    }

    fn cut_edges(&self) -> Lists {
        lists(self.size, |at| {
            Some(
                self.step
                    .of(at as i32)
                    .iter()
                    .copied()
                    .filter(|&target| self.is_from.get(target as usize).copied().unwrap_or(0) == 0)
                    .collect(),
            )
        })
    }

    // Per component of the graph without edges into rewritten nodes: the
    // rewritten nodes first met below it. Sets are shared where one stands for
    // another; past a budget linear in the graph a set is left to the walk.
    fn index_frontiers(&mut self) {
        let count = self.cut.members.count();
        let mut frontier_of = vec![NONE; count];
        let mut sets = Lists {
            start: vec![0],
            targets: Vec::new(),
        };
        let mut budget = 8 * (self.size + self.step.targets.len()) as i64;
        let set_of = |sets: &mut Lists, values: Vec<i32>| -> i32 {
            sets.targets.extend_from_slice(&values);
            sets.start.push(sets.targets.len() as i32);
            sets.start.len() as i32 - 2
        };
        for component in 0..count {
            let mut own = Vec::new();
            let mut below: Vec<i32> = Vec::new();
            for &at in self.cut.members.of(component as i32) {
                for &target in self.step.of(at) {
                    if self.is_from.get(target as usize).copied().unwrap_or(0) != 0 {
                        own.push(target);
                        continue;
                    }
                    let child = self.cut.of.get(target as usize).copied().unwrap_or(-1);
                    if child != component as i32 {
                        let known = usize::try_from(child)
                            .ok()
                            .and_then(|at| frontier_of.get(at))
                            .copied()
                            .unwrap_or(NONE);
                        let has = known == MANY || (known >= 0 && !sets.of(known).is_empty());
                        if has && !below.contains(&known) {
                            below.push(known);
                        }
                    }
                }
            }
            frontier_of[component] = if below.contains(&MANY) {
                MANY
            } else if below.len() == 1
                && own
                    .iter()
                    .all(|node| sets.of(below[0]).binary_search(node).is_ok())
            {
                below[0]
            } else if own.is_empty() && below.is_empty() {
                NONE
            } else {
                let cost = own.len() as i64
                    + below
                        .iter()
                        .map(|&set| sets.of(set).len() as i64)
                        .sum::<i64>();
                if cost > budget {
                    MANY
                } else {
                    budget -= cost;
                    let mut all = own;
                    for &set in &below {
                        all.extend_from_slice(sets.of(set));
                    }
                    all.sort_unstable();
                    all.dedup();
                    set_of(&mut sets, all)
                }
            };
        }
        self.frontiers = sets;
        self.frontier_of = frontier_of;
    }

    /// The nodes that reach, unrewritten, a node with a step into one the
    /// context rewrites. Built on first use.
    pub fn shadow(&self, context: usize, work: &mut Work) -> Done<&[i32]> {
        let Some(cell) = self.shadows.get(context) else {
            return Ok(&[]);
        };
        if let Some(known) = cell.get() {
            return Ok(known);
        }
        let mut marked = vec![false; self.size];
        let mut found: Vec<i32> = Vec::new();
        let add_parents = |node: i32, marked: &mut Vec<bool>, found: &mut Vec<i32>| -> usize {
            let parents = self.reverse_step.of(node);
            for &parent in parents {
                if let Some(mark) = marked.get_mut(parent as usize)
                    && !*mark
                {
                    *mark = true;
                    found.push(parent);
                }
            }
            parents.len()
        };
        for &from in &self.contexts[context].to_keys {
            work.steps(add_parents(from, &mut marked, &mut found))?;
        }
        let mut at = 0;
        while at < found.len() {
            let node = found[at];
            work.steps(add_parents(node, &mut marked, &mut found) + 1)?;
            at += 1;
        }
        found.sort_unstable();
        work.hold(found.len() as f64)?;
        Ok(cell.get_or_init(|| found))
    }

    pub fn positions_of(&self, kind: i32) -> Vec<i32> {
        (0..self.size as i32)
            .filter(|&at| self.kinds[at as usize] == kind)
            .collect()
    }

    /// The walk nodes whose subject is one of `subjects`, crossings left out.
    pub fn naming(&self, subjects: &[i32]) -> Vec<i32> {
        let mut found: Vec<i32> = subjects
            .iter()
            .flat_map(|&subject| self.by_subject.of(subject).iter().copied())
            .collect();
        found.sort_unstable();
        found
    }

    pub fn name(&self, at: i32) -> Option<Symbol> {
        usize::try_from(at)
            .ok()
            .and_then(|at| self.names.get(at).copied().flatten())
    }

    pub fn key_name(&self, at: i32) -> Symbol {
        self.name(at).unwrap_or(Symbol::EMPTY)
    }

    pub fn sources_of(&self, identity: i32) -> &[i32] {
        self.identity_sources.of(identity)
    }

    pub fn context_of(&self, source: i32) -> Option<usize> {
        let identity = usize::try_from(source)
            .ok()
            .and_then(|at| self.identity_of.get(at))
            .copied()?;
        let context = usize::try_from(identity)
            .ok()
            .and_then(|at| self.identity_context.get(at))
            .copied()?;
        usize::try_from(context)
            .ok()
            .filter(|&context| context < self.contexts.len())
    }

    pub fn rewritten(&self, context: usize, node: i32) -> i32 {
        self.replace
            .get(context)
            .map_or(node, |replace| replace.get(node))
    }
}

#[derive(Clone, Copy, Default)]
struct Loaded {
    full: bool,
    cut: bool,
}
