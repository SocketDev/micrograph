use std::sync::Arc;

use crate::query::counts::{Count, affords, sized};
use crate::query::hits::{Components, Lists};
use crate::query::members::{Entry, enter_of, entered_from};
use crate::query::model::{Model, components_of, reverse_of};
use crate::query::subjects::{charge_sort, sorted_unique};
use crate::util::bytes::{HeapBytes, table_bytes};
use crate::util::interner::Symbol;
use crate::util::js::number;
use crate::work::{Done, Fail, Held, Ticket, Work};
use num_bigint::BigUint;
use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};

/// A `paths` relation over §1's reading graph of its sources, crossed under `entry` when it has
/// one: every state reachable from their root states.
// States are shared by sources that read alike, and a crossing edge names the source it
// enters, so each path of §1's graph is one path here.
pub struct Relation {
    nodes: Vec<i32>,
    // Per state, the source of its class when the class is one source's own, or -1.
    own: Vec<i32>,
    edges: Lists,
    // Per edge entry, the source a crossing enters, or -1.
    enters: Vec<i32>,
    // Per answer source, ascending, its distinct root states with the source each starts.
    roots: Vec<(i32, Vec<(i32, i32)>)>,
    // Each component after every component it reaches.
    components: Components,
    // Per component, the component of each edge entry leaving it.
    leaving: Vec<Vec<usize>>,
    // The same, each component once.
    below: Vec<Vec<usize>>,
    targets: Vec<i32>,
    hit: Vec<bool>,
    unresolved: Vec<bool>,
    // Per answer source, the flagged sources it walks; per state, those its crossings enter.
    flagged: Vec<Vec<i32>>,
    entered: Lists,
    held: Ticket,
}

impl HeapBytes for Relation {
    fn heap_bytes(&self) -> usize {
        let Relation {
            nodes,
            own,
            edges,
            enters,
            roots,
            components,
            leaving,
            below,
            targets,
            hit,
            unresolved,
            flagged,
            entered,
            held: _,
        } = self;
        nodes.heap_bytes()
            + own.heap_bytes()
            + edges.heap_bytes()
            + enters.heap_bytes()
            + roots.heap_bytes()
            + components.heap_bytes()
            + leaving.heap_bytes()
            + below.heap_bytes()
            + targets.heap_bytes()
            + hit.heap_bytes()
            + unresolved.heap_bytes()
            + flagged.heap_bytes()
            + entered.heap_bytes()
    }
}

/// A read's states on a path to a target, by node, the edges between them as indices, and
/// `(from, into, to)` for each edge into another read's block (§6).
pub struct GraphBlock {
    pub read: i32,
    pub nodes: Vec<i32>,
    pub edges: Vec<(u32, u32)>,
    pub crossings: Vec<(u32, i32, u32)>,
}

pub enum GraphItem {
    Block(GraphBlock),
    Source { source: i32, reads: Vec<i32> },
}

/// §6's `graph` value, built as it is written.
// A block is dropped once written; later sources read only its summary.
pub struct GraphItems {
    relation: Arc<Relation>,
    next: usize,
    summaries: Tallied<ReadSummary>,
    current: Option<Writing>,
    keeping: Ticket,
}

struct Writing {
    source: i32,
    reads: Vec<i32>,
    blocks: Tallied<BuiltBlock>,
    at: usize,
}

impl GraphItems {
    pub fn new(relation: Arc<Relation>, work: &mut Work) -> Done<GraphItems> {
        let mut items = GraphItems {
            relation,
            next: 0,
            summaries: Tallied::default(),
            current: None,
            keeping: work.ticket(),
        };
        items.skip(work)?;
        Ok(items)
    }

    pub fn done(&self) -> bool {
        self.current.is_none() && self.next == self.relation.roots.len()
    }

    pub fn next(&mut self, work: &mut Work) -> Done<Option<GraphItem>> {
        if self.done() {
            return Ok(None);
        }
        let writing = match &mut self.current {
            Some(writing) => writing,
            None => {
                let (source, listed) = &self.relation.roots[self.next];
                self.next += 1;
                let (reads, blocks) = self.relation.source_blocks(
                    listed,
                    &mut self.summaries,
                    &mut self.keeping,
                    work,
                )?;
                self.current.insert(Writing {
                    source: *source,
                    reads,
                    blocks,
                    at: 0,
                })
            }
        };
        let mut item = None;
        while let Some(&read) = writing.reads.get(writing.at) {
            writing.at += 1;
            if let Some(block) = writing.blocks.remove(&read) {
                let block = self
                    .relation
                    .listed_block(read, block, &self.summaries.map, work)?;
                item = Some(GraphItem::Block(block));
                break;
            }
        }
        let item = match item {
            Some(item) => item,
            None => {
                let Writing { source, reads, .. } = writing;
                let item = GraphItem::Source {
                    source: *source,
                    reads: std::mem::take(reads),
                };
                self.current = None;
                self.skip(work)?;
                item
            }
        };
        let writing = self.current.as_ref().map_or(0, |writing| {
            writing.reads.heap_bytes() + writing.blocks.bytes()
        });
        self.keeping
            .resize(work, self.summaries.bytes() + writing + item.heap_bytes())?;
        Ok(Some(item))
    }

    // Past the sources with no path, so `done` is exact.
    fn skip(&mut self, work: &mut Work) -> Done<()> {
        while let Some((_, listed)) = self.relation.roots.get(self.next) {
            work.steps(listed.len())?;
            if listed.iter().any(|&(_, root)| self.relation.on_path(root)) {
                break;
            }
            self.next += 1;
        }
        Ok(())
    }
}

// A map that tallies its entries' heap bytes as they change, so charging it walks none.
struct Tallied<V> {
    map: FxMap<i32, V>,
    held: usize,
}

impl<V> Default for Tallied<V> {
    fn default() -> Self {
        Tallied {
            map: FxMap::default(),
            held: 0,
        }
    }
}

impl<V: HeapBytes> Tallied<V> {
    fn contains_key(&self, key: &i32) -> bool {
        self.map.contains_key(key)
    }

    fn insert(&mut self, key: i32, value: V) {
        self.held += value.heap_bytes();
        if let Some(old) = self.map.insert(key, value) {
            self.held -= old.heap_bytes();
        }
    }

    fn remove(&mut self, key: &i32) -> Option<V> {
        let value = self.map.remove(key)?;
        self.held -= value.heap_bytes();
        Some(value)
    }

    fn bytes(&self) -> usize {
        table_bytes::<(i32, V)>(self.map.capacity()) + self.held
    }
}

impl Tallied<Vec<i32>> {
    fn push(&mut self, key: i32, item: i32) {
        let list = self.map.entry(key).or_default();
        self.held -= list.heap_bytes();
        list.push(item);
        self.held += list.heap_bytes();
    }
}

// What later sources need of a listed read: the reads its block crosses into, and the index of
// each of its root states.
struct ReadSummary {
    crossed: Vec<i32>,
    roots: Vec<(i32, u32)>,
}

impl HeapBytes for ReadSummary {
    fn heap_bytes(&self) -> usize {
        self.crossed.heap_bytes() + self.roots.heap_bytes()
    }
}

// A block as built, its states still relation states and its crossings' ends still states.
struct BuiltBlock {
    states: Vec<i32>,
    edges: Vec<(u32, u32)>,
    crossings: Vec<(u32, i32, i32)>,
}

