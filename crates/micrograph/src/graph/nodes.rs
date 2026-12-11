use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::records::Records;
use crate::spec::{Arity, NodeCheck, NodeRule, Spec};

/// As a validator reads it: two targets of one name break `distinctByUnlessAlike`
/// even when alike, as W8 flags them as well.
pub fn node_broken(records: &Records, node: i32, check: NodeCheck) -> bool {
    let first = |node: i32, slot: usize| records.list(node, slot).first().copied();
    match check {
        NodeCheck::NonEmpty { slot } => records.list(node, slot).is_empty(),
        NodeCheck::ListedIn { slot, list } => match first(node, slot) {
            Some(one) => !records.list(node, list).contains(&one),
            None => true,
        },
        NodeCheck::DistinctBy { slot, field } => {
            let targets = records.list(node, slot);
            let names: FxHashSet<_> = targets
                .iter()
                .map(|&target| records.symbol(target, field))
                .collect();
            names.len() != targets.len()
        }
        NodeCheck::DistinctByUnlessAlike { slot, field } => {
            let mut named = FxHashMap::default();
            records.list(node, slot).iter().any(|&target| {
                *named.entry(records.symbol(target, field)).or_insert(target) != target
            })
        }
        NodeCheck::FunctionalPairs { slot, from, to } => {
            let pairs = records.list(node, slot);
            let froms: FxHashSet<Option<i32>> =
                pairs.iter().map(|&entry| first(entry, from)).collect();
            froms.len() != pairs.len()
                || pairs.iter().any(|&entry| froms.contains(&first(entry, to)))
        }
        NodeCheck::TwoOfOne { from, to, via } => {
            // Nodes of two kinds are two nodes, so the target alone tells its form.
            let through = |target: Option<i32>| target.and_then(|target| first(target, via));
            let (left, right) = (first(node, from), first(node, to));
            !(left.is_some() && left != right && through(left) == through(right))
        }
    }
}

/// Each node rule of the node's kind it breaks, in the spec's order.
pub fn node_breaks<'s>(
    spec: &'s Spec,
    records: &Records,
    node: i32,
) -> impl Iterator<Item = &'s NodeRule> {
    let rules = usize::try_from(records.kind_of(node))
        .ok()
        .and_then(|kind| spec.node_rules.get(kind))
        .map_or(&[][..], Vec::as_slice);
    rules
        .iter()
        .filter(move |rule| node_broken(records, node, rule.check))
}

/// The first list of the node's form that is out of order or repeats an entry.
pub fn list_break(spec: &Spec, records: &Records, node: i32) -> Option<String> {
    let kind = spec.kind(records.kind_of(node))?;
    let form = &kind.forms[records.form_of(node)?];
    form.slots.iter().enumerate().find_map(|(slot, declared)| {
        let targets = records.list(node, slot);
        if declared.arity == Arity::Set {
            targets
                .windows(2)
                .any(|pair| pair[0] >= pair[1])
                .then(|| format!("{} is not ascending without repeats", declared.name))
        } else if targets.len() > 1 {
            let distinct: FxHashSet<_> = targets.iter().collect();
            (distinct.len() < targets.len()).then(|| format!("{} repeats an entry", declared.name))
        } else {
            None
        }
    })
}

/// The first edge to a later record of its block, but a forward edge or one
/// within its cycle; W10 orders no edge to another block.
pub fn forward_break(
    spec: &Spec,
    records: &Records,
    node: i32,
    in_one_cycle: impl Fn(i32, i32) -> bool,
    named: impl Fn(i32) -> String,
) -> Option<String> {
    let kind = records.kind_of(node);
    let form_index = records.form_of(node)?;
    let form = &spec.kind(kind)?.forms[form_index];
    for (slot, declared) in form.slots.iter().enumerate() {
        if declared.target_kind != kind {
            continue;
        }
        let forward = spec.references.edge(kind, form_index, slot);
        if forward.is_some_and(|edge| !edge.within_cycle) {
            continue;
        }
        for &to in records.list(node, slot) {
            if to >= node && !(forward.is_some() && in_one_cycle(node, to)) {
                return Some(format!("{} names the later {}", declared.name, named(to)));
            }
        }
    }
    None
}
