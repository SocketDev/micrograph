use rustc_hash::FxHashMap as HashMap;
use std::sync::Arc;

use serde_json::Value;

use crate::query::subjects::{Mode, SetBuilder, Space, SubjectSet};
use crate::util::js::canonical_json;
use crate::work::{Done, Work, error};
use rustc_hash::FxHashMap as FxMap;

/// One overlay's values as the host holds them: each subject path with the
/// canonical text of its value, in the host's order.
pub struct OverlayValues {
    pub starts: Vec<u32>,
    pub paths: Vec<i32>,
    pub texts: Vec<String>,
}

impl OverlayValues {
    pub fn each(&self) -> impl Iterator<Item = (&[i32], &str)> {
        self.texts.iter().enumerate().map(|(at, text)| {
            let path = &self.paths[self.starts[at] as usize..self.starts[at + 1] as usize];
            (path, text.as_str())
        })
    }
}

/// The overlays the host last sent, under the revision they were read at.
#[derive(Default, Clone)]
pub struct Overlays {
    pub present: bool,
    pub revision: f64,
    pub kinds: HashMap<String, String>,
    pub values: HashMap<String, Arc<OverlayValues>>,
}

impl Overlays {
    pub fn kind_of(&self, name: &str) -> Option<&str> {
        self.kinds.get(name).map(String::as_str)
    }
}

pub enum Predicate {
    Eq(Value),
    Exists,
}

const EXISTS: &str = "\u{0}exists";

struct Cell {
    a: i32,
    b: i32,
    list: Vec<i32>,
}

struct ValueIndex {
    revision: f64,
    kind: String,
    texts: FxMap<String, usize>,
    by_text: Vec<(Vec<Cell>, FxMap<i64, usize>)>,
    sets: HashMap<String, SubjectSet>,
}

pub fn cell_of_path(space: &Space, kind: &str, path: &[i32]) -> Done<(i32, i32, Vec<i32>)> {
    let shape = space.shape(kind)?;
    let a = path.get(shape.at).copied().unwrap_or(-1);
    let b = if shape.paired {
        path.get(shape.at + 1).copied().unwrap_or(-1)
    } else {
        -1
    };
    Ok((a, b, path[..shape.at.min(path.len())].to_vec()))
}

/// `GraphOverlayIndex`: inverted per overlay on first use, and again once the
/// overlays change.
#[derive(Default)]
pub struct OverlayIndex {
    indexes: HashMap<String, ValueIndex>,
}

impl OverlayIndex {
    fn index(
        &mut self,
        space: &mut Space,
        overlays: &Overlays,
        name: &str,
        work: &mut Work,
    ) -> Done<&mut ValueIndex> {
        let revision = overlays.revision;
        if self
            .indexes
            .get(name)
            .is_some_and(|known| known.revision == revision)
        {
            return Ok(self.indexes.get_mut(name).expect("indexed"));
        }
        let Some(kind) = overlays.kind_of(name) else {
            return error(format!("No overlay {name} names subjects"));
        };
        let mut built = ValueIndex {
            revision,
            kind: kind.to_string(),
            texts: FxMap::default(),
            by_text: Vec::new(),
            sets: HashMap::default(),
        };
        let record = |built: &mut ValueIndex,
                      space: &Space,
                      text: &str,
                      a: i32,
                      b: i32,
                      index: i32|
         -> Done<()> {
            let at = match built.texts.get(text) {
                Some(&at) => at,
                None => {
                    built.texts.insert(text.to_string(), built.by_text.len());
                    built.by_text.push((Vec::new(), FxMap::default()));
                    built.by_text.len() - 1
                }
            };
            let key = space.key(kind, a, b)?;
            let (cells, keys) = &mut built.by_text[at];
            let cell = *keys.entry(key).or_insert_with(|| {
                cells.push(Cell {
                    a,
                    b,
                    list: Vec::new(),
                });
                cells.len() - 1
            });
            cells[cell].list.push(index);
            Ok(())
        };
        if let Some(values) = overlays.values.get(name) {
            for (path, text) in values.each() {
                let (a, b, prefix) = cell_of_path(space, kind, path)?;
                let index = space.prefix_index(kind, a, &prefix)?;
                record(&mut built, space, text, a, b, index)?;
                record(&mut built, space, EXISTS, a, b, index)?;
            }
        }
        let mut values = built.by_text.len();
        for (cells, _) in &built.by_text {
            for cell in cells {
                values += 3 + cell.list.len();
            }
        }
        work.hold(values as f64)?;
        self.indexes.insert(name.to_string(), built);
        Ok(self.indexes.get_mut(name).expect("indexed"))
    }

    /// The subjects of the overlay's own kind its predicate holds for.
    pub fn matching(
        &mut self,
        space: &mut Space,
        overlays: &Overlays,
        name: &str,
        predicate: &Predicate,
        work: &mut Work,
    ) -> Done<SubjectSet> {
        let index = self.index(space, overlays, name, work)?;
        let text = match predicate {
            Predicate::Exists => EXISTS.to_string(),
            Predicate::Eq(value) => canonical_json(value),
        };
        if let Some(known) = index.sets.get(&text) {
            return Ok(known.clone());
        }
        let mut out = SetBuilder::new(space, &index.kind)?;
        let mut values = 0;
        if let Some(&at) = index.texts.get(&text) {
            for cell in &index.by_text[at].0 {
                let mut prefixes = cell.list.clone();
                prefixes.sort_unstable();
                prefixes.dedup();
                values += 2 + prefixes.len();
                out.add(space, cell.a, cell.b, Mode::Only, prefixes.into())?;
            }
        }
        work.hold(values as f64)?;
        let set = out.done(false);
        index.sets.insert(text, set.clone());
        Ok(set)
    }
}
