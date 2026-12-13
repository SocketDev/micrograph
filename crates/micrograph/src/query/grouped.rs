use rustc_hash::FxHashMap as HashMap;

use crate::overlay::json::{PARSED_BYTES, Pool};
use crate::query::overlays::OverlayValues;
use crate::query::subjects::{Lift, Space, SubjectSet, charge_sort};
use crate::util::bytes::HeapBytes;
use crate::util::js::compare_code_units;
use crate::work::{Done, Held, Ticket, Work, error};

/// A `countBy` item: a key's canonical JSON and how many subjects have it, or how many have none.
pub enum Grouped {
    Key(String, usize),
    None(usize),
}

impl HeapBytes for Grouped {
    fn heap_bytes(&self) -> usize {
        match self {
            Grouped::Key(key, _) => key.heap_bytes(),
            Grouped::None(_) => 0,
        }
    }
}

const UNREAD: u32 = u32::MAX;
const KEYLESS: u32 = u32::MAX - 1;

/// `countBy`'s items, and with `subjects` each item's subjects.
pub struct CountedBy {
    pub grouped: Vec<Grouped>,
    pub listed: Option<Listed>,
}

impl HeapBytes for CountedBy {
    fn heap_bytes(&self) -> usize {
        self.grouped.heap_bytes()
    }
}

/// The input's subjects, and item `i`'s as the subject-order ranks
/// `ranks[starts[i]..starts[i + 1]]` among them.
pub struct Listed {
    subjects: Ordered,
    ranks: Vec<u32>,
    starts: Vec<usize>,
    _held: Ticket,
}

impl Listed {
    fn new(
        subjects: Ordered,
        ranks: Vec<u32>,
        grouped: &[Grouped],
        mut held: Ticket,
    ) -> Done<Listed> {
        let mut starts = Vec::new();
        held.room(&mut starts, grouped.len() + 1)?;
        starts.push(0);
        for item in grouped {
            let (Grouped::Key(_, count) | Grouped::None(count)) = item;
            starts.push(starts[starts.len() - 1] + count);
        }
        Ok(Listed {
            subjects,
            ranks,
            starts,
            _held: held,
        })
    }

    pub fn subjects(&self, item: usize) -> impl Iterator<Item = &[i32]> {
        self.ranks[self.starts[item]..self.starts[item + 1]]
            .iter()
            .map(|&rank| self.subjects.path(rank as usize))
    }
}

/// A set's paths of one width, flat as they were met, and their indices in subject order.
struct Ordered {
    width: usize,
    paths: Vec<i32>,
    order: Held<u32>,
    _held: Ticket,
}

impl Ordered {
    fn of(space: &mut Space, input: &SubjectSet, work: &mut Work) -> Done<Ordered> {
        let width = space.shape_by(space.shape_at(&input.kind)?).width();
        let mut held = work.ticket();
        let mut paths = Vec::new();
        input.each_path(space, work, &mut |_, path| {
            if path.len() != width {
                return error(format!("{} lists no subject {path:?}", input.kind));
            }
            held.room(&mut paths, width)?;
            paths.extend_from_slice(path);
            Ok(())
        })?;
        let count = paths.len() / width;
        let _slices = work.take(count * size_of::<&[i32]>())?;
        let slices: Vec<&[i32]> = paths.chunks_exact(width).collect();
        let order = space.subject_order(&input.kind, &slices, work)?;
        if order.len() != count {
            return error(format!("{} lists a path that is no subject", input.kind));
        }
        drop(slices);
        Ok(Ordered {
            width,
            paths,
            order,
            _held: held,
        })
    }

    fn len(&self) -> usize {
        self.order.len()
    }

    fn path(&self, rank: usize) -> &[i32] {
        let at = self.order[rank] as usize * self.width;
        &self.paths[at..at + self.width]
    }
}

/// The keys of the values a subject holds, each value's key read once.
struct Keyer<'a> {
    values: &'a OverlayValues,
    index: Index,
    keys: Keys,
    found: Vec<u32>,
    overlay: &'a str,
    by: &'a [String],
    steps: &'a [Lift],
}

