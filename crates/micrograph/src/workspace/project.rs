use std::collections::BTreeMap;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::{Document, NodeId, Relation, Value, WordId, WorkspaceId};
use crate::util::js::compare_code_units;
use crate::work::{Done, Work, error};
use crate::workspace::read::{
    Contexts, Defined, Expand, Fact, GraphFacts, INCOMPLETE, UNRESOLVED, WorkspaceFacts, expanding,
};
use crate::workspace::trees::listed;

/// A record of §7's flat SBOM: a package, or a member that is no package.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RecordOf {
    Package(WordId),
    Member(WordId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completeness {
    Complete,
    Unknown,
    Incomplete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record<'d> {
    pub of: RecordOf,
    /// Sorted; none where no reading of it is resolved or lists any.
    pub depends_on: Option<Vec<RecordOf>>,
    pub completeness: Completeness,
    /// The `file` of its members' `definedAt` and its dependencies'
    /// `writtenAt`, sorted.
    pub files: Vec<&'d str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Projection<'d> {
    pub graph: u32,
    pub workspace: WorkspaceId,
    /// By `of`.
    pub records: Vec<Record<'d>>,
    /// The records of its `root` members, sorted.
    pub roots: Vec<RecordOf>,
}

/// §7's projection of each workspace of `graph`.
pub fn project<'d>(doc: &'d Document, graph: u32, work: &mut Work) -> Done<Vec<Projection<'d>>> {
    let mut expand = |relation: Relation<'_>, fact: &mut Fact<'_>| doc.each_fact(relation, fact);
    project_in(&Defined::of(doc, false, work)?, &mut expand, graph, work)
}

/// Projects many graphs of one document, indexing it once.
pub struct Projector<'d> {
    defined: Defined<'d>,
    expand: Box<Expand<'d>>,
}

impl<'d> Projector<'d> {
    pub fn new(doc: &'d Document, work: &mut Work) -> Done<Projector<'d>> {
        Ok(Projector {
            defined: Defined::of(doc, true, work)?,
            expand: Box::new(expanding(doc)),
        })
    }

    pub fn project(&mut self, graph: u32, work: &mut Work) -> Done<Vec<Projection<'d>>> {
        project_in(&self.defined, &mut self.expand, graph, work)
    }
}

fn project_in<'d>(
    defined: &Defined<'d>,
    expand: &mut Expand<'_>,
    graph: u32,
    work: &mut Work,
) -> Done<Vec<Projection<'d>>> {
    let facts = graph_facts(defined.doc, expand, graph)?;
    (0..facts.workspaces)
        .map(|workspace| project_workspace_in(defined, &facts, graph, workspace, work))
        .collect()
}

/// §7's projection of each workspace of `graph`, given to `each` in turn.
pub fn project_each<'d, T>(
    doc: &'d Document,
    graph: u32,
    work: &mut Work,
    mut each: impl FnMut(Projection<'d>, &mut Work) -> Done<T>,
) -> Done<Vec<T>> {
    let defined = Defined::of(doc, false, work)?;
    let mut expand = |relation: Relation<'_>, fact: &mut Fact<'_>| doc.each_fact(relation, fact);
    let facts = graph_facts(doc, &mut expand, graph)?;
    (0..facts.workspaces)
        .map(|workspace| {
            let projection = project_workspace_in(&defined, &facts, graph, workspace, work)?;
            each(projection, work)
        })
        .collect()
}

pub fn project_workspace<'d>(
    doc: &'d Document,
    graph: u32,
    workspace: WorkspaceId,
    work: &mut Work,
) -> Done<Projection<'d>> {
    let defined = Defined::of(doc, false, work)?;
    let mut expand = |relation: Relation<'_>, fact: &mut Fact<'_>| doc.each_fact(relation, fact);
    let facts = graph_facts(doc, &mut expand, graph)?;
    if workspace >= facts.workspaces {
        return error(format!("Graph {graph} has no workspace {workspace}"));
    }
    project_workspace_in(&defined, &facts, graph, workspace, work)
}

