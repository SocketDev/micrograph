use std::ops::Range;

use crate::facts::Document;
use crate::query::facts::plan::{Known, VSort};
use crate::query::facts::rows::sort_rows;
use crate::query::facts::space::Space;
use crate::query::facts::stored::{Column, Facts};
use crate::util::bytes::HeapBytes;
use crate::work::{Done, Ticket, Work};

/// A column of a layout: one of the predicate's, or the graph a fact is in.
pub const GRAPH: u32 = u32::MAX;

/// A predicate's facts as a pattern reads them: the columns it names, in the order it
/// binds them, rows ascending and distinct; where two columns hold one variable, only the
/// facts with one term in both, that column once.
pub struct Index {
    pub width: usize,
    pub data: Vec<u32>,
}

impl HeapBytes for Index {
    fn heap_bytes(&self) -> usize {
        self.data.heap_bytes()
    }
}

/// A table of rows sorted by their columns: an index, or a relation of `define` as the
/// document holds it.
pub enum Table<'a> {
    Rows(&'a [u32], usize),
    Columns(Vec<Column<'a>>, usize),
}

impl Table<'_> {
    pub fn len(&self) -> usize {
        match self {
            Table::Rows(data, width) => match width {
                0 => usize::from(!data.is_empty()),
                _ => data.len() / width,
            },
            Table::Columns(_, len) => *len,
        }
    }

    #[inline]
    pub fn get(&self, row: usize, column: usize) -> u32 {
        match self {
            Table::Rows(data, width) => data[row * width + column],
            Table::Columns(columns, _) => columns[column].get(row),
        }
    }

    /// The first row of `from..to` whose `column` is at least `value`; the rows of
    /// `from..to` agree in the columns before `column`.
    pub fn seek(&self, from: usize, to: usize, column: usize, value: u32) -> usize {
        let (mut low, mut high) = (from, to);
        while low < high {
            let middle = low + (high - low) / 2;
            if self.get(middle, column) < value {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// The rows of `from..to` whose `column` is `value`; the rows agree in the columns before.
    pub fn range(&self, from: usize, to: usize, column: usize, value: u32) -> Range<usize> {
        let low = self.seek(from, to, column, value);
        let high = match value.checked_add(1) {
            Some(next) => self.seek(low, to, column, next),
            None => to,
        };
        low..high
    }
}

/// A relation of `define` read in its own order, with every column: the document's.
pub fn natural(known: &Known, layout: &[u32], equal: &[(u32, u32)]) -> bool {
    known.define
        && equal.is_empty()
        && !known
            .columns
            .iter()
            .any(|sort| matches!(sort, VSort::Value(_) | VSort::Node))
        && is_identity(layout, known.columns.len())
}

/// Whether `layout` reads each of `width` columns in place.
pub fn is_identity(layout: &[u32], width: usize) -> bool {
    layout.len() == width
        && layout
            .iter()
            .enumerate()
            .all(|(at, &column)| column == at as u32)
}

fn relations<'d>(document: &'d Document, known: &Known) -> Vec<(usize, Facts<'d>)> {
    let Some(id) = known.id else {
        return Vec::new();
    };
    match known.define {
        true => vec![(0, Facts::define(document, id))],
        false => document
            .graphs()
            .enumerate()
            .filter_map(|(graph, stated)| Facts::stated(stated, id).map(|facts| (graph, facts)))
            .collect(),
    }
}

pub fn facts(document: &Document, known: &Known) -> usize {
    relations(document, known)
        .iter()
        .map(|(_, facts)| facts.len())
        .sum()
}

/// Builds an index of `known` over `layout`; its bytes counted by `held` before they are
/// taken.
pub fn build(
    document: &Document,
    space: &Space,
    known: &Known,
    layout: &[u32],
    equal: &[(u32, u32)],
    held: &mut Ticket,
    work: &mut Work,
) -> Done<Index> {
    let width = layout.len();
    let relations = relations(document, known);
    let total: usize = relations.iter().map(|(_, facts)| facts.len()).sum();
    work.steps(total)?;
    let mut scratch = work.ticket();
    scratch.add(total * width * size_of::<u32>())?;
    let mut data = Vec::with_capacity(total * width);
    for (graph, facts) in &relations {
        let columns: Vec<Column> = (0..known.columns.len())
            .map(|at| facts.column(at))
            .collect();
        for row in 0..facts.len() {
            work.tick()?;
            if equal
                .iter()
                .any(|&(x, y)| columns[x as usize].get(row) != columns[y as usize].get(row))
            {
                return;
            }
            for &column in layout {
                data.push(match column {
                    GRAPH => *graph as u32,
                    _ => space.term(
                        &known.columns[column as usize],
                        *graph,
                        columns[column as usize].get(row),
                    ),
                });
            }
        });
        std::mem::replace(&mut failed, Ok(()))?;
    }
    sort_rows(width, &mut data, &mut scratch, work)?;
    data.shrink_to_fit();
    held.add(data.heap_bytes())?;
    Ok(Index { width, data })
}