impl HeapBytes for BuiltBlock {
    fn heap_bytes(&self) -> usize {
        self.states.heap_bytes() + self.edges.heap_bytes() + self.crossings.heap_bytes()
    }
}

type SpannedGraph = (Vec<(i32, i32)>, Vec<(usize, usize)>);

/// How a path enters a source: as a query source's root, or across a crossing node.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Route {
    Source(i32),
    Crossing(i32),
}

/// The union of a relation's source graphs to some of its targets, and each source's
/// entering routes, ascending.
pub struct Explained {
    pub states: Vec<(i32, i32)>,
    pub edges: Vec<(usize, usize)>,
    pub routes: Vec<(i32, Route)>,
}

#[derive(Clone)]
pub struct PathSegment {
    pub source: i32,
    pub nodes: Vec<i32>,
}

pub struct PathListing {
    pub source: i32,
    pub target: i32,
    pub paths: Vec<Vec<PathSegment>>,
}

impl HeapBytes for PathSegment {
    fn heap_bytes(&self) -> usize {
        self.nodes.heap_bytes()
    }
}

impl HeapBytes for PathListing {
    fn heap_bytes(&self) -> usize {
        self.paths.heap_bytes()
    }
}

impl HeapBytes for WhyListing {
    fn heap_bytes(&self) -> usize {
        self.paths.heap_bytes() + self.total.heap_bytes()
    }
}

impl HeapBytes for GraphItem {
    fn heap_bytes(&self) -> usize {
        match self {
            GraphItem::Block(block) => {
                block.nodes.heap_bytes() + block.edges.heap_bytes() + block.crossings.heap_bytes()
            }
            GraphItem::Source { reads, .. } => reads.heap_bytes(),
        }
    }
}

impl HeapBytes for Reach {
    fn heap_bytes(&self) -> usize {
        self.unresolved.heap_bytes() + self.incomplete.heap_bytes()
    }
}

crate::util::bytes::flat!(Route, Class);

impl HeapBytes for Explained {
    fn heap_bytes(&self) -> usize {
        let Explained {
            states,
            edges,
            routes,
        } = self;
        states.heap_bytes() + edges.heap_bytes() + routes.heap_bytes()
    }
}

impl HeapBytes for Graph {
    fn heap_bytes(&self) -> usize {
        let Graph {
            states,
            edges,
            enters,
            roots,
            classes,
            crossings,
            flagged,
            entered,
        } = self;
        states.heap_bytes()
            + edges.heap_bytes()
            + enters.heap_bytes()
            + roots.heap_bytes()
            + classes.heap_bytes()
            + crossings.heap_bytes()
            + flagged.heap_bytes()
            + entered.heap_bytes()
    }
}

pub struct WhyListing {
    pub package: i32,
    pub source: Option<i32>,
    pub paths: Vec<Vec<PathSegment>>,
    pub total: Option<Count>,
}

type Partition<'a> = (Option<i32>, &'a [(i32, i32)]);

struct Below {
    own: Vec<u64>,
    count: Vec<Count>,
    longest: Vec<usize>,
}

impl Below {
    fn new(size: usize) -> Below {
        Below {
            own: vec![0; size],
            count: vec![Count::zero(); size],
            longest: vec![0; size],
        }
    }
}

pub struct Reach {
    pub source: i32,
    pub reaches: bool,
    pub unresolved: Vec<i32>,
    pub incomplete: Vec<i32>,
}

// Sources with one rewrite context, and one match name when crossings match on it, read
// alike: their states have the same edges. A context's shadow is closed under predecessors,
// so below a node outside it the reading is the context-free one.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Class {
    Alike(Option<usize>, Option<Symbol>),
    Own(i32),
}

struct Graph {
    states: Vec<(usize, i32)>,
    edges: Lists,
    enters: Vec<i32>,
    roots: Vec<(i32, Vec<(i32, i32)>)>,
    // Per class, a source whose reading it shares, and its key.
    classes: Vec<(i32, Class)>,
    // Each crossing edge, as its state and its index in `edges`.
    crossings: Vec<(i32, usize)>,
    flagged: Vec<Vec<i32>>,
    entered: Vec<(i32, i32)>,
}

struct Reader<'a> {
    model: &'a Model,
    entry: Option<Entry>,
    split: &'a FxSet<Class>,
    ids: FxMap<Class, usize>,
    classes: Vec<(i32, Class)>,
    leaving: Vec<Option<Leaving>>,
    states: Vec<(usize, i32)>,
    at: FxMap<(usize, i32), i32>,
}

// How a class's states leave their context: at a node outside its shadow, into `free`.
struct Leaving {
    context: usize,
    name: Option<Symbol>,
    shadow: Option<Arc<Vec<i32>>>,
    free: Option<usize>,
}

impl<'a> Reader<'a> {
    fn name(&self, source: i32) -> Option<Symbol> {
        match self.entry {
            Some(Entry::Matching) => self.model.name(source),
            _ => None,
        }
    }

    fn class(&mut self, source: i32) -> usize {
        let context = self
            .model
            .context_of(source)
            .filter(|&context| !self.model.contexts[context].to_keys.is_empty());
        let alike = Class::Alike(context, self.name(source));
        let class = if self.split.contains(&alike) {
            Class::Own(source)
        } else {
            alike
        };
        self.intern(source, class)
    }

    fn intern(&mut self, source: i32, class: Class) -> usize {
        let next = self.classes.len();
        let id = *self.ids.entry(class).or_insert(next);
        if id == next {
            self.classes.push((source, class));
            let leaving = self.leaving_of(source, class);
            self.leaving.push(leaving);
        }
        id
    }

    fn leaving_of(&self, source: i32, class: Class) -> Option<Leaving> {
        let (context, name) = match class {
            Class::Alike(context, name) => (context?, name),
            Class::Own(_) => (self.model.context_of(source)?, self.name(source)),
        };
        (!self.split.contains(&Class::Alike(None, name))).then_some(Leaving {
            context,
            name,
            shadow: None,
            free: None,
        })
    }

    fn id(&mut self, class: usize, node: i32, work: &mut Work) -> Done<i32> {
        let class = if self.keeps(class, node, work)? {
            class
        } else {
            self.free(class)
        };
        let state = (class, node);
        Ok(*self.at.entry(state).or_insert_with(|| {
            self.states.push(state);
            self.states.len() as i32 - 1
        }))
    }

    fn keeps(&mut self, class: usize, node: i32, work: &mut Work) -> Done<bool> {
        let model = self.model;
        let Some(leaving) = &mut self.leaving[class] else {
            return Ok(true);
        };
        let context = leaving.context;
        let shadow = match &mut leaving.shadow {
            Some(shadow) => shadow,
            empty => empty.insert(model.shadow(context, work)?),
        };
        Ok(shadow.binary_search(&node).is_ok())
    }

    fn free(&mut self, class: usize) -> usize {
        let source = self.classes[class].0;
        let Some(leaving) = &self.leaving[class] else {
            return class;
        };
        if let Some(free) = leaving.free {
            return free;
        }
        let free = self.intern(source, Class::Alike(None, leaving.name));
        if let Some(leaving) = &mut self.leaving[class] {
            leaving.free = Some(free);
        }
        free
    }

    fn context(&self, class: usize) -> Option<usize> {
        match self.classes[class] {
            (_, Class::Alike(context, _)) => context,
            (source, Class::Own(_)) => self.model.context_of(source),
        }
    }

