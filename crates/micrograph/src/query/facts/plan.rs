use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::facts::{Document, Predicate, PredicateId, Sort, Union};
use crate::overlay::types::{Type, ValueType, same_type};
use crate::query::facts::ast::{Attach, Pattern, Query, Slot, Test};
use crate::query::facts::spec::{Column, FactSpec, TermSort};
use crate::query::node::{Arg, Limits, SetOperation};
use crate::query::predicate::{Pred, check};
use crate::util::js::number;
use crate::work::{Done, Rule, error, query_error};

/// The sort of a term a variable or column holds.
#[derive(Clone, Debug)]
pub enum VSort {
    Word,
    Dependency,
    Group,
    /// A dependency or a group.
    Node,
    Workspace,
    Graph,
    Value(Type),
}

impl VSort {
    pub fn name(&self) -> &'static str {
        match self {
            VSort::Word => "word",
            VSort::Dependency => "dependency",
            VSort::Group => "group",
            VSort::Node => "dependency or group",
            VSort::Workspace => "workspace",
            VSort::Graph => "graph",
            VSort::Value(_) => "value",
        }
    }

    /// The sort of a term both may hold, if any.
    fn meet(&self, other: &VSort) -> Option<VSort> {
        use VSort::*;
        Some(match (self, other) {
            (Word, Word) => Word,
            (Dependency, Dependency | Node) | (Node, Dependency) => Dependency,
            (Group, Group | Node) | (Node, Group) => Group,
            (Node, Node) => Node,
            (Workspace, Workspace) => Workspace,
            (Graph, Graph) => Graph,
            (Value(one), Value(_)) => Value(one.clone()),
            _ => return None,
        })
    }

    fn same(&self, other: &VSort) -> bool {
        matches!(
            (self, other),
            (VSort::Word, VSort::Word)
                | (VSort::Dependency, VSort::Dependency)
                | (VSort::Group, VSort::Group)
                | (VSort::Node, VSort::Node)
                | (VSort::Workspace, VSort::Workspace)
                | (VSort::Graph, VSort::Graph)
                | (VSort::Value(_), VSort::Value(_))
        )
    }
}

// None for a union no query column takes.
fn of_sort(sort: &Sort) -> Option<VSort> {
    Some(match sort {
        Sort::Word => VSort::Word,
        Sort::Dependency => VSort::Dependency,
        Sort::Group => VSort::Group,
        Sort::Union(union) if *union == Union::NODE => VSort::Node,
        Sort::Union(_) => return None,
        Sort::Workspace => VSort::Workspace,
        Sort::Value(type_) => VSort::Value(type_.clone()),
    })
}

/// A predicate a query may name: the spec's, or one the document declares.
pub struct Known {
    pub name: String,
    /// Its relations in the document; none where the document holds no fact of it.
    pub id: Option<PredicateId>,
    pub columns: Vec<VSort>,
    pub define: bool,
}

impl Known {
    /// How many columns hold terms, before a value column.
    pub fn terms(&self) -> usize {
        self.columns
            .iter()
            .take_while(|sort| !matches!(sort, VSort::Value(_)))
            .count()
    }
}

pub struct KnownWalk {
    pub name: String,
    pub from: VSort,
    pub roots: usize,
    pub step: usize,
    pub replace: Option<usize>,
    pub flags: Vec<(usize, bool)>,
}

/// What queries compile against: the spec's predicates and walks and the document's
/// declarations, in one form.
pub struct Catalog {
    pub spec: Arc<FactSpec>,
    pub predicates: Vec<Known>,
    pub walks: Vec<KnownWalk>,
    by_name: FxHashMap<String, usize>,
}

fn spec_sort(spec: &FactSpec, column: &Column) -> Done<VSort> {
    let named = |sort: TermSort| match spec.sort_name(sort) {
        "word" => Ok(VSort::Word),
        "dependency" => Ok(VSort::Dependency),
        "group" => Ok(VSort::Group),
        "workspace" => Ok(VSort::Workspace),
        other => query_error(
            Rule::Spec,
            format!("A document of facts holds no terms of sort {other}"),
        ),
    };
    match column {
        Column::Term(union) if union.len() == 1 => named(union[0]),
        Column::Term(union) => {
            let mut sorts = Vec::new();
            for &sort in union {
                sorts.push(named(sort)?);
            }
            match sorts.as_slice() {
                [VSort::Dependency, VSort::Group] | [VSort::Group, VSort::Dependency] => {
                    Ok(VSort::Node)
                }
                _ => query_error(
                    Rule::Spec,
                    "A union of sorts other than dependency and group".into(),
                ),
            }
        }
        Column::Value(type_) => Ok(VSort::Value(type_.clone())),
    }
}

fn fits(held: &Predicate, stated: &[VSort]) -> bool {
    held.columns.len() == stated.len()
        && held
            .columns
            .iter()
            .map(of_sort)
            .zip(stated)
            .all(|(held, stated)| match (&held, stated) {
                (VSort::Value(held), VSort::Value(stated)) => same_type(held, stated),
                _ => held.same(stated),
            })
}

