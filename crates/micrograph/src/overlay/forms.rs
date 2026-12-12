use crate::overlay::error::{Read, refused};
use crate::overlay::json::{Ascending, Id, Pool, View, position};
use crate::util::bytes::HeapBytes;
use crate::util::js::number;

const BASE: usize = 62;

fn digit_of(unit: u16) -> Option<usize> {
    match unit {
        0x30..=0x39 => Some(usize::from(unit - 0x30)),
        0x61..=0x7a => Some(usize::from(unit - 0x61) + 10),
        0x41..=0x5a => Some(usize::from(unit - 0x41) + 36),
        _ => None,
    }
}

pub fn width_of(symbols: usize) -> usize {
    let mut width = 1;
    let mut reach = BASE;
    while reach < symbols {
        width += 1;
        reach = reach.saturating_mul(BASE);
    }
    width
}

pub fn column_width(values: usize, sparse: bool) -> usize {
    width_of(if sparse { values } else { values + 1 })
}

/// A non-negative integer of any size, as `isPosition` takes it.
pub fn is_position(value: f64) -> bool {
    position(value).is_some()
}

/// A value as `String(value)` writes it.
pub fn js_string(pool: &Pool, value: Id) -> String {
    match pool.view(value) {
        View::Null => "null".to_string(),
        View::Absent => "undefined".to_string(),
        View::Bool(value) => value.to_string(),
        View::Number(value) => number(value),
        View::Text(text) => text.to_string(),
        View::Array(elements) => elements
            .iter()
            .map(|&element| match pool.view(element) {
                View::Null | View::Absent => String::new(),
                _ => js_string(pool, element),
            })
            .collect::<Vec<_>>()
            .join(","),
        View::Object(_) => "[object Object]".to_string(),
    }
}

/// A record member as read: its list out of its chunks, or what was written in its place.
#[derive(Clone)]
pub enum Member {
    Absent,
    List(Vec<Id>),
    Other,
}

impl Member {
    fn present(&self) -> bool {
        !matches!(self, Member::Absent)
    }