impl<'a> Keyer<'a> {
    fn new(
        space: &mut Space,
        values: &'a OverlayValues,
        kind: &str,
        (overlay, by, steps): (&'a str, &'a [String], &'a [Lift]),
        work: &mut Work,
    ) -> Done<Keyer<'a>> {
        let kind = steps.last().map_or(kind, |lift| lift.to.as_str());
        let width = space.shape_by(space.shape_at(kind)?).width();
        let index = Index::of(values, width, work)?;
        let mut keys = Keys {
            of: Vec::new(),
            texts: Vec::new(),
            numbers: HashMap::default(),
            pool: Pool::default(),
            parsed: work.ticket(),
            held: work.ticket(),
        };
        keys.held.room(&mut keys.of, values.texts().len())?;
        keys.of.resize(values.texts().len(), UNREAD);
        Ok(Keyer {
            values,
            index,
            keys,
            found: Vec::new(),
            overlay,
            by,
            steps,
        })
    }

    /// The distinct keys of `path`'s values, ascending by key number.
    fn keys_of(&mut self, space: &mut Space, path: &[i32], work: &mut Work) -> Done<&[u32]> {
        self.found.clear();
        if self.steps.is_empty() {
            self.keyed_at(path, work)?;
        } else {
            for lifted in space.lifted_through(self.steps, path)? {
                self.keyed_at(&lifted, work)?;
            }
        }
        charge_sort(self.found.len(), work)?;
        self.found.sort_unstable();
        self.found.dedup();
        Ok(&self.found)
    }

    fn keyed_at(&mut self, path: &[i32], work: &mut Work) -> Done<()> {
        work.steps(path.len())?;
        for number in self.index.numbers(path) {
            work.one()?;
            let key = self
                .keys
                .of(self.values, number, (self.overlay, self.by), work)?;
            if key != KEYLESS {
                self.keys.held.room(&mut self.found, 1)?;
                self.found.push(key);
            }
        }
        Ok(())
    }

    /// The keys with a count, in their canonical JSON's code-unit order.
    fn ordered(&self, counts: &[usize], work: &mut Work) -> Done<(Vec<usize>, Ticket)> {
        let texts = &self.keys.texts;
        let held = work.take(texts.len() * size_of::<usize>())?;
        let mut order: Vec<usize> = (0..texts.len())
            .filter(|&key| counts.get(key).is_some_and(|&count| count > 0))
            .collect();
        charge_sort(order.len(), work)?;
        order.sort_unstable_by(|&a, &b| compare_code_units(&texts[a], &texts[b]));
        Ok((order, held))
    }

    /// The items, then each key's count replaced by where its subjects start
    /// among the keyed ones.
    fn items(
        &mut self,
        counts: &mut [usize],
        none: usize,
        scratch: &mut Ticket,
        work: &mut Work,
    ) -> Done<Vec<Grouped>> {
        let (order, _order) = self.ordered(counts, work)?;
        let mut grouped = Vec::new();
        scratch.room(&mut grouped, order.len() + 1)?;
        let mut start = 0;
        for key in order {
            work.one()?;
            let text = std::mem::take(&mut self.keys.texts[key]);
            grouped.push(Grouped::Key(text, counts[key]));
            (counts[key], start) = (start, start + counts[key]);
        }
        grouped.extend(none_item(none));
        Ok(grouped)
    }
}

fn none_item(none: usize) -> Option<Grouped> {
    (none > 0).then_some(Grouped::None(none))
}

fn counted(counts: &mut Vec<usize>, key: u32, held: &mut Ticket) -> Done<()> {
    let key = key as usize;
    if key >= counts.len() {
        held.room(counts, key + 1 - counts.len())?;
        counts.resize(key + 1, 0);
    }
    counts[key] += 1;
    Ok(())
}

/// Per key, the subjects of `input` holding a value with that key, each once; `held` is
/// those of `input` holding any value, and `steps` lift them to the overlay's kind.
pub fn count_by(
    space: &mut Space,
    values: &OverlayValues,
    (input, held): (&SubjectSet, &SubjectSet),
    asked: (&str, &[String], &[Lift]),
    work: &mut Work,
) -> Done<CountedBy> {
    let mut keyer = Keyer::new(space, values, &held.kind, asked, work)?;
    let mut counts: Vec<usize> = Vec::new();
    let mut tallied = work.ticket();
    let mut keyed = 0;
    let shape = space.shape_at(&held.kind)?;
    held.each_row(space, work, &mut |space, work, row| {
        space.each_row_path(shape, row, work, &mut |space, work, path| {
            let found = keyer.keys_of(space, path, work)?;
            keyed += usize::from(!found.is_empty());
            for &key in found {
                counted(&mut counts, key, &mut tallied)?;
            }
            Ok(())
        })
    })?;
    let total = count(space, input, work)?;
    let grouped = keyer.items(&mut counts, total - keyed, &mut tallied, work)?;
    Ok(CountedBy {
        grouped,
        listed: None,
    })
}

