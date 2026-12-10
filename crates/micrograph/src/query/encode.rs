use serde_json::{Map, Value as Json, json};

use num_bigint::BigUint;

use crate::query::counts::Count;
use crate::query::engine::{Answer, Nodes, Occurrences, Value};
use crate::query::members::Segment;
use crate::query::subjects::{Mode, SubjectSet};

pub fn set(set: &SubjectSet) -> Json {
    let cells: Vec<Json> = set
        .cells
        .values()
        .map(|cell| {
            let mode = match cell.mode {
                Mode::All => 0,
                Mode::Only => 1,
                Mode::Except => 2,
            };
            json!([cell.a, cell.b, mode, cell.list.as_ref()])
        })
        .collect();
    json!({ "kind": set.kind, "complemented": set.complemented, "cells": cells })
}

fn nodes(value: &Nodes) -> Json {
    let mut out = Map::new();
    out.insert("sort".into(), json!("nodes"));
    out.insert("nodes".into(), json!(value.nodes.as_slice()));
    if value.complemented {
        out.insert("complemented".into(), json!(true));
    }
    if let Some(universe) = &value.universe {
        out.insert(
            "universe".into(),
            json!({ "key": universe.key, "kind": universe.kind }),
        );
    }
    if let Some(within) = &value.within {
        out.insert("within".into(), json!(within));
    }
    Json::Object(out)
}

fn occurrences(value: &Occurrences) -> Json {
    json!({
        "kind": value.kind,
        "targets": value.targets.as_slice(),
        "reached": set(&value.reached),
        "crossed": set(&value.crossed),
        "into": value.into.as_slice(),
    })
}

// JSON.parse reads every number as a double; the wrapper revives this shape as a bigint.
fn bigint(value: &BigUint) -> Json {
    json!({ "$bigint": value.to_string() })
}

fn count(value: &Count) -> Json {
    match value {
        Count::Small(small) => json!(small),
        Count::Big(big) => bigint(big),
    }
}

fn segment(value: &Segment) -> Json {
    json!({ "into": value.into, "source": value.source, "nodes": value.nodes })
}

pub fn value(value: &Value) -> Json {
    match value {
        Value::Nodes(value) => nodes(value),
        Value::Subjects(value) => json!({ "sort": "subjects", "set": set(value) }),
        Value::Occurrences(value) => {
            json!({ "sort": "occurrences", "occurrences": occurrences(value) })
        }
        Value::Rewrites(uses) => json!({
            "sort": "rewrites",
            "rewrites": uses
                .iter()
                .map(|each| json!({ "pair": each.pair, "from": each.from, "to": each.to, "sources": each.sources }))
                .collect::<Vec<_>>(),
        }),
        Value::Subgraphs(graphs) => json!({
            "sort": "subgraphs",
            "subgraphs": graphs
                .iter()
                .map(|graph| json!({
                    "source": graph.source,
                    "roots": graph.roots,
                    "nodes": graph.nodes,
                    "targets": graph.targets,
                    "edges": graph.edges,
                }))
                .collect::<Vec<_>>(),
        }),
        Value::Paths(paths) => json!({
            "sort": "paths",
            "paths": paths.iter().map(|(source, path)| json!({ "source": source, "path": path })).collect::<Vec<_>>(),
        }),
        Value::Counts(counts) => json!({
            "sort": "counts",
            "counts": counts
                .iter()
                .map(|(source, found)| json!({ "source": source, "count": count(found) }))
                .collect::<Vec<_>>(),
        }),
        Value::Intos(intos) => json!({
            "sort": "intos",
            "intos": intos
                .iter()
                .map(|answer| json!({ "into": answer.into, "reaches": answer.reaches, "unresolved": answer.unresolved }))
                .collect::<Vec<_>>(),
        }),
        Value::Chains(chains) => json!({
            "sort": "chains",
            "chains": chains
                .iter()
                .map(|chain| {
                    let mut out = Map::new();
                    out.insert("target".into(), json!(chain.target));
                    if let Some(into) = chain.into {
                        out.insert("into".into(), json!(into));
                    }
                    let paths: Vec<Json> = chain.paths.iter().map(|path| Json::Array(path.iter().map(segment).collect())).collect();
                    out.insert("paths".into(), Json::Array(paths));
                    if let Some(total) = &chain.total {
                        out.insert("total".into(), bigint(total));
                    }
                    Json::Object(out)
                })
                .collect::<Vec<_>>(),
        }),
    }
}

pub fn answer(answer: &Answer) -> String {
    let mut out = Map::new();
    match &answer.outcome {
        Ok(found) => {
            out.insert("ok".into(), json!(true));
            out.insert("value".into(), value(found));
        }
        Err(failure) => {
            out.insert("ok".into(), json!(false));
            out.insert(
                "error".into(),
                json!({ "kind": failure.kind, "message": failure.message }),
            );
        }
    }
    let problems = if answer.problems.is_empty() {
        json!([])
    } else {
        json!([{ "kind": "unresolved", "nodes": answer.problems }])
    };
    out.insert("problems".into(), problems);
    out.insert(
        "stats".into(),
        json!({ "ms": answer.ms, "steps": answer.steps, "held": answer.held }),
    );
    Json::Object(out).to_string()
}
