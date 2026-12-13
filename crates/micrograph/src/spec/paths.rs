use rustc_hash::{FxHashMap, FxHashSet};

use super::deeper;
use super::error::{Compiled, fail};
use super::json::Json;
use super::read::{named, text};
use super::{Form, Kind, PathTrie};

pub fn kind_at(kinds: &[Kind], kind: i32) -> Option<&Kind> {
    usize::try_from(kind).ok().and_then(|at| kinds.get(at))
}

/// A kind's name as a message names it, `undefined` for none.
pub fn kind_name(kinds: &[Kind], kind: i32) -> &str {
    kind_at(kinds, kind).map_or("undefined", |kind| kind.name.as_str())
}

pub fn role(kinds: &[Kind], kind: i32, name: &str, at: &str) -> Compiled<usize> {
    match kind_at(kinds, kind).and_then(|of| of.role(name)) {
        Some(slot) => Ok(slot),
        None => fail(
            at,
            format!("names no slot {name} of {}", kind_name(kinds, kind)),
        ),
    }
}

pub fn target_of(kinds: &[Kind], kind: i32, slot: usize, at: &str) -> Compiled<i32> {
    let mut targets: Vec<i32> = Vec::new();
    for form in kind_at(kinds, kind).map_or(&[][..], |of| &of.forms) {
        let target = form.slots.get(slot).map_or(-1, |slot| slot.target_kind);
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    match targets[..] {
        [target] => Ok(target),
        _ => {
            let role = kind_at(kinds, kind)
                .and_then(|of| of.roles.get(slot))
                .map_or("undefined", String::as_str);
            fail(
                at,
                format!(
                    "steps through {role} of {} to more than one kind",
                    kind_name(kinds, kind)
                ),
            )
        }
    }
}

fn trie(
    kinds: &[Kind],
    from: i32,
    paths: &[&[String]],
    at: &str,
    ends: &mut Vec<i32>,
) -> Compiled<Vec<PathTrie>> {
    let mut branches: Vec<(&str, Vec<&[String]>)> = Vec::new();
    let mut branch_of: FxHashMap<&str, usize> = FxHashMap::default();
    let mut leaves: FxHashSet<&str> = FxHashSet::default();
    for path in paths {
        let Some((first, rest)) = path.split_first() else {
            return fail(at, "has an empty path");
        };
        let branch = *branch_of.entry(first).or_insert_with(|| {
            branches.push((first, Vec::new()));
            branches.len() - 1
        });
        if rest.is_empty() {
            leaves.insert(first);
        } else {
            branches[branch].1.push(rest);
        }
    }
    branches
        .into_iter()
        .map(|(name, below)| {
            let slot = role(kinds, from, name, at)?;
            let target = target_of(kinds, from, slot, at)?;
            let leaf = leaves.contains(name);
            if leaf && !ends.contains(&target) {
                ends.push(target);
            }
            Ok(PathTrie {
                slot,
                leaf,
                below: deeper(|| trie(kinds, target, &below, at, ends))?,
            })
        })
        .collect()
}

/// Paths read as one list of nodes, so they all end at one kind.
pub fn rooted(
    kinds: &[Kind],
    from: i32,
    paths: &[Vec<String>],
    at: &str,
    end: Option<i32>,
) -> Compiled<(Vec<PathTrie>, i32)> {
    let mut ends = Vec::new();
    let paths: Vec<&[String]> = paths.iter().map(Vec::as_slice).collect();
    let tries = trie(kinds, from, &paths, at, &mut ends)?;
    let only = match ends[..] {
        [] => return fail(at, "is empty"),
        [only] => only,
        _ => return fail(at, "end at more than one kind"),
    };
    match end {
        Some(end) if end != only => fail(at, format!("end at no {}", kind_name(kinds, end))),
        _ => Ok((tries, only)),
    }
}

pub fn slot_to(
    kinds: &[Kind],
    kind: i32,
    name: Option<&Json>,
    target: i32,
    at: &str,
) -> Compiled<usize> {
    let slot = role(kinds, kind, text(name, at)?, at)?;
    if target_of(kinds, kind, slot, at)? == target {
        Ok(slot)
    } else {
        fail(at, format!("leads to no {}", kind_name(kinds, target)))
    }
}

pub fn form_named(kinds: &[Kind], kind: i32, name: Option<&Json>, at: &str) -> Compiled<usize> {
    let names: Vec<String> = kind_at(kinds, kind)
        .map(|of| of.forms.iter().map(|form| form.name.clone()).collect())
        .unwrap_or_default();
    named(&names, text(name, at)?, "form", at)
}

/// A slot whose target differs between forms leads to `target` in some.
pub fn leads_to(kinds: &[Kind], kind: i32, slot: usize, target: i32, at: &str) -> Compiled<usize> {
    if can_lead(kind_at(kinds, kind), slot, target) {
        Ok(slot)
    } else {
        fail(at, format!("leads to no {}", kind_name(kinds, target)))
    }
}

pub fn can_lead(kind: Option<&Kind>, slot: usize, target: i32) -> bool {
    kind.is_some_and(|kind| kind.forms.iter().any(|form| form_leads(form, slot, target)))
}

pub fn form_leads(form: &Form, slot: usize, target: i32) -> bool {
    form.slots
        .get(slot)
        .is_some_and(|slot| slot.target_kind == target)
}
