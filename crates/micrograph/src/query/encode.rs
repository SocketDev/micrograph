use std::sync::Arc;

use serde::Serialize;
use serde_json::{Map, Value as Json, json};

use num_bigint::BigUint;

use crate::query::counts::Count;
use crate::query::engine::{
    Answer, Failure, Listing, Nodes, Occurrences, Universe, UniverseNodes, Value,
};
use crate::query::members::Segment;
use crate::query::relation::{PathListing, PathSegment};
use crate::query::subjects::SubjectSet;
use crate::work::Stats;

/// The sets and universes an answer names, each by its index here.
#[derive(Default)]
pub struct Handles {
    pub sets: Vec<SubjectSet>,
    pub universes: Vec<Arc<Universe>>,
}

impl Handles {
    fn set(&mut self, set: &SubjectSet) -> Json {
        self.sets.push(set.clone());
        json!({ "kind": set.kind, "complemented": set.complemented, "handle": self.sets.len() - 1 })
    }

    fn universe(&mut self, universe: &Arc<Universe>) -> Json {
        self.universes.push(universe.clone());
        json!({ "key": universe.key, "kind": universe.kind, "handle": self.universes.len() - 1 })
    }
}

fn nodes(value: &Nodes, handles: &mut Handles) -> Json {
    let mut out = Map::new();
    out.insert("sort".into(), json!("nodes"));
    out.insert("nodes".into(), json!(value.nodes.as_slice()));
    if value.complemented {
        out.insert("complemented".into(), json!(true));
    }
    if let Some(universe) = &value.universe {
        out.insert("universe".into(), handles.universe(universe));
    }
    if let Some(within) = &value.within {
        out.insert("within".into(), json!(within));
    }
    Json::Object(out)
}

fn occurrences(value: &Occurrences, handles: &mut Handles) -> Json {
    json!({
        "kind": value.kind,
        "targets": value.targets.as_slice(),
        "reached": handles.set(&value.reached),
        "crossed": handles.set(&value.crossed),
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

fn listings(sort: &str, found: &[PathListing]) -> Json {
    let path = |path: &Vec<PathSegment>| -> Json {
        path.iter()
            .map(|segment| json!({ "source": segment.source, "nodes": segment.nodes }))
            .collect()
    };
    json!({
        "sort": sort,
        "listings": found
            .iter()
            .map(|listing| json!({
                "source": listing.source,
                "target": listing.target,
                "paths": listing.paths.iter().map(path).collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>(),
    })
}

fn value(value: &Value, handles: &mut Handles) -> Json {
    match value {
        Value::Nodes(value) => nodes(value, handles),
        Value::Subjects(value) => json!({ "sort": "subjects", "set": handles.set(value) }),
        Value::Occurrences(value) => {
            json!({ "sort": "occurrences", "occurrences": occurrences(value, handles) })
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
        Value::Relation(_) => unreachable!("compile refuses a relation as an answer"),
        Value::PathCounts(counts) => json!({
            "sort": "count",
            "counts": counts
                .iter()
                .map(|(source, target, found)| json!({ "source": source, "target": target, "count": count(found) }))
                .collect::<Vec<_>>(),
        }),
        Value::Reaches(reaches) => json!({
            "sort": "reaches",
            "reaches": reaches
                .iter()
                .map(|each| json!({ "source": each.source, "reaches": each.reaches, "unresolved": each.unresolved }))
                .collect::<Vec<_>>(),
        }),
        Value::Shortest(found) => listings("shortest", found),
        Value::All(found) => listings("all", found),
        Value::Graphs(graphs) => json!({
            "sort": "graph",
            "graphs": graphs
                .iter()
                .map(|graph| json!({ "source": graph.source, "states": graph.states, "edges": graph.edges }))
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

#[derive(Serialize)]
struct Written<'a, T> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a Failure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    problems: Option<Json>,
    stats: &'a Stats,
}

impl<'a, T> Written<'a, T> {
    fn new(outcome: Result<T, &'a Failure>, stats: &'a Stats) -> Self {
        let (value, error) = match outcome {
            Ok(value) => (Some(value), None),
            Err(error) => (None, Some(error)),
        };
        Written {
            ok: value.is_some(),
            value,
            error,
            problems: None,
            stats,
        }
    }
}

pub fn answer(answer: &Answer, handles: &mut Handles) -> String {
    let found = answer.outcome.as_ref().map(|found| value(found, handles));
    let problems = if answer.problems.is_empty() {
        json!([])
    } else {
        json!([{ "kind": "unresolved", "nodes": answer.problems }])
    };
    let written = Written {
        problems: Some(problems),
        ..Written::new(found, &answer.stats)
    };
    serde_json::to_string(&written).expect("an answer is JSON")
}

pub fn listing<T: Serialize>(listing: &Listing<T>) -> String {
    serde_json::to_string(&Written::new(listing.outcome.as_ref(), &listing.stats))
        .expect("a listing is JSON")
}

/// A universe's nodes, without the set kept to look them up.
pub fn universe(listing: &Listing<Arc<UniverseNodes>>) -> String {
    let nodes = listing.outcome.as_ref().map(|found| &found.nodes);
    serde_json::to_string(&Written::new(nodes, &listing.stats)).expect("a listing is JSON")
}
