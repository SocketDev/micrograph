use std::sync::Arc;

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

use crate::overlay::error::{Budget, Read, Refusal};
use crate::overlay::forms::last_at_most;
use crate::overlay::subject_graph::Graph;
use crate::spec::{Level, PathTrie, Spec, Subject, UnionPart, Walk};
use crate::util::bytes::{HeapBytes, arc_slice_bytes, flat, table_bytes, table_bytes_for};
use crate::util::list_index::ListIndex;
use crate::util::packed::Packed;
use crate::work::{Meter, Work, error};

type List = Arc<[i32]>;
type Index = HashMap<i32, u32>;

/// Where `Trees::path_in` is under a scope of a subject kind: each level's
/// list and sums while the nodes above it stay.
pub struct PathsAt<'a> {
    kind: &'a str,
    depth: usize,
    scope: usize,
    path: Vec<i32>,
    lists: Vec<(List, Option<Arc<[f64]>>)>,
}

impl PathsAt<'_> {
    /// Finds paths under the counted `scope` from now on.
    pub fn under(&mut self, scope: &[i32]) {
        self.scope = scope.len();
        self.path.clear();
        self.path.extend_from_slice(scope);
        self.lists.clear();
    }
}

/// Counts the dependencies read to list trees: a group's walk, a member's
/// dependencies in its workspace, a producer's packages.
pub struct TreeMeter {
    pub used: f64,
    pub limit: f64,
}

impl TreeMeter {
    pub fn new(limit: f64) -> TreeMeter {
        TreeMeter { used: 0.0, limit }
    }

    pub fn charge(&mut self, reads: f64) -> Read<()> {
        self.used += reads;
        if self.used > self.limit {
            return Err(Refusal::Budget {
                budget: Budget::Tree,
                limit: self.limit,
            });
        }
        Ok(())
    }
}

// Counts past this cannot be told apart, so they compare as infinite.
fn sum(x: f64, y: f64) -> f64 {
    let total = x + y;
    if total > 9_007_199_254_740_991.0 {
        f64::INFINITY
    } else {
        total
    }
}

struct Marks {
    size: usize,
    bits: Vec<u64>,
    marked: Vec<i32>,
}

impl Marks {
    fn new(size: usize) -> Marks {
        Marks {
            size,
            bits: vec![0; size.div_ceil(64)],
            marked: Vec::new(),
        }
    }

    // Out-of-range positions mark as the typed array would: never, so always new.
    fn mark(&mut self, node: i32) -> bool {
        let Some(at) = usize::try_from(node).ok().filter(|&at| at < self.size) else {
            return true;
        };
        let (word, bit) = (at / 64, 1u64 << (at % 64));
        if self.bits[word] & bit != 0 {
            return false;
        }
        self.bits[word] |= bit;
        self.marked.push(node);
        true
    }

    fn clear(&mut self) {
        for node in self.marked.drain(..) {
            let at = node as usize;
            self.bits[at / 64] &= !(1u64 << (at % 64));
        }
    }
}

// A list a level derives by walking the graph, which no record holds.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Derived {
    Walk { walk: u32, from: i32 },
    // Parents that list the same nodes in every part share it.
    Union { above: i32, parts: u32 },
    Reach { subject: u32, level: u32, from: i32 },
}

flat!(Derived);

// A union reads its parent's parent, so sums above one depend on the parent.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SumsKey {
    subject: u32,
    level: u32,
    list: Option<Derived>,
    parent: i32,
}

/// The share of a document's bytes the derived lists it keeps for lookups
/// take, and the least they take.
pub const LOOKUP_SHARE: usize = 2;
pub const LOOKUP_FLOOR: usize = 16 << 20;

struct Held {
    list: Packed,
    looked: Looked,
    read: u64,
}

// One scan answers a first lookup; a second builds an index, each node and
// where it is, by node.
enum Looked {
    Never,
    Scanned,
    Indexed(Box<[(i32, u32)]>),
}

impl Held {
    fn bytes(&self) -> usize {
        self.list.bytes()
            + match &self.looked {
                Looked::Indexed(index) => index.heap_bytes(),
                Looked::Never | Looked::Scanned => 0,
            }
    }
}

// Derived lists by when they were last read. Within a pass every list stays,
// so each is read once; outside one, the least lately read are dropped
// past `limit`.
#[derive(Default)]
struct Lists {
    held: HashMap<Derived, Held>,
    // The lists last read, unpacked, so reading one again costs no unpacking.
    front: Vec<(Derived, List)>,
    clock: u64,
    bytes: usize,
    limit: Option<usize>,
}

const FRONT: usize = 4;

impl Lists {
    fn bytes(&self) -> usize {
        self.held_bytes()
            + self.front.capacity() * size_of::<(Derived, List)>()
            + self
                .front
                .iter()
                .map(|(_, list)| arc_slice_bytes(list))
                .sum::<usize>()
    }

