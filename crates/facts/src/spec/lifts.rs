use super::compile::Scope;
use super::error::{Compiled, fail};
use super::json::{Json, Members, member};
use super::paths::{can_lead, kind_at, kind_name, leads_to, role};
use super::read::{list, object, text};
use super::walks::{self, walk_named};
use super::{
    Dependencies, Domain, Kind, Level, LiftForm, PathTrie, SpecLift, Subject, UnionPart, Walk,
    deeper,
};
use crate::util::js::number;

pub fn subject_named<'a>(
    subjects: &'a [Subject],
    name: Option<&Json>,
    at: &str,
) -> Compiled<&'a Subject> {
    let name = text(name, at)?;
    match subjects.iter().find(|subject| subject.name == name) {
        Some(subject) => Ok(subject),
        None => fail(at, format!("names no subject kind {name}")),
    }
}

pub fn compile_lifts(
    kinds: &[Kind],
    walks: &[Walk],
    subjects: &[Subject],
    value: &Json,
) -> Compiled<Vec<SpecLift>> {
    let lifts = list(Some(value), "lifts")?
        .iter()
        .enumerate()
        .map(|(at, entry)| {
            let at = format!("lifts[{at}]");
            compile_lift(kinds, walks, subjects, object(Some(entry), &at)?, &at)
        })
        .collect::<Compiled<Vec<_>>>()?;
    check_lift_chains(subjects, &lifts)?;
    Ok(lifts)
}

fn compile_lift(
    kinds: &[Kind],
    walks: &[Walk],
    subjects: &[Subject],
    entry: &Members,
    at: &str,
) -> Compiled<SpecLift> {
    let from = subject_named(subjects, member(entry, "from"), &format!("{at}.from"))?;
    let to = subject_named(subjects, member(entry, "to"), &format!("{at}.to"))?;
    let form = match member(entry, "form") {
        Some(Json::String(form)) if ["end", "level", "reach", "name"].contains(&form.as_str()) => {
            form.as_str()
        }
        _ => return fail(format!("{at}.form"), "is no lift form"),
    };
    let lift = |form: LiftForm| {
        Ok(SpecLift {
            from: from.name.clone(),
            to: to.name.clone(),
            form,
        })
    };
    let unfit = || {
        fail(
            at,
            format!("cannot lift {} to {} by {form}", from.name, to.name),
        )
    };
    if std::ptr::eq(from, to) {
        return unfit();
    }
    let (source, target) = (&from.levels[..], &to.levels[..]);
    let last = source.last();
    match form {
        "end" => {
            if same(but_last(source, 1), target) {
                lift(LiftForm::End)
            } else {
                unfit()
            }
        }
        "level" => {
            let fits = match (last, source.len().checked_sub(2).map(|at| &source[at]), target.last()) {
                (
                    Some(Level::Walk { walk, .. }),
                    Some(Level::Slot { slot: skipped, .. }),
                    Some(Level::Union { parts, .. }),
                ) => {
                    same(but_last(source, 2), but_last(target, 1))
                        && parts.iter().any(|part| {
                            matches!(part, UnionPart::Each { each, walk: by } if each == skipped && by == walk)
                        })
                }
                _ => false,
            };
            if fits { lift(LiftForm::Level) } else { unfit() }
        }
        "reach" => {
            let (Some(Level::Walk { walk, .. }), Some(Level::Reach { roots, step, .. })) =
                (last, target.last())
            else {
                return unfit();
            };
            if target.len() != 2 || !same_level(&target[0], &source[0]) {
                return unfit();
            }
            let inner = if source.len() >= 2 {
                &source[1..source.len() - 1]
            } else {
                &[][..]
            };
            let slots: Vec<usize> = inner
                .iter()
                .filter_map(|level| match level {
                    Level::Slot { slot, .. } => Some(*slot),
                    _ => None,
                })
                .collect();
            let walk = walks::walk(walks, walk).expect("a level walks a walk");
            let along = |tail: &[usize]| {
                let path: Vec<usize> = slots.iter().chain(tail).copied().collect();
                has_path(roots, &path)
            };
            let rooted = slots.len() == inner.len()
                && *step == walk.step
                && along(&[walk.roots])
                && walk
                    .rewrite
                    .is_none_or(|rewrite| along(&[rewrite.slot, rewrite.to]));
            if rooted {
                lift(LiftForm::Reach)
            } else {
                unfit()
            }
        }
        _ => {
            let named = last.and_then(|last| kind_at(kinds, last.kind()));
            let (&[Level::Block { kind: block }], Some(named)) = (target, named) else {
                return unfit();
            };
            let slots: Vec<usize> = (0..named.roles.len())
                .filter(|&slot| can_lead(Some(named), slot, block))
                .collect();
            match slots[..] {
                [slot] => lift(LiftForm::Name { slot }),
                _ => unfit(),
            }
        }
    }
}