fn graph_facts(doc: &Document, expand: &mut Expand<'_>, graph: u32) -> Done<GraphFacts> {
    if graph as usize >= doc.graphs().len() {
        return error(format!("The document has no graph {graph}"));
    }
    Ok(GraphFacts::of(expand, doc.graph(graph as usize)))
}

#[derive(Default)]
struct Building<'d> {
    depends_on: Option<FxHashSet<RecordOf>>,
    unresolved: bool,
    // The most records one incomplete reading lists; none for no such reading.
    incomplete: Option<usize>,
    files: FxHashSet<&'d str>,
}

impl Building<'_> {
    // More than an incomplete reading lists exist, but another may list them,
    // so the union surely has more only when that reading lists all of it.
    fn completeness(&self) -> Completeness {
        if !self.unresolved {
            return Completeness::Complete;
        }
        let listed = self.depends_on.as_ref().map_or(0, FxHashSet::len);
        if self.incomplete == Some(listed) {
            Completeness::Incomplete
        } else {
            Completeness::Unknown
        }
    }
}

struct Projecting<'a, 'd> {
    defined: &'a Defined<'d>,
    facts: WorkspaceFacts<'a>,
    member_records: FxHashMap<WordId, Vec<RecordOf>>,
    records: BTreeMap<RecordOf, Building<'d>>,
}

impl<'d> Projecting<'_, 'd> {
    fn member_records(&mut self, key: WordId) -> &[RecordOf] {
        let facts = &self.facts;
        self.member_records.entry(key).or_insert_with(|| {
            let packages = facts.packages(key);
            if packages.is_empty() {
                vec![RecordOf::Member(key)]
            } else {
                packages
                    .iter()
                    .map(|&word| RecordOf::Package(word))
                    .collect()
            }
        })
    }

    // A module dependency on a key no fact of the workspace names is that
    // key's member record still: no reading is refused.
    fn records_of(&mut self, dependency: NodeId) -> Vec<RecordOf> {
        let defined = self.defined;
        let mut found: Vec<RecordOf> = defined
            .packages(dependency)
            .iter()
            .map(RecordOf::Package)
            .collect();
        for key in defined.modules(dependency) {
            found.extend_from_slice(self.member_records(key));
        }
        found
    }

    fn building(&mut self, record: RecordOf) -> &mut Building<'d> {
        self.records.entry(record).or_default()
    }

    fn depend_on(&mut self, from: &[RecordOf], targets: &[NodeId], flags: u32) {
        let mut to: Vec<RecordOf> = Vec::new();
        for &target in targets {
            let records = self.records_of(target);
            for &record in &records {
                self.building(record);
            }
            to.extend(records);
        }
        to.sort_unstable();
        to.dedup();
        // An incomplete list is one that may not be all.
        let unresolved = flags & (UNRESOLVED | INCOMPLETE) != 0;
        for &record in from {
            let into = self.building(record);
            if !unresolved || !targets.is_empty() {
                into.depends_on
                    .get_or_insert_default()
                    .extend(to.iter().copied());
            }
            if unresolved {
                into.unresolved = true;
            }
            if flags & INCOMPLETE != 0 {
                into.incomplete = Some(into.incomplete.map_or(to.len(), |most| most.max(to.len())));
            }
        }
    }
}

fn file_of(doc: &Document, value: u32) -> Option<&str> {
    match doc.values().get(value) {
        Value::Object(location) => match location.get("file") {
            Some(Value::Text(file)) => Some(file),
            _ => None,
        },
        _ => None,
    }
}

