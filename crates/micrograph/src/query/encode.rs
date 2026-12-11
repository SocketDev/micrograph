use std::sync::Arc;

use serde::Serialize;
use serde_json::{Map, Value as Json, json};

use num_bigint::BigUint;

use crate::query::counts::Count;
use crate::query::engine::{
    Answer, Failure, Listing, Nodes, Occurrences, Universe, UniverseNodes, Value, Variant,
};
use crate::query::explain::Explanation;
use crate::query::relation::{PathListing, PathSegment, WhyListing};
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

fn paths(paths: &[Vec<PathSegment>]) -> Json {
    paths
        .iter()
        .map(|path| {
            path.iter()
                .map(|segment| json!({ "source": segment.source, "nodes": segment.nodes }))
                .collect::<Json>()
        })
        .collect()
}

fn variants(found: &[Variant]) -> Json {
    let listing = |variant: &Variant| {
        json!({
            "workspace": variant.workspace,
            "package": variant.package,
            "dependencies": variant.dependencies,
        })
    };
    json!({ "sort": "variants", "listings": found.iter().map(listing).collect::<Vec<_>>() })
}

fn explain(found: &[Explanation]) -> Json {
    let listing = |explanation: &Explanation| {
        json!({
            "package": explanation.package,
            "states": explanation.states,
            "edges": explanation.edges,
            "attributions": explanation
                .attributions
                .iter()
                .map(|each| json!({
                    "state": each.state,
                    "overlay": each.overlay,
                    "subject": each.subject,
                    "value": each.value,
                }))
                .collect::<Vec<_>>(),
        })
    };
    json!({ "sort": "explain", "listings": found.iter().map(listing).collect::<Vec<_>>() })
}

fn why(found: &[WhyListing]) -> Json {
    let listing = |listing: &WhyListing| {
        let mut written = json!({
            "package": listing.package,
            "paths": paths(&listing.paths),
        });
        if let Some(source) = listing.source {
            written["source"] = json!(source);
        }
        if let Some(total) = &listing.total {
            written["total"] = count(total);
        }
        written
    };
    json!({ "sort": "why", "listings": found.iter().map(listing).collect::<Vec<_>>() })
}

fn listings(sort: &str, found: &[PathListing]) -> Json {
    json!({
        "sort": sort,
        "listings": found
            .iter()
            .map(|listing| json!({
                "source": listing.source,
                "target": listing.target,
                "paths": paths(&listing.paths),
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
                .map(|each| json!({ "source": each.source, "reaches": each.reaches, "unresolved": each.unresolved, "incomplete": each.incomplete }))
                .collect::<Vec<_>>(),
        }),
        Value::Shortest(found) => listings("shortest", found),
        Value::All(found) => listings("all", found),
        Value::Why(found) => why(found),
        Value::Variants(found) => variants(found),
        Value::Explain(found) => explain(found),
        Value::Graphs(graphs) => json!({
            "sort": "graph",
            "graphs": graphs
                .iter()
                .map(|graph| json!({ "source": graph.source, "states": graph.states, "edges": graph.edges }))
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
    let problems: Json = [
        ("unresolved", &answer.unresolved),
        ("incomplete", &answer.incomplete),
    ]
    .into_iter()
    .filter(|(_, nodes)| !nodes.is_empty())
    .map(|(kind, nodes)| json!({ "kind": kind, "nodes": nodes }))
    .collect();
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