fn but_last(levels: &[Level], count: usize) -> &[Level] {
    &levels[..levels.len().saturating_sub(count)]
}

fn same(x: &[Level], y: &[Level]) -> bool {
    x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same_level(x, y))
}

fn same_level(x: &Level, y: &Level) -> bool {
    match (x, y) {
        (Level::Block { kind: x }, Level::Block { kind: y }) => x == y,
        (Level::Slot { slot: x, kind: a }, Level::Slot { slot: y, kind: b }) => x == y && a == b,
        (Level::Walk { walk: x, .. }, Level::Walk { walk: y, .. }) => x == y,
        (Level::Union { parts: x, .. }, Level::Union { parts: y, .. }) => x == y,
        (
            Level::Reach {
                roots: x_roots,
                step: x_step,
                collect: x_collect,
                reached: x_reached,
                kind: x_kind,
            },
            Level::Reach {
                roots: y_roots,
                step: y_step,
                collect: y_collect,
                reached: y_reached,
                kind: y_kind,
            },
        ) => {
            same_tries(x_roots, y_roots)
                && x_step == y_step
                && same_tries(x_collect, y_collect)
                && x_reached == y_reached
                && x_kind == y_kind
        }
        _ => false,
    }
}

fn sorted(tries: &[PathTrie]) -> Vec<&PathTrie> {
    let mut sorted: Vec<&PathTrie> = tries.iter().collect();
    sorted.sort_by_key(|trie| trie.slot);
    sorted
}

/// A reach lists what its paths reach in node order, so their order is no part of it.
fn same_tries(x: &[PathTrie], y: &[PathTrie]) -> bool {
    x.len() == y.len()
        && sorted(x).into_iter().zip(sorted(y)).all(|(x, y)| {
            x.slot == y.slot && x.leaf == y.leaf && deeper(|| same_tries(&x.below, &y.below))
        })
}

fn has_path(tries: &[PathTrie], path: &[usize]) -> bool {
    let mut level = tries;
    for (at, slot) in path.iter().enumerate() {
        let Some(found) = level.iter().find(|trie| trie.slot == *slot) else {
            return false;
        };
        if at == path.len() - 1 {
            return found.leaf;
        }
        level = &found.below;
    }
    false
}

fn check_lift_chains(subjects: &[Subject], lifts: &[SpecLift]) -> Compiled<()> {
    let mut pairs: Vec<(&str, &str)> = Vec::new();
    for (at, lift) in lifts.iter().enumerate() {
        let pair = (lift.from.as_str(), lift.to.as_str());
        if pairs.contains(&pair) {
            return fail(
                format!("lifts[{at}]"),
                format!("lifts {} to {} again", lift.from, lift.to),
            );
        }
        pairs.push(pair);
    }
    let ends = end_lifts(lifts);
    for subject in subjects {
        let from = subject.name.as_str();
        let by_ends = shortest_chains(from, &ends);
        for (to, count) in shortest_chains(from, &lifts.iter().collect::<Vec<_>>()) {
            let chosen = by_ends
                .iter()
                .find(|(end, _)| *end == to)
                .map_or(count, |&(_, count)| count);
            if chosen > 1.0 {
                return fail(
                    "lifts",
                    format!("join {from} to {to} by {} shortest chains", number(chosen)),
                );
            }
        }
    }
    Ok(())
}

