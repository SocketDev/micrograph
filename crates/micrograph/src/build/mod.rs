use std::hash::{BuildHasher, Hasher};
use std::sync::Arc;

use foldhash::fast::RandomState;
use hashbrown::HashTable;
use hashbrown::hash_table::Entry;
use rustc_hash::FxHashSet;

use crate::graph::nodes::{list_break, node_breaks};
use crate::graph::records::Records;
use crate::spec::{Arity, Form, Kind, Slot, Spec};
use crate::util::interner::Symbol;
use crate::work::{Done, Fail, error};

mod batch;
mod cycle;

/// A node as its kind and form give it, before the store numbers it. A
/// negative target `!at` names a node of the same batch or cycle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub kind: usize,
    pub form: usize,
    pub strings: Vec<Option<Symbol>>,
    pub lists: Vec<Vec<i32>>,
}

/// Nodes by identity: adding a node alike to a stored one gives the stored one.
pub struct Builder {
    spec: Arc<Spec>,
    rows: Records,
    // Only finds alike rows, so no output depends on it; a seed per store keeps
    // a document from choosing its rows' slots.
    seed: RandomState,
    index: HashTable<i32>,
    cycles: cycle::Cycles,
    targets: Vec<i32>,
    ends: Vec<usize>,
}

impl Builder {
    pub fn new(spec: Arc<Spec>) -> Self {
        Builder {
            spec,
            rows: Records::default(),
            seed: RandomState::default(),
            index: HashTable::new(),
            cycles: cycle::Cycles::default(),
            targets: Vec::new(),
            ends: Vec::new(),
        }
    }

    pub fn spec(&self) -> &Spec {
        &self.spec
    }

    pub fn size(&self) -> usize {
        self.rows.size
    }

    pub fn records(&self) -> &Records {
        &self.rows
    }

    pub(crate) fn intern(&mut self, text: &str) -> Done<Symbol> {
        self.rows.intern(text)
    }

    #[cfg(test)]
    fn resolve(&self, symbol: Symbol) -> &str {
        self.rows.resolve(symbol)
    }

    pub(crate) fn intern_from(
        &mut self,
        rows: &Records,
        row: i32,
        to: impl Fn(i32) -> Done<i32>,
    ) -> Done<i32> {
        let mut targets = std::mem::take(&mut self.targets);
        let mut ends = std::mem::take(&mut self.ends);
        targets.clear();
        ends.clear();
        for slot in 0..slots_of(&self.spec, rows, row).len() {
            for &target in rows.list(row, slot) {
                targets.push(to(target)?);
            }
            ends.push(targets.len());
        }
        let node = self.size() as i32;
        let starts = std::iter::once(0).chain(ends.iter().copied());
        let lists = starts.zip(&ends).map(|(start, &end)| &targets[start..end]);
        let (kind, form) = (rows.kind_of(row) as usize, rows.form_of(row).unwrap_or(0));
        self.rows.push_row(kind, form, rows.strings_of(row), lists);
        (self.targets, self.ends) = (targets, ends);
        self.intern_last(node)
    }

    fn shape(&self, kind: i32, form: i32) -> Done<(&Kind, &Form)> {
        let Some(declared) = self.spec.kind(kind) else {
            return error(format!("No {} kind {kind}", self.spec.name));
        };
        let found = usize::try_from(form)
            .ok()
            .and_then(|form| declared.forms.get(form));
        let Some(found) = found else {
            return error(format!("No form {form} of kind {kind}"));
        };
        Ok((declared, found))
    }

    fn check_target(&self, from: &str, slot: &Slot, target: i32, size: i32) -> Done<()> {
        if target < 0 || target >= size {
            return error(format!("{from} {} names no node {target}", slot.name));
        }
        self.check_kind(from, slot, self.rows.kind_of(target))
    }

    fn check_kind(&self, from: &str, slot: &Slot, found: i32) -> Done<()> {
        if found == slot.target_kind {
            return Ok(());
        }
        let named = self.spec.kind(found).map_or("", |kind| kind.name.as_str());
        error(format!("{from} {} names a {named}", slot.name))
    }

