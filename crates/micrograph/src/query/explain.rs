use std::sync::Arc;

use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};
use serde_json::Value as Json;

use crate::graph::spec::{Level, Spec, Walk};
use crate::query::model::Model;
use crate::query::overlays::{OverlayValues, Overlays};
use crate::query::relation::{Explained, Route};
use crate::query::subjects::{Space, charge_sort};
use crate::work::{Done, Fail, Rule, Work, error, query_error};

/// A package's states on a path to it, and the overlay values their subjects hold.
pub struct Explanation {
    pub package: i32,
    pub states: Vec<(i32, i32)>,
    pub edges: Vec<(usize, usize)>,
    pub attributions: Vec<Attribution>,
}

pub struct Attribution {
    pub state: usize,
    pub overlay: String,
    pub subject: Vec<i32>,
    pub value: Json,
}

struct Attributed {
    name: String,
    levels: Vec<i32>,
    grouped: bool,
    // Subject values by last position, and by the position at the first level of the walk's
    // `from` kind, or -1 without one.
    anchors: FxMap<(i32, i32), Vec<usize>>,
    // Per value, its subject's place in RS §8 order, ties by value.
    rank: Vec<usize>,
    values: Arc<OverlayValues>,
}

pub struct Attributing {
    overlays: Vec<Attributed>,
}

impl Attributing {
    pub fn new(
        spec: &Spec,
        walk: &Walk,
        overlays: &Overlays,
        names: &[String],
        space: &mut Space,
        work: &mut Work,
    ) -> Done<Attributing> {
        if !names.is_empty() && !overlays.present {
            return query_error(Rule::Overlay, "The engine has no overlays".to_string());
        }
        let mut attributed = Vec::with_capacity(names.len());
        for name in names {
            let Some(kind) = overlays.kind_of(name) else {
                return query_error(Rule::Overlay, format!("No overlay {name} names subjects"));
            };
            let Some(subject) = spec.subject(kind) else {
                return error(format!("The spec has no subject kind {kind}"));
            };
            let Some(values) = overlays.values.get(name).cloned() else {
                continue;
            };
            let levels: Vec<i32> = subject.levels.iter().map(Level::kind).collect();
            let group = levels.iter().position(|&level| level == walk.from);
            work.steps(values.texts.len())?;
            let shaped =
                (0..values.texts.len()).filter(|&at| values.path(at).len() == levels.len());
            let shaped: Vec<usize> = shaped.collect();
            let keys = space.subject_keys(kind, shaped.iter().map(|&at| values.path(at)), work)?;
            let mut keyed: Vec<(Vec<usize>, usize)> = keys
                .into_iter()
                .zip(shaped)
                .filter_map(|(key, at)| Some((key?, at)))
                .collect();
            charge_sort(keyed.len(), work)?;
            keyed.sort_unstable();
            let mut rank = vec![usize::MAX; values.texts.len()];
            let mut anchors: FxMap<(i32, i32), Vec<usize>> = FxMap::default();
            for (place, &(_, at)) in keyed.iter().enumerate() {
                let path = values.path(at);
                work.steps(path.len())?;
                rank[at] = place;
                let last = path[path.len() - 1];
                let side = group.map_or(-1, |level| path[level]);
                anchors.entry((last, side)).or_default().push(at);
            }
            attributed.push(Attributed {
                name: name.clone(),
                levels,
                grouped: group.is_some(),
                anchors,
                rank,
                values,
            });
        }
        Ok(Attributing {
            overlays: attributed,
        })
    }

    pub fn explain(
        &self,
        model: &Model,
        walk: &Walk,
        package: i32,
        explained: Explained,
        work: &mut Work,
    ) -> Done<Explanation> {
        let Explained {
            states,
            edges,
            routes,
        } = explained;
        work.steps(states.len() + edges.len())?;
        let mut attributions = Vec::new();
        if !self.overlays.is_empty() {
            let admitted = admitted(model, &routes, work)?;
            let mut roots = FxSet::default();
            for group in states.chunk_by(|a, b| a.0 == b.0) {
                let group = group[0].0;
                work.steps(model.roots.of(group).len())?;
                roots.extend(model.roots.of(group).iter().map(|&root| (group, root)));
            }
            let mut found = Vec::new();
            for (state, &(group, node)) in states.iter().enumerate() {
                let members = admitted.get(&group).map_or(&[][..], Vec::as_slice);
                let root = roots.contains(&(group, node));
                for (index, overlay) in self.overlays.iter().enumerate() {
                    work.one()?;
                    let last = overlay.levels.last().copied();
                    let anchors: &[i32] = if last == Some(walk.node) {
                        std::slice::from_ref(&node)
                    } else if !root {
                        &[]
                    } else if last == Some(walk.from) {
                        std::slice::from_ref(&group)
                    } else {
                        members
                    };
                    work.steps(anchors.len())?;
                    let side = if overlay.grouped { group } else { -1 };
                    for &anchor in anchors {
                        for &at in overlay.anchors.get(&(anchor, side)).into_iter().flatten() {
                            let path = overlay.values.path(at);
                            work.steps(path.len())?;
                            if agrees(path, &overlay.levels, walk, group, members) {
                                found.push((state, index, overlay.rank[at], at));
                            }
                        }
                    }
                }
            }
            charge_sort(found.len(), work)?;
            found.sort_unstable();
            for (state, index, _, at) in found {
                let overlay = &self.overlays[index];
                let text = &overlay.values.texts[at];
                work.steps(1 + text.len() / 8)?;
                let value = serde_json::from_str(text).map_err(|problem| {
                    Fail::Error(format!("Overlay {} holds no JSON: {problem}", overlay.name))
                })?;
                attributions.push(Attribution {
                    state,
                    overlay: overlay.name.clone(),
                    subject: overlay.values.path(at).to_vec(),
                    value,
                });
            }
        }
        Ok(Explanation {
            package,
            states,
            edges,
            attributions,
        })
    }
}

// Per source, ascending, the members whose routes enter it: a member source, the member
// a crossing names, and for a query source every member whose `enter` lists it.
fn admitted(model: &Model, routes: &[(i32, Route)], work: &mut Work) -> Done<FxMap<i32, Vec<i32>>> {
    let mut admitted: FxMap<i32, Vec<i32>> = FxMap::default();
    let Some(owners) = &model.owners else {
        return Ok(admitted);
    };
    for &(group, route) in routes {
        work.one()?;
        let members = admitted.entry(group).or_default();
        match route {
            Route::Source(source) if source == group => {
                let owners = owners.of(group);
                work.steps(owners.len())?;
                members.extend_from_slice(owners);
            }
            Route::Source(member) => members.push(member),
            Route::Crossing(node) => members.push(model.subject_of[node as usize]),
        }
    }
    for members in admitted.values_mut() {
        charge_sort(members.len(), work)?;
        members.sort_unstable();
        members.dedup();
    }
    Ok(admitted)
}

fn agrees(path: &[i32], levels: &[i32], walk: &Walk, group: i32, members: &[i32]) -> bool {
    let into = walk.cross.map(|crossing| crossing.into);
    path.len() == levels.len()
        && path.iter().zip(levels).all(|(&at, &level)| {
            (level != walk.from || at == group)
                && (Some(level) != into || members.binary_search(&at).is_ok())
        })
}
