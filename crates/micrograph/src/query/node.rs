use rustc_hash::FxHashMap as HashMap;

use serde::Deserialize;
use serde_json::Value;

use crate::graph::spec::Spec;
use crate::query::counts::MAX_SAFE_INTEGER;
use crate::util::js::{compare_code_units, number, read_number, read_optional_number};
use crate::work::{Done, Fail, Rule, query_error};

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
#[serde(tag = "op", rename_all = "camelCase")]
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
        kind: String,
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
    },
    Count {
        input: Box<Node>,
    },
    AllPaths {
        input: Box<Node>,
    },
    Paths {
        input: Box<Node>,
        #[serde(deserialize_with = "read_number")]
        limit: f64,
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
            Node::Paths { .. } => "paths",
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
    scopes: Vec<HashMap<String, String>>,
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
    let mut params = compiler.params;
    params.sort_by(|a, b| compare_code_units(a, b));
    params.dedup();
    Ok(Plan { sort, params })
}

impl Compiler<'_> {
    fn subject_kind(&self, kind: &str) -> Done<String> {
        if self.spec.subject(kind).is_none() {
            return query_error(Rule::Spec, format!("The spec has no subject kind {kind}"));
        }
        Ok(kind.to_string())
    }

    fn node_kind(&self, kind: &str) -> Done<()> {
        if self.spec.kind_named(kind).is_none() {
            return query_error(Rule::Spec, format!("The spec has no kind {kind}"));
        }
        Ok(())
    }

    fn walk_of(&self, name: &str) -> Done<()> {
        if self.spec.walk(name).is_none() {
            return query_error(Rule::Spec, format!("The spec has no walk {name}"));
        }
        Ok(())
    }

    fn arg(&mut self, value: &Option<Arg>) {
        if let Some(Arg::Param { name }) = value {
            self.params.push(name.clone());
        }
    }

    fn expect(found: &str, wanted: &str, op: &str) -> Done<()> {
        let fits = if wanted == "subjects" {
            found.starts_with("subjects:")
        } else {
            found == wanted
        };
        if !fits {
            return query_error(Rule::Sort, format!("{op} takes {wanted}, not {found}"));
        }
        Ok(())
    }

    fn sort_of(&mut self, at: &Node, depth: f64) -> Done<String> {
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
            Node::Nodes { kind, match_, .. } => {
                self.node_kind(kind)?;
                self.arg(match_);
                "nodes".into()
            }
            Node::Follow { input, kind, .. } | Node::Listers { input, kind, .. } => {
                self.node_kind(kind)?;
                let found = self.sort_of(input, deeper)?;
                Self::expect(&found, "nodes", op)?;
                "nodes".into()
            }
            Node::Subjects { kind, match_, .. } => {
                self.arg(match_);
                format!("subjects:{}", self.subject_kind(kind)?)
            }
            Node::Under { input, kind } | Node::Up { input, kind } => {
                let found = self.sort_of(input, deeper)?;
                Self::expect(&found, "subjects", op)?;
                format!("subjects:{}", self.subject_kind(kind)?)
            }
            Node::Ends { input } => {
                let found = self.sort_of(input, deeper)?;
                Self::expect(&found, "subjects", op)?;
                "nodes".into()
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
                let sort = self.sort_of(input, deeper)?;
                Self::expect(&sort, "subjects", "where")?;
                let Some(kind) = (self.overlay_kind)(overlay) else {
                    return query_error(
                        Rule::Overlay,
                        format!("No overlay {overlay} names subjects"),
                    );
                };
                let tested = match via {
                    None => sort["subjects:".len()..].to_string(),
                    Some(via) => self.subject_kind(via)?,
                };
                if kind != tested {
                    return query_error(
                        Rule::Overlay,
                        format!("Overlay {overlay} names {kind} subjects, not {tested}"),
                    );
                }
                sort
            }
            Node::Set {
                operation,
                left,
                right,
            } => {
                let left = self.sort_of(left, deeper)?;
                let right = self.sort_of(right, deeper)?;
                if left != right || !(left == "nodes" || left.starts_with("subjects:")) {
                    return query_error(
                        Rule::Sort,
                        format!("{} of {left} and {right}", operation.name()),
                    );
                }
                left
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
                self.subject_kind(kind)?;
                let found = self.sort_of(input, deeper)?;
                Self::expect(&found, "nodes", op)?;
                format!("occurrences:{kind}")
            }
            Node::Direct { input } => {
                let sort = self.sort_of(input, deeper)?;
                if !sort.starts_with("occurrences:") {
                    return query_error(
                        Rule::Sort,
                        format!("direct takes occurrences, not {sort}"),
                    );
                }
                sort
            }
            Node::Reaching { input } => {
                let sort = self.sort_of(input, deeper)?;
                if !sort.starts_with("occurrences:") {
                    return query_error(
                        Rule::Sort,
                        format!("reaching takes occurrences, not {sort}"),
                    );
                }
                format!("subjects:{}", &sort["occurrences:".len()..])
            }
            Node::Steps { walk, input, .. } | Node::ReverseSteps { walk, input, .. } => {
                self.walk_of(walk)?;
                let found = self.sort_of(input, deeper)?;
                Self::expect(&found, "nodes", op)?;
                "nodes".into()
            }
            Node::Rewrites { walk, input } => {
                self.walk_of(walk)?;
                let found = self.sort_of(input, deeper)?;
                Self::expect(&found, "nodes", op)?;
                "rewrites".into()
            }
            Node::Subgraph {
                walk,
                sources,
                targets,
            } => {
                self.walk_of(walk)?;
                let found = self.sort_of(sources, deeper)?;
                Self::expect(&found, "subjects", op)?;
                let found = self.sort_of(targets, deeper)?;
                Self::expect(&found, "nodes", op)?;
                "subgraphs".into()
            }
            Node::Paths { input, limit } => {
                if !is_safe_integer(*limit) || *limit < 1.0 {
                    return query_error(
                        Rule::Limit,
                        format!("paths takes a positive whole limit, not {}", number(*limit)),
                    );
                }
                let found = self.sort_of(input, deeper)?;
                Self::expect(&found, "subgraphs", op)?;
                "paths".into()
            }
            Node::Shortest { input } | Node::AllPaths { input } => {
                let found = self.sort_of(input, deeper)?;
                Self::expect(&found, "subgraphs", op)?;
                "paths".into()
            }
            Node::Count { input } => {
                let found = self.sort_of(input, deeper)?;
                Self::expect(&found, "subgraphs", op)?;
                "counts".into()
            }
            Node::Into { walk, targets, .. } => {
                self.walk_of(walk)?;
                let found = self.sort_of(targets, deeper)?;
                Self::expect(&found, "nodes", op)?;
                "intos".into()
            }
            Node::Chains {
                walk, targets, k, ..
            } => {
                self.walk_of(walk)?;
                if self
                    .spec
                    .walk(walk)
                    .is_some_and(|walk| walk.cross.is_none())
                {
                    return query_error(Rule::Spec, format!("Walk {walk} crosses into nothing"));
                }
                if !is_safe_integer(*k) || *k < 1.0 {
                    return query_error(
                        Rule::Limit,
                        format!("chains takes a positive whole k, not {}", number(*k)),
                    );
                }
                let found = self.sort_of(targets, deeper)?;
                Self::expect(&found, "nodes", op)?;
                "chains".into()
            }
        })
    }
}
