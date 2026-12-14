use super::compile::Scope;
use super::error::{Compiled, fail};
use super::json::{Json, member};
use super::paths::{form_leads, kind_at, kind_name, role, rooted, slot_to, target_of};
use super::read::{flag, list, members, object, paths, text, texts};
use super::walks;
use super::{
    Extension, Level, Match, NodeCheck, NodeRule, Numbering, Param, ReachedWithin, Rebinding,
    Subject, UnionPart, Walk,
};

pub fn compile_node_rules(scope: &Scope, value: Option<&Json>) -> Compiled<Vec<Vec<NodeRule>>> {
    let kinds = scope.kinds;
    let mut rules: Vec<Vec<NodeRule>> = kinds.iter().map(|_| Vec::new()).collect();
    for (index, entry) in list(value, "nodeRules")?.iter().enumerate() {
        let at = format!("nodeRules[{index}]");
        let rule = object(Some(entry), &at)?;
        let kind = scope.kind_named(member(rule, "kind"), &format!("{at}.kind"))?;
        let slot = |name: &str| {
            role(
                kinds,
                kind,
                text(member(rule, name), &format!("{at}.{name}"))?,
                &at,
            )
        };
        let name = text(member(rule, "rule"), &format!("{at}.rule"))?.to_string();
        let detail = text(member(rule, "detail"), &format!("{at}.detail"))?.to_string();
        let builder = flag(member(rule, "builder"), &format!("{at}.builder"), true)?;
        let field_of = |target: i32| {
            scope.column(
                target,
                text(member(rule, "field"), &format!("{at}.field"))?,
                &at,
            )
        };
        let check = match text(member(rule, "check"), &format!("{at}.check"))? {
            "nonEmpty" => NodeCheck::NonEmpty {
                slot: slot("slot")?,
            },
            "listedIn" => NodeCheck::ListedIn {
                slot: slot("slot")?,
                list: slot("list")?,
            },
            check @ ("distinctBy" | "distinctByUnlessAlike") => {
                let of = slot("slot")?;
                let field = field_of(target_of(kinds, kind, of, &at)?)?;
                if check == "distinctBy" {
                    NodeCheck::DistinctBy { slot: of, field }
                } else {
                    NodeCheck::DistinctByUnlessAlike { slot: of, field }
                }
            }
            "functionalPairs" => {
                let of = slot("slot")?;
                let pair = target_of(kinds, kind, of, &at)?;
                let pair_slot = |name: &str| {
                    role(
                        kinds,
                        pair,
                        text(member(rule, name), &format!("{at}.{name}"))?,
                        &at,
                    )
                };
                NodeCheck::FunctionalPairs {
                    slot: of,
                    from: pair_slot("from")?,
                    to: pair_slot("to")?,
                }
            }
            "twoOfOne" => {
                let from = slot("from")?;
                let to = slot("to")?;
                let via = role(
                    kinds,
                    target_of(kinds, kind, from, &at)?,
                    text(member(rule, "via"), &format!("{at}.via"))?,
                    &at,
                )?;
                NodeCheck::TwoOfOne { from, to, via }
            }
            check => return fail(at, format!("has no check {check}")),
        };
        rules[kind as usize].push(NodeRule {
            rule: name,
            detail,
            builder,
            check,
        });
    }
    Ok(rules)
}