/// `count_by` with each item's subjects: every subject of `input` is read in
/// subject order, and each (key, subject) pair held until it is placed; with
/// no values, every subject in one item.
pub fn count_by_listed(
    space: &mut Space,
    values: Option<&OverlayValues>,
    input: &SubjectSet,
    asked: (&str, &[String], &[Lift]),
    work: &mut Work,
) -> Done<CountedBy> {
    let subjects = Ordered::of(space, input, work)?;
    let mut keyer = match values {
        Some(values) => Some(Keyer::new(space, values, &input.kind, asked, work)?),
        None => None,
    };
    let mut scratch = work.ticket();
    let mut counts: Vec<usize> = Vec::new();
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    let mut none = 0;
    for rank in 0..subjects.len() {
        let path = subjects.path(rank);
        let found: &[u32] = match &mut keyer {
            Some(keyer) => keyer.keys_of(space, path, work)?,
            None => &[],
        };
        let rank = rank as u32;
        if found.is_empty() {
            none += 1;
            scratch.room(&mut pairs, 1)?;
            pairs.push((KEYLESS, rank));
        }
        scratch.room(&mut pairs, found.len())?;
        for &key in found {
            counted(&mut counts, key, &mut scratch)?;
            pairs.push((key, rank));
        }
    }
    let grouped = match &mut keyer {
        Some(keyer) => keyer.items(&mut counts, none, &mut scratch, work)?,
        None => none_item(none).into_iter().collect(),
    };
    let mut held = work.ticket();
    let mut ranks = Vec::new();
    held.room(&mut ranks, pairs.len())?;
    ranks.resize(pairs.len(), 0);
    work.steps(pairs.len())?;
    let mut keyless = pairs.len() - none;
    // Pairs come in subject order, so each item's ranks ascend.
    for &(key, rank) in &pairs {
        let at = match key {
            KEYLESS => &mut keyless,
            key => &mut counts[key as usize],
        };
        ranks[*at] = rank;
        *at += 1;
    }
    let listed = Listed::new(subjects, ranks, &grouped, held)?;
    Ok(CountedBy {
        grouped,
        listed: Some(listed),
    })
}

/// Every subject of `input` in one item, of those holding no value.
pub fn count_by_none(space: &mut Space, input: &SubjectSet, work: &mut Work) -> Done<CountedBy> {
    let total = count(space, input, work)?;
    Ok(CountedBy {
        grouped: none_item(total).into_iter().collect(),
        listed: None,
    })
}

fn count(space: &mut Space, set: &SubjectSet, work: &mut Work) -> Done<usize> {
    let mut total = 0;
    let shape = space.shape_at(&set.kind)?;
    set.each_row(space, work, &mut |space, work, row| {
        total += space.count_by(shape, row, work)?;
        Ok(())
    })?;
    Ok(total)
}

struct Index {
    width: usize,
    paths: Vec<i32>,
    numbers: Vec<u32>,
    _held: Ticket,
}

impl Index {
    fn of(values: &OverlayValues, width: usize, work: &mut Work) -> Done<Index> {
        work.steps(values.len() * (width + 1))?;
        let mut building = work.take(values.len() * (width + 2) * size_of::<u32>())?;
        let mut path = Vec::new();
        let mut at: Vec<u32> = Vec::with_capacity(values.len());
        let mut flat: Vec<i32> = Vec::with_capacity(values.len() * width);
        for index in 0..values.len() {
            values.path_into(index, &mut path);
            if path.len() == width {
                at.push(index as u32);
                flat.extend_from_slice(&path);
            }
        }
        let row = |at: usize| &flat[at * width..(at + 1) * width];
        let mut order: Vec<usize> = (0..at.len()).collect();
        charge_sort(order.len(), work)?;
        building.resize(building.bytes() + order.len() * size_of::<usize>())?;
        order.sort_unstable_by(|&x, &y| row(x).cmp(row(y)));
        let mut paths = Vec::with_capacity(flat.len());
        let mut numbers = Vec::with_capacity(at.len());
        for at_sorted in order {
            work.tick()?;
            paths.extend_from_slice(row(at_sorted));
            numbers.push(values.value(at[at_sorted] as usize));
        }
        drop((at, flat));
        building.resize((paths.len() + numbers.len()) * size_of::<u32>())?;
        Ok(Index {
            width,
            paths,
            numbers,
            _held: building,
        })
    }

