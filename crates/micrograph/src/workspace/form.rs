use crate::facts::predicates::{DECLARED_AT, GROUP, UNREACHED};
use crate::facts::{Document, NodeId, WorkspaceId};
use crate::lockfile::compare::{FormDiff, Stated, StatedGroup, compare};
use crate::lockfile::encoding::Workspace;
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
    pub kind: FormBreakKind,
    pub detail: String,
}

/// The first way found that a workspace is not in lockfile form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormBreakKind {
    Unwritten,
    Direct,
    Replacements,
    Listed,
    Unlisted,
}

/// W13 for every workspace of every graph, one workspace's trees at a time.
/// Reports; never refuses. Costs the size of the groups' trees.
pub fn lockfile_form_breaks(doc: &Document, work: &mut Work) -> Done<Vec<FormBreak>> {
    let defined = Defined::of(doc, true, work)?;
    let labels = Labels::of(&defined, work)?;
    let mut expand = expanding(doc);
    let mut breaks = Vec::new();
    for (graph_at, graph) in doc.graphs().enumerate() {
        let graph_facts = GraphFacts::of(&mut expand, graph, &[GROUP, UNREACHED, DECLARED_AT]);
        for workspace in 0..graph.workspaces() {
            let facts = graph_facts.workspace(workspace);
            if let Some((kind, detail)) = form_break(&defined, &labels, &facts, work)? {
                breaks.push(FormBreak {
                    graph: graph_at as u32,
                    workspace,
                    kind,
                    detail,
                });
            }
        }
    }
    Ok(breaks)
}

fn form_break(
    defined: &Defined<'_>,
    labels: &Labels,
    facts: &WorkspaceFacts<'_>,
    work: &mut Work,
) -> Done<Option<(FormBreakKind, String)>> {
    let mut encoder = Workspace::new(FLAGS);
    let mut contexts = Contexts::new();
    let mut groups: Vec<NodeId> = Vec::new();
    let mut all_declared: Vec<Vec<NodeId>> = Vec::new();
    let keys = facts.keys(&[GROUP, DECLARED_AT]);
    for &key in &keys {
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
        let mut member_declared: Vec<NodeId> = Vec::new();
        let mut last = None;
        for &dependency in facts.declared(key) {
            if last == Some(dependency) {
                continue;
            }
            last = Some(dependency);
            member_declared.push(dependency);
            let context = member_contexts
                .iter()
                .copied()
                .find(|&context| trees.at(context, dependency).is_some());
            declared.push(trees.position(context.unwrap_or(0), dependency));
        }
        encoder.add_member(&trees.graph(&contexts, work)?, &directs, &declared, &[]);
        all_declared.push(member_declared);
    }
    let mut unread = MemberTrees::new(defined, labels, None);
    let unreached = facts.unreached();
    for &dependency in unreached {
        unread.position(0, dependency);
    }
    encoder.add_member(&unread.graph(&contexts, work)?, &[], &[], &[]);
    let encoding = encoder.finish(&labels.ranks);
    let stated_groups: Vec<StatedGroup<NodeId>> = groups
        .iter()
        .map(|&group| {
            let (froms, tos) = defined.replaced(group);
            StatedGroup {
                direct: defined.direct(group).to_vec(),
                replacements: froms.iter().zip(tos).collect(),
            }
        })
        .collect();
    let stated = Stated {
        groups: &stated_groups,
        unreached,
        declared: &all_declared,
        listing: true,
    };
    let children = |dependency: NodeId, below: &mut Vec<NodeId>| {
        let children = defined.children(dependency);
        work.steps(children.len() + 1)?;
        below.extend(children);
        Ok(())
    };
    let found = compare(&stated, &encoding, children, |at| labels.content(at))?;
    let doc = defined.doc;
    let group = |at: usize| groups[at] - doc.dependencies();
    Ok(found.map(|found| match found {
        FormDiff::Unwritten => (
            FormBreakKind::Unwritten,
            "its dependencies are not the ones its trees are written as".into(),
        ),
        FormDiff::Direct(at) => (
            FormBreakKind::Direct,
            format!(
                "group {} has direct dependencies its tree does not write",
                group(at)
            ),
        ),
        FormDiff::Replacements(at) => (
            FormBreakKind::Replacements,
            format!("group {} has replacements its tree does not write", group(at)),
        ),
        FormDiff::Listed(dependency) => (
            FormBreakKind::Listed,
            format!("it lists dependency {dependency} as unreached, which a group reads alike"),
        ),
        FormDiff::Unlisted(member, dependency) => (
            FormBreakKind::Unlisted,
            format!(
                "member {} declares dependency {dependency}, which none of its groups reaches, and it is not listed as unreached",
                doc.words().get(keys[member])
            ),
        ),
    }))
}
