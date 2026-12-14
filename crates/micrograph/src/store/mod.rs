use std::iter;
use std::sync::{Arc, Weak};

use crate::build::{Builder, Mark};
use crate::graph::records::Records;
use crate::graph::unknown::UnknownParts;
use crate::memory::{Drawn, Memory, Share};
use crate::spec::Spec;
use crate::util::bytes::{HeapBytes, shared_bytes};
use crate::work::{Done, error};

mod compose;
mod number;
mod prefix;
mod read;
#[cfg(test)]
mod tests;
mod write;

pub use compose::Reached;
pub use prefix::Prefix;
pub use read::ReadDocument;
pub use write::Pieces;

/// A kind's nodes in their block's order.
#[derive(Clone, Debug)]
pub enum Table {
    Nodes(Vec<i32>),
    /// The nodes from `first` on, each at its own position.
    Run {
        first: i32,
        len: usize,
    },
}

impl Table {
    pub fn len(&self) -> usize {
        match self {
            Table::Nodes(nodes) => nodes.len(),
            Table::Run { len, .. } => *len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, at: usize) -> Option<i32> {
        match self {
            Table::Nodes(nodes) => nodes.get(at).copied(),
            Table::Run { first, len } => (at < *len).then(|| first + at as i32),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = i32> + '_ {
        let (nodes, run): (&[i32], _) = match self {
            Table::Nodes(nodes) => (nodes, 0..0),
            Table::Run { first, len } => (&[], *first..first + *len as i32),
        };
        nodes.iter().copied().chain(run)
    }
}

impl PartialEq for Table {
    fn eq(&self, other: &Table) -> bool {
        self.iter().eq(other.iter())
    }
}

impl HeapBytes for Table {
    fn heap_bytes(&self) -> usize {
        match self {
            Table::Nodes(nodes) => nodes.heap_bytes(),
            Table::Run { .. } => 0,
        }
    }
}

/// Where each node falls in the document a store writes: its block's kind's
/// table, in order, and its position across the node blocks.
pub struct Numbering {
    pub tables: Vec<Table>,
    // Empty where each node is its own position, as in a document the store loaded.
    positions: Vec<i32>,
    size: usize,
    starts: Vec<usize>,
    pub(crate) share: Share,
}

impl Numbering {
    /// Draws what it holds unless it drew already, refused if the engine has no room.
    pub fn draw(self: &Arc<Self>, memory: &Arc<Memory>, operator: &str) -> Done<()> {
        self.share.draw(memory, operator, shared_bytes(self))
    }

    fn new(spec: &Spec, tables: Vec<Vec<i32>>, size: usize) -> Done<Numbering> {
        let counts: Vec<usize> = tables.iter().map(Vec::len).collect();
        let runs = Numbering::in_blocks(spec, &counts);
        let own = |(nodes, run): (&Vec<i32>, &Table)| nodes.iter().copied().eq(run.iter());
        if runs.size == size && tables.iter().zip(&runs.tables).all(own) {
            return Ok(runs);
        }
        let mut positions = vec![-1; size];
        for &kind in &spec.blocks {
            let start = runs.starts[kind as usize];
            for (at, &node) in tables[kind as usize].iter().enumerate() {
                if positions[node as usize] != -1 {
                    return error(format!("Node {node} has two positions"));
                }
                positions[node as usize] = (start + at) as i32;
            }
        }
        Ok(Numbering {
            tables: tables.into_iter().map(Table::Nodes).collect(),
            positions,
            size,
            starts: runs.starts,
            share: Share::default(),
        })
    }

    /// Each node at its own position, `counts` by kind in the blocks' order (§3).
    fn in_blocks(spec: &Spec, counts: &[usize]) -> Numbering {
        let mut tables = vec![Table::Run { first: 0, len: 0 }; spec.kinds.len()];
        let mut starts = vec![0; spec.kinds.len()];
        let mut start = 0;
        for &kind in &spec.blocks {
            let len = counts[kind as usize];
            starts[kind as usize] = start;
            tables[kind as usize] = Table::Run {
                first: start as i32,
                len,
            };
            start += len;
        }
        Numbering {
            tables,
            positions: Vec::new(),
            size: start,
            starts,
            share: Share::default(),
        }
    }

    /// The position of the first node of `kind`'s block.
    pub fn start(&self, kind: usize) -> usize {
        self.starts[kind]
    }

    pub fn position(&self, node: i32) -> Option<usize> {
        let node = usize::try_from(node)
            .ok()
            .filter(|&node| node < self.size)?;
        if self.positions.is_empty() {
            return Some(node);
        }
        usize::try_from(self.positions[node]).ok()
    }

    /// The positions of `nodes`, into `into`; false where one has none.
    pub fn positions_of(&self, nodes: impl IntoIterator<Item = i32>, into: &mut Vec<i32>) -> bool {
        into.clear();
        for node in nodes {
            let Some(at) = self.position(node) else {
                return false;
            };
            into.push(at as i32);
        }
        true
    }

    pub fn node(&self, spec: &Spec, position: usize) -> Option<i32> {
        let kind = spec
            .blocks
            .iter()
            .rev()
            .find(|&&kind| self.starts[kind as usize] <= position)?;
        let table = &self.tables[*kind as usize];
        table.get(position - self.starts[*kind as usize])
    }

    /// The nodes in position order.
    pub fn order<'n>(&'n self, spec: &'n Spec) -> impl Iterator<Item = i32> + 'n {
        spec.blocks
            .iter()
            .flat_map(|&kind| self.tables[kind as usize].iter())
    }
}

impl HeapBytes for Numbering {
    fn heap_bytes(&self) -> usize {
        self.tables.heap_bytes() + self.positions.heap_bytes() + self.starts.heap_bytes()
    }
}

/// A mark, the numbering kept for §6, and the records a write starts from
/// while others share them: the write changes a copy, which an undo drops
/// for them.
pub struct Undo {
    mark: StoreMark,
    canonical: Option<Arc<Numbering>>,
    shared: Option<Weak<Records>>,
}

/// What a store held, to roll back to.
pub struct StoreMark {
    builder: Mark,
    read: Option<Arc<Numbering>>,
    unknown: UnknownParts,
}

impl StoreMark {
    pub fn size(&self) -> usize {
        self.builder.size
    }

    pub fn strings(&self) -> usize {
        self.builder.strings
    }
}

/// Nodes by identity, numbered and written as a micrograph (§3, §6).
pub struct Store {
    builder: Builder,
    // The numbering of the document loaded, until the store changes.
    read: Option<Arc<Numbering>>,
    // §6's numbering, once found: `read` when the document loaded is in that order.
    canonical: Option<Arc<Numbering>>,
    // The size each roll-back that dropped nodes left.
    cuts: Vec<usize>,
    unknown: UnknownParts,
    // What it holds apart from what it may share with engines.
    own: Drawn,
}

impl Store {
    /// A store drawing on the process's memory (`Memory::engine`).
    pub fn new(spec: Arc<Spec>) -> Self {
        Store::drawing(spec, Memory::engine())
    }

    pub fn drawing(spec: Arc<Spec>, memory: &Arc<Memory>) -> Self {
        Store {
            builder: Builder::new(spec),
            read: None,
            canonical: None,
            cuts: Vec::new(),
            unknown: UnknownParts::default(),
            own: memory.none(),
        }
    }

    /// What of the document it loaded the spec does not know, which a rewrite would drop (E8).
    pub fn unknown(&self) -> &UnknownParts {
        &self.unknown
    }

    /// Refuses a rewrite that would drop what it holds and does not know (E8).
    pub fn refuse_unknown(&self) -> Done<()> {
        match self.unknown.refusal(&self.spec().rules.unknown) {
            Some(fail) => Err(fail),
            None => Ok(()),
        }
    }

    /// Takes what `loaded` loaded, into an empty store.
    pub fn take_loaded(&mut self, loaded: Store) -> Done<()> {
        if self.size() > 0 {
            return error("Only an empty store loads a written document");
        }
        if !Arc::ptr_eq(loaded.shared_spec(), self.shared_spec()) {
            return error("A store takes what a store of its own spec loaded");
        }
        self.builder = loaded.builder;
        self.read = loaded.read;
        self.canonical = loaded.canonical;
        self.unknown = loaded.unknown;
        Ok(())
    }

    /// Whether the first `size` nodes are as they were after `cuts` roll-backs.
    pub fn intact(&self, cuts: usize, size: usize) -> bool {
        size <= self.size()
            && self
                .cuts
                .get(cuts..)
                .is_some_and(|later| later.iter().all(|&cut| cut >= size))
    }

    pub fn spec(&self) -> &Spec {
        self.builder.spec()
    }

    /// The bytes its nodes, their index and the numberings it keeps hold.
    pub fn held_bytes(&self) -> usize {
        let canonical = match (&self.read, &self.canonical) {
            (Some(read), Some(canonical)) if Arc::ptr_eq(read, canonical) => 0,
            (_, canonical) => canonical.as_ref().map_or(0, shared_bytes),
        };
        self.builder.heap_bytes() + self.read.as_ref().map_or(0, shared_bytes) + canonical
    }

    /// Draws exactly what it holds, made already: what it may share with
    /// engines through their shares. Writes leave this to their caller.
    pub fn settle(&mut self) {
        let memory = self.own.memory();
        for (share, bytes) in self.shares() {
            share.settle(memory, bytes);
        }
        let own = self.builder.own_bytes();
        self.own.settle(own);
    }

    /// Where a write may be undone to.
    pub fn undo_point(&self) -> Undo {
        let rows = self.builder.shared_records();
        Undo {
            mark: self.mark(),
            canonical: self.canonical.clone(),
            shared: (Arc::strong_count(rows) > 1).then(|| Arc::downgrade(rows)),
        }
    }

    /// Draws what a write that grew it holds, first from what `working`
    /// drew; where the engine has no room for its growth since `undo`,
    /// undoes the write instead and is refused.
    pub fn draw_since(&mut self, undo: Undo, operator: &str, working: &mut Drawn) -> Done<()> {
        let Err(short) = self.draw(operator, working) else {
            return Ok(());
        };
        let builder = undo.mark.builder;
        self.restore(undo.mark);
        self.canonical = undo.canonical;
        match undo.shared.and_then(|rows| rows.upgrade()) {
            Some(rows) => self.builder.restore_rows(rows),
            None => self.builder.shrink_to_fit(),
        }
        self.builder.unindex_since(builder);
        self.settle();
        Err(short)
    }

    /// After a write that failed and left it as it was, drops the copy of
    /// shared records the write made.
    pub fn failed(&mut self, undo: Undo) {
        if let Some(rows) = undo.shared.and_then(|rows| rows.upgrade()) {
            self.builder.restore_rows(rows);
        }
        self.settle();
    }

    fn draw(&mut self, operator: &str, working: &mut Drawn) -> Done<()> {
        let memory = self.own.memory();
        for (share, bytes) in self.shares() {
            share.resize_from(memory, operator, bytes, working)?;
        }
        let own = self.builder.own_bytes();
        self.own.resize_from(operator, own, working)
    }

    fn shares(&self) -> impl Iterator<Item = (&Share, usize)> {
        let rows = self.builder.shared_records();
        let numberings = self.read.iter().chain(&self.canonical);
        iter::once((&rows.share, shared_bytes(rows)))
            .chain(numberings.map(|numbering| (&numbering.share, shared_bytes(numbering))))
    }

    /// How many roll-backs dropped nodes.
    pub fn cuts(&self) -> usize {
        self.cuts.len()
    }

    pub fn shared_spec(&self) -> &Arc<Spec> {
        self.builder.shared_spec()
    }

    pub fn size(&self) -> usize {
        self.builder.size()
    }

    /// How many strings it holds, the empty one included.
    pub fn string_count(&self) -> usize {
        self.builder.records().string_count()
    }

    pub fn records(&self) -> &Records {
        self.builder.records()
    }

    /// The texts of the string ids from `from` on; ids start at 1, the empty string's.
    pub fn texts(&self, from: usize) -> impl Iterator<Item = &str> {
        self.builder.records().texts(from)
    }

    /// An input as `Builder::commit` takes it, naming only stored nodes.
    pub fn add(&mut self, input: &[i32], text: &[u16]) -> Done<i32> {
        let size = self.size();
        let node = self.builder.add(input, text)?;
        self.changed_since(size);
        Ok(node)
    }

    /// Inputs as `Builder::commit` takes them.
    pub fn commit(&mut self, inputs: &[i32], text: &[u16]) -> Done<Vec<i32>> {
        let size = self.size();
        let nodes = self.builder.commit(inputs, text)?;
        self.changed_since(size);
        Ok(nodes)
    }

    pub(crate) fn intern(&mut self, text: &str) -> Done<crate::util::interner::Symbol> {
        self.builder.intern(text)
    }

    /// Rows as `Builder::commit_rows` takes them, their strings from
    /// `intern`; a refused batch leaves what it added for the caller to roll back.
    pub(crate) fn commit_records(&mut self, rows: &Records) -> Done<Vec<i32>> {
        let size = self.size();
        let nodes = self.builder.commit_rows(rows);
        self.changed_since(size);
        nodes
    }

    /// Every row of `from`, as a batch whose targets `to` gives.
    fn add_rows(&mut self, from: &Records, to: impl Fn(i32) -> i32) -> Done<Vec<i32>> {
        let rows: Vec<i32> = (0..from.size as i32).collect();
        let size = self.size();
        let nodes = self.atomically(|store| {
            let batch = store.builder.batch_of(from, &rows, to)?;
            store.builder.commit_rows(&batch)
        })?;
        self.changed_since(size);
        Ok(nodes)
    }

    /// Runs `write`, leaving the store as it was if it fails.
    fn atomically<T>(&mut self, write: impl FnOnce(&mut Store) -> Done<T>) -> Done<T> {
        let mark = self.mark();
        let written = write(self);
        if written.is_err() {
            // No prefix was taken within the write, so the cut drops no numbered node.
            self.restore(mark);
        }
        written
    }

    pub fn mark(&self) -> StoreMark {
        StoreMark {
            builder: self.builder.mark(),
            read: self.read.clone(),
            unknown: self.unknown.clone(),
        }
    }

    pub fn roll_back(&mut self, mark: StoreMark) {
        if mark.size() != self.size() {
            self.cuts.push(mark.size());
        }
        self.restore(mark);
    }

    fn restore(&mut self, mark: StoreMark) {
        if mark.size() != self.size() {
            self.canonical = None;
        }
        self.builder.roll_back(mark.builder);
        self.read = mark.read;
        self.unknown = mark.unknown;
    }

    pub(super) fn changed_since(&mut self, size: usize) {
        if self.size() != size {
            self.read = None;
            self.canonical = None;
        }
    }

    fn holds(&self, size: usize) -> Done<()> {
        if size > self.size() {
            return error(format!("The store holds no {size} nodes"));
        }
        Ok(())
    }

    /// The numbering of the first `size` nodes, as the store held them.
    pub fn numbering(&mut self, size: usize) -> Done<Arc<Numbering>> {
        let prefix = self.prefix(size)?;
        let numbering = prefix.numbering()?;
        self.keep_numbering(&prefix, &numbering);
        Ok(numbering)
    }
}
