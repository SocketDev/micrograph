use super::Relation;
use super::depth::{Search, grouped};
use crate::query::hits::Lists;
use crate::query::model::reverse_of;
use crate::query::subjects::charge_sort;
use crate::work::{Done, Ticket, Work};

/// Backward searches over a relation, one target set at a time, each in the states with a path
/// to its targets alone.
pub struct Introducing {
    reversed: Lists,
    // Per target, by its index among the relation's, the states at it.
    at_targets: Lists,
    // Per state, the starts it is the root state of.
    rooted: Lists,
    search: Search,
    epoch: u32,
    _held: Ticket,
}

impl Relation {
    /// `starts`, ascending, numbers the source and node of each root state on a path; one may
    /// have several numbers.
    pub fn introducing(&self, starts: &[((i32, i32), u32)], work: &mut Work) -> Done<Introducing> {
        let size = self.nodes.len();
        work.steps(size + self.edges.targets.len())?;
        let mut held = work.ticket();
        let reversed = reverse_of(size, &self.edges, &mut held, work)?;
        let mut scratch = work.ticket();
        let mut at = Vec::new();
        for (state, &node) in self.nodes.iter().enumerate() {
            if let Ok(target) = self.targets.binary_search(&node) {
                scratch.room(&mut at, 1)?;
                at.push((target, state as i32));
            }
        }
        let at_targets = grouped(
            (self.targets.len(), at.len()),
            || at.iter().copied(),
            &mut held,
            work,
        )?;
        let mut numbered = Vec::new();
        for (_, roots) in &self.roots {
            work.steps(roots.len())?;
            for &(source, root) in roots {
                if !self.on_path(root) {
                    continue;
                }
                let key = (source, self.nodes[root as usize]);
                let from = starts.partition_point(|&(start, _)| start < key);
                let to = starts.partition_point(|&(start, _)| start <= key);
                work.steps(to - from)?;
                scratch.room(&mut numbered, to - from)?;
                numbered.extend(
                    starts[from..to]
                        .iter()
                        .map(|&(_, at)| (root as usize, at as i32)),
                );
            }
        }
        let rooted = grouped(
            (size, numbered.len()),
            || numbered.iter().copied(),
            &mut held,
            work,
        )?;
        drop((at, numbered, scratch));
        let search = Search::new(size, starts.len(), work)?;
        Ok(Introducing {
            reversed,
            at_targets,
            rooted,
            search,
            epoch: 0,
            _held: held,
        })
    }
}

impl Introducing {
    /// The numbers of the starts with a path to `targets`, a subset of the relation's,
    /// ascending.
    pub fn starts_to(
        &mut self,
        relation: &Relation,
        targets: &[i32],
        held: &mut Ticket,
        work: &mut Work,
    ) -> Done<Vec<u32>> {
        self.epoch += 1;
        let epoch = self.epoch;
        let probe = (usize::BITS - relation.targets.len().leading_zeros()) as usize;
        work.steps(targets.len() * probe)?;
        for target in targets {
            let Ok(at) = relation.targets.binary_search(target) else {
                continue;
            };
            let states = self.at_targets.of(at as i32);
            work.steps(states.len())?;
            for &state in states {
                self.search.seed(state, epoch);
            }
        }
        let (reversed, rooted) = (&self.reversed, &self.rooted);
        let mut found = Vec::new();
        self.search.run(
            epoch,
            |state| reversed.of(state),
            |_| true,
            work,
            |reached, state, _, work| {
                let starts = rooted.of(state);
                work.steps(starts.len())?;
                for &start in starts {
                    if reached[start as usize] != epoch {
                        reached[start as usize] = epoch;
                        held.room(&mut found, 1)?;
                        found.push(start as u32);
                    }
                }
                Ok(())
            },
        )?;
        charge_sort(found.len(), work)?;
        found.sort_unstable();
        Ok(found)
    }
}