    // The front is apart: it holds a few lists, however large, unpacked.
    fn held_bytes(&self) -> usize {
        self.bytes + table_bytes::<(Derived, Held)>(self.held.capacity())
    }

    fn bring(&mut self, key: Derived, list: List) {
        self.front.retain(|(each, _)| *each != key);
        self.front.truncate(FRONT - 1);
        self.front.insert(0, (key, list));
    }

    fn read(&mut self, key: &Derived) -> Option<&mut Held> {
        let held = self.held.get_mut(key)?;
        self.clock += 1;
        held.read = self.clock;
        Some(held)
    }

    fn get(&mut self, key: &Derived) -> Option<List> {
        let list = match &self.read(key)?.list {
            Packed::Plain(list) => return Some(list.clone()),
            Packed::Steps(_) => match self.front.iter().find(|(each, _)| each == key) {
                Some((_, list)) => list.clone(),
                None => self.held[key].list.iter().collect::<Vec<i32>>().into(),
            },
        };
        self.bring(*key, list.clone());
        Some(list)
    }

    fn put(&mut self, key: Derived, list: &List) {
        self.clock += 1;
        let held = Held {
            list: Packed::shared(list),
            looked: Looked::Never,
            read: self.clock,
        };
        if matches!(held.list, Packed::Steps(_)) {
            self.bring(key, list.clone());
        } else {
            self.front.retain(|(each, _)| *each != key);
        }
        self.bytes += held.bytes();
        if let Some(old) = self.held.insert(key, held) {
            self.bytes -= old.bytes();
        }
        self.trim();
    }

    fn position(&mut self, key: &Derived, node: i32) -> Option<Option<usize>> {
        let held = self.read(key)?;
        let at = |index: &[(i32, u32)]| {
            index
                .binary_search_by_key(&node, |&(each, _)| each)
                .ok()
                .map(|found| index[found].1 as usize)
        };
        match &held.looked {
            Looked::Indexed(index) => return Some(at(index)),
            Looked::Never => {
                held.looked = Looked::Scanned;
                return Some(held.list.iter().position(|each| each == node));
            }
            Looked::Scanned => {}
        }
        let mut index: Vec<(i32, u32)> = held.list.iter().zip(0u32..).collect();
        index.sort_unstable();
        let found = at(&index);
        let index: Box<[(i32, u32)]> = index.into();
        let grown = index.heap_bytes();
        held.looked = Looked::Indexed(index);
        self.bytes += grown;
        self.trim();
        Some(found)
    }

    // Drops the least lately read down to three quarters of the limit at
    // once, so a sort is paid for many reads; keeps the list last read,
    // whatever its size.
    fn trim(&mut self) {
        let Some(limit) = self.limit else { return };
        if self.held_bytes() <= limit {
            return;
        }
        let keep = limit / 4 * 3;
        for key in least_read(self.held.iter().map(|(key, held)| (held.read, *key))) {
            if self.bytes + table_bytes_for::<(Derived, Held)>(self.held.len()) <= keep {
                break;
            }
            if let Some(held) = self.held.remove(&key) {
                self.bytes -= held.bytes();
                self.front.retain(|(each, _)| *each != key);
            }
        }
        self.held.shrink_to_fit();
    }
}

fn least_read<K>(reads: impl Iterator<Item = (u64, K)>) -> Vec<K> {
    let mut by_read: Vec<(u64, K)> = reads.collect();
    by_read.sort_unstable_by_key(|&(read, _)| read);
    by_read.pop();
    by_read.into_iter().map(|(_, key)| key).collect()
}

// Prefix sums whose size the document does not bound, as a derived level's,
// within a budget, the least lately read dropped first.
#[derive(Default)]
struct RecentSums {
    held: HashMap<SumsKey, (Arc<[f64]>, u64)>,
    clock: u64,
    bytes: usize,
}

impl RecentSums {
    fn bytes(&self) -> usize {
        self.bytes + table_bytes::<(SumsKey, (Arc<[f64]>, u64))>(self.held.capacity())
    }

    fn get(&mut self, key: &SumsKey) -> Option<Arc<[f64]>> {
        let (sums, read) = self.held.get_mut(key)?;
        self.clock += 1;
        *read = self.clock;
        Some(sums.clone())
    }

    fn put(&mut self, key: SumsKey, sums: Arc<[f64]>, limit: usize) {
        self.clock += 1;
        self.bytes += arc_slice_bytes(&sums);
        if let Some((old, _)) = self.held.insert(key, (sums, self.clock)) {
            self.bytes -= arc_slice_bytes(&old);
        }
        self.trim(limit);
    }

