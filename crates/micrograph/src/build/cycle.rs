use std::hash::{BuildHasher, Hasher};

use foldhash::fast::RandomState;
use hashbrown::HashTable;
use rustc_hash::FxHashMap;

use super::{Builder, Row, canonicalize_row, row_of, string_id};
use crate::graph::nodes::slots_of;
use crate::graph::records::Records;
use crate::spec::{Arity, Slot, Spec};
use crate::util::bytes::{HeapBytes, table_bytes};
use crate::util::interner::Symbol;
use crate::util::lists::{Adjacent, Unpaced, try_for_each_strongly_connected};
use crate::util::refine::{Rankable, rank_by_first};
use crate::work::Done;

/// The stored strongly connected components: the only nodes a new cycle's can be alike to.
#[derive(Default)]
pub(super) struct Cycles {
    nodes: Vec<i32>,
    // Each cycle's nodes, ascending, up to its end.
    ends: Vec<u32>,
    of_node: FxHashMap<i32, u32>,
    // Each cycle's hash as its quotient, which alike cycles share.
    shapes: Vec<u64>,
    by_shape: HashTable<u32>,
    // Their nodes by cycle and what alike nodes share outside cycles.
    by_key: HashTable<i32>,
    // The first rows, read from a document, whose cycles are found when a cycle is added.
    unscanned: usize,
}

impl HeapBytes for Cycles {
    fn heap_bytes(&self) -> usize {
        self.nodes.heap_bytes()
            + self.ends.heap_bytes()
            + self.of_node.heap_bytes()
            + self.shapes.heap_bytes()
            + table_bytes::<u32>(self.by_shape.capacity())
            + table_bytes::<i32>(self.by_key.capacity())
    }
}

/// How many cycles a builder held, and how many rows it had not scanned for them.
#[derive(Clone, Copy)]
pub(super) struct CyclesMark {
    cycles: usize,
    unscanned: usize,
}

impl Cycles {
    pub(super) fn mark(&self) -> CyclesMark {
        CyclesMark {
            cycles: self.ends.len(),
            unscanned: self.unscanned,
        }
    }

    /// Forgets the later cycles; their rows must still be held.
    pub(super) fn roll_back(
        &mut self,
        mark: CyclesMark,
        spec: &Spec,
        rows: &Records,
        seed: &RandomState,
    ) {
        for cycle in mark.cycles..self.ends.len() {
            let shape = self.shapes[cycle];
            let cycle = cycle as u32;
            if let Ok(entry) = self.by_shape.find_entry(shape, |&found| found == cycle) {
                entry.remove();
            }
        }
        let from = self.start(mark.cycles);
        for &node in &self.nodes[from..] {
            let Some(cycle) = self.of_node.remove(&node) else {
                continue;
            };
            let hash = stored_key_hash(seed, spec, rows, cycle, node);
            if let Ok(entry) = self.by_key.find_entry(hash, |&found| found == node) {
                entry.remove();
            }
        }
        self.nodes.truncate(from);
        self.ends.truncate(mark.cycles);
        self.shapes.truncate(mark.cycles);
        self.unscanned = mark.unscanned;
    }

    fn start(&self, cycle: usize) -> usize {
        cycle.checked_sub(1).map_or(0, |at| self.ends[at] as usize)
    }

    fn cycle(&self, cycle: u32) -> &[i32] {
        let cycle = cycle as usize;
        &self.nodes[self.start(cycle)..self.ends[cycle] as usize]
    }

    fn add(&mut self, spec: &Spec, rows: &Records, seed: &RandomState, nodes: &[i32], shape: u64) {
        let cycle = self.ends.len() as u32;
        for &node in nodes {
            self.nodes.push(node);
            self.of_node.insert(node, cycle);
            let rehash = |&node: &i32| stored_key_hash(seed, spec, rows, self.of_node[&node], node);
            let hash = stored_key_hash(seed, spec, rows, cycle, node);
            self.by_key.insert_unique(hash, node, rehash);
        }
        self.ends.push(self.nodes.len() as u32);
        self.shapes.push(shape);
        let shapes = &self.shapes;
        self.by_shape
            .insert_unique(shape, cycle, |&cycle| shapes[cycle as usize]);
    }
}

/// A strongly connected component's rows ranked into classes of alike nodes.
pub(super) struct Quotient {
    pub classes: Vec<usize>,
    pub rows: Vec<Row>,
}

fn identity(row: &Row) -> Vec<u32> {
    let mut fields = vec![row.kind as u32, row.form as u32];
    fields.extend(row.strings.iter().map(|&string| string_id(string)));
    fields
}

fn rank_rows<'r>(
    spec: &Spec,
    rows: impl Iterator<Item = &'r Row>,
    mut value: impl FnMut(i32) -> Done<i32>,
) -> Done<Vec<u32>> {
    let mut edges = Rankable::new();
    let mut identities = Vec::new();
    for row in rows {
        for (slot, targets) in spec.slots(row.kind, row.form).iter().zip(&row.lists) {
            for &target in targets {
                edges.target(value(target)?);
            }
            edges.end_list(slot.arity != Arity::Set);
        }
        edges.end_node();
        identities.push(identity(row));
    }
    Ok(rank_by_first(&edges, identities.iter()))
}