fn project_workspace_in<'d>(
    defined: &Defined<'d>,
    graph_facts: &GraphFacts,
    graph: u32,
    workspace: WorkspaceId,
    work: &mut Work,
) -> Done<Projection<'d>> {
    let doc = defined.doc;
    let facts = graph_facts.workspace(workspace);
    let keys = facts.keys(false);
    let mut at = Projecting {
        defined,
        facts,
        member_records: FxHashMap::default(),
        records: BTreeMap::new(),
    };
    let mut roots: Vec<RecordOf> = Vec::new();
    for &key in at.facts.roots() {
        roots.extend_from_slice(at.member_records(key));
    }
    roots.sort_unstable();
    roots.dedup();
    let mut contexts = Contexts::new();
    // Each reading once: a dependency under one set of replacements.
    let mut read: FxHashSet<(usize, NodeId)> = FxHashSet::default();
    let mut pending: Vec<(usize, NodeId)> = Vec::new();
    for &key in &keys {
        let records = at.member_records(key).to_vec();
        at.depend_on(&records, &[], 0);
        for &group in at.facts.groups(key) {
            let direct = defined.direct(group).to_vec();
            work.steps(direct.len() + 1)?;
            at.depend_on(&records, &direct, defined.flags(group));
            let context = contexts.of(defined, group);
            for dependency in direct {
                if read.insert((context, dependency)) {
                    pending.push((context, dependency));
                }
            }
            walk(&mut at, &contexts, &mut read, &mut pending, work)?;
        }
    }
    let unreached = at.facts.unreached();
    for &dependency in unreached {
        if read.insert((0, dependency)) {
            pending.push((0, dependency));
        }
    }
    walk(&mut at, &contexts, &mut read, &mut pending, work)?;

    let mut unread: Option<FxHashSet<NodeId>> = None;
    for &key in &keys {
        let files: Vec<&'d str> = at
            .facts
            .defined_at(key)
            .iter()
            .filter_map(|&value| file_of(doc, value))
            .collect();
        let records = at.member_records(key).to_vec();
        for record in records {
            at.building(record).files.extend(files.iter().copied());
        }
        let (dependencies, locations) = at.facts.written_at(key);
        if dependencies.is_empty() {
            continue;
        }
        if unread.is_none() {
            unread = Some(listed(defined, &mut contexts, &[], unreached, work)?);
        }
        let unread = unread.as_ref().expect("walked");
        let groups = at.facts.groups(key);
        let listed = listed(defined, &mut contexts, groups, &[], work)?;
        for (&dependency, &location) in dependencies.iter().zip(locations) {
            if !listed.contains(&dependency) && !unread.contains(&dependency) {
                continue;
            }
            let Some(file) = file_of(doc, location) else {
                continue;
            };
            for record in at.records_of(dependency) {
                at.building(record).files.insert(file);
            }
        }
    }
    Ok(Projection {
        graph,
        workspace,
        roots,
        records: at
            .records
            .into_iter()
            .map(|(of, building)| {
                let completeness = building.completeness();
                let mut files: Vec<&'d str> = building.files.into_iter().collect();
                files.sort_unstable_by(|a, b| compare_code_units(a, b));
                Record {
                    of,
                    depends_on: building.depends_on.map(|set| {
                        let mut sorted: Vec<RecordOf> = set.into_iter().collect();
                        sorted.sort_unstable();
                        sorted
                    }),
                    completeness,
                    files,
                }
            })
            .collect(),
    })
}

// Each reading's children, after its replacements, go to its records.
fn walk(
    at: &mut Projecting<'_, '_>,
    contexts: &Contexts,
    read: &mut FxHashSet<(usize, NodeId)>,
    pending: &mut Vec<(usize, NodeId)>,
    work: &mut Work,
) -> Done<()> {
    let defined = at.defined;
    while let Some((context, dependency)) = pending.pop() {
        let stated = defined.children(dependency);
        work.steps(stated.len() + 1)?;
        let mut children = Vec::with_capacity(stated.len());
        for child in stated {
            children.extend(contexts.read(context, child));
        }
        let records = at.records_of(dependency);
        at.depend_on(&records, &children, defined.flags(dependency));
        for child in children {
            if read.insert((context, child)) {
                pending.push((context, child));
            }
        }
    }
    Ok(())
}
