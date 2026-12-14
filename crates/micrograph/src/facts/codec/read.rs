use serde_json::Value as J;

use crate::facts::build::Builder;
use crate::facts::codec::columns::index;
use crate::facts::codec::columns::{Reading, scalar_id};
use crate::facts::codec::layout::{
    CONTEXTS, context, define_key, is_table_kind, is_unit, keys, listed_context, named_tables,
    same_context, table_key, term_sort,
};
use crate::facts::codec::numbers::{Nat, numbers_to_tuples, read_marked};
use crate::facts::codec::positions::{Universe, Universes, positional};
use crate::facts::cover::{Flat, Reach, children};
use crate::facts::model::{
    Document, Place, Predicate, PredicateId, Skipped, Sort, Stored, TypeId, ValueId,
};
use crate::facts::predicates::{
    DEPENDS_ON, DIRECT, GROUP, MODULE, PACKAGE, REPLACED, UNREACHED, structural,
};
use crate::facts::value::{EXACT, Values};
use crate::overlay::ordered::Json;
use crate::overlay::types::{Type, ValueType, same_type};
use crate::util::i_json::{text_break, whole};
use crate::util::seeded::HashMap;
use crate::work::{Done, Ticket, Work, error};
use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::rc::Rc;

pub fn read(bytes: &[u8], work: &mut Work) -> Done<Document> {
    let text = mark_exact(text_break(bytes)?);
    let document: J = whole(&text, |json| serde::Deserialize::deserialize(json))?;
    let J::Object(mut members) = document else {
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
    if let Some(words) = members.remove("w") {
        let J::Array(words) = words else {
            return error("Words are no array");
        };
        for word in words {
            let J::String(text) = word else {
                return error("A word is no string");
            };
            terms.words.push(builder.word(&text)?.id());
        }
    }
    let strings: Vec<String> = match members.remove("s") {
        None => Vec::new(),
        Some(J::Array(strings)) => strings
            .into_iter()
            .map(|text| match text {
                J::String(text) => Some(text),
                _ => None,
            })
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
    let tables = match members.remove("v") {
        None => serde_json::Map::new(),
        Some(J::Object(tables)) => tables,
        Some(_) => return error("Value tables are no object"),
    };
    let tables = &tables;
    let ticket = RefCell::new(work.ticket());
    let skipped = RefCell::new(skipped);
    let mut decoded = Tables {
        named: named
            .iter()
            .filter_map(|(key, named)| {
                Some(Named {
                    key: key.clone(),
                    value_type: named.clone()?,
                    ids: None,
                })
            })
            .collect(),
        interned: HashMap::default(),
        tables,
        strings: &strings,
        ticket: &ticket,
        kept: work.ticket(),
        skipped: &skipped,
    };
    let named_keys: std::collections::HashSet<&str> = decoded
        .named
        .iter()
        .map(|named| named.key.as_str())
        .collect();
    let predicate_keys: std::collections::HashSet<&str> =
        predicate_at.keys().map(|(_, key)| key.as_str()).collect();
    for key in tables.keys() {
        let known = named_keys.contains(key.as_str())
            || key
                .split_once('/')
                .is_some_and(|(predicate, _)| predicate_keys.contains(predicate));
        if !known {
            skipped.borrow_mut().push(Skipped {
                at: format!("v.{key}").into(),
            });
        }
    }
    let mut positions = Positions::default();
    if let Some(define) = members.remove("f") {
        let J::Object(define) = define else {
            return error("define is no object");
        };
        let ordered = order_dependencies(&define, &mut terms, &mut ticket.borrow_mut())?;
        for (key, relation) in define {
            let relation = &relation;
            let key = &key;
            match predicate_at.get(&(Place::Define, key.clone())) {
                Some(&predicate) => {
                    let rows = decoded.relation(
                        &mut builder,
                        &mut terms,
                        key,
                        predicate,
                        relation,
                        Scope {
                            lists: &mut Lists::new(Vec::new(), work.ticket()),
                            positions: None,
                            work,
                            path: format!("f.{key}"),
                        },
                    )?;
                    let width = builder.predicates()[predicate as usize].columns.len();
                    for row in rows.chunks_exact(width) {
                        builder.raw(None, predicate, row)?;
                    }
                    ticket.borrow_mut().release(size_of_val(rows.as_slice()));
                }
                None => skipped.borrow_mut().push(Skipped {
                    at: format!("f.{key}").into(),
                }),
            }
        }
        positions.ordered = ordered == terms.dependencies.len();
    }
    if let Some(graphs) = members.remove("g") {
        let J::Array(graphs) = graphs else {
            return error("graphs are no array");
        };
        for (at, graph) in graphs.into_iter().enumerate() {
            let J::Object(mut graph) = graph else {
                return error("A graph is no object");
            };
            let index = builder.graph().at();
            terms.workspaces.clear();
            let lists = match graph.remove(CONTEXTS) {
                None => Vec::new(),
                Some(J::Array(lists)) => lists,
                Some(_) => return error("contexts are no array"),
            };
            let mut lists = Lists::new(lists, work.ticket());
            let mut relations: Vec<(String, Option<PredicateId>, J)> = graph
                .into_iter()
                .map(|(key, relation)| {
                    let predicate = predicate_at.get(&(Place::Graph, key.clone())).copied();
                    (key, predicate, relation)
                })
                .collect();
            relations.sort_by_key(|(_, predicate, _)| !predicate.is_some_and(structural));
            let mut groups = Stored::default();
            let mut unreached = Stored::default();
            let mut started = false;
            for (key, predicate, relation) in relations {
                let Some(predicate) = predicate else {
                    skipped.borrow_mut().push(Skipped {
                        at: format!("g.{at}.{key}").into(),
                    });
                    continue;
                };
                let spec = structural(predicate);
                if !spec && !started {
                    positions.graph(std::mem::take(&mut groups), std::mem::take(&mut unreached));
                    started = true;
                }
                let rows = decoded.relation(
                    &mut builder,
                    &mut terms,
                    &key,
                    predicate,
                    &relation,
                    Scope {
                        lists: &mut lists,
                        positions: (!spec).then_some(&mut positions),
                        work,
                        path: format!("g.{at}.{key}"),
                    },
                )?;
                let width = builder.predicates()[predicate as usize].columns.len();
                for row in rows.chunks_exact(width) {
                    builder.raw(Some(index), predicate, row)?;
                }
                ticket.borrow_mut().release(size_of_val(rows.as_slice()));
                match predicate {
                    GROUP => groups = Stored::from_rows(width, rows),
                    UNREACHED => unreached = Stored::from_rows(width, rows),
                    _ => {}
                }
            }
        }
    }
    positions.restore(&mut builder);
    drop(decoded);
    drop(terms);
    drop(ticket);
    let mut document = builder.finish(work)?;
    document.skipped = skipped.into_inner();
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
    let mut parsed: Vec<(&serde_json::Map<String, J>, &str, Vec<usize>)> =
        Vec::with_capacity(declarations.len());
    for (at, declaration) in declarations.iter().enumerate() {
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
        parsed.push((members, name, uses));
    }
    let mut waiting: Vec<usize> = parsed.iter().map(|(_, _, uses)| uses.len()).collect();
    let mut users: Vec<Vec<usize>> = vec![Vec::new(); parsed.len()];
    for (at, (_, _, uses)) in parsed.iter().enumerate() {
        for &used in uses {
            users[used].push(at);
        }
    }
    // In the order repeated passes over the file would settle them.
    let mut pass: BinaryHeap<Reverse<usize>> = (0..parsed.len())
        .filter(|&at| waiting[at] == 0)
        .map(Reverse)
        .collect();
    let mut next_pass: BinaryHeap<Reverse<usize>> = BinaryHeap::new();
    let mut settled = 0;
    let mut types: Vec<Option<TypeId>> = vec![None; declarations.len()];
    let mut predicates: Vec<Option<(String, Option<PredicateId>)>> = vec![None; declarations.len()];
    loop {
        let Some(Reverse(at)) = pass.pop() else {
            if next_pass.is_empty() {
                break;
            }
            std::mem::swap(&mut pass, &mut next_pass);
            continue;
        };
        settled += 1;
        for &user in &users[at] {
            waiting[user] -= 1;
            if waiting[user] == 0 {
                match user > at {
                    true => pass.push(Reverse(user)),
                    false => next_pass.push(Reverse(user)),
                }
            }
        }
        let (members, name, uses) = &parsed[at];
        let name = *name;
        let whole = || Skipped {
            at: format!("e.{at}").into(),
        };
        let Some(used): Option<Vec<TypeId>> = uses.iter().map(|&used| types[used]).collect() else {
            if members.contains_key("c") {
                predicates[at] = Some((name.to_string(), None));
            }
            skipped.push(whole());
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
                skipped.push(whole());
                continue;
            }
        } else {
            skipped.push(whole());
            continue;
        }
        for member in members.keys() {
            if !["n", "u", "v", "c"].contains(&member.as_str()) {
                skipped.push(Skipped {
                    at: format!("e.{at}.{member}").into(),
                });
            }
        }
    }
    if settled < parsed.len() {
        return error("Declarations use each other in a cycle");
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

struct Named {
    key: String,
    value_type: Type,
    ids: Option<Rc<[u32]>>,
}

struct Tables<'a> {
    named: Vec<Named>,
    interned: HashMap<String, Rc<[u32]>>,
    tables: &'a serde_json::Map<String, J>,
    strings: &'a [String],
    ticket: &'a RefCell<Ticket>,
    kept: Ticket,
    skipped: &'a RefCell<Vec<Skipped>>,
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
            Sort::Union(union) => {
                let (sort, number) = union.split(number);
                let number = self.term(sort, number)?;
                let joined = union
                    .join(sort, Nat::from(number))
                    .expect("a sort of the union");
                match u32::try_from(joined) {
                    Ok(joined) => joined,
                    Err(_) => return error("A union term is out of range"),
                }
            }
            Sort::Workspace => dense(&mut self.workspaces, number),
            Sort::Value(_) => unreachable!("a term's sort"),
        })
    }
}

