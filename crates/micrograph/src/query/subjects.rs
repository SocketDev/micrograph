use rustc_hash::FxHashMap as HashMap;
use std::collections::VecDeque;
use std::collections::hash_map::Entry;
use std::sync::{Arc, LazyLock, OnceLock};

use crate::graph::spec::{Level, PathTrie, Spec, Subject, UnionPart};
use crate::overlay::subject_graph::Graph;
use crate::overlay::subject_index::SubjectIndex;
use crate::util::order::NodeOrder;
use crate::work::{Done, Fail, Work, error};
use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};

pub use crate::overlay::subject_index::List;

pub fn no_list() -> List {
    static EMPTY: LazyLock<List> = LazyLock::new(|| Arc::from([]));
    EMPTY.clone()
}

// A cell is the nodes a subject path ends in; its subjects are those nodes
// under every prefix in its set, a prefix being the path above the cell's
// anchor. The set is all of them, only some, or all but some.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    All,
    Only,
    Except,
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub a: i32,
    pub b: i32,
    pub mode: Mode,
    pub list: List,
}

fn unanswerable<T>(message: impl Into<String>) -> Done<T> {
    Err(Fail::Unanswerable(message.into()))
}

pub struct Shape {
    pub kind: String,
    pub subject: usize,
    pub paired: bool,
    pub at: usize,
    anchor: usize,
    pub fixed_ends: bool,
}

pub struct Prefixes {
    pub flat: Vec<i32>,
    pub width: usize,
    pub count: usize,
    by_last: OnceLock<FxMap<i32, Vec<usize>>>,
}

#[derive(Clone, Debug)]
pub enum LiftType {
    End,
    Level,
    Reach { slot: usize, kind: i32 },
    Name { slot: usize, kind: i32 },
}

#[derive(Clone, Debug)]
pub struct Lift {
    pub lift: LiftType,
    pub from: String,
    pub to: String,
}

pub fn sorted_unique(values: impl IntoIterator<Item = i32>) -> Vec<i32> {
    let mut sorted: Vec<i32> = values.into_iter().collect();
    sorted.sort_unstable();
    sorted.dedup();
    sorted
}

/// `sorted_unique` for values that are mostly nodes of a graph of `size`.
pub fn sorted_nodes(values: impl IntoIterator<Item = i32>, size: usize) -> Vec<i32> {
    let mut sorted: Vec<i32> = values.into_iter().collect();
    NodeOrder::new(size).sort(&mut sorted);
    sorted.dedup();
    sorted
}

fn intersect(a: &[i32], b: &[i32]) -> Vec<i32> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let (x, y) = (a[i], b[j]);
        if x == y {
            out.push(x);
            i += 1;
            j += 1;
        } else if x < y {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

fn minus(a: &[i32], b: &[i32]) -> Vec<i32> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() {
        let x = a[i];
        match b.get(j) {
            Some(&y) if x == y => {
                i += 1;
                j += 1;
            }
            Some(&y) if x > y => j += 1,
            _ => {
                out.push(x);
                i += 1;
            }
        }
    }
    out
}

fn union(a: &[i32], b: &[i32]) -> Vec<i32> {
    sorted_unique(a.iter().chain(b).copied())
}

fn level_key(level: Option<&Level>) -> Option<String> {
    match level? {
        Level::Block { kind } => Some(format!("block:{kind}")),
        Level::Slot { slot, kind } => Some(format!("slot:{slot}:{kind}")),
        Level::Walk { walk, .. } => Some(format!("walk:{walk}")),
        _ => None,
    }
}

fn same_levels(a: &[Level], b: &[Level]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            let key = level_key(Some(x));
            key.is_some() && key == level_key(Some(y))
        })
}

fn has_path(tries: &[PathTrie], path: &[usize]) -> bool {
    let mut level = tries;
    for (at, &slot) in path.iter().enumerate() {
        let Some(found) = level.iter().find(|trie| trie.slot == slot) else {
            return false;
        };
        if at == path.len() - 1 {
            return found.leaf;
        }
        level = &found.below;
    }
    false
}

fn but_last(levels: &[Level], count: usize) -> &[Level] {
    &levels[..levels.len().saturating_sub(count)]
}

type Ranks = FxMap<i32, i32>;
type Listers = FxMap<i32, Vec<i32>>;

const CHUNK: usize = 1 << 12;

// A growing set copies at most one chunk of its cells, never all of them,
// which for a large set would briefly hold them twice.
#[derive(Clone, Default)]
struct Rows {
    chunks: Vec<Vec<Option<Cell>>>,
    len: usize,
}

impl Rows {
    fn len(&self) -> usize {
        self.len
    }

    fn push(&mut self, cell: Cell) {
        match self.chunks.last_mut() {
            Some(last) if last.len() < CHUNK => last.push(Some(cell)),
            _ => {
                let mut chunk = Vec::with_capacity(if self.chunks.is_empty() { 1 } else { CHUNK });
                chunk.push(Some(cell));
                self.chunks.push(chunk);
            }
        }
        self.len += 1;
    }

    fn at(&mut self, row: usize) -> &mut Option<Cell> {
        &mut self.chunks[row / CHUNK][row % CHUNK]
    }

    fn get(&self, row: usize) -> Option<&Cell> {
        self.chunks[row / CHUNK][row % CHUNK].as_ref()
    }

    fn iter(&self) -> impl Iterator<Item = &Option<Cell>> {
        self.chunks.iter().flatten()
    }
}

/// Cells by key, iterated in the order they were first set, as a Map would.
#[derive(Clone)]
pub struct Cells {
    paired: bool,
    width: i64,
    rows: Rows,
    // Built on first lookup, so a set that is only iterated never pays for it.
    index: OnceLock<FxMap<i64, u32>>,
}

impl Cells {
    pub fn new(paired: bool, width: usize) -> Cells {
        Cells {
            paired,
            width: width as i64,
            rows: Rows::default(),
            index: OnceLock::new(),
        }
    }

    pub fn key_of(&self, cell: &Cell) -> i64 {
        if self.paired {
            i64::from(cell.a) * self.width + i64::from(cell.b)
        } else {
            i64::from(cell.a)
        }
    }

    fn indexed(&self) -> bool {
        self.index.get().is_some()
    }

    fn index(&self) -> &FxMap<i64, u32> {
        self.index.get_or_init(|| {
            let mut index = FxMap::default();
            index.reserve(self.rows.len());
            for (row, cell) in self.rows.iter().enumerate() {
                if let Some(cell) = cell {
                    index.insert(self.key_of(cell), row as u32);
                }
            }
            index
        })
    }

    fn index_mut(&mut self) -> &mut FxMap<i64, u32> {
        self.index();
        self.index.get_mut().expect("built above")
    }

    pub fn get(&self, key: i64) -> Option<&Cell> {
        self.index()
            .get(&key)
            .and_then(|&row| self.rows.get(row as usize))
    }

    pub fn has(&self, key: i64) -> bool {
        self.index().contains_key(&key)
    }

    pub fn set(&mut self, key: i64, cell: Cell) {
        let next = self.rows.len() as u32;
        match self.index_mut().entry(key) {
            Entry::Occupied(found) => {
                let row = *found.get() as usize;
                if let Some(known) = self.rows.at(row).as_mut() {
                    known.mode = cell.mode;
                    known.list = cell.list;
                }
            }
            Entry::Vacant(vacant) => {
                vacant.insert(next);
                self.rows.push(cell);
            }
        }
    }

