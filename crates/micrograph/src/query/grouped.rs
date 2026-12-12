use rustc_hash::FxHashMap as HashMap;

use crate::overlay::json::Pool;
use crate::query::overlays::OverlayValues;
use crate::query::subjects::{Lift, Space, SubjectSet, charge_sort};
use crate::util::bytes::HeapBytes;
use crate::util::js::compare_code_units;
use crate::work::{Done, Ticket, Work, error};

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

/// Per key, the subjects of `input` holding a value with that key, each once; `held` is
/// those of `input` holding any value, and `steps` lift them to the overlay's kind.
pub fn count_by(
    space: &mut Space,
    values: &OverlayValues,
    (input, held): (&SubjectSet, &SubjectSet),
    (overlay, by, steps): (&str, &[String], &[Lift]),
    work: &mut Work,
) -> Done<Vec<Grouped>> {
    let kind = steps
        .last()
        .map_or(held.kind.as_str(), |lift| lift.to.as_str());
    let width = {
        let shape = space.shape_by(space.shape_at(kind)?);
        shape.at + 1 + usize::from(shape.paired)
    };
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
    let mut counts: Vec<usize> = Vec::new();
    let mut keyed = 0;
    let mut found: Vec<u32> = Vec::new();
    let shape = space.shape_at(&held.kind)?;
    held.each_row(space, work, &mut |space, work, row| {
        space.each_row_path(shape, row, work, &mut |space, work, path| {
            found.clear();
            let mut keyed_at = |path: &[i32], work: &mut Work| -> Done<()> {
                work.steps(path.len())?;
                for number in index.numbers(path) {
                    work.one()?;
                    let key = keys.of(values, number, (overlay, by), work)?;
                    if key != KEYLESS {
                        keys.held.room(&mut found, 1)?;
                        found.push(key);
                    }
                }
                Ok(())
            };
            if steps.is_empty() {
                keyed_at(path, work)?;
            } else {
                for lifted in space.lifted_through(steps, path)? {
                    keyed_at(&lifted, work)?;
                }
            }
            charge_sort(found.len(), work)?;
            found.sort_unstable();
            found.dedup();
            keyed += usize::from(!found.is_empty());
            for &key in &found {
                let key = key as usize;
                if key >= counts.len() {
                    let more = key + 1 - counts.len();
                    keys.held.room(&mut counts, more)?;
                    counts.resize(key + 1, 0);
                }
                counts[key] += 1;
            }
            Ok(())
        })
    })?;
    let total = count(space, input, work)?;
    let texts = &mut keys.texts;
    let _order = work.take(texts.len() * size_of::<usize>())?;
    let mut order: Vec<usize> = (0..texts.len())
        .filter(|&key| counts.get(key).is_some_and(|&count| count > 0))
        .collect();
    charge_sort(order.len(), work)?;
    order.sort_unstable_by(|&a, &b| compare_code_units(&texts[a], &texts[b]));
    let mut grouped = Vec::new();
    keys.held.room(&mut grouped, order.len() + 1)?;
    for key in order {
        work.one()?;
        grouped.push(Grouped::Key(std::mem::take(&mut texts[key]), counts[key]));
    }
    if total > keyed {
        grouped.push(Grouped::None(total - keyed));
    }
    Ok(grouped)
}

pub fn count_by_none(space: &mut Space, input: &SubjectSet, work: &mut Work) -> Done<Vec<Grouped>> {
    let total = count(space, input, work)?;
    Ok(if total > 0 {
        vec![Grouped::None(total)]
    } else {
        Vec::new()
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

// A pool's growth per byte of text it parses, lists at capacity, with half again for the old
// block while one grows.
const PARSED_BYTES: usize = 32;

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
