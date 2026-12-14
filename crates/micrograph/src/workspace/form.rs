use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::{Document, NodeId, WorkspaceId};
use crate::lockfile::encoding::{Encoding, Workspace};
use crate::util::refine::{Rankable, rank_by_first};
use crate::work::{Done, Work};
use crate::workspace::read::{
    Contexts, Defined, FLAGS, GraphFacts, Labels, WorkspaceFacts, expanding,
};
use crate::workspace::trees::MemberTrees;

/// A workspace whose dependencies are not in lockfile form (W13).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormBreak {
    pub graph: u32,
    pub workspace: WorkspaceId,
    pub detail: String,
}

/// W13 for every workspace of every graph, one workspace's trees at a time.
/// Reports; never refuses. Costs the size of the groups' trees.
pub fn lockfile_form_breaks(doc: &Document, work: &mut Work) -> Done<Vec<FormBreak>> {
    let defined = Defined::of(doc, true, work)?;
    let labels = Labels::of(&defined, work)?;
    let mut expand = expanding(doc);
    let mut breaks = Vec::new();
    for (graph_at, graph) in doc.graphs().enumerate() {
        let graph_facts = GraphFacts::of(&mut expand, graph);
        for workspace in 0..graph.workspaces() {
            let facts = graph_facts.workspace(workspace);
            if let Some(detail) = form_break(&defined, &labels, &facts, work)? {
                breaks.push(FormBreak {
                    graph: graph_at as u32,
                    workspace,
                    detail,
                });
            }
        }
    }
    Ok(breaks)
}

const UNWRITTEN: &str = "its dependencies are not the ones its trees are written as";

fn form_break(
    defined: &Defined<'_>,
    labels: &Labels,
    facts: &WorkspaceFacts<'_>,
    work: &mut Work,
) -> Done<Option<String>> {
    let mut encoder = Workspace::new(FLAGS);
    let mut contexts = Contexts::new();
    let mut groups: Vec<NodeId> = Vec::new();
    for key in facts.keys(true) {
        let mut trees = MemberTrees::new(defined, labels, None);
        let mut member_contexts: Vec<usize> = Vec::new();
        let mut directs: Vec<Vec<u32>> = Vec::new();
        for &group in facts.groups(key) {
            let context = contexts.of(defined, group);
            if !member_contexts.contains(&context) {
                member_contexts.push(context);
            }
            let direct = defined.direct(group);
            work.steps(direct.len() + 1)?;
            directs.push(
                direct
                    .iter()
                    .map(|dependency| trees.position(context, dependency))
                    .collect(),
            );
            trees.read(&contexts, work)?;
            groups.push(group);
        }
        let mut declared: Vec<u32> = Vec::new();
        let mut last = None;
        for &dependency in facts.declared(key) {
            if last == Some(dependency) {
                continue;
            }
            last = Some(dependency);
            let context = member_contexts
                .iter()
                .copied()
                .find(|&context| trees.at(context, dependency).is_some());
            declared.push(trees.position(context.unwrap_or(0), dependency));
        }
        encoder.add_member(&trees.graph(&contexts, work)?, &directs, &declared, &[]);
    }
    let mut unread = MemberTrees::new(defined, labels, None);
    let unreached = facts.unreached();
    for &dependency in unreached {
        unread.position(0, dependency);
    }
    encoder.add_member(&unread.graph(&contexts, work)?, &[], &[], &[]);
    let encoding = encoder.finish(&labels.ranks);
    differs(defined, labels, &encoding, &groups, unreached, work)
}

// Node ids differ between the two, so they are compared by refinement
// over both at once.
fn differs(
    defined: &Defined<'_>,
    labels: &Labels,
    encoding: &Encoding,
    groups: &[NodeId],
    unreached: &[NodeId],
    work: &mut Work,
) -> Done<Option<String>> {
    let mut recorded: Vec<NodeId> = Vec::new();
    let mut local_of: FxHashMap<NodeId, u32> = FxHashMap::default();
    let local = |local_of: &mut FxHashMap<NodeId, u32>,
                 dependency: NodeId,
                 recorded: &mut Vec<NodeId>|
     -> u32 {
        *local_of.entry(dependency).or_insert_with(|| {
            recorded.push(dependency);
            (recorded.len() - 1) as u32
        })
    };
    for &group in groups {
        let (froms, tos) = defined.replaced(group);
        for dependency in defined.direct(group).iter().chain(froms).chain(tos) {
            local(&mut local_of, dependency, &mut recorded);
        }
    }
    for &dependency in unreached {
        local(&mut local_of, dependency, &mut recorded);
    }
    let mut edges = Rankable::new();
    let mut at = 0;
    while at < recorded.len() {
        let children = defined.children(recorded[at]);
        work.steps(children.len() + 1)?;
        for child in children {
            edges.target(local(&mut local_of, child, &mut recorded) as i32);
        }
        edges.end_list(false);
        edges.end_node();
        at += 1;
    }
    let written = recorded.len();
    if encoding.contents.len() != written {
        return Ok(Some(UNWRITTEN.into()));
    }
    for targets in &encoding.depends_on {
        for &target in targets {
            edges.target((target as usize + written) as i32);
        }
        edges.end_list(false);
        edges.end_node();
    }
    let firsts = recorded
        .iter()
        .map(|&dependency| labels.content(dependency))
        .chain(encoding.contents.iter().copied());
    let rank = rank_by_first(&edges, firsts);
    let of_document = |dependency: NodeId| rank[local_of[&dependency] as usize];
    let of_encoding = |dependency: u32| rank[dependency as usize + written];
    let mut sides = vec![0u8; 2 * written];
    for at in 0..written {
        sides[rank[at] as usize] |= 1;
        sides[rank[at + written] as usize] |= 2;
    }
    if sides.iter().any(|&side| side == 1 || side == 2) {
        return Ok(Some(UNWRITTEN.into()));
    }
    for (index, &group) in groups.iter().enumerate() {
        let Some(encoded) = encoding.groups.get(index) else {
            return Ok(Some(UNWRITTEN.into()));
        };
        let have = defined.direct(group).iter().map(of_document);
        let want = encoded.direct.iter().map(|&at| of_encoding(at));
        if !same_set(have, want) {
            return Ok(Some(format!(
                "group {group} has direct dependencies its tree does not write"
            )));
        }
        let (froms, tos) = defined.replaced(group);
        let have = froms
            .iter()
            .zip(tos)
            .map(|(from, to)| (of_document(from), of_document(to)));
        let want = encoded
            .replacements
            .iter()
            .map(|&(from, to)| (of_encoding(from), of_encoding(to)));
        if !same_set(have, want) {
            return Ok(Some(format!(
                "group {group} has replacements its tree does not write"
            )));
        }
    }
    // Which dependencies a member records is not in the document, so only the
    // unreached it lists are checked, not the ones it might leave out.
    let listable: FxHashSet<u32> = encoding
        .unreached
        .iter()
        .map(|&dependency| of_encoding(dependency))
        .collect();
    Ok(unreached
        .iter()
        .find(|&&dependency| !listable.contains(&of_document(dependency)))
        .map(|unlisted| {
            format!("it lists dependency {unlisted} as unreached, which a group reads alike")
        }))
}

fn same_set<T: Ord>(have: impl Iterator<Item = T>, want: impl Iterator<Item = T>) -> bool {
    let set = |mut items: Vec<T>| {
        items.sort_unstable();
        items.dedup();
        items
    };
    set(have.collect()) == set(want.collect())
}