    fn trim(&mut self, limit: usize) {
        if self.bytes() <= limit {
            return;
        }
        let keep = limit / 4 * 3;
        for key in least_read(self.held.iter().map(|(key, (_, read))| (*read, *key))) {
            if self.bytes + table_bytes_for::<(SumsKey, (Arc<[f64]>, u64))>(self.held.len()) <= keep
            {
                break;
            }
            if let Some((sums, _)) = self.held.remove(&key) {
                self.bytes -= arc_slice_bytes(&sums);
            }
        }
        self.held.shrink_to_fit();
    }
}

/// Counts subjects from the graph, keeping one count per derived list and
/// the indexes and prefix sums of the other lists it read. It keeps the
/// derived lists it reads until `settle`, then only those lately read, within
/// a share of the document, but all of them again within a `pass`; prefix
/// sums the document does not bound stay within that share throughout.
pub struct Trees {
    spec: Arc<Spec>,
    pub graph: Graph,
    pub meter: TreeMeter,
    blocks: HashMap<i32, (List, Index)>,
    slots: HashMap<(usize, i32), Index>,
    counts: HashMap<Derived, f64>,
    sums: HashMap<SumsKey, Arc<[f64]>>,
    recent: RecentSums,
    // What `lists` outside a pass, and `recent` always, may each take.
    budget: usize,
    lists: Lists,
    parts: ListIndex,
    asked: Vec<i32>,
    marks: Marks,
    work: Work,
}

impl Trees {
    pub fn new(spec: Arc<Spec>, graph: Graph, meter: TreeMeter) -> Trees {
        let size = graph.size();
        let budget = (graph.records.heap_bytes() / LOOKUP_SHARE).max(LOOKUP_FLOOR);
        Trees {
            spec,
            graph,
            meter,
            blocks: HashMap::default(),
            slots: HashMap::default(),
            counts: HashMap::default(),
            sums: HashMap::default(),
            recent: RecentSums::default(),
            budget,
            lists: Lists::default(),
            parts: ListIndex::default(),
            asked: Vec::new(),
            marks: Marks::new(size),
            work: Work::new(
                "overlays",
                &Meter {
                    budget: f64::INFINITY,
                    time_limit_ms: f64::INFINITY,
                    memory_limit: f64::INFINITY,
                    asked: std::time::Instant::now(),
                },
            ),
        }
    }

    fn subject(&self, kind: &str) -> Read<&Subject> {
        match self.spec.subject(kind) {
            Some(subject) => Ok(subject),
            None => Ok(error(format!("No subject kind {kind}"))?),
        }
    }

    pub fn spec(&self) -> &Arc<Spec> {
        &self.spec
    }

    pub fn depth(&self, kind: &str) -> Read<usize> {
        Ok(self.subject(kind)?.levels.len())
    }

    /// Drops the room listing marked nodes in and, from now on, keeps only
    /// the derived lists lately read, within a share of the `document`'s
    /// bytes.
    pub fn settle(&mut self, document: usize) {
        self.marks.clear();
        self.marks.marked = Vec::new();
        self.size_to(document);
        self.lists.limit = Some(self.budget);
        self.lists.trim();
    }

    /// Sizes what lookups keep to a share of the `document`'s bytes.
    pub fn size_to(&mut self, document: usize) {
        self.budget = (document / LOOKUP_SHARE).max(LOOKUP_FLOOR);
        self.recent.trim(self.budget);
    }