    fn push(&mut self, row: &Row) {
        let lists = row.lists.iter().map(Vec::as_slice);
        self.rows.push_row(row.kind, row.form, &row.strings, lists);
    }

    fn intern_last(&mut self, node: i32) -> Done<i32> {
        self.canonicalize(node);
        if let Some(fail) = self.builder_break(node) {
            self.rows.truncate(node as usize);
            return Err(fail);
        }
        let Builder {
            spec,
            rows,
            seed,
            index,
            ..
        } = self;
        let hash = row_hash(seed, spec, rows, node);
        let entry = index.entry(
            hash,
            |&found| same(spec, rows, found, node),
            |&found| row_hash(seed, spec, rows, found),
        );
        match entry {
            Entry::Occupied(found) => {
                let found = *found.get();
                rows.truncate(node as usize);
                Ok(found)
            }
            Entry::Vacant(vacant) => {
                vacant.insert(node);
                Ok(node)
            }
        }
    }

    // For a node known to be new.
    fn index_add(&mut self, node: i32) {
        let Builder {
            spec,
            rows,
            seed,
            index,
            ..
        } = self;
        let hash = row_hash(seed, spec, rows, node);
        index.insert_unique(hash, node, |&found| row_hash(seed, spec, rows, found));
    }

    fn builder_break(&self, node: i32) -> Option<Fail> {
        node_breaks(&self.spec, &self.rows, node)
            .find(|rule| rule.builder)
            .map(|rule| Fail::Record {
                rule: rule.rule.clone(),
                message: format!("{}: {}", rule.rule, rule.detail),
            })
    }

    fn canonicalize(&mut self, node: i32) {
        if list_break(&self.spec, &self.rows, node).is_none() {
            return;
        }
        let mut row = self.row_at(node);
        canonicalize_row(&self.spec, &mut row);
        self.rows.truncate(node as usize);
        self.push(&row);
    }

    pub(crate) fn row_at(&self, node: i32) -> Row {
        row_of(&self.spec, &self.rows, node)
    }
}

fn slots_of<'s>(spec: &'s Spec, rows: &Records, node: i32) -> &'s [Slot] {
    spec.slots(rows.kind_of(node) as usize, rows.form_of(node).unwrap_or(0))
}

fn same(spec: &Spec, rows: &Records, x: i32, y: i32) -> bool {
    rows.kind_of(x) == rows.kind_of(y)
        && rows.form_of(x) == rows.form_of(y)
        && rows.strings_of(x) == rows.strings_of(y)
        && (0..slots_of(spec, rows, x).len()).all(|slot| rows.list(x, slot) == rows.list(y, slot))
}

pub(super) fn string_id(string: Option<Symbol>) -> u32 {
    string.map_or(0, Symbol::first_seen)
}

fn row_hash(seed: &RandomState, spec: &Spec, rows: &Records, node: i32) -> u64 {
    let mut hasher = seed.build_hasher();
    hasher.write_i32(rows.kind_of(node));
    hasher.write_usize(rows.form_of(node).unwrap_or(0));
    for &string in rows.strings_of(node) {
        hasher.write_u32(string_id(string));
    }
    for slot in 0..slots_of(spec, rows, node).len() {
        let targets = rows.list(node, slot);
        hasher.write_usize(targets.len());
        for &target in targets {
            hasher.write_i32(target);
        }
    }
    hasher.finish()
}

pub(crate) fn row_of(spec: &Spec, rows: &Records, node: i32) -> Row {
    Row {
        kind: rows.kind_of(node) as usize,
        form: rows.form_of(node).unwrap_or(0),
        strings: rows.strings_of(node).to_vec(),
        lists: (0..slots_of(spec, rows, node).len())
            .map(|slot| rows.list(node, slot).to_vec())
            .collect(),
    }
}

pub(super) fn canonicalize_row(spec: &Spec, row: &mut Row) {
    for (slot, targets) in spec.slots(row.kind, row.form).iter().zip(&mut row.lists) {
        if slot.arity == Arity::Set {
            targets.sort_unstable();
            targets.dedup();
        } else if targets.len() > 1 {
            let mut seen = FxHashSet::default();
            targets.retain(|&target| seen.insert(target));
        }
    }
}

#[cfg(test)]
mod tests;