    fn list(&self) -> Option<&[Id]> {
        match self {
            Member::List(list) => Some(list),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub enum Column {
    Absent,
    Text(String),
    Other,
}

/// A scoped record's members that give its form (§8 Forms), lists read out of their chunks.
#[derive(Clone)]
pub struct FormRecord {
    pub at: Member,
    pub lengths: Member,
    pub values: Member,
    pub entries: Member,
    pub column: Column,
}

pub enum Symbols {
    Narrow(Vec<u8>),
    Middle(Vec<u16>),
    Wide(Vec<u32>),
}

impl Symbols {
    fn of(count: usize, symbols: usize) -> Symbols {
        if symbols <= 1 << 8 {
            Symbols::Narrow(vec![0; count])
        } else if symbols <= 1 << 16 {
            Symbols::Middle(vec![0; count])
        } else {
            Symbols::Wide(vec![0; count])
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Symbols::Narrow(read) => read.len(),
            Symbols::Middle(read) => read.len(),
            Symbols::Wide(read) => read.len(),
        }
    }

    pub fn get(&self, at: usize) -> usize {
        match self {
            Symbols::Narrow(read) => usize::from(read[at]),
            Symbols::Middle(read) => usize::from(read[at]),
            Symbols::Wide(read) => read[at] as usize,
        }
    }

    // `symbol` is below the count the store was sized for.
    #[allow(clippy::cast_possible_truncation)]
    fn set(&mut self, at: usize, symbol: usize) {
        match self {
            Symbols::Narrow(read) => read[at] = symbol as u8,
            Symbols::Middle(read) => read[at] = symbol as u16,
            Symbols::Wide(read) => read[at] = symbol as u32,
        }
    }

    fn shrink_to_fit(&mut self) {
        match self {
            Symbols::Narrow(read) => read.shrink_to_fit(),
            Symbols::Middle(read) => read.shrink_to_fit(),
            Symbols::Wide(read) => read.shrink_to_fit(),
        }
    }
}

impl HeapBytes for Symbols {
    fn heap_bytes(&self) -> usize {
        match self {
            Symbols::Narrow(read) => read.heap_bytes(),
            Symbols::Middle(read) => read.heap_bytes(),
            Symbols::Wide(read) => read.heap_bytes(),
        }
    }
}

enum Layout {
    /// Each subject at `positions[k]` has `listed[k]`, or `listed[symbols[k]]`.
    Sparse {
        positions: Vec<f64>,
        symbols: Option<Symbols>,
    },
    Entries,
    Column {
        symbols: Symbols,
    },
    Runs {
        symbols: Symbols,
        starts: Vec<f64>,
    },
}

/// A record's form as written, never expanded per subject.
pub struct Reading {
    pub listed: Vec<Id>,
    pub valued: usize,
    /// Each index into `listed` some subject has, in the order subjects first have it.
    pub used: Vec<usize>,
    layout: Layout,
}

pub fn last_at_most(sorted: &[f64], value: f64) -> Option<usize> {
    sorted.partition_point(|&each| each <= value).checked_sub(1)
}

impl Reading {
    pub fn index_at(&self, position: f64) -> Option<usize> {
        let none = self.listed.len();
        match &self.layout {
            Layout::Sparse { positions, symbols } => {
                let k = last_at_most(positions, position)?;
                if positions[k] != position {
                    return None;
                }
                Some(symbols.as_ref().map_or(k, |symbols| symbols.get(k)))
            }
            Layout::Entries => {
                (is_position(position) && position < none as f64).then_some(position as usize)
            }
            Layout::Column { symbols } => {
                let at = position as usize;
                (is_position(position) && at < symbols.len())
                    .then(|| symbols.get(at))
                    .filter(|&symbol| symbol != none)
            }
            Layout::Runs { symbols, starts } => {
                let run = last_at_most(starts, position)?;
                (run < symbols.len())
                    .then(|| symbols.get(run))
                    .filter(|&symbol| symbol != none)
            }
        }
    }

    /// The positions of the subjects with a value, in order.
    pub fn positions(&self) -> Box<dyn Iterator<Item = f64> + '_> {
        let none = self.listed.len();
        match &self.layout {
            Layout::Sparse { positions, .. } => Box::new(positions.iter().copied()),
            Layout::Entries => Box::new((0..none).map(|at| at as f64)),
            Layout::Column { symbols } => Box::new(
                (0..symbols.len())
                    .filter(move |&at| symbols.get(at) != none)
                    .map(|at| at as f64),
            ),
            Layout::Runs { symbols, starts } => Box::new(
                (0..symbols.len())
                    .filter(move |&run| symbols.get(run) != none)
                    .flat_map(move |run| {
                        let (start, end) = (starts[run] as u64, starts[run + 1] as u64);
                        (start..end).map(|position| position as f64)
                    }),
            ),
        }
    }

    pub fn shrink_to_fit(&mut self) {
        self.listed.shrink_to_fit();
        self.used.shrink_to_fit();
        match &mut self.layout {
            Layout::Sparse { positions, symbols } => {
                positions.shrink_to_fit();
                if let Some(symbols) = symbols {
                    symbols.shrink_to_fit();
                }
            }
            Layout::Entries => {}
            Layout::Column { symbols } => symbols.shrink_to_fit(),
            Layout::Runs { symbols, starts } => {
                symbols.shrink_to_fit();
                starts.shrink_to_fit();
            }
        }
    }
}

impl HeapBytes for Reading {
    fn heap_bytes(&self) -> usize {
        self.listed.heap_bytes()
            + self.used.heap_bytes()
            + match &self.layout {
                Layout::Sparse { positions, symbols } => {
                    positions.heap_bytes() + symbols.heap_bytes()
                }
                Layout::Entries => 0,
                Layout::Column { symbols } => symbols.heap_bytes(),
                Layout::Runs { symbols, starts } => symbols.heap_bytes() + starts.heap_bytes(),
            }
    }
}

fn unfit<T>(name: &str, detail: impl Into<String>) -> Read<T> {
    refused("O2", name, detail)
}

fn read_values(name: &str, pool: &Pool, values: &Member, in_order: bool) -> Read<Vec<Id>> {
    let Some(listed) = values.list().filter(|listed| !listed.is_empty()) else {
        return unfit(name, "has no values");
    };
    if in_order {
        let mut ascending = Ascending::default();
        if !listed.iter().all(|&value| ascending.next(pool, value)) {
            return refused("O3", name, "has values out of order or repeated");
        }
    }
    Ok(listed.to_vec())
}

fn read_symbols(name: &str, column: &Column, count: f64, symbols: usize) -> Read<Symbols> {
    let width = width_of(symbols);
    let units: Option<Vec<u16>> = match column {
        Column::Text(text) => Some(text.encode_utf16().collect()),
        _ => None,
    };
    let fits = |units: &Vec<u16>| Some(units.len()) == (count as usize).checked_mul(width);
    let Some(units) = units.filter(fits) else {
        return unfit(
            name,
            format!(
                "has a column that is not {} symbols of {width}",
                number(count)
            ),
        );
    };
    let count = count as usize;
    let mut read = Symbols::of(count, symbols);
    for (at, symbol) in units.chunks_exact(width).enumerate() {
        let mut index = 0usize;
        for &unit in symbol {
            let Some(digit) = digit_of(unit) else {
                return unfit(name, "has a column with a non-digit");
            };
            index = index.saturating_mul(BASE).saturating_add(digit);
        }
        if index >= symbols {
            return unfit(name, format!("has no value {index}"));
        }
        read.set(at, index);
    }
    Ok(read)
}

fn read_positions(name: &str, pool: &Pool, at: &Member, subjects: f64) -> Read<Vec<f64>> {
    let Some(gaps) = at.list().filter(|gaps| !gaps.is_empty()) else {
        return unfit(name, "has no positions");
    };
    let mut positions = Vec::with_capacity(gaps.len());
    let mut position = -1.0;
    for (k, &gap) in gaps.iter().enumerate() {
        let least = if k == 0 { 0.0 } else { 1.0 };
        let Some(step) = pool
            .as_number(gap)
            .filter(|&step| is_position(step) && step >= least)
        else {
            return unfit(name, format!("has a gap {}", js_string(pool, gap)));
        };
        position = if k == 0 { step } else { position + step };
        if position >= subjects {
            return unfit(
                name,
                format!("names subject {} of {}", number(position), number(subjects)),
            );
        }
        positions.push(position);
    }
    Ok(positions)
}

fn first_uses(symbols: &Symbols, none: usize) -> (Vec<usize>, usize) {
    let mut seen = vec![false; none];
    let mut used = Vec::new();
    let mut valued = 0;
    for at in 0..symbols.len() {
        let symbol = symbols.get(at);
        if symbol != none {
            valued += 1;
            if !seen[symbol] {
                seen[symbol] = true;
                used.push(symbol);
            }
        }
    }
    (used, valued)
}

fn no_form<T>(name: &str) -> Read<T> {
    unfit(name, "is in no form")
}

/// Reads a record's form over `subjects` subjects (O2); `in_order`, checks
/// that `values` are in order, as an overlay's own records hold them.
pub fn read_form(
    name: &str,
    pool: &Pool,
    record: &FormRecord,
    subjects: f64,
    in_order: bool,
) -> Read<Reading> {
    let FormRecord {
        at,
        lengths,
        values,
        entries,
        column,
    } = record;
    let column_present = !matches!(column, Column::Absent);
    if at.present() {
        if lengths.present() {
            return no_form(name);
        }
        let positions = read_positions(name, pool, at, subjects)?;
        if entries.present() {
            let Some(listed) = entries.list() else {
                return no_form(name);
            };
            if values.present() || column_present || listed.len() != positions.len() {
                return no_form(name);
            }
            return Ok(Reading {
                listed: listed.to_vec(),
                valued: positions.len(),
                used: (0..listed.len()).collect(),
                layout: Layout::Sparse {
                    positions,
                    symbols: None,
                },
            });
        }
        let listed = read_values(name, pool, values, in_order)?;
        let symbols = read_symbols(name, column, positions.len() as f64, listed.len())?;
        let (used, _) = first_uses(&symbols, listed.len());
        return Ok(Reading {
            listed,
            valued: positions.len(),
            used,
            layout: Layout::Sparse {
                positions,
                symbols: Some(symbols),
            },
        });
    }
    if entries.present() {
        let Some(listed) = entries.list() else {
            return no_form(name);
        };
        if values.present() || column_present || lengths.present() {
            return no_form(name);
        }
        if listed.is_empty() || listed.len() as f64 != subjects {
            return unfit(
                name,
                format!(
                    "has {} entries for {} subjects",
                    listed.len(),
                    number(subjects)
                ),
            );
        }
        return Ok(Reading {
            listed: listed.to_vec(),
            valued: listed.len(),
            used: (0..listed.len()).collect(),
            layout: Layout::Entries,
        });
    }
    let listed = read_values(name, pool, values, in_order)?;
    let none = listed.len();
    if !lengths.present() {
        let symbols = read_symbols(name, column, subjects, none + 1)?;
        let (used, valued) = first_uses(&symbols, none);
        return Ok(Reading {
            listed,
            valued,
            used,
            layout: Layout::Column { symbols },
        });
    }
    let Some(runs) = lengths.list().filter(|runs| !runs.is_empty()) else {
        return unfit(name, "has no run lengths");
    };
    let symbols = read_symbols(name, column, runs.len() as f64, none + 1)?;
    let mut starts = Vec::with_capacity(runs.len() + 1);
    starts.push(0.0);
    let mut valued = 0usize;
    for (run, &length) in runs.iter().enumerate() {
        let start = starts[run];
        let fits = pool.as_number(length).filter(|&length| {
            is_position(length)
                && length >= 1.0
                && start + length <= subjects
                && !(run > 0 && symbols.get(run - 1) == symbols.get(run))
        });
        let Some(length) = fits else {
            return unfit(name, format!("has a run {}", js_string(pool, length)));
        };
        starts.push(start + length);
        if symbols.get(run) != none {
            valued += length as usize;
        }
    }
    let end = starts[runs.len()];
    if end != subjects {
        return unfit(
            name,
            format!(
                "has runs over {} of {} subjects",
                number(end),
                number(subjects)
            ),
        );
    }
    let (used, _) = first_uses(&symbols, none);
    Ok(Reading {
        listed,
        valued,
        used,
        layout: Layout::Runs { symbols, starts },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_hold_every_symbol() {
        assert_eq!(width_of(62), 1);
        assert_eq!(width_of(63), 2);
        assert_eq!(column_width(61, false), 1);
        assert_eq!(column_width(62, false), 2);
    }

    #[test]
    fn reads_runs_and_sparse_columns() {
        let mut pool = Pool::default();
        let a = pool.text("a").unwrap();
        let b = pool.text("b").unwrap();
        let [one, two] = [1.0, 2.0].map(|n| pool.number(n).unwrap());
        let runs = FormRecord {
            at: Member::Absent,
            lengths: Member::List(vec![two, one, two]),
            values: Member::List(vec![a, b]),
            entries: Member::Absent,
            column: Column::Text("120".into()),
        };
        let reading = read_form("x", &pool, &runs, 5.0, true).unwrap();
        let read: Vec<Option<usize>> = (0..5).map(|at| reading.index_at(at as f64)).collect();
        assert_eq!(read, [Some(1), Some(1), None, Some(0), Some(0)]);
        assert_eq!(
            reading.positions().collect::<Vec<_>>(),
            [0.0, 1.0, 3.0, 4.0]
        );
        assert_eq!((reading.valued, reading.used.clone()), (4, vec![1, 0]));

        let zero = pool.number(0.0).unwrap();
        let sparse = FormRecord {
            at: Member::List(vec![zero, two]),
            lengths: Member::Absent,
            values: Member::List(vec![a, b]),
            entries: Member::Absent,
            column: Column::Text("10".into()),
        };
        let reading = read_form("x", &pool, &sparse, 3.0, true).unwrap();
        let read: Vec<Option<usize>> = (0..3).map(|at| reading.index_at(at as f64)).collect();
        assert_eq!(read, [Some(1), None, Some(0)]);

        let unsorted = FormRecord {
            values: Member::List(vec![b, a]),
            ..sparse
        };
        let Err(refusal) = read_form("x", &pool, &unsorted, 3.0, true) else {
            panic!("values out of order were read");
        };
        assert!(
            matches!(refusal, crate::overlay::error::Refusal::Overlay(error) if error.message() == "O3: overlay x has values out of order or repeated")
        );
    }
}
