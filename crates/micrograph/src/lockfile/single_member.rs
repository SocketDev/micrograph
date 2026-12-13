use rustc_hash::FxHashSet;

use crate::graph::records::Records;
use crate::lockfile::roles::{Roles, text_at};
use crate::spec::Spec;

/// A producer's one workspace of one member, read as a package graph: the
/// root member's package first, then the packages its group and the
/// workspace's unreached reach, in walk order.
pub struct SingleMember {
    pub packages: Vec<i32>,
    /// Flag bits in the order `lockfileForm` lists them: the group's for the root.
    pub flags: Vec<u32>,
    pub depends_on: Vec<Vec<i32>>,
}

struct Reader<'a> {
    records: &'a Records,
    roles: &'a Roles,
}

impl Reader<'_> {
    fn name(&self, kind: i32) -> &str {
        self.roles.name(kind)
    }

    fn is(&self, node: i32, kind: i32) -> bool {
        self.records.kind_of(node) == kind
    }

    fn list(&self, node: i32, slot: usize) -> &[i32] {
        self.records.list(node, slot)
    }

    fn id_of(&self, package: i32) -> Result<&str, String> {
        match self.is(package, self.roles.package_kind) {
            true => text_at(self.records, package, self.roles.id),
            false => None,
        }
        .ok_or_else(|| {
            format!(
                "Node {package} is not a {}",
                self.name(self.roles.package_kind)
            )
        })
    }

    fn dependency(&self, node: i32) -> Result<i32, String> {
        let dependency = self.roles.shape().dependency;
        match self.is(node, dependency) {
            true => Ok(node),
            false => Err(format!("Node {node} is not a {}", self.name(dependency))),
        }
    }

    fn subject(&self, dependency: i32) -> i32 {
        let via = self.roles.shape().via;
        self.list(dependency, via).first().copied().unwrap_or(-1)
    }

    // The package a dependency names, or `root` for a member.
    fn target_of(&self, node: i32, root: i32) -> Result<i32, String> {
        let subject = self.subject(self.dependency(node)?);
        Ok(if self.is(subject, self.roles.shape().member) {
            root
        } else {
            subject
        })
    }
}

/// Err for a producer that is not one workspace of one member, whose
/// package it is, with one group named `group` and no replacements. The
/// producer lists its workspace in the slot named `workspaces`.
pub fn single_member_graph(
    spec: &Spec,
    records: &Records,
    roles: &Roles,
    producer: i32,
    group: &str,
) -> Result<SingleMember, String> {
    let reader = Reader { records, roles };
    let shape = roles.shape();
    let workspaces = spec
        .kind(records.kind_of(producer))
        .and_then(|kind| kind.role("workspaces"));
    let Some(workspaces) = workspaces else {
        return Err(format!(
            "Node {producer} lists no {}",
            reader.name(shape.scope)
        ));
    };
    let workspace = match reader.list(producer, workspaces) {
        &[workspace] if reader.is(workspace, shape.scope) => workspace,
        _ => {
            return Err(format!(
                "The producer is not one {}",
                reader.name(shape.scope)
            ));
        }
    };
    let root = match reader.list(workspace, roles.root) {
        &[root]
            if reader.is(root, shape.member) && reader.list(workspace, shape.members) == [root] =>
        {
            reader
                .list(root, roles.package)
                .first()
                .map(|&package| (root, package))
        }
        _ => None,
    };
    let Some((root, package)) = root else {
        return Err(format!(
            "The {} is not one {} with a {}",
            reader.name(shape.scope),
            reader.name(shape.member),
            reader.name(roles.package_kind)
        ));
    };
    let root_id = reader.id_of(package)?;
    let key = text_at(records, root, roles.key).unwrap_or("");
    if root_id != key {
        return Err(format!("The root member {key} is not package {root_id}"));
    }
    let first = match reader.list(root, shape.groups) {
        &[first]
            if reader.is(first, shape.group)
                && text_at(records, first, roles.name) == Some(group)
                && reader.list(first, shape.replacements).is_empty() =>
        {
            first
        }
        _ => {
            return Err(format!(
                "The root member has one group, {group}, with no replacements"
            ));
        }
    };
    let direct = reader.list(first, shape.direct);
    let group = sorted(direct);

    let mut graph = SingleMember {
        packages: vec![package],
        flags: vec![roles.bits_of(spec, records, first)],
        depends_on: vec![
            direct
                .iter()
                .map(|&node| reader.target_of(node, package))
                .collect::<Result<_, _>>()?,
        ],
    };
    let mut listed = FxHashSet::from_iter([package]);
    let mut seen = FxHashSet::default();
    let mut pending: Vec<i32> = direct.to_vec();
    pending.extend_from_slice(reader.list(workspace, shape.unreached));
    while let Some(node) = pending.pop() {
        if !seen.insert(node) {
            continue;
        }
        let dependency = reader.dependency(node)?;
        let subject = reader.subject(dependency);
        let depends_on = reader.list(dependency, shape.depends_on);
        if reader.is(subject, shape.member) {
            if subject != root {
                return Err("A module dependency names a member other than the root".into());
            }
            if roles.bits_of(spec, records, dependency) != graph.flags[0]
                || sorted(depends_on) != group
            {
                return Err(format!(
                    "A module dependency on {root_id} lists or flags other than its group"
                ));
            }
            continue;
        }
        let id = reader.id_of(subject)?;
        if !listed.insert(subject) {
            return Err(format!("Package {id} has two dependencies"));
        }
        graph.packages.push(subject);
        graph.flags.push(roles.bits_of(spec, records, dependency));
        graph.depends_on.push(
            depends_on
                .iter()
                .map(|&target| reader.target_of(target, package))
                .collect::<Result<_, _>>()?,
        );
        pending.extend_from_slice(depends_on);
    }
    Ok(graph)
}

fn sorted(nodes: &[i32]) -> Vec<i32> {
    let mut nodes = nodes.to_vec();
    nodes.sort_unstable();
    nodes
}
