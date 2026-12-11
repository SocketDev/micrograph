use rustc_hash::FxHashMap as HashMap;

use serde::Deserialize;
use serde_json::Value;

use crate::graph::spec::{Kind, Spec, Subject, Walk};
use crate::query::counts::MAX_SAFE_INTEGER;
use crate::query::subjects::sorted_unique;
use crate::util::js::{compare_code_units, number, read_number, read_optional_number};
use crate::work::{Done, Fail, Rule, error, query_error};

#[derive(Deserialize, Clone, Debug)]
#[serde(tag = "arg", rename_all = "lowercase")]
pub enum Arg {
    Literal { value: String },
    Param { name: String },
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Entry {
    All,
    Matching,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum SetOperation {
    Union,
    Intersect,
    Except,
}

impl SetOperation {
    pub fn name(self) -> &'static str {
        match self {
            SetOperation::Union => "union",
            SetOperation::Intersect => "intersect",
            SetOperation::Except => "except",
        }
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Test {
    Eq,
    Exists,
}

/// `GraphQueryNode`, as the wrapper sends it.
#[derive(Deserialize, Debug)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum Node {
    Nodes {
        kind: String,
        field: Option<String>,
        #[serde(rename = "match")]
        match_: Option<Arg>,
        exact: Option<bool>,
    },
    Follow {
        input: Box<Node>,
        slot: String,
    },
    Listers {
        input: Box<Node>,
        slot: String,
        kind: String,
    },
    Subjects {
        kind: String,
        field: Option<String>,
        #[serde(rename = "match")]
        match_: Option<Arg>,
    },
    Under {
        input: Box<Node>,
        kind: String,
    },
    Up {
        input: Box<Node>,
        kind: String,
    },
    Ends {
        input: Box<Node>,
    },
    Where {
        input: Box<Node>,
        overlay: String,
        test: Test,
        #[serde(default, deserialize_with = "present")]
        equals: Option<Value>,
        negate: bool,
        via: Option<String>,
    },
    Set {
        operation: SetOperation,
        left: Box<Node>,
        right: Box<Node>,
    },
    Let {
        name: String,
        value: Box<Node>,
        body: Box<Node>,
    },
    Ref {
        name: String,
    },
    Occurrences {
        kind: String,
        input: Box<Node>,
    },
    Direct {
        input: Box<Node>,
    },
    Reaching {
        input: Box<Node>,
    },
    Steps {
        walk: String,
        input: Box<Node>,
        #[serde(default, deserialize_with = "read_optional_number")]
        depth: Option<f64>,
    },
    ReverseSteps {
        walk: String,
        input: Box<Node>,
        #[serde(default, deserialize_with = "read_optional_number")]
        depth: Option<f64>,
    },
    Rewrites {
        walk: String,
        input: Box<Node>,
    },
    Subgraph {
        walk: String,
        sources: Box<Node>,
        targets: Box<Node>,
    },
    Shortest {
        input: Box<Node>,
        #[serde(default, deserialize_with = "read_optional_number")]
        k: Option<f64>,
    },
    Count {
        input: Box<Node>,
    },
    AllPaths {
        input: Box<Node>,
    },
    All {
        input: Box<Node>,
    },
    FirstPaths {
        input: Box<Node>,
        #[serde(deserialize_with = "read_number")]
        limit: f64,
    },
    Paths {
        walk: String,
        cross: Option<Entry>,
        sources: Box<Node>,
        targets: Box<Node>,
    },
    Reaches {
        input: Box<Node>,
    },
    Graph {
        input: Box<Node>,
    },
    Sources {
        input: Box<Node>,
    },
    Into {
        walk: String,
        targets: Box<Node>,
        entry: Entry,
    },
    Chains {
        walk: String,
        targets: Box<Node>,
        #[serde(deserialize_with = "read_number")]
        k: f64,
        entry: Entry,
        total: bool,
        together: bool,
    },
}

// JSON null is a value to compare with, unlike an absent member.
fn present<'de, D: serde::Deserializer<'de>>(read: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(read).map(Some)
}

impl Node {
    pub fn name(&self) -> &'static str {
        match self {
            Node::Nodes { .. } => "nodes",
            Node::Follow { .. } => "follow",
            Node::Listers { .. } => "listers",
            Node::Subjects { .. } => "subjects",
            Node::Under { .. } => "under",
            Node::Up { .. } => "up",
            Node::Ends { .. } => "ends",
            Node::Where { .. } => "where",
            Node::Set { .. } => "set",
            Node::Let { .. } => "let",
            Node::Ref { .. } => "ref",
            Node::Occurrences { .. } => "occurrences",
            Node::Direct { .. } => "direct",
            Node::Reaching { .. } => "reaching",
            Node::Steps { .. } => "steps",
            Node::ReverseSteps { .. } => "reverseSteps",
            Node::Rewrites { .. } => "rewrites",
            Node::Subgraph { .. } => "subgraph",
            Node::Shortest { .. } => "shortest",
            Node::Count { .. } => "count",
            Node::AllPaths { .. } => "allPaths",
            Node::All { .. } => "all",
            Node::FirstPaths { .. } => "firstPaths",
            Node::Paths { .. } => "paths",
            Node::Reaches { .. } => "reaches",
            Node::Graph { .. } => "graph",
            Node::Sources { .. } => "sources",
            Node::Into { .. } => "into",
            Node::Chains { .. } => "chains",
        }
    }

    pub fn parse(json: &str) -> Done<Node> {
        serde_json::from_str(json)
            .map_err(|problem| Fail::Error(format!("The engine cannot read the query: {problem}")))
    }
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    #[serde(deserialize_with = "read_number")]
    pub max_depth: f64,
    #[serde(deserialize_with = "read_number")]
    pub max_nodes: f64,
    #[serde(deserialize_with = "read_number")]
    pub max_param_values: f64,
}

pub const LIMITS: Limits = Limits {
    max_depth: 64.0,
    max_nodes: 4096.0,
    max_param_values: 100_000.0,
};

fn is_safe_integer(value: f64) -> bool {
    value.fract() == 0.0 && value.abs() <= MAX_SAFE_INTEGER as f64
}

#[derive(Clone, PartialEq, Eq)]
enum Sort {
    Nodes(Vec<i32>),
    Subjects(String),
    Occurrences(String),
    Rewrites,
    Subgraphs,
    Paths,
    Counts,
    Intos,
    Chains,
    Relation { walk: String, sources: Vec<i32> },
    Count,
    Shortest,
    All,
    Reaches,
    Graph,
}

impl Sort {
    fn name(&self) -> String {
        match self {
            Sort::Nodes(_) => "nodes".into(),
            Sort::Subjects(kind) => format!("subjects:{kind}"),
            Sort::Occurrences(kind) => format!("occurrences:{kind}"),
            Sort::Rewrites => "rewrites".into(),
            Sort::Subgraphs => "subgraphs".into(),
            Sort::Paths => "paths".into(),
            Sort::Counts => "counts".into(),
            Sort::Intos => "intos".into(),
            Sort::Chains => "chains".into(),
            Sort::Relation { walk, .. } => format!("paths:{walk}"),
            Sort::Count => "count".into(),
            Sort::Shortest => "shortest".into(),
            Sort::All => "all".into(),
            Sort::Reaches => "reaches".into(),
            Sort::Graph => "graph".into(),
        }
    }
}

fn positive(value: f64, what: &str, op: &str) -> Done<()> {
    if !is_safe_integer(value) || value < 1.0 {
        return query_error(
            Rule::Limit,
            format!("{op} takes a positive whole {what}, not {}", number(value)),
        );
    }
    Ok(())
}

fn takes<T>(op: &str, wanted: &str, found: &Sort) -> Done<T> {
    query_error(
        Rule::Sort,
        format!("{op} takes {wanted}, not {}", found.name()),
    )
}

pub struct Plan {
    pub sort: String,
    pub params: Vec<String>,
}

struct Compiler<'a> {
    spec: &'a Spec,
    overlay_kind: &'a dyn Fn(&str) -> Option<String>,
    limits: Limits,
    params: Vec<String>,
    count: f64,
    scopes: Vec<HashMap<String, Sort>>,
}

