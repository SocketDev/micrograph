use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::records::Records;
use crate::spec::{PathTrie, ReachedWithin};
use crate::util::lists::{Lists, for_each_strongly_connected};

const UNKNOWN: i32 = -1;
const MANY: i32 = -2;

/// Each module dependency a workspace reaches whose member it does not list,
/// as (workspace, member), sorted; with a limit, the first that many found, in the order found.
pub fn reached_within_breaks(
    within: &ReachedWithin,
    records: &Records,
    dependencies: &[i32],
    workspaces: &[i32],
    limit: Option<usize>,
) -> Vec<(i32, i32)> {
    let size = records.size;
    let is_module = |dependency: i32| {
        records.kind_of(dependency) == within.kind
            && records.form_of(dependency) == Some(within.form)
    };
    if !dependencies.iter().any(|&dependency| is_module(dependency)) {
        return Vec::new();
    }
    let mut listed_by = vec![0usize; size];
    let mut listers: Vec<(i32, Vec<usize>)> = Vec::new();
    let mut lister_of: FxHashMap<i32, usize> = FxHashMap::default();
    for (index, &workspace) in workspaces.iter().enumerate() {
        for &member in records.list(workspace, within.within) {
            let at = *lister_of.entry(member).or_insert_with(|| {
                listers.push((member, Vec::new()));
                listers.len() - 1
            });
            let listing = &mut listers[at].1;
            if listing.last() != Some(&index) {
                listing.push(index);
                listed_by[member as usize] = listing.len();
            }
        }
    }
    // A module dependency on a member every workspace lists breaks nothing.
    let risky_member = |dependency: i32| {
        let member = is_module(dependency)
            .then(|| records.list(dependency, within.target).first().copied())
            .flatten()?;
        (listed_by[member as usize] != workspaces.len()).then_some(member)
    };
    let pending: Vec<i32> = dependencies
        .iter()
        .copied()
        .filter(|&dependency| risky_member(dependency).is_some())
        .collect();
    if pending.is_empty() {
        return Vec::new();
    }
    let relevant = reaching_any(records, dependencies, pending, within.step);
    let (below, sets) = risky_below(records, &relevant, &risky_member, within.step);
    // One walk serves every member the same workspaces list, so a shared
    // member's tree is walked once.
    let mut checks: Vec<(Vec<usize>, Vec<i32>)> = Vec::new();
    let mut check_of: FxHashMap<Vec<usize>, usize> = FxHashMap::default();
    let mut add_roots = |listing: &[usize], targets: &[i32]| {
        let mut roots = targets
            .iter()
            .copied()
            .filter(|&root| relevant[root as usize])
            .peekable();
        if roots.peek().is_none() {
            return;
        }
        let at = match check_of.get(listing) {
            Some(&at) => at,
            None => {
                checks.push((listing.to_vec(), Vec::new()));
                check_of.insert(listing.to_vec(), checks.len() - 1);
                checks.len() - 1
            }
        };
        checks[at].1.extend(roots);
    };
    for (member, listing) in &listers {
        each_trie_leaf(records, *member, &within.listed, |targets| {
            add_roots(listing, targets)
        });
    }
    for (index, &workspace) in workspaces.iter().enumerate() {
        each_trie_leaf(records, workspace, &within.own, |targets| {
            add_roots(&[index], targets)
        });
    }
    let mut seen = vec![0u32; size];
    let mut counted = vec![0u32; size];
    let mut counted_sets = vec![0u32; sets.len()];
    let mut members_of: FxHashMap<usize, FxHashSet<i32>> = FxHashMap::default();
    let mut breaks = Vec::new();
    for (pass, (listing, roots)) in checks.iter().enumerate() {
        let pass = pass as u32 + 1;
        let mut reached = Vec::new();
        let mut reach = |member: i32, reached: &mut Vec<i32>| {
            if counted[member as usize] != pass {
                counted[member as usize] = pass;
                reached.push(member);
            }
        };
        let mut walk = roots.clone();
        while let Some(dependency) = walk.pop() {
            if seen[dependency as usize] == pass {
                continue;
            }
            seen[dependency as usize] = pass;
            let known = below[dependency as usize];
            if known != MANY {
                if known >= 0 && counted_sets[known as usize] != pass {
                    counted_sets[known as usize] = pass;
                    for &member in &sets[known as usize] {
                        reach(member, &mut reached);
                    }
                }
                continue;
            }
            if let Some(member) = risky_member(dependency) {
                reach(member, &mut reached);
            }
            for &to in records.list(dependency, within.step) {
                if relevant[to as usize] && seen[to as usize] != pass {
                    walk.push(to);
                }
            }
        }
        if reached.is_empty() {
            continue;
        }
        for &index in listing {
            let workspace = workspaces[index];
            let members = members_of.entry(index).or_insert_with(|| {
                records
                    .list(workspace, within.within)
                    .iter()
                    .copied()
                    .collect()
            });
            for &member in &reached {
                // Each break is reported once.
                if members.insert(member) {
                    breaks.push((workspace, member));
                    if limit.is_some_and(|limit| breaks.len() >= limit) {
                        return breaks;
                    }
                }
            }
        }
    }
    breaks.sort_unstable();
    breaks
}