impl Tables<'_> {
    fn named_ids(&mut self, values: &mut Values, value_type: &Type) -> Done<Rc<[u32]>> {
        let Some(at) = self
            .named
            .iter()
            .position(|named| same_type(&named.value_type, value_type))
        else {
            return error("A value names a type with no table");
        };
        if let Some(ids) = &self.named[at].ids {
            return Ok(ids.clone());
        }
        let (key, value_type) = (
            self.named[at].key.clone(),
            self.named[at].value_type.clone(),
        );
        let ids: Rc<[u32]> = self.decode(values, &key, &value_type)?.into();
        self.kept.add(size_of_val(&*ids))?;
        self.named[at].ids = Some(ids.clone());
        Ok(ids)
    }

    fn decode(&mut self, values: &mut Values, key: &str, value_type: &Type) -> Done<Vec<ValueId>> {
        let tables = self.tables;
        let Some(column) = tables.get(key) else {
            return error(format!("No value table {key}"));
        };
        self.column(values, value_type, column, None, format!("v.{key}"))
    }

    fn column(
        &mut self,
        values: &mut Values,
        value_type: &Type,
        column: &J,
        count: Option<usize>,
        path: String,
    ) -> Done<Vec<ValueId>> {
        let (strings, ticket, skipped) = (self.strings, self.ticket, self.skipped);
        let mut item = |values: &mut Values, named: &Type, code: Nat| -> Done<ValueId> {
            let ids = self.named_ids(values, named)?;
            ids.get(index(code))
                .copied()
                .map_or_else(|| error("A code is out of its table's range"), Ok)
        };
        let mut reading = Reading {
            values,
            strings,
            ticket,
            item: &mut item,
            path,
            skipped: Some(skipped),
        };
        reading.column(value_type, column, count, true)
    }

    fn table_ids(
        &mut self,
        values: &mut Values,
        key: &str,
        column: usize,
        value_columns: usize,
        value_type: &Type,
    ) -> Done<Rc<[u32]>> {
        if matches!(&**value_type, ValueType::Named { .. }) {
            return self.named_ids(values, value_type);
        }
        let key = table_key(key, column, value_columns);
        if let Some(ids) = self.interned.get(&key) {
            return Ok(ids.clone());
        }
        let ids: Rc<[u32]> = self.decode(values, &key, value_type)?.into();
        self.kept.add(size_of_val(&*ids))?;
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
        scope: Scope,
    ) -> Done<Vec<u32>> {
        let Scope {
            lists,
            mut positions,
            work,
            path,
        } = scope;
        let charged = self.ticket.borrow().bytes();
        let declared = builder.predicates()[predicate as usize].clone();
        let (list, numbers, inline): (Option<usize>, &J, &[J]) = if relation.is_string() {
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
        let context_sorts: &[Sort] = match list {
            Some(_) => match listed_context(&declared) {
                Some(context) => context,
                None => return error(format!("{} has no context to list", declared.name)),
            },
            None => &[],
        };
        let context_width = context_sorts.len();
        let in_numbers: Vec<usize> = (context_width..declared.columns.len())
            .filter(|&column| match &declared.columns[column] {
                Sort::Value(value_type) => !is_unit(value_type) && in_place(column).is_none(),
                _ => true,
            })
            .collect();
        let width = usize::from(list.is_some()) + in_numbers.len();
        let context_rows: Option<Rc<[u32]>> = match list {
            None => None,
            Some(list) => Some(
                self.list(
                    builder,
                    terms,
                    lists,
                    list,
                    context_sorts,
                    positions
                        .as_deref_mut()
                        .map(|positions| (positions, &mut *work)),
                )?,
            ),
        };
        let (marked, mut tuples) = read_marked(numbers, &mut self.ticket.borrow_mut())?;
        let mut count = numbers_to_tuples(&mut tuples, width)?;
        let mut placed: Vec<(usize, Vec<u32>)> = Vec::new();
        let first_inline = 1 + usize::from(list.is_some());
        for (slot, &column) in value_columns.iter().enumerate() {
            if let (Some(entry), Sort::Value(value_type)) =
                (in_place(column), &declared.columns[column])
            {
                let count = (width > 0).then_some(count);
                let path = format!("{path}.{}", first_inline + slot);
                let ids = self.column(builder.values_mut(), value_type, entry, count, path)?;
                placed.push((column, ids));
            }
        }
        if width == 0 {
            count = placed.first().map_or(1, |(_, ids)| ids.len());
        }
        if placed.iter().any(|(_, ids)| ids.len() != count) {
            return error(format!(
                "{}'s columns in place are not one value per fact",
                declared.name
            ));
        }
        let numbers_positional = match list {
            Some(_) if marked => return error("Positions where none can be"),
            Some(_) => None,
            None => positional_in(marked, context(&declared), positions.is_some())?,
        };
        let mut universes = match (positions, numbers_positional) {
            (Some(positions), Some(_)) => Some(positions.universes(builder, terms, work)),
            _ => None,
        };
        let mut tables: Vec<Option<Rc<[u32]>>> = vec![None; declared.columns.len()];
        for (column, sort) in declared.columns.iter().enumerate() {
            let Sort::Value(value_type) = sort else {
                continue;
            };
            if is_unit(value_type) {
                let unit = if matches!(value_type.named(), ValueType::True) {
                    builder.values_mut().boolean(true)
                } else {
                    builder.values_mut().null()
                };
                tables[column] = Some(Rc::from([unit]));
            } else if in_numbers.contains(&column) && is_table_kind(value_type, true) {
                let ids = self.table_ids(
                    builder.values_mut(),
                    key,
                    column,
                    value_columns.len(),
                    value_type,
                )?;
                tables[column] = Some(ids);
            }
        }
        let mut placed_at: Vec<Option<usize>> = vec![None; declared.columns.len()];
        for (slot, (column, _)) in placed.iter().enumerate() {
            placed_at[*column] = Some(slot);
        }
        let cells = count.checked_mul(declared.columns.len());
        let mut rows = held(self.ticket, cells.unwrap_or(usize::MAX))?;
        for at in 0..count {
            let start = rows.len();
            let mut numbers = (0..width).map(|column| tuples[column * count + at]);
            if let Some(context_rows) = &context_rows {
                let position = index(numbers.next().expect("a position"));
                let Some(context) = context_rows.chunks_exact(context_width).nth(position) else {
                    return error(format!("{} names a context out of range", declared.name));
                };
                rows.extend_from_slice(context);
            }
            for column in context_width..declared.columns.len() {
                let sort = &declared.columns[column];
                let number = match sort {
                    Sort::Value(value_type) => {
                        if let Some(slot) = placed_at[column] {
                            placed[slot].1[at]
                        } else if is_unit(value_type) {
                            tables[column].as_ref().expect("a unit")[0]
                        } else {
                            let code = numbers.next().expect("a code");
                            match &tables[column] {
                                Some(ids) => *ids.get(index(code)).map_or_else(
                                    || error("A code is out of its table's range"),
                                    Ok,
                                )?,
                                None => scalar_id(builder.values_mut(), value_type, code)?,
                            }
                        }
                    }
                    sort => {
                        let number = numbers.next().expect("a term");
                        let tuple = &rows[start..];
                        let universes = universes.as_deref_mut().map(|held| (held, &mut *work));
                        let at = (column, numbers_positional);
                        term(terms, universes, tuple, sort, number, at)?
                    }
                };
                rows.push(number);
            }
        }
        drop(tuples);
        self.ticket
            .borrow_mut()
            .shrink(charged + size_of_val(rows.as_slice()));
        Ok(rows)
    }

    /// Contexts list `at` as rows of terms, decoded once per graph.
    fn list(
        &mut self,
        builder: &mut Builder,
        terms: &mut Terms,
        lists: &mut Lists,
        at: usize,
        sorts: &[Sort],
        positions: Option<(&mut Positions, &mut Work)>,
    ) -> Done<Rc<[u32]>> {
        let Some(text) = lists.texts.get(at) else {
            return error("A contexts list is out of range");
        };
        if let Some((known, rows)) = &lists.decoded[at] {
            if !same_context(known, sorts) {
                return error("A contexts list serves two signatures");
            }
            return Ok(rows.clone());
        }
        let charged = self.ticket.borrow().bytes();
        let (marked, mut numbers) = read_marked(text, &mut self.ticket.borrow_mut())?;
        let count = numbers_to_tuples(&mut numbers, sorts.len())?;
        let positional = positional_in(marked, sorts, positions.is_some())?;
        let mut universes = match (positions, positional) {
            (Some((positions, work)), Some(_)) => {
                Some((positions.universes(builder, terms, work), work))
            }
            _ => None,
        };
        let mut rows = Vec::with_capacity(count * sorts.len());
        for tuple in 0..count {
            let start = rows.len();
            for (column, sort) in sorts.iter().enumerate() {
                let number = numbers[column * count + tuple];
                let universes = universes
                    .as_mut()
                    .map(|(held, work)| (&mut **held, &mut **work));
                let found = term(
                    terms,
                    universes,
                    &rows[start..],
                    sort,
                    number,
                    (column, positional),
                )?;
                rows.push(found);
            }
        }
        drop(numbers);
        self.ticket.borrow_mut().shrink(charged);
        lists.ticket.add(size_of_val(rows.as_slice()))?;
        let rows: Rc<[u32]> = rows.into();
        lists.decoded[at] = Some((sorts.to_vec(), rows.clone()));
        Ok(rows)
    }
}