impl Catalog {
    pub fn new(spec: Arc<FactSpec>, document: &Document) -> Done<Catalog> {
        let mut predicates = Vec::new();
        let mut by_name = FxHashMap::default();
        let mut by_id: FxHashMap<PredicateId, usize> = FxHashMap::default();
        for predicate in &spec.predicates {
            let stated: Vec<VSort> = predicate
                .columns
                .iter()
                .map(|column| spec_sort(&spec, column))
                .collect::<Done<_>>()?;
            let named: Vec<(usize, &Predicate)> = document
                .predicates()
                .iter()
                .enumerate()
                .filter(|(_, held)| *held.name == predicate.name)
                .collect();
            let held = named
                .iter()
                .find(|(_, held)| held.built_in || fits(held, &stated))
                .or(named.first());
            let (id, columns) = match held.copied() {
                Some((id, held)) => {
                    if (held.place == crate::facts::Place::Define) != predicate.define {
                        return query_error(
                            Rule::Spec,
                            format!(
                                "The document states {} where the spec does not",
                                predicate.name
                            ),
                        );
                    }
                    if !fits(held, &stated) {
                        return query_error(
                            Rule::Spec,
                            format!(
                                "The document's {} has other columns than the spec's",
                                predicate.name
                            ),
                        );
                    }
                    (
                        Some(id as PredicateId),
                        held.columns.iter().map(of_sort).collect(),
                    )
                }
                None => (None, stated),
            };
            if let Some(id) = id {
                by_id.insert(id, predicates.len());
            }
            by_name.insert(predicate.name.clone(), predicates.len());
            predicates.push(Known {
                name: predicate.name.clone(),
                id,
                columns,
                define: predicate.define,
            });
        }
        let mut declared: FxHashMap<&str, (usize, usize)> = FxHashMap::default();
        for predicate in document.predicates().iter().filter(|held| !held.built_in) {
            declared.entry(&predicate.name).or_default().0 += 1;
        }
        for (id, predicate) in document.predicates().iter().enumerate() {
            let name = &*predicate.name;
            let key = match declared.get_mut(name) {
                Some((count, place)) if !predicate.built_in && *count > 1 => {
                    *place += 1;
                    format!("{name}#{}", *place - 1)
                }
                _ => name.to_string(),
            };
            if by_name.contains_key(&key) {
                continue;
            }
            let id = id as PredicateId;
            if let Some(&at) = by_id.get(&id) {
                by_name.insert(key, at);
                continue;
            }
            let Some(columns) = predicate
                .columns
                .iter()
                .map(of_sort)
                .collect::<Option<Vec<VSort>>>()
            else {
                continue;
            };
            by_name.insert(key.clone(), predicates.len());
            predicates.push(Known {
                name: key,
                id: Some(id),
                columns,
                define: predicate.place == crate::facts::Place::Define,
            });
        }
        let mut walks = Vec::new();
        for walk in &spec.walks {
            let from = spec_sort(&spec, &Column::Term(vec![TermSort::Sort(walk.from)]))?;
            let node = spec_sort(&spec, &Column::Term(vec![TermSort::Sort(walk.node)]))?;
            if !matches!(node, VSort::Dependency) || matches!(from, VSort::Dependency) {
                return query_error(
                    Rule::Spec,
                    format!(
                        "Walk {} must read dependencies from groups or workspaces",
                        walk.name
                    ),
                );
            }
            let at = |predicate: usize| by_name[&spec.predicates[predicate].name];
            let roots_defined = matches!(from, VSort::Group);
            let read = [(walk.roots, roots_defined), (walk.step, true)]
                .into_iter()
                .chain(walk.replace.map(|replace| (replace, true)));
            for (predicate, define) in read {
                let known = &predicates[at(predicate)];
                if known.id.is_none() || known.define != define {
                    return query_error(
                        Rule::Spec,
                        format!(
                            "Walk {} reads {}, which the document does not state {}",
                            walk.name,
                            known.name,
                            if define {
                                "as identifying"
                            } else {
                                "per graph"
                            }
                        ),
                    );
                }
            }
            let flags = [(walk.unresolved, false), (walk.incomplete, true)]
                .into_iter()
                .filter_map(|(flag, incomplete)| flag.map(|flag| (at(flag), incomplete)))
                .collect();
            walks.push(KnownWalk {
                name: walk.name.clone(),
                from,
                roots: at(walk.roots),
                step: at(walk.step),
                replace: walk.replace.map(at),
                flags,
            });
        }
        Ok(Catalog {
            spec,
            predicates,
            walks,
            by_name,
        })
    }