    fn read(mut self, from: i32, sources: &[i32], work: &mut Work) -> Done<Graph> {
        let model = self.model;
        let mut roots = Vec::with_capacity(sources.len());
        let mut flagged = Vec::with_capacity(sources.len());
        for &source in sources {
            work.one()?;
            let walked = if model.kinds[source as usize] == from {
                std::slice::from_ref(&source)
            } else {
                enter_of(model, source)
            };
            work.steps(walked.len())?;
            flagged.push(
                walked
                    .iter()
                    .copied()
                    .filter(|&walked| model.unresolved[walked as usize] != 0)
                    .collect(),
            );
            let mut ids = Vec::new();
            for &walked in walked {
                let class = self.class(walked);
                for &root in model.roots.of(walked) {
                    work.one()?;
                    ids.push((walked, self.id(class, root, work)?));
                }
            }
            charge_sort(ids.len(), work)?;
            ids.sort_unstable();
            ids.dedup();
            roots.push((source, ids));
        }
        let mut start = vec![0];
        let mut targets = Vec::new();
        let mut enters = Vec::new();
        let mut crossings = Vec::new();
        let mut entered_flagged = Vec::new();
        let mut next = 0;
        while next < self.states.len() {
            let (class, node) = self.states[next];
            let source = self.classes[class].0;
            work.one()?;
            let context = self.context(class);
            for &child in model.step.of(node) {
                work.one()?;
                let child = context.map_or(child, |context| model.rewritten(context, child));
                targets.push(self.id(class, child, work)?);
                enters.push(-1);
            }
            if let Some(entry) = self.entry
                && model.crossing[node as usize] != 0
            {
                let into = model.subject_of[node as usize];
                work.steps(enter_of(model, into).len())?;
                for entered in entered_from(model, into, source, entry) {
                    if model.unresolved[entered as usize] != 0 {
                        entered_flagged.push((next as i32, entered));
                    }
                    let class = self.class(entered);
                    for &root in model.roots.of(entered) {
                        work.one()?;
                        crossings.push((next as i32, targets.len()));
                        targets.push(self.id(class, root, work)?);
                        enters.push(entered);
                    }
                }
            }
            start.push(targets.len() as i32);
            next += 1;
        }
        Ok(Graph {
            states: self.states,
            edges: Lists { start, targets },
            enters,
            roots,
            classes: self.classes,
            crossings,
            flagged,
            entered: entered_flagged,
        })
    }
}

fn read(
    model: &Model,
    from: i32,
    sources: &[i32],
    entry: Option<Entry>,
    split: &FxSet<Class>,
    work: &mut Work,
) -> Done<(Graph, Components)> {
    let reader = Reader {
        model,
        entry,
        split,
        ids: FxMap::default(),
        classes: Vec::new(),
        states: Vec::new(),
        at: FxMap::default(),
        leaving: Vec::new(),
    };
    let graph = reader.read(from, sources, work)?;
    work.steps(2 * (graph.states.len() + graph.edges.targets.len()))?;
    let components = components_of(graph.states.len(), &graph.edges);
    Ok((graph, components))
}

// Sharing on a cycle through a crossing would join states of different sources into one
// component, so such a class is split into its sources.
fn crossed_cycles(graph: &Graph, components: &Components, work: &mut Work) -> Done<FxSet<Class>> {
    charge_sort(graph.crossings.len(), work)?;
    let crossed = sorted_unique(graph.crossings.iter().filter_map(|&(state, at)| {
        let component = components.of[state as usize];
        (components.of[graph.edges.targets[at] as usize] == component).then_some(component)
    }));
    let mut found = FxSet::default();
    for component in crossed {
        let members = components.members.of(component);
        work.steps(members.len())?;
        for &member in members {
            if let (_, alike @ Class::Alike(..)) = graph.classes[graph.states[member as usize].0] {
                found.insert(alike);
            }
        }
    }
    Ok(found)
}

impl Relation {
    /// `sources` and `targets` ascending; a source of the walk's `into` kind stands for every
    /// source it enters. `unresolved` is the walk's, ascending.
    pub fn build(
        model: &Model,
        from: i32,
        sources: &[i32],
        targets: &[i32],
        entry: Option<Entry>,
        unresolved: &[i32],
        work: &mut Work,
    ) -> Done<Relation> {
        let mut split = FxSet::default();
        // Splitting a context-free class keeps its contexts below their shadows, which may
        // put them on a crossing cycle in turn.
        let (graph, components, reading) = loop {
            let (graph, components) = read(model, from, sources, entry, &split, work)?;
            let reading = work.take(graph.heap_bytes() + components.heap_bytes())?;
            let found = crossed_cycles(&graph, &components, work)?;
            if found.is_empty() {
                break (graph, components, reading);
            }
            split.extend(found);
        };
        let Graph {
            states,
            edges,
            enters,
            roots,
            classes,
            flagged,
            entered: entering,
            ..
        } = graph;
        work.steps(3 * states.len() + entering.len())?;
        let mut start = Vec::with_capacity(states.len() + 1);
        start.push(0);
        let mut at = 0;
        for state in 0..states.len() as i32 {
            at += entering[at..]
                .iter()
                .take_while(|&&(from, _)| from == state)
                .count();
            start.push(at as i32);
        }
        let entered = Lists {
            start,
            targets: entering.into_iter().map(|(_, source)| source).collect(),
        };
        let own = states
            .iter()
            .map(|&(class, _)| match classes[class].1 {
                Class::Own(source) => source,
                Class::Alike(..) => -1,
            })
            .collect();
        let nodes: Vec<i32> = states.into_iter().map(|(_, node)| node).collect();
        let count = components.members.count();
        let mut leaving = Vec::with_capacity(count);
        let mut below: Vec<Vec<usize>> = Vec::with_capacity(count);
        work.steps(count + nodes.len() + edges.targets.len())?;
        for component in 0..count {
            let out: Vec<usize> = components
                .members
                .of(component as i32)
                .iter()
                .flat_map(|&member| edges.of(member))
                .map(|&to| components.of[to as usize] as usize)
                .filter(|&to| to != component)
                .collect();
            charge_sort(out.len(), work)?;
            below.push(
                sorted_unique(out.iter().map(|&to| to as i32))
                    .into_iter()
                    .map(|to| to as usize)
                    .collect(),
            );
            leaving.push(out);
        }
        work.steps(targets.len())?;
        let wanted: FxSet<i32> = targets.iter().copied().collect();
        let hit = reaching(
            &components,
            &below,
            &nodes,
            |node| wanted.contains(&node),
            work,
        )?;
        work.steps(nodes.len())?;
        let unresolved = nodes
            .iter()
            .map(|node| unresolved.binary_search(node).is_ok())
            .collect();
        let mut relation = Relation {
            nodes,
            own,
            edges,
            enters,
            roots,
            components,
            leaving,
            below,
            targets: targets.to_vec(),
            hit,
            unresolved,
            flagged,
            entered,
            held: work.ticket(),
        };
        drop((classes, wanted, reading));
        let bytes = relation.heap_bytes();
        relation.held.resize(work, bytes)?;
        Ok(relation)
    }

    fn component(&self, state: i32) -> usize {
        self.components.of[state as usize] as usize
    }

    fn on_path(&self, state: i32) -> bool {
        self.hit[self.component(state)]
    }

