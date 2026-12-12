use std::sync::Arc;

use crate::util::seeded::HashMap;

use crate::graph::document::Problem;
use crate::graph::layout::Layout;
use crate::graph::problems::core_graph;
use crate::graph::records::Records;
use crate::overlay::chunks::RecordReader;
use crate::overlay::error::{OverlayError, Read, Refusal};
use crate::overlay::items::ItemReader;
use crate::overlay::json::Id;
use crate::overlay::load::{
    Document, ReadScope, Registered, ValueCheck, item_budget, prepare_items, read_document,
    read_record, registered, scope_count_error, scope_positions, scopes_of,
};
use crate::overlay::records::Kept;
use crate::overlay::registry::Registry;
use crate::overlay::subject_graph::Graph;
use crate::overlay::trees::{TreeMeter, Trees};
use crate::spec::Spec;
use crate::work::Fail;

/// Each subject's path, flat, and its value as read.
pub struct Walked {
    pub depth: usize,
    pub paths: Vec<i32>,
    pub values: Vec<Id>,
}

struct Scope {
    read: ReadScope,
    count: f64,
    reached: bool,
}

struct Walk {
    scopes: Vec<Scope>,
    by_positions: HashMap<Vec<i32>, usize>,
    deepest: usize,
    found: Walked,
}

fn overlay_problem(owners: &crate::overlay::owners::Owners, error: &OverlayError) -> Problem {
    Problem::of(error.rule, owners.written_error(error).message())
}

/// The overlay rules (O1 to O4, and W8 of declarations and chunks) on a
/// document whose core breaks none; a host limit on reading stops it.
pub fn overlay_problems(
    spec: Arc<Spec>,
    text: &str,
    layout: &Layout,
    records: Arc<Records>,
    registry: &Registry,
    built_ins: impl Into<Arc<Registry>>,
    budget: Option<f64>,
) -> Read<Vec<Problem>> {
    let Document {
        owners,
        mut pool,
        records: overlay,
    } = match read_document(&spec, text, registry, built_ins, Kept::Whole)? {
        Ok(document) => document,
        Err(error) => return Ok(vec![Problem::of(error.rule, error.message())]),
    };
    let mut problems = Vec::new();
    let declarations = &spec.declarations.name;
    let mut declaration_at: HashMap<&str, usize> = HashMap::default();
    for (at, declared) in &overlay.declarations {
        if let Some(first) = declaration_at.insert(&declared.exact, *at) {
            problems.push(Problem::in_block(
                "W8",
                declarations,
                *at,
                format!("a declaration equal to declaration {first}"),
            ));
        }
    }
    let budget = match budget {
        Some(budget) => budget,
        None => item_budget(text)?,
    };
    let chunks = &spec.chunks.name;
    let mut chunk_at: HashMap<(&str, Id), usize> = HashMap::default();
    let mut ordered: Vec<_> = overlay.chunks.iter().collect();
    ordered.sort_by_key(|(at, _)| **at);
    for (&at, record) in ordered {
        let Some(value) = record.value else {
            problems.push(Problem::in_block(
                "O3",
                chunks,
                at,
                format!(
                    "overlay {} has a chunk with no JSON value",
                    owners.written(&record.name)
                ),
            ));
            continue;
        };
        if let Some(first) = chunk_at.insert((&record.name, value), at) {
            problems.push(Problem::in_block(
                "W8",
                chunks,
                at,
                format!("a chunk equal to {chunks} {first}"),
            ));
        }
        if !(record.name.ends_with("/chunk") || record.name.ends_with("/chunks")) {
            problems.push(Problem::in_block(
                "O1",
                chunks,
                at,
                format!(
                    "overlay {} has a chunk that is no chunk of a list",
                    owners.written(&record.name)
                ),
            ));
        }
    }
    let mut reader = RecordReader::new(&mut pool, &overlay.chunks, budget);
    let mut items = ItemReader::default();
    let prepared = match prepare_items(&owners, &overlay.scoped, &mut reader, &mut items) {
        Ok(()) => true,
        Err(Refusal::Overlay(error)) => {
            problems.push(overlay_problem(&owners, &error));
            false
        }
        Err(other) => return Err(other),
    };
    if !prepared {
        return Ok(problems);
    }
    let overlays = registered(&owners, &overlay.scoped);
    let graph = Graph::new(&spec, records);
    let mut trees = Trees::new(spec.clone(), graph, TreeMeter::new(f64::INFINITY));
    let walked = overlay_values(&spec, &mut trees, &overlays, &mut reader, &mut items)?;
    let mut every_value_read = true;
    for (overlay, walked) in overlays.iter().zip(walked) {
        let walked = match walked {
            Ok(walked) => walked,
            Err(error) => {
                problems.push(overlay_problem(&owners, &error));
                every_value_read = false;
                continue;
            }
        };
        let mut check = ValueCheck::new(overlay);
        for (at, &value) in walked.values.iter().enumerate() {
            if let Err(error) = check.check(reader.pool_ref(), value) {
                let path: Vec<String> = walked.paths[at * walked.depth..(at + 1) * walked.depth]
                    .iter()
                    .map(|&position| layout.place(&spec, position as usize).1.to_string())
                    .collect();
                problems.push(Problem::of(
                    error.rule,
                    format!(
                        "{}, at [{}]",
                        owners.written_error(&error).message(),
                        path.join(",")
                    ),
                ));
            }
        }
    }
    match items.finish(&mut reader, every_value_read) {
        Ok(()) => {}
        Err(Refusal::Overlay(error)) => problems.push(overlay_problem(&owners, &error)),
        Err(other) => return Err(other),
    }
    Ok(problems)
}