/// A graph's contexts lists, each decoded when a relation first names it.
struct Lists {
    texts: Vec<J>,
    decoded: Vec<Option<Decoded>>,
    ticket: Ticket,
}

impl Lists {
    fn new(texts: Vec<J>, ticket: Ticket) -> Lists {
        Lists {
            decoded: vec![None; texts.len()],
            texts,
            ticket,
        }
    }
}

fn held(ticket: &RefCell<Ticket>, len: usize) -> Done<Vec<u32>> {
    let Some(bytes) = len.checked_mul(size_of::<u32>()) else {
        return error("Rows are past what memory holds");
    };
    ticket.borrow_mut().add(bytes)?;
    let mut rows = Vec::new();
    if rows.try_reserve_exact(len).is_err() {
        return error("Rows are past what memory holds");
    }
    Ok(rows)
}

type Decoded = (Vec<Sort>, Rc<[u32]>);

struct Scope<'s> {
    lists: &'s mut Lists,
    positions: Option<&'s mut Positions>,
    work: &'s mut Work,
    path: String,
}

/// The positional column of leading `sorts` where numbers are marked as positions.
fn positional_in(marked: bool, sorts: &[Sort], held: bool) -> Done<Option<(usize, Universe)>> {
    if !marked {
        return Ok(None);
    }
    match positional(sorts) {
        Some(found) if held => Ok(Some(found)),
        _ => error("Positions where none can be"),
    }
}