    /// The unresolved nodes its sources reach, and the flagged sources they read (§7).
    pub fn caveat(&self) -> impl Iterator<Item = i32> + '_ {
        self.nodes
            .iter()
            .zip(&self.unresolved)
            .filter(|&(_, &marked)| marked)
            .map(|(&node, _)| node)
            .chain(self.flagged.iter().flatten().copied())
            .chain(self.entered.targets.iter().copied())
    }

    pub fn counts(&self, work: &mut Work) -> Done<Vec<(i32, i32, Count)>> {
        Ok(self
            .tally(work)?
            .into_iter()
            .map(|(source, target, count, _)| (source, target, count))
            .collect())
    }

    // Per source and target with a path, the count of its paths and the most states one has.
    fn tally(&self, work: &mut Work) -> Done<Vec<(i32, i32, Count, usize)>> {
        let ending = self.ending(work)?;
        let mut below = Below::new(self.leaving.len());
        let mut found = Vec::new();
        for target in &self.targets {
            let ending = &ending[target];
            if ending.is_empty() {
                continue;
            }
            self.below_counts(ending, &mut below, work)?;
            for (source, roots) in &self.roots {
                let (total, most) = self.paths_from(roots, &below, work)?;
                if !total.is_zero() {
                    found.push((*source, *target, total, most));
                }
            }
        }
        found.sort_unstable_by_key(|&(source, target, _, _)| (source, target));
        Ok(found)
    }

    fn ending(&self, work: &mut Work) -> Done<FxMap<i32, Vec<usize>>> {
        let mut ending: FxMap<i32, Vec<usize>> = self
            .targets
            .iter()
            .map(|&target| (target, Vec::new()))
            .collect();
        work.steps(self.nodes.len())?;
        for (at, node) in self.nodes.iter().enumerate() {
            if let Some(ending) = ending.get_mut(node) {
                ending.push(self.component(at as i32));
            }
        }
        Ok(ending)
    }

    fn below_counts(&self, ending: &[usize], below: &mut Below, work: &mut Work) -> Done<()> {
        let Below {
            own,
            count,
            longest,
        } = below;
        own.fill(0);
        for &component in ending {
            own[component] += 1;
        }
        for component in 0..self.leaving.len() {
            work.one()?;
            let mut total = Count::Small(own[component]);
            let mut below = 0;
            for &to in &self.leaving[component] {
                work.steps(count[to].words())?;
                total = total.add(&count[to]);
                if !count[to].is_zero() {
                    below = below.max(longest[to]);
                }
            }
            longest[component] = if total.is_zero() {
                0
            } else {
                self.components.members.of(component as i32).len() + below
            };
            count[component] = total;
        }
        Ok(())
    }

    fn paths_from(
        &self,
        roots: &[(i32, i32)],
        below: &Below,
        work: &mut Work,
    ) -> Done<(Count, usize)> {
        let mut total = Count::zero();
        let mut most = 0;
        for &(_, root) in roots {
            let component = self.component(root);
            let count = &below.count[component];
            work.steps(count.words())?;
            total = total.add(count);
            most = most.max(below.longest[component]);
        }
        Ok((total, most))
    }

    /// Each walked source and node of a root state that starts a path.
    pub fn rooted(&self, work: &mut Work) -> Done<Vec<(i32, i32)>> {
        let mut found = Vec::new();
        for (_, roots) in &self.roots {
            work.steps(roots.len())?;
            found.extend(
                roots
                    .iter()
                    .filter(|&&(_, root)| self.on_path(root))
                    .map(|&(walked, root)| (walked, self.nodes[root as usize])),
            );
        }
        Ok(found)
    }

    /// The nodes of states with a path of 1 to `depth` edges to a target.
    pub fn within(&self, depth: Option<f64>, work: &mut Work) -> Done<Vec<i32>> {
        let size = self.nodes.len();
        work.steps(3 * size + 2 * self.edges.targets.len() + self.targets.len())?;
        let leading = reverse_of(size, &self.edges);
        let targets: FxSet<i32> = self.targets.iter().copied().collect();
        let mut distance = vec![NONE; size];
        let mut order: Vec<i32> = Vec::new();
        for (state, node) in self.nodes.iter().enumerate() {
            if targets.contains(node) {
                distance[state] = 0;
                order.push(state as i32);
            }
        }
        let mut found = vec![false; size];
        let mut head = 0;
        while let Some(&state) = order.get(head) {
            head += 1;
            let length = distance[state as usize] + 1;
            if depth.is_some_and(|depth| f64::from(length) > depth) {
                break;
            }
            let from = leading.of(state);
            work.steps(from.len() + 1)?;
            for &from in from {
                found[from as usize] = true;
                if distance[from as usize] == NONE {
                    distance[from as usize] = length;
                    order.push(from);
                }
            }
        }
        charge_sort(size, work)?;
        Ok(sorted_unique(
            self.nodes
                .iter()
                .zip(&found)
                .filter(|&(_, &found)| found)
                .map(|(&node, _)| node),
        ))
    }

    pub fn sources(&self) -> Vec<i32> {
        self.roots
            .iter()
            .filter(|(_, roots)| roots.iter().any(|&(_, root)| self.on_path(root)))
            .map(|&(source, _)| source)
            .collect()
    }

    /// Each source's caveat, split into what may have more and what has more.
    pub fn reaches(
        &self,
        work: &mut Work,
        split: impl Fn(Vec<i32>) -> (Vec<i32>, Vec<i32>),
    ) -> Done<Held<Reach>> {
        let size = self.below.len();
        let mut reached: Held<Vec<i32>> = Held::with_capacity(size, work)?;
        for component in 0..size {
            let members = self.components.members.of(component as i32);
            let mut found: Vec<i32> = members
                .iter()
                .filter(|&&member| self.unresolved[member as usize])
                .map(|&member| self.nodes[member as usize])
                .collect();
            for &member in members {
                work.steps(self.entered.of(member).len())?;
                found.extend_from_slice(self.entered.of(member));
            }
            for &to in &self.below[component] {
                work.steps(reached[to].len() + 1)?;
                found.extend_from_slice(&reached[to]);
            }
            work.steps(found.len() + members.len())?;
            reached.push(sorted_unique(found), work)?;
        }
        let mut found = Held::with_capacity(self.roots.len(), work)?;
        for ((source, roots), flagged) in self.roots.iter().zip(&self.flagged) {
            let components =
                sorted_unique(roots.iter().map(|&(_, root)| self.component(root) as i32));
            work.steps(flagged.len())?;
            let mut nodes = flagged.clone();
            for component in components {
                work.steps(reached[component as usize].len() + 1)?;
                nodes.extend_from_slice(&reached[component as usize]);
            }
            let (unresolved, incomplete) = split(sorted_unique(nodes));
            let reach = Reach {
                source: *source,
                reaches: roots.iter().any(|&(_, root)| self.on_path(root)),
                unresolved,
                incomplete,
            };
            found.push(reach, work)?;
        }
        Ok(found)
    }

    fn source_blocks(
        &self,
        listed: &[(i32, i32)],
        summaries: &mut Tallied<ReadSummary>,
        keeping: &mut Ticket,
        work: &mut Work,
    ) -> Done<(Vec<i32>, Tallied<BuiltBlock>)> {
        work.steps(listed.len())?;
        let mut roots_of: Tallied<Vec<i32>> = Tallied::default();
        let mut reads = Vec::new();
        for &(read, root) in listed.iter().filter(|&&(_, root)| self.on_path(root)) {
            reads.push(read);
            if !summaries.contains_key(&read) {
                roots_of.push(read, root);
            }
        }
        charge_sort(reads.len(), work)?;
        let mut reads = sorted_unique(reads);
        let mut built: Tallied<BuiltBlock> = Tallied::default();
        let mut reached: FxSet<i32> = reads.iter().copied().collect();
        let held = |summaries: &Tallied<ReadSummary>,
                    built: &Tallied<BuiltBlock>,
                    roots_of: &Tallied<Vec<i32>>,
                    reads: &Vec<i32>,
                    reached: &FxSet<i32>| {
            summaries.bytes()
                + built.bytes()
                + roots_of.bytes()
                + reads.heap_bytes()
                + reached.heap_bytes()
        };
        keeping.resize(work, held(summaries, &built, &roots_of, &reads, &reached))?;
        let mut at = 0;
        while at < reads.len() {
            let read = reads[at];
            at += 1;
            if !summaries.contains_key(&read) {
                let Some(roots) = roots_of.remove(&read) else {
                    return crate::work::error("A read is reached without its roots");
                };
                charge_sort(roots.len(), work)?;
                let roots = sorted_unique(roots);
                let block = self.block(read, &roots, work)?;
                for &(_, into, to) in &block.crossings {
                    if !summaries.contains_key(&into) {
                        roots_of.push(into, to);
                    }
                }
                summaries.insert(read, self.summary(&block, &roots, work)?);
                built.insert(read, block);
            }
            let crossed = &summaries.map[&read].crossed;
            work.steps(crossed.len())?;
            for &into in crossed {
                if reached.insert(into) {
                    reads.push(into);
                }
            }
            keeping.resize(work, held(summaries, &built, &roots_of, &reads, &reached))?;
        }
        charge_sort(reads.len(), work)?;
        reads.sort_unstable();
        Ok((reads, built))
    }

    fn listed_block(
        &self,
        read: i32,
        block: BuiltBlock,
        summaries: &FxMap<i32, ReadSummary>,
        work: &mut Work,
    ) -> Done<GraphBlock> {
        let mut crossings = Vec::with_capacity(block.crossings.len());
        for (from, into, to) in block.crossings {
            work.one()?;
            let Some(summary) = summaries.get(&into) else {
                return crate::work::error("A block crosses into a read with no summary");
            };
            crossings.push((from, into, rank_of(summary, to)?));
        }
        charge_sort(crossings.len(), work)?;
        crossings.sort_unstable();
        let nodes = block
            .states
            .into_iter()
            .map(|state| self.nodes[state as usize])
            .collect();
        Ok(GraphBlock {
            read,
            nodes,
            edges: block.edges,
            crossings,
        })
    }

    fn summary(&self, block: &BuiltBlock, roots: &[i32], work: &mut Work) -> Done<ReadSummary> {
        work.steps(block.crossings.len() + roots.len())?;
        charge_sort(block.crossings.len(), work)?;
        let crossed = sorted_unique(block.crossings.iter().map(|&(_, into, _)| into));
        let node = |state: i32| self.nodes[state as usize];
        let mut ranked = Vec::with_capacity(roots.len());
        for &root in roots {
            let Ok(at) = block
                .states
                .binary_search_by_key(&node(root), |&state| node(state))
            else {
                return crate::work::error("A read's root is not in its block");
            };
            ranked.push((root, at as u32));
        }
        Ok(ReadSummary {
            crossed,
            roots: ranked,
        })
    }

    // `read`'s states on a path, reachable from `roots` without crossing into another read.
    fn block(&self, read: i32, roots: &[i32], work: &mut Work) -> Done<BuiltBlock> {
        let mut seen: FxSet<i32> = roots.iter().copied().collect();
        let mut walk: Vec<i32> = roots.to_vec();
        let mut spanning = work.take(seen.heap_bytes() + walk.heap_bytes())?;
        while let Some(state) = walk.pop() {
            for (_, to, across) in self.next(read, state) {
                work.one()?;
                if across == read && self.on_path(to) && seen.insert(to) {
                    walk.push(to);
                    spanning.resize(work, seen.heap_bytes() + walk.heap_bytes())?;
                }
            }
        }
        drop(walk);
        let node = |state: i32| self.nodes[state as usize];
        let mut states: Vec<i32> = seen.into_iter().collect();
        charge_sort(states.len(), work)?;
        states.sort_unstable_by_key(|&state| node(state));
        work.steps(states.len())?;
        if states.windows(2).any(|pair| node(pair[0]) == node(pair[1])) {
            return crate::work::error("A read's block holds a node twice");
        }
        spanning.resize(work, states.heap_bytes())?;
        let (mut edges, mut crossings) = (Vec::new(), Vec::new());
        for (from, &state) in states.iter().enumerate() {
            for (_, to, across) in self.next(read, state) {
                work.one()?;
                if !self.on_path(to) {
                    continue;
                }
                if across == read {
                    let Ok(to) = states.binary_search_by_key(&node(to), |&state| node(state))
                    else {
                        return crate::work::error("A block's edge leaves its block");
                    };
                    edges.push((from as u32, to as u32));
                } else {
                    crossings.push((from as u32, across, to));
                }
                spanning.resize(
                    work,
                    states.heap_bytes() + edges.heap_bytes() + crossings.heap_bytes(),
                )?;
            }
        }
        charge_sort(edges.len(), work)?;
        edges.sort_unstable();
        Ok(BuiltBlock {
            states,
            edges,
            crossings,
        })
    }

    /// The states and edges of every source's graph to `targets`, a subset of the relation's,
    /// ascending, with the routes that enter each source.
    pub fn explained(&self, targets: &[i32], work: &mut Work) -> Done<Explained> {
        let hit = reaching(
            &self.components,
            &self.below,
            &self.nodes,
            |node| targets.binary_search(&node).is_ok(),
            work,
        )?;
        let mut roots = Vec::new();
        let mut routes = Vec::new();
        for (source, listed) in &self.roots {
            work.steps(listed.len())?;
            for &(read, root) in listed {
                if hit[self.component(root)] {
                    roots.push((read, root));
                    routes.push((read, Route::Source(*source)));
                }
            }
        }
        let (states, edges) = self.spanned(&hit, roots, work, |node, entered| {
            routes.push((entered, Route::Crossing(node)));
        })?;
        charge_sort(routes.len(), work)?;
        routes.sort_unstable();
        routes.dedup();
        Ok(Explained {
            states,
            edges,
            routes,
        })
    }

    // The states in components `hit` marks reachable from `roots`, in position order, and the
    // edges between them as indices, telling `crossed` each crossing's node and the source it
    // enters.
    fn spanned(
        &self,
        hit: &[bool],
        roots: Vec<(i32, i32)>,
        work: &mut Work,
        mut crossed: impl FnMut(i32, i32),
    ) -> Done<SpannedGraph> {
        let mut seen: FxSet<(i32, i32)> = roots.iter().copied().collect();
        let mut walk: Vec<(i32, i32)> = seen.iter().copied().collect();
        let mut spanning = work.take(seen.heap_bytes() + walk.heap_bytes())?;
        while let Some((read, state)) = walk.pop() {
            for (_, to, read) in self.next(read, state) {
                work.one()?;
                if hit[self.component(to)] && seen.insert((read, to)) {
                    walk.push((read, to));
                    spanning.resize(work, seen.heap_bytes() + walk.heap_bytes())?;
                }
            }
        }
        drop(walk);
        let mut ids: Vec<(i32, i32)> = seen.into_iter().collect();
        spanning.resize(work, ids.heap_bytes())?;
        charge_sort(ids.len(), work)?;
        ids.sort_unstable_by_key(|&(read, state)| (read, self.nodes[state as usize]));
        let index: FxMap<(i32, i32), usize> =
            ids.iter().enumerate().map(|(at, &id)| (id, at)).collect();
        let indexed = ids.heap_bytes() + index.heap_bytes();
        spanning.resize(work, indexed)?;
        let mut edges = Vec::new();
        for (from, &(read, state)) in ids.iter().enumerate() {
            for (edge, to, read) in self.next(read, state) {
                work.one()?;
                if let Some(&to) = index.get(&(read, to)) {
                    edges.push((from, to));
                    spanning.resize(work, indexed + edges.heap_bytes())?;
                    if self.enters[edge] != -1 {
                        crossed(self.nodes[state as usize], read);
                    }
                }
            }
        }
        charge_sort(edges.len(), work)?;
        edges.sort_unstable();
        let states = ids
            .iter()
            .map(|&(read, state)| (read, self.nodes[state as usize]))
            .collect();
        Ok((states, edges))
    }

    fn next(&self, read: i32, state: i32) -> impl Iterator<Item = (usize, i32, i32)> + '_ {
        let from = self.edges.start[state as usize] as usize;
        self.edges
            .of(state)
            .iter()
            .enumerate()
            .map(move |(at, &to)| (from + at, to, self.read_across(from + at, read)))
    }

    // The source a state is read under across an edge entry: the one a crossing enters.
    fn read_across(&self, edge: usize, read: i32) -> i32 {
        match self.enters[edge] {
            -1 => read,
            entered => entered,
        }
    }
}