pub fn compile_reached_within(scope: &Scope, value: &Json) -> Compiled<ReachedWithin> {
    let kinds = scope.kinds;
    let within = object(Some(value), "reachedWithin")?;
    let scope_kind = scope.kind_named(member(within, "scope"), "reachedWithin.scope")?;
    let within_slot = role(
        kinds,
        scope_kind,
        text(member(within, "within"), "reachedWithin.within")?,
        "reachedWithin",
    )?;
    let within_roots = paths(member(within, "roots"), "reachedWithin.roots")?;
    let within_kind = scope.kind_named(member(within, "kind"), "reachedWithin.kind")?;
    let slot_name = kind_at(kinds, scope_kind).and_then(|kind| kind.roles.get(within_slot));
    let leads_through = |path: &Vec<String>| path.first() == slot_name;
    let listed_paths: Vec<Vec<String>> = within_roots
        .iter()
        .filter(|path| leads_through(path))
        .map(|path| path[1..].to_vec())
        .collect();
    let own_paths: Vec<Vec<String>> = within_roots
        .iter()
        .filter(|path| !leads_through(path))
        .cloned()
        .collect();
    let member_kind = target_of(kinds, scope_kind, within_slot, "reachedWithin")?;
    if within_roots.is_empty() {
        return fail("reachedWithin.roots", "is empty");
    }
    let roots_from = |from: i32, of: &[Vec<String>]| -> Compiled<_> {
        if of.is_empty() {
            Ok(Vec::new())
        } else {
            Ok(rooted(kinds, from, of, "reachedWithin.roots", Some(within_kind))?.0)
        }
    };
    let target = role(
        kinds,
        within_kind,
        text(member(within, "target"), "reachedWithin.target")?,
        "reachedWithin",
    )?;
    let leads: Vec<bool> = kind_at(kinds, within_kind)
        .map(|kind| {
            kind.forms
                .iter()
                .map(|form| form_leads(form, target, member_kind))
                .collect()
        })
        .unwrap_or_default();
    if !leads.contains(&true) {
        return fail(
            "reachedWithin.target",
            format!("leads to no {}", kind_name(kinds, member_kind)),
        );
    }
    Ok(ReachedWithin {
        rule: text(member(within, "rule"), "reachedWithin.rule")?.to_string(),
        scope: scope_kind,
        within: within_slot,
        listed: roots_from(member_kind, &listed_paths)?,
        own: roots_from(scope_kind, &own_paths)?,
        step: slot_to(
            kinds,
            within_kind,
            member(within, "step"),
            within_kind,
            "reachedWithin.step",
        )?,
        kind: within_kind,
        leads,
        member: member_kind,
        target,
    })
}

pub fn compile_numbering(scope: &Scope, roots: &[i32], value: &Json) -> Compiled<Numbering> {
    let kinds = scope.kinds;
    let numbered = object(Some(value), "numbering")?;
    let kind = scope.kind_named(member(numbered, "kind"), "numbering.kind")?;
    let at = "numbering.roots";
    let all = paths(member(numbered, "roots"), at)?;
    if all.is_empty() && !roots.contains(&kind) {
        return fail(at, "is empty");
    }
    let has_first =
        |root: i32, first: &str| kind_at(kinds, root).and_then(|of| of.role(first)).is_some();
    let mut taken: Vec<Vec<Vec<String>>> = vec![Vec::new(); roots.len()];
    for path in &all {
        let Some(first) = path.first() else {
            return fail(at, "has an empty path");
        };
        let mut took = false;
        let mut refused = None;
        for (index, &root) in roots.iter().enumerate() {
            if !has_first(root, first) {
                continue;
            }
            match rooted(kinds, root, std::slice::from_ref(path), at, Some(kind)) {
                Ok(_) => {
                    took = true;
                    taken[index].push(path.clone());
                }
                Err(refusal) => {
                    refused.get_or_insert(refusal);
                }
            }
        }
        if !took {
            if let Some(refusal) = refused {
                return Err(refusal);
            }
            let names: Vec<&str> = roots.iter().map(|&root| kind_name(kinds, root)).collect();
            return fail(
                at,
                format!("names no slot {first} of {}", names.join(" or ")),
            );
        }
    }
    let from_roots = roots
        .iter()
        .zip(&taken)
        .map(|(&root, own)| {
            if own.is_empty() {
                Ok(Vec::new())
            } else {
                Ok(rooted(kinds, root, own, at, Some(kind))?.0)
            }
        })
        .collect::<Compiled<Vec<_>>>()?;
    Ok(Numbering {
        rule: text(member(numbered, "rule"), "numbering.rule")?.to_string(),
        kind,
        step: slot_to(
            kinds,
            kind,
            member(numbered, "step"),
            kind,
            "numbering.step",
        )?,
        roots: from_roots,
    })
}