fn end_lifts(lifts: &[SpecLift]) -> Vec<&SpecLift> {
    lifts
        .iter()
        .filter(|lift| lift.form == LiftForm::End)
        .collect()
}

/// Each subject kind lifts reach from `from`, with how many shortest chains reach it.
fn shortest_chains<'a>(from: &'a str, lifts: &[&'a SpecLift]) -> Vec<(&'a str, f64)> {
    let mut chains: Vec<(&str, f64)> = vec![(from, 1.0)];
    let mut frontier = vec![from];
    while !frontier.is_empty() {
        let mut next: Vec<(&str, f64)> = Vec::new();
        for kind in &frontier {
            let count = chains
                .iter()
                .find(|(chained, _)| chained == kind)
                .map_or(0.0, |&(_, count)| count);
            for lift in lifts.iter().filter(|lift| lift.from == *kind) {
                let to = lift.to.as_str();
                if chains.iter().any(|(chained, _)| *chained == to) {
                    continue;
                }
                match next.iter_mut().find(|(each, _)| *each == to) {
                    Some((_, sum)) => *sum += count,
                    None => next.push((to, count)),
                }
            }
        }
        frontier = next.iter().map(|&(kind, _)| kind).collect();
        chains.extend(next);
    }
    chains
}

pub fn compile_domain(
    scope: &Scope,
    walks: &[Walk],
    subjects: &[Subject],
    lifts: &[SpecLift],
    entry: &Json,
) -> Compiled<Domain> {
    let kinds = scope.kinds;
    let domain = object(Some(entry), "domain")?;
    let walk = walk_named(walks, member(domain, "walk"), "domain.walk")?;
    let package = scope.kind_named(member(domain, "package"), "domain.package")?;
    let dependencies = object(member(domain, "dependencies"), "domain.dependencies")?;
    let kind = scope.kind_named(member(dependencies, "kind"), "domain.dependencies.kind")?;
    if kind != walk.node {
        return fail(
            "domain.dependencies.kind",
            format!("is not the node kind of walk {}", walk.name),
        );
    }
    let at = "domain.dependencies.slot";
    let slot = leads_to(
        kinds,
        kind,
        role(kinds, kind, text(member(dependencies, "slot"), at)?, at)?,
        package,
        at,
    )?;
    let optional_subject = |field: &str| {
        member(domain, field)
            .map(|name| subject_named(subjects, Some(name), &format!("domain.{field}")))
            .transpose()
    };
    let uses = optional_subject("uses")?;
    if let Some(uses) = uses {
        let ends_in_walk = matches!(uses.levels.last(), Some(Level::Walk { walk: last, .. }) if *last == walk.name);
        if !ends_in_walk {
            return fail("domain.uses", format!("ends in no walk {}", walk.name));
        }
    }
    let unreached = member(domain, "unreached")
        .map(|name| walk_named(walks, Some(name), "domain.unreached"))
        .transpose()?;
    if unreached.is_some_and(|unreached| unreached.node != kind) {
        return fail(
            "domain.unreached",
            format!("is not a walk over {}", kind_name(kinds, kind)),
        );
    }
    let workspace = optional_subject("workspace")?;
    let reads = optional_subject("reads")?;
    if let Some(reads) = reads {
        if reads.levels.last().map(Level::kind) != Some(kind) {
            return fail(
                "domain.reads",
                format!("ends in no {}", kind_name(kinds, kind)),
            );
        }
        if let Some(workspace) = workspace {
            let below = !std::ptr::eq(workspace, reads)
                && shortest_chains(&reads.name, &end_lifts(lifts))
                    .iter()
                    .any(|(kind, _)| *kind == workspace.name);
            if !below {
                return fail("domain.reads", format!("lies below no {}", workspace.name));
            }
        }
    }
    let name = |subject: Option<&Subject>| subject.map(|subject| subject.name.clone());
    Ok(Domain {
        walk: walk.name.clone(),
        package,
        dependencies: Dependencies { kind, slot },
        uses: name(uses),
        unreached: unreached.map(|walk| walk.name.clone()),
        workspace: name(workspace),
        reads: name(reads),
    })
}
