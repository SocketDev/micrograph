use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::predicates as built_in;
use crate::facts::{Document, Sort, Value, WordId, WorkspaceId};
use crate::overlay::json::write_string;
use crate::util::js::compare_code_units;
use crate::work::{Done, Fail, Work, error};
use crate::workspace::{Completeness, Projection, RecordOf, project_each};

// "SHOULD not start with the BOM-Link intro 'urn:cdx:'" (bom-1.6 refType).
const BOM_LINK: &str = "urn:cdx:";

const NAMESPACE: &str = "cyclonedx.";

// A flat BOM's nesting and entries come from the projection.
const UNWRITTEN: [&str; 2] = ["parent", "dependencies"];

/// A component of a BOM: a record of its workspace's projection (§7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Component<'d> {
    pub bom_ref: &'d str,
    pub of: RecordOf,
    /// Its `dependencies` entry's `dependsOn`, sorted; none for no entry.
    pub depends_on: Option<Vec<&'d str>>,
    /// Its `evidence.occurrences` locations, sorted.
    pub files: Vec<&'d str>,
    /// The graph's first claim of each `cyclonedx.<member>` of its package,
    /// in canonical JSON, by member.
    pub stated: Vec<(&'d str, String)>,
}

/// A `metadata.tools` component: a `tool` word or a `generatedBy` value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tool<'d> {
    pub name: &'d str,
    pub version: Option<&'d str>,
}

/// The CycloneDX BOM of a workspace (§8 Export), but what the host states
/// of its components.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bom<'d> {
    pub graph: u32,
    pub workspace: WorkspaceId,
    /// `metadata.component`'s bom-ref.
    pub root: Option<&'d str>,
    /// By bom-ref, the root's included.
    pub components: Vec<Component<'d>>,
    /// The refs each aggregate states, in `complete`, `unknown`,
    /// `incomplete` order, those with none left out.
    pub compositions: Vec<(Completeness, Vec<&'d str>)>,
    pub tools: Vec<Tool<'d>>,
}

/// The BOM of each workspace of `graph`.
pub fn export<'d>(doc: &'d Document, graph: u32, work: &mut Work) -> Done<Vec<Bom<'d>>> {
    if graph as usize >= doc.graphs().len() {
        return error(format!("The document has no graph {graph}"));
    }
    let stated = doc.graph(graph as usize);
    if let Some(bom) = doc.predicate("cyclonedx.bom")
        && stated.relation(bom).is_some()
    {
        return refuse(
            "readBom",
            format!("Graph {graph} states a CycloneDX BOM, which only its writer writes back"),
        );
    }
    let tools = tools_of(doc, graph)?;
    let claims = claims_of(doc, graph, work)?;
    project_each(doc, graph, work, |projection, work| {
        bom_of(doc, projection, &tools, &claims, work)
    })
}

/// Each package's claims of `cyclonedx.<member>` in `graph`, the first of
/// each member in canonical JSON order, by member; `purlIsRef` claims
/// `purl` is the package's word.
fn claims_of<'d>(
    doc: &'d Document,
    graph: u32,
    work: &mut Work,
) -> Done<FxHashMap<WordId, Vec<(&'d str, String)>>> {
    let words = doc.words();
    let mut claims: FxHashMap<WordId, FxHashMap<&'d str, String>> = FxHashMap::default();
    for (predicate, relation) in doc.graph(graph as usize).relations() {
        let declared = &doc.predicates()[predicate as usize];
        let Some(member) = declared.name.strip_prefix(NAMESPACE) else {
            continue;
        };
        if !declared.built_in
            || UNWRITTEN.contains(&member)
            || !matches!(&declared.columns[..], [Sort::Word, Sort::Value(_)])
        {
            continue;
        }
        work.steps(relation.len())?;
        let (member, by_word) = match member {
            "purlIsRef" => ("purl", true),
            _ => (member, false),
        };
        doc.each_fact(relation, |tuple| {
            let mut claim = String::new();
            if by_word {
                write_string(words.get(tuple[0]), &mut claim);
            } else {
                doc.values().write_canonical(tuple[1], &mut claim);
            }
            let first = claims
                .entry(tuple[0])
                .or_default()
                .entry(member)
                .or_default();
            if first.is_empty() || compare_code_units(&claim, first).is_lt() {
                *first = claim;
            }
        });
    }
    Ok(claims
        .into_iter()
        .map(|(word, members)| {
            let mut members: Vec<(&'d str, String)> = members.into_iter().collect();
            members.sort_unstable_by(|a, b| compare_code_units(a.0, b.0));
            (word, members)
        })
        .collect())
}

fn refuse<T>(rule: &str, message: String) -> Done<T> {
    Err(Fail::Record {
        rule: rule.to_string(),
        message,
    })
}

fn tools_of(doc: &Document, graph: u32) -> Done<Vec<Tool<'_>>> {
    let stated = doc.graph(graph as usize);
    let mut tools: Vec<Tool<'_>> = Vec::new();
    if let Some(relation) = stated.relation(built_in::TOOL) {
        doc.each_fact(relation, |tuple| {
            tools.push(Tool {
                name: doc.words().get(tuple[0]),
                version: None,
            })
        });
    }
    let mut values = Vec::new();
    if let Some(relation) = stated.relation(built_in::GENERATED_BY) {
        doc.each_fact(relation, |tuple| values.push(tuple[0]));
    }
    let generated = values
        .into_iter()
        .map(|value| {
            let Value::Object(object) = doc.values().get(value) else {
                return error("A generatedBy value is not an object");
            };
            let text = |member: &str| match object.get(member) {
                Some(Value::Text(text)) => Some(text),
                _ => None,
            };
            let Some(name) = text("name") else {
                return error("A generatedBy value has no name");
            };
            Ok(Tool {
                name,
                version: text("version"),
            })
        })
        .collect::<Done<Vec<Tool<'_>>>>()?;
    tools.extend(generated);
    tools.sort_unstable_by(|a, b| {
        compare_code_units(a.name, b.name).then_with(|| match (a.version, b.version) {
            (Some(x), Some(y)) => compare_code_units(x, y),
            (x, y) => x.is_some().cmp(&y.is_some()),
        })
    });
    // A tool and a program of one name and no version are one component.
    tools.dedup();
    Ok(tools)
}

