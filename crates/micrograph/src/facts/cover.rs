use std::convert::Infallible;
use std::ops::Range;

use crate::facts::model::{NodeId, Part, Sort, Stored, Table, Tuples, WordId};
use crate::facts::predicates::{DEPENDS_ON, DIRECT, REPLACED};
use crate::util::bytes::HeapBytes;
use crate::util::seeded::HashMap;
use crate::work::{Done, error};

/// The dependencies a group reaches: its direct ones, then what they
/// depend on, each replaced as the group replaces it.
pub(crate) struct Reach<R> {
    direct: R,
    replaced: R,
    depends_on: R,
    /// Where each dependency's `dependsOn` rows start, when indexed.
    children: Vec<u32>,
    seen: Vec<bool>,
}

impl<'d> Reach<Tuples<'d>> {
    pub fn new(define: &'d [Table], dependencies: u32) -> Reach<Tuples<'d>> {
        Reach::of(
            define[DIRECT as usize].all(),
            define[REPLACED as usize].all(),
            define[DEPENDS_ON as usize].all(),
            dependencies,
        )
    }

    /// For many groups: indexes `dependsOn` once.
    pub fn indexed(define: &'d [Table], dependencies: u32) -> Reach<Tuples<'d>> {
        let reach = Reach::new(define, dependencies);
        if reach.depends_on.width() == 0 {
            return reach;
        }
        let children = children(reach.depends_on.column(0).iter(), dependencies);
        reach.with_children(children)
    }
}

/// Where each dependency's `dependsOn` rows start, from the parents of rows sorted.
pub(crate) fn children(parents: impl Iterator<Item = u32>, dependencies: u32) -> Vec<u32> {
    let mut children = vec![0; dependencies as usize + 1];
    for parent in parents {
        children[parent as usize + 1] += 1;
    }
    for at in 1..children.len() {
        children[at] += children[at - 1];
    }
    children
}

impl<R: Rows> Reach<R> {
    pub fn of(direct: R, replaced: R, depends_on: R, dependencies: u32) -> Reach<R> {
        Reach {
            direct,
            replaced,
            depends_on,
            children: Vec::new(),
            seen: vec![false; dependencies as usize],
        }
    }

    pub fn with_children(mut self, children: Vec<u32>) -> Reach<R> {
        self.children = children;
        self
    }

    pub fn into_parts(self) -> (R, R, R) {
        (self.direct, self.replaced, self.depends_on)
    }

    pub fn direct_of(&self, group: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.direct
            .rows_of(group)
            .map(move |at| self.direct.at(1, at))
    }

    pub fn replaces(&self, group: NodeId) -> bool {
        !self.replaced_of(group).is_empty()
    }

    pub fn replaced_of(&self, group: NodeId) -> Range<usize> {
        self.replaced.rows_of(group)
    }

    /// Sorted; none if it holds more than `most`.
    pub fn within(&mut self, group: NodeId, most: usize) -> Option<Vec<NodeId>> {
        let starts: Vec<NodeId> = self.direct_of(group).collect();
        let mut found = Vec::new();
        let replaced = self.replaced.rows_of(group);
        let Ok(within) = self.walk(&starts, replaced, most, &mut found, |_, _| {
            Ok::<(), Infallible>(())
        });
        self.forget(&found);
        if !within {
            return None;
        }
        found.sort_unstable();
        Some(found)
    }

    /// Adds to `found` what `starts` reach, read with the replacements in
    /// rows `replaced`, past what is already seen; false once past `most`.
    /// `step` is told the rows each node it leaves from costs, and how many
    /// nodes `found` holds, before it adds what those rows reach.
    pub fn walk<E>(
        &mut self,
        starts: &[NodeId],
        replaced: Range<usize>,
        most: usize,
        found: &mut Vec<NodeId>,
        mut step: impl FnMut(usize, usize) -> Result<(), E>,
    ) -> Result<bool, E> {
        let first = found.len();
        let mut stack = Vec::new();
        let mut push = |node: NodeId, found: &mut Vec<NodeId>, stack: &mut Vec<NodeId>| {
            let mut reach = |node: NodeId| {
                if node as usize >= self.seen.len() {
                    self.seen.resize(node as usize + 1, false);
                }
                if !self.seen[node as usize] {
                    self.seen[node as usize] = true;
                    found.push(node);
                    stack.push(node);
                }
            };
            let to = self.replaced.find(1, replaced.clone(), node);
            if to.is_empty() {
                reach(node);
            } else {
                to.for_each(|at| reach(self.replaced.at(2, at)));
            }
        };
        for &node in starts {
            push(node, found, &mut stack);
        }
        while let Some(node) = stack.pop() {
            if found.len() - first > most {
                return Ok(false);
            }
            let children = match self.children.get(node as usize..node as usize + 2) {
                Some(&[start, end]) => start as usize..end as usize,
                _ => self.depends_on.rows_of(node),
            };
            step(1 + children.len(), found.len())?;
            for at in children {
                push(self.depends_on.at(1, at), found, &mut stack);
            }
        }
        Ok(found.len() - first <= most)
    }

    pub fn forget(&mut self, found: &[NodeId]) {
        for &node in found {
            self.seen[node as usize] = false;
        }
    }

    fn heap_bytes(&self) -> usize {
        self.children.heap_bytes() + self.seen.heap_bytes()
    }
}

/// Tuples sorted.
pub(crate) trait Rows {
    fn len(&self) -> usize;
    fn at(&self, column: usize, row: usize) -> u32;

    /// The rows within `rows` whose `column` is `value`, `rows` sorted by `column`.
    fn find(&self, column: usize, rows: Range<usize>, value: u32) -> Range<usize> {
        let point = |before: &dyn Fn(u32) -> bool| {
            let (mut low, mut high) = (rows.start, rows.end);
            while low < high {
                let middle = low + (high - low) / 2;
                if before(self.at(column, middle)) {
                    low = middle + 1;
                } else {
                    high = middle;
                }
            }
            low
        };
        point(&|x| x < value)..point(&|x| x <= value)
    }

    fn rows_of(&self, first: u32) -> Range<usize> {
        self.find(0, 0..self.len(), first)
    }
}

impl Rows for Stored {
    fn len(&self) -> usize {
        if self.columns.is_empty() { 0 } else { self.len }
    }

    fn at(&self, column: usize, row: usize) -> u32 {
        self.columns[column][row]
    }
}

/// Rows of `width` numbers, one after another, sorted.
pub(crate) struct Flat {
    pub rows: Vec<u32>,
    pub width: usize,
}

impl Rows for Flat {
    fn len(&self) -> usize {
        self.rows.len() / self.width
    }

    fn at(&self, column: usize, row: usize) -> u32 {
        self.rows[row * self.width + column]
    }
}

/// What a covered fact's omitted column ranges over, given the columns it keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Universe {
    /// Every dependency the group in column `group` reaches.
    Reach { group: usize },
    /// Every member key of the workspace in column 0 with a group reaching
    /// the dependency in column 2.
    Members,
}

/// The column a relation's covered facts omit, and what it ranges over.
pub(crate) fn omitted(columns: &[Sort]) -> Option<(usize, Universe)> {
    if let Some(group) = columns
        .windows(2)
        .position(|pair| matches!(pair, [Sort::Group, Sort::Dependency]))
    {
        return Some((group + 1, Universe::Reach { group }));
    }
    matches!(columns, [Sort::Workspace, Sort::Word, Sort::Dependency, ..])
        .then_some((1, Universe::Members))
}

/// A group's reach, or the bound it was found to exceed.
enum Reached {
    All(Box<[NodeId]>),
    Over(usize),
}

/// What covered facts stand for: reach by define, members by a graph's
/// `group` facts. Covering seeks reach only in proportion to the facts it
/// would cover, so its work stays bounded by the facts stated.
pub(crate) struct Contexts<'d> {
    reach: Reach<Tuples<'d>>,
    reached: Option<(NodeId, Reached)>,
    /// The workspace whose members are known, and the bound they were sought within.
    workspace: Option<(u32, usize)>,
    /// The workspace's members by key, each with the dependencies its groups
    /// reach; none if they reach more than the bound.
    members: Option<Vec<(WordId, Vec<NodeId>)>>,
    total: usize,
    /// By dependency, how many of the workspace's members reach it.
    reaching: Vec<u32>,
    /// The bytes of the reach `reached` keeps, and of `members`' lists.
    kept: usize,
    listed: usize,
}