    fn push_new(&mut self, key: i64, cell: Cell) {
        debug_assert!(!self.indexed() || !self.has(key));
        let next = self.rows.len() as u32;
        if let Some(index) = self.index.get_mut() {
            index.insert(key, next);
        }
        self.rows.push(cell);
    }

    pub fn delete(&mut self, key: i64) {
        if let Some(row) = self.index_mut().remove(&key) {
            *self.rows.at(row as usize) = None;
        }
    }

    pub fn values(&self) -> impl Iterator<Item = &Cell> {
        self.rows.iter().flatten()
    }

    pub fn entries(&self) -> impl Iterator<Item = (i64, &Cell)> {
        self.values().map(|cell| (self.key_of(cell), cell))
    }
}

/// Subjects of one kind as cells; `complemented`, every subject of the kind
/// but those.
#[derive(Clone)]
pub struct SubjectSet {
    pub kind: String,
    pub cells: Arc<Cells>,
    pub complemented: bool,
}

impl SubjectSet {
    pub fn empty(space: &Space, kind: &str) -> Done<SubjectSet> {
        Ok(SubjectSet {
            kind: kind.to_string(),
            cells: Arc::new(space.cells(kind)?),
            complemented: false,
        })
    }

    pub fn each_path(
        &self,
        space: &mut Space,
        work: &mut Work,
        visit: &mut dyn FnMut(&mut Work, Vec<i32>) -> Done<()>,
    ) -> Done<()> {
        let kind = self.kind.as_str();
        let mut each_cell = |space: &mut Space, work: &mut Work, cell: &Cell| -> Done<()> {
            for index in space.indices(kind, cell)? {
                let path = space.path_of(kind, cell, index)?;
                work.steps(path.len())?;
                visit(work, path)?;
            }
            Ok(())
        };
        if self.complemented {
            space.all_but(self, work, &mut each_cell)
        } else {
            for cell in self.cells.values() {
                work.one()?;
                each_cell(space, work, cell)?;
            }
            Ok(())
        }
    }

    pub fn universe(space: &Space, kind: &str) -> Done<SubjectSet> {
        Ok(SubjectSet {
            complemented: true,
            ..SubjectSet::empty(space, kind)?
        })
    }

    pub fn plain(&self) -> SubjectSet {
        SubjectSet {
            complemented: false,
            ..self.clone()
        }
    }

    fn flipped(self) -> SubjectSet {
        SubjectSet {
            complemented: true,
            ..self
        }
    }
}

pub struct SetBuilder {
    pub kind: String,
    shape: usize,
    cells: Cells,
    fresh: Fresh,
}

fn bit(bits: &[u64], node: usize) -> bool {
    bits.get(node / 64)
        .is_some_and(|word| word & (1 << (node % 64)) != 0)
}

fn set_bit(bits: &mut Vec<u64>, node: usize, on: bool) {
    if node / 64 >= bits.len() {
        if !on {
            return;
        }
        bits.resize(node / 64 + 1, 0);
    }
    if on {
        bits[node / 64] |= 1 << (node % 64);
    } else {
        bits[node / 64] &= !(1 << (node % 64));
    }
}

// While each anchor's adds come in one run, each end once, no key repeats
// and cells are appended without an index; keys of nodes past the graph can
// meet other anchors'.
#[derive(Default)]
struct Fresh {
    anchor: Option<usize>,
    ended: Vec<u64>,
    ends: Vec<u64>,
    taken: Vec<usize>,
}

impl Fresh {
    fn admits(&mut self, size: usize, paired: bool, a: i32, b: i32) -> bool {
        let node = |at: i32| usize::try_from(at).ok().filter(|&at| at < size);
        let Some(a) = node(a) else {
            return false;
        };
        if self.anchor != Some(a) {
            if let Some(last) = self.anchor {
                set_bit(&mut self.ended, last, true);
            }
            if bit(&self.ended, a) {
                return false;
            }
            for &end in &self.taken {
                set_bit(&mut self.ends, end, false);
            }
            self.taken.clear();
            self.anchor = Some(a);
        } else if !paired {
            return false;
        }
        if paired {
            let Some(b) = node(b).filter(|&b| !bit(&self.ends, b)) else {
                return false;
            };
            set_bit(&mut self.ends, b, true);
            self.taken.push(b);
        }
        true
    }
}

impl SetBuilder {
    pub fn new(space: &Space, kind: &str) -> Done<SetBuilder> {
        let shape = space.shape_at(kind)?;
        Ok(SetBuilder {
            kind: kind.to_string(),
            shape,
            cells: space.cells_by(shape),
            fresh: Fresh::default(),
        })
    }

    pub fn add(&mut self, space: &mut Space, a: i32, b: i32, mode: Mode, list: List) -> Done<()> {
        let key = space.key_by(self.shape, a, b);
        let fresh = Cell { a, b, mode, list };
        let paired = space.shapes[self.shape].paired;
        if !self.cells.indexed() && self.fresh.admits(space.graph.size(), paired, a, b) {
            if let Some(cell) = normal(space, self.shape, fresh)? {
                self.cells.push_new(key, cell);
            }
            return Ok(());
        }
        let cell = match self.cells.get(key) {
            Some(known) => {
                let known = known.clone();
                combine(space, self.shape, &known, &fresh, Operation::Union)?
            }
            None => normal(space, self.shape, fresh)?,
        };
        match cell {
            Some(cell) => self.cells.set(key, cell),
            None => self.cells.delete(key),
        }
        Ok(())
    }