    fn numbers<'a>(&'a self, path: &'a [i32]) -> impl Iterator<Item = u32> + 'a {
        let count = self.numbers.len();
        let row = |at: usize| &self.paths[at * self.width..(at + 1) * self.width];
        let first = partition(count, |at| row(at) < path);
        (first..count)
            .take_while(move |&at| row(at) == path)
            .map(|at| self.numbers[at])
    }
}

fn partition(count: usize, mut before: impl FnMut(usize) -> bool) -> usize {
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = low + (high - low) / 2;
        if before(middle) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

struct Keys {
    of: Vec<u32>,
    texts: Vec<String>,
    numbers: HashMap<String, u32>,
    pool: Pool,
    // The pool keeps its lists' capacity for the longest text it parsed.
    parsed: Ticket,
    held: Ticket,
}

impl Keys {
    fn of(
        &mut self,
        values: &OverlayValues,
        number: u32,
        (overlay, by): (&str, &[String]),
        work: &mut Work,
    ) -> Done<u32> {
        let known = self.of[number as usize];
        if known != UNREAD {
            return Ok(known);
        }
        let text = values.texts()[number as usize].as_str();
        // A member's canonical JSON is no longer than the canonical text holding it.
        let _key = work.take(text.len())?;
        let key = if by.is_empty() {
            Some(text.to_string())
        } else {
            work.steps(1 + text.len() / 8)?;
            let most = self.parsed.bytes().max(PARSED_BYTES * (text.len() + 1));
            self.parsed.resize(most)?;
            let mark = self.pool.mark();
            let found = match keyed(&mut self.pool, text, by)? {
                Ok(found) => found,
                Err(problem) => {
                    return error(format!(
                        "Overlay {overlay} holds a value that is no JSON: {problem}"
                    ));
                }
            };
            self.pool.truncate(mark);
            found
        };
        let Some(key) = key else {
            self.of[number as usize] = KEYLESS;
            return Ok(KEYLESS);
        };
        let id = match self.numbers.get(&key) {
            Some(&id) => id,
            None => {
                let id = self.texts.len() as u32;
                self.held.room(&mut self.texts, 1)?;
                self.held.room(&mut self.numbers, 1)?;
                self.held.add(2 * key.len())?;
                self.texts.push(key.clone());
                self.numbers.insert(key, id);
                id
            }
        };
        self.of[number as usize] = id;
        Ok(id)
    }
}

fn keyed(pool: &mut Pool, text: &str, by: &[String]) -> Done<Result<Option<String>, String>> {
    let mut at = match pool.parse(text)? {
        Ok(at) => at,
        Err(problem) => return Ok(Err(problem)),
    };
    for name in by {
        let Some(found) = pool
            .known_symbol(name)
            .and_then(|name| pool.member(at, name))
        else {
            return Ok(Ok(None));
        };
        at = found;
    }
    Ok(Ok(Some(pool.canonical(at))))
}

#[cfg(test)]
mod tests {
    use super::keyed;
    use crate::overlay::json::Pool;

    #[test]
    fn keys_a_value_by_a_member_path() {
        let mut pool = Pool::default();
        let mut key = |text: &str, by: &[&str]| {
            let by: Vec<String> = by.iter().map(|name| name.to_string()).collect();
            keyed(&mut pool, text, &by).expect("parsed")
        };
        let text = r#"{"a":{"b":[1,"x"]},"c":null}"#;
        assert_eq!(key(text, &["a"]), Ok(Some(r#"{"b":[1,"x"]}"#.into())));
        assert_eq!(key(text, &["a", "b"]), Ok(Some(r#"[1,"x"]"#.into())));
        assert_eq!(key(text, &["c"]), Ok(Some("null".into())));
        assert_eq!(key(text, &["d"]), Ok(None));
        assert_eq!(key(text, &["c", "d"]), Ok(None));
        assert_eq!(key("[1]", &["a"]), Ok(None));
        assert!(key("{", &["a"]).is_err());
    }
}