    /// Keeps every derived list `read` reads until it ends, so a pass over
    /// many subjects reads each list once.
    pub fn pass<T>(&mut self, read: impl FnOnce(&mut Trees) -> T) -> T {
        struct Pass<'t>(&'t mut Trees, Option<usize>);
        impl Drop for Pass<'_> {
            fn drop(&mut self) {
                self.0.lists.limit = self.1;
                self.0.lists.trim();
            }
        }
        let limit = self.lists.limit.take();
        let pass = Pass(self, limit);
        read(pass.0)
    }

    /// The bytes of the derived lists kept for lookups and of what counting
    /// keeps.
    pub fn held_bytes(&self) -> usize {
        self.lists.bytes()
            + table_bytes::<(i32, (List, Index))>(self.blocks.capacity())
            + self
                .blocks
                .values()
                .map(|(list, index)| arc_slice_bytes(list) + index.heap_bytes())
                .sum::<usize>()
            + self.slots.heap_bytes()
            + self.counts.heap_bytes()
            + table_bytes::<(SumsKey, Arc<[f64]>)>(self.sums.capacity())
            + self
                .sums
                .values()
                .map(|sums| arc_slice_bytes(sums))
                .sum::<usize>()
            + self.recent.bytes()
            + self.parts.heap_bytes()
            + self.asked.heap_bytes()
            + self.marks.bits.heap_bytes()
            + self.marks.marked.heap_bytes()
    }

    /// How many subjects `scope` covers, or none when no subject path starts with it.
    pub fn count(&mut self, kind: &str, scope: &[i32]) -> Read<Option<f64>> {
        if scope.len() > self.depth(kind)? {
            return Ok(None);
        }
        for level in 0..scope.len() {
            if self.index_in(kind, level, scope, scope[level])?.is_none() {
                return Ok(None);
            }
        }
        Ok(Some(self.total(kind, scope.len(), scope)?))
    }

    /// Visits each subject's path in order.
    pub fn for_each(&mut self, kind: &str, visit: &mut dyn FnMut(&[i32]) -> Read<()>) -> Read<f64> {
        let depth = self.depth(kind)?;
        let mut path = Vec::with_capacity(depth);
        let mut count = 0.0;
        let mut stack: Vec<(List, usize)> = vec![(self.list(kind, 0, &path)?, 0)];
        while let Some((list, next)) = stack.last_mut() {
            let Some(&node) = list.get(*next) else {
                stack.pop();
                path.pop();
                continue;
            };
            *next += 1;
            let level = stack.len() - 1;
            path.truncate(level);
            path.push(node);
            if level + 1 == depth {
                count += 1.0;
                visit(&path)?;
            } else {
                let below = self.list(kind, level + 1, &path)?;
                stack.push((below, 0));
            }
        }
        Ok(count)
    }

    /// The position, among the subjects under a counted `scope`, of the first
    /// subject under `path`, which starts with `scope`; none for no subject.
    pub fn offset(&mut self, kind: &str, scope: &[i32], path: &[i32]) -> Read<Option<f64>> {
        let depth = self.depth(kind)?;
        let mut offset = 0.0;
        for level in scope.len()..path.len() {
            let Some(at) = self.index_in(kind, level, path, path[level])? else {
                return Ok(None);
            };
            offset += if level + 1 == depth {
                at as f64
            } else {
                self.sums_of(kind, level, path)?[at]
            };
        }
        Ok(Some(offset))
    }

    /// Finds the paths of subjects of `kind` by position, for `path_in`.
    pub fn paths_at<'a>(&self, kind: &'a str) -> Read<PathsAt<'a>> {
        Ok(PathsAt {
            kind,
            depth: self.depth(kind)?,
            scope: 0,
            path: Vec::new(),
            lists: Vec::new(),
        })
    }

    /// The path of the subject at `position` under the scope of `paths`.
    pub fn path_in<'a>(&mut self, paths: &'a mut PathsAt, position: f64) -> Read<&'a [i32]> {
        let kind = paths.kind;
        let mut left = position;
        for level in paths.scope..paths.depth {
            let k = level - paths.scope;
            if k == paths.lists.len() {
                let list = self.list(kind, level, &paths.path)?;
                let sums = if level + 1 < paths.depth {
                    Some(self.sums_of(kind, level, &paths.path)?)
                } else {
                    None
                };
                paths.lists.push((list, sums));
            }
            let (list, sums) = &paths.lists[k];
            let mut at = Some(left as usize);
            if let Some(sums) = sums {
                at = last_at_most(sums, left);
                left -= at.map_or(0.0, |at| sums[at]);
            }
            let Some(&node) = at.and_then(|at| list.get(at)) else {
                let scope: Vec<String> = paths.path[..paths.scope]
                    .iter()
                    .map(i32::to_string)
                    .collect();
                return Ok(error(format!(
                    "No {kind} at {position} under [{}]",
                    scope.join(",")
                ))?);
            };
            if paths.path.get(level) != Some(&node) {
                paths.path.truncate(level);
                paths.path.push(node);
                paths.lists.truncate(k + 1);
            }
        }
        Ok(&paths.path)
    }

    /// The nodes the level after a counted `prefix` lists under it.
    pub fn children(&mut self, kind: &str, prefix: &[i32]) -> Read<Arc<[i32]>> {
        self.list(kind, prefix.len(), prefix)
    }

    /// Where each of a counted `path`'s positions falls among its siblings.
    pub fn ranks(&mut self, kind: &str, path: &[i32]) -> Read<Vec<Option<usize>>> {
        let mut ranks = Vec::with_capacity(path.len());
        for (level, &node) in path.iter().enumerate() {
            ranks.push(self.index_in(kind, level, path, node)?);
        }
        Ok(ranks)
    }

    fn total(&mut self, kind: &str, level: usize, prefix: &[i32]) -> Read<f64> {
        let depth = self.depth(kind)?;
        if level == depth {
            return Ok(1.0);
        }
        if level + 1 == depth {
            return self.length(kind, level, prefix);
        }
        let sums = self.sums_of(kind, level, prefix)?;
        Ok(sums.last().copied().unwrap_or(0.0))
    }

    // How many nodes the level lists under a prefix; a derived list's count
    // is kept, so counting reads it once whatever its occurrences.
    fn length(&mut self, kind: &str, level: usize, prefix: &[i32]) -> Read<f64> {
        if let Some(derived) = self.derived(kind, level, prefix)?
            && let Some(&known) = self.counts.get(&derived)
        {
            return Ok(known);
        }
        Ok(self.list(kind, level, prefix)?.len() as f64)
    }

    // Under a prefix, the subjects before each child. A slot's, and a
    // block's that no union below reads the parent of, are at most one per
    // edge or node; the others are kept within the budget.
    fn sums_of(&mut self, kind: &str, level: usize, prefix: &[i32]) -> Read<Arc<[f64]>> {
        let levels = &self.subject(kind)?.levels;
        let slot = matches!(levels.get(level), Some(Level::Slot { .. }));
        let unions = matches!(levels.get(level + 1), Some(Level::Union { .. }));
        let key = SumsKey {
            subject: self.subject_at(kind)? as u32,
            level: level as u32,
            list: self.derived(kind, level, prefix)?,
            parent: match slot || unions {
                true => Self::above(prefix, level, 1),
                false => -1,
            },
        };
        let bounded = key.list.is_none() && (slot || !unions);
        let known = match bounded {
            true => self.sums.get(&key).cloned(),
            false => self.recent.get(&key),
        };
        if let Some(known) = known {
            return Ok(known);
        }
        let list = self.list(kind, level, prefix)?;
        let mut sums = Vec::with_capacity(list.len() + 1);
        sums.push(0.0);
        let mut below = prefix[..level].to_vec();
        below.push(0);
        for &node in list.iter() {
            below[level] = node;
            let total = self.total(kind, level + 1, &below)?;
            sums.push(sum(*sums.last().unwrap_or(&0.0), total));
        }
        let sums: Arc<[f64]> = sums.into();
        match bounded {
            true => {
                self.sums.insert(key, sums.clone());
            }
            false => self.recent.put(key, sums.clone(), self.budget),
        }
        Ok(sums)
    }

    fn above(prefix: &[i32], level: usize, by: usize) -> i32 {
        level
            .checked_sub(by)
            .and_then(|at| prefix.get(at))
            .copied()
            .unwrap_or(-1)
    }

    // Where `node` is in the list the level gives under `prefix`.
    fn index_in(
        &mut self,
        kind: &str,
        level: usize,
        prefix: &[i32],
        node: i32,
    ) -> Read<Option<usize>> {
        let above = Self::above(prefix, level, 1);
        let found = match *self.level(kind, level)? {
            Level::Block { kind } => {
                self.block(kind);
                self.blocks[&kind].1.get(&node).copied()
            }
            Level::Slot { slot, .. } => {
                if !self.slots.contains_key(&(slot, above)) {
                    let index = index_of(self.graph.targets(above, slot)?);
                    self.slots.insert((slot, above), index);
                }
                self.slots[&(slot, above)].get(&node).copied()
            }
            _ => {
                let Some(derived) = self.derived(kind, level, prefix)? else {
                    unreachable!("other levels derive their lists");
                };
                if let Some(found) = self.lists.position(&derived, node) {
                    return Ok(found);
                }
                let Some((_, list)) = self.derived_list(kind, level, prefix)? else {
                    unreachable!("other levels derive their lists");
                };
                return Ok(list.iter().position(|&each| each == node));
            }
        };
        Ok(found.map(|at| at as usize))
    }

    fn block(&mut self, kind: i32) -> List {
        let graph = &self.graph;
        self.blocks
            .entry(kind)
            .or_insert_with(|| {
                let list: List = graph.block(kind).into();
                let index = index_of(&list);
                (list, index)
            })
            .0
            .clone()
    }

    fn level(&self, kind: &str, level: usize) -> Read<&Level> {
        match self.subject(kind)?.levels.get(level) {
            Some(at) => Ok(at),
            None => Ok(error(format!("{kind} has no level {level}"))?),
        }
    }

    fn subject_at(&self, kind: &str) -> Read<usize> {
        match self.spec.subject_at(kind) {
            Some(at) => Ok(at),
            None => Ok(error(format!("No subject kind {kind}"))?),
        }
    }

    // The derived list the level gives under `prefix`, if the level derives one.
    fn derived(&mut self, kind: &str, level: usize, prefix: &[i32]) -> Read<Option<Derived>> {
        let spec = self.spec.clone();
        let node = Self::above(prefix, level, 1);
        let Some(at) = spec
            .subject(kind)
            .and_then(|subject| subject.levels.get(level))
        else {
            return Ok(error(format!("{kind} has no level {level}"))?);
        };
        Ok(match at {
            Level::Walk { walk, .. } => Some(Derived::Walk {
                walk: walk_at(&spec, walk)? as u32,
                from: node,
            }),
            Level::Union { parts, .. } => {
                let Trees {
                    graph,
                    parts: interned,
                    asked,
                    ..
                } = self;
                asked.clear();
                for part in parts {
                    match part {
                        UnionPart::Each { each, walk } => {
                            let listed = graph.targets(node, *each)?;
                            asked.push(walk_at(&spec, walk)? as i32);
                            asked.push(listed.len() as i32);
                            asked.extend_from_slice(listed);
                        }
                        UnionPart::Level { walk } => {
                            asked.push(walk_at(&spec, walk)? as i32);
                            asked.push(-1);
                        }
                    }
                }
                Some(Derived::Union {
                    above: Self::above(prefix, level, 2),
                    parts: interned.intern(asked),
                })
            }
            Level::Reach { .. } => Some(Derived::Reach {
                subject: self.subject_at(kind)? as u32,
                level: level as u32,
                from: node,
            }),
            Level::Block { .. } | Level::Slot { .. } => None,
        })
    }

    fn list(&mut self, kind: &str, level: usize, prefix: &[i32]) -> Read<List> {
        if let Some((_, list)) = self.derived_list(kind, level, prefix)? {
            return Ok(list);
        }
        let Some(at) = self
            .spec
            .subject(kind)
            .and_then(|subject| subject.levels.get(level))
        else {
            return Ok(error(format!("{kind} has no level {level}"))?);
        };
        let node = Self::above(prefix, level, 1);
        Ok(match at {
            Level::Block { kind } => {
                let kind = *kind;
                self.block(kind)
            }
            Level::Slot { slot, .. } => self.graph.targets(node, *slot)?.into(),
            _ => unreachable!("derived lists are read above"),
        })
    }

    // The list a derived level gives under `prefix`, and its key; none for a
    // level the graph lists.
    fn derived_list(
        &mut self,
        kind: &str,
        level: usize,
        prefix: &[i32],
    ) -> Read<Option<(Derived, List)>> {
        let spec = self.spec.clone();
        let Some(subject) = spec.subject(kind) else {
            return Ok(error(format!("No subject kind {kind}"))?);
        };
        let Some(at) = subject.levels.get(level) else {
            return Ok(error(format!("{kind} has no level {level}"))?);
        };
        let Some(derived) = self.derived(kind, level, prefix)? else {
            return Ok(None);
        };
        if let Some(list) = self.lists.get(&derived) {
            return Ok(Some((derived, list)));
        }
        let node = Self::above(prefix, level, 1);
        let list: List = match at {
            Level::Walk { walk, .. } => self.walk_of(node, walk_at(&spec, walk)?)?,
            Level::Union { parts, .. } => {
                self.union(&spec, parts, Self::above(prefix, level, 2), node)?
            }
            Level::Reach {
                roots,
                step,
                collect,
                reached,
                kind,
            } => self.reach(roots, *step, collect, *reached, *kind, node)?,
            Level::Block { .. } | Level::Slot { .. } => unreachable!("not derived"),
        };
        self.counts.insert(derived, list.len() as f64);
        if !matches!(at, Level::Walk { .. }) {
            self.lists.put(derived, &list);
        }
        Ok(Some((derived, list)))
    }

    fn walk_of(&mut self, node: i32, walk_at: usize) -> Read<List> {
        let key = Derived::Walk {
            walk: walk_at as u32,
            from: node,
        };
        if let Some(list) = self.lists.get(&key) {
            return Ok(list);
        }
        let spec = self.spec.clone();
        let walk = &spec.walks[walk_at];
        let roots = self.graph.targets(node, walk.roots)?.to_vec();
        let replaced = match walk.rewrite {
            Some(_) => Some(self.graph.rewrites(node, walk, &mut self.work)?),
            None => None,
        };
        let listed = self.walk(&roots, replaced.as_deref(), walk);
        self.graph.forget_rewrites();
        let listed = listed?;
        self.lists.put(key, &listed);
        Ok(listed)
    }

    fn union(&mut self, spec: &Spec, parts: &[UnionPart], above: i32, node: i32) -> Read<List> {
        let mut lists = Vec::new();
        for part in parts {
            match part {
                UnionPart::Each { each, walk } => {
                    let walk = walk_at(spec, walk)?;
                    for each in self.graph.targets(node, *each)?.to_vec() {
                        lists.push(self.walk_of(each, walk)?);
                    }
                }
                UnionPart::Level { walk } => {
                    lists.push(self.walk_of(above, walk_at(spec, walk)?)?);
                }
            }
        }
        self.marks.clear();
        let mut union = Vec::new();
        for list in &lists {
            self.meter.charge(list.len() as f64)?;
            for &dependency in list.iter() {
                if self.marks.mark(dependency) {
                    union.push(dependency);
                }
            }
        }
        Ok(union.into())
    }

    fn walk(
        &mut self,
        roots: &[i32],
        replaced: Option<&HashMap<i32, i32>>,
        walk: &Walk,
    ) -> Read<List> {
        let Trees {
            graph,
            meter,
            marks,
            ..
        } = self;
        marks.clear();
        let mut listed = Vec::new();
        let mut stack: Vec<(i32, usize)> = Vec::new();
        for &root in roots {
            meter.charge(1.0)?;
            if marks.mark(root) {
                listed.push(root);
                stack.push((root, 0));
            }
            while let Some((node, next)) = stack.last_mut() {
                let Some(&child) = steps(graph, *node, walk)?.get(*next) else {
                    stack.pop();
                    continue;
                };
                *next += 1;
                let child = replaced
                    .and_then(|map| map.get(&child))
                    .copied()
                    .unwrap_or(child);
                meter.charge(1.0)?;
                if marks.mark(child) {
                    listed.push(child);
                    stack.push((child, 0));
                }
            }
        }
        Ok(listed.into())
    }

    fn each_leaf(
        &self,
        from: i32,
        tries: &[PathTrie],
        visit: &mut dyn FnMut(&[i32]) -> Read<()>,
    ) -> Read<()> {
        for PathTrie { slot, leaf, below } in tries {
            let targets = self.graph.targets(from, *slot)?;
            if *leaf {
                visit(targets)?;
            }
            if !below.is_empty() {
                for &target in targets {
                    self.each_leaf(target, below, visit)?;
                }
            }
        }
        Ok(())
    }

    fn reach(
        &mut self,
        roots: &[PathTrie],
        step: usize,
        collect: &[PathTrie],
        reached: usize,
        kind: i32,
        from: i32,
    ) -> Read<List> {
        self.marks.clear();
        let mut found: HashSet<i32> = HashSet::default();
        let mut pending = Vec::new();
        let mut reads = Vec::new();
        self.each_leaf(from, roots, &mut |nodes| {
            reads.push(nodes.to_vec());
            Ok(())
        })?;
        for nodes in reads {
            self.meter.charge(nodes.len() as f64)?;
            for node in nodes {
                if self.marks.mark(node) {
                    pending.push(node);
                }
            }
        }
        self.each_leaf(from, collect, &mut |nodes| {
            found.extend(nodes.iter().copied());
            Ok(())
        })?;
        while let Some(node) = pending.pop() {
            for &target in self.graph.targets(node, reached)? {
                if self.graph.kind_of(target) == kind {
                    found.insert(target);
                }
            }
            let next = self.graph.targets(node, step)?.to_vec();
            self.meter.charge(next.len() as f64)?;
            for node in next {
                if self.marks.mark(node) {
                    pending.push(node);
                }
            }
        }
        let mut found: Vec<i32> = found.into_iter().collect();
        found.sort_unstable();
        Ok(found.into())
    }
}

