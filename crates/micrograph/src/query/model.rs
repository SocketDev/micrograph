use std::sync::{Arc, Mutex, PoisonError};

use crate::graph::records::Records;
use crate::query::hits::{Components, Lists, Replace};
use crate::spec::{Spec, Walk, WalkFlag};
use crate::util::bytes::HeapBytes;
use crate::util::interner::Symbol;
use crate::work::{Cache, Done, Work, error};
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
                if order[target as usize] == -1 {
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
pub(crate) fn components_of(size: usize, edges: &Lists) -> Components {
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
    pub shadow: usize,
}

fn first_seen(values: impl Iterator<Item = i32>) -> Vec<i32> {
    let mut seen = FxSet::default();
    values.filter(|&value| seen.insert(value)).collect()
}

/// One declared walk of a document, laid out for queries.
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
    // The flagged nodes of `N` and sources, ascending.
    pub unresolved_nodes: Vec<i32>,
    pub unresolved_sources: Vec<i32>,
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
    pub full: Components,
    // Empty when the walk rewrites nothing, and the cut graph is the full one.
    pub cut: Components,
    pub frontiers: Lists,
    pub frontier_of: Vec<i32>,
    shadows: Mutex<Cache<usize, Arc<Vec<i32>>>>,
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
        let mut unresolved_nodes = Vec::new();
        let mut unresolved_sources = Vec::new();
        let mut subject_keys = vec![-1; size];
        let mut into_keys = vec![-1; size];
        for at in 0..size {
            let kind = kinds[at];
            if kind >= 0 && (kind == walk.node || kind == walk.from) {
                let form = records.form_of(at as i32).unwrap_or(0);
                let set = |flag: Option<WalkFlag>| {
                    flag.and_then(|flag| flag.of(walk, kind))
                        .is_some_and(|flag| spec.form_has(kind, form, flag))
                };
                if set(walk.unresolved) || set(walk.incomplete) {
                    unresolved[at] = 1;
                    if kind == walk.node {
                        unresolved_nodes.push(at as i32);
                    } else {
                        unresolved_sources.push(at as i32);
                    }
                }
            }
            if kinds[at] != walk.node || kinds[at] < 0 {
                continue;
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
            unresolved_nodes,
            unresolved_sources,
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
            shadows: Mutex::default(),
        }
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
        let mut charged = 0;
        let mut phase = |model: &Model, steps: usize, work: &mut Work| -> Done<()> {
            work.steps(steps)?;
            let bytes = model.heap_bytes();
            work.keep(bytes - charged)?;
            charged = bytes;
            Ok(())
        };
        let linear = model.size + model.step.targets.len();
        phase(
            &model,
            linear + model.roots.targets.len() + model.rewrites.targets.len(),
            work,
        )?;
        model.index_identities(&spec.walks[walk_at]);
        phase(&model, model.size, work)?;
        model.full = components_of(model.size, &model.step);
        phase(&model, linear, work)?;
        if model.has_rewrites() {
            model.cut = components_of(model.size, &model.cut_edges());
            phase(&model, linear, work)?;
            model.index_frontiers();
        }
        phase(&model, if model.has_rewrites() { linear } else { 0 }, work)?;
        Ok(model)
    }

    fn index_identities(&mut self, walk: &Walk) {
        let mut context_of: FxMap<Vec<i32>, usize> = FxMap::default();
        context_of.insert(Vec::new(), 0);
        self.contexts.push(Context {
            pairs: Vec::new(),
            to_keys: Vec::new(),
            from_keys: Vec::new(),
            shadow: 0,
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
                        shadow: 0,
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
        let mut shadows: FxMap<Vec<i32>, usize> = FxMap::default();
        for (context, replace) in self.contexts.iter_mut().zip(&self.replace) {
            let next = shadows.len();
            context.shadow = *shadows.entry(replace.nodes().collect()).or_insert(next);
        }
    }

    fn cut_edges(&self) -> Lists {
        lists(self.size, |at| {
            Some(
                self.step
                    .of(at as i32)
                    .iter()
                    .copied()
                    .filter(|&target| self.is_from[target as usize] == 0)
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
                    if self.is_from[target as usize] != 0 {
                        own.push(target);
                        continue;
                    }
                    let child = self.cut.of[target as usize];
                    if child != component as i32 {
                        let known = frontier_of[child as usize];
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
    /// context rewrites. Built on first use, once for all contexts rewriting
    /// the same nodes.
    pub fn shadow(&self, context: usize, work: &mut Work) -> Done<Arc<Vec<i32>>> {
        let Some(of) = self.contexts.get(context) else {
            return error(format!("The walk has no context {context}"));
        };
        let key = of.shadow;
        let mut shadows = self.shadows.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = shadows.get(&key) {
            return Ok(known.clone());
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
        for &from in &of.to_keys {
            work.steps(add_parents(from, &mut marked, &mut found))?;
        }
        let mut at = 0;
        while at < found.len() {
            let node = found[at];
            work.steps(add_parents(node, &mut marked, &mut found) + 1)?;
            at += 1;
        }
        found.sort_unstable();
        found.shrink_to_fit();
        let found = Arc::new(found);
        shadows.keep_arc(work, key, found.clone())?;
        Ok(found)
    }

    /// Drops `run`'s shadows, naming a run whose shadows are left.
    pub fn drop_run(&self, run: u64) -> Option<u64> {
        let mut shadows = self.shadows.lock().unwrap_or_else(PoisonError::into_inner);
        shadows.drop_run(run);
        shadows.latest_run()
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

impl HeapBytes for Context {
    fn heap_bytes(&self) -> usize {
        self.pairs.heap_bytes() + self.to_keys.heap_bytes() + self.from_keys.heap_bytes()
    }
}

impl HeapBytes for Model {
    fn heap_bytes(&self) -> usize {
        let lists = [
            &self.step,
            &self.reverse_step,
            &self.roots,
            &self.root_listers,
            &self.rewrites,
            &self.by_subject,
            &self.by_into,
            &self.identity_roots,
            &self.identity_sources,
            &self.replacing_to,
            &self.frontiers,
        ];
        let flat = [
            &self.kinds,
            &self.pair_from,
            &self.pair_to,
            &self.subject_of,
            &self.identity_of,
            &self.identity_context,
            &self.frontier_of,
        ];
        lists.iter().map(|lists| lists.heap_bytes()).sum::<usize>()
            + flat.iter().map(|values| values.heap_bytes()).sum::<usize>()
            + self.crossing.heap_bytes()
            + self.unresolved.heap_bytes()
            + self.unresolved_nodes.heap_bytes()
            + self.unresolved_sources.heap_bytes()
            + self.is_from.heap_bytes()
            + self.enter.heap_bytes()
            + self.owners.heap_bytes()
            + self.names.heap_bytes()
            + self.contexts.heap_bytes()
            + self.replace.heap_bytes()
            + self.full.heap_bytes()
            + self.cut.heap_bytes()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::Model;
    use crate::graph::records::Records;
    use crate::spec::Spec;
    use crate::testing::{ROUTE_DOCUMENT, ROUTES};
    use crate::work::unmetered;

    #[test]
    fn shares_a_shadow_between_contexts_and_drops_it_with_its_run() {
        let spec = Spec::compile(ROUTES).expect("spec");
        let records = Records::parse(&spec, ROUTE_DOCUMENT).expect("records");
        let model = Model::load(&spec, "route", &records, &mut unmetered()).expect("model");
        let (Some(one), Some(other)) = (model.context_of(7), model.context_of(8)) else {
            panic!("both routes rewrite");
        };
        assert_ne!(one, other);
        let mut work = unmetered();
        let first = model.shadow(one, &mut work).expect("shadow");
        let held = work.held;
        assert!(held > 0.0);
        let second = model.shadow(other, &mut work).expect("shadow");
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(*first, vec![1]);
        assert_eq!(work.held, held);
        model.drop_run(work.run());
        let mut retry = unmetered();
        let rebuilt = model.shadow(other, &mut retry).expect("shadow");
        assert!(!Arc::ptr_eq(&first, &rebuilt));
        assert_eq!(retry.held, held);
    }
}