// What the cycle reaches is held fixed while its nodes are ranked. `inside`
// gives each member's ref its position in `component`.
pub(super) fn quotient(
    spec: &Spec,
    component: &[Row],
    inside: impl Fn(i32) -> Option<usize>,
    resolve: impl Fn(i32) -> Done<i32>,
) -> Done<Quotient> {
    let rank = rank_rows(spec, component.iter(), |target| match inside(target) {
        Some(position) => Ok(position as i32),
        None => Ok(!resolve(target)?),
    })?;
    let mut first = vec![usize::MAX; rank.len()];
    for (at, &value) in rank.iter().enumerate() {
        let first = &mut first[value as usize];
        if *first == usize::MAX {
            *first = at;
        }
    }
    let representatives: Vec<usize> = first.into_iter().filter(|&at| at != usize::MAX).collect();
    let mut class_of = vec![usize::MAX; rank.len()];
    for (class, &at) in representatives.iter().enumerate() {
        class_of[rank[at] as usize] = class;
    }
    let mut rows = Vec::with_capacity(representatives.len());
    for at in representatives {
        let member = &component[at];
        let mut lists = Vec::with_capacity(member.lists.len());
        for targets in &member.lists {
            let mut mapped = Vec::with_capacity(targets.len());
            for &target in targets {
                mapped.push(match inside(target) {
                    Some(position) => !(class_of[rank[position] as usize] as i32),
                    None => resolve(target)?,
                });
            }
            lists.push(mapped);
        }
        let mut row = Row {
            kind: member.kind,
            form: member.form,
            strings: member.strings.clone(),
            lists,
        };
        canonicalize_row(spec, &mut row);
        rows.push(row);
    }
    Ok(Quotient {
        classes: rank.iter().map(|&value| class_of[value as usize]).collect(),
        rows,
    })
}

// A slot to a kind no cycle passes through, whose targets alike nodes share.
fn keyed(spec: &Spec, slot: &Slot) -> bool {
    !spec.kind(slot.target_kind).is_some_and(|kind| kind.cyclic)
}

// What alike nodes of one cycle share: their identity and their lists in keyed slots.
fn key_hash<'l>(
    seed: &RandomState,
    spec: &Spec,
    cycle: u32,
    (kind, form): (usize, usize),
    strings: &[Option<Symbol>],
    lists: impl Iterator<Item = &'l [i32]>,
) -> u64 {
    let mut hasher = seed.build_hasher();
    hasher.write_u32(cycle);
    hasher.write_usize(kind);
    hasher.write_usize(form);
    for &string in strings {
        hasher.write_u32(string_id(string));
    }
    for (slot, targets) in spec.slots(kind, form).iter().zip(lists) {
        if keyed(spec, slot) {
            hasher.write_usize(targets.len());
            for &target in targets {
                hasher.write_i32(target);
            }
        }
    }
    hasher.finish()
}

fn stored_key_hash(seed: &RandomState, spec: &Spec, rows: &Records, cycle: u32, node: i32) -> u64 {
    let kind = (rows.kind_of(node) as usize, rows.form_of(node).unwrap_or(0));
    let lists = (0..slots_of(spec, rows, node).len()).map(|slot| rows.list(node, slot));
    key_hash(seed, spec, cycle, kind, rows.strings_of(node), lists)
}

fn row_key_hash(seed: &RandomState, spec: &Spec, cycle: u32, row: &Row) -> u64 {
    let lists = row.lists.iter().map(Vec::as_slice);
    key_hash(seed, spec, cycle, (row.kind, row.form), &row.strings, lists)
}

fn same_key(spec: &Spec, row: &Row, rows: &Records, node: i32) -> bool {
    rows.kind_of(node) as usize == row.kind
        && rows.form_of(node) == Some(row.form)
        && rows.strings_of(node) == row.strings.as_slice()
        && spec
            .slots(row.kind, row.form)
            .iter()
            .zip(&row.lists)
            .enumerate()
            .all(|(at, (slot, targets))| !keyed(spec, slot) || rows.list(node, at) == targets)
}

// A quotient's rows are in an order their content fixes, so alike quotients hash alike.
fn shape_hash(seed: &RandomState, rows: &[Row]) -> u64 {
    let mut hasher = seed.build_hasher();
    for row in rows {
        hasher.write_usize(row.kind);
        hasher.write_usize(row.form);
        for &string in &row.strings {
            hasher.write_u32(string_id(string));
        }
        for targets in &row.lists {
            hasher.write_usize(targets.len());
            for &target in targets {
                hasher.write_i32(target);
            }
        }
    }
    hasher.finish()
}

struct Stored<'r> {
    rows: &'r Records,
    size: usize,
}

impl Adjacent for Stored<'_> {
    fn count(&self) -> usize {
        self.size
    }

    fn of(&self, node: i32) -> &[i32] {
        self.rows.targets_of(node)
    }
}

