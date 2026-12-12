use rustc_hash::FxHashMap as FxMap;

use super::{Chain, Chained, Listing, NONE, Relation};
use crate::query::hits::Lists;
use crate::query::subjects::charge_sort;
use crate::util::bytes::{HeapBytes, table_bytes_for};
use crate::work::{Done, Ticket, Work};

const INT: usize = size_of::<u32>();

pub type Dominated = (Option<i32>, i32);

// Numbered in depth-first order from vertex 0, which leads to the root states. Each target has a
// vertex fed by its states, whose dominators are the target's.
struct Flow {
    // A target's vertex is `(-1, index of the target)`.
    of: Vec<(i32, i32)>,
    parent: Vec<u32>,
    before: Lists,
    _held: Ticket,
}

struct Search<'a> {
    relation: &'a Relation,
    target_of: &'a [u32],
    of: Vec<(i32, i32)>,
    parent: Vec<u32>,
    edges: Vec<(u32, u32)>,
    ids: FxMap<(i32, i32), u32>,
    ends: FxMap<u32, u32>,
    walk: Vec<(u32, usize)>,
    held: Ticket,
}

impl Relation {
    /// §4.4's `dominators`: per target, and per source with `by_source`, the states other than
    /// the target's that every path to it passes, nearest first, as chains (§6).
    pub fn dominators(&self, by_source: bool, work: &mut Work) -> Done<Chained<Dominated>> {
        let (target_of, _target_of) = self.target_of(work)?;
        let mut listing = Listing::new(0, false, work)?;
        if by_source {
            for (source, roots) in &self.roots {
                self.dominated(Some(*source), roots, &target_of, &mut listing, work)?;
            }
        } else {
            let all: usize = self.roots.iter().map(|(_, roots)| roots.len()).sum();
            work.steps(self.roots.len() + all)?;
            let _roots = work.take(all * size_of::<(i32, i32)>())?;
            let mut roots: Vec<(i32, i32)> = Vec::with_capacity(all);
            roots.extend(
                self.roots
                    .iter()
                    .flat_map(|(_, roots)| roots.iter().copied()),
            );
            self.dominated(None, &roots, &target_of, &mut listing, work)?;
        }
        listing.chained(work)
    }

    fn target_of(&self, work: &mut Work) -> Done<(Vec<u32>, Ticket)> {
        let size = self.nodes.len();
        work.steps(self.targets.len() + size)?;
        let mut held = work.take(table_bytes_for::<(i32, u32)>(self.targets.len()))?;
        let index: FxMap<i32, u32> = self.targets.iter().copied().zip(0..).collect();
        held.add(size * INT)?;
        let target_of = self
            .nodes
            .iter()
            .map(|node| index.get(node).copied().unwrap_or(NONE))
            .collect();
        drop(index);
        held.shrink(size * INT);
        Ok((target_of, held))
    }

    fn dominated(
        &self,
        source: Option<i32>,
        roots: &[(i32, i32)],
        target_of: &[u32],
        listing: &mut Listing<Dominated>,
        work: &mut Work,
    ) -> Done<()> {
        let flow = Search::new(self, target_of, work)?.flow(roots, work)?;
        let (idom, mut held) = idoms(&flow, work)?;
        let size = flow.of.len();
        work.steps(size)?;
        let mut ends: Vec<(u32, u32)> = Vec::new();
        for (vertex, &(read, target)) in flow.of.iter().enumerate().skip(1) {
            if read == -1 {
                held.room(&mut ends, 1)?;
                ends.push((target as u32, vertex as u32));
            }
        }
        charge_sort(ends.len(), work)?;
        ends.sort_unstable();
        held.add(size * INT)?;
        let mut chain_of = vec![NONE; size];
        let mut climb: Vec<u32> = Vec::new();
        for (target, end) in ends {
            work.one()?;
            let mut nearest = idom[end as usize];
            if nearest != 0 && target_of[flow.of[nearest as usize].1 as usize] == target {
                nearest = idom[nearest as usize];
            }
            if nearest != 0 {
                let mut at = nearest;
                while at != 0 && chain_of[at as usize] == NONE {
                    work.one()?;
                    held.room(&mut climb, 1)?;
                    climb.push(at);
                    at = idom[at as usize];
                }
                let mut next = (at != 0).then(|| chain_of[at as usize]);
                while let Some(vertex) = climb.pop() {
                    let (read, state) = flow.of[vertex as usize];
                    let chain = Chain::new(read, self.nodes[state as usize], next);
                    let id = listing.chains.id(chain, work)?;
                    chain_of[vertex as usize] = id;
                    next = Some(id);
                }
                listing.chains.path(chain_of[nearest as usize], 1, work)?;
            }
            listing.close((source, self.targets[target as usize]))?;
        }
        Ok(())
    }
}