    pub fn predicate(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    fn named(&self, name: &str) -> Done<usize> {
        if let Some(at) = self.predicate(name) {
            return Ok(at);
        }
        let several = (0..)
            .take_while(|at| self.predicate(&format!("{name}#{at}")).is_some())
            .count();
        let message = match several {
            0 => format!("No predicate {name}"),
            _ => format!(
                "No predicate {name}: the document declares {several} of that name, {name}#0 to {name}#{}",
                several - 1
            ),
        };
        query_error(Rule::Predicate, message)
    }

    pub fn walk(&self, name: &str) -> Option<usize> {
        self.walks.iter().position(|walk| walk.name == name)
    }
}

pub enum TestPlan {
    Pred(Pred),
    Words(Arg),
}

pub enum Atom {
    Fact {
        predicate: usize,
        slots: Vec<Option<usize>>,
        graph: Option<usize>,
    },
    Walk {
        walk: usize,
        source: usize,
        node: usize,
    },
    Closure {
        predicate: usize,
        from: usize,
        to: usize,
        depth: Option<u32>,
        reflexive: bool,
    },
    Rows {
        rows: Box<RowsPlan>,
        slots: Vec<Option<usize>>,
    },
}

pub struct Var {
    pub name: String,
    pub sort: VSort,
}

pub struct MatchPlan {
    pub vars: Vec<Var>,
    pub atoms: Vec<Atom>,
    pub tests: Vec<(usize, TestPlan)>,
    pub select: Vec<usize>,
}

pub struct RowsPlan {
    pub sorts: Vec<VSort>,
    pub names: Vec<String>,
    pub node: RowsNode,
}

pub enum RowsNode {
    Match(Box<MatchPlan>),
    Terms(VSort),
    Graphs,
    Sources(Box<PathsPlan>),
    Reach {
        packages: Box<RowsPlan>,
        depth: Option<u32>,
        within: Option<Box<RowsPlan>>,
        dependents: bool,
    },
    IntroducedBy(Box<RowsPlan>),
    Set {
        operation: SetOperation,
        left: Box<RowsPlan>,
        right: Box<RowsPlan>,
    },
    Let {
        slot: usize,
        value: Box<Bound>,
        body: Box<RowsPlan>,
    },
    Ref(usize),
}

pub struct PathsPlan {
    pub walk: usize,
    /// The columns before the source's: its partition.
    pub partition: Vec<VSort>,
    pub partition_names: Vec<String>,
    pub node: PathsNode,
}

pub enum PathsNode {
    Paths {
        sources: Box<RowsPlan>,
        targets: Box<RowsPlan>,
        within: Option<Box<RowsPlan>>,
    },
    Let {
        slot: usize,
        value: Box<Bound>,
        body: Box<PathsPlan>,
    },
    Ref(usize),
}

pub enum Bound {
    Rows(RowsPlan),
    Paths(PathsPlan),
}

pub enum Selector {
    Count,
    All,
    Reaches,
    Graph,
    Components,
    Depth { by_source: bool },
    Dominators { by_source: bool },
    Shortest { k: usize },
}

pub struct Attached {
    pub name: String,
    pub plan: MatchPlan,
    /// Whether it reads the state's node, else root states only.
    pub at_node: bool,
}

pub enum AnswerPlan {
    Select {
        selector: Selector,
        input: PathsPlan,
    },
    Why {
        packages: RowsPlan,
        k: usize,
        sources: RowsPlan,
        within: Option<RowsPlan>,
        total: bool,
        by_source: bool,
    },
    Dropped {
        packages: RowsPlan,
        sources: RowsPlan,
        by_source: bool,
    },
    Variants {
        workspaces: Option<RowsPlan>,
    },
    IntroducedByPackage {
        packages: RowsPlan,
    },
    CountBy {
        input: RowsPlan,
        slot: usize,
        plan: MatchPlan,
        by: Vec<String>,
        subjects: bool,
    },
    Explain {
        packages: RowsPlan,
        sources: RowsPlan,
        slot: usize,
        attach: Vec<Attached>,
    },
    Let {
        slot: usize,
        value: Box<Bound>,
        body: Box<AnswerPlan>,
    },
}

pub enum Plan {
    Rows(RowsPlan),
    Paths(PathsPlan),
    Answer(AnswerPlan),
}

pub struct Compiled {
    pub(crate) engine: u64,
    pub(crate) plan: Plan,
    pub(crate) params: Vec<String>,
    pub(crate) slots: usize,
    pub(crate) max_param_values: f64,
}

#[derive(Clone)]
enum Scoped {
    Rows(usize, Vec<VSort>, Vec<String>),
    Paths(usize, usize, Vec<VSort>, Vec<String>),
}

struct Compiler<'a> {
    catalog: &'a Catalog,
    limits: Limits,
    params: Vec<String>,
    count: f64,
    slots: usize,
    scopes: Vec<(String, Scoped)>,
    other_value_types: Vec<(usize, Type)>,
}

fn sort_error<T>(message: String) -> Done<T> {
    query_error(Rule::Sort, message)
}

fn positive(value: f64, what: &str, op: &str) -> Done<u32> {
    if value.fract() != 0.0 || !(1.0..=u32::MAX as f64).contains(&value) {
        return query_error(
            Rule::Limit,
            format!("{op} takes a positive whole {what}, not {}", number(value)),
        );
    }
    Ok(value as u32)
}

pub fn compile(engine: u64, catalog: &Catalog, query: &Query, limits: Limits) -> Done<Compiled> {
    let mut compiler = Compiler {
        catalog,
        limits,
        params: Vec::new(),
        count: 0.0,
        slots: 0,
        scopes: Vec::new(),
        other_value_types: Vec::new(),
    };
    let plan = compiler.any(query, 1)?;
    if let Plan::Paths(_) = plan {
        return sort_error("Paths give an answer through a selector such as count or all".into());
    }
    Ok(Compiled {
        engine,
        plan,
        params: compiler.params,
        slots: compiler.slots,
        max_param_values: limits.max_param_values,
    })
}

