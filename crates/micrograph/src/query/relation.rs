use crate::query::counts::Count;
use crate::query::hits::{Components, Lists};
use crate::query::members::{Entry, enter_of, entered_from};
use crate::query::model::{Model, components_of};
use crate::query::subjects::sorted_unique;
use crate::work::{Done, Work};
use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};

/// A `paths` relation over §1's reading graph of its sources, crossed under `entry` when it has
/// one: every state reachable from their root states.
pub struct Relation {
    states: Vec<(i32, i32)>,
    edges: Lists,
    // Per answer source, ascending, its distinct root states.
    roots: Vec<(i32, Vec<i32>)>,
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

struct States {
    states: Vec<(i32, i32)>,
    at: FxMap<(i32, i32), i32>,
}

impl States {
    fn id(&mut self, state: (i32, i32)) -> i32 {
        *self.at.entry(state).or_insert_with(|| {
            self.states.push(state);
            self.states.len() as i32 - 1
        })
    }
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
        let mut found = States {
            states: Vec::new(),
            at: FxMap::default(),
        };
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
                for &root in model.roots.of(walked) {
                    work.one()?;
                    ids.push(found.id((walked, root)));
                }
            }
            roots.push((source, sorted_unique(ids)));
        }
        let mut start = vec![0];
        let mut next_states = Vec::new();
        let mut next = 0;
        while next < found.states.len() {
            let (source, node) = found.states[next];
            work.one()?;
            let context = model.context_of(source);
            for &child in model.step.of(node) {
                work.one()?;
                let child = context.map_or(child, |context| model.rewritten(context, child));
                next_states.push(found.id((source, child)));
            }
            if let Some(entry) = entry
                && model.crossing[node as usize] != 0
            {
                let into = model.subject_of[node as usize];
                work.steps(enter_of(model, into).len())?;
                for entered in entered_from(model, into, source, entry) {
                    for &root in model.roots.of(entered) {
                        work.one()?;
                        next_states.push(found.id((entered, root)));
                    }
                }
            }
            start.push(next_states.len() as i32);
            next += 1;
        }
        let states = found.states;
        let edges = Lists {
            start,
            targets: next_states,
        };
        work.steps(2 * (states.len() + edges.targets.len()))?;
        let components = components_of(states.len(), &edges);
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
                .any(|&member| wanted.contains(&states[member as usize].1))
                || below[component].iter().any(|&to| hit[to]);
        }
        let unresolved = states
            .iter()
            .map(|&(_, node)| unresolved.binary_search(&node).is_ok())
            .collect();
        Ok(Relation {
            states,
            edges,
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
        self.states
            .iter()
            .zip(&self.unresolved)
            .filter(|&(_, &marked)| marked)
            .map(|(&(_, node), _)| node)
    }

    pub fn counts(&self, work: &mut Work) -> Done<Vec<(i32, i32, Count)>> {
        let mut ending: FxMap<i32, Vec<usize>> = self
            .targets
            .iter()
            .map(|&target| (target, Vec::new()))
            .collect();
        work.steps(self.states.len())?;
        for (at, &(_, node)) in self.states.iter().enumerate() {
            if let Some(ending) = ending.get_mut(&node) {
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
                for &root in roots {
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
            .filter(|(_, roots)| roots.iter().any(|&root| self.on_path(root)))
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
                .map(|&member| self.states[member as usize].1)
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
            let components = sorted_unique(roots.iter().map(|&root| self.component(root) as i32));
            let mut nodes = Vec::new();
            for component in components {
                work.steps(reached[component as usize].len() + 1)?;
                nodes.extend_from_slice(&reached[component as usize]);
            }
            found.push(Reach {
                source: *source,
                reaches: roots.iter().any(|&root| self.on_path(root)),
                unresolved: sorted_unique(nodes),
            });
        }
        Ok(found)
    }

    pub fn graphs(&self, work: &mut Work) -> Done<Vec<SourceGraph>> {
        let mut found = Vec::new();
        for (source, roots) in &self.roots {
            let mut seen: FxSet<i32> = roots
                .iter()
                .copied()
                .filter(|&root| self.on_path(root))
                .collect();
            if seen.is_empty() {
                continue;
            }
            let mut walk: Vec<i32> = seen.iter().copied().collect();
            while let Some(state) = walk.pop() {
                for &to in self.edges.of(state) {
                    work.one()?;
                    if self.on_path(to) && seen.insert(to) {
                        walk.push(to);
                    }
                }
            }
            let mut ids: Vec<i32> = seen.into_iter().collect();
            ids.sort_unstable_by_key(|&state| self.states[state as usize]);
            let index: FxMap<i32, usize> =
                ids.iter().enumerate().map(|(at, &id)| (id, at)).collect();
            let mut edges = Vec::new();
            for (from, &id) in ids.iter().enumerate() {
                for to in self.edges.of(id) {
                    work.one()?;
                    if let Some(&to) = index.get(to) {
                        edges.push((from, to));
                    }
                }
            }
            edges.sort_unstable();
            found.push(SourceGraph {
                source: *source,
                states: ids.iter().map(|&id| self.states[id as usize]).collect(),
                edges,
            });
        }
        Ok(found)
    }
}
