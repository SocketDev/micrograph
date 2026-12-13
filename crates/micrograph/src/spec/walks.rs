use super::compile::Scope;
use super::error::{Compiled, fail};
use super::json::{Json, member};
use super::paths::{kind_at, kind_name, leads_to, role, rooted, slot_to, target_of};
use super::read::{list, members, object, paths, text};
use super::{Crossing, Level, Rewrite, Subject, UnionPart, Walk, WalkFlag};

pub fn walk<'a>(walks: &'a [Walk], name: &str) -> Option<&'a Walk> {
    walks.iter().find(|walk| walk.name == name)
}

pub fn walk_named<'a>(walks: &'a [Walk], name: Option<&Json>, at: &str) -> Compiled<&'a Walk> {
    let name = text(name, at)?;
    match walk(walks, name) {
        Some(walk) => Ok(walk),
        None => fail(at, format!("names no walk {name}")),
    }
}

pub fn compile_walks(scope: &Scope, value: Option<&Json>) -> Compiled<Vec<Walk>> {
    let kinds = scope.kinds;
    let mut walks = Vec::new();
    for (name, entry) in members(value, "walks")? {
        let at = format!("walks.{name}");
        let walk = object(Some(entry), &at)?;
        let from = scope.kind_named(member(walk, "from"), &format!("{at}.from"))?;
        let roots = role(
            kinds,
            from,
            text(member(walk, "roots"), &format!("{at}.roots"))?,
            &at,
        )?;
        let node = target_of(kinds, from, roots, &at)?;
        let rewrite = match member(walk, "rewrite") {
            None => None,
            Some(rewrite) => {
                let rewrite = object(Some(rewrite), &format!("{at}.rewrite"))?;
                let slot = role(
                    kinds,
                    from,
                    text(member(rewrite, "slot"), &format!("{at}.rewrite.slot"))?,
                    &at,
                )?;
                Some((rewrite, slot, target_of(kinds, from, slot, &at)?))
            }
        };
        let cross = match member(walk, "cross") {
            None => None,
            Some(cross) => Some(object(Some(cross), &format!("{at}.cross"))?),
        };
        let entered = match cross {
            None => None,
            Some(cross) => {
                let into = scope.kind_named(member(cross, "into"), &format!("{at}.cross.into"))?;
                let enter = role(
                    kinds,
                    into,
                    text(member(cross, "enter"), &format!("{at}.cross.enter"))?,
                    &at,
                )?;
                if target_of(kinds, into, enter, &at)? != from {
                    return fail(
                        format!("{at}.cross.enter"),
                        format!("lists no {}", kind_name(kinds, from)),
                    );
                }
                Some((cross, into, enter))
            }
        };
        let walk_flag = |field: &str| -> Compiled<Option<WalkFlag>> {
            let Some(value) = member(walk, field) else {
                return Ok(None);
            };
            let flag = text(Some(value), &format!("{at}.{field}"))?;
            let of = |kind: i32| {
                kind_at(kinds, kind)
                    .and_then(|kind| kind.flag_names.iter().position(|name| name == flag))
            };
            let found = WalkFlag {
                node: of(node),
                from: of(from),
            };
            if found.node.is_none() && found.from.is_none() {
                return fail(
                    format!("{at}.{field}"),
                    format!(
                        "names no flag of {} or {}",
                        kind_name(kinds, node),
                        kind_name(kinds, from)
                    ),
                );
            }
            Ok(Some(found))
        };
        let unresolved = walk_flag("unresolved")?;
        let incomplete = walk_flag("incomplete")?;
        let step = slot_to(
            kinds,
            node,
            member(walk, "step"),
            node,
            &format!("{at}.step"),
        )?;
        let rewrite = match rewrite {
            None => None,
            Some((rewrite, slot, pair)) => Some(Rewrite {
                slot,
                from: slot_to(
                    kinds,
                    pair,
                    member(rewrite, "from"),
                    node,
                    &format!("{at}.rewrite.from"),
                )?,
                to: slot_to(
                    kinds,
                    pair,
                    member(rewrite, "to"),
                    node,
                    &format!("{at}.rewrite.to"),
                )?,
            }),
        };
        let cross = match entered {
            None => None,
            Some((cross, into, enter)) => {
                let via_at = format!("{at}.cross.via");
                let via = role(kinds, node, text(member(cross, "via"), &via_at)?, &at)?;
                let match_at = format!("{at}.cross.match");
                Some(Crossing {
                    via: leads_to(kinds, node, via, into, &via_at)?,
                    into,
                    enter,
                    match_: scope.column(
                        from,
                        text(member(cross, "match"), &match_at)?,
                        &match_at,
                    )?,
                })
            }
        };
        walks.push(Walk {
            name: name.to_string(),
            from,
            roots,
            step,
            node,
            rewrite,
            cross,
            unresolved,
            incomplete,
        });
    }
    Ok(walks)
}

