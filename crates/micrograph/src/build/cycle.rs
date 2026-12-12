use std::fmt::{Display, Write};
use std::ops::Range;

use foldhash::{HashMap, HashSet};
use rustc_hash::FxHashMap;

use super::{Builder, Row, canonicalize_row, string_id};
use crate::spec::{Arity, Spec};
use crate::util::bytes::HeapBytes;
use crate::util::refine::{Rankable, rank_by_first};
use crate::work::{Done, error};

type Alike = HashMap<String, Vec<i32>>;

#[derive(Default)]
pub(super) struct Cycles {
    by_text: HashMap<String, Vec<i32>>,
    // The texts in the order they were remembered, so a roll-back forgets the later ones.
    texts: Vec<String>,
    of_node: FxHashMap<i32, usize>,
    keys: Vec<Alike>,
}

impl HeapBytes for Cycles {
    fn heap_bytes(&self) -> usize {
        self.by_text.heap_bytes()
            + self.texts.heap_bytes()
            + self.of_node.heap_bytes()
            + self.keys.heap_bytes()
    }
}

/// How many cycles and cycle texts a builder held.
#[derive(Clone, Copy)]
pub(super) struct CyclesMark {
    cycles: usize,
    texts: usize,
}

impl Cycles {
    pub(super) fn mark(&self) -> CyclesMark {
        CyclesMark {
            cycles: self.keys.len(),
            texts: self.texts.len(),
        }
    }

    pub(super) fn roll_back(&mut self, mark: CyclesMark, dropped: Range<i32>) {
        for text in self.texts.drain(mark.texts..) {
            self.by_text.remove(&text);
        }
        for node in dropped {
            self.of_node.remove(&node);
        }
        self.keys.truncate(mark.cycles);
    }

    fn found(&self, text: &str) -> Option<&Vec<i32>> {
        self.by_text.get(text)
    }

    fn remember(&mut self, text: &str, nodes: Vec<i32>) {
        self.by_text.insert(text.to_owned(), nodes);
        self.texts.push(text.to_owned());
    }
}

/// A strongly connected component's rows ranked into classes of alike nodes.
pub(super) struct Quotient {
    pub classes: Vec<usize>,
    pub rows: Vec<Row>,
    pub text: String,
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

fn write_numbers<T: Display>(out: &mut String, numbers: impl IntoIterator<Item = T>) {
    for (at, number) in numbers.into_iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        write!(out, "{number}").expect("a String takes any text");
    }
}

