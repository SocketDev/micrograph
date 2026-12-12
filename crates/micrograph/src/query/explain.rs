use std::sync::Arc;

use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};
use serde_json::Value as Json;

use crate::query::model::Model;
use crate::query::overlays::{OverlayValues, Overlays};
use crate::query::relation::{Explained, Relation, Route};
use crate::query::subjects::{Listers, Space, charge_sort};
use crate::spec::{Level, Spec, Walk};
use crate::util::bytes::HeapBytes;
use crate::work::{Counted, Done, Fail, Groups, Held, Rule, Ticket, Work, error, query_error};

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

impl HeapBytes for Explanation {
    fn heap_bytes(&self) -> usize {
        let Explanation {
            package: _,
            states,
            edges,
            attributions,
        } = self;
        states.heap_bytes() + edges.heap_bytes() + attributions.heap_bytes()
    }
}

impl HeapBytes for Attribution {
    fn heap_bytes(&self) -> usize {
        self.overlay.heap_bytes() + self.subject.heap_bytes() + self.value.heap_bytes()
    }
}

struct Attributed {
    name: String,
    kind: String,
    levels: Vec<i32>,
    grouped: bool,
    // Values by their path's last position, and by the position at the first level of the
    // walk's `from` kind, or -1 without one.
    anchors: Groups<(i32, i32), usize>,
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

impl HeapBytes for Unranked {
    fn heap_bytes(&self) -> usize {
        self.explanation.heap_bytes() + self.found.heap_bytes()
    }
}

impl HeapBytes for Candidate {
    fn heap_bytes(&self) -> usize {
        self.value.heap_bytes()
    }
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
            work.steps(values.len())?;
            let mut anchors = Groups::new(work);
            for (prefix, range, _) in values.runs() {
                if prefix.len() + 1 != levels.len() {
                    continue;
                }
                for at in range {
                    work.steps(levels.len())?;
                    let last = values.last(at);
                    let side = group.map_or(-1, |level| prefix.get(level).copied().unwrap_or(last));
                    anchors.push((last, side), at)?;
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
        let mut found = Held::new(work);
        let (mut malformed, mut failing) = (Vec::new(), work.ticket());
        if !self.overlays.is_empty() {
            let admitted = admitted(model, &routes, work)?;
            let mut roots = Counted::new(FxSet::default(), work)?;
            for group in states.chunk_by(|a, b| a.0 == b.0) {
                let group = group[0].0;
                let of = model.roots(group);
                work.steps(of.len())?;
                roots.room(of.len())?;
                roots.update(work, |roots, _| {
                    roots.extend(of.iter().map(|&root| (group, root)));
                    Ok(())
                })?;
            }
            let mut path = Vec::new();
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
                            overlay.values.path_into(at, &mut path);
                            work.steps(path.len())?;
                            if !agrees(&path, &overlay.levels, walk, group, members) {
                                continue;
                            }
                            let text = overlay.values.text(at);
                            work.steps(1 + text.len() / 8)?;
                            match serde_json::from_str(text) {
                                Ok(value) => {
                                    let candidate = Candidate {
                                        state,
                                        overlay: index,
                                        at,
                                        value,
                                    };
                                    found.push(candidate)?;
                                }
                                Err(problem) => {
                                    failing.room(&mut malformed, 1)?;
                                    malformed.push((state, index, at, problem));
                                }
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
            found: found.into_vec(),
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
            let _paths = work.take(paths_bytes(asked.len(), overlay.levels.len()))?;
            let (flat, ends) = paths_of(&overlay.values, &asked);
            let paths = sliced(&flat, &ends);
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

    /// The explanation with its attributions: by state, then overlay, then
    /// subject in RS §8 order, ties by value; values on no subject are left out.
    fn ranked(&self, space: &mut Space, unranked: Unranked, work: &mut Work) -> Done<Explanation> {
        let Unranked {
            mut explanation,
            found,
        } = unranked;
        // Per overlay, the subjects asked, ascending, and each one's rank.
        let mut placing = work.ticket();
        let mut asked = vec![Vec::new(); self.overlays.len()];
        work.steps(found.len())?;
        for candidate in &found {
            let asked = &mut asked[candidate.overlay];
            placing.room(asked, 1)?;
            asked.push(candidate.at);
        }
        let mut places: Vec<(Vec<usize>, Vec<u32>)> = Vec::with_capacity(self.overlays.len());
        for (overlay, mut asked) in self.overlays.iter().zip(asked) {
            if asked.is_empty() {
                places.push((asked, Vec::new()));
                continue;
            }
            charge_sort(asked.len(), work)?;
            asked.sort_unstable();
            asked.dedup();
            let _paths = work.take(paths_bytes(asked.len(), overlay.levels.len()))?;
            let (flat, ends) = paths_of(&overlay.values, &asked);
            let paths = sliced(&flat, &ends);
            let ordered = space.subject_order(&overlay.kind, &paths, work)?;
            placing.add(asked.len() * size_of::<u32>())?;
            let mut rank = vec![u32::MAX; asked.len()];
            for (place, &at) in ordered.iter().enumerate() {
                work.tick()?;
                rank[at as usize] = place as u32;
            }
            places.push((asked, rank));
        }
        work.steps(found.len())?;
        let _ranking = work.take(found.len() * size_of::<(u32, Candidate)>())?;
        let mut ranked = Vec::with_capacity(found.len());
        ranked.extend(found.into_iter().filter_map(|found| {
            let (asked, rank) = &places[found.overlay];
            let place = rank[asked.binary_search(&found.at).ok()?];
            (place != u32::MAX).then_some((place, found))
        }));
        drop(places);
        drop(placing);
        charge_sort(ranked.len(), work)?;
        ranked
            .sort_unstable_by_key(|(place, found)| (found.state, found.overlay, *place, found.at));
        let mut attributions = Held::new(work);
        for (_, found) in ranked {
            work.tick()?;
            let overlay = &self.overlays[found.overlay];
            let subject = overlay.values.path(found.at);
            let bytes = overlay.name.len() + size_of_val(&*subject) + found.value.heap_bytes();
            attributions.push_with(bytes, || Attribution {
                state: found.state,
                overlay: overlay.name.clone(),
                subject,
                value: found.value,
            })?;
        }
        explanation.attributions = attributions.into_vec();
        Ok(explanation)
    }
}

impl HeapBytes for Attributing {
    fn heap_bytes(&self) -> usize {
        self.overlays.capacity() * size_of::<Attributed>()
            + (self.overlays.iter())
                .map(|overlay| {
                    overlay.name.heap_bytes()
                        + overlay.kind.heap_bytes()
                        + overlay.levels.heap_bytes()
                })
                .sum::<usize>()
    }
}

impl HeapBytes for Explaining {
    fn heap_bytes(&self) -> usize {
        self.packages.heap_bytes() + self.attributing.heap_bytes()
    }
}

/// `explain`'s packages and what explains them, each explained as it is written.
pub struct Explaining {
    pub spec: Arc<Spec>,
    pub relation: Relation,
    pub listers: Arc<Listers>,
    pub packages: Vec<i32>,
    pub attributing: Attributing,
    pub model: Arc<Model>,
}

/// §6's `explain` value, built a package at a time: the next one with a path, held until
/// it is written.
pub struct ExplainItems {
    explaining: Arc<Explaining>,
    next: usize,
    pending: Option<Explanation>,
    // Met building the next item, reported when it would be written.
    failed: Option<Fail>,
    held: Ticket,
}

impl ExplainItems {
    pub fn new(
        explaining: Arc<Explaining>,
        space: &mut Space,
        work: &mut Work,
    ) -> Done<ExplainItems> {
        let mut items = ExplainItems {
            explaining,
            next: 0,
            pending: None,
            failed: None,
            held: work.ticket(),
        };
        items.explain_next(space, work)?;
        Ok(items)
    }

    pub fn done(&self) -> bool {
        self.pending.is_none() && self.failed.is_none()
    }

    pub fn take(&mut self) -> Done<Explanation> {
        match self.failed.take() {
            Some(fail) => Err(fail),
            None => Ok(self.pending.take().expect("an explanation until done")),
        }
    }

    pub fn advance(&mut self, space: &mut Space, work: &mut Work) {
        if let Err(fail) = self.explain_next(space, work) {
            self.failed = Some(fail);
        }
    }

    /// Explains the next package with a path, past those without.
    fn explain_next(&mut self, space: &mut Space, work: &mut Work) -> Done<()> {
        self.pending = None;
        self.held.resize(0)?;
        let explaining = &*self.explaining;
        let (_, walk) = explaining.spec.domain_walk()?;
        while let Some(&package) = explaining.packages.get(self.next) {
            self.next += 1;
            let targets = explaining
                .listers
                .get(&package)
                .map_or(&[][..], Vec::as_slice);
            let (explained, held) = explaining.relation.explained(targets, work)?;
            if explained.states.is_empty() {
                continue;
            }
            let unranked = explaining.attributing.explain(
                &explaining.model,
                walk,
                package,
                explained,
                space,
                work,
            )?;
            self.held.join(held);
            let explanation = explaining.attributing.ranked(space, unranked, work)?;
            self.held.resize(explanation.heap_bytes())?;
            self.pending = Some(explanation);
            return Ok(());
        }
        Ok(())
    }
}

fn paths_bytes(count: usize, width: usize) -> usize {
    count * (size_of::<&[i32]>() + size_of::<usize>() + width * size_of::<i32>())
}

fn paths_of(values: &OverlayValues, asked: &[usize]) -> (Vec<i32>, Vec<usize>) {
    let (mut flat, mut ends) = (Vec::new(), Vec::with_capacity(asked.len()));
    let mut path = Vec::new();
    for &at in asked {
        values.path_into(at, &mut path);
        flat.extend_from_slice(&path);
        ends.push(flat.len());
    }
    (flat, ends)
}

fn sliced<'a>(flat: &'a [i32], ends: &[usize]) -> Vec<&'a [i32]> {
    let mut start = 0;
    ends.iter()
        .map(|&end| {
            let path = &flat[start..end];
            start = end;
            path
        })
        .collect()
}

// Per source, ascending, the members whose routes enter it: a member source, the member
// a crossing names, and for a query source every member whose `enter` lists it.
fn admitted(model: &Model, routes: &[(i32, Route)], work: &mut Work) -> Done<Groups<i32, i32>> {
    let mut admitted = Groups::new(work);
    if !model.crosses() {
        return Ok(admitted);
    }
    let entering = model.entering(work)?;
    let owners = &entering.owners;
    for &(group, route) in routes {
        work.one()?;
        match route {
            Route::Source(source) if source == group => {
                let owners = owners.of(group);
                work.steps(owners.len())?;
                admitted.extend(group, owners.iter().copied())?;
            }
            Route::Source(member) => admitted.push(group, member)?,
            Route::Crossing(node) => admitted.push(group, model.subject_of(node))?,
        }
    }
    for members in admitted.values() {
        charge_sort(members.len(), work)?;
    }
    admitted.sort_dedup();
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