impl<'a> Search<'a> {
    fn new(relation: &'a Relation, target_of: &'a [u32], work: &mut Work) -> Done<Search<'a>> {
        let mut search = Search {
            relation,
            target_of,
            of: Vec::new(),
            parent: Vec::new(),
            edges: Vec::new(),
            ids: FxMap::default(),
            ends: FxMap::default(),
            walk: Vec::new(),
            held: work.ticket(),
        };
        search.number(NONE, (-1, -1))?;
        Ok(search)
    }

    // Lengauer and Tarjan's step 1, the search's stack in place of their recursion.
    fn flow(mut self, roots: &[(i32, i32)], work: &mut Work) -> Done<Flow> {
        let relation = self.relation;
        for &root in roots {
            work.one()?;
            if !relation.on_path(root.1) {
                continue;
            }
            self.reach(0, root)?;
            while let Some(top) = self.walk.last_mut() {
                let (vertex, at) = *top;
                let (read, state) = self.of[vertex as usize];
                let next = relation.edges.of(state);
                let Some(&to) = next.get(at) else {
                    self.walk.pop();
                    continue;
                };
                top.1 += 1;
                work.one()?;
                if relation.on_path(to) {
                    let edge = relation.edges.start[state as usize] as usize + at;
                    self.reach(vertex, (relation.read_across(edge, read), to))?;
                }
            }
        }
        let Search {
            of,
            parent,
            edges,
            ids,
            ends,
            walk,
            mut held,
            ..
        } = self;
        drop((ids, ends, walk));
        held.shrink(of.heap_bytes() + parent.heap_bytes() + edges.heap_bytes());
        let size = of.len();
        work.steps(size + 2 * edges.len())?;
        held.add((2 * size + 1 + edges.len()) * INT)?;
        let mut start = vec![0i32; size + 1];
        for &(_, to) in &edges {
            start[to as usize + 1] += 1;
        }
        for at in 0..size {
            start[at + 1] += start[at];
        }
        let mut fill = start[..size].to_vec();
        let mut targets = vec![0i32; edges.len()];
        for &(from, to) in &edges {
            let slot = &mut fill[to as usize];
            targets[*slot as usize] = from as i32;
            *slot += 1;
        }
        drop((fill, edges));
        let before = Lists { start, targets };
        held.shrink(of.heap_bytes() + parent.heap_bytes() + before.heap_bytes());
        Ok(Flow {
            of,
            parent,
            before,
            _held: held,
        })
    }

    fn reach(&mut self, from: u32, (read, state): (i32, i32)) -> Done<()> {
        let to = match self.ids.get(&(read, state)) {
            Some(&to) => to,
            None => {
                let to = self.number(from, (read, state))?;
                self.held.room(&mut self.ids, 1)?;
                self.ids.insert((read, state), to);
                self.held.room(&mut self.walk, 1)?;
                self.walk.push((to, 0));
                let target = self.target_of[state as usize];
                if target != NONE {
                    let end = match self.ends.get(&target) {
                        Some(&end) => end,
                        None => {
                            let end = self.number(to, (-1, target as i32))?;
                            self.held.room(&mut self.ends, 1)?;
                            self.ends.insert(target, end);
                            end
                        }
                    };
                    self.edge(to, end)?;
                }
                to
            }
        };
        self.edge(from, to)
    }

    fn number(&mut self, parent: u32, vertex: (i32, i32)) -> Done<u32> {
        let id = self.of.len() as u32;
        if id == NONE {
            return crate::work::error("More states than an index can name");
        }
        self.held.room(&mut self.of, 1)?;
        self.held.room(&mut self.parent, 1)?;
        self.of.push(vertex);
        self.parent.push(parent);
        Ok(id)
    }

    fn edge(&mut self, from: u32, to: u32) -> Done<()> {
        self.held.room(&mut self.edges, 1)?;
        self.edges.push((from, to));
        Ok(())
    }
}