impl<'d> Contexts<'d> {
    /// For expanding covers.
    pub fn new(define: &'d [Table], dependencies: u32) -> Contexts<'d> {
        Contexts::with(Reach::new(define, dependencies), dependencies)
    }

    /// For covering every graph of a document.
    pub fn indexed(define: &'d [Table], dependencies: u32) -> Contexts<'d> {
        Contexts::with(Reach::indexed(define, dependencies), dependencies)
    }

    fn with(reach: Reach<Tuples<'d>>, dependencies: u32) -> Contexts<'d> {
        Contexts {
            reach,
            reached: None,
            workspace: None,
            members: None,
            total: 0,
            reaching: vec![0; dependencies as usize],
            kept: 0,
            listed: 0,
        }
    }

    /// The most bytes `new` or `indexed` takes for a document of `dependencies`.
    pub fn bytes_of(dependencies: u32, indexed: bool) -> usize {
        let dependencies = dependencies as usize;
        let children = match indexed {
            true => (dependencies + 1) * size_of::<u32>(),
            false => 0,
        };
        children + dependencies * (size_of::<bool>() + size_of::<u32>())
    }

    pub fn heap_bytes(&self) -> usize {
        self.reach.heap_bytes() + self.kept + self.listed + self.reaching.heap_bytes()
    }

    pub fn next_graph(&mut self) {
        for (_, reached) in self.members.take().into_iter().flatten() {
            for dependency in reached {
                self.reaching[dependency as usize] = 0;
            }
        }
        self.listed = 0;
        self.workspace = None;
        self.total = 0;
    }

    /// Sorted; none if it holds more than `most`.
    fn reach(&mut self, group: NodeId, most: usize) -> Option<&[NodeId]> {
        let known = match &self.reached {
            Some((known, Reached::All(_))) => *known == group,
            Some((known, Reached::Over(over))) => *known == group && *over >= most,
            None => false,
        };
        if !known {
            let found = match self.reach.within(group, most) {
                Some(found) => Reached::All(found.into_boxed_slice()),
                None => Reached::Over(most),
            };
            self.kept = match &found {
                Reached::All(found) => found.len() * size_of::<NodeId>(),
                Reached::Over(_) => 0,
            };
            self.reached = Some((group, found));
        }
        match &self.reached {
            Some((_, Reached::All(found))) if found.len() <= most => Some(found),
            _ => None,
        }
    }

    /// Members from `groups`, a graph's `group` relation, if their reach
    /// together holds at most `most`.
    fn workspace(&mut self, groups: Option<&dyn Rows>, workspace: u32, most: usize) -> bool {
        match self.workspace {
            Some((known, bound))
                if known == workspace && (self.members.is_some() || bound >= most) =>
            {
                return self.members.is_some() && self.total <= most;
            }
            _ => self.next_graph(),
        }
        self.workspace = Some((workspace, most));
        let Some(groups) = groups else {
            self.members = Some(Vec::new());
            return true;
        };
        let rows = groups.rows_of(workspace);
        let mut members = Vec::new();
        let mut total = 0usize;
        let mut at = rows.start;
        while at < rows.end {
            let key = groups.at(1, at);
            let mut reached = Vec::new();
            while at < rows.end && groups.at(1, at) == key {
                match self.reach(groups.at(2, at), most - total) {
                    Some(found) => reached.extend_from_slice(found),
                    None => return false,
                }
                if reached.len() > most - total {
                    reached.sort_unstable();
                    reached.dedup();
                    if reached.len() > most - total {
                        return false;
                    }
                }
                at += 1;
            }
            reached.sort_unstable();
            reached.dedup();
            total += reached.len();
            if total > most {
                return false;
            }
            members.push((key, reached));
        }
        for (_, reached) in &members {
            for &dependency in reached {
                self.reaching[dependency as usize] += 1;
            }
        }
        self.listed = members.heap_bytes();
        self.members = Some(members);
        self.total = total;
        true
    }

    /// Calls `context` with each value the omitted column takes for
    /// covered tuple `full`, given with the omitted column at any value.
    pub fn each(
        &mut self,
        universe: Universe,
        groups: Option<&dyn Rows>,
        full: &[u32],
        mut context: impl FnMut(u32),
    ) {
        match universe {
            Universe::Reach { group } => self
                .reach(full[group], usize::MAX)
                .into_iter()
                .flatten()
                .for_each(|&d| context(d)),
            Universe::Members => {
                self.workspace(groups, full[0], usize::MAX);
                for (key, reached) in self.members.iter().flatten() {
                    if reached.binary_search(&full[2]).is_ok() {
                        context(*key);
                    }
                }
            }
        }
    }
}

/// How far beyond a workspace's facts its members' reach is sought.
const MEMBERS_BOUND: usize = 4;

/// `stored` split into the facts kept as they are and those a cover
/// stands for, with `given`, covered rows as stated, and how many facts
/// both hold; refused if a pool could not count them.
pub(crate) fn cover(
    mut stored: Stored,
    given: Option<Stored>,
    omitted: usize,
    universe: Universe,
    contexts: &mut Contexts,
    groups: Option<&dyn Rows>,
) -> Done<Part> {
    let given = given.unwrap_or_default();
    let width = stored.columns.len().max(given.columns.len() + 1);
    let after = omitted + 1..width;
    let mut keep = vec![true; stored.len];
    let mut covered: Vec<u32> = Vec::new();
    let mut keys: HashMap<Box<[u32]>, u64> = HashMap::default();
    let mut tally: HashMap<u64, (u32, u32, usize)> = HashMap::default();
    let mut stands: HashMap<u64, ()> = HashMap::default();
    let mut row_keys: Vec<Option<u64>> = Vec::new();
    let mut given_rows: Vec<(usize, u32)> = Vec::new();
    let mut extra: Vec<u32> = Vec::new();
    let mut reached: Vec<NodeId> = Vec::new();
    let mut scratch: Vec<u32> = Vec::with_capacity(width);
    let mut key_of = |values: &mut dyn Iterator<Item = u32>| -> u64 {
        scratch.clear();
        scratch.extend(values);
        match scratch.len() {
            0 => 0,
            1 => u64::from(scratch[0]),
            2 => u64::from(scratch[0]) << 32 | u64::from(scratch[1]),
            _ => {
                let fresh = keys.len() as u64;
                match keys.get(scratch.as_slice()) {
                    Some(&id) => id,
                    None => *keys.entry(scratch.as_slice().into()).or_insert(fresh),
                }
            }
        }
    };
    fn prefix(table: &Stored, row: usize, omitted: usize) -> impl Iterator<Item = u32> + '_ {
        (0..omitted).map(move |column| table.columns[column][row])
    }
    let mut count = 0;
    let (mut start, mut given_start) = (0, 0);
    while start < stored.len || given_start < given.len {
        let order = match (start < stored.len, given_start < given.len) {
            (true, true) => {
                prefix(&stored, start, omitted).cmp(prefix(&given, given_start, omitted))
            }
            (true, false) => std::cmp::Ordering::Less,
            _ => std::cmp::Ordering::Greater,
        };
        let mut end = start;
        if order.is_le() {
            end += 1;
            while end < stored.len
                && prefix(&stored, end, omitted).eq(prefix(&stored, start, omitted))
            {
                end += 1;
            }
        }
        let mut given_end = given_start;
        if order.is_ge() {
            given_end += 1;
            while given_end < given.len
                && prefix(&given, given_end, omitted).eq(prefix(&given, given_start, omitted))
            {
                given_end += 1;
            }
        }
        let first = |column: usize| {
            if end > start {
                stored.columns[column][start]
            } else {
                given.columns[column][given_start]
            }
        };
        let stating = given_end > given_start;
        let within = match universe {
            Universe::Reach { group } => {
                reached.clear();
                let most = if stating { usize::MAX } else { end - start };
                if let Some(found) = contexts.reach(first(group), most) {
                    reached.extend_from_slice(found);
                }
                !reached.is_empty()
            }
            Universe::Members => {
                let most = if stating {
                    usize::MAX
                } else {
                    MEMBERS_BOUND * (end - start)
                };
                contexts.workspace(groups, first(0), most)
            }
        };
        if !within {
            (start, given_start) = (end, given_end);
            continue;
        }
        stands.clear();
        given_rows.clear();
        for row in given_start..given_end {
            let size = match universe {
                Universe::Reach { .. } => reached.len() as u32,
                Universe::Members => contexts.reaching[given.columns[1][row] as usize],
            };
            if size == 0 {
                continue;
            }
            stands.insert(
                key_of(&mut (omitted..width - 1).map(|column| given.columns[column][row])),
                (),
            );
            given_rows.push((row, size));
        }
        let members = contexts.members.as_deref().unwrap_or_default();
        let member_reaches = |key: WordId, dependency: NodeId| {
            members
                .binary_search_by_key(&key, |(found, _)| *found)
                .is_ok_and(|at| members[at].1.binary_search(&dependency).is_ok())
        };
        if stating && universe == Universe::Members {
            let standing = (start..end)
                .filter(|&row| {
                    member_reaches(stored.columns[1][row], stored.columns[2][row])
                        && stands.contains_key(&key_of(
                            &mut after.clone().map(|column| stored.columns[column][row]),
                        ))
                })
                .count();
            let given_facts: usize = given_rows.iter().map(|&(_, size)| size as usize).sum();
            // Covered only as facts stated one by one would be, so equal facts are held alike.
            if contexts.total > MEMBERS_BOUND * (given_facts + (end - start) - standing) {
                for &(row, _) in &given_rows {
                    for (key, reached) in members {
                        if reached.binary_search(&given.columns[1][row]).is_ok() {
                            extra.push(given.columns[0][row]);
                            extra.push(*key);
                            extra.extend(given.columns[1..].iter().map(|column| column[row]));
                        }
                    }
                }
                (start, given_start) = (end, given_end);
                continue;
            }
        }
        for &(row, size) in &given_rows {
            covered.extend(given.columns.iter().map(|column| column[row]));
            count += size as usize;
        }
        tally.clear();
        row_keys.clear();
        let mut member = 0;
        for row in start..end {
            let inside = match universe {
                Universe::Reach { .. } => {
                    reached.binary_search(&stored.columns[omitted][row]).is_ok()
                }
                Universe::Members => {
                    let key = stored.columns[1][row];
                    while member < members.len() && members[member].0 < key {
                        member += 1;
                    }
                    members.get(member).is_some_and(|(found, reached)| {
                        *found == key && reached.binary_search(&stored.columns[2][row]).is_ok()
                    })
                }
            };
            if !inside {
                row_keys.push(None);
                continue;
            }
            let key = key_of(&mut after.clone().map(|column| stored.columns[column][row]));
            if stands.contains_key(&key) {
                keep[row] = false;
                row_keys.push(None);
                continue;
            }
            row_keys.push(Some(key));
            let size = match universe {
                Universe::Reach { .. } => reached.len() as u32,
                Universe::Members => contexts.reaching[stored.columns[2][row] as usize],
            };
            tally.entry(key).or_insert((0, size, row)).0 += 1;
        }
        tally.retain(|_, (times, size, _)| times == size);
        if !tally.is_empty() {
            for (row, key) in (start..end).zip(&row_keys) {
                if key.is_some_and(|key| tally.contains_key(&key)) {
                    keep[row] = false;
                }
            }
            for &(times, _, first) in tally.values() {
                covered.extend(
                    (0..width)
                        .filter(|&column| column != omitted)
                        .map(|column| stored.columns[column][first]),
                );
                count += times as usize;
            }
        }
        (start, given_start) = (end, given_end);
    }
    if !extra.is_empty() {
        for row in (0..stored.len).filter(|&row| keep[row]) {
            extra.extend(stored.columns.iter().map(|column| column[row]));
        }
        let stated = Stored::from_rows(width, extra);
        keep = vec![true; stated.len];
        stored = stated;
    }
    let kept = keep.iter().filter(|&&keep| keep).count();
    if u32::try_from(kept + count).is_err() {
        return error("A graph's facts of one predicate pass 2^32");
    }
    if kept == stored.len && covered.is_empty() {
        return Ok(Part::stated(stored));
    }
    let covered = Stored::from_rows(width - 1, covered);
    let columns = stored
        .columns
        .into_iter()
        .map(|column| {
            let mut kept_column = Vec::with_capacity(kept);
            kept_column.extend(
                column
                    .iter()
                    .zip(&keep)
                    .filter(|(_, keep)| **keep)
                    .map(|(&x, _)| x),
            );
            kept_column
        })
        .collect();
    Ok(Part {
        stated: Stored { len: kept, columns },
        covered: (covered.len > 0).then_some(covered),
        len: kept + count,
    })
}