// What the cycle reaches is held fixed while its nodes are ranked. `inside`
// gives each member's ref its position in `component`.
pub(super) fn quotient(
    spec: &Spec,
    component: &[Row],
    inside: &FxHashMap<i32, usize>,
    resolve: impl Fn(i32) -> Done<i32>,
) -> Done<Quotient> {
    let rank = rank_rows(spec, component.iter(), |target| match inside.get(&target) {
        Some(&position) => Ok(position as i32),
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
    let mut text = String::new();
    for at in representatives {
        let member = &component[at];
        let mut lists = Vec::with_capacity(member.lists.len());
        for targets in &member.lists {
            let mut mapped = Vec::with_capacity(targets.len());
            for &target in targets {
                mapped.push(match inside.get(&target) {
                    Some(&position) => !(class_of[rank[position] as usize] as i32),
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
        if !text.is_empty() {
            text.push(';');
        }
        write_numbers(&mut text, identity(&row));
        for targets in &row.lists {
            text.push(',');
            let length = std::iter::once(targets.len() as i32);
            write_numbers(&mut text, length.chain(targets.iter().copied()));
        }
        rows.push(row);
    }
    Ok(Quotient {
        classes: rank.iter().map(|&value| class_of[value as usize]).collect(),
        rows,
        text,
    })
}

// Alike nodes on cycles share exactly identity and edges to acyclic kinds.
fn cycle_key(spec: &Spec, row: &Row) -> String {
    let mut key = String::new();
    write_numbers(&mut key, identity(row));
    for (slot, targets) in spec.slots(row.kind, row.form).iter().zip(&row.lists) {
        key.push('|');
        if spec.kind(slot.target_kind).is_some_and(|kind| kind.cyclic) {
            key.push('*');
        } else {
            write_numbers(&mut key, targets);
        }
    }
    key
}

impl Builder {
    /// The nodes of a quotient's classes: stored alike ones, else new ones.
    pub(super) fn intern_cycle(&mut self, text: &str, rows: &[Row]) -> Done<Vec<i32>> {
        if self.loaded {
            return error("A loaded store takes no cycles");
        }
        if let Some(found) = self.cycles.found(text) {
            return Ok(found.clone());
        }
        let base = self.size() as i32;
        let node = |target: i32| if target < 0 { base + !target } else { target };
        let mut stored: Vec<Row> = rows
            .iter()
            .map(|row| Row {
                kind: row.kind,
                form: row.form,
                strings: row.strings.clone(),
                lists: row
                    .lists
                    .iter()
                    .map(|targets| targets.iter().map(|&target| node(target)).collect())
                    .collect(),
            })
            .collect();
        for row in &stored {
            self.push(row);
        }
        let nodes = base..base + rows.len() as i32;
        let broken = nodes.clone().find_map(|at| self.builder_break(at));
        self.rows_mut().truncate(base as usize);
        if let Some(fail) = broken {
            return Err(fail);
        }
        if let Some(found) = self.alike_cycle(rows)? {
            self.cycles.remember(text, found.clone());
            return Ok(found);
        }
        let cycle = self.cycles.keys.len();
        let mut keys = Alike::default();
        for (row, node) in stored.iter_mut().zip(nodes.clone()) {
            canonicalize_row(&self.spec, row);
            self.push(row);
            self.index_add(node);
            self.cycles.of_node.insert(node, cycle);
            keys.entry(cycle_key(&self.spec, row))
                .or_default()
                .push(node);
        }
        self.cycles.keys.push(keys);
        let nodes: Vec<i32> = nodes.collect();
        self.cycles.remember(text, nodes.clone());
        Ok(nodes)
    }

    // A cycle's text names the stored nodes it points at, so it never matches a
    // stored cycle it points into; those are compared node by node here.
    fn alike_cycle(&self, rows: &[Row]) -> Done<Option<Vec<i32>>> {
        let mut into: Vec<usize> = rows
            .iter()
            .flat_map(|row| row.lists.iter().flatten())
            .filter(|&&target| target >= 0)
            .filter_map(|target| self.cycles.of_node.get(target).copied())
            .collect();
        into.sort_unstable();
        into.dedup();
        if into.is_empty() {
            return Ok(None);
        }
        let mut keys = HashSet::default();
        let mut stored: Vec<i32> = Vec::new();
        let mut local: FxHashMap<i32, i32> = FxHashMap::default();
        for row in rows {
            let key = cycle_key(&self.spec, row);
            if keys.contains(&key) {
                continue;
            }
            let mut alike = into
                .iter()
                .filter_map(|&cycle| self.cycles.keys[cycle].get(&key))
                .flatten()
                .peekable();
            // The rows are one cycle, so if one has no alike stored node, none has.
            if alike.peek().is_none() {
                return Ok(None);
            }
            for &node in alike {
                local.entry(node).or_insert_with(|| {
                    stored.push(node);
                    (rows.len() + stored.len() - 1) as i32
                });
            }
            keys.insert(key);
        }
        let stored_rows: Vec<Row> = stored.iter().map(|&node| self.row_at(node)).collect();
        let rank = rank_rows(&self.spec, rows.iter().chain(&stored_rows), |target| {
            Ok(match target {
                target if target < 0 => !target,
                target => local.get(&target).copied().unwrap_or(!target),
            })
        })?;
        let mut stored_of_rank = vec![-1; rank.len()];
        for (at, &node) in stored.iter().enumerate() {
            stored_of_rank[rank[rows.len() + at] as usize] = node;
        }
        let alike: Vec<i32> = rank[..rows.len()]
            .iter()
            .map(|&value| stored_of_rank[value as usize])
            .filter(|&node| node >= 0)
            .collect();
        if alike.is_empty() {
            return Ok(None);
        }
        if alike.len() < rows.len() {
            return error("A cycle is alike to stored nodes in part");
        }
        Ok(Some(alike))
    }
}