// Lengauer and Tarjan's steps 2 to 4 with §4's simple LINK and EVAL: per vertex, its immediate
// dominator by number, 0 for vertex 0.
fn idoms(flow: &Flow, work: &mut Work) -> Done<(Vec<u32>, Ticket)> {
    let size = flow.of.len();
    work.steps(size)?;
    let mut held = work.take(7 * size * INT)?;
    let mut semi: Vec<u32> = (0..size as u32).collect();
    let mut label = semi.clone();
    let mut ancestor = vec![NONE; size];
    let mut idom = vec![0u32; size];
    let mut bucket = vec![NONE; size];
    let mut next_in = vec![NONE; size];
    let mut path: Vec<u32> = Vec::with_capacity(size);
    for w in (1..size).rev() {
        let before = flow.before.of(w as i32);
        work.steps(1 + before.len())?;
        for &v in before {
            let u = eval(v as u32, &mut ancestor, &mut label, &semi, &mut path, work)?;
            semi[w] = semi[w].min(semi[u as usize]);
        }
        let dominated = semi[w] as usize;
        next_in[w] = bucket[dominated];
        bucket[dominated] = w as u32;
        let parent = flow.parent[w];
        ancestor[w] = parent;
        let mut v = std::mem::replace(&mut bucket[parent as usize], NONE);
        while v != NONE {
            work.one()?;
            let u = eval(v, &mut ancestor, &mut label, &semi, &mut path, work)?;
            idom[v as usize] = if semi[u as usize] < semi[v as usize] {
                u
            } else {
                parent
            };
            v = next_in[v as usize];
        }
    }
    work.steps(size)?;
    for w in 1..size {
        if idom[w] != semi[w] {
            idom[w] = idom[idom[w] as usize];
        }
    }
    drop((semi, label, ancestor, bucket, next_in, path));
    held.shrink(idom.heap_bytes());
    Ok((idom, held))
}

