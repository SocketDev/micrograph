use rustc_hash::FxHashMap as FxMap;

use super::Relation;
use crate::query::hits::Lists;
use crate::query::model::reverse_of;
use crate::query::subjects::charge_sort;
use crate::util::bytes::{HeapBytes, table_bytes_for};
use crate::work::{Done, Ticket, Work};

/// One item of `depth` (query language §4.4): the fewest states of a path to `target` from
/// `source`, or from any source without one.
pub struct Depth {
    pub source: Option<i32>,
    pub target: i32,
    pub depth: u32,
}

impl HeapBytes for Depth {
    fn heap_bytes(&self) -> usize {
        0
    }
}

const INT: usize = size_of::<u32>();
const NONE: u32 = u32::MAX;

// Epochs mark what each search reached, so no search clears what the last left.
pub(super) struct Search {
    seen: Vec<u32>,
    depth: Vec<u32>,
    queue: Vec<i32>,
    found: Vec<u32>,
    _held: Ticket,
}

impl Search {
    pub(super) fn new(states: usize, others: usize, work: &mut Work) -> Done<Search> {
        let held = work.take((3 * states + others) * INT)?;
        Ok(Search {
            seen: vec![0; states],
            depth: vec![0; states],
            queue: Vec::with_capacity(states),
            found: vec![0; others],
            _held: held,
        })
    }

    pub(super) fn seed(&mut self, state: i32, epoch: u32) {
        let at = state as usize;
        if self.seen[at] != epoch {
            self.seen[at] = epoch;
            self.depth[at] = 1;
            self.queue.push(state);
        }
    }

    // Breadth first, so `take` sees each state at its least distance.
    pub(super) fn run<'a>(
        &mut self,
        epoch: u32,
        next: impl Fn(i32) -> &'a [i32],
        keep: impl Fn(i32) -> bool,
        work: &mut Work,
        mut take: impl FnMut(&mut Vec<u32>, i32, u32, &mut Work) -> Done<()>,
    ) -> Done<()> {
        let mut head = 0;
        while let Some(&state) = self.queue.get(head) {
            head += 1;
            work.one()?;
            let depth = self.depth[state as usize];
            take(&mut self.found, state, depth, work)?;
            let after = next(state);
            work.steps(after.len())?;
            for &to in after {
                let at = to as usize;
                if keep(to) && self.seen[at] != epoch {
                    self.seen[at] = epoch;
                    self.depth[at] = depth + 1;
                    self.queue.push(to);
                }
            }
        }
        self.queue.clear();
        Ok(())
    }
}

impl Relation {
    /// §4.4's `depth`: per source with `by_source`, else for all sources as one, the fewest
    /// states of a path to each target, by source and target.
    pub fn depths(&self, by_source: bool, work: &mut Work) -> Done<Vec<Depth>> {
        self.depths_from(by_source, |partitions, targets| partitions > targets, work)
    }

    fn depths_from(
        &self,
        by_source: bool,
        backward: impl FnOnce(usize, usize) -> bool,
        work: &mut Work,
    ) -> Done<Vec<Depth>> {
        let size = self.nodes.len();
        let mut scratch = work.ticket();
        work.steps(self.targets.len() + size)?;
        scratch.add(table_bytes_for::<(i32, u32)>(self.targets.len()) + size * INT)?;
        let index: FxMap<i32, u32> = self
            .targets
            .iter()
            .enumerate()
            .map(|(at, &target)| (target, at as u32))
            .collect();
        let target_of: Vec<u32> = (0..size as i32)
            .map(|state| {
                let node = &self.nodes[state as usize];
                let target = self.on_path(state).then(|| index.get(node)).flatten();
                target.copied().unwrap_or(NONE)
            })
            .collect();
        drop(index);
        scratch.release(table_bytes_for::<(i32, u32)>(self.targets.len()));
        let partitions = self.depth_partitions(by_source, &mut scratch, work)?;
        let live_partitions = partitions.iter().filter(|roots| !roots.is_empty()).count();
        work.steps(3 * size)?;
        let ending = target_of.iter().filter(|&&target| target != NONE).count();
        let ends = grouped(
            (self.targets.len(), ending),
            || {
                (target_of.iter().enumerate())
                    .filter(|&(_, &target)| target != NONE)
                    .map(|(state, &target)| (target as usize, state as i32))
            },
            &mut scratch,
            work,
        )?;
        work.steps(self.targets.len())?;
        let live_targets = (0..self.targets.len() as i32)
            .filter(|&target| !ends.of(target).is_empty())
            .count();
        let mut found = Vec::new();
        if live_partitions == 0 || live_targets == 0 {
            return Ok(found);
        }
        let source = |partition: u32| by_source.then(|| self.roots[partition as usize].0);
        let mut held = work.ticket();
        if backward(live_partitions, live_targets) {
            self.depths_backward(
                &partitions,
                &ends,
                work,
                |partition, target, depth, work| {
                    work.one()?;
                    held.room(&mut found, 1)?;
                    found.push(Depth {
                        source: source(partition),
                        target: self.targets[target as usize],
                        depth,
                    });
                    Ok(())
                },
            )?;
            charge_sort(found.len(), work)?;
            found.sort_unstable_by_key(|item| (item.source, item.target));
        } else {
            let on_path = |state: i32| self.on_path(state);
            let mut search = Search::new(size, self.targets.len(), work)?;
            for (partition, roots) in partitions.iter().enumerate() {
                let (epoch, first) = (partition as u32 + 1, found.len());
                work.steps(roots.len())?;
                for &root in roots {
                    search.seed(root, epoch);
                }
                search.run(
                    epoch,
                    |state| self.edges.of(state),
                    on_path,
                    work,
                    |reached, state, depth, _| {
                        let target = target_of[state as usize];
                        if target != NONE && reached[target as usize] != epoch {
                            reached[target as usize] = epoch;
                            held.room(&mut found, 1)?;
                            found.push(Depth {
                                source: source(partition as u32),
                                target: self.targets[target as usize],
                                depth,
                            });
                        }
                        Ok(())
                    },
                )?;
                let own = &mut found[first..];
                charge_sort(own.len(), work)?;
                own.sort_unstable_by_key(|item| item.target);
            }
        }
        Ok(found)
    }