/// Term `number` of column `at.0`, a position where `at.1` makes that column positional.
fn term(
    terms: &mut Terms,
    universes: Option<(&mut Universes<Flat>, &mut Work)>,
    tuple: &[u32],
    sort: &Sort,
    number: Nat,
    at: (usize, Option<(usize, Universe)>),
) -> Done<u32> {
    match (at, universes) {
        ((column, Some((positional, universe))), Some((universes, work)))
            if column == positional =>
        {
            universes
                .of(universe, tuple, work)?
                .get(index(number))
                .copied()
                .map_or_else(|| error("A position is out of its universe"), Ok)
        }
        _ => terms.term(sort, number),
    }
}

/// The universes positions index, made from `define` when a graph first holds positions.
#[derive(Default)]
struct Positions {
    universes: Option<Universes<Flat>>,
    pending: Option<(Stored, Stored)>,
    /// Whether `define`'s dependencies are numbered in file order.
    ordered: bool,
}

fn sort_rows<const W: usize>(rows: &mut [[u32; W]]) {
    if !rows.is_sorted() {
        rows.sort_unstable();
    }
}

/// `text` with each integer of `v`, `f` and `g` that 64 bits do not hold
/// written as a string after `EXACT`, so it reads exactly. Never fails:
/// malformed text is left for the parser to refuse.
fn mark_exact(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let mut marked: Option<String> = None;
    let (mut copied, mut at, mut depth) = (0, 0, 0usize);
    let (mut last, mut section) = (0..0, 0..0);
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                let start = at + 1;
                at = start;
                while at < bytes.len() && bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                if at >= bytes.len() {
                    return Cow::Borrowed(text);
                }
                last = start..at;
                at += 1;
            }
            b'{' | b'[' => {
                depth += 1;
                at += 1;
            }
            b'}' | b']' => {
                let Some(outer) = depth.checked_sub(1) else {
                    return Cow::Borrowed(text);
                };
                depth = outer;
                at += 1;
            }
            b':' if depth == 1 => {
                section = last.clone();
                at += 1;
            }
            b'-' | b'0'..=b'9' => {
                let start = at;
                while at < bytes.len()
                    && matches!(bytes[at], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
                {
                    at += 1;
                }
                let literal = &text[start..at];
                let held = literal.contains(['.', 'e', 'E'])
                    || literal.parse::<i64>().is_ok()
                    || literal.parse::<u64>().is_ok();
                if !held && matches!(&text[section.clone()], "v" | "f" | "g") {
                    let out = marked.get_or_insert_with(|| String::with_capacity(text.len()));
                    out.push_str(&text[copied..start]);
                    out.push('"');
                    out.push(EXACT);
                    out.push_str(literal);
                    out.push('"');
                    copied = at;
                }
            }
            _ => at += 1,
        }
    }
    match marked {
        Some(mut out) => {
            out.push_str(&text[copied..]);
            Cow::Owned(out)
        }
        None => Cow::Borrowed(text),
    }
}

