use std::sync::{Arc, LazyLock};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::facts::predicates::built_ins;
use crate::facts::{Document, Sort};
use crate::overlay::ordered::Json;
use crate::overlay::types::{Type, TypeError, ValueType, fail, value_type};
use crate::util::i_json::i_json_text;
use crate::util::js::compare_code_units;
use crate::work::{Done, Rule, query_error};

/// A term sort a column holds: `word`, or a sort the spec declares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TermSort {
    Word,
    Sort(usize),
}

#[derive(Clone, Debug)]
pub enum Column {
    /// One sort, or a union of several.
    Term(Vec<TermSort>),
    Value(Type),
}

#[derive(Clone, Debug)]
pub struct SpecSort {
    pub name: String,
    pub local: bool,
}

#[derive(Clone, Debug)]
pub struct SpecPredicate {
    pub name: String,
    pub columns: Vec<Column>,
    pub roles: Vec<String>,
    pub define: bool,
}

#[derive(Clone, Debug)]
pub struct SpecWalk {
    pub name: String,
    pub from: usize,
    pub node: usize,
    pub roots: usize,
    pub step: usize,
    pub replace: Option<usize>,
    pub unresolved: Option<usize>,
    pub incomplete: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct SpecDomain {
    pub walk: usize,
    pub package: usize,
    pub sources: usize,
    pub unreached: Option<usize>,
}

/// A spec of the fact model: sorts, predicates and walks, and what the domain operators read.
#[derive(Clone, Debug)]
pub struct FactSpec {
    pub name: String,
    pub sorts: Vec<SpecSort>,
    pub predicates: Vec<SpecPredicate>,
    pub walks: Vec<SpecWalk>,
    pub domain: Option<SpecDomain>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    name: String,
    #[allow(dead_code)]
    version: u32,
    sorts: Vec<WrittenSort>,
    #[serde(default)]
    types: Option<Json>,
    define: Vec<WrittenPredicate>,
    #[serde(default)]
    state: Vec<WrittenPredicate>,
    walks: serde_json::Map<String, Value>,
    domain: Option<WrittenDomain>,
    #[serde(default)]
    #[allow(dead_code)]
    extensions: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenSort {
    name: String,
    #[serde(default)]
    local: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenPredicate {
    name: String,
    #[allow(dead_code)]
    key: Option<String>,
    columns: Vec<Value>,
    roles: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenWalk {
    from: String,
    roots: String,
    step: String,
    replace: Option<String>,
    unresolved: Option<String>,
    incomplete: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenDomain {
    walk: String,
    package: String,
    sources: String,
    unreached: Option<String>,
}

fn misfit<T>(walk: &str, role: &str) -> Done<T> {
    refused(format!("Walk {walk}'s {role} does not fit it"))
}

fn refused<T>(message: String) -> Done<T> {
    query_error(Rule::Spec, message)
}

static MICRO_SBOM: LazyLock<Arc<FactSpec>> = LazyLock::new(|| {
    let mut spec =
        FactSpec::compile(include_str!("micro-sbom.spec.json")).expect("the MicroSBOM spec");
    for built_in in built_ins() {
        if spec.predicate(&built_in.name).is_some() {
            continue;
        }
        let columns = built_in
            .columns
            .iter()
            .map(|sort| spec.column_of(sort))
            .collect();
        let compiled = spec
            .predicate_of_columns(built_in.name.to_string(), columns, None, false)
            .expect("a built-in fits the MicroSBOM spec");
        spec.predicates.push(compiled);
    }
    Arc::new(spec)
});

impl FactSpec {
    pub fn micro_sbom() -> Arc<FactSpec> {
        MICRO_SBOM.clone()
    }

    /// This spec with the predicates `document`'s host declares.
    pub fn declaring_from(&self, document: &Document) -> Done<FactSpec> {
        let mut spec = self.clone();
        let declared = document.predicates().iter();
        for predicate in declared.filter(|predicate| !predicate.built_in) {
            if spec.predicate(&predicate.name).is_some() {
                return refused(format!(
                    "The document declares {} beside another predicate of that name; give the engine the predicates to read",
                    predicate.name
                ));
            }
            let columns = predicate
                .columns
                .iter()
                .map(|sort| spec.column_of(sort))
                .collect();
            let compiled =
                spec.predicate_of_columns(predicate.name.to_string(), columns, None, false)?;
            spec.predicates.push(compiled);
        }
        Ok(spec)
    }

    /// This spec with a host's predicates, in the writer's declaration form: `[name, entry]`
    /// pairs, a predicate `{context, value?, values?}` stated per graph, or a named type
    /// `{value}`.
    pub fn declaring(&self, declarations: &Value) -> Done<FactSpec> {
        let Some(entries) = declarations.as_array() else {
            return refused("Declarations are a list of [name, entry] pairs".into());
        };
        let mut named = Map::new();
        let mut predicates: Vec<(&str, &Map<String, Value>)> = Vec::new();
        for pair in entries {
            let (Some(name), Some(Value::Object(entry))) =
                (pair.get(0).and_then(Value::as_str), pair.get(1))
            else {
                return refused("A declaration is a [name, entry] pair".into());
            };
            if named.contains_key(name) || predicates.iter().any(|(known, _)| *known == name) {
                return refused(format!("The declarations name {name} twice"));
            }
            match (entry.get("context"), entry.get("value")) {
                (Some(_), _) => predicates.push((name, entry)),
                (None, Some(value)) => {
                    named.insert(name.to_string(), value.clone());
                }
                (None, None) => {
                    return refused(format!("Declaration {name} has neither context nor value"));
                }
            }
        }
        let mut pending = Vec::new();
        let mut types: Map<String, Value> = named
            .iter()
            .map(|(name, value)| (name.clone(), plain_type(value, &mut pending)))
            .collect();
        let mut columns_of = Vec::new();
        for (name, entry) in &predicates {
            let Some(Value::Array(context)) = entry.get("context") else {
                return refused(format!("Predicate {name}'s context is a list of sorts"));
            };
            let values = match (entry.get("value"), entry.get("values")) {
                (Some(value), None) => vec![value.clone()],
                (None, Some(Value::Array(values))) => values.clone(),
                (None, None) => Vec::new(),
                _ => return refused(format!("Predicate {name} has value and values")),
            };
            let mut columns = context.clone();
            for value in values {
                columns.push(plain_type(&value, &mut pending));
            }
            columns_of.push(columns);
        }
        while let Some((name, value)) = pending.pop() {
            let plain = plain_type(&value, &mut pending);
            match types.get(&name) {
                Some(known) if *known != plain => {
                    return refused(format!("The declarations give type {name} twice"));
                }
                Some(_) => {}
                None => {
                    types.insert(name, plain);
                }
            }
        }
        let types = Json::deserialize(&Value::Object(types))
            .map_err(|problem| problem.to_string())
            .or_else(refused)?;
        let mut spec = self.clone();
        for ((name, _), columns) in predicates.into_iter().zip(columns_of) {
            let written = WrittenPredicate {
                name: name.to_string(),
                key: None,
                columns,
                roles: None,
            };
            let compiled = spec.predicate_of(written, false, &types)?;
            spec.predicates.push(compiled);
        }
        Ok(spec)
    }

    pub fn compile(text: &str) -> Done<FactSpec> {
        if let Err(problem) = i_json_text(text.as_bytes()) {
            return refused(format!("The spec is no I-JSON: {problem}"));
        }
        let written: Written = match serde_json::from_str(text) {
            Ok(written) => written,
            Err(problem) => return refused(format!("The spec is not one: {problem}")),
        };
        let types = written.types.unwrap_or(Json::Object(Vec::new()));
        let mut sorts = Vec::new();
        for sort in written.sorts {
            if sort.name == "word" || sorts.iter().any(|known: &SpecSort| known.name == sort.name) {
                return refused(format!("The spec names sort {} twice", sort.name));
            }
            sorts.push(SpecSort {
                name: sort.name,
                local: sort.local,
            });
        }
        let mut spec = FactSpec {
            name: written.name,
            sorts,
            predicates: Vec::new(),
            walks: Vec::new(),
            domain: None,
        };
        for (define, predicate) in written
            .define
            .into_iter()
            .map(|predicate| (true, predicate))
            .chain(
                written
                    .state
                    .into_iter()
                    .map(|predicate| (false, predicate)),
            )
        {
            let compiled = spec.predicate_of(predicate, define, &types)?;
            spec.predicates.push(compiled);
        }
        let mut names: Vec<&String> = written.walks.keys().collect();
        names.sort_by(|x, y| compare_code_units(x, y));
        for name in names {
            let walk: WrittenWalk = match serde_json::from_value(written.walks[name].clone()) {
                Ok(walk) => walk,
                Err(problem) => return refused(format!("Walk {name} is not one: {problem}")),
            };
            let walk = spec.walk_of(name, walk)?;
            spec.walks.push(walk);
        }
        if let Some(domain) = written.domain {
            spec.domain = Some(spec.domain_of(domain)?);
        }
        Ok(spec)
    }

    fn term_sort(&self, name: &str) -> Option<TermSort> {
        match name {
            "word" => Some(TermSort::Word),
            _ => self
                .sorts
                .iter()
                .position(|sort| sort.name == name)
                .map(TermSort::Sort),
        }
    }

    fn predicate_of(
        &self,
        written: WrittenPredicate,
        define: bool,
        types: &Json,
    ) -> Done<SpecPredicate> {
        let name = written.name;
        if self.predicates.iter().any(|known| known.name == name) {
            return refused(format!("The spec names predicate {name} twice"));
        }
        let mut columns = Vec::new();
        for column in &written.columns {
            let names: Vec<&str> = match column {
                Value::String(one) => vec![one],
                Value::Array(union) => match union.iter().map(Value::as_str).collect() {
                    Some(names) => names,
                    None => {
                        return refused(format!(
                            "Predicate {name} has a union of other than sorts"
                        ));
                    }
                },
                Value::Object(_) => {
                    let typed = Json::deserialize(column)
                        .map_err(|problem| problem.to_string())
                        .and_then(|value| {
                            let named =
                                |name: &str, place: &str| named_type(types, name, place, &[]);
                            value_type(&value, &named, &name, true)
                                .map_err(|TypeError(problem)| problem)
                        });
                    match typed {
                        Ok(typed) => columns.push(Column::Value(typed)),
                        Err(problem) => return refused(problem),
                    }
                    continue;
                }
                _ => return refused(format!("Predicate {name} has a column that is none")),
            };
            let union = names
                .iter()
                .map(|sort| self.term_sort(sort))
                .collect::<Option<Vec<TermSort>>>();
            match union {
                Some(union) if !union.is_empty() => {
                    if define
                        && union
                            .iter()
                            .any(|sort| matches!(sort, TermSort::Sort(at) if self.sorts[*at].local))
                    {
                        return refused(format!(
                            "Identifying predicate {name} has a column of a local sort"
                        ));
                    }
                    if matches!(columns.last(), Some(Column::Value(_))) {
                        return refused(format!(
                            "Predicate {name} has a term column after a value column"
                        ));
                    }
                    columns.push(Column::Term(union));
                }
                _ => return refused(format!("Predicate {name} has a column naming no sort")),
            }
        }
        self.predicate_of_columns(name, columns, written.roles, define)
    }

    fn predicate_of_columns(
        &self,
        name: String,
        columns: Vec<Column>,
        roles: Option<Vec<String>>,
        define: bool,
    ) -> Done<SpecPredicate> {
        if columns.is_empty() {
            return refused(format!("Predicate {name} has no columns"));
        }
        let roles = match roles {
            Some(roles) => roles,
            None => self.default_roles(&columns),
        };
        let distinct = roles
            .iter()
            .enumerate()
            .all(|(at, role)| !roles[..at].contains(role));
        if roles.len() != columns.len() || !distinct {
            return refused(format!(
                "Predicate {name} has not one distinct role per column"
            ));
        }
        Ok(SpecPredicate {
            name,
            columns,
            roles,
            define,
        })
    }

    fn default_roles(&self, columns: &[Column]) -> Vec<String> {
        let bases: Vec<String> = columns
            .iter()
            .map(|column| match column {
                Column::Term(union) => self.union_role(union),
                Column::Value(_) => "value".to_string(),
            })
            .collect();
        bases
            .iter()
            .enumerate()
            .map(
                |(at, base)| match bases[..at].iter().filter(|known| *known == base).count() {
                    0 => base.clone(),
                    earlier => format!("{base}{}", earlier + 1),
                },
            )
            .collect()
    }

    fn union_role(&self, union: &[TermSort]) -> String {
        let mut role = String::new();
        for &sort in union {
            let name = self.sort_name(sort);
            let mut letters = name.chars();
            match letters.next() {
                Some(first) if !role.is_empty() => {
                    role.push_str("Or");
                    role.extend(first.to_uppercase());
                    role.push_str(letters.as_str());
                }
                _ => role.push_str(name),
            }
        }
        role
    }

    fn column_of(&self, sort: &Sort) -> Column {
        let named = |name: &str| {
            self.term_sort(name)
                .expect("the spec declares the format's sorts")
        };
        let term = |sort: &Sort| match sort {
            Sort::Dependency => named("dependency"),
            Sort::Group => named("group"),
            Sort::Workspace => named("workspace"),
            Sort::Word => TermSort::Word,
            Sort::Union(_) | Sort::Value(_) => unreachable!("a union holds term sorts"),
        };
        match sort {
            Sort::Union(union) => Column::Term(union.sorts().map(term).collect()),
            Sort::Value(type_) => Column::Value(type_.clone()),
            sort => Column::Term(vec![term(sort)]),
        }
    }

    pub fn sort_name(&self, sort: TermSort) -> &str {
        match sort {
            TermSort::Word => "word",
            TermSort::Sort(at) => &self.sorts[at].name,
        }
    }

    pub fn predicate(&self, name: &str) -> Option<usize> {
        self.predicates
            .iter()
            .position(|predicate| predicate.name == name)
    }

    fn named(&self, walk: &str, role: &str, name: &str) -> Done<usize> {
        match self.predicate(name) {
            Some(at) => Ok(at),
            None => refused(format!(
                "Walk {walk} names {role} {name}, which the spec lacks"
            )),
        }
    }

    // A column of exactly one sort.
    fn single(&self, predicate: usize, column: usize) -> Option<TermSort> {
        match self.predicates[predicate].columns.get(column) {
            Some(Column::Term(union)) if union.len() == 1 => Some(union[0]),
            _ => None,
        }
    }

    fn walk_of(&self, name: &str, written: WrittenWalk) -> Done<SpecWalk> {
        let Some(TermSort::Sort(from)) = self.term_sort(&written.from) else {
            return refused(format!("Walk {name} is from {}, no sort", written.from));
        };
        let roots = self.named(name, "roots", &written.roots)?;
        let step = self.named(name, "step", &written.step)?;
        let node = match (
            self.predicates[roots].columns.len(),
            self.single(roots, 0),
            self.single(roots, 1),
        ) {
            (2, Some(TermSort::Sort(at)), Some(TermSort::Sort(node))) if at == from => node,
            _ => return misfit(name, "roots"),
        };
        if self.predicates[roots].define == self.sorts[from].local {
            return misfit(name, "roots");
        }
        let at_node = Some(TermSort::Sort(node));
        if self.predicates[step].columns.len() != 2
            || self.single(step, 0) != at_node
            || self.single(step, 1) != at_node
            || !self.predicates[step].define
        {
            return misfit(name, "step");
        }
        let replace = match &written.replace {
            Some(replace) => {
                let at = self.named(name, "replace", replace)?;
                let fits = self.predicates[at].columns.len() == 3
                    && self.single(at, 0) == Some(TermSort::Sort(from))
                    && self.single(at, 1) == at_node
                    && self.single(at, 2) == at_node
                    && self.predicates[at].define;
                if !fits {
                    return misfit(name, "replace");
                }
                Some(at)
            }
            None => None,
        };
        let flag = |role: &str, written: &Option<String>| -> Done<Option<usize>> {
            let Some(written) = written else {
                return Ok(None);
            };
            let at = self.named(name, role, written)?;
            let group = self.term_sort("group");
            let fits = match self.predicates[at].columns.as_slice() {
                [Column::Term(union)] => union
                    .iter()
                    .all(|&sort| sort == TermSort::Sort(node) || Some(sort) == group),
                _ => false,
            };
            match fits {
                true => Ok(Some(at)),
                false => misfit(name, role),
            }
        };
        let unresolved = flag("unresolved", &written.unresolved)?;
        let incomplete = flag("incomplete", &written.incomplete)?;
        Ok(SpecWalk {
            name: name.to_string(),
            from,
            node,
            roots,
            step,
            replace,
            unresolved,
            incomplete,
        })
    }

    pub fn walk(&self, name: &str) -> Option<usize> {
        self.walks.iter().position(|walk| walk.name == name)
    }

    fn domain_of(&self, written: WrittenDomain) -> Done<SpecDomain> {
        let misfit = |what: &str| refused(format!("The domain's {what} does not fit"));
        let Some(walk) = self.walk(&written.walk) else {
            return misfit("walk");
        };
        let node = TermSort::Sort(self.walks[walk].node);
        let from = TermSort::Sort(self.walks[walk].from);
        let Some(package) = self.predicate(&written.package) else {
            return misfit("package");
        };
        let fits = self.predicates[package].define
            && self.predicates[package].columns.len() == 2
            && self.single(package, 0) == Some(node)
            && self.single(package, 1) == Some(TermSort::Word);
        if !fits {
            return misfit("package");
        }
        let Some(sources) = self.predicate(&written.sources) else {
            return misfit("sources");
        };
        let terms = self.predicates[sources]
            .columns
            .iter()
            .take_while(|column| matches!(column, Column::Term(_)))
            .count();
        if terms == 0 || self.single(sources, terms - 1) != Some(from) {
            return misfit("sources");
        }
        let unreached = match &written.unreached {
            Some(name) => {
                let Some(at) = self.walk(name) else {
                    return misfit("unreached");
                };
                let fits = TermSort::Sort(self.walks[at].node) == node
                    && self.single(sources, 0) == Some(TermSort::Sort(self.walks[at].from));
                if !fits {
                    return misfit("unreached");
                }
                Some(at)
            }
            None => None,
        };
        Ok(SpecDomain {
            walk,
            package,
            sources,
            unreached,
        })
    }
}

fn named_type(
    types: &Json,
    name: &str,
    place: &str,
    resolving: &[&str],
) -> Result<Type, TypeError> {
    if resolving.contains(&name) {
        return fail(place, &format!("names type {name} within itself"));
    }
    let Some(found) = types.get(name) else {
        return fail(place, &format!("names no type {name}"));
    };
    let mut deeper = resolving.to_vec();
    deeper.push(name);
    let named = |inner: &str, at: &str| named_type(types, inner, at, &deeper);
    Ok(Arc::new(ValueType::Named {
        name: name.to_string(),
        shared: false,
        value: value_type(found, &named, name, true)?,
    }))
}

/// A value type of the writer's form in the spec's: a `{type: ref, name, value?}` as
/// `{ref: name}`, queueing the type it carries.
fn plain_type(value: &Value, carried: &mut Vec<(String, Value)>) -> Value {
    let Value::Object(members) = value else {
        return value.clone();
    };
    if members.get("type").and_then(Value::as_str) == Some("ref")
        && let Some(name) = members.get("name").and_then(Value::as_str)
    {
        if let Some(inner) = members.get("value") {
            carried.push((name.to_string(), inner.clone()));
        }
        let mut plain = Map::new();
        plain.insert("ref".into(), Value::String(name.into()));
        return Value::Object(plain);
    }
    let mut plain = Map::with_capacity(members.len());
    for (key, member) in members {
        let member = match (key.as_str(), member) {
            ("properties" | "alternatives", Value::Object(inner)) => Value::Object(
                inner
                    .iter()
                    .map(|(name, inner)| (name.clone(), plain_type(inner, carried)))
                    .collect(),
            ),
            ("items" | "values", _) => plain_type(member, carried),
            _ => member.clone(),
        };
        plain.insert(key.clone(), member);
    }
    Value::Object(plain)
}
