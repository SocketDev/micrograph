use std::rc::Rc;

use crate::facts::cover::{Reach, Rows, children};
use crate::facts::model::{NodeId, Sort, Stored};
use crate::util::seeded::HashMap;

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

/// A graph's universes, each found when first asked for. Terms are as
/// `define` numbers them; `ranks` holds a dependency's rank by its number in
/// the file where they differ, and a universe is sorted by those numbers.
type Member = (NodeId, u32);

pub struct Universes<R> {
    reach: Reach<R>,
    package: R,
    /// Where each dependency's `package` rows start, once asked for.
    packages_of: Vec<u32>,
    ranks: Vec<u32>,
    groups: Stored,
    unreached: Stored,
    reached: HashMap<NodeId, Rc<[u32]>>,
    members: Option<(Member, Rc<[u32]>)>,
    packages: Option<Rc<[u32]>>,
}

impl<R: Rows> Universes<R> {
    pub fn new(reach: Reach<R>, package: R, ranks: Vec<u32>) -> Universes<R> {
        Universes {
            reach,
            package,
            packages_of: Vec::new(),
            ranks,
            groups: Stored::default(),
            unreached: Stored::default(),
            reached: HashMap::default(),
            members: None,
            packages: None,
        }
    }

    pub fn into_parts(self) -> (Reach<R>, R) {
        (self.reach, self.package)
    }

    /// Starts a graph whose `group` and `unreached` relations are these.
    pub fn graph(&mut self, groups: Stored, unreached: Stored) {
        self.groups = groups;
        self.unreached = unreached;
        self.reached.clear();
        self.members = None;
        self.packages = None;
    }

    /// The universe column `universe` indexes in a tuple whose earlier
    /// columns are `tuple`'s.
    pub fn of(&mut self, universe: Universe, tuple: &[u32]) -> Rc<[u32]> {
        match universe {
            Universe::Reach { group } => {
                if let Some(found) = self.reached.get(&tuple[group]) {
                    return found.clone();
                }
                let found: Rc<[u32]> = self.reached_from(&[tuple[group]], &[]).into();
                self.reached.insert(tuple[group], found.clone());
                found
            }
            Universe::Members => {
                let member = (tuple[0], tuple[1]);
                if let Some((known, found)) = &self.members
                    && *known == member
                {
                    return found.clone();
                }
                let rows = self.groups.rows_of(member.0);
                let rows = self.groups.find(1, rows, member.1);
                let groups: Vec<NodeId> = rows.map(|at| self.groups.at(2, at)).collect();
                let found: Rc<[u32]> = self.reached_from(&groups, &[]).into();
                self.members = Some((member, found.clone()));
                found
            }
            Universe::Packages => {
                if let Some(found) = &self.packages {
                    return found.clone();
                }
                let groups: Vec<NodeId> = (0..self.groups.len())
                    .map(|at| self.groups.at(2, at))
                    .collect();
                let unreached: Vec<NodeId> = (0..self.unreached.len())
                    .map(|at| self.unreached.at(1, at))
                    .collect();
                if self.packages_of.is_empty() {
                    let package = &self.package;
                    let firsts = (0..package.len()).map(|row| package.at(0, row));
                    let most = firsts.clone().max().map_or(0, |node| node + 1);
                    self.packages_of = children(firsts, most);
                }
                let mut words: Vec<u32> = Vec::new();
                for node in self.reached_from(&groups, &unreached) {
                    if let Some(&[start, end]) =
                        self.packages_of.get(node as usize..node as usize + 2)
                    {
                        words.extend((start..end).map(|at| self.package.at(1, at as usize)));
                    }
                }
                words.sort_unstable();
                words.dedup();
                let found: Rc<[u32]> = words.into();
                self.packages = Some(found.clone());
                found
            }
        }
    }

    /// What `groups` reach, and `more` read with no replacements, sorted by
    /// rank. Groups that replace nothing share one walk; the rest walk alone.
    fn reached_from(&mut self, groups: &[NodeId], more: &[NodeId]) -> Vec<NodeId> {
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
        for group in alone {
            let first = found.len();
            let direct: Vec<NodeId> = self.reach.direct_of(group).collect();
            let replaced = self.reach.replaced_of(group);
            self.reach.walk(&direct, replaced, usize::MAX, &mut found);
            self.reach.forget(&found[first..]);
        }
        let first = found.len();
        self.reach.walk(&starts, 0..0, usize::MAX, &mut found);
        self.reach.forget(&found[first..]);
        found.sort_unstable_by_key(|&node| rank(&self.ranks, node));
        found.dedup();
        found
    }
}

fn rank(ranks: &[u32], node: NodeId) -> u32 {
    ranks.get(node as usize).copied().unwrap_or(node)
}