fn bom_of<'d>(
    doc: &'d Document,
    projection: Projection<'d>,
    tools: &[Tool<'d>],
    claims: &FxHashMap<WordId, Vec<(&'d str, String)>>,
    work: &mut Work,
) -> Done<Bom<'d>> {
    let words = doc.words();
    let text = |of: RecordOf| match of {
        RecordOf::Package(word) | RecordOf::Member(word) => words.get(word),
    };
    let records = projection.records;
    let edges: usize = records
        .iter()
        .map(|record| record.depends_on.as_ref().map_or(0, Vec::len))
        .sum();
    work.steps(records.len() * (projection.roots.len() + 1) + edges + 1)?;
    // The member a BOM without `metadata.component` is read as.
    let stand_in = projection.roots.iter().copied().find(|&root| {
        matches!(root, RecordOf::Member(key) if words.get(key).is_empty())
            && records.iter().any(|record| {
                record.of == root
                    && record.completeness == Completeness::Unknown
                    && record.depends_on.as_ref().is_none_or(Vec::is_empty)
            })
            && !records.iter().any(|record| {
                record
                    .depends_on
                    .as_ref()
                    .is_some_and(|below| below.contains(&root))
            })
    });
    let roots: Vec<RecordOf> = projection
        .roots
        .iter()
        .copied()
        .filter(|&root| Some(root) != stand_in)
        .collect();
    let mut packages: FxHashSet<u32> = FxHashSet::default();
    let mut components: Vec<Component<'d>> = Vec::with_capacity(records.len());
    let mut stated: [Vec<&'d str>; 3] = Default::default();
    for record in records {
        if Some(record.of) == stand_in {
            continue;
        }
        let bom_ref = text(record.of);
        if bom_ref.is_empty() || bom_ref.starts_with(BOM_LINK) {
            return refuse("invalidRef", format!("{bom_ref:?} cannot be a bom-ref"));
        }
        match record.of {
            RecordOf::Package(word) => {
                packages.insert(word);
            }
            RecordOf::Member(key) if packages.contains(&key) => {
                return refuse(
                    "duplicateBomRef",
                    format!("Two components would have bom-ref {bom_ref}"),
                );
            }
            RecordOf::Member(_) => {}
        }
        stated[aggregate_at(record.completeness)].push(bom_ref);
        components.push(Component {
            bom_ref,
            of: record.of,
            depends_on: record.depends_on.map(|below| {
                let mut refs: Vec<&'d str> = below.into_iter().map(text).collect();
                refs.sort_unstable_by(|a, b| compare_code_units(a, b));
                refs
            }),
            files: record.files,
            stated: match record.of {
                RecordOf::Package(word) => claims.get(&word).cloned().unwrap_or_default(),
                RecordOf::Member(_) => Vec::new(),
            },
        });
    }
    components.sort_unstable_by(|a, b| compare_code_units(a.bom_ref, b.bom_ref));
    let aggregates = [
        Completeness::Complete,
        Completeness::Unknown,
        Completeness::Incomplete,
    ];
    Ok(Bom {
        graph: projection.graph,
        workspace: projection.workspace,
        root: match roots[..] {
            [root] => Some(text(root)),
            _ => None,
        },
        components,
        compositions: aggregates
            .into_iter()
            .zip(stated)
            .filter(|(_, refs)| !refs.is_empty())
            .map(|(aggregate, mut refs)| {
                refs.sort_unstable_by(|a, b| compare_code_units(a, b));
                (aggregate, refs)
            })
            .collect(),
        tools: tools.to_vec(),
    })
}

fn aggregate_at(completeness: Completeness) -> usize {
    match completeness {
        Completeness::Complete => 0,
        Completeness::Unknown => 1,
        Completeness::Incomplete => 2,
    }
}
