use crate::graph::nodes::slots_of;
use crate::graph::records::Records;
use crate::spec::Spec;
use crate::util::lists::{Lists, for_each_strongly_connected};

fn for_each_forbidden_target(spec: &Spec, records: &Records, node: i32, mut each: impl FnMut(i32)) {
    let kind = records.kind_of(node) as usize;
    let form = records.form_of(node).unwrap_or(0);
    for slot in 0..slots_of(spec, records, node).len() {
        if spec.forbidden_cycle_edge(kind, form, slot) {
            records
                .list(node, slot)
                .iter()
                .for_each(|&target| each(target));
        }
    }
}

/// Each cycle of `nodes` that passes through no edge a cycle may pass
/// through, as the ascending positions in `nodes` of its strongly connected
/// component. `inside` gives a target's position, or none outside `nodes`.
pub(crate) fn forbidden_cycles(
    spec: &Spec,
    records: &Records,
    nodes: impl Iterator<Item = i32> + Clone,
    inside: impl Fn(i32) -> Option<usize>,
    visit: &mut dyn FnMut(&[i32]),
) {
    if spec.forbidden_cycle_edges.is_none() {
        return;
    }
    // Only nodes a forbidden edge leaves can be on such a cycle, so the walk
    // takes those alone.
    let mut sources = Vec::new();
    let mut source_of = Vec::new();
    for (at, node) in nodes.clone().enumerate() {
        let mut leaves = false;
        for_each_forbidden_target(spec, records, node, |target| {
            leaves |= inside(target).is_some();
        });
        source_of.push(if leaves { sources.len() as i32 } else { -1 });
        if leaves {
            sources.push(at as i32);
        }
    }
    if sources.is_empty() {
        return;
    }
    let mut edges = Lists::default();
    for (at, node) in nodes.enumerate() {
        if source_of[at] < 0 {
            continue;
        }
        for_each_forbidden_target(spec, records, node, |target| {
            if let Some(source) = inside(target).map(|position| source_of[position])
                && source >= 0
            {
                edges.targets.push(source);
            }
        });
        edges.start.push(edges.targets.len() as i32);
    }
    let mut positions = Vec::new();
    for_each_strongly_connected(&edges, &mut |members| {
        let first = members[0];
        if members.len() > 1 || edges.of(first).contains(&first) {
            positions.clear();
            positions.extend(members.iter().map(|&member| sources[member as usize]));
            visit(&positions);
        }
    });
}

/// The first such cycle's first position, and its size.
pub(crate) fn first_forbidden_cycle(
    spec: &Spec,
    records: &Records,
    nodes: impl Iterator<Item = i32> + Clone,
    inside: impl Fn(i32) -> Option<usize>,
) -> Option<(usize, usize)> {
    let mut found = None;
    forbidden_cycles(spec, records, nodes, inside, &mut |members| {
        found.get_or_insert((members[0] as usize, members.len()));
    });
    found
}

pub(crate) fn forbidden_cycle_detail(records: usize) -> String {
    format!(
        "a cycle of {records} records passes through none of the edges a cycle may pass through"
    )
}