pub fn compile(
    spec: &Spec,
    node: &Node,
    overlay_kind: &dyn Fn(&str) -> Option<String>,
    limits: Limits,
) -> Done<Plan> {
    let mut compiler = Compiler {
        spec,
        overlay_kind,
        limits,
        params: Vec::new(),
        count: 0.0,
        scopes: vec![HashMap::default()],
    };
    let sort = compiler.sort_of(node, 0.0)?;
    if let Sort::Relation { .. } = sort {
        return query_error(
            Rule::Sort,
            format!(
                "A query answers nodes, subjects or a selector, not {}",
                sort.name()
            ),
        );
    }
    let mut params = compiler.params;
    params.sort_by(|a, b| compare_code_units(a, b));
    params.dedup();
    Ok(Plan {
        sort: sort.name(),
        params,
    })
}

impl Compiler<'_> {
    fn subject(&self, kind: &str) -> Done<&Subject> {
        match self.spec.subject(kind) {
            Some(subject) => Ok(subject),
            None => query_error(Rule::Spec, format!("The spec has no subject kind {kind}")),
        }
    }

    fn node_kind(&self, kind: &str) -> Done<(i32, &Kind)> {
        match self.spec.kind_named(kind) {
            Some(at) => Ok((at as i32, &self.spec.kinds[at])),
            None => query_error(Rule::Spec, format!("The spec has no kind {kind}")),
        }
    }

    fn walk_of(&self, name: &str) -> Done<&Walk> {
        match self.spec.walk(name) {
            Some(walk) => Ok(walk),
            None => query_error(Rule::Spec, format!("The spec has no walk {name}")),
        }
    }

    fn nodes(&mut self, input: &Node, depth: f64, op: &str) -> Done<Vec<i32>> {
        match self.sort_of(input, depth)? {
            Sort::Nodes(kinds) => Ok(kinds),
            found => takes(op, "nodes", &found),
        }
    }

    fn subjects(&mut self, input: &Node, depth: f64, op: &str) -> Done<String> {
        match self.sort_of(input, depth)? {
            Sort::Subjects(kind) => Ok(kind),
            found => takes(op, "subjects", &found),
        }
    }

    fn occurrences(&mut self, input: &Node, depth: f64, op: &str) -> Done<String> {
        match self.sort_of(input, depth)? {
            Sort::Occurrences(kind) => Ok(kind),
            found => takes(op, "occurrences", &found),
        }
    }

    fn subgraphs(&mut self, input: &Node, depth: f64, op: &str) -> Done<()> {
        match self.sort_of(input, depth)? {
            Sort::Subgraphs => Ok(()),
            found => takes(op, "subgraphs", &found),
        }
    }

    fn relation(&mut self, input: &Node, depth: f64, op: &str) -> Done<Vec<i32>> {
        match self.sort_of(input, depth)? {
            Sort::Relation { sources, .. } => Ok(sources),
            found => takes(op, "paths", &found),
        }
    }

    fn kind_names(&self, kinds: &[i32]) -> String {
        kinds
            .iter()
            .filter_map(|&kind| self.spec.kind(kind))
            .map(|kind| kind.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn arg(&mut self, value: &Option<Arg>) {
        if let Some(Arg::Param { name }) = value {
            self.params.push(name.clone());
        }
    }

    fn sort_of(&mut self, at: &Node, depth: f64) -> Done<Sort> {
        if depth > self.limits.max_depth {
            return query_error(
                Rule::Limit,
                format!(
                    "The query nests deeper than {}",
                    number(self.limits.max_depth)
                ),
            );
        }
        self.count += 1.0;
        if self.count > self.limits.max_nodes {
            return query_error(
                Rule::Limit,
                format!(
                    "The query has more than {} nodes",
                    number(self.limits.max_nodes)
                ),
            );
        }
        let deeper = depth + 1.0;
        let op = at.name();
        Ok(match at {
            Node::Nodes {
                kind,
                field,
                match_,
                ..
            } => {
                let (at, spec_kind) = self.node_kind(kind)?;
                match (field, match_) {
                    (None, None) => {}
                    (Some(field), Some(_)) => {
                        if spec_kind.field(field).is_none() {
                            return query_error(
                                Rule::Spec,
                                format!("Kind {kind} has no field {field}"),
                            );
                        }
                    }
                    _ => {
                        return query_error(
                            Rule::Sort,
                            "nodes takes field and match together".into(),
                        );
                    }
                }
                self.arg(match_);
                Sort::Nodes(vec![at])
            }
            Node::Follow { input, slot } => {
                let kinds = self.nodes(input, deeper, op)?;
                let having: Vec<(&Kind, usize)> = kinds
                    .iter()
                    .filter_map(|&kind| {
                        let kind = self.spec.kind(kind)?;
                        Some((kind, kind.role(slot)?))
                    })
                    .collect();
                if having.is_empty() {
                    let names: Vec<&str> = kinds
                        .iter()
                        .filter_map(|&kind| self.spec.kind(kind))
                        .map(|kind| kind.name.as_str())
                        .collect();
                    return query_error(
                        Rule::Spec,
                        format!("No kind of {{{}}} has slot {slot}", names.join(", ")),
                    );
                }
                Sort::Nodes(sorted_unique(
                    having.iter().flat_map(|&(kind, role)| kind.targets(role)),
                ))
            }
            Node::Listers { input, slot, kind } => {
                let (at, spec_kind) = self.node_kind(kind)?;
                if spec_kind.role(slot).is_none() {
                    return query_error(Rule::Spec, format!("Kind {kind} has no slot {slot}"));
                }
                self.nodes(input, deeper, op)?;
                Sort::Nodes(vec![at])
            }
            Node::Subjects { kind, match_, .. } => {
                self.arg(match_);
                self.subject(kind)?;
                Sort::Subjects(kind.clone())
            }
            Node::Under { input, kind } | Node::Up { input, kind } => {
                self.subjects(input, deeper, op)?;
                self.subject(kind)?;
                Sort::Subjects(kind.clone())
            }
            Node::Ends { input } => {
                let kind = self.subjects(input, deeper, op)?;
                let Some(last) = self.subject(&kind)?.levels.last() else {
                    return error(format!("Subject kind {kind} has no levels"));
                };
                Sort::Nodes(vec![last.kind()])
            }
            Node::Where {
                input,
                overlay,
                test,
                equals,
                via,
                ..
            } => {
                if *test == Test::Eq && equals.is_none() {
                    return query_error(Rule::Value, "eq takes a JSON value".into());
                }
                let input = self.subjects(input, deeper, op)?;
                let Some(kind) = (self.overlay_kind)(overlay) else {
                    return query_error(
                        Rule::Overlay,
                        format!("No overlay {overlay} names subjects"),
                    );
                };
                let tested = match via {
                    None => &input,
                    Some(via) => {
                        self.subject(via)?;
                        via
                    }
                };
                if &kind != tested {
                    return query_error(
                        Rule::Overlay,
                        format!("Overlay {overlay} names {kind} subjects, not {tested}"),
                    );
                }
                Sort::Subjects(input)
            }
            Node::Set {
                operation,
                left,
                right,
            } => {
                let left = self.sort_of(left, deeper)?;
                let right = self.sort_of(right, deeper)?;
                match (left, right) {
                    (Sort::Nodes(left), Sort::Nodes(right)) => Sort::Nodes(match operation {
                        SetOperation::Union => sorted_unique(left.into_iter().chain(right)),
                        SetOperation::Intersect => left
                            .into_iter()
                            .filter(|kind| right.contains(kind))
                            .collect(),
                        SetOperation::Except => left,
                    }),
                    (Sort::Subjects(left), Sort::Subjects(right)) if left == right => {
                        Sort::Subjects(left)
                    }
                    (left, right) => {
                        return query_error(
                            Rule::Sort,
                            format!(
                                "{} of {} and {}",
                                operation.name(),
                                left.name(),
                                right.name()
                            ),
                        );
                    }
                }
            }
            Node::Let { name, value, body } => {
                let value = self.sort_of(value, deeper)?;
                let mut scope = self.scopes.last().cloned().unwrap_or_default();
                scope.insert(name.clone(), value);
                self.scopes.push(scope);
                let body = self.sort_of(body, deeper);
                self.scopes.pop();
                body?
            }
            Node::Ref { name } => match self.scopes.last().and_then(|scope| scope.get(name)) {
                Some(bound) => bound.clone(),
                None => return query_error(Rule::Ref, format!("{name} is not bound")),
            },
            Node::Occurrences { kind, input } => {
                self.subject(kind)?;
                self.nodes(input, deeper, op)?;
                Sort::Occurrences(kind.clone())
            }
            Node::Direct { input } => Sort::Occurrences(self.occurrences(input, deeper, op)?),
            Node::Reaching { input } => Sort::Subjects(self.occurrences(input, deeper, op)?),
            Node::Steps { walk, input, depth } | Node::ReverseSteps { walk, input, depth } => {
                let node = self.walk_of(walk)?.node;
                if let Some(depth) = depth {
                    positive(*depth, "depth", op)?;
                }
                self.nodes(input, deeper, op)?;
                Sort::Nodes(vec![node])
            }
            Node::Rewrites { walk, input } => {
                self.walk_of(walk)?;
                self.nodes(input, deeper, op)?;
                Sort::Rewrites
            }
            Node::Subgraph {
                walk,
                sources,
                targets,
            } => {
                self.walk_of(walk)?;
                self.subjects(sources, deeper, op)?;
                self.nodes(targets, deeper, op)?;
                Sort::Subgraphs
            }
            Node::FirstPaths { input, limit } => {
                positive(*limit, "limit", op)?;
                self.subgraphs(input, deeper, op)?;
                Sort::Paths
            }
            Node::Paths {
                walk,
                cross,
                sources,
                targets,
            } => {
                let spec_walk = self.walk_of(walk)?;
                let (from, node) = (spec_walk.from, spec_walk.node);
                let into = match (cross, spec_walk.cross) {
                    (Some(_), None) => {
                        return query_error(
                            Rule::Spec,
                            format!("Walk {walk} crosses into nothing"),
                        );
                    }
                    (Some(_), Some(crossing)) => Some(crossing.into),
                    (None, _) => None,
                };
                let allowed: Vec<i32> = std::iter::once(from).chain(into).collect();
                let source_kinds = self.nodes(sources, deeper, op)?;
                if let Some(&other) = source_kinds.iter().find(|kind| !allowed.contains(kind)) {
                    return query_error(
                        Rule::Sort,
                        format!(
                            "paths over {walk} takes sources of {{{}}}, not {}",
                            self.kind_names(&allowed),
                            self.kind_names(&[other])
                        ),
                    );
                }
                let target_kinds = self.nodes(targets, deeper, op)?;
                if let Some(&other) = target_kinds.iter().find(|&&kind| kind != node) {
                    return query_error(
                        Rule::Sort,
                        format!(
                            "paths over {walk} takes targets of {}, not {}",
                            self.kind_names(&[node]),
                            self.kind_names(&[other])
                        ),
                    );
                }
                Sort::Relation {
                    walk: walk.clone(),
                    sources: source_kinds,
                }
            }
            Node::Reaches { input } => {
                self.relation(input, deeper, op)?;
                Sort::Reaches
            }
            Node::Graph { input } => {
                self.relation(input, deeper, op)?;
                Sort::Graph
            }
            Node::Sources { input } => Sort::Nodes(self.relation(input, deeper, op)?),
            Node::Shortest { input, k } => match self.sort_of(input, deeper)? {
                Sort::Subgraphs if k.is_some() => {
                    return query_error(Rule::Limit, format!("{op} over subgraphs takes no k"));
                }
                Sort::Subgraphs => Sort::Paths,
                Sort::Relation { .. } => {
                    let Some(k) = k else {
                        return query_error(Rule::Limit, format!("{op} over paths takes a k"));
                    };
                    positive(*k, "k", op)?;
                    Sort::Shortest
                }
                found => return takes(op, "paths", &found),
            },
            Node::AllPaths { input } => {
                self.subgraphs(input, deeper, op)?;
                Sort::Paths
            }
            Node::All { input } => {
                self.relation(input, deeper, op)?;
                Sort::All
            }
            Node::Count { input } => match self.sort_of(input, deeper)? {
                Sort::Subgraphs => Sort::Counts,
                Sort::Relation { .. } => Sort::Count,
                found => return takes(op, "paths", &found),
            },
            Node::Into { walk, targets, .. } => {
                self.walk_of(walk)?;
                self.nodes(targets, deeper, op)?;
                Sort::Intos
            }
            Node::Chains {
                walk, targets, k, ..
            } => {
                if self.walk_of(walk)?.cross.is_none() {
                    return query_error(Rule::Spec, format!("Walk {walk} crosses into nothing"));
                }
                positive(*k, "k", op)?;
                self.nodes(targets, deeper, op)?;
                Sort::Chains
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Node;

    #[test]
    fn refuses_an_operand_its_op_does_not_take() {
        let stop = r#"{"op":"nodes","kind":"stop"}"#;
        assert!(Node::parse(&format!(r#"{{"op":"follow","input":{stop},"slot":"at"}}"#)).is_ok());
        let kinded = format!(r#"{{"op":"follow","input":{stop},"slot":"at","kind":"place"}}"#);
        assert!(Node::parse(&kinded).is_err());
    }
}