// `step` is a slot of the walk's node kind, so a node of another kind has
// no steps (QL §1).
fn steps<'g>(graph: &'g Graph, node: i32, walk: &Walk) -> Read<&'g [i32]> {
    match graph.kind_of(node) {
        kind if kind == walk.node => Ok(graph.targets(node, walk.step)?),
        kind if kind >= 0 => Ok(&[]),
        _ => Ok(error(format!("The document has no node at {node}"))?),
    }
}

fn walk_at(spec: &Spec, walk: &str) -> Read<usize> {
    match spec.walk_at(walk) {
        Some(at) => Ok(at),
        None => Ok(error(format!("The spec has no walk {walk}"))?),
    }
}

// Where each node of a list is; a list holds each node at most once and
// fewer nodes than a u32 counts.
fn index_of(list: &[i32]) -> Index {
    list.iter()
        .zip(0u32..)
        .map(|(&node, at)| (node, at))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::records::Records;

    fn lists(limit: Option<usize>) -> Lists {
        Lists {
            limit,
            ..Lists::default()
        }
    }

    fn walk(node: i32) -> Derived {
        Derived::Walk {
            walk: 0,
            from: node,
        }
    }

    #[test]
    fn drops_the_lists_least_lately_read_first() {
        let list: List = (0..10_000).collect();
        let mut kept = lists(None);
        kept.put(walk(0), &list);
        kept.put(walk(1), &list);
        let two = kept.bytes + table_bytes_for::<(Derived, Held)>(2);
        kept.limit = Some(two.div_ceil(3) * 4);
        assert!(kept.get(&walk(0)).is_some());
        kept.put(walk(2), &list);
        assert!(!kept.held.contains_key(&walk(1)));
        assert!(kept.held.contains_key(&walk(0)) && kept.held.contains_key(&walk(2)));
        assert!(kept.front.iter().all(|(key, _)| *key != walk(1)));
        assert_eq!(kept.get(&walk(2)).as_deref(), Some(&*list));
    }

    #[test]
    fn finds_a_node_by_a_scan_then_by_an_index() {
        let mut kept = lists(None);
        kept.put(walk(0), &List::from([5, 3, 9]));
        assert_eq!(kept.position(&walk(0), 9), Some(Some(2)));
        assert!(matches!(kept.held[&walk(0)].looked, Looked::Scanned));
        let scanned = kept.bytes();
        assert_eq!(kept.position(&walk(0), 3), Some(Some(1)));
        assert!(kept.bytes() > scanned);
        assert_eq!(kept.position(&walk(0), 4), Some(None));
        assert_eq!(kept.position(&walk(1), 3), None);
    }

    #[test]
    fn keeps_the_list_last_read_past_the_limit() {
        let list: List = (0..10).collect();
        let mut kept = lists(Some(1));
        kept.put(walk(0), &list);
        kept.put(walk(1), &list);
        assert!(kept.get(&walk(0)).is_none());
        assert!(kept.get(&walk(1)).is_some());
    }

    const SPEC: &str = include_str!("../../../../src/format/micro-sbom-spec.json");

    // Member 0 sits in both workspaces, whose unreached dependencies differ.
    const DOCUMENT: &str = concat!(
        r#"{"spec":"micro-sbom","version":1,"k":[{"i":"a@1"},{"i":"b@1"},{"i":"c@1"},{"i":"d@1"}],"#,
        r#""d":[{"p":0,"d":[1,2]},{"p":1,"d":[2]},{"p":2},{"p":3,"d":[0]}],"#,
        r#""g":[{"d":[0],"n":"main"},{"d":[1,3],"n":"main"},{"d":[3],"n":"test"}],"#,
        r#""m":[{"d":[0,2],"k":"a"},{"d":[1],"k":"b"},{"d":[0],"k":"c"}],"#,
        r#""w":[{"m":[0,1],"r":0,"u":[3]},{"m":[2,0],"r":2}],"p":[{"t":"example","w":[0,1]}]}"#
    );

    // The spec's subjects and two whose derived level has a level below it.
    fn deeper() -> Trees {
        let mut spec: serde_json::Value = serde_json::from_str(SPEC).expect("a spec");
        let subjects = spec["subjects"].as_object_mut().expect("subjects");
        let above = r#"[{"block":"producer"},{"slot":"workspaces"},{"slot":"members"}"#;
        let deeper = [
            (
                "deepUse",
                r#",{"slot":"dependencyGroups"},{"walk":"group"},{"slot":"dependsOn"}]"#,
            ),
            (
                "deepDependency",
                r#",{"union":[{"each":"dependencyGroups","walk":"group"},{"level":1,"walk":"unreached"}]},{"slot":"dependsOn"}]"#,
            ),
        ];
        for (name, below) in deeper {
            let levels = serde_json::from_str(&format!("{above}{below}")).expect("levels");
            subjects.insert(name.to_string(), levels);
        }
        let spec = Arc::new(Spec::compile(&spec.to_string()).expect("a spec"));
        let records = Records::parse(&spec, DOCUMENT).expect("records");
        let graph = Graph::new(&spec, Arc::new(records));
        Trees::new(spec, graph, TreeMeter::new(f64::INFINITY))
    }

    // Counts, offsets and paths by position agree with the subjects walked.
    fn agrees(trees: &mut Trees, kind: &str) {
        let mut paths: Vec<Vec<i32>> = Vec::new();
        trees
            .for_each(kind, &mut |path| {
                paths.push(path.to_vec());
                Ok(())
            })
            .expect("subjects");
        assert!(!paths.is_empty());
        let mut at = trees.paths_at(kind).expect("a kind");
        for (position, path) in paths.iter().enumerate() {
            let found = trees.path_in(&mut at, position as f64).expect("a path");
            assert_eq!(found, path.as_slice());
            for scope in (0..path.len()).map(|length| &path[..length]) {
                let under = paths.iter().filter(|each| each.starts_with(scope));
                let count = under.clone().count() as f64;
                let before = under.take_while(|each| *each != path).count() as f64;
                assert_eq!(trees.count(kind, scope).expect("a count"), Some(count));
                let offset = trees.offset(kind, scope, path).expect("an offset");
                assert_eq!(offset, Some(before));
            }
        }
    }

    #[test]
    fn counts_below_derived_levels_within_the_budget() {
        for budget in [LOOKUP_FLOOR, 1] {
            let mut trees = deeper();
            trees.budget = budget;
            for kind in ["deepUse", "deepDependency", "use", "memberDependency"] {
                agrees(&mut trees, kind);
            }
            assert!(trees.sums.keys().all(|key| key.list.is_none()));
            match budget {
                1 => assert!(trees.recent.held.len() <= 1),
                _ => assert!(!trees.recent.held.is_empty()),
            }
        }
    }

    #[test]
    fn keeps_every_list_within_a_pass() {
        let list: List = (0..1000).collect();
        let mut kept = lists(None);
        for node in 0..100 {
            kept.put(walk(node), &list);
        }
        assert_eq!(kept.held.len(), 100);
    }
}
