use std::sync::Arc;

use serde::Serialize;

use crate::facts::Value;
use crate::query::cursor::Chunk;
use crate::query::encode::{self, Handles, Stream, Writer};
use crate::query::engine::{Failure, reported};
use crate::query::facts::engine::FactEngine;
use crate::query::facts::plan::VSort;
use crate::query::facts::rows::Rows;
use crate::util::stack::deeper;
use crate::work::{Done, Fail, Stats, Ticket, Work, error};

/// What is left of an answer to write, one item at a time.
pub trait Items: Send {
    /// The answer's sort, as its chunks name it.
    fn sort(&self) -> &'static str;

    fn done(&self) -> bool;

    /// Writes the next item.
    fn write(&mut self, writer: &mut Writer, engine: &FactEngine) -> Done<()>;

    /// Moves past the item last written.
    fn advance(&mut self, _engine: &FactEngine, _work: &mut Work) {}
}

/// Items of a list held whole, each written from its place in it.
pub type WriteAt<T> = fn(&T, usize, &mut Writer, &FactEngine) -> Done<()>;

pub struct Indexed<T> {
    sort: &'static str,
    list: T,
    at: usize,
    len: usize,
    write: WriteAt<T>,
    _held: Ticket,
}

impl<T: Send> Indexed<T> {
    pub fn boxed(
        sort: &'static str,
        list: T,
        len: usize,
        write: WriteAt<T>,
        held: Ticket,
    ) -> Box<dyn Items>
    where
        T: 'static,
    {
        Box::new(Indexed {
            sort,
            list,
            at: 0,
            len,
            write,
            _held: held,
        })
    }
}

impl<T: Send> Items for Indexed<T> {
    fn sort(&self) -> &'static str {
        self.sort
    }

    fn done(&self) -> bool {
        self.at >= self.len
    }

    fn write(&mut self, writer: &mut Writer, engine: &FactEngine) -> Done<()> {
        (self.write)(&self.list, self.at, writer, engine)
    }

    fn advance(&mut self, _engine: &FactEngine, _work: &mut Work) {
        self.at += 1;
    }
}

/// Rows written a row at a time, a factorised prefix's tail read from where it was left.
pub struct RowItems {
    rows: Arc<Rows>,
    sorts: Vec<VSort>,
    at: usize,
    // The tail term the next row of prefix `at` holds at least.
    from: u32,
    row: Vec<u32>,
}

impl RowItems {
    pub fn new(rows: Arc<Rows>, sorts: Vec<VSort>) -> RowItems {
        RowItems {
            row: vec![0; rows.width],
            rows,
            sorts,
            at: 0,
            from: 0,
        }
    }

    // Places the next row in `row`, moving past emptied tails: whether there is one.
    fn next(&mut self) -> bool {
        let rows = &self.rows;
        match &rows.tails {
            None if rows.width == 0 => self.at == 0 && !rows.data.is_empty(),
            None => {
                let start = self.at * rows.width;
                match rows.data.get(start..start + rows.width) {
                    Some(row) => {
                        self.row.copy_from_slice(row);
                        true
                    }
                    None => false,
                }
            }
            Some(tails) => {
                let prefix = rows.width - 1;
                while let Some(tail) = tails.get(self.at) {
                    if let Some(last) = tail.iter_from(self.from).next() {
                        self.row[..prefix]
                            .copy_from_slice(&rows.data[self.at * prefix..(self.at + 1) * prefix]);
                        self.row[prefix] = last;
                        return true;
                    }
                    self.at += 1;
                    self.from = 0;
                }
                false
            }
        }
    }
}

impl Items for RowItems {
    fn sort(&self) -> &'static str {
        "rows"
    }

    fn done(&self) -> bool {
        let rows = &self.rows;
        match &rows.tails {
            None if rows.width == 0 => self.at > 0 || rows.data.is_empty(),
            None => (self.at + 1) * rows.width > rows.data.len(),
            Some(tails) => {
                tails[self.at.min(tails.len())..]
                    .iter()
                    .enumerate()
                    .all(|(at, tail)| match at {
                        0 => tail.iter_from(self.from).next().is_none(),
                        _ => tail.is_empty(),
                    })
            }
        }
    }

    fn write(&mut self, writer: &mut Writer, engine: &FactEngine) -> Done<()> {
        if !self.next() {
            return error("rows are written until done");
        }
        row(writer, engine, &self.sorts, &self.row)
    }

    fn advance(&mut self, _engine: &FactEngine, _work: &mut Work) {
        match &self.rows.tails {
            None => self.at += 1,
            Some(_) => self.from = self.row[self.rows.width - 1] + 1,
        }
    }
}