/// Numbers the dependencies `package` and `module` name in file order, so
/// a universe of them needs no ranks where they are all of `define`'s;
/// how many it numbered.
fn order_dependencies(
    define: &serde_json::Map<String, J>,
    terms: &mut Terms,
    ticket: &mut Ticket,
) -> Done<usize> {
    let charged = ticket.bytes();
    let mut files: Vec<Nat> = Vec::new();
    for predicate in [PACKAGE, MODULE] {
        if let Some(relation) = define.get(define_key(predicate))
            && relation.is_string()
        {
            let mut numbers = read_marked(relation, ticket)?.1;
            let count = numbers_to_tuples(&mut numbers, 2)?;
            numbers.truncate(count);
            files.append(&mut numbers);
        }
    }
    files.sort_unstable();
    files.dedup();
    for &file in &files {
        terms.term(&Sort::Dependency, file)?;
    }
    ticket.shrink(charged);
    Ok(files.len())
}

impl Positions {
    fn graph(&mut self, groups: Stored, unreached: Stored) {
        match &mut self.universes {
            Some(universes) => universes.graph(groups, unreached),
            None => self.pending = Some((groups, unreached)),
        }
    }

    fn universes<'p>(
        &'p mut self,
        builder: &mut Builder,
        terms: &Terms,
        work: &Work,
    ) -> &'p mut Universes<Flat> {
        let (pending, ordered) = (&mut self.pending, &self.ordered);
        self.universes.get_or_insert_with(|| {
            let dependencies = terms.dependencies.len() as u32;
            let mut sorted = |predicate: PredicateId, width: usize| {
                let mut rows = builder.take_define(predicate);
                match width {
                    2 => sort_rows(rows.as_chunks_mut::<2>().0),
                    _ => sort_rows(rows.as_chunks_mut::<3>().0),
                }
                Flat { rows, width }
            };
            let depends_on = sorted(DEPENDS_ON, 2);
            let children = children(depends_on.rows.iter().step_by(2).copied(), dependencies);
            let reach = Reach::of(
                sorted(DIRECT, 2),
                sorted(REPLACED, 3),
                depends_on,
                dependencies,
            )
            .with_children(children);
            let mut ranks = Vec::new();
            if !*ordered {
                let mut files: Vec<(Nat, u32)> = terms
                    .dependencies
                    .iter()
                    .map(|(&file, &dense)| (file, dense))
                    .collect();
                files.sort_unstable();
                ranks = vec![0; files.len()];
                for (rank, (_, dense)) in files.into_iter().enumerate() {
                    ranks[dense as usize] = rank as u32;
                }
            }
            let mut universes = Universes::new(reach, sorted(PACKAGE, 2), ranks, work.ticket());
            if let Some((groups, unreached)) = pending.take() {
                universes.graph(groups, unreached);
            }
            universes
        })
    }

    fn restore(self, builder: &mut Builder) {
        let Some(universes) = self.universes else {
            return;
        };
        let (reach, package) = universes.into_parts();
        let (direct, replaced, depends_on) = reach.into_parts();
        for (predicate, flat) in [
            (DIRECT, direct),
            (REPLACED, replaced),
            (DEPENDS_ON, depends_on),
            (PACKAGE, package),
        ] {
            builder.restore_define(predicate, flat.rows);
        }
    }
}
