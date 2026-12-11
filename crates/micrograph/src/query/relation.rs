use crate::query::counts::Count;
use crate::query::hits::{Components, Lists};
use crate::query::members::{Entry, enter_of, entered_from};
use crate::query::model::{Model, components_of};
use crate::query::subjects::sorted_unique;
use crate::util::interner::Symbol;
use crate::work::{Done, Work};
use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};

/// A `paths` relation over §1's reading graph of its sources, crossed under `entry` when it has
/// one: every state reachable from their root states.
// States are shared by sources that read alike, and a crossing edge names the source it
// enters, so each path of §1's graph is one path here.
pub struct Relation {
    nodes: Vec<i32>,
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
}

pub struct SourceGraph {
    pub source: i32,
    pub states: Vec<(i32, i32)>,
    pub edges: Vec<(usize, usize)>,
}

pub struct Reach {
    pub source: i32,
    pub reaches: bool,
    pub unresolved: Vec<i32>,
}

// Sources with one rewrite context, and one match name when crossings match on it, read
// alike: their states have the same edges.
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
}

struct Reader<'a> {
    model: &'a Model,
    entry: Option<Entry>,
    split: &'a FxSet<Class>,
    ids: FxMap<Class, usize>,
    classes: Vec<(i32, Class)>,
    states: Vec<(usize, i32)>,
    at: FxMap<(usize, i32), i32>,
}