    pub fn done(self, complemented: bool) -> SubjectSet {
        SubjectSet {
            kind: self.kind,
            cells: Arc::new(self.cells),
            complemented,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Operation {
    Union,
    Intersect,
    Except,
}

impl Operation {}

pub struct Space {
    pub spec: Arc<Spec>,
    pub graph: Graph,
    pub index: SubjectIndex,
    shapes: Vec<Shape>,
    shape_index: HashMap<String, usize>,
    // Kinds sharing an anchor share its prefixes.
    prefixes: Vec<FxMap<i32, Arc<Prefixes>>>,
    listers: HashMap<(i32, usize), Arc<Listers>>,
    ranks: HashMap<(i32, usize), FxMap<i32, Ranks>>,
    below: HashMap<(usize, usize), FxMap<i32, Vec<i32>>>,
    pub lifts: Vec<Lift>,
    // Builders ask for one anchor's total once per end.
    recent_total: Option<(usize, i32, usize)>,
}

impl Space {
    pub fn new(spec: Arc<Spec>, graph: Graph) -> Done<Space> {
        let mut shapes = Vec::new();
        let mut anchors = Vec::new();
        for (at, subject) in spec.subjects.iter().enumerate() {
            shapes.push(shape_of(at, subject, &mut anchors)?);
        }
        let shape_index = shapes
            .iter()
            .enumerate()
            .map(|(at, shape)| (shape.kind.clone(), at))
            .collect();
        let mut lifts = lifts_of(&spec, &shapes);
        lifts.extend(naming_lifts(&spec, &shapes));
        let size = graph.size();
        Ok(Space {
            spec,
            graph,
            index: SubjectIndex::new(size),
            shapes,
            shape_index,
            prefixes: vec![FxMap::default(); anchors.len()],
            listers: HashMap::default(),
            ranks: HashMap::default(),
            below: HashMap::default(),
            lifts,
            recent_total: None,
        })
    }

    pub fn shape(&self, kind: &str) -> Done<&Shape> {
        Ok(&self.shapes[self.shape_at(kind)?])
    }

    pub fn shape_by(&self, at: usize) -> &Shape {
        &self.shapes[at]
    }

    pub fn shape_at(&self, kind: &str) -> Done<usize> {
        match self.shape_index.get(kind) {
            Some(&at) => Ok(at),
            None => unanswerable(format!("The spec has no subject kind {kind}")),
        }
    }

    fn levels(&self, kind: &str) -> Done<&[Level]> {
        let subject = self.shape(kind)?.subject;
        Ok(&self.spec.subjects[subject].levels)
    }

    pub fn is_paired(&self, kind: &str) -> Done<bool> {
        Ok(self.shape(kind)?.paired)
    }

    pub fn key(&self, kind: &str, a: i32, b: i32) -> Done<i64> {
        Ok(self.key_by(self.shape_at(kind)?, a, b))
    }

    fn key_by(&self, shape: usize, a: i32, b: i32) -> i64 {
        if self.shapes[shape].paired {
            i64::from(a) * self.graph.size() as i64 + i64::from(b)
        } else {
            i64::from(a)
        }
    }

    pub fn cells(&self, kind: &str) -> Done<Cells> {
        Ok(self.cells_by(self.shape_at(kind)?))
    }

    fn cells_by(&self, shape: usize) -> Cells {
        Cells::new(self.shapes[shape].paired, self.graph.size())
    }

    /// The kind of node a subject kind's cells name as `a`, and as `b`.
    pub fn cell_kinds(&self, kind: &str) -> Done<(i32, i32)> {
        let shape = self.shape(kind)?;
        let levels = self.levels(kind)?;
        let a = levels.get(shape.at).map_or(-1, Level::kind);
        let b = if shape.paired {
            levels.get(shape.at + 1).map_or(-1, Level::kind)
        } else {
            -1
        };
        Ok((a, b))
    }

    pub fn total(&mut self, kind: &str, a: i32) -> Done<usize> {
        self.total_by(self.shape_at(kind)?, a)
    }

    pub fn total_by(&mut self, shape: usize, a: i32) -> Done<usize> {
        let anchor = self.shapes[shape].anchor;
        if let Some((known, at, count)) = self.recent_total
            && known == anchor
            && at == a
        {
            return Ok(count);
        }
        let count = match self.prefixes[anchor].get(&a) {
            Some(known) => known.count,
            None => self.prefixes_by(shape, a)?.count,
        };
        self.recent_total = Some((anchor, a, count));
        Ok(count)
    }

    pub fn count_by(&mut self, shape: usize, cell: &Cell) -> Done<usize> {
        Ok(match cell.mode {
            Mode::All => self.total_by(shape, cell.a)?,
            Mode::Only => cell.list.len(),
            Mode::Except => self.total_by(shape, cell.a)? - cell.list.len(),
        })
    }

    fn listers_of(&mut self, level: &Level, above: &Level) -> Done<Arc<Listers>> {
        let Level::Slot { slot, .. } = *level else {
            return unanswerable("Only slots list a cell anchor");
        };
        let key = (above.kind(), slot);
        if let Some(found) = self.listers.get(&key) {
            return Ok(found.clone());
        }
        let mut found: FxMap<i32, Vec<i32>> = FxMap::default();
        for &parent in self.graph.block(above.kind()) {
            for &child in self.graph.targets(parent, slot)? {
                let parents = found.entry(child).or_default();
                if parents.last() != Some(&parent) {
                    parents.push(parent);
                }
            }
        }
        let found = Arc::new(found);
        self.listers.insert(key, found.clone());
        Ok(found)
    }

    /// Where `child` falls in what `parent` lists in the slot.
    fn rank_in(&mut self, parent_kind: i32, slot: usize, parent: i32, child: i32) -> Done<i32> {
        let by_parent = self.ranks.entry((parent_kind, slot)).or_default();
        if let Entry::Vacant(vacant) = by_parent.entry(parent) {
            let mut ranks = FxMap::default();
            let targets = self.graph.targets(parent, slot)?;
            for (at, &target) in targets.iter().enumerate().rev() {
                ranks.insert(target, at as i32);
            }
            vacant.insert(ranks);
        }
        Ok(by_parent[&parent].get(&child).copied().unwrap_or(-1))
    }

    // Subject order: the first block's nodes, then each one's lists in order.
    fn prefixes_by(&mut self, shape: usize, a: i32) -> Done<Arc<Prefixes>> {
        let Shape {
            anchor,
            at,
            subject,
            ..
        } = self.shapes[shape];
        if let Some(known) = self.prefixes[anchor].get(&a) {
            return Ok(known.clone());
        }
        let spec = self.spec.clone();
        let levels = &spec.subjects[subject].levels;
        let mut rows = self.rows_above(levels, at, a)?;
        rows.sort_by(|x, y| x.1.cmp(&y.1));
        let mut flat = Vec::with_capacity(rows.len() * at);
        for (nodes, _) in &rows {
            flat.extend_from_slice(nodes);
        }
        let found = Arc::new(Prefixes {
            flat,
            width: at,
            count: rows.len(),
            by_last: OnceLock::new(),
        });
        self.prefixes[anchor].insert(a, found.clone());
        Ok(found)
    }

    fn rows_above(
        &mut self,
        levels: &[Level],
        level: usize,
        node: i32,
    ) -> Done<Vec<(Vec<i32>, Vec<i32>)>> {
        let first = levels.first().map(Level::kind);
        let (Some(here), Some(above)) = (
            levels.get(level),
            level.checked_sub(1).and_then(|at| levels.get(at)),
        ) else {
            return Ok(if Some(self.graph.kind_of(node)) == first {
                vec![(Vec::new(), Vec::new())]
            } else {
                Vec::new()
            });
        };
        let before = level.checked_sub(2).and_then(|at| levels.get(at));
        let mut rows = Vec::new();
        let listers = self.listers_of(here, above)?;
        for &parent in listers.get(&node).map_or(&[][..], Vec::as_slice) {
            for (mut nodes, mut ranks) in self.rows_above(levels, level - 1, parent)? {
                let grand = nodes.last().copied().unwrap_or(-1);
                let rank = match (above, before) {
                    (Level::Slot { slot, .. }, Some(before)) => {
                        self.rank_in(before.kind(), *slot, grand, parent)?
                    }
                    _ => parent,
                };
                nodes.push(parent);
                ranks.push(rank);
                rows.push((nodes, ranks));
            }
        }
        Ok(rows)
    }

    pub fn prefix_at(&mut self, kind: &str, a: i32, index: usize) -> Done<Vec<i32>> {
        self.prefix_by(self.shape_at(kind)?, a, index)
    }

    fn prefix_by(&mut self, shape: usize, a: i32, index: usize) -> Done<Vec<i32>> {
        let prefixes = self.prefixes_by(shape, a)?;
        let width = prefixes.width;
        let start = (index * width).min(prefixes.flat.len());
        let end = ((index + 1) * width).min(prefixes.flat.len());
        Ok(prefixes.flat[start..end].to_vec())
    }

    /// How many subjects of `from` lie under the `index`th path of `to` at `a`.
    pub fn count_below(&mut self, from: &str, to: &str, a: i32, index: usize) -> Done<i32> {
        let key = (self.shape_at(from)?, self.shape_at(to)?);
        if !self.below.get(&key).is_some_and(|by| by.contains_key(&a)) {
            let total = self.total(to, a)?;
            self.below
                .entry(key)
                .or_default()
                .insert(a, vec![-1; total]);
        }
        let known = self.below[&key][&a].get(index).copied().unwrap_or(-1);
        if known >= 0 {
            return Ok(known);
        }
        let prefix = self.prefix_at(to, a, index)?;
        let count = if self.shape(from)?.paired {
            self.ends(from, a, &prefix)?.len()
        } else {
            let mut path = prefix;
            path.push(a);
            self.list_below(from, &path)?.len()
        } as i32;
        if let Some(slot) = self
            .below
            .get_mut(&key)
            .and_then(|by| by.get_mut(&a))
            .and_then(|counts| counts.get_mut(index))
        {
            *slot = count;
        }
        Ok(count)
    }

    pub fn list_below(&mut self, kind: &str, prefix: &[i32]) -> Done<List> {
        let spec = self.spec.clone();
        self.index.list_below(&spec, &mut self.graph, kind, prefix)
    }

    /// Subjects ranked at each level by where the level above lists them.
    pub fn in_subject_order(
        &mut self,
        kind: &str,
        paths: Vec<Vec<i32>>,
        work: &mut Work,
    ) -> Done<Vec<Vec<i32>>> {
        let mut ranks: HashMap<Vec<i32>, HashMap<i32, usize>> = HashMap::default();
        let mut ranked = Vec::with_capacity(paths.len());
        for path in paths {
            let mut key = Vec::with_capacity(path.len());
            for (level, node) in path.iter().enumerate() {
                let above = &path[..level];
                work.one()?;
                if !ranks.contains_key(above) {
                    let listed = self.list_below(kind, above)?;
                    work.steps(listed.len())?;
                    work.hold(listed.len() as f64)?;
                    let mut rank = HashMap::default();
                    for (at, &listed) in listed.iter().enumerate() {
                        rank.entry(listed).or_insert(at);
                    }
                    ranks.insert(above.to_vec(), rank);
                }
                match ranks.get(above).and_then(|rank| rank.get(node)) {
                    Some(&at) => key.push(at),
                    None => return error(format!("{kind} lists no subject {path:?}")),
                }
            }
            ranked.push((key, path));
        }
        let count = ranked.len() as f64;
        work.step(count * count.max(1.0).log2())?;
        ranked.sort_unstable();
        Ok(ranked.into_iter().map(|(_, path)| path).collect())
    }

    /// -1 when `prefix` is no path above `a`.
    pub fn prefix_index(&mut self, kind: &str, a: i32, prefix: &[i32]) -> Done<i32> {
        self.prefix_index_by(self.shape_at(kind)?, a, prefix)
    }

    fn prefix_index_by(&mut self, shape: usize, a: i32, prefix: &[i32]) -> Done<i32> {
        let prefixes = self.prefixes_by(shape, a)?;
        let Prefixes {
            flat, width, count, ..
        } = &*prefixes;
        let (width, count) = (*width, *count);
        if width == 0 {
            return Ok(if count > 0 { 0 } else { -1 });
        }
        let by_last = prefixes.by_last.get_or_init(|| {
            let mut by_last: FxMap<i32, Vec<usize>> = FxMap::default();
            for index in 0..count {
                by_last
                    .entry(flat[index * width + width - 1])
                    .or_default()
                    .push(index);
            }
            by_last
        });
        let last = prefix.get(width - 1).copied().unwrap_or(-1);
        for &index in by_last.get(&last).map_or(&[][..], Vec::as_slice) {
            if (0..width - 1)
                .all(|column| prefix.get(column) == Some(&flat[index * width + column]))
            {
                return Ok(index as i32);
            }
        }
        Ok(-1)
    }

    /// The nodes a paired kind's cells pair with `a` under `prefix`.
    pub fn ends(&mut self, kind: &str, a: i32, prefix: &[i32]) -> Done<List> {
        let at = self.shape(kind)?.at;
        let mut path: Vec<i32> = (0..at)
            .map(|column| prefix.get(column).copied().unwrap_or(-1))
            .collect();
        path.push(a);
        self.list_below(kind, &path)
    }

    fn fixed_ends(&mut self, kind: &str, a: i32) -> Done<List> {
        if !self.shape(kind)?.fixed_ends {
            return Err(Fail::Unanswerable(format!(
                "What a {kind} pairs with its anchor depends on the path above it"
            )));
        }
        let prefix = self.prefix_at(kind, a, 0)?;
        self.ends(kind, a, &prefix)
    }

    pub fn indices(&mut self, kind: &str, cell: &Cell) -> Done<Vec<i32>> {
        if cell.mode == Mode::Only {
            return Ok(cell.list.to_vec());
        }
        self.indices_by(self.shape_at(kind)?, cell)
    }

    fn indices_by(&mut self, shape: usize, cell: &Cell) -> Done<Vec<i32>> {
        if cell.mode == Mode::Only {
            return Ok(cell.list.to_vec());
        }
        let all: Vec<i32> = (0..self.total_by(shape, cell.a)? as i32).collect();
        Ok(if cell.mode == Mode::All {
            all
        } else {
            minus(&all, &cell.list)
        })
    }

    pub fn path_of(&mut self, kind: &str, cell: &Cell, index: i32) -> Done<Vec<i32>> {
        self.path_by(self.shape_at(kind)?, cell, index)
    }

    fn path_by(&mut self, shape: usize, cell: &Cell, index: i32) -> Done<Vec<i32>> {
        let mut path = self.prefix_by(shape, cell.a, index.max(0) as usize)?;
        path.push(cell.a);
        if self.shapes[shape].paired {
            path.push(cell.b);
        }
        Ok(path)
    }

    /// The cells of every subject of the set's kind but the set's own.
    pub fn all_but(
        &mut self,
        set: &SubjectSet,
        work: &mut Work,
        visit: &mut dyn FnMut(&mut Space, &mut Work, &Cell) -> Done<()>,
    ) -> Done<()> {
        let kind = set.kind.as_str();
        let shape = self.shape_at(kind)?;
        let paired = self.shapes[shape].paired;
        let (anchor, _) = self.cell_kinds(kind)?;
        for a in self.graph.block(anchor).to_vec() {
            work.one()?;
            if self.total_by(shape, a)? == 0 {
                continue;
            }
            let ends: Vec<i32> = if paired {
                self.fixed_ends(kind, a)?.to_vec()
            } else {
                vec![-1]
            };
            work.steps(ends.len())?;
            for b in ends {
                let own = set.cells.get(self.key_by(shape, a, b));
                let cell = match own {
                    Some(own) => complement(own),
                    None => Cell {
                        a,
                        b,
                        mode: Mode::All,
                        list: no_list(),
                    },
                };
                if let Some(cell) = normal(self, shape, cell)? {
                    visit(self, work, &cell)?;
                }
            }
        }
        Ok(())
    }

    /// The set with its subjects written out.
    pub fn explicit(&mut self, set: &SubjectSet, work: &mut Work) -> Done<SubjectSet> {
        if !set.complemented {
            return Ok(set.clone());
        }
        let mut out = SetBuilder::new(self, &set.kind)?;
        self.all_but(set, work, &mut |space, work, cell| {
            work.step(1.0 + cell.list.len() as f64)?;
            out.add(space, cell.a, cell.b, cell.mode, cell.list.clone())
        })?;
        Ok(out.done(false))
    }

    /// The lifts that take `from` subjects to `to` subjects, shortest first.
    pub fn lift_path(&self, from: &str, to: &str) -> Option<Vec<Lift>> {
        self.lift_path_over(from, to, |lift| matches!(lift.lift, LiftType::End))
            .or_else(|| self.lift_path_over(from, to, |_| true))
    }

    fn lift_path_over(
        &self,
        from: &str,
        to: &str,
        allowed: impl Fn(&Lift) -> bool,
    ) -> Option<Vec<Lift>> {
        let mut pending: VecDeque<(String, Vec<Lift>)> =
            VecDeque::from([(from.to_string(), Vec::new())]);
        let mut seen: FxSet<String> = FxSet::default();
        while let Some((kind, path)) = pending.pop_front() {
            if kind == to {
                return Some(path);
            }
            if !seen.insert(kind.clone()) {
                continue;
            }
            for lift in &self.lifts {
                if lift.from == kind && allowed(lift) {
                    let mut next = path.clone();
                    next.push(lift.clone());
                    pending.push_back((lift.to.clone(), next));
                }
            }
        }
        None
    }

    /// The subject paths one lift makes of a subject path.
    pub fn lifted_paths(&self, lift: &Lift, path: &[i32]) -> Done<Vec<Vec<i32>>> {
        let end = path.last().copied().unwrap_or(-1);
        Ok(match lift.lift {
            LiftType::End => vec![path[..path.len().saturating_sub(1)].to_vec()],
            LiftType::Level => {
                let mut lifted = path[..path.len().saturating_sub(2)].to_vec();
                lifted.push(end);
                vec![lifted]
            }
            LiftType::Reach { slot, kind } => self
                .graph
                .targets(end, slot)?
                .iter()
                .filter(|&&node| self.graph.kind_of(node) == kind)
                .map(|&node| vec![path.first().copied().unwrap_or(-1), node])
                .collect(),
            LiftType::Name { slot, kind } => self
                .graph
                .targets(end, slot)?
                .iter()
                .filter(|&&node| self.graph.kind_of(node) == kind)
                .map(|&node| vec![node])
                .collect(),
        })
    }
}

fn shape_of(at: usize, subject: &Subject, anchors: &mut Vec<String>) -> Done<Shape> {
    let kind = &subject.name;
    let levels = &subject.levels;
    let last = levels.last();
    let paired = matches!(
        last,
        Some(Level::Walk { .. } | Level::Union { .. } | Level::Reach { .. })
    );
    let anchor = levels.len() as i64 - if paired { 2 } else { 1 };
    if anchor < 0 {
        return unanswerable(format!("Subject kind {kind} names no anchor"));
    }
    let anchor = anchor as usize;
    for (depth, level) in levels[..=anchor].iter().enumerate() {
        let fits = if depth == 0 {
            matches!(level, Level::Block { .. })
        } else {
            matches!(level, Level::Slot { .. })
        };
        if !fits {
            return unanswerable(format!(
                "Subject kind {kind} reaches a level above its anchor by no slot"
            ));
        }
    }
    let fixed_ends = !paired
        || matches!(last, Some(Level::Walk { .. }))
        || matches!(last, Some(Level::Union { parts, .. }) if parts.iter().all(|part| matches!(part, UnionPart::Each { .. })))
        || (matches!(last, Some(Level::Reach { .. })) && anchor == 0);
    let keys: Vec<String> = levels[..=anchor]
        .iter()
        .map(|level| level_key(Some(level)).unwrap_or_default())
        .collect();
    let key = keys.join("/");
    let anchor_id = anchors
        .iter()
        .position(|known| *known == key)
        .unwrap_or_else(|| {
            anchors.push(key);
            anchors.len() - 1
        });
    Ok(Shape {
        kind: kind.clone(),
        subject: at,
        paired,
        at: anchor,
        anchor: anchor_id,
        fixed_ends,
    })
}

// A subject names a node of a kind that is a subject on its own when its
// end node's kind has one slot that can hold that kind.
fn naming_lifts(spec: &Spec, shapes: &[Shape]) -> Vec<Lift> {
    let mut lifts = Vec::new();
    for (from_at, from) in shapes.iter().enumerate() {
        let levels = &spec.subjects[from.subject].levels;
        let end = levels.last().map_or(-1, Level::kind);
        let kind = spec.kind(end);
        for (to_at, to) in shapes.iter().enumerate() {
            let target = &spec.subjects[to.subject].levels;
            let (Some(Level::Block { kind: only }), Some(kind)) = (target.first(), kind) else {
                continue;
            };
            if to_at == from_at || target.len() > 1 {
                continue;
            }
            let mut roles: Vec<&str> = Vec::new();
            for form in &kind.forms {
                for slot in &form.slots {
                    if slot.target_kind == *only && !roles.contains(&slot.role.as_str()) {
                        roles.push(&slot.role);
                    }
                }
            }
            if let [role] = roles[..] {
                lifts.push(Lift {
                    lift: LiftType::Name {
                        slot: kind
                            .roles
                            .iter()
                            .position(|each| each == role)
                            .unwrap_or(usize::MAX),
                        kind: *only,
                    },
                    from: from.kind.clone(),
                    to: to.kind.clone(),
                });
            }
        }
    }
    lifts
}

fn lifts_of(spec: &Spec, shapes: &[Shape]) -> Vec<Lift> {
    let mut lifts = Vec::new();
    for (from_at, from) in shapes.iter().enumerate() {
        let levels = &spec.subjects[from.subject].levels;
        let last = levels.last();
        for (to_at, to) in shapes.iter().enumerate() {
            if to_at == from_at {
                continue;
            }
            let target = &spec.subjects[to.subject].levels;
            let tail = target.last();
            let lift = |lift| Lift {
                lift,
                from: from.kind.clone(),
                to: to.kind.clone(),
            };
            if same_levels(but_last(levels, 1), target) {
                lifts.push(lift(LiftType::End));
                continue;
            }
            let skipped = levels.len().checked_sub(2).and_then(|at| levels.get(at));
            if let (Some(Level::Walk { walk, .. }), Some(Level::Slot { slot: skipped, .. }), Some(Level::Union { parts, .. })) =
                (last, skipped, tail)
                && target.len() + 1 == levels.len()
                && same_levels(but_last(levels, 2), but_last(target, 1))
                && parts.iter().any(|part| {
                    matches!(part, UnionPart::Each { each, walk: named } if each == skipped && named == walk)
                })
            {
                lifts.push(lift(LiftType::Level));
                continue;
            }
            let (
                Some(Level::Walk { walk, .. }),
                Some(Level::Reach {
                    roots,
                    step,
                    reached,
                    kind,
                    ..
                }),
            ) = (last, tail)
            else {
                continue;
            };
            let Some(walk) = spec.walk(walk) else {
                continue;
            };
            let inner = if levels.len() > 2 {
                &levels[1..levels.len() - 1]
            } else {
                &[][..]
            };
            if target.len() == 2
                && level_key(target.first()) == level_key(levels.first())
                && *step == walk.step
                && inner
                    .iter()
                    .all(|level| matches!(level, Level::Slot { .. }))
            {
                let slots: Vec<usize> = inner
                    .iter()
                    .filter_map(|level| match level {
                        Level::Slot { slot, .. } => Some(*slot),
                        _ => None,
                    })
                    .collect();
                let with = |tail: &[usize]| [slots.as_slice(), tail].concat();
                let rooted = has_path(roots, &with(&[walk.roots]))
                    && walk
                        .rewrite
                        .is_none_or(|rewrite| has_path(roots, &with(&[rewrite.slot, rewrite.to])));
                if rooted {
                    lifts.push(lift(LiftType::Reach {
                        slot: *reached,
                        kind: *kind,
                    }));
                }
            }
        }
    }
    lifts
}

fn normal(space: &mut Space, shape: usize, cell: Cell) -> Done<Option<Cell>> {
    let total = space.total_by(shape, cell.a)?;
    let all = |cell: Cell| Cell {
        mode: Mode::All,
        list: no_list(),
        ..cell
    };
    Ok(match cell.mode {
        Mode::Only if cell.list.is_empty() => None,
        Mode::Only if cell.list.len() >= total => Some(all(cell)),
        Mode::Except if cell.list.is_empty() => Some(all(cell)),
        Mode::Except if cell.list.len() >= total => None,
        Mode::All if total == 0 => None,
        _ => Some(cell),
    })
}

fn complement(cell: &Cell) -> Cell {
    let mut cell = cell.clone();
    match cell.mode {
        Mode::All => {
            cell.mode = Mode::Only;
            cell.list = no_list();
        }
        Mode::Only => cell.mode = Mode::Except,
        Mode::Except => cell.mode = Mode::Only,
    }
    cell
}

pub fn covers(cell: &Cell, index: i32) -> bool {
    if cell.mode == Mode::All {
        return true;
    }
    let listed = cell.list.contains(&index);
    if cell.mode == Mode::Only {
        listed
    } else {
        !listed
    }
}

fn combine(
    space: &mut Space,
    shape: usize,
    x: &Cell,
    y: &Cell,
    operation: Operation,
) -> Done<Option<Cell>> {
    if operation == Operation::Except {
        return combine(space, shape, x, &complement(y), Operation::Intersect);
    }
    let (a, b) = (x.a, x.b);
    let mut made = |mode: Mode, list: Vec<i32>| {
        normal(
            space,
            shape,
            Cell {
                a,
                b,
                mode,
                list: list.into(),
            },
        )
    };
    let only = if x.mode == Mode::Only { x } else { y };
    let except = if x.mode == Mode::Except { x } else { y };
    if operation == Operation::Union {
        if x.mode == Mode::All || y.mode == Mode::All {
            return made(Mode::All, Vec::new());
        }
        if x.mode == Mode::Only && y.mode == Mode::Only {
            return made(Mode::Only, union(&x.list, &y.list));
        }
        if x.mode == Mode::Except && y.mode == Mode::Except {
            return made(Mode::Except, intersect(&x.list, &y.list));
        }
        return made(Mode::Except, minus(&except.list, &only.list));
    }
    if x.mode == Mode::All {
        return made(y.mode, y.list.to_vec());
    }
    if y.mode == Mode::All {
        return made(x.mode, x.list.to_vec());
    }
    if x.mode == Mode::Only && y.mode == Mode::Only {
        return made(Mode::Only, intersect(&x.list, &y.list));
    }
    if x.mode == Mode::Except && y.mode == Mode::Except {
        return made(Mode::Except, union(&x.list, &y.list));
    }
    made(Mode::Only, minus(&only.list, &except.list))
}

pub fn combine_sets(
    space: &mut Space,
    x: &SubjectSet,
    y: &SubjectSet,
    operation: Operation,
    work: &mut Work,
) -> Done<SubjectSet> {
    if x.kind != y.kind {
        return unanswerable(format!(
            "Cannot combine {} subjects with {} subjects",
            x.kind, y.kind
        ));
    }
    if !x.complemented && !y.complemented {
        return combine_cells(space, x, y, operation, work);
    }
    let (a, b) = (x.plain(), y.plain());
    let both = x.complemented && y.complemented;
    use Operation::*;
    Ok(match operation {
        Union => if both {
            combine_cells(space, &a, &b, Intersect, work)?
        } else if x.complemented {
            combine_cells(space, &a, &b, Except, work)?
        } else {
            combine_cells(space, &b, &a, Except, work)?
        }
        .flipped(),
        Intersect => {
            if both {
                combine_cells(space, &a, &b, Union, work)?.flipped()
            } else if x.complemented {
                combine_cells(space, &b, &a, Except, work)?
            } else {
                combine_cells(space, &a, &b, Except, work)?
            }
        }
        Except => {
            if both {
                combine_cells(space, &b, &a, Except, work)?
            } else if x.complemented {
                combine_cells(space, &a, &b, Union, work)?.flipped()
            } else {
                combine_cells(space, &a, &b, Intersect, work)?
            }
        }
    })
}

fn combine_cells(
    space: &mut Space,
    x: &SubjectSet,
    y: &SubjectSet,
    operation: Operation,
    work: &mut Work,
) -> Done<SubjectSet> {
    let shape = space.shape_at(&x.kind)?;
    let mut cells = space.cells_by(shape);
    for (key, cell) in x.cells.entries() {
        work.step(1.0 + cell.list.len() as f64)?;
        let Some(other) = y.cells.get(key) else {
            if operation != Operation::Intersect {
                cells.push_new(key, cell.clone());
            }
            continue;
        };
        if let Some(made) = combine(space, shape, cell, other, operation)? {
            cells.push_new(key, made);
        }
    }
    if operation == Operation::Union {
        for (key, cell) in y.cells.entries() {
            work.one()?;
            if !x.cells.has(key) {
                cells.push_new(key, cell.clone());
            }
        }
    }
    Ok(SubjectSet {
        kind: x.kind.clone(),
        cells: Arc::new(cells),
        complemented: false,
    })
}

/// The nodes that list `a` in the anchor's own slot, a level up.
fn parents_of(space: &mut Space, kind: &str, a: i32) -> Done<Vec<i32>> {
    let shape = space.shape_at(kind)?;
    let at = space.shapes[shape].at;
    let prefixes = space.prefixes_by(shape, a)?;
    let mut found = Vec::with_capacity(prefixes.count);
    for index in 0..prefixes.count {
        let column = (index * prefixes.width + at) as i64 - 1;
        found.push(
            usize::try_from(column)
                .ok()
                .and_then(|column| prefixes.flat.get(column))
                .copied()
                .unwrap_or(-1),
        );
    }
    Ok(sorted_unique(found))
}

type FanOut<'a> = &'a dyn Fn(&mut Space, &Cell) -> Done<Vec<(i32, i32)>>;

// Each source prefix names one target cell and prefix; ALL maps to ALL over
// every parent, as every target prefix comes from one source prefix.
fn lift_by_paths(
    space: &mut Space,
    set: &SubjectSet,
    lift: &Lift,
    fan_out: Option<FanOut>,
    work: &mut Work,
) -> Done<SubjectSet> {
    let mut out = SetBuilder::new(space, &lift.to)?;
    let from = space.shape_at(&set.kind)?;
    let to = out.shape;
    let (at, paired) = {
        let shape = &space.shapes[to];
        (shape.at, shape.paired)
    };
    for cell in set.cells.values() {
        if let (Mode::All, Some(fan_out)) = (cell.mode, fan_out) {
            for (a, b) in fan_out(space, cell)? {
                work.one()?;
                out.add(space, a, b, Mode::All, no_list())?;
            }
            continue;
        }
        let indices = space.indices_by(from, cell)?;
        work.step(indices.len() as f64)?;
        let mut by_target: Vec<(i32, i32, Vec<i32>)> = Vec::new();
        let mut keys: FxMap<i64, usize> = FxMap::default();
        for index in indices {
            let path = space.path_by(from, cell, index)?;
            for lifted in space.lifted_paths(lift, &path)? {
                let a = lifted.get(at).copied().unwrap_or(-1);
                let b = if paired {
                    lifted.get(at + 1).copied().unwrap_or(-1)
                } else {
                    -1
                };
                let key = space.key_by(to, a, b);
                let entry = *keys.entry(key).or_insert_with(|| {
                    by_target.push((a, b, Vec::new()));
                    by_target.len() - 1
                });
                let prefix_index = space.prefix_index_by(to, a, &lifted[..at.min(lifted.len())])?;
                by_target[entry].2.push(prefix_index);
            }
        }
        for (a, b, list) in by_target {
            let list = sorted_unique(list.into_iter().filter(|&index| index >= 0));
            out.add(space, a, b, Mode::Only, list.into())?;
        }
    }
    Ok(out.done(false))
}

// A target is in the lift of all but A unless every subject under it is in
// A, so the lift is all but the targets A covers, found by counting A under
// each.
fn lift_complement(
    space: &mut Space,
    set: &SubjectSet,
    lift: &Lift,
    work: &mut Work,
) -> Done<SubjectSet> {
    if !matches!(lift.lift, LiftType::End) {
        return unanswerable(format!(
            "Lifting every {} but some to {}",
            set.kind, lift.to
        ));
    }
    let same_anchor = space.shape(&set.kind)?.paired;
    let mut order: Vec<i32> = Vec::new();
    let mut tallies: FxMap<i32, (usize, FxMap<i32, usize>)> = FxMap::default();
    fn tally<'a>(
        tallies: &'a mut FxMap<i32, (usize, FxMap<i32, usize>)>,
        order: &mut Vec<i32>,
        target: i32,
    ) -> &'a mut (usize, FxMap<i32, usize>) {
        tallies.entry(target).or_insert_with(|| {
            order.push(target);
            (0, FxMap::default())
        })
    }
    for cell in set.cells.values() {
        if cell.mode == Mode::All {
            let owners = if same_anchor {
                vec![cell.a]
            } else {
                parents_of(space, &set.kind, cell.a)?
            };
            work.step(owners.len() as f64)?;
            for owner in owners {
                tally(&mut tallies, &mut order, owner).0 += 1;
            }
            continue;
        }
        let indices = space.indices(&set.kind, cell)?;
        work.step(indices.len() as f64)?;
        for index in indices {
            let prefix = space.prefix_at(&set.kind, cell.a, index.max(0) as usize)?;
            let target = if same_anchor {
                cell.a
            } else {
                prefix.last().copied().unwrap_or(-1)
            };
            let at = if same_anchor {
                index
            } else {
                space.prefix_index(&lift.to, target, &prefix[..prefix.len().saturating_sub(1)])?
            };
            *tally(&mut tallies, &mut order, target)
                .1
                .entry(at)
                .or_insert(0) += 1;
        }
    }
    let mut covered = SetBuilder::new(space, &lift.to)?;
    for &target in &order {
        let (all, at) = &tallies[&target];
        let total = space.total(&lift.to, target)?;
        work.step(total as f64)?;
        let mut full = Vec::new();
        for index in 0..total {
            let have = all + at.get(&(index as i32)).copied().unwrap_or(0);
            if have as i64 >= i64::from(space.count_below(&set.kind, &lift.to, target, index)?) {
                full.push(index as i32);
            }
        }
        covered.add(space, target, -1, Mode::Only, full.into())?;
    }
    let (kind, _) = space.cell_kinds(&lift.to)?;
    for target in space.graph.block(kind).to_vec() {
        work.one()?;
        if !tallies.contains_key(&target)
            && space.total(&lift.to, target)? > 0
            && space.count_below(&set.kind, &lift.to, target, 0)? == 0
        {
            covered.add(space, target, -1, Mode::All, no_list())?;
        }
    }
    Ok(covered.done(true))
}

pub fn lift(space: &mut Space, set: &SubjectSet, step: &Lift, work: &mut Work) -> Done<SubjectSet> {
    if set.complemented {
        return lift_complement(space, set, step, work);
    }
    let paired = space.shape(&set.kind)?.paired;
    let kind = set.kind.clone();
    match step.lift {
        LiftType::End => {
            if paired {
                let mut out = SetBuilder::new(space, &step.to)?;
                for cell in set.cells.values() {
                    work.step(1.0 + cell.list.len() as f64)?;
                    out.add(space, cell.a, -1, cell.mode, cell.list.clone())?;
                }
                return Ok(out.done(false));
            }
            let fan: FanOut = &|space, cell| {
                Ok(parents_of(space, &kind, cell.a)?
                    .into_iter()
                    .map(|a| (a, -1))
                    .collect())
            };
            lift_by_paths(space, set, step, Some(fan), work)
        }
        LiftType::Level => {
            let fan: FanOut = &|space, cell| {
                Ok(parents_of(space, &kind, cell.a)?
                    .into_iter()
                    .map(|a| (a, cell.b))
                    .collect())
            };
            lift_by_paths(space, set, step, Some(fan), work)
        }
        LiftType::Reach { .. } | LiftType::Name { .. } => {
            lift_by_paths(space, set, step, None, work)
        }
    }
}

pub fn lift_to(space: &mut Space, set: &SubjectSet, to: &str, work: &mut Work) -> Done<SubjectSet> {
    let Some(path) = space.lift_path(&set.kind, to) else {
        return unanswerable(format!("No lift takes {} subjects to {to}", set.kind));
    };
    let mut lifted = set.clone();
    for step in &path {
        lifted = lift(space, &lifted, step, work)?;
    }
    Ok(lifted)
}

/// The subject kinds one level below `kind`, by the lift that undoes them.
pub fn lowerings(space: &Space, kind: &str) -> Vec<String> {
    space
        .lifts
        .iter()
        .filter(|lift| matches!(lift.lift, LiftType::End) && lift.to == kind)
        .map(|lift| lift.from.clone())
        .collect()
}

/// The subjects one level below a set's: each cell's list in the next slot,
/// or what a walk reaches from it; `passed` hears each anchor walked.
pub fn lower_one(
    space: &mut Space,
    set: &SubjectSet,
    to: &str,
    work: &mut Work,
    passed: &mut dyn FnMut(i32),
) -> Done<SubjectSet> {
    if set.complemented {
        return unanswerable("Lowering a complemented set cell by cell");
    }
    if !lowerings(space, &set.kind).iter().any(|kind| kind == to) {
        return unanswerable(format!("{to} is no level below {}", set.kind));
    }
    let mut out = SetBuilder::new(space, to)?;
    let from = space.shape_at(&set.kind)?;
    let below = out.shape;
    if space.shapes[below].paired {
        if !space.shapes[below].fixed_ends {
            return unanswerable(format!(
                "What a {to} pairs with its anchor depends on the path above it"
            ));
        }
        for cell in set.cells.values() {
            passed(cell.a);
            let prefix = space.prefix_by(from, cell.a, 0)?;
            let ends = space.ends(to, cell.a, &prefix)?;
            work.step(ends.len() as f64)?;
            for &end in ends.iter() {
                out.add(space, cell.a, end, cell.mode, cell.list.clone())?;
            }
        }
        return Ok(out.done(false));
    }
    for cell in set.cells.values() {
        let indices = space.indices_by(from, cell)?;
        let mut prefixes = Vec::with_capacity(indices.len());
        for &index in &indices {
            let mut prefix = space.prefix_by(from, cell.a, index.max(0) as usize)?;
            prefix.push(cell.a);
            prefixes.push(prefix);
        }
        let first = prefixes.first().cloned().unwrap_or_else(|| vec![cell.a]);
        for &child in space.list_below(to, &first)?.iter() {
            work.step(1.0 + indices.len() as f64)?;
            let mut list = Vec::with_capacity(prefixes.len());
            for prefix in &prefixes {
                list.push(space.prefix_index_by(below, child, prefix)?);
            }
            let list = sorted_unique(list.into_iter().filter(|&index| index >= 0));
            out.add(space, child, -1, Mode::Only, list.into())?;
        }
    }
    Ok(out.done(false))
}

pub fn lower_to(
    space: &mut Space,
    set: &SubjectSet,
    to: &str,
    work: &mut Work,
    passed: &mut dyn FnMut(i32),
) -> Done<SubjectSet> {
    let path = space.lift_path(to, &set.kind);
    let Some(path) = path.filter(|path| path.iter().all(|step| matches!(step.lift, LiftType::End)))
    else {
        return unanswerable(format!("{to} subjects are not below {}", set.kind));
    };
    let mut lowered = set.clone();
    for step in path.iter().rev() {
        lowered = lower_one(space, &lowered, &step.from, work, passed)?;
    }
    Ok(lowered)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{
        CHUNK, Cell, Cells, List, Mode, SetBuilder, Space, SubjectSet, no_list, sorted_nodes,
        sorted_unique,
    };
    use crate::graph::records::Records;
    use crate::graph::spec::Spec;
    use crate::overlay::subject_graph::Graph;

    const SPEC: &str = r#"{
        "typeMember": "type",
        "rules": { "record": "R1", "form": "R2", "member": "R3" },
        "kinds": [{
            "index": 0, "name": "item", "strings": [], "flagNames": [], "roles": ["next"],
            "forms": [{
                "index": 0, "name": "item",
                "slots": [{ "role": "next", "name": "next", "arity": "set", "targetKind": 0 }],
                "flags": [], "parse": [{ "slot": 0 }], "required": [], "allowed": ["type", "next"]
            }],
            "defaultForm": 0, "discriminators": []
        }],
        "walks": [{
            "name": "onward", "from": 0, "roots": 0, "step": 0, "node": 0,
            "rewrite": null, "cross": null, "unresolved": null
        }],
        "subjects": [
            { "name": "item", "levels": [{ "type": "block", "kind": 0 }], "keys": [""] },
            {
                "name": "reached",
                "levels": [{ "type": "block", "kind": 0 }, { "type": "walk", "walk": "onward", "kind": 0 }],
                "keys": ["", ""]
            }
        ]
    }"#;

