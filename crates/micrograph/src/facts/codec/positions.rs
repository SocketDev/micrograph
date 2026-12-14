use std::ops::Range;
use std::rc::Rc;

use crate::facts::cover::{Reach, Rows, children};
use crate::facts::model::{NodeId, Sort, Stored};
use crate::work::{Done, Ticket, Work};

/// What a positional column's positions index, given the tuple's earlier columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Universe {
    /// The dependencies the group in column `group` reaches.
    Reach { group: usize },
    /// The dependencies the groups of the member in columns 0 and 1 reach.
    Members,
    /// The packages of the dependencies the graph reaches.
    Packages,
}

/// The one column of a signature that may hold positions.
pub fn positional(columns: &[Sort]) -> Option<(usize, Universe)> {
    if let Some(group) = columns
        .windows(2)
        .position(|pair| matches!(pair, [Sort::Group, Sort::Dependency]))
    {
        return Some((group + 1, Universe::Reach { group }));
    }
    if matches!(columns, [Sort::Workspace, Sort::Word, Sort::Dependency, ..]) {
        return Some((2, Universe::Members));
    }
    matches!(columns.first(), Some(Sort::Word)).then_some((0, Universe::Packages))
}

type Member = (NodeId, u32);

/// A graph's universes, each found when asked for; the latest of each kind
/// is kept, charged to `ticket`. Terms are as `define` numbers them; `ranks`
/// holds a dependency's rank by its number in the file where they differ,
/// and a universe is sorted by those numbers.
pub struct Universes<R> {
    reach: Reach<R>,
    package: R,
    /// Where each dependency's `package` rows start, once asked for.
    packages_of: Vec<u32>,
    ranks: Vec<u32>,
    groups: Stored,
    unreached: Stored,
    reached: Option<(NodeId, Rc<[u32]>)>,
    members: Option<(Member, Rc<[u32]>)>,
    packages: Option<Rc<[u32]>>,
    ticket: Ticket,
}

impl<R: Rows> Universes<R> {
    pub fn new(reach: Reach<R>, package: R, ranks: Vec<u32>, ticket: Ticket) -> Universes<R> {
        Universes {
            reach,
            package,
            packages_of: Vec::new(),
            ranks,
            groups: Stored::default(),
            unreached: Stored::default(),
            reached: None,
            members: None,
            packages: None,
            ticket,
        }
    }

    pub fn into_parts(self) -> (Reach<R>, R) {
        (self.reach, self.package)
    }

    /// Starts a graph whose `group` and `unreached` relations are these.
    pub fn graph(&mut self, groups: Stored, unreached: Stored) {
        self.groups = groups;
        self.unreached = unreached;
        self.reached = None;
        self.members = None;
        self.packages = None;
        self.ticket.shrink(self.held());
    }

