use serde_json::Value as J;

use crate::facts::build::Builder;
use crate::facts::codec::columns::index;
use crate::facts::codec::columns::{Reading, scalar_json};
use crate::facts::codec::layout::{
    CONTEXTS, context, is_table_kind, is_unit, keys, named_tables, table_key, term_sort,
};
use crate::facts::codec::numbers::{Encoding, Nat, is_numbers, numbers_to_tuples, read_numbers};
use crate::facts::model::{Document, Place, Predicate, PredicateId, Skipped, Sort, TypeId};
use crate::overlay::ordered::Json;
use crate::overlay::types::{Type, ValueType, same_type};
use crate::util::i_json::{text_break, whole};
use crate::util::seeded::HashMap;
use crate::work::{Done, Ticket, Work, error};
use std::cell::RefCell;
use std::rc::Rc;

pub fn read(bytes: &[u8], encoding: Encoding, work: &mut Work) -> Done<Document> {
    let text = text_break(bytes)?;
    let document: J = whole(text, |json| serde::Deserialize::deserialize(json))?;
    let J::Object(members) = &document else {
        return error("A micrograph is a JSON object");
    };
    if members.get("spec").and_then(J::as_str) != Some("micro-sbom") {
        return error("The document's spec is not micro-sbom");
    }
    if members.get("version").and_then(J::as_u64) != Some(1) {
        return error("The document's version is not 1");
    }
    let mut skipped: Vec<Skipped> = Vec::new();
    for key in members.keys() {
        if !["spec", "version", "w", "s", "e", "v", "f", "g"].contains(&key.as_str()) {
            skipped.push(Skipped {
                at: key.as_str().into(),
            });
        }
    }
    let mut builder = Builder::new(work);
    let mut terms = Terms::default();
    if let Some(words) = members.get("w") {
        let J::Array(words) = words else {
            return error("Words are no array");
        };
        for word in words {
            let J::String(text) = word else {
                return error("A word is no string");
            };
            terms.words.push(builder.word(text)?.id());
        }
    }
    let strings: Vec<String> = match members.get("s") {
        None => Vec::new(),
        Some(J::Array(strings)) => strings
            .iter()
            .map(|text| text.as_str().map(str::to_string))
            .collect::<Option<Vec<String>>>()
            .map_or_else(|| error("A pooled string is no string"), Ok)?,
        Some(_) => return error("Strings are no array"),
    };
    let declared = declare(&mut builder, members.get("e"), &mut skipped)?;
    let built_ins: Vec<Predicate> = builder
        .predicates()
        .iter()
        .filter(|predicate| predicate.built_in)
        .cloned()
        .collect();
    let declared_names: Vec<&str> = declared
        .predicates
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    let mut predicate_at: HashMap<(Place, String), PredicateId> = HashMap::default();
    for (at, key) in keys(&built_ins, &declared_names).into_iter().enumerate() {
        let predicate = if at < built_ins.len() {
            Some(at as PredicateId)
        } else {
            declared.predicates[at - built_ins.len()].1
        };
        if let Some(predicate) = predicate {
            let place = builder.predicates()[predicate as usize].place;
            predicate_at.insert((place, key), predicate);
        }
    }
    let declared_types: Vec<(&str, Option<Type>)> = declared
        .types
        .iter()
        .map(|(name, named)| (name.as_str(), named.clone()))
        .collect();
    let named = named_tables(&built_ins, &declared_types);
    let no_tables = serde_json::Map::new();
    let tables = match members.get("v") {
        None => &no_tables,
        Some(J::Object(tables)) => tables,
        Some(_) => return error("Value tables are no object"),
    };
    let ticket = RefCell::new(work.ticket());
    let mut decoded = Tables {
        named: named
            .iter()
            .filter_map(|(key, named)| Some((key.clone(), named.clone()?, None)))
            .collect(),
        interned: HashMap::default(),
        tables,
        strings: &strings,
        encoding,
        ticket: &ticket,
    };
    let named_keys: std::collections::HashSet<&str> = decoded
        .named
        .iter()
        .map(|(named, _, _)| named.as_str())
        .collect();
    let predicate_keys: std::collections::HashSet<&str> =
        predicate_at.keys().map(|(_, key)| key.as_str()).collect();
    for key in tables.keys() {
        let known = named_keys.contains(key.as_str())
            || key
                .split_once('/')
                .is_some_and(|(predicate, _)| predicate_keys.contains(predicate));
        if !known {
            skipped.push(Skipped {
                at: format!("v.{key}").into(),
            });
        }
    }
    if let Some(define) = members.get("f") {
        let J::Object(define) = define else {
            return error("define is no object");
        };
        for (key, relation) in define {
            match predicate_at.get(&(Place::Define, key.clone())) {
                Some(&predicate) => {
                    let rows = decoded.relation(
                        &mut builder,
                        &mut terms,
                        key,
                        predicate,
                        relation,
                        &[],
                    )?;
                    for row in rows {
                        builder.raw(None, predicate, &row)?;
                    }
                }
                None => skipped.push(Skipped {
                    at: format!("f.{key}").into(),
                }),
            }
        }
    }
    if let Some(graphs) = members.get("g") {
        let J::Array(graphs) = graphs else {
            return error("graphs are no array");
        };
        for (at, graph) in graphs.iter().enumerate() {
            let J::Object(graph) = graph else {
                return error("A graph is no object");
            };
            let index = builder.graph().at();
            terms.workspaces.clear();
            let contexts: Vec<&J> = match graph.get(CONTEXTS) {
                None => Vec::new(),
                Some(J::Array(lists)) => lists.iter().collect(),
                Some(_) => return error("contexts are no array"),
            };
            for (key, relation) in graph {
                if key == CONTEXTS {
                    continue;
                }
                match predicate_at.get(&(Place::Graph, key.clone())) {
                    Some(&predicate) => {
                        let rows = decoded.relation(
                            &mut builder,
                            &mut terms,
                            key,
                            predicate,
                            relation,
                            &contexts,
                        )?;
                        for row in rows {
                            builder.raw(Some(index), predicate, &row)?;
                        }
                    }
                    None => skipped.push(Skipped {
                        at: format!("g.{at}.{key}").into(),
                    }),
                }
            }
        }
    }
    drop(decoded);
    drop(ticket);
    let mut document = builder.finish(work)?;
    document.skipped = skipped;
    Ok(document)
}

