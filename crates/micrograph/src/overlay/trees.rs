use std::sync::Arc;

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

use crate::overlay::error::{Budget, Read, Refusal};
use crate::overlay::forms::last_at_most;
use crate::overlay::subject_graph::Graph;
use crate::spec::{Level, PathTrie, Spec, Subject, UnionPart, Walk};
use crate::util::bytes::{
    HeapBytes, arc_slice_bytes, flat, shared_bytes, table_bytes, table_bytes_for,
};
use crate::util::framed::{FRAME, Framed};
use crate::util::list_index::ListIndex;
use crate::util::ranked::Ranked;
use crate::work::{Meter, Work, error};

type List = Arc<[i32]>;
type Index = HashMap<i32, u32>;
// Lists read one after another, each with where it starts.
type Parts = Box<[(Framed, usize)]>;

/// The nodes a level lists under a prefix.
pub enum Listed {
    Plain(List),
    Framed(Framed),
    Union(Union),
}

/// A union's parts read one after another, and which of their nodes it
/// lists: each where it first occurs.
pub struct Union {
    parts: Parts,
    joined: Arc<Joined>,
}

// A union as kept: the walks of its parts, and which of their nodes it
// lists, so it takes a bit for each node its parts list.
struct Joined {
    walks: Box<[(u32, i32)]>,
    firsts: Ranked,
}

impl HeapBytes for Joined {
    fn heap_bytes(&self) -> usize {
        self.walks.heap_bytes() + self.firsts.heap_bytes()
    }
}

impl Union {
    fn part_of(&self, at: usize) -> usize {
        self.parts.partition_point(|&(_, start)| start <= at) - 1
    }

    fn ends_before(&self, part: usize, at: usize) -> bool {
        self.parts
            .get(part)
            .is_some_and(|(list, start)| start + list.len() <= at)
    }

    // The nodes its parts list, each where it occurs in every part.
    fn bits(&self) -> usize {
        self.parts
            .last()
            .map_or(0, |(list, start)| start + list.len())
    }

    fn node_at(&self, part: usize, at: usize) -> Option<i32> {
        let (list, start) = self.parts.get(part)?;
        list.get(at - start)
    }
}