    fn depth_partitions(
        &self,
        by_source: bool,
        held: &mut Ticket,
        work: &mut Work,
    ) -> Done<Vec<Vec<i32>>> {
        let total: usize = self.roots.iter().map(|(_, roots)| roots.len()).sum();
        work.steps(total + self.roots.len())?;
        let parts = if by_source { self.roots.len() } else { 1 };
        held.add(parts * size_of::<Vec<i32>>() + total * INT)?;
        let mut partitions: Vec<Vec<i32>> = if by_source {
            (self.roots.iter())
                .map(|(_, roots)| Vec::with_capacity(roots.len()))
                .collect()
        } else {
            vec![Vec::with_capacity(total)]
        };
        for (at, (_, roots)) in self.roots.iter().enumerate() {
            let into = &mut partitions[if by_source { at } else { 0 }];
            into.extend(
                roots
                    .iter()
                    .map(|&(_, root)| root)
                    .filter(|&root| self.on_path(root)),
            );
        }
        for roots in &mut partitions {
            charge_sort(roots.len(), work)?;
            roots.sort_unstable();
            roots.dedup();
        }
        Ok(partitions)
    }

    fn depths_backward(
        &self,
        partitions: &[Vec<i32>],
        ends: &Lists,
        work: &mut Work,
        mut give: impl FnMut(u32, u32, u32, &mut Work) -> Done<()>,
    ) -> Done<()> {
        let size = self.nodes.len();
        let mut scratch = work.ticket();
        work.steps(size + self.edges.targets.len() + partitions.len())?;
        let entering = reverse_of(size, &self.edges, &mut scratch, work)?;
        let rooted = grouped(
            (size, partitions.iter().map(Vec::len).sum()),
            || {
                (partitions.iter().enumerate()).flat_map(|(partition, roots)| {
                    roots
                        .iter()
                        .map(move |&root| (root as usize, partition as i32))
                })
            },
            &mut scratch,
            work,
        )?;
        let mut search = Search::new(size, partitions.len(), work)?;
        for target in 0..ends.count() {
            let own = ends.of(target as i32);
            if own.is_empty() {
                continue;
            }
            let epoch = target as u32 + 1;
            work.steps(own.len())?;
            for &state in own {
                search.seed(state, epoch);
            }
            search.run(
                epoch,
                |state| entering.of(state),
                |_| true,
                work,
                |reached, state, depth, work| {
                    let starting = rooted.of(state);
                    work.steps(starting.len())?;
                    for &partition in starting {
                        if reached[partition as usize] != epoch {
                            reached[partition as usize] = epoch;
                            give(partition as u32, target as u32, depth, work)?;
                        }
                    }
                    Ok(())
                },
            )?;
        }
        Ok(())
    }
}

pub(super) fn grouped<I: Iterator<Item = (usize, i32)>>(
    (keys, total): (usize, usize),
    pairs: impl Fn() -> I,
    held: &mut Ticket,
    work: &mut Work,
) -> Done<Lists> {
    work.steps(2 * total + keys)?;
    held.add((2 * (keys + 1) + total) * INT)?;
    let mut start = vec![0i32; keys + 1];
    for (key, _) in pairs() {
        start[key + 1] += 1;
    }
    if start.iter().map(|&count| count as usize).sum::<usize>() != total {
        return crate::work::error("Grouped pairs differ from their count");
    }
    for at in 0..keys {
        start[at + 1] += start[at];
    }
    let mut fill = start.clone();
    let mut targets = vec![0i32; total];
    for (key, value) in pairs() {
        targets[fill[key] as usize] = value;
        fill[key] += 1;
    }
    held.release((keys + 1) * INT);
    Ok(Lists { start, targets })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::Relation;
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

    #[test]
    fn searches_forward_and_backward_alike() {
        let spec = Arc::new(Spec::compile(ROUTES).expect("spec"));
        let mut random = Random(0x2545_f491_4f6c_dd1d);
        for _ in 0..300 {
            let stops = 2 + random.index(6);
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
                let found = |backward: bool| {
                    let depths = relation
                        .depths_from(by_source, |_, _| backward, &mut unmetered())
                        .expect("depths");
                    let depths: Vec<_> = depths
                        .iter()
                        .map(|item| (item.source, item.target, item.depth))
                        .collect();
                    depths
                };
                assert_eq!(found(false), found(true), "{document}");
            }
        }
    }
}