/// Writes a term's JSON, each piece after a comma but the first: a workspace is two pieces,
/// its graph and its number.
pub fn pieces(
    writer: &mut Writer,
    engine: &FactEngine,
    sort: &VSort,
    term: u32,
    first: &mut bool,
) -> Done<()> {
    let mut piece = |writer: &mut Writer| {
        if !*first {
            writer.raw(",");
        }
        *first = false;
    };
    let space = &engine.space;
    match sort {
        VSort::Group => {
            piece(writer);
            writer.number(term - space.dependencies);
        }
        VSort::Workspace => {
            let (graph, workspace) = space.workspace(term);
            piece(writer);
            writer.number(graph);
            piece(writer);
            writer.number(workspace);
        }
        VSort::Value(_) => {
            piece(writer);
            value(writer, engine.document.values().get(space.value(term)))?;
        }
        _ => {
            piece(writer);
            writer.number(term);
        }
    }
    Ok(())
}

/// A term's JSON as one: a workspace's pieces in a list.
pub fn single(writer: &mut Writer, engine: &FactEngine, sort: &VSort, term: u32) -> Done<()> {
    let listed = matches!(sort, VSort::Workspace);
    if listed {
        writer.raw("[");
    }
    pieces(writer, engine, sort, term, &mut true)?;
    if listed {
        writer.raw("]");
    }
    Ok(())
}

pub fn row(writer: &mut Writer, engine: &FactEngine, sorts: &[VSort], terms: &[u32]) -> Done<()> {
    writer.raw("[");
    let mut first = true;
    for (sort, &term) in sorts.iter().zip(terms) {
        pieces(writer, engine, sort, term, &mut first)?;
    }
    writer.raw("]");
    Ok(())
}

pub fn value(writer: &mut Writer, written: Value<'_>) -> Done<()> {
    match written {
        Value::Null => writer.raw("null"),
        Value::Bool(flag) => writer.bool(flag),
        Value::Number(text) => writer.raw(text),
        Value::Text(text) => writer.json(text),
        Value::List(list) => {
            writer.raw("[");
            for (at, item) in list.iter().enumerate() {
                writer.element()?;
                writer.comma(at);
                deeper(|| value(writer, item))?;
            }
            writer.raw("]");
        }
        Value::Object(object) => {
            writer.raw("{");
            for (at, (name, member)) in object.iter().enumerate() {
                writer.element()?;
                writer.comma(at);
                writer.json(name);
                writer.raw(":");
                deeper(|| value(writer, member))?;
            }
            writer.raw("}");
        }
    }
    Ok(())
}

struct Streaming<'a> {
    items: &'a mut dyn Items,
    engine: &'a FactEngine,
}

impl Stream for Streaming<'_> {
    fn done(&self) -> bool {
        self.items.done()
    }

    fn write(&mut self, writer: &mut Writer) -> Done<()> {
        self.items.write(writer, self.engine)
    }

    fn advance(&mut self, work: &mut Work) {
        self.items.advance(self.engine, work);
    }
}

/// Terms a caveat names, apart by sort, each ascending; an empty list is left out.
#[derive(Serialize, Default, Debug, PartialEq, Eq)]
pub struct Flagged {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<u32>,
}

impl Flagged {
    /// From terms given as whether each is a group, then its number.
    pub fn of(terms: impl Iterator<Item = (bool, u32)>) -> Flagged {
        let mut flagged = Flagged::default();
        for (group, term) in terms {
            match group {
                true => flagged.groups.push(term),
                false => flagged.dependencies.push(term),
            }
        }
        flagged.dependencies.sort_unstable();
        flagged.groups.sort_unstable();
        flagged
    }

    pub fn is_empty(&self) -> bool {
        self.dependencies.is_empty() && self.groups.is_empty()
    }

    fn bytes(&self) -> usize {
        (self.dependencies.capacity() + self.groups.capacity()) * size_of::<u32>()
    }
}

#[derive(Serialize)]
struct Problem<'a> {
    kind: &'static str,
    #[serde(flatten)]
    terms: &'a Flagged,
}

/// How a fact run ended, once its answer is written.
pub struct FactAnswer {
    pub outcome: Result<(), Failure>,
    pub unresolved: Flagged,
    pub incomplete: Flagged,
    pub stats: Stats,
}

/// A fact run's answer, written a chunk at a time, metered as the run.
pub struct FactCursor {
    items: Option<Box<dyn Items>>,
    outcome: Result<(), Failure>,
    unresolved: Flagged,
    incomplete: Flagged,
    caveat: Ticket,
    work: Work,
    // Written past the last chunk's bytes; it opens the next one.
    carried: Option<Vec<u8>>,
    writing: Ticket,
    opened: bool,
    ended: bool,
}