struct Declared {
    predicates: Vec<(String, Option<PredicateId>)>,
    types: Vec<(String, Option<Type>)>,
}

fn declare(
    builder: &mut Builder,
    declarations: Option<&J>,
    skipped: &mut Vec<Skipped>,
) -> Done<Declared> {
    let Some(declarations) = declarations else {
        return Ok(Declared {
            predicates: Vec::new(),
            types: Vec::new(),
        });
    };
    let J::Array(declarations) = declarations else {
        return error("Declarations are no array");
    };
    let mut types: Vec<Option<TypeId>> = vec![None; declarations.len()];
    let mut done = vec![false; declarations.len()];
    let mut predicates: Vec<Option<(String, Option<PredicateId>)>> = vec![None; declarations.len()];
    loop {
        let mut progressed = false;
        for (at, declaration) in declarations.iter().enumerate() {
            if done[at] {
                continue;
            }
            let J::Object(members) = declaration else {
                return error(format!("Declaration {at} is no object"));
            };
            let Some(name) = members.get("n").and_then(J::as_str) else {
                return error(format!("Declaration {at} has no name"));
            };
            let uses: Vec<usize> = match members.get("u") {
                None => Vec::new(),
                Some(J::Array(uses)) => uses
                    .iter()
                    .map(|used| used.as_u64().map(|used| used as usize))
                    .collect::<Option<Vec<usize>>>()
                    .map_or_else(
                        || error(format!("Declaration {at}'s uses are no indices")),
                        Ok,
                    )?,
                Some(_) => return error(format!("Declaration {at}'s uses are no array")),
            };
            if uses.iter().any(|&used| used >= declarations.len()) {
                return error(format!("Declaration {at} uses one out of range"));
            }
            if uses.iter().any(|&used| !done[used]) {
                continue;
            }
            let Some(used): Option<Vec<TypeId>> = uses.iter().map(|&used| types[used]).collect()
            else {
                if members.contains_key("c") {
                    predicates[at] = Some((name.to_string(), None));
                }
                skipped.push(Skipped {
                    at: format!("e.{at}").into(),
                });
                done[at] = true;
                progressed = true;
                continue;
            };
            if let Some(value) = members.get("v") {
                let id = builder.declare_type(name, value, &used)?;
                types[at] = Some(id);
            } else if let Some(columns) = members.get("c") {
                let J::Array(columns) = columns else {
                    return error(format!("Declaration {at}'s columns are no array"));
                };
                let mut sorts = Vec::with_capacity(columns.len());
                let mut known = true;
                for column in columns {
                    let ordered: Json = serde_json::from_value(column.clone())
                        .map_err(|problem| crate::work::Fail::Error(problem.to_string()))?;
                    match term_sort(&ordered) {
                        Some(sort) => sorts.push(sort),
                        None if column.is_object() => {
                            sorts.push(Sort::Value(builder.compile(column, name, &used)?))
                        }
                        None => known = false,
                    }
                }
                if known {
                    predicates[at] =
                        Some((name.to_string(), Some(builder.declare_sorts(name, sorts)?)));
                } else {
                    predicates[at] = Some((name.to_string(), None));
                    skipped.push(Skipped {
                        at: format!("e.{at}").into(),
                    });
                }
            } else {
                skipped.push(Skipped {
                    at: format!("e.{at}").into(),
                });
            }
            done[at] = true;
            progressed = true;
        }
        if done.iter().all(|&done| done) {
            break;
        }
        if !progressed {
            return error("Declarations use each other in a cycle");
        }
    }
    let mut declared = Declared {
        predicates: predicates.into_iter().flatten().collect(),
        types: Vec::new(),
    };
    for (at, declaration) in declarations.iter().enumerate() {
        if let Some(name) = declaration.get("n").and_then(J::as_str)
            && declaration.get("v").is_some()
        {
            declared.types.push((
                name.to_string(),
                types[at].map(|type_id| builder.named_type(type_id)),
            ));
        }
    }
    Ok(declared)
}