    /// The universe column `universe` indexes in a tuple whose earlier
    /// columns are `tuple`'s.
    pub fn of(&mut self, universe: Universe, tuple: &[u32], work: &mut Work) -> Done<Rc<[u32]>> {
        match universe {
            Universe::Reach { group } => {
                let group = tuple[group];
                if let Some((known, found)) = &self.reached
                    && *known == group
                {
                    return Ok(found.clone());
                }
                self.reached = None;
                let found = self.reached_from(&[group], &[], work)?;
                self.reached = Some((group, found.clone()));
                Ok(found)
            }
            Universe::Members => {
                let member = (tuple[0], tuple[1]);
                if let Some((known, found)) = &self.members
                    && *known == member
                {
                    return Ok(found.clone());
                }
                self.members = None;
                let rows = self.groups.rows_of(member.0);
                let rows = self.groups.find(1, rows, member.1);
                let groups: Vec<NodeId> = rows.map(|at| self.groups.at(2, at)).collect();
                let found = self.reached_from(&groups, &[], work)?;
                self.members = Some((member, found.clone()));
                Ok(found)
            }
            Universe::Packages => {
                if let Some(found) = &self.packages {
                    return Ok(found.clone());
                }
                let groups: Vec<NodeId> = (0..self.groups.len())
                    .map(|at| self.groups.at(2, at))
                    .collect();
                let unreached: Vec<NodeId> = (0..self.unreached.len())
                    .map(|at| self.unreached.at(1, at))
                    .collect();
                if self.packages_of.is_empty() {
                    let rows = self.package.len();
                    work.steps(rows)?;
                    let most = (0..rows)
                        .map(|row| self.package.at(0, row))
                        .max()
                        .map_or(0, |node| node + 1);
                    self.charge(size_of::<u32>() * (most as usize + 1))?;
                    let package = &self.package;
                    self.packages_of = children((0..rows).map(|row| package.at(0, row)), most);
                }
                let reached = self.reached_from(&groups, &unreached, work)?;
                let mut words: Vec<u32> = Vec::new();
                for &node in reached.iter() {
                    if let Some(&[start, end]) =
                        self.packages_of.get(node as usize..node as usize + 2)
                    {
                        let more = (end - start) as usize;
                        work.steps(more)?;
                        self.charge(size_of::<u32>() * (reached.len() + words.len() + more))?;
                        words.extend((start..end).map(|at| self.package.at(1, at as usize)));
                    }
                }
                words.sort_unstable();
                words.dedup();
                let found: Rc<[u32]> = words.into();
                self.packages = Some(found.clone());
                self.charge(0)?;
                Ok(found)
            }
        }
    }

    /// What `groups` reach, and `more` read with no replacements, sorted by
    /// rank. Groups that replace nothing share one walk; the rest walk alone.
    fn reached_from(
        &mut self,
        groups: &[NodeId],
        more: &[NodeId],
        work: &mut Work,
    ) -> Done<Rc<[u32]>> {
        let mut found: Vec<NodeId> = Vec::new();
        let mut starts: Vec<NodeId> = more.to_vec();
        let mut alone: Vec<NodeId> = Vec::new();
        for &group in groups {
            if self.reach.replaces(group) {
                alone.push(group);
            } else {
                starts.extend(self.reach.direct_of(group));
            }
        }
        alone.sort_unstable();
        alone.dedup();
        let held = self.held();
        let ticket = &mut self.ticket;
        let mut walk = |reach: &mut Reach<R>,
                        starts: &[NodeId],
                        replaced: Range<usize>,
                        found: &mut Vec<NodeId>| {
            let first = found.len();
            let step = |rows: usize, nodes: usize| {
                work.steps(rows)?;
                // `found` and the walk's stack each hold at most this many.
                let bytes = held + 2 * size_of::<u32>() * (nodes + rows);
                ticket.resize(bytes.max(ticket.bytes()))
            };
            let walked = reach.walk(starts, replaced, usize::MAX, found, step);
            reach.forget(&found[first..]);
            walked
        };
        for group in alone {
            let direct: Vec<NodeId> = self.reach.direct_of(group).collect();
            let replaced = self.reach.replaced_of(group);
            walk(&mut self.reach, &direct, replaced, &mut found)?;
        }
        walk(&mut self.reach, &starts, 0..0, &mut found)?;
        found.sort_unstable_by_key(|&node| rank(&self.ranks, node));
        found.dedup();
        self.charge(2 * size_of::<u32>() * found.len())?;
        let found: Rc<[u32]> = found.into();
        self.charge(size_of::<u32>() * found.len())?;
        Ok(found)
    }

    fn held(&self) -> usize {
        let kept = |found: Option<&Rc<[u32]>>| found.map_or(0, |found| found.len());
        let held = kept(self.reached.as_ref().map(|(_, found)| found))
            + kept(self.members.as_ref().map(|(_, found)| found))
            + kept(self.packages.as_ref())
            + self.packages_of.len();
        size_of::<u32>() * held
    }

    fn charge(&mut self, more: usize) -> Done<()> {
        self.ticket.resize(self.held() + more)
    }
}

fn rank(ranks: &[u32], node: NodeId) -> u32 {
    ranks.get(node as usize).copied().unwrap_or(node)
}
