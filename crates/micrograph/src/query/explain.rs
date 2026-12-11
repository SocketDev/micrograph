use std::sync::Arc;

use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};
use serde_json::Value as Json;

use crate::query::model::Model;
use crate::query::overlays::{OverlayValues, Overlays};
use crate::query::relation::{Explained, Route};
use crate::query::subjects::{Space, charge_sort};
use crate::spec::{Level, Spec, Walk};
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
    kind: String,
    levels: Vec<i32>,
    grouped: bool,
    // Values by their path's last position, and by the position at the first level of the
    // walk's `from` kind, or -1 without one.
    anchors: FxMap<(i32, i32), Vec<usize>>,
    values: Arc<OverlayValues>,
}

pub struct Attributing {
    overlays: Vec<Attributed>,
}

/// An explanation whose attributions wait for their subjects' order.
pub struct Unranked {
    explanation: Explanation,
    found: Vec<Candidate>,
}

struct Candidate {
    state: usize,
    overlay: usize,
    at: usize,
    value: Json,
}

impl Attributing {
    pub fn new(
        spec: &Spec,
        walk: &Walk,
        overlays: &Overlays,
        names: &[String],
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
            let mut anchors: FxMap<(i32, i32), Vec<usize>> = FxMap::default();
            for at in 0..values.texts.len() {
                let path = values.path(at);
                if path.len() == levels.len() {
                    work.steps(path.len())?;
                    let last = path[path.len() - 1];
                    let side = group.map_or(-1, |level| path[level]);
                    anchors.entry((last, side)).or_default().push(at);
                }
            }
            attributed.push(Attributed {
                name: name.clone(),
                kind: kind.to_string(),
                levels,
                grouped: group.is_some(),
                anchors,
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
        space: &mut Space,
        work: &mut Work,
    ) -> Done<Unranked> {
        let Explained {
            states,
            edges,
            routes,
        } = explained;
        work.steps(states.len() + edges.len())?;
        let mut found = Vec::new();
        let mut malformed = Vec::new();
        if !self.overlays.is_empty() {
            let admitted = admitted(model, &routes, work)?;
            let mut roots = FxSet::default();
            for group in states.chunk_by(|a, b| a.0 == b.0) {
                let group = group[0].0;
                work.steps(model.roots.of(group).len())?;
                roots.extend(model.roots.of(group).iter().map(|&root| (group, root)));
            }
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
                            if !agrees(path, &overlay.levels, walk, group, members) {
                                continue;
                            }
                            let text = &overlay.values.texts[at];
                            work.steps(1 + text.len() / 8)?;
                            match serde_json::from_str(text) {
                                Ok(value) => found.push(Candidate {
                                    state,
                                    overlay: index,
                                    at,
                                    value,
                                }),
                                Err(problem) => malformed.push((state, index, at, problem)),
                            }
                        }
                    }
                }
            }
        }
        if !malformed.is_empty()
            && let Some(fail) = self.first_malformed(space, malformed, work)?
        {
            return Err(fail);
        }
        Ok(Unranked {
            explanation: Explanation {
                package,
                states,
                edges,
                attributions: Vec::new(),
            },
            found,
        })
    }

    // The malformed value on a subject that comes first in attribution order.
    fn first_malformed(
        &self,
        space: &mut Space,
        malformed: Vec<(usize, usize, usize, serde_json::Error)>,
        work: &mut Work,
    ) -> Done<Option<Fail>> {
        let mut places = Vec::with_capacity(self.overlays.len());
        for (index, overlay) in self.overlays.iter().enumerate() {
            let mut asked: Vec<usize> = malformed
                .iter()
                .filter(|&&(_, of, _, _)| of == index)
                .map(|&(_, _, at, _)| at)
                .collect();
            asked.sort_unstable();
            asked.dedup();
            let paths: Vec<&[i32]> = asked.iter().map(|&at| overlay.values.path(at)).collect();
            let ordered = space.subject_order(&overlay.kind, &paths, work)?;
            let place: FxMap<usize, u32> = ordered
                .iter()
                .enumerate()
                .map(|(rank, &at)| (asked[at as usize], rank as u32))
                .collect();
            places.push(place);
        }
        let first = malformed
            .into_iter()
            .filter_map(|(state, index, at, problem)| {
                let rank = *places[index].get(&at)?;
                Some(((state, index, rank, at), problem))
            })
            .min_by_key(|&(key, _)| key);
        Ok(first.map(|((_, index, _, _), problem)| {
            Fail::Error(format!(
                "Overlay {} holds no JSON: {problem}",
                self.overlays[index].name
            ))
        }))
    }

    /// The explanations with their attributions: by state, then overlay, then
    /// subject in RS §8 order, ties by value; values on no subject are left out.
    pub fn attribute(
        &self,
        space: &mut Space,
        unranked: Vec<Unranked>,
        work: &mut Work,
    ) -> Done<Vec<Explanation>> {
        let mut asked = vec![Vec::new(); self.overlays.len()];
        for each in &unranked {
            work.steps(each.found.len())?;
            for found in &each.found {
                asked[found.overlay].push(found.at);
            }
        }
        let mut places = Vec::with_capacity(self.overlays.len());
        for (overlay, mut asked) in self.overlays.iter().zip(asked) {
            if asked.is_empty() {
                places.push(Vec::new());
                continue;
            }
            charge_sort(asked.len(), work)?;
            asked.sort_unstable();
            asked.dedup();
            let paths: Vec<&[i32]> = asked.iter().map(|&at| overlay.values.path(at)).collect();
            let ordered = space.subject_order(&overlay.kind, &paths, work)?;
            let mut place = vec![u32::MAX; overlay.values.texts.len()];
            for (rank, &at) in ordered.iter().enumerate() {
                place[asked[at as usize]] = rank as u32;
            }
            places.push(place);
        }
        let mut explanations = Vec::with_capacity(unranked.len());
        for Unranked {
            mut explanation,
            found,
        } in unranked
        {
            work.steps(found.len())?;
            let mut ranked: Vec<(u32, Candidate)> = found
                .into_iter()
                .map(|found| (places[found.overlay][found.at], found))
                .filter(|&(place, _)| place != u32::MAX)
                .collect();
            charge_sort(ranked.len(), work)?;
            ranked.sort_unstable_by_key(|(place, found)| {
                (found.state, found.overlay, *place, found.at)
            });
            for (_, found) in ranked {
                let overlay = &self.overlays[found.overlay];
                explanation.attributions.push(Attribution {
                    state: found.state,
                    overlay: overlay.name.clone(),
                    subject: overlay.values.path(found.at).to_vec(),
                    value: found.value,
                });
            }
            explanations.push(explanation);
        }
        Ok(explanations)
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
