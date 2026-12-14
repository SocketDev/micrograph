use std::sync::Arc;

use crate::overlay::declarations::{Declared, known_members};
use crate::overlay::ordered::Json;
use crate::spec::RecordBlock;
use crate::util::js::compare_code_units;
use crate::util::seeded::HashMap;

/// A declaration block (§3) and each declaration's index in it.
pub struct Placed {
    /// Each record's canonical JSON under its block's keys, in block order.
    pub records: Vec<String>,
    /// Each record's declaration, in block order.
    pub declared: Vec<Arc<Declared>>,
    positions: HashMap<String, usize>,
}

impl Placed {
    pub fn position(&self, declaration: &Declared) -> usize {
        self.positions[&declaration.digest]
    }
}

/// The declaration block of `roots` and every type they use: by level, then
/// by the canonical JSON of the record as written.
pub fn place(roots: impl Iterator<Item = Arc<Declared>>, block: &RecordBlock) -> Placed {
    let mut all: HashMap<String, Arc<Declared>> = HashMap::default();
    let mut pending: Vec<Arc<Declared>> = roots.collect();
    while let Some(next) = pending.pop() {
        if !all.contains_key(&next.digest) {
            pending.extend(next.uses.iter().cloned());
            all.insert(next.digest.clone(), next);
        }
    }
    let mut by_level: Vec<Vec<Arc<Declared>>> = Vec::new();
    for declared in all.into_values() {
        if by_level.len() <= declared.level {
            by_level.resize_with(declared.level + 1, Vec::new);
        }
        by_level[declared.level].push(declared);
    }
    let mut placed = Placed {
        records: Vec::new(),
        declared: Vec::new(),
        positions: HashMap::default(),
    };
    for level in by_level {
        let mut written: Vec<(Arc<Declared>, String)> = level
            .into_iter()
            .map(|declared| {
                let text = record(&declared, block, &placed).canonical();
                (declared, text)
            })
            .collect();
        written.sort_by(|(_, x), (_, y)| compare_code_units(x, y));
        for (declared, text) in written {
            placed
                .positions
                .insert(declared.digest.clone(), placed.records.len());
            placed.records.push(text);
            placed.declared.push(declared);
        }
    }
    placed
}

fn record(declared: &Declared, block: &RecordBlock, placed: &Placed) -> Json {
    let mut members: Vec<(String, Json)> = known_members(
        &declared.name,
        &declared.subject,
        declared.repeatable,
        declared.shared,
        &declared.value,
    )
    .into_iter()
    .map(|(name, value)| (block.key(&name).to_string(), value))
    .collect();
    let mut uses: Vec<usize> = declared
        .uses
        .iter()
        .map(|use_| placed.position(use_))
        .collect();
    uses.sort_unstable();
    if !uses.is_empty() {
        members.push((
            block.key("uses").to_string(),
            Json::Array(uses.into_iter().map(|at| Json::Number(at as f64)).collect()),
        ));
    }
    Json::Object(members)
}