fn rank_of(summary: &ReadSummary, state: i32) -> Done<u32> {
    match summary
        .roots
        .binary_search_by_key(&state, |&(root, _)| root)
    {
        Ok(at) => Ok(summary.roots[at].1),
        Err(_) => crate::work::error("A crossing enters a state that is no root of its read"),
    }
}

// Per component, whether it reaches a state whose node is a target.
fn reaching(
    components: &Components,
    below: &[Vec<usize>],
    nodes: &[i32],
    is_target: impl Fn(i32) -> bool,
    work: &mut Work,
) -> Done<Vec<bool>> {
    let mut hit = vec![false; below.len()];
    for (component, below) in below.iter().enumerate() {
        let members = components.members.of(component as i32);
        work.steps(members.len() + below.len())?;
        hit[component] = members
            .iter()
            .any(|&member| is_target(nodes[member as usize]))
            || below.iter().any(|&to| hit[to]);
    }
    Ok(hit)
}

const NONE: u32 = u32::MAX;

// §4.5's canonical routes from one entry state: a prefix of a canonical route is canonical, so
// they form a tree, found breadth first taking each state's least next states first.
struct Tree {
    order: Vec<i32>,
    // Per place, the edge entry reaching it.
    edge: Vec<u32>,
    // Per place, where its children start in `order`; they end where the next place's start.
    kids: Vec<u32>,
    // Its first place among all trees' places.
    base: usize,
}