struct Tables<'a> {
    named: Vec<(String, Type, Option<Vec<J>>)>,
    interned: HashMap<String, Rc<[u32]>>,
    tables: &'a serde_json::Map<String, J>,
    strings: &'a [String],
    encoding: Encoding,
    ticket: &'a RefCell<Ticket>,
}

/// Nodes and workspaces renumbered densely, so a huge number in a file costs nothing.
#[derive(Default)]
struct Terms {
    words: Vec<u32>,
    dependencies: HashMap<Nat, u32>,
    groups: HashMap<Nat, u32>,
    workspaces: HashMap<Nat, u32>,
}

impl Terms {
    fn term(&mut self, sort: &Sort, number: Nat) -> Done<u32> {
        let dense = |seen: &mut HashMap<Nat, u32>, number: Nat| -> u32 {
            let next = seen.len() as u32;
            *seen.entry(number).or_insert(next)
        };
        Ok(match sort {
            Sort::Word => match self.words.get(index(number)) {
                Some(&word) => word,
                None => return error("A word index is out of range"),
            },
            Sort::Dependency => dense(&mut self.dependencies, number),
            Sort::Group => dense(&mut self.groups, number),
            Sort::Node if number.is_multiple_of(2) => 2 * dense(&mut self.dependencies, number / 2),
            Sort::Node => 2 * dense(&mut self.groups, number / 2) + 1,
            Sort::Workspace => dense(&mut self.workspaces, number),
            Sort::Value(_) => unreachable!("a term's sort"),
        })
    }
}