/// `graphOverlayValues`: one walk per subject kind serves every overlay; one
/// whose records do not fit the walk gives its error in place of values.
pub fn overlay_values(
    spec: &Spec,
    trees: &mut Trees,
    overlays: &[Registered<'_>],
    reader: &mut RecordReader<'_>,
    items: &mut ItemReader,
) -> Read<Vec<Result<Walked, OverlayError>>> {
    let mut walks: Vec<Result<Walk, OverlayError>> = Vec::with_capacity(overlays.len());
    let mut by_subject: Vec<(String, Vec<usize>)> = Vec::new();
    for (at, overlay) in overlays.iter().enumerate() {
        let (name, subject) = (overlay.name, &overlay.subject);
        let type_ = overlay.subject_type();
        let depth = trees.depth(subject)?;
        let read = scopes_of(
            name,
            depth,
            overlay.records,
            reader,
            &mut |reader, record| read_record(reader, items, name, &type_, record),
            &|scope| scope_positions(spec, &trees.graph, subject, scope),
        );
        let scopes = match read {
            Ok(scopes) => scopes,
            Err(Refusal::Overlay(error)) => {
                walks.push(Err(error));
                continue;
            }
            Err(other) => return Err(other),
        };
        let mut by_positions = HashMap::default();
        let mut deepest = 0;
        let scopes: Vec<Scope> = scopes
            .into_iter()
            .enumerate()
            .map(|(index, read)| {
                deepest = deepest.max(read.scope.len());
                by_positions.insert(read.scope.clone(), index);
                Scope {
                    read,
                    count: 0.0,
                    reached: false,
                }
            })
            .collect();
        walks.push(Ok(Walk {
            scopes,
            by_positions,
            deepest,
            found: Walked {
                depth,
                paths: Vec::new(),
                values: Vec::new(),
            },
        }));
        match by_subject.iter_mut().find(|(known, _)| known == subject) {
            Some((_, of)) => of.push(at),
            None => by_subject.push((subject.clone(), vec![at])),
        }
    }
    for (subject, of_subject) in &by_subject {
        trees.for_each(subject, &mut |path| {
            for &at in of_subject {
                let Ok(walk) = &mut walks[at] else { continue };
                let depth = walk.deepest.min(path.len());
                for length in 0..=depth {
                    let Some(&index) = walk.by_positions.get(&path[..length]) else {
                        continue;
                    };
                    let scope = &mut walk.scopes[index];
                    scope.reached = true;
                    let position = scope.count;
                    scope.count += 1.0;
                    if let Some(k) = scope.read.reading.index_at(position) {
                        walk.found.paths.extend_from_slice(path);
                        walk.found.values.push(scope.read.reading.listed[k]);
                    }
                    break;
                }
            }
            Ok(())
        })?;
    }
    Ok(walks
        .into_iter()
        .zip(overlays)
        .map(|(walk, overlay)| {
            let walk = walk?;
            for Scope {
                read,
                count,
                reached,
            } in &walk.scopes
            {
                let count = if *reached { *count } else { 0.0 };
                if let Some(error) =
                    scope_count_error(overlay.name, &read.written, Some(count), read.subjects)
                {
                    return Err(error);
                }
            }
            Ok(walk.found)
        })
        .collect())
}

/// `validateMicroSBOM` but its lockfile form (W13): the core rules, then,
/// where they find no break, the overlay rules.
pub fn validate(
    spec: &Arc<Spec>,
    json: &[u8],
    registry: &Registry,
    built_ins: impl Into<Arc<Registry>>,
    item_budget: Option<f64>,
) -> Read<Vec<Problem>> {
    let core = core_graph(spec, json)?;
    let Some((layout, records)) = core.graph else {
        return Ok(core.problems);
    };
    let Ok(text) = std::str::from_utf8(json) else {
        return Err(Refusal::Fail(Fail::Text("The document is no UTF-8".into())));
    };
    overlay_problems(
        spec.clone(),
        text,
        &layout,
        Arc::new(records),
        registry,
        built_ins,
        item_budget,
    )
}