impl Reader<'_> {
    fn class(&mut self, source: i32) -> usize {
        let name = match self.entry {
            Some(Entry::Matching) => self.model.name(source),
            _ => None,
        };
        let alike = Class::Alike(self.model.context_of(source), name);
        let class = if self.split.contains(&alike) {
            Class::Own(source)
        } else {
            alike
        };
        let next = self.classes.len();
        let id = *self.ids.entry(class).or_insert(next);
        if id == next {
            self.classes.push((source, class));
        }
        id
    }

    fn id(&mut self, class: usize, node: i32) -> i32 {
        let state = (class, node);
        *self.at.entry(state).or_insert_with(|| {
            self.states.push(state);
            self.states.len() as i32 - 1
        })
    }

    fn read(mut self, from: i32, sources: &[i32], work: &mut Work) -> Done<Graph> {
        let model = self.model;
        let mut roots = Vec::with_capacity(sources.len());
        for &source in sources {
            work.one()?;
            let walked = if model.kinds[source as usize] == from {
                std::slice::from_ref(&source)
            } else {
                enter_of(model, source)
            };
            let mut ids = Vec::new();
            for &walked in walked {
                let class = self.class(walked);
                for &root in model.roots.of(walked) {
                    work.one()?;
                    ids.push((walked, self.id(class, root)));
                }
            }
            ids.sort_unstable();
            ids.dedup();
            roots.push((source, ids));
        }
        let mut start = vec![0];
        let mut targets = Vec::new();
        let mut enters = Vec::new();
        let mut crossings = Vec::new();
        let mut next = 0;
        while next < self.states.len() {
            let (class, node) = self.states[next];
            let source = self.classes[class].0;
            work.one()?;
            let context = model.context_of(source);
            for &child in model.step.of(node) {
                work.one()?;
                let child = context.map_or(child, |context| model.rewritten(context, child));
                targets.push(self.id(class, child));
                enters.push(-1);
            }
            if let Some(entry) = self.entry
                && model.crossing[node as usize] != 0
            {
                let into = model.subject_of[node as usize];
                work.steps(enter_of(model, into).len())?;
                for entered in entered_from(model, into, source, entry) {
                    let class = self.class(entered);
                    for &root in model.roots.of(entered) {
                        work.one()?;
                        crossings.push((next as i32, targets.len()));
                        targets.push(self.id(class, root));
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
    };
    let graph = reader.read(from, sources, work)?;
    work.steps(2 * (graph.states.len() + graph.edges.targets.len()))?;
    let components = components_of(graph.states.len(), &graph.edges);
    Ok((graph, components))
}

// Sharing on a cycle through a crossing would join states of different sources into one
// component, so such a class is split into its sources.
fn crossed_cycles(graph: &Graph, components: &Components, work: &mut Work) -> Done<FxSet<Class>> {
    work.steps(graph.crossings.len())?;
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
        let none = FxSet::default();
        let (mut graph, mut components) = read(model, from, sources, entry, &none, work)?;
        let split = crossed_cycles(&graph, &components, work)?;
        if !split.is_empty() {
            (graph, components) = read(model, from, sources, entry, &split, work)?;
        }
        let Graph {
            states,
            edges,
            enters,
            roots,
            ..
        } = graph;
        let nodes: Vec<i32> = states.into_iter().map(|(_, node)| node).collect();
        let count = components.members.count();
        let mut leaving = Vec::with_capacity(count);
        let mut below: Vec<Vec<usize>> = Vec::with_capacity(count);
        for component in 0..count {
            let out: Vec<usize> = components
                .members
                .of(component as i32)
                .iter()
                .flat_map(|&member| edges.of(member))
                .map(|&to| components.of[to as usize] as usize)
                .filter(|&to| to != component)
                .collect();
            below.push(
                sorted_unique(out.iter().map(|&to| to as i32))
                    .into_iter()
                    .map(|to| to as usize)
                    .collect(),
            );
            leaving.push(out);
        }
        let wanted: FxSet<i32> = targets.iter().copied().collect();
        let mut hit = vec![false; count];
        for component in 0..count {
            let members = components.members.of(component as i32);
            work.steps(members.len() + below[component].len())?;
            hit[component] = members
                .iter()
                .any(|&member| wanted.contains(&nodes[member as usize]))
                || below[component].iter().any(|&to| hit[to]);
        }
        let unresolved = nodes
            .iter()
            .map(|node| unresolved.binary_search(node).is_ok())
            .collect();
        Ok(Relation {
            nodes,
            edges,
            enters,
            roots,
            components,
            leaving,
            below,
            targets: targets.to_vec(),
            hit,
            unresolved,
        })
    }

    fn component(&self, state: i32) -> usize {
        self.components.of[state as usize] as usize
    }

    fn on_path(&self, state: i32) -> bool {
        self.hit[self.component(state)]
    }

    /// The unresolved nodes its sources reach (§7).
    pub fn caveat(&self) -> impl Iterator<Item = i32> + '_ {
        self.nodes
            .iter()
            .zip(&self.unresolved)
            .filter(|&(_, &marked)| marked)
            .map(|(&node, _)| node)
    }

    pub fn counts(&self, work: &mut Work) -> Done<Vec<(i32, i32, Count)>> {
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
        let size = self.leaving.len();
        let mut found = Vec::new();
        let mut own = vec![0u64; size];
        let mut count = vec![Count::zero(); size];
        for target in &self.targets {
            let ending = &ending[target];
            if ending.is_empty() {
                continue;
            }
            own.fill(0);
            for &component in ending {
                own[component] += 1;
            }
            for component in 0..size {
                work.one()?;
                let mut total = Count::Small(own[component]);
                for &to in &self.leaving[component] {
                    work.steps(count[to].words())?;
                    total = total.add(&count[to]);
                }
                count[component] = total;
            }
            for (source, roots) in &self.roots {
                let mut total = Count::zero();
                for &(_, root) in roots {
                    let below = &count[self.component(root)];
                    work.steps(below.words())?;
                    total = total.add(below);
                }
                if !total.is_zero() {
                    found.push((*source, *target, total));
                }
            }
        }
        found.sort_unstable_by_key(|&(source, target, _)| (source, target));
        Ok(found)
    }

    pub fn sources(&self) -> Vec<i32> {
        self.roots
            .iter()
            .filter(|(_, roots)| roots.iter().any(|&(_, root)| self.on_path(root)))
            .map(|&(source, _)| source)
            .collect()
    }

    pub fn reaches(&self, work: &mut Work) -> Done<Vec<Reach>> {
        let size = self.below.len();
        let mut reached: Vec<Vec<i32>> = Vec::with_capacity(size);
        for component in 0..size {
            let members = self.components.members.of(component as i32);
            let mut found: Vec<i32> = members
                .iter()
                .filter(|&&member| self.unresolved[member as usize])
                .map(|&member| self.nodes[member as usize])
                .collect();
            for &to in &self.below[component] {
                work.steps(reached[to].len() + 1)?;
                found.extend_from_slice(&reached[to]);
            }
            work.steps(found.len() + members.len())?;
            reached.push(sorted_unique(found));
        }
        let mut found = Vec::with_capacity(self.roots.len());
        for (source, roots) in &self.roots {
            let components =
                sorted_unique(roots.iter().map(|&(_, root)| self.component(root) as i32));
            let mut nodes = Vec::new();
            for component in components {
                work.steps(reached[component as usize].len() + 1)?;
                nodes.extend_from_slice(&reached[component as usize]);
            }
            found.push(Reach {
                source: *source,
                reaches: roots.iter().any(|&(_, root)| self.on_path(root)),
                unresolved: sorted_unique(nodes),
            });
        }
        Ok(found)
    }

    // A state is read back as §1's: the source it was entered from, and its node.
    pub fn graphs(&self, work: &mut Work) -> Done<Vec<SourceGraph>> {
        let mut found = Vec::new();
        for (source, roots) in &self.roots {
            let mut seen: FxSet<(i32, i32)> = roots
                .iter()
                .copied()
                .filter(|&(_, root)| self.on_path(root))
                .collect();
            if seen.is_empty() {
                continue;
            }
            let mut walk: Vec<(i32, i32)> = seen.iter().copied().collect();
            while let Some((read, state)) = walk.pop() {
                for (to, read) in self.next(read, state) {
                    work.one()?;
                    if self.on_path(to) && seen.insert((read, to)) {
                        walk.push((read, to));
                    }
                }
            }
            let mut ids: Vec<(i32, i32)> = seen.into_iter().collect();
            ids.sort_unstable_by_key(|&(read, state)| (read, self.nodes[state as usize]));
            let index: FxMap<(i32, i32), usize> =
                ids.iter().enumerate().map(|(at, &id)| (id, at)).collect();
            let mut edges = Vec::new();
            for (from, &(read, state)) in ids.iter().enumerate() {
                for (to, read) in self.next(read, state) {
                    work.one()?;
                    if let Some(&to) = index.get(&(read, to)) {
                        edges.push((from, to));
                    }
                }
            }
            edges.sort_unstable();
            found.push(SourceGraph {
                source: *source,
                states: ids
                    .iter()
                    .map(|&(read, state)| (read, self.nodes[state as usize]))
                    .collect(),
                edges,
            });
        }
        Ok(found)
    }

    fn next(&self, read: i32, state: i32) -> impl Iterator<Item = (i32, i32)> + '_ {
        let from = self.edges.start[state as usize] as usize;
        self.edges
            .of(state)
            .iter()
            .enumerate()
            .map(move |(at, &to)| match self.enters[from + at] {
                -1 => (to, read),
                entered => (to, entered),
            })
    }
}