fn eval(
    v: u32,
    ancestor: &mut [u32],
    label: &mut [u32],
    semi: &[u32],
    path: &mut Vec<u32>,
    work: &mut Work,
) -> Done<u32> {
    if ancestor[v as usize] == NONE {
        return Ok(v);
    }
    let mut at = v;
    while ancestor[ancestor[at as usize] as usize] != NONE {
        work.one()?;
        path.push(at);
        at = ancestor[at as usize];
    }
    while let Some(at) = path.pop() {
        let (at, up) = (at as usize, ancestor[at as usize] as usize);
        if semi[label[up] as usize] < semi[label[at] as usize] {
            label[at] = label[up];
        }
        ancestor[at] = ancestor[up];
    }
    Ok(label[v as usize])
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use super::{Chain, Relation};
    use crate::graph::records::Records;
    use crate::query::model::Model;
    use crate::query::relation::{Bounds, Reading};
    use crate::spec::Spec;
    use crate::testing::{ROUTES, Random};
    use crate::work::unmetered;

    fn listed(items: &[usize]) -> String {
        let items: Vec<String> = items.iter().map(usize::to_string).collect();
        items.join(",")
    }

    type State = (i32, i32);

    // The General Step Lengauer and Tarjan recount: what the roots reach avoiding a state.
    fn avoiding(relation: &Relation, roots: &[State], avoided: Option<State>) -> BTreeSet<State> {
        let mut seen = BTreeSet::new();
        let mut walk: Vec<State> = roots.to_vec();
        while let Some(state) = walk.pop() {
            if Some(state) != avoided && seen.insert(state) {
                walk.extend(
                    relation
                        .next(state.0, state.1)
                        .map(|(_, to, read)| (read, to)),
                );
            }
        }
        seen
    }

    fn expected(relation: &Relation, roots: &[State], target: i32) -> Option<Vec<State>> {
        let of_target = |&(_, state): &State| relation.nodes[state as usize] == target;
        let reached = avoiding(relation, roots, None);
        if !reached.iter().any(of_target) {
            return None;
        }
        let dominates = |by: State, of: &dyn Fn(&State) -> bool| {
            !avoiding(relation, roots, Some(by)).iter().any(of)
        };
        let dominators: Vec<State> = reached
            .iter()
            .copied()
            .filter(|state| !of_target(state) && dominates(*state, &of_target))
            .collect();
        let mut ranked: Vec<(usize, State)> = dominators
            .iter()
            .map(|&state| {
                let above = dominators
                    .iter()
                    .filter(|&&by| by != state && dominates(by, &|at| *at == state))
                    .count();
                (above, state)
            })
            .collect();
        ranked.sort_unstable_by_key(|&(above, _)| std::cmp::Reverse(above));
        let named = |(read, state): State| (read, relation.nodes[state as usize]);
        Some(ranked.into_iter().map(|(_, state)| named(state)).collect())
    }

    #[test]
    fn finds_what_every_path_passes() {
        let spec = Arc::new(Spec::compile(ROUTES).expect("spec"));
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        for _ in 0..300 {
            let stops = 2 + random.index(8);
            let next: Vec<String> = (0..stops)
                .map(|_| {
                    let mut next: Vec<usize> =
                        (0..random.index(4)).map(|_| random.index(stops)).collect();
                    next.sort_unstable();
                    next.dedup();
                    if next.is_empty() {
                        "{}".to_string()
                    } else {
                        format!(r#"{{"n":[{}]}}"#, listed(&next))
                    }
                })
                .collect();
            let routes: Vec<String> = (0..1 + random.index(3))
                .map(|_| {
                    let mut starts: Vec<usize> = (0..1 + random.index(2))
                        .map(|_| random.index(stops))
                        .collect();
                    starts.sort_unstable();
                    starts.dedup();
                    format!(r#"{{"s":[{}]}}"#, listed(&starts))
                })
                .collect();
            let document = format!(
                r#"{{"spec":"routes","version":1,"s":[{}],"r":[{}]}}"#,
                next.join(","),
                routes.join(",")
            );
            let records = Records::parse(&spec, document.as_bytes()).expect("records");
            let model = Model::testing(&spec, "route", records);
            let from = spec.walks[model.walk].from;
            let sources: Vec<i32> = (0..routes.len()).map(|at| (stops + at) as i32).collect();
            let targets: Vec<i32> = (0..stops as i32).filter(|_| random.index(3) != 0).collect();
            let mut work = unmetered();
            let (reading, _held) =
                Reading::read(&model, from, &sources, Bounds::default(), &mut work).expect("read");
            let relation =
                Relation::build(Arc::new(reading), &targets, &[], &mut work).expect("build");
            for by_source in [false, true] {
                let found = relation
                    .dominators(by_source, &mut unmetered())
                    .expect("dominators");
                let parts: Vec<(Option<i32>, Vec<State>)> = if by_source {
                    let roots = relation.roots.iter();
                    roots
                        .map(|(source, roots)| (Some(*source), roots.clone()))
                        .collect()
                } else {
                    vec![(
                        None,
                        relation
                            .roots
                            .iter()
                            .flat_map(|(_, roots)| roots.clone())
                            .collect(),
                    )]
                };
                let expected: Vec<_> = parts
                    .iter()
                    .flat_map(|(source, roots)| {
                        targets.iter().filter_map(|&target| {
                            expected(&relation, roots, target).map(|found| (*source, target, found))
                        })
                    })
                    .collect();
                let mut chains = Vec::new();
                let mut actual = Vec::new();
                for at in 0..found.items.len() {
                    let (&(source, target), listed, nearest) = found.item(at);
                    chains.extend_from_slice(listed);
                    let mut states = Vec::new();
                    let mut chain = nearest.first().copied();
                    while let Some(id) = chain {
                        let at: &Chain = &chains[id as usize];
                        states.push((at.read, at.node));
                        chain = at.next();
                    }
                    actual.push((source, target, states));
                }
                assert_eq!(actual, expected, "{document} by source {by_source}");
            }
        }
    }
}