impl Tables<'_> {
    fn named_items(&mut self, value_type: &Type) -> Done<&[J]> {
        let Some(at) = self
            .named
            .iter()
            .position(|(_, known, _)| same_type(known, value_type))
        else {
            return error("A value names a type with no table");
        };
        if self.named[at].2.is_none() {
            let (key, value_type) = (self.named[at].0.clone(), self.named[at].1.clone());
            let items = self.decode(&key, &value_type)?;
            self.named[at].2 = Some(items);
        }
        Ok(self.named[at].2.as_deref().expect("decoded"))
    }

    fn decode(&mut self, key: &str, value_type: &Type) -> Done<Vec<J>> {
        let tables = self.tables;
        let Some(column) = tables.get(key) else {
            return error(format!("No value table {key}"));
        };
        self.column(value_type, column, None)
    }

    fn column(&mut self, value_type: &Type, column: &J, count: Option<usize>) -> Done<Vec<J>> {
        let (strings, encoding, ticket) = (self.strings, self.encoding, self.ticket);
        let mut item = |named: &Type, code: Nat| -> Done<J> {
            let items = self.named_items(named)?;
            items
                .get(index(code))
                .cloned()
                .map_or_else(|| error("A code is out of its table's range"), Ok)
        };
        let mut reading = Reading {
            encoding,
            strings,
            ticket,
            item: &mut item,
        };
        reading.column(value_type, column, count, true)
    }

    fn table_ids(
        &mut self,
        builder: &mut Builder,
        key: &str,
        column: usize,
        value_columns: usize,
        value_type: &Type,
    ) -> Done<Rc<[u32]>> {
        let named = matches!(&**value_type, ValueType::Named { .. });
        let key = if named {
            match self
                .named
                .iter()
                .find(|(_, known, _)| same_type(known, value_type))
            {
                Some((key, _, _)) => key.clone(),
                None => return error("A value names a type with no table"),
            }
        } else {
            table_key(key, column, value_columns)
        };
        if let Some(ids) = self.interned.get(&key) {
            return Ok(ids.clone());
        }
        let items = if named {
            self.named_items(value_type)?.to_vec()
        } else {
            self.decode(&key, value_type)?
        };
        let ids: Rc<[u32]> = items
            .iter()
            .map(|item| builder.values_mut().json(item))
            .collect();
        self.interned.insert(key, ids.clone());
        Ok(ids)
    }

    /// A relation's facts as provisional rows; values interned in the builder.
    fn relation(
        &mut self,
        builder: &mut Builder,
        terms: &mut Terms,
        key: &str,
        predicate: PredicateId,
        relation: &J,
        contexts: &[&J],
    ) -> Done<Vec<Vec<u32>>> {
        let declared = builder.predicates()[predicate as usize].clone();
        let (list, numbers, inline): (Option<usize>, &J, &[J]) =
            if is_numbers(relation, self.encoding) {
                (None, relation, &[])
            } else {
                match relation {
                    J::Array(parts) if parts.len() >= 2 && parts[0].is_u64() => (
                        parts[0].as_u64().map(|list| list as usize),
                        &parts[1],
                        &parts[2..],
                    ),
                    J::Array(parts) if !parts.is_empty() => (None, &parts[0], &parts[1..]),
                    _ => return error(format!("{} is not in a relation's form", declared.name)),
                }
            };
        let value_columns: Vec<usize> = declared
            .columns
            .iter()
            .enumerate()
            .filter(|(_, sort)| matches!(sort, Sort::Value(_)))
            .map(|(column, _)| column)
            .collect();
        if !inline.is_empty() && inline.len() != value_columns.len() {
            return error(format!(
                "{} has {} columns in place, not one per value column",
                declared.name,
                inline.len()
            ));
        }
        let in_place = |column: usize| -> Option<&J> {
            let slot = value_columns.iter().position(|&value| value == column)?;
            inline.get(slot).filter(|entry| entry.as_str() != Some(""))
        };
        if value_columns.iter().any(|&column| {
            matches!(&declared.columns[column], Sort::Value(value_type) if is_unit(value_type))
                && in_place(column).is_some()
        }) {
            return error(format!("{} places a unit column", declared.name));
        }
        let context_sorts: &[Sort] = if list.is_some() {
            context(&declared)
        } else {
            &[]
        };
        let context_width = context_sorts.len();
        let in_numbers: Vec<usize> = (context_width..declared.columns.len())
            .filter(|&column| match &declared.columns[column] {
                Sort::Value(value_type) => !is_unit(value_type) && in_place(column).is_none(),
                _ => true,
            })
            .collect();
        let width = usize::from(list.is_some()) + in_numbers.len();
        let numbers = read_numbers(numbers, self.encoding, &mut self.ticket.borrow_mut())?;
        let mut tuples = if width == 0 && numbers.is_empty() {
            Vec::new()
        } else {
            numbers_to_tuples(&numbers, width, self.encoding)?
        };
        let mut placed: Vec<(usize, Vec<u32>)> = Vec::new();
        for &column in &value_columns {
            if let (Some(entry), Sort::Value(value_type)) =
                (in_place(column), &declared.columns[column])
            {
                let count = (width > 0).then_some(tuples.len());
                let ids = self
                    .column(value_type, entry, count)?
                    .iter()
                    .map(|value| builder.values_mut().json(value))
                    .collect();
                placed.push((column, ids));
            }
        }
        if width == 0 {
            let count = placed.first().map_or(1, |(_, ids)| ids.len());
            tuples = vec![Vec::new(); count];
        }
        if placed.iter().any(|(_, ids)| ids.len() != tuples.len()) {
            return error(format!(
                "{}'s columns in place are not one value per fact",
                declared.name
            ));
        }
        let context_rows: Option<Vec<Vec<Nat>>> = match list {
            None => None,
            Some(list) => {
                let Some(text) = contexts.get(list) else {
                    return error(format!(
                        "{} names a contexts list out of range",
                        declared.name
                    ));
                };
                Some(numbers_to_tuples(
                    &read_numbers(text, self.encoding, &mut self.ticket.borrow_mut())?,
                    context_width,
                    self.encoding,
                )?)
            }
        };
        let mut tables: HashMap<usize, Rc<[u32]>> = HashMap::default();
        for (column, sort) in declared.columns.iter().enumerate() {
            let Sort::Value(value_type) = sort else {
                continue;
            };
            if is_unit(value_type) {
                let unit = if matches!(value_type.named(), ValueType::True) {
                    J::Bool(true)
                } else {
                    J::Null
                };
                tables.insert(column, Rc::from([builder.values_mut().json(&unit)]));
            } else if in_numbers.contains(&column) && is_table_kind(value_type, true) {
                let ids = self.table_ids(builder, key, column, value_columns.len(), value_type)?;
                tables.insert(column, ids);
            }
        }
        let mut rows = Vec::with_capacity(tuples.len());
        for (at, tuple) in tuples.iter().enumerate() {
            let mut row = Vec::with_capacity(declared.columns.len());
            let mut numbers = tuple.iter();
            if let Some(context_rows) = &context_rows {
                let position = index(*numbers.next().expect("a position"));
                let Some(context) = context_rows.get(position) else {
                    return error(format!("{} names a context out of range", declared.name));
                };
                for (sort, &number) in context_sorts.iter().zip(context) {
                    row.push(terms.term(sort, number)?);
                }
            }
            for column in context_width..declared.columns.len() {
                let sort = &declared.columns[column];
                let number = match sort {
                    Sort::Value(value_type) => {
                        if is_unit(value_type) {
                            tables[&column][0]
                        } else if let Some((_, ids)) =
                            placed.iter().find(|(placed, _)| *placed == column)
                        {
                            ids[at]
                        } else {
                            let code = *numbers.next().expect("a code");
                            match tables.get(&column) {
                                Some(ids) => *ids.get(index(code)).map_or_else(
                                    || error("A code is out of its table's range"),
                                    Ok,
                                )?,
                                None => builder.values_mut().json(&scalar_json(value_type, code)?),
                            }
                        }
                    }
                    sort => terms.term(sort, *numbers.next().expect("a term"))?,
                };
                row.push(number);
            }
            rows.push(row);
        }
        Ok(rows)
    }
}