// A condensed path is a path over places of the trees of the states it enters components at.
struct Routes {
    trees: Vec<Tree>,
    size: usize,
    // Per component, the first of its trees and how many.
    of_component: Vec<(usize, usize)>,
    tree_of: Vec<u32>,
    // Per state, the edge entries leaving its component for a tree, with the tree.
    exits: Lists,
    exit_trees: Vec<u32>,
    held: Ticket,
}

impl HeapBytes for Tree {
    fn heap_bytes(&self) -> usize {
        let Tree {
            order,
            edge,
            kids,
            base: _,
        } = self;
        order.heap_bytes() + edge.heap_bytes() + kids.heap_bytes()
    }
}

impl Routes {
    fn counted(&mut self, within: usize, work: &mut Work) -> Done<()> {
        let bytes = self.trees.capacity() * size_of::<Tree>()
            + within
            + self.of_component.heap_bytes()
            + self.tree_of.heap_bytes()
            + self.exits.heap_bytes()
            + self.exit_trees.heap_bytes();
        self.held.resize(work, bytes)
    }
}

impl Routes {
    fn exits(&self, state: i32) -> impl Iterator<Item = (usize, usize)> + '_ {
        let from = self.exits.start[state as usize] as usize;
        self.exits
            .of(state)
            .iter()
            .zip(&self.exit_trees[from..])
            .map(|(&edge, &tree)| (edge as usize, tree as usize))
    }
}

// Per place, the numbers of states of its paths to one target, ascending and at most `cap`
// of them. A longer one is only listed after `cap` shorter paths with the same prefix.
struct Lengths {
    span: Vec<(u32, u32)>,
    values: Vec<u32>,
    held: Ticket,
}

impl Lengths {
    fn of(&self, place: usize) -> &[u32] {
        let (start, len) = self.span[place];
        &self.values[start as usize..(start + len) as usize]
    }

    fn has(&self, place: usize, length: u32) -> bool {
        self.of(place).binary_search(&length).is_ok()
    }
}

#[derive(Clone, Copy)]
struct Step {
    source: i32,
    node: i32,
    edge: u32,
    tree: usize,
    place: u32,
    // Parallel list entries to this state, which lead to the same place.
    count: u64,
}

// B3: listing the first `cap` of each count's paths, of at most `longest` states each.
fn afford<'a>(
    counts: impl Iterator<Item = (&'a Count, usize)>,
    cap: usize,
    work: &mut Work,
) -> Done<()> {
    let most = BigUint::from(cap);
    let mut bound = BigUint::ZERO;
    for (count, longest) in counts {
        bound += count.big().min(most.clone()) * (2 * longest as u128 + 1);
    }
    if affords(work, &bound) {
        Ok(())
    } else {
        Err(listing_error(&bound, work.left()))
    }
}

fn listing_error(bound: &BigUint, left: f64) -> Fail {
    Fail::Steps(format!(
        "These paths need up to {} steps; {} are left",
        sized(bound),
        number(left)
    ))
}

impl Relation {
    /// Per source and target with a path, its first `cap` paths in path order (§4.4), bounded
    /// before any is listed (B3).
    pub fn listings(&self, cap: usize, work: &mut Work) -> Done<Held<PathListing>> {
        let tally = self.tally(work)?;
        afford(
            tally.iter().map(|(_, _, count, longest)| (count, *longest)),
            cap,
            work,
        )?;
        let at = |source: i32| {
            self.roots
                .binary_search_by_key(&source, |&(source, _)| source)
                .expect("a source of the relation")
        };
        let routes = self.routes(work)?;
        let mut pairs: Vec<(i32, i32)> = tally
            .iter()
            .map(|&(source, target, _, _)| (target, source))
            .collect();
        charge_sort(pairs.len(), work)?;
        pairs.sort_unstable();
        let mut found = Held::with_capacity(pairs.len(), work)?;
        for group in pairs.chunk_by(|a, b| a.0 == b.0) {
            let target = group[0].0;
            let lister = self.lister(&routes, |node| node == target, cap, work)?;
            for &(_, source) in group {
                let paths = lister.list(&self.roots[at(source)].1, work)?.into_vec();
                found.push(
                    PathListing {
                        source,
                        target,
                        paths,
                    },
                    work,
                )?;
            }
        }
        found.sort_unstable_by_key(|listing| (listing.source, listing.target));
        Ok(found)
    }