fn each_trie_leaf(records: &Records, from: i32, tries: &[PathTrie], mut visit: impl FnMut(&[i32])) {
    let mut pending: Vec<(i32, &PathTrie)> = tries.iter().rev().map(|trie| (from, trie)).collect();
    while let Some((from, trie)) = pending.pop() {
        let targets = records.list(from, trie.slot);
        if trie.leaf {
            visit(targets);
        }
        for &target in targets.iter().rev() {
            pending.extend(trie.below.iter().rev().map(|below| (target, below)));
        }
    }
}

fn reaching_any(
    records: &Records,
    dependencies: &[i32],
    mut targets: Vec<i32>,
    step: usize,
) -> Vec<bool> {
    let size = records.size;
    let mut start = vec![0usize; size + 1];
    for &dependency in dependencies {
        for &to in records.list(dependency, step) {
            start[to as usize + 1] += 1;
        }
    }
    for at in 0..size {
        start[at + 1] += start[at];
    }
    let mut fill = start[..size].to_vec();
    let mut sources = vec![0i32; start[size]];
    for &dependency in dependencies {
        for &to in records.list(dependency, step) {
            sources[fill[to as usize]] = dependency;
            fill[to as usize] += 1;
        }
    }
    let mut reaching = vec![false; size];
    for &target in &targets {
        reaching[target as usize] = true;
    }
    while let Some(target) = targets.pop() {
        for &from in &sources[start[target as usize]..start[target as usize + 1]] {
            if !reaching[from as usize] {
                reaching[from as usize] = true;
                targets.push(from);
            }
        }
    }
    reaching
}

// Below a dependency, the sorted risky members it reaches. Sets are shared
// where one stands for another, and past a budget linear in the graph a set is
// left to the walk.
fn risky_below(
    records: &Records,
    relevant: &[bool],
    risky_member: &impl Fn(i32) -> Option<i32>,
    step: usize,
) -> (Vec<i32>, Vec<Vec<i32>>) {
    let size = records.size;
    let mut start = Vec::with_capacity(size + 1);
    let mut targets = Vec::new();
    start.push(0);
    for at in 0..size {
        if relevant[at] {
            targets.extend(
                records
                    .list(at as i32, step)
                    .iter()
                    .filter(|&&to| relevant[to as usize]),
            );
        }
        start.push(targets.len() as i32);
    }
    let edges = Lists { start, targets };
    let mut budget = 8 * (size + edges.targets.len());
    let mut below = vec![UNKNOWN; size];
    let mut sets: Vec<Vec<i32>> = Vec::new();
    // Edges inside a component find nothing below yet; its members' own risky
    // members stand in for them.
    for_each_strongly_connected(&edges, &mut |component| {
        if !relevant[component[0] as usize] {
            return;
        }
        let mut own = Vec::new();
        let mut known_sets: Vec<i32> = Vec::new();
        let mut listed = FxHashSet::default();
        for &at in component.iter() {
            if let Some(member) = risky_member(at) {
                own.push(member);
            }
            for &to in edges.of(at) {
                let known = below[to as usize];
                if known != UNKNOWN && listed.insert(known) {
                    known_sets.push(known);
                }
            }
        }
        let known = if listed.contains(&MANY) {
            MANY
        } else {
            match known_sets[..] {
                [only]
                    if own
                        .iter()
                        .all(|member| sets[only as usize].binary_search(member).is_ok()) =>
                {
                    only
                }
                _ => {
                    let cost = own.len()
                        + known_sets
                            .iter()
                            .map(|&set| sets[set as usize].len())
                            .sum::<usize>();
                    if cost > budget {
                        MANY
                    } else {
                        budget -= cost;
                        let mut union = own;
                        for &set in &known_sets {
                            union.extend_from_slice(&sets[set as usize]);
                        }
                        union.sort_unstable();
                        union.dedup();
                        sets.push(union);
                        sets.len() as i32 - 1
                    }
                }
            }
        };
        for &at in component.iter() {
            below[at as usize] = known;
        }
    });
    (below, sets)
}