impl Builder {
    pub(crate) fn scan_cycles_later(&mut self) {
        self.cycles.unscanned = self.size();
    }

    /// The nodes of a quotient's classes, whose refs `!class` name each
    /// other: stored alike ones, else new ones.
    pub(super) fn intern_cycle(&mut self, rows: &[Row]) -> Done<Vec<i32>> {
        self.scan_cycles()?;
        let shape = shape_hash(&self.seed, rows);
        if let Some(found) = self.alike_cycle(rows, shape)? {
            return Ok(found);
        }
        let base = self.size() as i32;
        for row in rows {
            let lists = row.lists.iter().map(|targets| {
                let node = |&target: &i32| if target < 0 { base + !target } else { target };
                targets.iter().map(node).collect()
            });
            let mut stored = Row {
                kind: row.kind,
                form: row.form,
                strings: row.strings.clone(),
                lists: lists.collect(),
            };
            canonicalize_row(&self.spec, &mut stored);
            self.push(&stored);
        }
        let nodes: Vec<i32> = (base..base + rows.len() as i32).collect();
        if let Some(fail) = nodes.iter().find_map(|&node| self.builder_break(node)) {
            self.rows_mut().truncate(base as usize);
            return Err(fail);
        }
        for &node in &nodes {
            self.index_add(node);
        }
        let Builder {
            spec,
            rows,
            seed,
            cycles,
            ..
        } = self;
        cycles.add(spec, rows, seed, &nodes, shape);
        Ok(nodes)
    }

    fn scan_cycles(&mut self) -> Done<()> {
        let Builder {
            spec,
            rows,
            seed,
            cycles,
            ..
        } = self;
        let size = cycles.unscanned;
        if size == 0 {
            return Ok(());
        }
        let stored = Stored { rows, size };
        try_for_each_strongly_connected(&stored, &mut Unpaced, &mut |_, members| {
            let first = members[0];
            if members.len() > 1 || rows.targets_of(first).contains(&first) {
                let component: Vec<Row> = members
                    .iter()
                    .map(|&node| row_of(spec, rows, node))
                    .collect();
                let inside = |target: i32| members.binary_search(&target).ok();
                let quotient = quotient(spec, &component, inside, Ok)?;
                cycles.add(spec, rows, seed, members, shape_hash(seed, &quotient.rows));
            }
            Ok(())
        })?;
        cycles.unscanned = 0;
        Ok(())
    }

    // The rows are one strongly connected component, so if one row has an
    // alike stored node, every row has one, all on one stored cycle. A cycle
    // the rows do not point into is then their quotient's shape; one they do
    // holds, for each row, a node sharing its key.
    fn alike_cycle(&self, rows: &[Row], shape: u64) -> Done<Option<Vec<i32>>> {
        let cycles = &self.cycles;
        for &cycle in cycles.by_shape.iter_hash(shape) {
            let stored = cycles.cycle(cycle);
            if cycles.shapes[cycle as usize] == shape
                && let Some(alike) = self.alike_in(rows, stored)?
            {
                return Ok(Some(alike));
            }
        }
        let mut into: Vec<u32> = rows
            .iter()
            .flat_map(|row| row.lists.iter().flatten())
            .filter(|&&target| target >= 0)
            .filter_map(|target| cycles.of_node.get(target).copied())
            .collect();
        into.sort_unstable();
        into.dedup();
        'cycles: for cycle in into {
            let mut sharing = Vec::new();
            for row in rows {
                let hash = row_key_hash(&self.seed, &self.spec, cycle, row);
                let before = sharing.len();
                sharing.extend(cycles.by_key.iter_hash(hash).copied().filter(|&node| {
                    cycles.of_node[&node] == cycle && same_key(&self.spec, row, &self.rows, node)
                }));
                if sharing.len() == before {
                    continue 'cycles;
                }
            }
            sharing.sort_unstable();
            sharing.dedup();
            if let Some(alike) = self.alike_in(rows, &sharing)? {
                return Ok(Some(alike));
            }
        }
        Ok(None)
    }

    // Each row's alike node among the ascending `stored`, if every row has
    // one; what they point at outside `stored` is held fixed.
    fn alike_in(&self, rows: &[Row], stored: &[i32]) -> Done<Option<Vec<i32>>> {
        let local = |node: i32| match stored.binary_search(&node) {
            Ok(at) => (rows.len() + at) as i32,
            Err(_) => !node,
        };
        let stored_rows: Vec<Row> = stored.iter().map(|&node| self.row_at(node)).collect();
        let rank = rank_rows(&self.spec, rows.iter().chain(&stored_rows), |target| {
            Ok(if target < 0 { !target } else { local(target) })
        })?;
        let mut node_of_rank = vec![-1; rank.len()];
        for (at, &node) in stored.iter().enumerate() {
            node_of_rank[rank[rows.len() + at] as usize] = node;
        }
        let alike: Vec<i32> = rank[..rows.len()]
            .iter()
            .map(|&value| node_of_rank[value as usize])
            .collect();
        Ok(alike.iter().all(|&node| node >= 0).then_some(alike))
    }
}