    /// Per package, and per source with `by_source`, the first `cap` paths in path order to any
    /// of its dependencies (§5), bounded before any is listed (B3). Dependencies ascending.
    pub fn why(
        &self,
        packages: &[(i32, &[i32])],
        cap: usize,
        total: bool,
        by_source: bool,
        work: &mut Work,
    ) -> Done<Held<WhyListing>> {
        let ending = self.ending(work)?;
        let mut merged = Vec::new();
        let sources: Vec<Partition> = if by_source {
            self.roots
                .iter()
                .map(|(source, roots)| (Some(*source), roots.as_slice()))
                .collect()
        } else {
            merged.extend(
                self.roots
                    .iter()
                    .flat_map(|(_, roots)| roots.iter().copied()),
            );
            charge_sort(merged.len(), work)?;
            merged.sort_unstable();
            merged.dedup();
            vec![(None, merged.as_slice())]
        };
        let mut below = Below::new(self.leaving.len());
        let mut ends = Vec::new();
        let mut partitions = Vec::new();
        for &(package, dependencies) in packages {
            work.steps(dependencies.len())?;
            ends.clear();
            ends.extend(
                dependencies
                    .iter()
                    .filter_map(|dependency| ending.get(dependency))
                    .flatten(),
            );
            if ends.is_empty() {
                continue;
            }
            self.below_counts(&ends, &mut below, work)?;
            for &(source, roots) in &sources {
                let (count, longest) = self.paths_from(roots, &below, work)?;
                if !count.is_zero() {
                    partitions.push((package, dependencies, source, roots, count, longest));
                }
            }
        }
        afford(
            partitions
                .iter()
                .map(|(_, _, _, _, count, longest)| (count, *longest)),
            cap,
            work,
        )?;
        let routes = self.routes(work)?;
        let mut found = Held::with_capacity(partitions.len(), work)?;
        let mut partitions = partitions.into_iter().peekable();
        while let Some(&(package, dependencies, ..)) = partitions.peek() {
            let is_target = |node| dependencies.binary_search(&node).is_ok();
            let lister = self.lister(&routes, is_target, cap, work)?;
            while let Some((_, _, source, roots, count, _)) =
                partitions.next_if(|partition| partition.0 == package)
            {
                let paths = lister.list(roots, work)?.into_vec();
                found.push(
                    WhyListing {
                        package,
                        source,
                        paths,
                        total: total.then_some(count),
                    },
                    work,
                )?;
            }
        }
        Ok(found)
    }

    fn lister<'a>(
        &'a self,
        routes: &'a Routes,
        is_target: impl Fn(i32) -> bool,
        cap: usize,
        work: &mut Work,
    ) -> Done<Lister<'a>> {
        Ok(Lister {
            relation: self,
            routes,
            lengths: self.lengths(routes, is_target, cap, work)?,
            cap,
        })
    }

    fn routes(&self, work: &mut Work) -> Done<Routes> {
        let count = self.below.len();
        let states = self.nodes.len();
        let mut slot = vec![0u32; states];
        work.steps(2 * (states + self.edges.targets.len()))?;
        for component in 0..count {
            for (at, &member) in self
                .components
                .members
                .of(component as i32)
                .iter()
                .enumerate()
            {
                slot[member as usize] = at as u32;
            }
        }
        let mut entries: Vec<(usize, i32)> = self
            .roots
            .iter()
            .flat_map(|(_, roots)| roots.iter().map(|&(_, root)| root))
            .chain(
                (0..states as i32)
                    .flat_map(|state| self.edges.of(state).iter().map(move |&to| (state, to)))
                    .filter(|&(state, to)| self.component(state) != self.component(to))
                    .map(|(_, to)| to),
            )
            .filter(|&state| self.on_path(state))
            .map(|state| (self.component(state), state))
            .collect();
        charge_sort(entries.len(), work)?;
        entries.sort_unstable();
        entries.dedup();
        let mut routes = Routes {
            trees: Vec::with_capacity(entries.len()),
            size: 0,
            of_component: vec![(0, 0); count],
            tree_of: vec![NONE; states],
            exits: Lists {
                start: vec![0],
                targets: Vec::new(),
            },
            exit_trees: Vec::new(),
            held: work.ticket(),
        };
        let mut within = 0;
        for &(component, entry) in &entries {
            let at = routes.trees.len();
            if routes.of_component[component].1 == 0 {
                routes.of_component[component].0 = at;
            }
            routes.of_component[component].1 += 1;
            let tree = self.tree(entry, routes.size, &slot, work)?;
            routes.size += tree.order.len();
            within += tree.heap_bytes();
            routes.trees.push(tree);
            routes.tree_of[entry as usize] = at as u32;
            routes.counted(within, work)?;
        }
        for state in 0..states as i32 {
            let first = self.edges.start[state as usize] as usize;
            for (at, &to) in self.edges.of(state).iter().enumerate() {
                let tree = routes.tree_of[to as usize];
                if tree != NONE && self.component(to) != self.component(state) {
                    routes.exits.targets.push((first + at) as i32);
                    routes.exit_trees.push(tree);
                }
            }
            routes.exits.start.push(routes.exits.targets.len() as i32);
        }
        routes.counted(within, work)?;
        Ok(routes)
    }

    fn tree(&self, entry: i32, base: usize, slot: &[u32], work: &mut Work) -> Done<Tree> {
        let component = self.component(entry);
        let mut place = vec![NONE; self.components.members.of(component as i32).len()];
        place[slot[entry as usize] as usize] = 0;
        let mut order = vec![entry];
        let mut edge = vec![NONE];
        let mut kids = Vec::new();
        let mut found = Vec::new();
        let mut head = 0;
        while head < order.len() {
            let state = order[head];
            kids.push(order.len() as u32);
            let first = self.edges.start[state as usize] as usize;
            let out = self.edges.of(state);
            work.steps(out.len() + 1)?;
            found.clear();
            for (at, &to) in out.iter().enumerate() {
                if self.component(to) == component && place[slot[to as usize] as usize] == NONE {
                    found.push((
                        self.own[to as usize],
                        self.nodes[to as usize],
                        first + at,
                        to,
                    ));
                }
            }
            charge_sort(found.len(), work)?;
            found.sort_unstable();
            for &(_, _, at, to) in &found {
                let seen = &mut place[slot[to as usize] as usize];
                if *seen == NONE {
                    *seen = order.len() as u32;
                    order.push(to);
                    edge.push(at as u32);
                }
            }
            head += 1;
        }
        kids.push(order.len() as u32);
        Ok(Tree {
            order,
            edge,
            kids,
            base,
        })
    }

    fn lengths(
        &self,
        routes: &Routes,
        is_target: impl Fn(i32) -> bool,
        cap: usize,
        work: &mut Work,
    ) -> Done<Lengths> {
        work.steps(routes.size)?;
        let hit = reaching(&self.components, &self.below, &self.nodes, &is_target, work)?;
        let held = work.take(routes.size * size_of::<(u32, u32)>())?;
        let mut lengths = Lengths {
            span: vec![(0, 0); routes.size],
            values: Vec::new(),
            held,
        };
        let mut found: Vec<u32> = Vec::new();
        for (component, &(first, trees)) in routes.of_component.iter().enumerate() {
            if !hit[component] {
                continue;
            }
            for Tree {
                order, kids, base, ..
            } in &routes.trees[first..first + trees]
            {
                for place in (0..order.len()).rev() {
                    let state = order[place];
                    found.clear();
                    if is_target(self.nodes[state as usize]) {
                        found.push(1);
                    }
                    let next = (kids[place]..kids[place + 1])
                        .map(|kid| base + kid as usize)
                        .chain(routes.exits(state).map(|(_, tree)| routes.trees[tree].base));
                    for next in next {
                        work.one()?;
                        found.extend(lengths.of(next).iter().map(|&length| length + 1));
                    }
                    charge_sort(found.len(), work)?;
                    found.sort_unstable();
                    found.dedup();
                    found.truncate(cap);
                    lengths.span[base + place] = (lengths.values.len() as u32, found.len() as u32);
                    lengths.values.extend_from_slice(&found);
                    let bytes = lengths.span.heap_bytes() + lengths.values.heap_bytes();
                    lengths.held.resize(work, bytes)?;
                }
            }
        }
        Ok(lengths)
    }
}

