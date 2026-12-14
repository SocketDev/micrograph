use std::ops::Range;

use crate::facts::{Document, Sort};
use crate::query::facts::plan::{Known, VSort};
use crate::query::facts::rows::sort_rows;
use crate::query::facts::space::Space;
use crate::query::facts::stored::{self, Column, Facts};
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

/// A number per sort, to key an index by the sorts its columns are read as.
pub fn sort_code(sort: &VSort) -> u32 {
    match sort {
        VSort::Union(_) => {
            sort.term_sorts()
                .iter()
                .map(|sort| 1 << term_place(sort))
                .sum::<u32>()
                + 16
        }
        _ => sort.term_sorts().first().map_or(0, term_place),
    }
}

fn term_place(sort: &Sort) -> u32 {
    match sort {
        Sort::Word => 0,
        Sort::Dependency => 1,
        Sort::Group => 2,
        Sort::Workspace => 3,
        Sort::Union(_) | Sort::Value(_) => unreachable!("a term sort"),
    }
}

/// A relation of `define` read in its own order, with every column: the document's.
pub fn natural(known: &Known, layout: &[u32], equal: &[(u32, u32)]) -> bool {
    known.define
        && known.ids.len() <= 1
        && equal.is_empty()
        && !known
            .columns
            .iter()
            .any(|sort| matches!(sort, VSort::Value(_) | VSort::Union(_)))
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
    match known.define {
        true => known
            .ids
            .iter()
            .map(|&id| (0, Facts::define(document, id)))
            .collect(),
        false => document
            .graphs()
            .enumerate()
            .flat_map(|(graph, stated)| {
                known
                    .ids
                    .iter()
                    .filter_map(move |&id| Facts::stated(stated, id).map(|facts| (graph, facts)))
            })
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
#[allow(clippy::too_many_arguments)]
pub fn build(
    document: &Document,
    space: &Space,
    known: &Known,
    layout: &[u32],
    equal: &[(u32, u32)],
    narrow: &[(u32, VSort)],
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
    let mut targets: Vec<Option<&VSort>> = vec![None; known.columns.len()];
    for (column, to) in narrow {
        targets[*column as usize] = Some(to);
    }
    let mut failed = Ok(());
    stored::each_fact(document, &relations, |graph, tuple| {
        if failed.is_err() {
            return;
        }
        failed = work.tick();
        let term = |column: u32| {
            let sort = &known.columns[column as usize];
            let term = space.term(sort, graph, tuple[column as usize]);
            match &targets[column as usize] {
                Some(to) => space.narrow(sort, to, term),
                None => Some(term),
            }
        };
        if equal.iter().any(|&(x, y)| term(x) != term(y)) {
            return;
        }
        let start = data.len();
        for &column in layout {
            let term = match column {
                GRAPH => Some(graph as u32),
                _ => term(column),
            };
            match term {
                Some(term) => data.push(term),
                None => {
                    data.truncate(start);
                    return;
                }
            }
        }
    });
    failed?;
    sort_rows(width, &mut data, &mut scratch, work)?;
    data.shrink_to_fit();
    held.add(data.heap_bytes())?;
    Ok(Index { width, data })
}