impl FactCursor {
    pub(crate) fn new(
        outcome: Done<Box<dyn Items>>,
        (unresolved, incomplete): (Flagged, Flagged),
        mut work: Work,
    ) -> Done<FactCursor> {
        let (mut items, mut outcome) = match reported(outcome)? {
            Ok(items) => (Some(items), Ok(())),
            Err(failure) => (None, Err(failure)),
        };
        let mut caveat = work.ticket();
        let bytes = unresolved.bytes() + incomplete.bytes();
        if let Err(fail) = caveat.resize(bytes)
            && outcome.is_ok()
        {
            outcome = Err(failure(fail)?);
            items = None;
        }
        work.pause();
        Ok(FactCursor {
            items,
            outcome,
            unresolved,
            incomplete,
            caveat,
            writing: work.ticket(),
            work,
            carried: None,
            opened: false,
            ended: false,
        })
    }

    pub fn into_answer(self) -> FactAnswer {
        FactAnswer {
            stats: self.work.stats(),
            outcome: self.outcome,
            unresolved: self.unresolved,
            incomplete: self.incomplete,
        }
    }

    pub fn stats(&self) -> Stats {
        self.work.stats()
    }

    /// The next run of items, of at most `max_bytes` or one item, then the end. A chunk's JSON
    /// is at most `largest` bytes, or the run fails `memory`. The run's clock stops between
    /// calls.
    pub fn next(&mut self, engine: &FactEngine, max_bytes: usize, largest: usize) -> Done<Chunk> {
        if self.ended {
            return error("The query's stream has ended");
        }
        self.work.resume();
        let chunk = self.write(engine, max_bytes, largest);
        self.work.pause();
        if chunk.is_err() {
            self.ended = true;
            engine.settle();
        }
        chunk
    }

    fn write(&mut self, engine: &FactEngine, max_bytes: usize, largest: usize) -> Done<Chunk> {
        if let Some(items) = &mut self.items
            && (!self.opened || self.carried.is_some() || !items.done())
        {
            let opening = format!(
                r#"{{"chunk":"items","value":{{"sort":"{}","items":["#,
                items.sort()
            );
            let mut writer =
                Writer::framed(&mut self.work, &mut self.writing, (opening, "]}}"), largest);
            let mut streaming = Streaming {
                items: &mut **items,
                engine,
            };
            let (written, failed) = writer.stream(&mut streaming, &mut self.carried, max_bytes);
            let json = writer.finish();
            if let Some(fail) = failed {
                self.fail(fail)?;
                if written == 0 {
                    return self.end(engine, largest);
                }
            }
            self.opened = true;
            return Ok(Chunk {
                json,
                handles: Handles::default(),
                end: false,
            });
        }
        self.end(engine, largest)
    }

    fn fail(&mut self, fail: Fail) -> Done<()> {
        self.items = None;
        self.carried = None;
        self.outcome = Err(failure(fail)?);
        Ok(())
    }

    // The end is held at its longest before its stats are read, so `held` counts it.
    fn end(&mut self, engine: &FactEngine, largest: usize) -> Done<Chunk> {
        self.ended = true;
        self.items = None;
        let longest = self.fit(largest)?;
        if let Err(fail) = self.writing.resize(longest) {
            if self.outcome.is_ok() {
                self.fail(fail)?;
            }
            self.fit(largest)?;
        }
        self.work.unpin();
        engine.settle();
        Ok(Chunk {
            json: self.end_json(&self.work.stats()),
            handles: Handles::default(),
            end: true,
        })
    }

    // Measured with its stats at their longest, so its stats never decide.
    fn fit(&mut self, largest: usize) -> Done<usize> {
        let longest = self.end_json(&encode::LONGEST_STATS).len();
        if longest <= largest {
            return Ok(longest);
        }
        if self.outcome.is_ok() {
            self.fail(encode::too_long(largest))?;
        }
        self.unresolved = Flagged::default();
        self.incomplete = Flagged::default();
        self.caveat.shrink(0);
        let longest = self.end_json(&encode::LONGEST_STATS).len();
        match &self.outcome {
            Err(failure) if longest > largest => encode::unheld(failure, largest),
            _ => Ok(longest),
        }
    }

    fn end_json(&self, stats: &Stats) -> String {
        let problems = [
            ("unresolved", &self.unresolved),
            ("incomplete", &self.incomplete),
        ]
        .into_iter()
        .filter(|(_, terms)| !terms.is_empty())
        .map(|(kind, terms)| Problem { kind, terms })
        .collect();
        encode::end_chunk_of(self.outcome.as_ref().map(|&()| ()), problems, stats)
    }
}

// What the query or the data rule out, as a run reports it; the rest is thrown.
fn failure(fail: Fail) -> Done<Failure> {
    match reported::<()>(Err(fail))? {
        Err(failure) => Ok(failure),
        Ok(()) => unreachable!("a failure is reported as one"),
    }
}