struct Lister<'a> {
    relation: &'a Relation,
    routes: &'a Routes,
    lengths: Lengths,
    cap: usize,
}

impl Lister<'_> {
    // Lengths ascending, and each length's paths depth first in least next state order, is
    // path order: within one length, the lexicographic order of their states.
    fn list(&self, roots: &[(i32, i32)], work: &mut Work) -> Done<Held<Vec<PathSegment>>> {
        let mut starts: Vec<Step> = roots
            .iter()
            .filter_map(|&(walked, root)| {
                let tree = self.routes.tree_of[root as usize];
                (tree != NONE).then(|| Step {
                    source: walked,
                    node: self.relation.nodes[root as usize],
                    edge: NONE,
                    tree: tree as usize,
                    place: 0,
                    count: 1,
                })
            })
            .collect();
        charge_sort(starts.len(), work)?;
        starts.sort_unstable_by_key(|start| (start.source, start.node));
        let mut sizes: Vec<(u32, usize)> = starts
            .iter()
            .enumerate()
            .flat_map(|(at, start)| {
                let base = self.routes.trees[start.tree].base;
                self.lengths.of(base).iter().map(move |&size| (size, at))
            })
            .collect();
        charge_sort(sizes.len(), work)?;
        sizes.sort_unstable();
        let mut found = Held::new(work);
        for (size, at) in sizes {
            if found.len() == self.cap {
                break;
            }
            self.list_from(starts[at], size, &mut found, work)?;
        }
        Ok(found)
    }

    fn list_from(
        &self,
        start: Step,
        size: u32,
        found: &mut Held<Vec<PathSegment>>,
        work: &mut Work,
    ) -> Done<()> {
        let mut path = vec![(start.source, start.node)];
        if size == 1 {
            return self.found(&path, 1, found, work);
        }
        let mut counts = vec![1u64];
        let mut stack = vec![(self.steps(&start, size - 1, work)?, 0)];
        while let Some((steps, at)) = stack.last_mut() {
            let Some(&step) = steps.get(*at) else {
                stack.pop();
                path.pop();
                counts.pop();
                continue;
            };
            *at += 1;
            path.push((step.source, step.node));
            let count = counts[counts.len() - 1].saturating_mul(step.count);
            let left = size - path.len() as u32;
            if left == 0 {
                self.found(&path, count, found, work)?;
                path.pop();
                if found.len() == self.cap {
                    return Ok(());
                }
                continue;
            }
            counts.push(count);
            stack.push((self.steps(&step, left, work)?, 0));
        }
        Ok(())
    }

    // Paths through parallel entries have the same states, so they are listed together.
    fn found(
        &self,
        path: &[(i32, i32)],
        count: u64,
        found: &mut Held<Vec<PathSegment>>,
        work: &mut Work,
    ) -> Done<()> {
        let listed = segments(path, work)?;
        let copies = (self.cap - found.len()).min(usize::try_from(count).unwrap_or(usize::MAX));
        work.steps(path.len().saturating_mul(copies - 1))?;
        for _ in 1..copies {
            found.push(listed.clone(), work)?;
        }
        found.push(listed, work)
    }

    // The next states from a place that have paths of `left` more states, in path order.
    fn steps(&self, from: &Step, left: u32, work: &mut Work) -> Done<Vec<Step>> {
        let relation = self.relation;
        let Tree {
            order,
            edge,
            kids,
            base,
        } = &self.routes.trees[from.tree];
        let place = from.place as usize;
        let mut found = Vec::new();
        for kid in kids[place]..kids[place + 1] {
            work.one()?;
            if self.lengths.has(base + kid as usize, left) {
                let at = edge[kid as usize];
                found.push(Step {
                    source: relation.read_across(at as usize, from.source),
                    node: relation.nodes[order[kid as usize] as usize],
                    edge: at,
                    tree: from.tree,
                    place: kid,
                    count: 1,
                });
            }
        }
        for (at, tree) in self.routes.exits(order[place]) {
            work.one()?;
            if self.lengths.has(self.routes.trees[tree].base, left) {
                found.push(Step {
                    source: relation.read_across(at, from.source),
                    node: relation.nodes[relation.edges.targets[at] as usize],
                    edge: at as u32,
                    tree,
                    place: 0,
                    count: 1,
                });
            }
        }
        charge_sort(found.len(), work)?;
        found.sort_unstable_by_key(|step| (step.source, step.node, step.edge));
        found.dedup_by(|step, kept| {
            let parallel = (step.source, step.node) == (kept.source, kept.node);
            if parallel {
                kept.count = kept.count.saturating_add(step.count);
            }
            parallel
        });
        Ok(found)
    }
}

fn segments(path: &[(i32, i32)], work: &mut Work) -> Done<Vec<PathSegment>> {
    work.steps(path.len())?;
    let mut segments: Vec<PathSegment> = Vec::new();
    for &(source, node) in path {
        match segments.last_mut() {
            Some(last) if last.source == source => last.nodes.push(node),
            _ => segments.push(PathSegment {
                source,
                nodes: vec![node],
            }),
        }
    }
    Ok(segments)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use rustc_hash::FxHashSet as FxSet;

    use super::{Relation, crossed_cycles, read};
    use crate::graph::records::Records;
    use crate::query::model::Model;
    use crate::spec::Spec;
    use crate::testing::{ROUTE_DOCUMENT, ROUTES};
    use crate::work::{Meter, Work, unmetered};

    #[test]
    fn charges_building_beyond_its_reading() {
        let spec = Spec::compile(ROUTES).expect("spec");
        let records = Records::parse(&spec, ROUTE_DOCUMENT).expect("records");
        let model = Model::load(&spec, "route", &records, &mut unmetered()).expect("model");
        let from = spec.walks[model.walk].from;
        let sources = [7, 8];
        let mut reading = unmetered();
        let (graph, components) = read(
            &model,
            from,
            &sources,
            None,
            &FxSet::default(),
            &mut reading,
        )
        .expect("read");
        crossed_cycles(&graph, &components, &mut reading).expect("cycles");
        model.drop_run(&reading);
        let build =
            |work: &mut Work| Relation::build(&model, from, &sources, &[3], None, &[], work);
        let mut free = unmetered();
        let relation = build(&mut free).expect("build");
        model.drop_run(&free);
        let searching = relation.nodes.len() + relation.below.iter().map(Vec::len).sum::<usize>();
        let meter = Meter {
            budget: reading.spent + searching as f64,
            time_limit_ms: f64::INFINITY,
            memory_limit: f64::INFINITY,
            asked: Instant::now(),
        };
        assert!(build(&mut Work::new("test", &meter)).is_err());
    }
}
