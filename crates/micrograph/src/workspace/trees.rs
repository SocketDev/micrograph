use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::NodeId;
use crate::lockfile::encoding::Graph;
use crate::work::{Done, Work};
use crate::workspace::read::{Contexts, Defined, Labels};

/// A member's readings: one position per dependency and set of
/// replacements it is read under, so groups with the same replacements
/// share them. Each position is read once, so cycles end.
pub(crate) struct MemberTrees<'a, 'd> {
    defined: &'a Defined<'d>,
    labels: &'a Labels,
    // Edges to these are left out (a cut).
    without: Option<&'a FxHashSet<NodeId>>,
    pub dependencies: Vec<NodeId>,
    pub position_contexts: Vec<u32>,
    children: Vec<Vec<u32>>,
    positions: FxHashMap<(usize, NodeId), u32>,
    pending: Vec<u32>,
}

impl<'a, 'd> MemberTrees<'a, 'd> {
    pub fn new(
        defined: &'a Defined<'d>,
        labels: &'a Labels,
        without: Option<&'a FxHashSet<NodeId>>,
    ) -> Self {
        MemberTrees {
            defined,
            labels,
            without,
            dependencies: Vec::new(),
            position_contexts: Vec::new(),
            children: Vec::new(),
            positions: FxHashMap::default(),
            pending: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.dependencies.len()
    }

    pub fn kept(&self, dependency: NodeId) -> bool {
        self.without
            .is_none_or(|without| !without.contains(&dependency))
    }

    pub fn at(&self, context: usize, dependency: NodeId) -> Option<u32> {
        self.positions.get(&(context, dependency)).copied()
    }

    pub fn position(&mut self, context: usize, dependency: NodeId) -> u32 {
        if let Some(&position) = self.positions.get(&(context, dependency)) {
            return position;
        }
        let position = self.dependencies.len() as u32;
        self.dependencies.push(dependency);
        self.position_contexts.push(context as u32);
        self.children.push(Vec::new());
        self.positions.insert((context, dependency), position);
        self.pending.push(position);
        position
    }

    pub fn read(&mut self, contexts: &Contexts, work: &mut Work) -> Done<()> {
        while let Some(position) = self.pending.pop() {
            let dependency = self.dependencies[position as usize];
            let context = self.position_contexts[position as usize] as usize;
            let stated = self.defined.children(dependency);
            work.steps(stated.len() + 1)?;
            for child in stated {
                for &read in contexts.read(context, child) {
                    if self.kept(read) {
                        let at = self.position(context, read);
                        self.children[position as usize].push(at);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn graph(&mut self, contexts: &Contexts, work: &mut Work) -> Done<Graph> {
        self.read(contexts, work)?;
        let contents = self
            .dependencies
            .iter()
            .map(|&dependency| self.labels.content(dependency))
            .collect();
        Ok(Graph::new(contents, &self.children))
    }
}

impl MemberTrees<'_, '_> {
    pub fn positions(self) -> FxHashMap<(usize, NodeId), u32> {
        self.positions
    }
}

/// The dependencies `groups`' trees and `unreached` reach, each reading once.
pub(crate) fn listed(
    defined: &Defined<'_>,
    contexts: &mut Contexts,
    groups: &[NodeId],
    unreached: &[NodeId],
    work: &mut Work,
) -> Done<FxHashSet<NodeId>> {
    let mut pending: Vec<(usize, NodeId)> = unreached
        .iter()
        .map(|&dependency| (0, dependency))
        .collect();
    for &group in groups {
        let context = contexts.of(defined, group);
        pending.extend(
            defined
                .direct(group)
                .iter()
                .map(|&dependency| (context, dependency)),
        );
    }
    let mut seen: FxHashSet<(usize, NodeId)> = FxHashSet::default();
    let mut listed = FxHashSet::default();
    while let Some((context, dependency)) = pending.pop() {
        if !seen.insert((context, dependency)) {
            continue;
        }
        listed.insert(dependency);
        let stated = defined.children(dependency);
        work.steps(stated.len() + 1)?;
        for child in stated {
            pending.extend(
                contexts
                    .read(context, child)
                    .iter()
                    .map(|&read| (context, read)),
            );
        }
    }
    Ok(listed)
}