impl Listed {
    pub fn len(&self) -> usize {
        match self {
            Listed::Plain(list) => list.len(),
            Listed::Framed(list) => list.len(),
            Listed::Union(union) => union.joined.firsts.ones(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn iter(&self) -> Box<dyn Iterator<Item = i32> + '_> {
        match self {
            Listed::Plain(list) => Box::new(list.iter().copied()),
            Listed::Framed(list) => Box::new(list.iter()),
            Listed::Union(union) => Box::new(
                union
                    .parts
                    .iter()
                    .flat_map(|(list, _)| list.iter())
                    .zip(0..)
                    .filter(|&(_, at)| union.joined.firsts.is_set(at))
                    .map(|(node, _)| node),
            ),
        }
    }

    pub fn each(&self, mut visit: impl FnMut(i32)) {
        match self {
            Listed::Plain(list) => list.iter().for_each(|&node| visit(node)),
            Listed::Framed(list) => list.each(visit),
            Listed::Union(union) => {
                let (firsts, mut at) = (&union.joined.firsts, 0);
                for (list, _) in &union.parts {
                    list.each(|node| {
                        if firsts.is_set(at) {
                            visit(node);
                        }
                        at += 1;
                    });
                }
            }
        }
    }

    /// Where `node` is; a list holds each node at most once.
    pub fn position(&self, node: i32) -> Option<usize> {
        match self {
            Listed::Plain(list) => list.iter().position(|&each| each == node),
            Listed::Framed(list) => list.position(node),
            Listed::Union(union) => union.parts.iter().find_map(|(list, start)| {
                Some(union.joined.firsts.rank(start + list.position(node)?))
            }),
        }
    }
}

/// Reads a list by position, rising positions at the cost of a step each.
pub struct Reader {
    listed: Listed,
    // A union's position last read, where it is in its parts, and its part.
    last: Option<(usize, usize, usize)>,
}

impl Reader {
    pub fn new(listed: Listed) -> Reader {
        Reader { listed, last: None }
    }

    pub fn get(&mut self, at: usize) -> Option<i32> {
        let union = match &self.listed {
            Listed::Plain(list) => return list.get(at).copied(),
            Listed::Framed(list) => return list.get(at),
            Listed::Union(union) => union,
        };
        let firsts = &union.joined.firsts;
        let (bit, mut part) = match self.last {
            Some((read, bit, part)) if read <= at => (firsts.forward(bit, read, at)?, part),
            _ => {
                let bit = firsts.select(at)?;
                (bit, union.part_of(bit))
            }
        };
        if union.ends_before(part, bit) {
            part = union.part_of(bit);
        }
        self.last = Some((at, bit, part));
        union.node_at(part, bit)
    }
}

/// Where `Trees::path_in` is under a scope of a subject kind: each level's
/// list and sums while the nodes above it stay.
pub struct PathsAt<'a> {
    kind: &'a str,
    depth: usize,
    scope: usize,
    path: Vec<i32>,
    lists: Vec<Step>,
}

// A level's list and sums under the path, and the position last read in it.
struct Step {
    list: Reader,
    sums: Option<Arc<[f64]>>,
    at: Option<usize>,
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

pub const LOOKUP_FLOOR: usize = 16 << 20;

// More than sums take, so the derived lists passes read again stay kept.
fn lists_share(document: usize) -> usize {
    (document / 5 * 3).max(LOOKUP_FLOOR)
}

fn sums_share(document: usize) -> usize {
    (document / 2).max(LOOKUP_FLOOR)
}

#[derive(Clone)]
enum Kept {
    Framed(Framed),
    Union(Arc<Joined>),
}

impl Kept {
    fn bytes(&self) -> usize {
        match self {
            Kept::Framed(list) => list.heap_bytes(),
            Kept::Union(joined) => shared_bytes(joined),
        }
    }
}

enum Entry {
    Walk((u32, i32)),
    Other(Derived),
    Index(Derived),
}

type ByNode = Box<[(i32, u32)]>;

// Scanning a shorter list, or one looked up fewer times, costs too little
// to pay for an index.
const LONG: usize = 8 * FRAME;
const SCANS: u32 = 8;

// Derived lists by when they were last read, walks apart under smaller
// keys. Within a pass every list stays, so each is read once; outside one,
// the least lately read are dropped past `limit`.
#[derive(Default)]
struct Lists {
    walks: HashMap<(u32, i32), (Framed, u64)>,
    others: HashMap<Derived, (Kept, u64)>,
    // Where each node is in a long list, by node, once often looked up.
    indexes: HashMap<Derived, (ByNode, u64)>,
    scans: HashMap<Derived, u32>,
    clock: u64,
    bytes: usize,
    limit: Option<usize>,
}

impl Lists {
    fn bytes(&self) -> usize {
        self.bytes
            + table_bytes::<((u32, i32), (Framed, u64))>(self.walks.capacity())
            + table_bytes::<(Derived, (Kept, u64))>(self.others.capacity())
            + table_bytes::<(Derived, (ByNode, u64))>(self.indexes.capacity())
            + table_bytes::<(Derived, u32)>(self.scans.capacity())
    }

    fn position(&mut self, key: &Derived, node: i32) -> Option<Option<usize>> {
        self.clock += 1;
        let (index, read) = self.indexes.get_mut(key)?;
        *read = self.clock;
        let found = index.binary_search_by_key(&node, |&(each, _)| each).ok();
        Some(found.map(|found| index[found].1 as usize))
    }

    fn looked(&mut self, key: Derived, list: &Listed) {
        let scanned = match list {
            Listed::Union(union) => union.bits(),
            _ => list.len(),
        };
        if scanned < LONG {
            return;
        }
        let scans = self.scans.entry(key).or_default();
        *scans += 1;
        if *scans < SCANS {
            return;
        }
        self.scans.remove(&key);
        let mut index = Vec::with_capacity(list.len());
        index.extend(list.iter().zip(0u32..));
        index.sort_unstable();
        let index: ByNode = index.into();
        self.clock += 1;
        self.bytes += index.heap_bytes();
        if let Some((old, _)) = self.indexes.insert(key, (index, self.clock)) {
            self.bytes -= old.heap_bytes();
        }
        self.trim();
    }

    fn walk(&mut self, key: (u32, i32)) -> Option<Framed> {
        self.clock += 1;
        let (list, read) = self.walks.get_mut(&key)?;
        *read = self.clock;
        Some(list.clone())
    }

    fn put_walk(&mut self, key: (u32, i32), list: Framed) {
        self.clock += 1;
        self.bytes += list.heap_bytes();
        if let Some((old, _)) = self.walks.insert(key, (list, self.clock)) {
            self.bytes -= old.heap_bytes();
        }
        self.trim();
    }