pub fn compile_rebinding(
    scope: &Scope,
    walks: &[Walk],
    subjects: &[Subject],
    value: &Json,
) -> Compiled<Rebinding> {
    let kinds = scope.kinds;
    let rebound = object(Some(value), "rebinding")?;
    let mut matches: Vec<(i32, Match)> = Vec::new();
    for (name, entry) in members(member(rebound, "match"), "rebinding.match")? {
        let at = format!("rebinding.match.{name}");
        let kind = scope.kind_by_name(name, &at)?;
        let rule = object(Some(entry), &at)?;
        let matched = if member(rule, "position") == Some(&Json::Bool(true)) {
            Match::Position
        } else {
            let via = member(rule, "via")
                .map(|via| role(kinds, kind, text(Some(via), "via")?, name))
                .transpose()?;
            let of = match via {
                None => kind,
                Some(via) => target_of(kinds, kind, via, name)?,
            };
            let identity = texts(member(rule, "identity"), &format!("{at}.identity"))?
                .iter()
                .map(|field| scope.column(of, field, name))
                .collect::<Compiled<Vec<_>>>()?;
            Match::Identity { identity, via }
        };
        match matches.iter_mut().find(|(matched, _)| *matched == kind) {
            Some((_, rule)) => *rule = matched,
            None => matches.push((kind, matched)),
        }
    }
    let readings = object(member(rebound, "readings"), "rebinding.readings")?;
    let via_role = text(member(readings, "via"), "rebinding.readings.via")?;
    let mut via: Vec<(i32, usize)> = Vec::new();
    let mut prefixes: Vec<i32> = Vec::new();
    let mut read = |walk: &str| -> Compiled<()> {
        let node = walks::walk(walks, walk).expect("a level walks a walk").node;
        if !via.iter().any(|(kind, _)| *kind == node) {
            via.push((node, role(kinds, node, via_role, "rebinding")?));
        }
        Ok(())
    };
    let mut prefix = |kind: i32| {
        if !prefixes.contains(&kind) {
            prefixes.push(kind);
        }
    };
    for subject in subjects {
        for level in &subject.levels {
            match level {
                Level::Block { kind } | Level::Slot { kind, .. } => prefix(*kind),
                Level::Walk { walk, .. } => read(walk)?,
                Level::Union { parts, .. } => {
                    for part in parts {
                        match part {
                            UnionPart::Each { walk, .. } => {
                                read(walk)?;
                                prefix(walks::walk(walks, walk).expect("a part walks a walk").from);
                            }
                            UnionPart::Level { walk } => read(walk)?,
                        }
                    }
                }
                Level::Reach { .. } => {}
            }
        }
    }
    Ok(Rebinding {
        matches,
        via,
        prefixes,
    })
}

pub fn compile_extensions(value: Option<&Json>) -> Compiled<Vec<Extension>> {
    list(value, "extensions")?
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let at = format!("extensions[{index}]");
            let used = object(Some(entry), &at)?;
            let name = text(member(used, "name"), &format!("{at}.name"))?.to_string();
            let rule = text(member(used, "rule"), &format!("{at}.rule"))?.to_string();
            let params = members(member(used, "params"), &format!("{at}.params"))?
                .into_iter()
                .map(|(param, value)| {
                    let here = format!("{at}.params.{param}");
                    let value = match value {
                        Json::Array(_) => Param::Many(texts(Some(value), &here)?),
                        _ => Param::One(text(Some(value), &here)?.to_string()),
                    };
                    Ok((param.to_string(), value))
                })
                .collect::<Compiled<Vec<_>>>()?;
            Ok(Extension { name, rule, params })
        })
        .collect()
}