impl Compiler<'_> {
    fn enter(&mut self, depth: usize) -> Done<()> {
        self.count += 1.0;
        if depth as f64 > self.limits.max_depth || self.count > self.limits.max_nodes {
            return query_error(
                Rule::Limit,
                format!(
                    "The query nests deeper than {} or has more than {} nodes",
                    number(self.limits.max_depth),
                    number(self.limits.max_nodes)
                ),
            );
        }
        Ok(())
    }

    fn arg(&mut self, arg: &Arg) {
        if let Arg::Param { name } = arg
            && !self.params.contains(name)
        {
            self.params.push(name.clone());
        }
    }

    fn pred_params(&mut self, pred: &Pred, depth: usize) -> Done<()> {
        self.enter(depth)?;
        if let Pred::Glob { match_ } = pred {
            self.arg(match_);
        }
        for test in pred.tests() {
            self.pred_params(test, depth + 1)?;
        }
        Ok(())
    }

    fn any(&mut self, query: &Query, depth: usize) -> Done<Plan> {
        match self.any_kind(query, &mut Vec::new())? {
            Kind::Rows => Ok(Plan::Rows(self.rows(query, depth)?)),
            Kind::Paths => Ok(Plan::Paths(self.paths(query, depth)?)),
            Kind::Answer => Ok(Plan::Answer(self.answer(query, depth)?)),
        }
    }

    // The kind a query gives, a `let` its body's and a `ref` its binding's; `local` holds the
    // lets entered on the way, which are not yet in scope.
    fn any_kind<'q>(&self, query: &'q Query, local: &mut Vec<(&'q str, Kind)>) -> Done<Kind> {
        Ok(match query {
            Query::Paths { .. } => Kind::Paths,
            Query::Ref { name } => match local.iter().rev().find(|(bound, _)| bound == name) {
                Some(&(_, kind)) => kind,
                None => match self.lookup(name)? {
                    Scoped::Rows(..) => Kind::Rows,
                    Scoped::Paths(..) => Kind::Paths,
                },
            },
            Query::Let { name, value, body } => {
                let kind = self.any_kind(value, local)?;
                local.push((name, kind));
                let kind = self.any_kind(body, local);
                local.pop();
                kind?
            }
            Query::IntroducedBy { by_package, .. } => match by_package {
                Some(true) => Kind::Answer,
                _ => Kind::Rows,
            },
            Query::Match { .. }
            | Query::Terms { .. }
            | Query::Graphs {}
            | Query::Sources { .. }
            | Query::Dependents { .. }
            | Query::Dependencies { .. }
            | Query::Set { .. } => Kind::Rows,
            _ => Kind::Answer,
        })
    }

    fn lookup(&self, name: &str) -> Done<Scoped> {
        match self.scopes.iter().rev().find(|(bound, _)| bound == name) {
            Some((_, scoped)) => Ok(scoped.clone()),
            None => query_error(Rule::Ref, format!("No let binds {name}")),
        }
    }

    fn bind(&mut self, name: &str, value: &Query, depth: usize) -> Done<(usize, Bound)> {
        let slot = self.slots;
        self.slots += 1;
        let bound = match self.any(value, depth)? {
            Plan::Rows(rows) => {
                let scoped = Scoped::Rows(slot, rows.sorts.clone(), rows.names.clone());
                self.scopes.push((name.to_string(), scoped));
                Bound::Rows(rows)
            }
            Plan::Paths(paths) => {
                let scoped = Scoped::Paths(
                    slot,
                    paths.walk,
                    paths.partition.clone(),
                    paths.partition_names.clone(),
                );
                self.scopes.push((name.to_string(), scoped));
                Bound::Paths(paths)
            }
            Plan::Answer(_) => {
                return sort_error(format!("let {name} binds an answer, not rows or paths"));
            }
        };
        Ok((slot, bound))
    }

    fn rows(&mut self, query: &Query, depth: usize) -> Done<RowsPlan> {
        self.enter(depth)?;
        let next = depth + 1;
        let catalog = self.catalog;
        let one = |sort: VSort, name: &str| (vec![sort], vec![name.to_string()]);
        let (sorts, names, node) = match query {
            Query::Match {
                patterns,
                tests,
                select,
            } => {
                if patterns.is_empty() || select.is_empty() {
                    return error("A match has a pattern and selects a variable");
                }
                let plan = self.matched(patterns, tests, select, None, next)?;
                let sorts = plan
                    .select
                    .iter()
                    .map(|&at| plan.vars[at].sort.clone())
                    .collect();
                (sorts, select.clone(), RowsNode::Match(Box::new(plan)))
            }
            Query::Terms { sort } => {
                let sort = match sort.as_str() {
                    "word" => VSort::Word,
                    "dependency" => VSort::Dependency,
                    "group" => VSort::Group,
                    "workspace" => VSort::Workspace,
                    _ => return query_error(Rule::Spec, format!("No sort {sort}")),
                };
                let (sorts, names) = one(sort.clone(), &format!("?{}", sort.name()));
                (sorts, names, RowsNode::Terms(sort))
            }
            Query::Graphs {} => {
                let (sorts, names) = one(VSort::Graph, "?graph");
                (sorts, names, RowsNode::Graphs)
            }
            Query::Sources { input } => {
                let paths = self.paths(input, next)?;
                let (sorts, names) = match paths.partition.is_empty() {
                    true => one(catalog.walks[paths.walk].from.clone(), "?source"),
                    false => (paths.partition.clone(), paths.partition_names.clone()),
                };
                (sorts, names, RowsNode::Sources(Box::new(paths)))
            }
            Query::Dependents {
                packages,
                depth: reach,
                within,
            }
            | Query::Dependencies {
                packages,
                depth: reach,
                within,
            } => {
                self.domain(query.name())?;
                let packages = self.words(packages, query.name(), next)?;
                let reach = reach
                    .map(|reach| positive(reach, "depth", query.name()))
                    .transpose()?;
                let within = self.nodes_of(within.as_deref(), query.name(), next)?;
                let (sorts, names) = one(VSort::Word, "?package");
                let node = RowsNode::Reach {
                    packages: Box::new(packages),
                    depth: reach,
                    within: within.map(Box::new),
                    dependents: matches!(query, Query::Dependents { .. }),
                };
                (sorts, names, node)
            }
            Query::IntroducedBy {
                packages,
                by_package,
            } => {
                if *by_package == Some(true) {
                    return sort_error("introducedBy byPackage gives an answer, not rows".into());
                }
                let domain = self.domain("introducedBy")?;
                let packages = self.words(packages, "introducedBy", next)?;
                let sources = &catalog.spec.predicates[domain.sources];
                let known = self.known(&sources.name);
                let terms = known.terms();
                let mut sorts = known.columns[..terms].to_vec();
                let mut names: Vec<String> = sources.roles[..terms]
                    .iter()
                    .map(|role| format!("?{role}"))
                    .collect();
                sorts.push(VSort::Dependency);
                names.push("?dependency".into());
                (sorts, names, RowsNode::IntroducedBy(Box::new(packages)))
            }
            Query::Set {
                operation,
                left,
                right,
            } => {
                let left = self.rows(left, next)?;
                let right = self.rows(right, next)?;
                let fits = left.sorts.len() == right.sorts.len()
                    && left.sorts.iter().zip(&right.sorts).all(|(x, y)| x.same(y));
                if !fits {
                    return sort_error(format!(
                        "{} takes rows of one shape on both sides",
                        operation.name()
                    ));
                }
                let (sorts, names) = (left.sorts.clone(), left.names.clone());
                let node = RowsNode::Set {
                    operation: *operation,
                    left: Box::new(left),
                    right: Box::new(right),
                };
                (sorts, names, node)
            }
            Query::Let { name, value, body } => {
                let (slot, value) = self.bind(name, value, next)?;
                let body = self.rows(body, next);
                self.scopes.pop();
                let body = body?;
                let (sorts, names) = (body.sorts.clone(), body.names.clone());
                let node = RowsNode::Let {
                    slot,
                    value: Box::new(value),
                    body: Box::new(body),
                };
                (sorts, names, node)
            }
            Query::Ref { name } => match self.lookup(name)? {
                Scoped::Rows(slot, sorts, names) => (sorts, names, RowsNode::Ref(slot)),
                Scoped::Paths(..) => return sort_error(format!("{name} is paths, not rows")),
            },
            other => return sort_error(format!("{} gives no rows", other.name())),
        };
        Ok(RowsPlan { sorts, names, node })
    }

    fn known(&self, name: &str) -> &Known {
        &self.catalog.predicates[self.catalog.predicate(name).expect("a spec predicate")]
    }

    fn domain(&self, op: &str) -> Done<crate::query::facts::spec::SpecDomain> {
        match &self.catalog.spec.domain {
            Some(domain) => Ok(domain.clone()),
            None => query_error(Rule::Spec, format!("{op} reads a domain the spec lacks")),
        }
    }

    fn one_column(
        &mut self,
        query: &Query,
        wanted: fn(&VSort) -> bool,
        what: &str,
        op: &str,
        depth: usize,
    ) -> Done<RowsPlan> {
        let rows = self.rows(query, depth)?;
        match rows.sorts.as_slice() {
            [sort] if wanted(sort) => Ok(rows),
            _ => sort_error(format!("{op} takes one column of {what}")),
        }
    }

    fn words(&mut self, query: &Query, op: &str, depth: usize) -> Done<RowsPlan> {
        self.one_column(
            query,
            |sort| matches!(sort, VSort::Word),
            "words",
            op,
            depth,
        )
    }

    fn nodes_of(
        &mut self,
        query: Option<&Query>,
        op: &str,
        depth: usize,
    ) -> Done<Option<RowsPlan>> {
        query
            .map(|query| {
                self.one_column(
                    query,
                    |sort| matches!(sort, VSort::Dependency | VSort::Node),
                    "dependencies",
                    op,
                    depth,
                )
            })
            .transpose()
    }

    fn sources_of(&mut self, query: &Query, walk: usize, op: &str, depth: usize) -> Done<RowsPlan> {
        let rows = self.rows(query, depth)?;
        let from = &self.catalog.walks[walk].from;
        match rows.sorts.last() {
            Some(last) if last.meet(from).is_some() => Ok(rows),
            _ => sort_error(format!(
                "{op} takes sources whose last column is of {}",
                from.name()
            )),
        }
    }

    fn paths(&mut self, query: &Query, depth: usize) -> Done<PathsPlan> {
        self.enter(depth)?;
        let next = depth + 1;
        match query {
            Query::Paths {
                walk,
                sources,
                targets,
                within,
            } => {
                let Some(walk_at) = self.catalog.walk(walk) else {
                    return query_error(Rule::Spec, format!("No walk {walk}"));
                };
                let sources = self.sources_of(sources, walk_at, "paths", next)?;
                let targets = self
                    .nodes_of(Some(targets), "paths", next)?
                    .expect("targets given");
                let within = self.nodes_of(within.as_deref(), "paths", next)?;
                let cut = sources.sorts.len() - 1;
                Ok(PathsPlan {
                    walk: walk_at,
                    partition: sources.sorts[..cut].to_vec(),
                    partition_names: sources.names[..cut].to_vec(),
                    node: PathsNode::Paths {
                        sources: Box::new(sources),
                        targets: Box::new(targets),
                        within: within.map(Box::new),
                    },
                })
            }
            Query::Let { name, value, body } => {
                let (slot, value) = self.bind(name, value, next)?;
                let body = self.paths(body, next);
                self.scopes.pop();
                let body = body?;
                Ok(PathsPlan {
                    walk: body.walk,
                    partition: body.partition.clone(),
                    partition_names: body.partition_names.clone(),
                    node: PathsNode::Let {
                        slot,
                        value: Box::new(value),
                        body: Box::new(body),
                    },
                })
            }
            Query::Ref { name } => match self.lookup(name)? {
                Scoped::Paths(slot, walk, partition, partition_names) => Ok(PathsPlan {
                    walk,
                    partition,
                    partition_names,
                    node: PathsNode::Ref(slot),
                }),
                Scoped::Rows(..) => sort_error(format!("{name} is rows, not paths")),
            },
            other => sort_error(format!("{} gives no paths", other.name())),
        }
    }

    fn default_sources(
        &mut self,
        sources: Option<&Query>,
        op: &str,
        depth: usize,
    ) -> Done<RowsPlan> {
        let domain = self.domain(op)?;
        if let Some(sources) = sources {
            return self.sources_of(sources, domain.walk, op, depth);
        }
        let predicate = &self.catalog.spec.predicates[domain.sources];
        let known = self.known(&predicate.name);
        let terms = known.terms();
        let at = domain.sources;
        let names: Vec<String> = predicate.roles[..terms]
            .iter()
            .map(|role| format!("?{role}"))
            .collect();
        let vars: Vec<Var> = known.columns[..terms]
            .iter()
            .zip(&names)
            .map(|(sort, name)| Var {
                name: name.clone(),
                sort: sort.clone(),
            })
            .collect();
        let slots = (0..known.columns.len())
            .map(|column| (column < terms).then_some(column))
            .collect();
        let plan = MatchPlan {
            select: (0..terms).collect(),
            vars,
            atoms: vec![Atom::Fact {
                predicate: at,
                slots,
                graph: None,
            }],
            tests: Vec::new(),
        };
        Ok(RowsPlan {
            sorts: known.columns[..terms].to_vec(),
            names,
            node: RowsNode::Match(Box::new(plan)),
        })
    }

    fn answer(&mut self, query: &Query, depth: usize) -> Done<AnswerPlan> {
        self.enter(depth)?;
        let next = depth + 1;
        let selected =
            |compiler: &mut Self, input: &Query, selector: Selector| -> Done<AnswerPlan> {
                Ok(AnswerPlan::Select {
                    selector,
                    input: compiler.paths(input, next)?,
                })
            };
        match query {
            Query::Count { input } => selected(self, input, Selector::Count),
            Query::All { input } => selected(self, input, Selector::All),
            Query::Reaches { input } => selected(self, input, Selector::Reaches),
            Query::Graph { input } => selected(self, input, Selector::Graph),
            Query::Components { input } => selected(self, input, Selector::Components),
            Query::Depth { input, by_source } => selected(
                self,
                input,
                Selector::Depth {
                    by_source: *by_source,
                },
            ),
            Query::Dominators { input, by_source } => selected(
                self,
                input,
                Selector::Dominators {
                    by_source: *by_source,
                },
            ),
            Query::Shortest { input, k } => {
                let k = positive(*k, "k", "shortest")? as usize;
                selected(self, input, Selector::Shortest { k })
            }
            Query::Why {
                packages,
                k,
                sources,
                within,
                total,
                by_source,
            } => {
                let k = positive(*k, "k", "why")? as usize;
                let packages = self.words(packages, "why", next)?;
                let sources = self.default_sources(sources.as_deref(), "why", next)?;
                let within = self.nodes_of(within.as_deref(), "why", next)?;
                Ok(AnswerPlan::Why {
                    packages,
                    k,
                    sources,
                    within,
                    total: *total,
                    by_source: *by_source,
                })
            }
            Query::Dropped {
                packages,
                sources,
                by_source,
            } => {
                let packages = self.words(packages, "dropped", next)?;
                let sources = self.default_sources(sources.as_deref(), "dropped", next)?;
                Ok(AnswerPlan::Dropped {
                    packages,
                    sources,
                    by_source: *by_source,
                })
            }
            Query::Variants { workspaces } => {
                let domain = self.domain("variants")?;
                let first = self
                    .known(&self.catalog.spec.predicates[domain.sources].name)
                    .columns[0]
                    .clone();
                let workspaces = match workspaces {
                    Some(workspaces) => {
                        let rows = self.rows(workspaces, next)?;
                        match rows.sorts.as_slice() {
                            [sort] if sort.same(&first) => Some(rows),
                            _ => {
                                return sort_error(format!(
                                    "variants takes one column of {}",
                                    first.name()
                                ));
                            }
                        }
                    }
                    None => None,
                };
                Ok(AnswerPlan::Variants { workspaces })
            }
            Query::IntroducedBy { packages, .. } => {
                self.domain("introducedBy")?;
                let packages = self.words(packages, "introducedBy", next)?;
                Ok(AnswerPlan::IntroducedByPackage { packages })
            }
            Query::CountBy {
                input,
                patterns,
                key,
                by,
                subjects,
            } => {
                let input = self.rows(input, next)?;
                let slot = self.slots;
                self.slots += 1;
                let mut select: Vec<String> = input.names.clone();
                select.push(key.clone());
                let plan = self.matched(patterns, &[], &select, Some((&input, slot)), next)?;
                let at = plan.select.len() - 1;
                if !matches!(
                    plan.vars[plan.select[at]].sort,
                    VSort::Value(_) | VSort::Word
                ) {
                    return sort_error("countBy's key is a value or a word".into());
                }
                if by.is_some() && matches!(plan.vars[plan.select[at]].sort, VSort::Word) {
                    return sort_error("countBy's by names members of a value, not a word".into());
                }
                let by = by.clone().unwrap_or_default();
                for _ in &by {
                    self.enter(next)?;
                }
                Ok(AnswerPlan::CountBy {
                    input,
                    slot,
                    plan,
                    by,
                    subjects: subjects.unwrap_or(false),
                })
            }
            Query::Explain {
                packages,
                sources,
                attach,
            } => {
                let packages = self.words(packages, "explain", next)?;
                let sources = self.default_sources(sources.as_deref(), "explain", next)?;
                let slot = self.slots;
                let states = RowsPlan {
                    sorts: [&sources.sorts[..], &[VSort::Dependency]].concat(),
                    names: [&sources.names[..], &["?dependency".to_string()]].concat(),
                    node: RowsNode::Ref(slot + 1),
                };
                self.slots += 2;
                let mut attached: Vec<Attached> = Vec::new();
                for Attach {
                    name,
                    patterns,
                    value,
                } in attach
                {
                    if attached.iter().any(|known| &known.name == name) {
                        return query_error(
                            Rule::Predicate,
                            format!("explain attaches {name} twice"),
                        );
                    }
                    let uses_node = patterns_use(patterns, "?dependency");
                    if uses_node && sources.names.iter().any(|name| name == "?dependency") {
                        return sort_error("explain's sources name no ?dependency".into());
                    }
                    let given = match uses_node {
                        true => (&states, slot + 1),
                        false => (&sources, slot),
                    };
                    let mut select: Vec<String> = given.0.names.clone();
                    select.push(value.clone());
                    let plan = self.matched(patterns, &[], &select, Some(given), next)?;
                    if uses_node
                        && !matches!(
                            plan.vars[plan.select[sources.names.len()]].sort,
                            VSort::Dependency
                        )
                    {
                        return sort_error("explain's ?dependency is a dependency".into());
                    }
                    attached.push(Attached {
                        name: name.clone(),
                        plan,
                        at_node: uses_node,
                    });
                }
                Ok(AnswerPlan::Explain {
                    packages,
                    sources,
                    slot,
                    attach: attached,
                })
            }
            Query::Let { name, value, body } => {
                let (slot, value) = self.bind(name, value, next)?;
                let body = self.answer(body, next);
                self.scopes.pop();
                Ok(AnswerPlan::Let {
                    slot,
                    value: Box::new(value),
                    body: Box::new(body?),
                })
            }
            other => sort_error(format!("{} gives no answer", other.name())),
        }
    }

    /// A match; with `given`, its first variables are the columns of a let slot's rows.
    fn matched(
        &mut self,
        patterns: &[Pattern],
        tests: &[Test],
        select: &[String],
        given: Option<(&RowsPlan, usize)>,
        depth: usize,
    ) -> Done<MatchPlan> {
        let outer = std::mem::take(&mut self.other_value_types);
        let plan = self.match_plan(patterns, tests, select, given, depth);
        self.other_value_types = outer;
        plan
    }

    fn match_plan(
        &mut self,
        patterns: &[Pattern],
        tests: &[Test],
        select: &[String],
        given: Option<(&RowsPlan, usize)>,
        depth: usize,
    ) -> Done<MatchPlan> {
        let mut plan = MatchPlan {
            vars: Vec::new(),
            atoms: Vec::new(),
            tests: Vec::new(),
            select: Vec::new(),
        };
        if let Some((rows, slot)) = given {
            for (name, sort) in rows.names.iter().zip(&rows.sorts) {
                plan.vars.push(Var {
                    name: name.clone(),
                    sort: sort.clone(),
                });
            }
            plan.atoms.push(Atom::Rows {
                rows: Box::new(input_ref(rows, slot)),
                slots: (0..rows.names.len()).map(Some).collect(),
            });
        }
        for pattern in patterns {
            self.enter(depth)?;
            self.pattern(pattern, &mut plan, depth + 1)?;
        }
        for test in tests {
            self.enter(depth)?;
            let Some(at) = bound(&plan, &test.var) else {
                return sort_error(format!("No pattern binds {}", test.var));
            };
            match &plan.vars[at].sort {
                VSort::Value(type_) => {
                    check(&test.test, type_, &test.var)?;
                    for (_, type_) in self.other_value_types.iter().filter(|(var, _)| *var == at) {
                        check(&test.test, type_, &test.var)?;
                    }
                }
                VSort::Word => check(&test.test, &ValueType::String, &test.var)?,
                other => {
                    return query_error(
                        Rule::Value,
                        format!(
                            "{} holds a {}, which no test applies to",
                            test.var,
                            other.name()
                        ),
                    );
                }
            }
            self.pred_params(&test.test, depth + 1)?;
            plan.tests.push((at, TestPlan::Pred(test.test.clone())));
        }
        for name in select {
            match bound(&plan, name) {
                Some(at) => plan.select.push(at),
                _ => return sort_error(format!("No pattern binds {name}")),
            }
        }
        Ok(plan)
    }

    fn var(&mut self, slot: &Slot, sort: &VSort, plan: &mut MatchPlan) -> Done<Option<usize>> {
        match slot {
            Slot::Name(name) if name == "_" => Ok(None),
            Slot::Name(name) if name.starts_with('?') => self.variable(name, sort, plan).map(Some),
            Slot::Name(name) => sort_error(format!("{name} is neither a variable nor _")),
            Slot::Word(word) => {
                if !matches!(sort, VSort::Word) {
                    return sort_error(format!("A word stands where a {} goes", sort.name()));
                }
                self.arg(&word.word);
                let at = match &word.var {
                    Some(name) if name.starts_with('?') => self.variable(name, sort, plan)?,
                    Some(name) => {
                        return sort_error(format!("A word slot binds a ?variable, not {name}"));
                    }
                    None => fresh(plan, sort),
                };
                plan.tests.push((at, TestPlan::Words(word.word.clone())));
                Ok(Some(at))
            }
        }
    }

    fn variable(&mut self, name: &str, sort: &VSort, plan: &mut MatchPlan) -> Done<usize> {
        let Some(at) = plan.vars.iter().position(|var| var.name == name) else {
            plan.vars.push(Var {
                name: name.to_string(),
                sort: sort.clone(),
            });
            return Ok(plan.vars.len() - 1);
        };
        let Some(met) = plan.vars[at].sort.meet(sort) else {
            return sort_error(format!(
                "{name} is bound to a {} and a {}",
                plan.vars[at].sort.name(),
                sort.name()
            ));
        };
        if let (VSort::Value(held), VSort::Value(more)) = (&plan.vars[at].sort, sort)
            && !same_type(held, more)
        {
            self.other_value_types.push((at, more.clone()));
        }
        plan.vars[at].sort = met;
        Ok(at)
    }

    // `_` where a walk, closure or rows pattern needs a term: one no other slot names.
    fn named_var(&mut self, slot: &Slot, sort: &VSort, plan: &mut MatchPlan) -> Done<usize> {
        Ok(match self.var(slot, sort, plan)? {
            Some(at) => at,
            None => fresh(plan, sort),
        })
    }

    fn pattern(&mut self, pattern: &Pattern, plan: &mut MatchPlan, depth: usize) -> Done<()> {
        let catalog = self.catalog;
        match pattern {
            Pattern::Fact(fact) => {
                let at = catalog.named(&fact.fact)?;
                let known = &catalog.predicates[at];
                if fact.terms.len() != known.columns.len() {
                    return sort_error(format!(
                        "{} takes {} terms, not {}",
                        known.name,
                        known.columns.len(),
                        fact.terms.len()
                    ));
                }
                if fact.graph.is_some() && known.define {
                    return sort_error(format!("{} is identifying, in no graph", known.name));
                }
                let mut slots = Vec::new();
                for (slot, sort) in fact.terms.iter().zip(&known.columns) {
                    slots.push(self.var(slot, sort, plan)?);
                }
                let graph = match &fact.graph {
                    Some(name) => self.var(&Slot::Name(name.clone()), &VSort::Graph, plan)?,
                    None => None,
                };
                plan.atoms.push(Atom::Fact {
                    predicate: at,
                    slots,
                    graph,
                });
            }
            Pattern::Walk(walk) => {
                let Some(at) = catalog.walk(&walk.walk) else {
                    return query_error(Rule::Spec, format!("No walk {}", walk.walk));
                };
                let from = catalog.walks[at].from.clone();
                let source = self.named_var(&walk.source, &from, plan)?;
                let node = self.named_var(&walk.node, &VSort::Dependency, plan)?;
                plan.atoms.push(Atom::Walk {
                    walk: at,
                    source,
                    node,
                });
            }
            Pattern::Closure(closure) => {
                let at = catalog.named(&closure.closure)?;
                let known = &catalog.predicates[at];
                let sort = match known.columns.as_slice() {
                    [one, other] if one.same(other) && !matches!(one, VSort::Value(_)) => {
                        one.clone()
                    }
                    _ => {
                        return sort_error(format!(
                            "A closure over {} needs two columns of one sort",
                            known.name
                        ));
                    }
                };
                let from = self.named_var(&closure.from, &sort, plan)?;
                let to = self.named_var(&closure.to, &sort, plan)?;
                let depth = closure
                    .depth
                    .map(|reach| positive(reach, "depth", "closure"))
                    .transpose()?;
                plan.atoms.push(Atom::Closure {
                    predicate: at,
                    from,
                    to,
                    depth,
                    reflexive: closure.reflexive.unwrap_or(false),
                });
            }
            Pattern::Rows(rows) => {
                let plan_rows = self.rows(&rows.rows, depth)?;
                if rows.terms.len() != plan_rows.sorts.len() {
                    return sort_error(format!(
                        "A rows pattern of {} columns has {} terms",
                        plan_rows.sorts.len(),
                        rows.terms.len()
                    ));
                }
                let mut slots = Vec::new();
                for (slot, sort) in rows.terms.iter().zip(&plan_rows.sorts) {
                    slots.push(self.var(slot, sort, plan)?);
                }
                plan.atoms.push(Atom::Rows {
                    rows: Box::new(plan_rows),
                    slots,
                });
            }
        }
        Ok(())
    }
}