    fn get(&mut self, key: &Derived) -> Option<Kept> {
        self.clock += 1;
        let (kept, read) = self.others.get_mut(key)?;
        *read = self.clock;
        Some(kept.clone())
    }

    fn put(&mut self, key: Derived, kept: Kept) {
        self.clock += 1;
        self.bytes += kept.bytes();
        if let Some((old, _)) = self.others.insert(key, (kept, self.clock)) {
            self.bytes -= old.bytes();
        }
        self.trim();
    }

    // Drops the least lately read down to three quarters of the limit at
    // once, so a sort is paid for many reads; keeps the list last read,
    // whatever its size.
    fn trim(&mut self) {
        let Some(limit) = self.limit else { return };
        if self.bytes() <= limit {
            return;
        }
        let keep = limit / 4 * 3;
        let walks = self
            .walks
            .iter()
            .map(|(key, (_, read))| (*read, Entry::Walk(*key)));
        let others = self
            .others
            .iter()
            .map(|(key, (_, read))| (*read, Entry::Other(*key)));
        let indexes = self
            .indexes
            .iter()
            .map(|(key, (_, read))| (*read, Entry::Index(*key)));
        self.scans = HashMap::default();
        for entry in least_read(walks.chain(others).chain(indexes)) {
            let tables = table_bytes_for::<((u32, i32), (Framed, u64))>(self.walks.len())
                + table_bytes_for::<(Derived, (Kept, u64))>(self.others.len())
                + table_bytes_for::<(Derived, (ByNode, u64))>(self.indexes.len());
            if self.bytes + tables <= keep {
                break;
            }
            self.bytes -= match entry {
                Entry::Walk(key) => self
                    .walks
                    .remove(&key)
                    .map_or(0, |(list, _)| list.heap_bytes()),
                Entry::Other(key) => self.others.remove(&key).map_or(0, |(kept, _)| kept.bytes()),
                Entry::Index(key) => self
                    .indexes
                    .remove(&key)
                    .map_or(0, |(index, _)| index.heap_bytes()),
            };
        }
        self.walks.shrink_to_fit();
        self.others.shrink_to_fit();
        self.indexes.shrink_to_fit();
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
/// sums the document does not bound stay within a share throughout.
pub struct Trees {
    spec: Arc<Spec>,
    pub graph: Graph,
    pub meter: TreeMeter,
    blocks: HashMap<i32, (List, Index)>,
    slots: HashMap<(usize, i32), Index>,
    counts: HashMap<Derived, f64>,
    sums: HashMap<SumsKey, Arc<[f64]>>,
    recent: RecentSums,
    // What `recent` may take.
    sums_budget: usize,
    lists: Lists,
    parts: ListIndex,
    asked: Vec<i32>,
    marks: Marks,
    work: Work,
}

impl Trees {
    pub fn new(spec: Arc<Spec>, graph: Graph, meter: TreeMeter) -> Trees {
        let size = graph.size();
        let records = graph.records.heap_bytes();
        Trees {
            spec,
            graph,
            meter,
            blocks: HashMap::default(),
            slots: HashMap::default(),
            counts: HashMap::default(),
            sums: HashMap::default(),
            recent: RecentSums::default(),
            sums_budget: sums_share(records),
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
        self.lists.limit = Some(lists_share(document));
        self.lists.trim();
    }

    /// Sizes what lookups keep to a share of the `document`'s bytes.
    pub fn size_to(&mut self, document: usize) {
        self.sums_budget = sums_share(document);
        self.recent.trim(self.sums_budget);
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
        let mut stack: Vec<(Reader, usize)> = vec![(Reader::new(self.list(kind, 0, &path)?), 0)];
        while let Some((list, next)) = stack.last_mut() {
            let Some(node) = list.get(*next) else {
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
                stack.push((Reader::new(below), 0));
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
                paths.lists.push(Step {
                    list: Reader::new(list),
                    sums,
                    at: None,
                });
            }
            let step = &mut paths.lists[k];
            let mut at = Some(left as usize);
            if let Some(sums) = &step.sums {
                at = match step.at {
                    Some(last) if sums[last] <= left && left < sums[last + 1] => Some(last),
                    _ => last_at_most(sums, left),
                };
                left -= at.map_or(0.0, |at| sums[at]);
            }
            if at.is_some() && at == step.at {
                continue;
            }
            let Some(node) = at.and_then(|at| step.list.get(at)) else {
                let scope: Vec<String> = paths.path[..paths.scope]
                    .iter()
                    .map(i32::to_string)
                    .collect();
                return Ok(error(format!(
                    "No {kind} at {position} under [{}]",
                    scope.join(",")
                ))?);
            };
            step.at = at;
            if paths.path.get(level) != Some(&node) {
                paths.path.truncate(level);
                paths.path.push(node);
                paths.lists.truncate(k + 1);
            }
        }
        Ok(&paths.path)
    }

    /// The nodes the level after a counted `prefix` lists under it.
    pub fn children(&mut self, kind: &str, prefix: &[i32]) -> Read<Listed> {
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
        for node in list.iter() {
            below[level] = node;
            let total = self.total(kind, level + 1, &below)?;
            sums.push(sum(*sums.last().unwrap_or(&0.0), total));
        }
        let sums: Arc<[f64]> = sums.into();
        match bounded {
            true => {
                self.sums.insert(key, sums.clone());
            }
            false => self.recent.put(key, sums.clone(), self.sums_budget),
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
                let list = self.list_of(kind, level, prefix, derived)?;
                self.lists.looked(derived, &list);
                return Ok(list.position(node));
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

    fn list(&mut self, kind: &str, level: usize, prefix: &[i32]) -> Read<Listed> {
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
        Ok(Listed::Plain(match at {
            Level::Block { kind } => {
                let kind = *kind;
                self.block(kind)
            }
            Level::Slot { slot, .. } => self.graph.targets(node, *slot)?.into(),
            _ => unreachable!("derived lists are read above"),
        }))
    }

    // The list a derived level gives under `prefix`, and its key; none for a
    // level the graph lists.
    fn derived_list(
        &mut self,
        kind: &str,
        level: usize,
        prefix: &[i32],
    ) -> Read<Option<(Derived, Listed)>> {
        let Some(derived) = self.derived(kind, level, prefix)? else {
            return Ok(None);
        };
        Ok(Some((derived, self.list_of(kind, level, prefix, derived)?)))
    }

    // The list `derived`, the level's key under `prefix`, names.
    fn list_of(
        &mut self,
        kind: &str,
        level: usize,
        prefix: &[i32],
        derived: Derived,
    ) -> Read<Listed> {
        if let Derived::Walk { walk, from } = derived {
            if let Some(list) = self.lists.walk((walk, from)) {
                return Ok(Listed::Framed(list));
            }
            let list = self.walk_of(from, walk as usize)?;
            self.counts.insert(derived, list.len() as f64);
            return Ok(Listed::Framed(list));
        }
        if let Some(kept) = self.lists.get(&derived) {
            let list = self.listed(kept)?;
            self.kept_after_parts(derived, &list);
            return Ok(list);
        }
        let spec = self.spec.clone();
        let Some(at) = spec
            .subject(kind)
            .and_then(|subject| subject.levels.get(level))
        else {
            return Ok(error(format!("{kind} has no level {level}"))?);
        };
        let node = Self::above(prefix, level, 1);
        let (kept, list) = match at {
            Level::Union { parts, .. } => {
                self.union(&spec, parts, Self::above(prefix, level, 2), node)?
            }
            Level::Reach {
                roots,
                step,
                collect,
                reached,
                kind,
            } => {
                let found = self.reach(roots, *step, collect, *reached, *kind, node)?;
                let list = Framed::new(&found);
                (Kept::Framed(list.clone()), Listed::Framed(list))
            }
            Level::Walk { .. } | Level::Block { .. } | Level::Slot { .. } => {
                unreachable!("read above or not derived")
            }
        };
        self.counts.insert(derived, list.len() as f64);
        self.lists.put(derived, kept);
        self.kept_after_parts(derived, &list);
        Ok(list)
    }

    // A union is read before its parts, so trimming after them can drop it:
    // it is kept again, newest, or whole where its parts cannot be kept.
    fn kept_after_parts(&mut self, derived: Derived, list: &Listed) {
        let Listed::Union(union) = list else { return };
        let parts: usize = union.parts.iter().map(|(list, _)| list.heap_bytes()).sum();
        if self.lists.limit.is_some_and(|limit| parts > limit / 4 * 3) {
            let mut nodes = Vec::with_capacity(list.len());
            list.each(|node| nodes.push(node));
            self.lists.put(derived, Kept::Framed(Framed::new(&nodes)));
        } else if self.lists.get(&derived).is_none() {
            self.lists.put(derived, Kept::Union(union.joined.clone()));
        }
    }

    // A kept list as it reads, a union's parts walked again where dropped.
    fn listed(&mut self, kept: Kept) -> Read<Listed> {
        Ok(match kept {
            Kept::Framed(list) => Listed::Framed(list),
            Kept::Union(joined) => {
                let parts = self.joined(&joined.walks)?;
                Listed::Union(Union { parts, joined })
            }
        })
    }

    // Each walk `(walk, from)` lists, and where it starts read one after another.
    // Trims once all are read, so reading one drops none of the others.
    fn joined(&mut self, walks: &[(u32, i32)]) -> Read<Parts> {
        self.pass(|trees| {
            let mut parts = Vec::with_capacity(walks.len());
            let mut start = 0;
            for &(walk, from) in walks {
                let list = trees.walk_of(from, walk as usize)?;
                let len = list.len();
                parts.push((list, start));
                start += len;
            }
            Ok(parts.into())
        })
    }

    fn walk_of(&mut self, node: i32, walk_at: usize) -> Read<Framed> {
        let key = (walk_at as u32, node);
        if let Some(list) = self.lists.walk(key) {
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
        let list = Framed::new(&listed?);
        self.lists.put_walk(key, list.clone());
        Ok(list)
    }

    fn union(
        &mut self,
        spec: &Spec,
        parts: &[UnionPart],
        above: i32,
        node: i32,
    ) -> Read<(Kept, Listed)> {
        let mut walks = Vec::new();
        for part in parts {
            match part {
                UnionPart::Each { each, walk } => {
                    let walk = walk_at(spec, walk)? as u32;
                    for &each in self.graph.targets(node, *each)? {
                        walks.push((walk, each));
                    }
                }
                UnionPart::Level { walk } => walks.push((walk_at(spec, walk)? as u32, above)),
            }
        }
        let parts = self.joined(&walks)?;
        for (list, _) in &parts {
            self.meter.charge(list.len() as f64)?;
        }
        self.marks.clear();
        let marks = &mut self.marks;
        let firsts = Ranked::new(
            parts
                .iter()
                .flat_map(|(list, _)| list.iter())
                .map(|dependency| marks.mark(dependency)),
        );
        let joined = Arc::new(Joined {
            walks: walks.into(),
            firsts,
        });
        let union = Union {
            parts,
            joined: joined.clone(),
        };
        Ok((Kept::Union(joined), Listed::Union(union)))
    }

    fn walk(
        &mut self,
        roots: &[i32],
        replaced: Option<&HashMap<i32, i32>>,
        walk: &Walk,
    ) -> Read<Vec<i32>> {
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
        Ok(listed)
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
    ) -> Read<Vec<i32>> {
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
        Ok(found)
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
        let list: Vec<i32> = (0..10_000).map(|at| at * 7_919 % 10_007).collect();
        let mut kept = lists(None);
        kept.put_walk((0, 0), Framed::new(&list));
        kept.put(walk(1), Kept::Framed(Framed::new(&list)));
        let two = kept.bytes();
        kept.limit = Some(two.div_ceil(3) * 4);
        assert!(kept.walk((0, 0)).is_some());
        kept.put_walk((0, 2), Framed::new(&list));
        assert!(kept.get(&walk(1)).is_none());
        assert!(kept.walk((0, 0)).is_some());
        let Some(read) = kept.walk((0, 2)) else {
            panic!("a walk");
        };
        assert_eq!(read.iter().collect::<Vec<_>>(), list);
    }

    #[test]
    fn keeps_the_list_last_read_past_the_limit() {
        let list: Vec<i32> = (0..10).collect();
        let mut kept = lists(Some(1));
        kept.put_walk((0, 0), Framed::new(&list));
        kept.put_walk((0, 1), Framed::new(&list));
        assert!(kept.walk((0, 0)).is_none());
        assert!(kept.walk((0, 1)).is_some());
    }

    #[test]
    fn reads_a_union_from_its_parts() {
        let parts: [&[i32]; 5] = [&[], &[5, 3, 9], &[], &[3, 7, 5, 1], &[1, 8]];
        let mut marked = Vec::new();
        let firsts = Ranked::new(parts.iter().flat_map(|part| part.iter()).map(|&node| {
            let first = !marked.contains(&node);
            marked.push(node);
            first
        }));
        let mut start = 0;
        let union = Listed::Union(Union {
            parts: parts
                .iter()
                .map(|part| {
                    start += part.len();
                    (Framed::new(part), start - part.len())
                })
                .collect(),
            joined: Arc::new(Joined {
                walks: Box::default(),
                firsts,
            }),
        });
        let listed = [5, 3, 9, 7, 1, 8];
        assert_eq!(union.len(), listed.len());
        assert_eq!(union.iter().collect::<Vec<_>>(), listed);
        let mut each = Vec::new();
        union.each(|node| each.push(node));
        assert_eq!(each, listed);
        for (at, &node) in listed.iter().enumerate() {
            assert_eq!(union.position(node), Some(at));
        }
        assert_eq!(union.position(4), None);
        let mut reader = Reader::new(union);
        for at in [0, 2, 3, 5, 1, 4] {
            assert_eq!(reader.get(at), Some(listed[at]));
        }
        assert_eq!(reader.get(listed.len()), None);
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
        for _ in 0..2 {
            assert!(trees.path_in(&mut at, paths.len() as f64).is_err());
        }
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
            trees.sums_budget = budget;
            trees.lists.limit = Some(budget);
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
    fn indexes_a_long_list_often_looked_up() {
        let list: Vec<i32> = (0..LONG as i32).map(|at| at * 7_919 % 10_007).collect();
        let listed = Listed::Framed(Framed::new(&list));
        let mut kept = lists(None);
        for _ in 0..SCANS {
            assert!(kept.position(&walk(0), list[5]).is_none());
            kept.looked(walk(0), &listed);
        }
        for (at, &node) in list.iter().enumerate() {
            assert_eq!(kept.position(&walk(0), node), Some(Some(at)));
        }
        assert_eq!(kept.position(&walk(0), -1), Some(None));
        kept.limit = Some(1);
        kept.trim();
        assert!(kept.position(&walk(0), list[5]).is_some());
        kept.put_walk((0, 1), Framed::new(&list));
        assert!(kept.position(&walk(0), list[5]).is_none());
    }

    #[test]
    fn keeps_every_list_within_a_pass() {
        let mut trees = deeper();
        trees.lists.limit = Some(1);
        for fails in [false, true] {
            let read: Read<()> = trees.pass(|trees| {
                trees.for_each("deepDependency", &mut |_| Ok(()))?;
                assert!(trees.lists.limit.is_none());
                assert!(trees.lists.walks.len() + trees.lists.others.len() > 1);
                match fails {
                    true => Ok(error("stops".to_string())?),
                    false => Ok(()),
                }
            });
            assert_eq!(read.is_err(), fails);
            assert_eq!(trees.lists.limit, Some(1));
            assert!(trees.lists.walks.len() + trees.lists.others.len() <= 1);
        }
    }

    #[test]
    fn keeps_a_union_whole_past_the_limit() {
        let mut trees = deeper();
        trees.lists.limit = Some(1);
        let mut member = Vec::new();
        trees
            .for_each("memberDependency", &mut |path| {
                member = path[..3].to_vec();
                Ok(())
            })
            .expect("subjects");
        let nodes = |trees: &mut Trees| {
            let mut nodes = Vec::new();
            let listed = trees.children("memberDependency", &member).expect("a list");
            listed.each(|node| nodes.push(node));
            nodes
        };
        let first = nodes(&mut trees);
        let used = trees.meter.used;
        assert!(!first.is_empty());
        assert_eq!(nodes(&mut trees), first);
        assert_eq!(trees.meter.used, used);
    }

    // Lists older than a union, and the union, are past the limit once its
    // parts are read again; its parts alone are not.
    #[test]
    fn keeps_a_union_read_again_over_the_limit() {
        let mut trees = deeper();
        let mut member = Vec::new();
        trees
            .for_each("memberDependency", &mut |path| {
                member = path[..3].to_vec();
                Ok(())
            })
            .expect("subjects");
        trees.lists = Lists::default();
        trees.children("memberDependency", &member).expect("a list");
        let kept = trees.lists.bytes();
        let older: Vec<i32> = (0..10_000).collect();
        trees.lists.put_walk((u32::MAX, -1), Framed::new(&older));
        trees.lists.limit = Some((kept - 4) / 3 * 4);
        trees.children("memberDependency", &member).expect("a list");
        let used = trees.meter.used;
        trees.children("memberDependency", &member).expect("a list");
        assert_eq!(trees.meter.used, used);
    }
}