pub fn compile_subjects(
    scope: &Scope,
    walks: &[Walk],
    value: Option<&Json>,
) -> Compiled<Vec<Subject>> {
    let kinds = scope.kinds;
    let mut subjects = Vec::new();
    for (name, entry) in members(value, "subjects")? {
        let at = format!("subjects.{name}");
        let mut levels: Vec<Level> = Vec::new();
        let mut keys = Vec::new();
        let mut kind = -1;
        for (index, value) in list(Some(entry), &at)?.iter().enumerate() {
            let here = format!("{at}[{index}]");
            let level = object(Some(value), &here)?;
            if let Some(block) = member(level, "block") {
                kind = scope.kind_named(Some(block), &here)?;
                levels.push(Level::Block { kind });
                keys.push(format!("block:{kind}"));
            } else if let Some(slot) = member(level, "slot") {
                let slot = role(kinds, kind, text(Some(slot), &here)?, &here)?;
                keys.push(format!("slot:{kind}:{slot}"));
                kind = target_of(kinds, kind, slot, &here)?;
                levels.push(Level::Slot { slot, kind });
            } else if let Some(walk) = member(level, "walk") {
                let walk = walk_named(walks, Some(walk), &here)?;
                if walk.from != kind {
                    return fail(here, format!("walks from no {}", kind_name(kinds, kind)));
                }
                kind = walk.node;
                levels.push(Level::Walk {
                    walk: walk.name.clone(),
                    kind,
                });
                keys.push(format!("walk:{}", walk.name));
            } else if let Some(union) = member(level, "union") {
                let mut parts = Vec::new();
                let mut nodes = Vec::new();
                for (part_index, part) in list(Some(union), &here)?.iter().enumerate() {
                    let part_at = format!("{here}.union[{part_index}]");
                    let part = object(Some(part), &part_at)?;
                    let walk = walk_named(walks, member(part, "walk"), &format!("{part_at}.walk"))?;
                    let starts_at = |start: Option<i32>| -> Compiled<()> {
                        if start == Some(walk.from) {
                            Ok(())
                        } else {
                            let start = start.unwrap_or(-1);
                            fail(
                                &part_at,
                                format!("walks from no {}", kind_name(kinds, start)),
                            )
                        }
                    };
                    if let Some(of) = member(part, "level") {
                        if *of != Json::Number(index as f64 - 2.0) {
                            return fail(here, "unions a walk of no level but its parent's parent");
                        }
                        starts_at(
                            index
                                .checked_sub(2)
                                .and_then(|of| levels.get(of))
                                .map(Level::kind),
                        )?;
                        parts.push(UnionPart::Level {
                            walk: walk.name.clone(),
                        });
                    } else {
                        let each = role(
                            kinds,
                            kind,
                            text(member(part, "each"), &format!("{here}.each"))?,
                            &here,
                        )?;
                        starts_at(Some(target_of(kinds, kind, each, &here)?))?;
                        parts.push(UnionPart::Each {
                            each,
                            walk: walk.name.clone(),
                        });
                    }
                    nodes.push(walk.node);
                }
                let Some(&first) = nodes.first() else {
                    return fail(here, "unions nothing");
                };
                kind = first;
                if nodes.iter().any(|&node| node != kind) {
                    return fail(here, "unions walks of more than one kind");
                }
                levels.push(Level::Union { parts, kind });
                keys.push(format!("union:{index}:{name}"));
            } else if let Some(reach) = member(level, "reach") {
                let reach = object(Some(reach), &format!("{here}.reach"))?;
                let collected = paths(member(reach, "collect"), &format!("{here}.collect"))?;
                let roots_at = format!("{here}.roots");
                let (roots, reached_kind) = rooted(
                    kinds,
                    kind,
                    &paths(member(reach, "roots"), &roots_at)?,
                    &roots_at,
                    None,
                )?;
                let (from_reached, own): (Vec<Vec<String>>, Vec<Vec<String>>) = collected
                    .into_iter()
                    .partition(|path| path.first().is_some_and(|first| first == "reached"));
                let via = match &from_reached[..] {
                    [path] if path.len() == 2 => path[1].clone(),
                    _ => return fail(here, "collects no one slot of what it reaches"),
                };
                let reach_kind =
                    scope.kind_named(member(reach, "kind"), &format!("{here}.kind"))?;
                let step = slot_to(
                    kinds,
                    reached_kind,
                    member(reach, "step"),
                    reached_kind,
                    &format!("{here}.step"),
                )?;
                let collect = if own.is_empty() {
                    Vec::new()
                } else {
                    rooted(
                        kinds,
                        kind,
                        &own,
                        &format!("{here}.collect"),
                        Some(reach_kind),
                    )?
                    .0
                };
                let reached = leads_to(
                    kinds,
                    reached_kind,
                    role(kinds, reached_kind, &via, &here)?,
                    reach_kind,
                    &format!("{here}.collect"),
                )?;
                levels.push(Level::Reach {
                    roots,
                    step,
                    collect,
                    reached,
                    kind: reach_kind,
                });
                kind = reach_kind;
                keys.push(format!("reach:{index}:{name}"));
            } else {
                return fail(here, "is no level");
            }
        }
        if levels.is_empty() {
            return fail(at, "has no levels");
        }
        subjects.push(Subject {
            name: name.to_string(),
            kinds: levels
                .iter()
                .map(|level| {
                    kind_at(kinds, level.kind())
                        .expect("a level has a kind")
                        .name
                        .clone()
                })
                .collect(),
            levels,
            keys,
        });
    }
    Ok(subjects)
}