fn fresh(plan: &mut MatchPlan, sort: &VSort) -> usize {
    plan.vars.push(Var {
        name: String::new(),
        sort: sort.clone(),
    });
    plan.vars.len() - 1
}

// Anonymous slots are variables too, named so no `?` name finds them.
fn bound(plan: &MatchPlan, name: &str) -> Option<usize> {
    match name.starts_with('?') {
        true => plan.vars.iter().position(|var| var.name == name),
        false => None,
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Rows,
    Paths,
    Answer,
}

// countBy's patterns join its input's rows, which the run keeps in `slot`.
fn input_ref(input: &RowsPlan, slot: usize) -> RowsPlan {
    RowsPlan {
        sorts: input.sorts.clone(),
        names: input.names.clone(),
        node: RowsNode::Ref(slot),
    }
}

fn patterns_use(patterns: &[Pattern], name: &str) -> bool {
    let slot_is = |slot: &Slot| match slot {
        Slot::Name(written) => written == name,
        Slot::Word(word) => word.var.as_deref() == Some(name),
    };
    patterns.iter().any(|pattern| match pattern {
        Pattern::Fact(fact) => fact.terms.iter().any(slot_is),
        Pattern::Walk(walk) => slot_is(&walk.source) || slot_is(&walk.node),
        Pattern::Closure(closure) => slot_is(&closure.from) || slot_is(&closure.to),
        Pattern::Rows(rows) => rows.terms.iter().any(slot_is),
    })
}
