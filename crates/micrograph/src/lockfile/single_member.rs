use std::hash::BuildHasher;

use foldhash::fast::RandomState;
use hashbrown::HashTable;
use rustc_hash::FxHashSet;

use crate::graph::records::Records;
use crate::lockfile::roles::{Roles, text_at};
use crate::spec::Spec;

/// A producer's workspace of one member, read as a package graph: each
/// reading of a package once, as its flags and the packages it lists. The
/// root's groups come first, in order, then the packages the workspace
/// reaches, in walk order.
#[derive(Default)]
pub struct SingleMember {
    /// Each reading's package, or -1 for a root member with no package.
    pub packages: Vec<i32>,
    /// Flag bits in the order `lockfileForm` lists them.
    pub flags: Vec<u32>,
    /// Ascending, without repeats.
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

    fn package_of(&self, member: i32) -> Option<i32> {
        self.list(member, self.roles.package).first().copied()
    }

    // The package a dependency names, a module's by its member's.
    fn target_of(&self, node: i32) -> Result<i32, String> {
        let subject = self.subject(self.dependency(node)?);
        if !self.is(subject, self.roles.shape().member) {
            return Ok(subject);
        }
        self.package_of(subject).ok_or_else(|| {
            format!(
                "A module dependency names a {} with no {}",
                self.name(self.roles.shape().member),
                self.name(self.roles.package_kind)
            )
        })
    }

    fn targets(&self, nodes: &[i32]) -> Result<Vec<i32>, String> {
        let mut targets = nodes
            .iter()
            .map(|&node| self.target_of(node))
            .collect::<Result<Vec<_>, _>>()?;
        targets.sort_unstable();
        targets.dedup();
        Ok(targets)
    }
}

/// Readings by package, each kept once.
#[derive(Default)]
struct Readings {
    graph: SingleMember,
    table: HashTable<usize>,
    // Seeded, so a document cannot choose colliding readings.
    seed: RandomState,
}

impl Readings {
    fn has(&self, package: i32, flags: u32, depends_on: &[i32]) -> bool {
        let hash = self.seed.hash_one((package, flags, depends_on));
        let graph = &self.graph;
        self.table
            .find(hash, |&at| {
                graph.packages[at] == package
                    && graph.flags[at] == flags
                    && graph.depends_on[at] == depends_on
            })
            .is_some()
    }

    fn add(&mut self, package: i32, flags: u32, depends_on: Vec<i32>) {
        if self.has(package, flags, &depends_on) {
            return;
        }
        let Readings { graph, table, seed } = self;
        let hash = seed.hash_one((package, flags, depends_on.as_slice()));
        table.insert_unique(hash, graph.packages.len(), |&at| {
            seed.hash_one((
                graph.packages[at],
                graph.flags[at],
                graph.depends_on[at].as_slice(),
            ))
        });
        graph.packages.push(package);
        graph.flags.push(flags);
        graph.depends_on.push(depends_on);
    }
}

fn group_name(group: &str, at: usize) -> String {
    match at {
        0 => group.to_string(),
        _ => format!("{group}.{}", at + 1),
    }
}

/// Err for a producer that is not one workspace of one member, its
/// package's where it has one, with groups named `group`, `group.2`, …
/// in order and no replacements. The producer lists its workspaces in the
/// slot named `workspaces`.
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
    let &[workspace] = reader.list(producer, workspaces) else {
        return Err(format!(
            "The producer does not list one {}",
            reader.name(shape.scope)
        ));
    };
    let mut readings = Readings::default();
    let mut seen = FxHashSet::default();
    let root = match reader.list(workspace, roles.root) {
        &[root]
            if reader.is(workspace, shape.scope)
                && reader.is(root, shape.member)
                && reader.list(workspace, shape.members) == [root] =>
        {
            root
        }
        _ => {
            return Err(format!(
                "The {} is not one {}",
                reader.name(shape.scope),
                reader.name(shape.member)
            ));
        }
    };
    let package = reader.package_of(root);
    if let Some(package) = package {
        let id = reader.id_of(package)?;
        let key = text_at(records, root, roles.key).unwrap_or("");
        if id != key {
            return Err(format!("The root member {key} is not package {id}"));
        }
    }
    let groups = reader.list(root, shape.groups);
    for (at, &first) in groups.iter().enumerate() {
        if !reader.is(first, shape.group)
            || text_at(records, first, roles.name) != Some(group_name(group, at).as_str())
            || !reader.list(first, shape.replacements).is_empty()
        {
            return Err(format!(
                "The root member's groups are not {group}, {group}.2, … in order, with no replacements"
            ));
        }
        let direct = reader.list(first, shape.direct);
        let (flags, targets) = (roles.bits_of(spec, records, first), reader.targets(direct)?);
        readings.add(package.unwrap_or(-1), flags, targets);
    }
    if groups.is_empty() {
        return Err(format!("The root member has no group {group}"));
    }

    let mut pending: Vec<i32> = groups
        .iter()
        .flat_map(|&first| reader.list(first, shape.direct))
        .copied()
        .collect();
    pending.extend_from_slice(reader.list(workspace, shape.unreached));
    while let Some(node) = pending.pop() {
        if !seen.insert(node) {
            continue;
        }
        let dependency = reader.dependency(node)?;
        let subject = reader.subject(dependency);
        let depends_on = reader.list(dependency, shape.depends_on);
        let reading = (
            roles.bits_of(spec, records, dependency),
            reader.targets(depends_on)?,
        );
        if reader.is(subject, shape.member) {
            if subject != root {
                return Err("A module dependency names a member other than the root".into());
            }
            if !readings.has(package.unwrap_or(-1), reading.0, &reading.1) {
                let id = package.map_or(Ok(""), |package| reader.id_of(package))?;
                return Err(format!(
                    "A module dependency on {id} lists or flags other than its groups"
                ));
            }
            pending.extend_from_slice(depends_on);
            continue;
        }
        let id = reader.id_of(subject)?;
        if Some(subject) == package {
            return Err(format!(
                "A dependency on {id}, the root, is not a module dependency"
            ));
        }
        readings.add(subject, reading.0, reading.1);
        pending.extend_from_slice(depends_on);
    }
    Ok(readings.graph)
}