    fn cells(set: &SubjectSet) -> Vec<(i64, i32, i32, Mode, Vec<i32>)> {
        set.cells
            .entries()
            .map(|(key, cell)| (key, cell.a, cell.b, cell.mode, cell.list.to_vec()))
            .collect()
    }

    #[test]
    fn appends_without_an_index_only_what_add_with_one_keeps() {
        let spec = Arc::new(Spec::parse(SPEC).unwrap());
        let document = br#"[{ "type": "header" }, { "type": "item", "next": [2] }, { "type": "item" }, { "type": "item" }]"#;
        let records = Arc::new(Records::parse(&spec, document).unwrap());
        let mut space = Space::new(spec.clone(), Graph::new(&spec, records)).unwrap();
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = |bound: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % bound
        };
        let lists: [&[i32]; 3] = [&[], &[0], &[1]];
        let mut unindexed = 0;
        for kind in ["item", "reached"] {
            for _ in 0..2000 {
                let mut appended = SetBuilder::new(&space, kind).unwrap();
                let mut indexed = SetBuilder::new(&space, kind).unwrap();
                indexed.cells.has(0);
                let mut a = 1;
                for _ in 0..next(12) {
                    if next(4) == 0 {
                        a = next(6) as i32 - 1;
                    }
                    let b = next(8) as i32 - 2;
                    let mode = [Mode::All, Mode::Only, Mode::Except][next(3) as usize];
                    let list: List = lists[next(3) as usize].into();
                    appended.add(&mut space, a, b, mode, list.clone()).unwrap();
                    indexed.add(&mut space, a, b, mode, list).unwrap();
                }
                unindexed += usize::from(!appended.cells.indexed());
                assert_eq!(cells(&appended.done(false)), cells(&indexed.done(false)));
            }
        }
        assert!(unindexed > 0);
    }

    #[test]
    fn keeps_cells_in_order_across_chunks() {
        let cell = |a: i32| Cell {
            a,
            b: -1,
            mode: Mode::All,
            list: no_list(),
        };
        let mut cells = Cells::new(false, 0);
        let count = 2 * CHUNK as i32 + 3;
        for a in 0..count {
            cells.push_new(a.into(), cell(a));
        }
        cells.delete(CHUNK as i64);
        cells.set(
            1,
            Cell {
                mode: Mode::Only,
                ..cell(1)
            },
        );
        cells.set(count.into(), cell(count));
        let kept: Vec<i32> = cells.values().map(|cell| cell.a).collect();
        let expected: Vec<i32> = (0..=count).filter(|&a| a != CHUNK as i32).collect();
        assert_eq!(kept, expected);
        assert!(cells.get(CHUNK as i64).is_none());
        assert_eq!(
            cells.get(CHUNK as i64 + 1).map(|cell| cell.a),
            Some(CHUNK as i32 + 1)
        );
        assert_eq!(cells.get(1).map(|cell| cell.mode), Some(Mode::Only));
    }

    #[test]
    fn sorts_nodes_as_sorted_unique_does() {
        let values = [5, -3, 300, 5, 0, 63, 64, 127, -1, 299, 300, 1000, 2, -3];
        for size in [0, 64, 128, 1000, 4096] {
            let many: Vec<i32> = values.iter().copied().cycle().take(200).collect();
            for input in [&values[..], &many[..]] {
                assert_eq!(
                    sorted_nodes(input.iter().copied(), size),
                    sorted_unique(input.iter().copied())
                );
            }
        }
    }
}
