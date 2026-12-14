use serde::Deserialize;

use crate::query::node::{Arg, SetOperation};
use crate::query::predicate::Pred;
use crate::util::js::{read_number, read_optional_number};
use crate::work::{Done, Fail};

/// A query over facts, as the wrapper sends it.
#[derive(Deserialize, Debug)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum Query {
    Match {
        patterns: Vec<Pattern>,
        #[serde(default)]
        tests: Vec<Test>,
        select: Vec<String>,
    },
    Terms {
        sort: String,
    },
    Graphs {},
    Sources {
        input: Box<Query>,
    },
    Dependents {
        packages: Box<Query>,
        #[serde(default, deserialize_with = "read_optional_number")]
        depth: Option<f64>,
        within: Option<Box<Query>>,
    },
    Dependencies {
        packages: Box<Query>,
        #[serde(default, deserialize_with = "read_optional_number")]
        depth: Option<f64>,
        within: Option<Box<Query>>,
    },
    #[serde(rename_all = "camelCase")]
    IntroducedBy {
        packages: Box<Query>,
        by_package: Option<bool>,
    },
    Set {
        operation: SetOperation,
        left: Box<Query>,
        right: Box<Query>,
    },
    Let {
        name: String,
        value: Box<Query>,
        body: Box<Query>,
    },
    Ref {
        name: String,
    },
    Paths {
        walk: String,
        sources: Box<Query>,
        targets: Box<Query>,
        within: Option<Box<Query>>,
    },
    Count {
        input: Box<Query>,
    },
    All {
        input: Box<Query>,
    },
    Reaches {
        input: Box<Query>,
    },
    Graph {
        input: Box<Query>,
    },
    Components {
        input: Box<Query>,
    },
    #[serde(rename_all = "camelCase")]
    Depth {
        input: Box<Query>,
        by_source: bool,
    },
    #[serde(rename_all = "camelCase")]
    Dominators {
        input: Box<Query>,
        by_source: bool,
    },
    Shortest {
        input: Box<Query>,
        #[serde(deserialize_with = "read_number")]
        k: f64,
    },
    #[serde(rename_all = "camelCase")]
    Why {
        packages: Box<Query>,
        #[serde(deserialize_with = "read_number")]
        k: f64,
        sources: Option<Box<Query>>,
        within: Option<Box<Query>>,
        total: bool,
        by_source: bool,
    },
    #[serde(rename_all = "camelCase")]
    Dropped {
        packages: Box<Query>,
        sources: Option<Box<Query>>,
        by_source: bool,
    },
    Variants {
        workspaces: Option<Box<Query>>,
    },
    #[serde(rename_all = "camelCase")]
    CountBy {
        input: Box<Query>,
        patterns: Vec<Pattern>,
        key: String,
        by: Option<Vec<String>>,
        subjects: Option<bool>,
    },
    Explain {
        packages: Box<Query>,
        sources: Option<Box<Query>>,
        #[serde(default)]
        attach: Vec<Attach>,
    },
}

#[derive(Deserialize, Debug)]
#[serde(untagged)]
pub enum Pattern {
    Fact(FactPattern),
    Walk(WalkPattern),
    Closure(ClosurePattern),
    Rows(RowsPattern),
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct FactPattern {
    pub fact: String,
    pub terms: Vec<Slot>,
    pub graph: Option<String>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct WalkPattern {
    pub walk: String,
    pub source: Slot,
    pub node: Slot,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct ClosurePattern {
    pub closure: String,
    pub from: Slot,
    pub to: Slot,
    #[serde(default, deserialize_with = "read_optional_number")]
    pub depth: Option<f64>,
    pub reflexive: Option<bool>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct RowsPattern {
    pub rows: Box<Query>,
    pub terms: Vec<Slot>,
}

/// A variable (`?name`), `_`, or any of the words given, bound to `var` if named.
#[derive(Deserialize, Debug)]
#[serde(untagged)]
pub enum Slot {
    Name(String),
    Word(WordSlot),
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct WordSlot {
    pub word: Arg,
    pub var: Option<String>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Test {
    pub var: String,
    pub test: Pred,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Attach {
    pub name: String,
    pub patterns: Vec<Pattern>,
    pub value: String,
}

impl Query {
    pub fn parse(json: &str) -> Done<Query> {
        serde_json::from_str(json)
            .map_err(|problem| Fail::Error(format!("The engine cannot read the query: {problem}")))
    }

    pub fn name(&self) -> &'static str {
        match self {
            Query::Match { .. } => "match",
            Query::Terms { .. } => "terms",
            Query::Graphs {} => "graphs",
            Query::Sources { .. } => "sources",
            Query::Dependents { .. } => "dependents",
            Query::Dependencies { .. } => "dependencies",
            Query::IntroducedBy { .. } => "introducedBy",
            Query::Set { .. } => "set",
            Query::Let { .. } => "let",
            Query::Ref { .. } => "ref",
            Query::Paths { .. } => "paths",
            Query::Count { .. } => "count",
            Query::All { .. } => "all",
            Query::Reaches { .. } => "reaches",
            Query::Graph { .. } => "graph",
            Query::Components { .. } => "components",
            Query::Depth { .. } => "depth",
            Query::Dominators { .. } => "dominators",
            Query::Shortest { .. } => "shortest",
            Query::Why { .. } => "why",
            Query::Dropped { .. } => "dropped",
            Query::Variants { .. } => "variants",
            Query::CountBy { .. } => "countBy",
            Query::Explain { .. } => "explain",
        }
    }
}
