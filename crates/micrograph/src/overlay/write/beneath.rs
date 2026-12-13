use std::cell::RefCell;
use std::sync::Arc;

use crate::overlay::error::Read;
use crate::overlay::json::Id;
use crate::overlay::load::{Loaded, LoadedOverlay};
use crate::overlay::trees::Trees;
use crate::overlay::write::laid_out::Cursor;
use crate::overlay::write::scopes::Overlay;
use crate::store::Numbering;
use crate::util::seeded::HashSet;

/// A document's overlays as loaded, which a write reads beneath the values
/// held: where a subject holds values of an overlay, they stand for its loaded ones.
pub struct Beneath<'a> {
    pub loaded: &'a mut Loaded,
    /// The numbering the document was read in.
    pub numbering: &'a Arc<Numbering>,
    /// Each written overlay held by its index, and its loaded one by its index in `loaded.overlays`.
    pub overlays: &'a [(usize, usize)],
}

// What a layered write reads of a document's overlays.
pub(crate) struct Below<'a> {
    pub overlays: &'a [LoadedOverlay],
    pub trees: RefCell<&'a mut Trees>,
    pub numbering: &'a Numbering,
    pub pairs: &'a [(usize, usize)],
}

impl Below<'_> {
    /// The loaded overlay with values beneath the held overlay `at`.
    pub fn paired(&self, at: usize) -> Option<(usize, &LoadedOverlay)> {
        let &(_, loaded) = self.pairs.iter().find(|&&(held, _)| held == at)?;
        Some((loaded, &self.overlays[loaded])).filter(|(_, overlay)| overlay.valued > 0)
    }

    /// Whether `numbering` numbers the subjects as the document did.
    pub fn in_step(&self, numbering: &Numbering) -> bool {
        // Equal tables put the same nodes, whose rows never change, at the same positions.
        std::ptr::eq(numbering, self.numbering) || numbering.tables == self.numbering.tables
    }
}

// A loaded overlay's values of the subjects the values held do not stand for, asked in walk order.
pub(crate) struct Loading<'a, 'b> {
    overlay: &'a LoadedOverlay,
    below: &'a Below<'b>,
    order: &'a [i32],
    // Whether the write numbers its subjects as the document did.
    in_step: bool,
    cursor: Cursor<'a>,
    positions: Vec<i32>,
    near: Near,
    stood_for: Vec<Id>,
    unheld: usize,
    matched: usize,
}

impl<'a, 'b> Loading<'a, 'b> {
    /// Reads `overlay` beneath values held of `shadowed` of its subjects, by
    /// paths of positions `order` numbers.
    pub fn new(
        overlay: &'a LoadedOverlay,
        below: &'a Below<'b>,
        order: &'a [i32],
        in_step: bool,
        shadowed: usize,
    ) -> Loading<'a, 'b> {
        Loading {
            overlay,
            below,
            order,
            in_step,
            cursor: Cursor::new(overlay),
            positions: Vec::new(),
            near: Near::default(),
            stood_for: Vec::new(),
            unheld: overlay.valued - shadowed,
            matched: 0,
        }
    }

    pub fn value(&mut self, path: &[i32], claims: &mut Vec<Id>) -> Read<Option<Id>> {
        let value = if self.in_step {
            self.cursor.next(path, claims)
        } else {
            self.placed(path, claims)?
        };
        self.matched += usize::from(value.is_some());
        Ok(value)
    }

    fn placed(&mut self, path: &[i32], claims: &mut Vec<Id>) -> Read<Option<Id>> {
        let order = self.order;
        let nodes = path.iter().map(|&position| order[position as usize]);
        if !self
            .below
            .numbering
            .positions_of(nodes, &mut self.positions)
        {
            return Ok(None);
        }
        let Some((&last, scope)) = self.positions.split_last() else {
            return Ok(None);
        };
        let mut trees = self.below.trees.borrow_mut();
        let Some((record, position)) = self.near.place(self.overlay, &mut trees, scope, last)?
        else {
            return Ok(None);
        };
        Ok(self.overlay.records[record]
            .reading
            .value_at(position, claims))
    }

    /// Passes the subject at `path`, whose values held stand for its loaded ones.
    pub fn stand_for(&mut self, path: &[i32]) {
        if self.in_step {
            self.stood_for.clear();
            self.cursor.next(path, &mut self.stood_for);
        }
    }

    /// How many subjects the walk did not find of those it reads.
    pub fn unmatched(&self) -> usize {
        self.unheld.abs_diff(self.matched)
    }
}

// Read a scope at a time, as indexing each list of subjects a walk passes
// would keep an index as large as the lists.
#[derive(Default)]
struct Near {
    known: bool,
    scope: Vec<i32>,
    subjects: Vec<(i32, usize, f64)>,
}

impl Near {
    fn place(
        &mut self,
        overlay: &LoadedOverlay,
        trees: &mut Trees,
        scope: &[i32],
        last: i32,
    ) -> Read<Option<(usize, f64)>> {
        if !self.known || self.scope != scope {
            self.known = false;
            self.subjects.clear();
            let subjects = &mut self.subjects;
            overlay.each_placed_under(trees, scope, &mut |last, record, position| {
                subjects.push((last, record, position));
            })?;
            subjects.sort_unstable_by_key(|&(last, ..)| last);
            self.scope.clear();
            self.scope.extend_from_slice(scope);
            self.known = true;
        }
        let found = self
            .subjects
            .binary_search_by_key(&last, |&(last, ..)| last);
        Ok(found.ok().map(|at| {
            let (_, record, position) = self.subjects[at];
            (record, position)
        }))
    }
}

/// The record and position of each subject of `loaded` whose values `held` stand for.
pub(crate) fn shadowed(
    held: &Overlay,
    loaded: &LoadedOverlay,
    below: &Below,
) -> Read<HashSet<(usize, u64)>> {
    let (mut nodes, mut positions, mut paths) = (Vec::new(), Vec::new(), Vec::new());
    let depth = loaded.depth();
    for (subject, _) in held.each() {
        held.path(subject, &mut nodes);
        if below
            .numbering
            .positions_of(nodes.iter().copied(), &mut positions)
            && positions.len() == depth
        {
            paths.extend_from_slice(&positions);
        }
    }
    let mut order: Vec<usize> = (0..paths.len().checked_div(depth).unwrap_or(0)).collect();
    order.sort_unstable_by_key(|&at| &paths[at * depth..(at + 1) * depth]);
    let (mut shadowed, mut near) = (HashSet::default(), Near::default());
    let mut trees = below.trees.borrow_mut();
    for at in order {
        let Some((&last, scope)) = paths[at * depth..(at + 1) * depth].split_last() else {
            continue;
        };
        if let Some((record, position)) = near.place(loaded, &mut trees, scope, last)?
            && loaded.records[record].reading.index_at(position).is_some()
        {
            shadowed.insert((record, position as u64));
        }
    }
    Ok(shadowed)
}
