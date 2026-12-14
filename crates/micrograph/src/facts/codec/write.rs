use std::collections::BTreeSet;

use crate::facts::codec::columns::{Writing, scalar_code};
use crate::facts::codec::layout::{
    CONTEXTS, column_json, context, has_value, is_reference, is_table_kind, is_unit, keys,
    named_tables, same_context, table_key, type_name,
};
use crate::facts::codec::numbers::{
    Nat, POSITIONS, numbers_json, tuples_to_numbers, write_numbers,
};
use crate::facts::codec::positions::{Universes, positional};
use crate::facts::cover::Reach;
use crate::facts::predicates::{GROUP, PACKAGE, UNREACHED, structural};

use crate::facts::model::{Document, Place, Predicate, PredicateId, Sort, Stored, Tuples, ValueId};
use crate::facts::value::{Value, Values};
use crate::overlay::json::write_string;
use crate::overlay::ordered::Json;
use crate::overlay::types::{Type, ValueType, same_type};
use crate::util::js::compare_code_units;
use crate::util::seeded::HashMap;
use crate::util::stack::deeper;
use crate::work::{Done, error};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Coding {
    Term,
    Unit,
    Scalar,
    Table(usize),
    Inline,
}

struct Table {
    key: String,
    value_type: Type,
    level: usize,
    items: BTreeSet<ValueId>,
}

struct Planned {
    predicate: PredicateId,
    relation: Stored,
    codings: Vec<Coding>,
}

pub fn text(document: &Document) -> Done<String> {
    let used: Vec<bool> = (0..document.predicates.len())
        .map(|predicate| {
            document.predicates[predicate].built_in
                || document.define[predicate].len > 0
                || document.stated_in_graphs(predicate as PredicateId)
        })
        .collect();
    let declarations = Declarations::of(document, &used)?;
    let built_ins: Vec<Predicate> = document
        .predicates
        .iter()
        .filter(|predicate| predicate.built_in)
        .cloned()
        .collect();
    let declared_names: Vec<&str> = declarations
        .predicates
        .iter()
        .map(|&predicate| &*document.predicates[predicate as usize].name)
        .collect();
    let mut key: Vec<Option<String>> = vec![None; document.predicates.len()];
    for (at, written_key) in keys(&built_ins, &declared_names).into_iter().enumerate() {
        let predicate = if at < built_ins.len() {
            at as PredicateId
        } else {
            declarations.predicates[at - built_ins.len()]
        };
        key[predicate as usize] = Some(written_key);
    }
    let declared_types: Vec<(&str, Option<Type>)> = declarations
        .types
        .iter()
        .map(|named| (type_name(named), Some(named.clone())))
        .collect();
    let named = named_tables(&built_ins, &declared_types)
        .into_iter()
        .map(|(key, named)| (key, named.expect("a declared type")));
    let mut tables: Vec<Table> = named
        .map(|(key, value_type)| Table {
            level: level(&value_type),
            key,
            value_type,
            items: BTreeSet::new(),
        })
        .collect();
    let values = &document.values;

    let plan = |predicate: PredicateId, relation: Stored, tables: &mut Vec<Table>| -> Planned {
        let declared = &document.predicates[predicate as usize];
        let value_columns = declared
            .columns
            .iter()
            .filter(|sort| matches!(sort, Sort::Value(_)))
            .count();
        let codings = declared
            .columns
            .iter()
            .enumerate()
            .map(|(column, sort)| match sort {
                Sort::Value(value_type) if is_unit(value_type) => Coding::Unit,
                Sort::Value(value_type) if is_table_kind(value_type, true) => {
                    let table = table_of(
                        tables,
                        value_type,
                        &key[predicate as usize],
                        column,
                        value_columns,
                    );
                    if inline_shorter(values, value_type, &relation.columns[column]) {
                        Coding::Inline
                    } else {
                        Coding::Table(table)
                    }
                }
                Sort::Value(_) => Coding::Scalar,
                _ => Coding::Term,
            })
            .collect();
        Planned {
            predicate,
            relation,
            codings,
        }
    };
    let mut expander = document.expander();
    let mut define = Vec::new();
    for (predicate, declared) in document.predicates.iter().enumerate() {
        if declared.place == Place::Define && document.define[predicate].len > 0 {
            define.push(plan(
                predicate as PredicateId,
                expander.whole(document.define(predicate as PredicateId)),
                &mut tables,
            ));
        }
    }
    let mut graphs: Vec<Vec<Planned>> = Vec::new();
    for graph in document.graphs() {
        graphs.push(
            graph
                .relations()
                .filter(|(_, relation)| !relation.is_empty())
                .map(|(predicate, relation)| plan(predicate, expander.whole(relation), &mut tables))
                .collect(),
        );
    }

    let mut inline_values: Vec<(Type, ValueId)> = Vec::new();
    for planned in define.iter().chain(graphs.iter().flatten()) {
        let declared = &document.predicates[planned.predicate as usize];
        for (column, coding) in planned.codings.iter().enumerate() {
            let Sort::Value(value_type) = &declared.columns[column] else {
                continue;
            };
            for &value in &planned.relation.columns[column] {
                match coding {
                    Coding::Table(table) => {
                        tables[*table].items.insert(value);
                    }
                    Coding::Inline => inline_values.push((value_type.clone(), value)),
                    _ => {}
                }
            }
        }
    }
    let mut pending: Vec<(Type, ValueId)> = inline_values;
    for table in &tables {
        for &item in &table.items {
            pending.push((table.value_type.clone(), item));
        }
    }
    while let Some((value_type, value)) = pending.pop() {
        nested(values, &value_type, value, &mut |named, item| {
            let at = tables
                .iter()
                .position(|table| same_type(&table.value_type, named))
                .expect("a named type of the document's tables");
            if tables[at].items.insert(item) {
                pending.push((named.clone(), item));
            }
        });
    }
    let mut order: Vec<usize> = (0..tables.len())
        .filter(|&at| !tables[at].items.is_empty())
        .collect();
    order.sort_by(|&x, &y| {
        tables[x]
            .level
            .cmp(&tables[y].level)
            .then_with(|| compare_code_units(&tables[x].key, &tables[y].key))
    });
    let mut moved = vec![usize::MAX; tables.len()];
    for (to, &from) in order.iter().enumerate() {
        moved[from] = to;
    }
    let tables: Vec<Table> = {
        let mut slots: Vec<Option<Table>> = tables.into_iter().map(Some).collect();
        order
            .iter()
            .map(|&from| slots[from].take().expect("a table once"))
            .collect()
    };
    for planned in define.iter_mut().chain(graphs.iter_mut().flatten()) {
        for coding in &mut planned.codings {
            if let Coding::Table(table) = coding {
                *table = moved[*table];
            }
        }
    }
    let items: Vec<Vec<ValueId>> = tables
        .iter()
        .map(|table| table.items.iter().copied().collect())
        .collect();
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::default();
    for (at, table) in tables.iter().enumerate() {
        if let ValueType::Named { name, .. } = &*table.value_type {
            by_name.entry(name.as_str()).or_default().push(at);
        }
    }
    let code = |named: &Type, value: ValueId| -> Nat {
        let ValueType::Named { name, .. } = &**named else {
            unreachable!("a named type");
        };
        let at = by_name[name.as_str()]
            .iter()
            .copied()
            .find(|&at| same_type(&tables[at].value_type, named))
            .expect("a table of the type");
        items[at]
            .binary_search(&value)
            .expect("an item of the table") as Nat
    };
    let anonymous_code = |table: usize, value: ValueId| -> Nat {
        items[table]
            .binary_search(&value)
            .expect("an item of the table") as Nat
    };
    let mut counted: HashMap<Box<str>, usize> = HashMap::default();
    let mut writing = Writing {
        values,
        pool: None,
        counted: Some(&mut counted),
        code: &code,
    };
    let mut scratch = String::new();
    for (table, items) in tables.iter().zip(&items) {
        scratch.clear();
        writing.column(&table.value_type, items, true, &mut scratch);
    }
    for planned in define.iter().chain(graphs.iter().flatten()) {
        let declared = &document.predicates[planned.predicate as usize];
        for (column, coding) in planned.codings.iter().enumerate() {
            if let (Coding::Inline, Sort::Value(value_type)) = (coding, &declared.columns[column]) {
                scratch.clear();
                writing.column(
                    value_type,
                    &planned.relation.columns[column],
                    true,
                    &mut scratch,
                );
            }
        }
    }
    let mut pool_texts: Vec<Box<str>> = counted
        .into_iter()
        .filter(|(_, count)| *count >= 2)
        .map(|(text, _)| text)
        .collect();
    pool_texts.sort_by(|x, y| compare_code_units(x, y));
    let pool: HashMap<Box<str>, Nat> = pool_texts
        .iter()
        .enumerate()
        .map(|(at, text)| (text.clone(), at as Nat))
        .collect();

    let mut writing = Writing {
        values,
        pool: Some(&pool),
        counted: None,
        code: &code,
    };
    let mut out = String::new();
    out.push_str("{\"spec\":\"micro-sbom\",\"version\":1,\"w\":[");
    for (at, word) in document.words.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        write_string(word, &mut out);
    }
    out.push(']');
    if !pool_texts.is_empty() {
        out.push_str(",\"s\":[");
        for (at, text) in pool_texts.iter().enumerate() {
            if at > 0 {
                out.push(',');
            }
            write_string(text, &mut out);
        }
        out.push(']');
    }
    if !declarations.json.is_empty() {
        out.push_str(",\"e\":[");
        for (at, json) in declarations.json.iter().enumerate() {
            if at > 0 {
                out.push(',');
            }
            out.push_str(&json.canonical());
        }
        out.push(']');
    }
    if !tables.is_empty() {
        out.push_str(",\"v\":{");
        for (at, (table, items)) in tables.iter().zip(&items).enumerate() {
            if at > 0 {
                out.push(',');
            }
            write_string(&table.key, &mut out);
            out.push(':');
            top_column(&mut writing, &table.value_type, items, &mut out);
        }
        out.push('}');
    }
    let relation_text = |writing: &mut Writing,
                         planned: &Planned,
                         shared: Option<(usize, &[Vec<Nat>])>,
                         universes: Option<&mut Universes<Tuples>>|
     -> String {
        let mut text = String::new();
        let sorted = sorted_rows(document, planned, &|table, value| {
            anonymous_code(table, value)
        });
        let declared = &document.predicates[planned.predicate as usize];
        let context_width = context(declared).len();
        let rows: Vec<Vec<Nat>> = sorted
            .iter()
            .map(|row| match shared {
                Some((_, contexts)) => {
                    let position = contexts
                        .binary_search(&row.numbers[..context_width].to_vec())
                        .expect("a context of the list") as Nat;
                    std::iter::once(position)
                        .chain(row.numbers[context_width..].iter().copied())
                        .collect()
                }
                None => row.numbers.clone(),
            })
            .collect();
        let numbers = match universes {
            Some(universes) if shared.is_none() && !structural(planned.predicate) => {
                numbers_of(&rows, context(declared), universes, document.dependencies)
            }
            _ => full_numbers(&rows),
        };
        let inline: Vec<usize> = planned
            .codings
            .iter()
            .enumerate()
            .filter(|(_, coding)| **coding == Coding::Inline)
            .map(|(column, _)| column)
            .collect();
        let value_columns: Vec<usize> = declared
            .columns
            .iter()
            .enumerate()
            .filter(|(_, sort)| matches!(sort, Sort::Value(_)))
            .map(|(column, _)| column)
            .collect();
        if shared.is_none() && inline.is_empty() {
            return numbers;
        }
        text.push('[');
        if let Some((list, _)) = shared {
            text.push_str(&list.to_string());
            text.push(',');
        }
        text.push_str(&numbers);
        if !inline.is_empty() {
            for &column in &value_columns {
                text.push(',');
                if planned.codings[column] == Coding::Inline {
                    let Sort::Value(value_type) = &declared.columns[column] else {
                        unreachable!("a value column");
                    };
                    let slot = column_index(planned, column);
                    let column_values: Vec<ValueId> =
                        sorted.iter().map(|row| row.inline[slot]).collect();
                    top_column(writing, value_type, &column_values, &mut text);
                } else {
                    text.push_str("\"\"");
                }
            }
        }
        text.push(']');
        text
    };

    out.push_str(",\"f\":{");
    let mut define_texts: Vec<(String, String)> = define
        .iter()
        .map(|planned| {
            (
                key[planned.predicate as usize].clone().expect("a key"),
                relation_text(&mut writing, planned, None, None),
            )
        })
        .collect();
    define_texts.sort_by(|x, y| compare_code_units(&x.0, &y.0));
    write_members(&define_texts, &mut out);
    out.push_str("},\"g\":[");
    let mut graph_texts: Vec<String> = Vec::with_capacity(graphs.len());
    let mut universes = Universes::new(
        Reach::indexed(&document.define, document.dependencies),
        document.define[PACKAGE as usize].all(),
        Vec::new(),
    );
    for planned in &graphs {
        let relation_of = |predicate: PredicateId| -> Stored {
            planned
                .iter()
                .find(|relation| relation.predicate == predicate)
                .map(|relation| Stored {
                    len: relation.relation.len,
                    columns: relation.relation.columns.clone(),
                })
                .unwrap_or_default()
        };
        universes.graph(relation_of(GROUP), relation_of(UNREACHED));
        let mut by_key: Vec<usize> = (0..planned.len()).collect();
        by_key.sort_by(|&x, &y| {
            compare_code_units(
                key[planned[x].predicate as usize]
                    .as_deref()
                    .expect("a key"),
                key[planned[y].predicate as usize]
                    .as_deref()
                    .expect("a key"),
            )
        });
        let mut signatures: Vec<(&[Sort], Vec<usize>)> = Vec::new();
        for at in by_key {
            let declared = &document.predicates[planned[at].predicate as usize];
            let context = context(declared);
            if !has_value(declared) || context.is_empty() {
                continue;
            }
            match signatures
                .iter_mut()
                .find(|(known, _)| same_context(known, context))
            {
                Some((_, members)) => members.push(at),
                None => signatures.push((context, vec![at])),
            }
        }
        signatures.retain(|(_, members)| members.len() > 1);
        let mut lists: Vec<Vec<Vec<Nat>>> = Vec::new();
        let mut list_sorts: Vec<&[Sort]> = Vec::new();
        let mut list_of: Vec<Option<usize>> = vec![None; planned.len()];
        for (context, members) in &signatures {
            let mut contexts: Vec<Vec<Nat>> = Vec::new();
            for &member in members {
                let rows = sorted_rows(document, &planned[member], &|table, value| {
                    anonymous_code(table, value)
                });
                contexts.extend(
                    rows.into_iter()
                        .map(|row| row.numbers[..context.len()].to_vec()),
                );
                list_of[member] = Some(lists.len());
            }
            contexts.sort();
            contexts.dedup();
            lists.push(contexts);
            list_sorts.push(context);
        }
        let mut members: Vec<(Option<PredicateId>, String, String)> = planned
            .iter()
            .enumerate()
            .map(|(at, relation)| {
                let shared = list_of[at].map(|list| (list, lists[list].as_slice()));
                (
                    structural(relation.predicate).then_some(relation.predicate),
                    key[relation.predicate as usize].clone().expect("a key"),
                    relation_text(&mut writing, relation, shared, Some(&mut universes)),
                )
            })
            .collect();
        members.sort_by(|x, y| {
            x.0.is_none()
                .cmp(&y.0.is_none())
                .then(x.0.cmp(&y.0))
                .then_with(|| compare_code_units(&x.1, &y.1))
        });
        let split = members.partition_point(|(spec, _, _)| spec.is_some());
        let members: Vec<(String, String)> = members
            .into_iter()
            .map(|(_, key, text)| (key, text))
            .collect();
        let mut text = String::from("{");
        write_members(&members[..split], &mut text);
        if !lists.is_empty() {
            if split > 0 {
                text.push(',');
            }
            write_string(CONTEXTS, &mut text);
            text.push_str(":[");
            for (at, (contexts, sorts)) in lists.iter().zip(&list_sorts).enumerate() {
                if at > 0 {
                    text.push(',');
                }
                text.push_str(&numbers_of(
                    contexts,
                    sorts,
                    &mut universes,
                    document.dependencies,
                ));
            }
            text.push(']');
        }
        if split < members.len() {
            if split > 0 || !lists.is_empty() {
                text.push(',');
            }
            write_members(&members[split..], &mut text);
        }
        text.push('}');
        graph_texts.push(text);
    }
    graph_texts.sort_by(|x, y| compare_code_units(x, y));
    graph_texts.dedup();
    out.push_str(&graph_texts.join(","));
    out.push_str("]}");
    Ok(out)
}

/// `rows` as a `Numbers` string, the positional column of their leading
/// `sorts` as positions where every value is in its universe and that is shorter.
fn numbers_of(
    rows: &[Vec<Nat>],
    sorts: &[Sort],
    universes: &mut Universes<Tuples>,
    dependencies: u32,
) -> String {
    let full = full_numbers(rows);
    let Some((column, universe)) = positional(sorts) else {
        return full;
    };
    let mut tuple: Vec<u32> = Vec::with_capacity(column);
    let mut positioned: Vec<Vec<Nat>> = Vec::with_capacity(rows.len());
    for row in rows {
        tuple.clear();
        tuple.extend(
            sorts[..column]
                .iter()
                .zip(row)
                .map(|(sort, &number)| match sort {
                    Sort::Group => dependencies + number as u32,
                    _ => number as u32,
                }),
        );
        let within = universes.of(universe, &tuple);
        let Ok(position) = within.binary_search(&(row[column] as u32)) else {
            return full;
        };
        let mut row = row.clone();
        row[column] = position as Nat;
        positioned.push(row);
    }
    let width = rows[0].len();
    let mut text = String::from('"');
    text.push(POSITIONS);
    write_numbers(&tuples_to_numbers(&positioned, width), &mut text);
    text.push('"');
    if text.len() < full.len() { text } else { full }
}

fn full_numbers(rows: &[Vec<Nat>]) -> String {
    let width = rows.first().map_or(0, Vec::len);
    let mut text = String::new();
    numbers_json(&tuples_to_numbers(rows, width), &mut text);
    text
}

fn write_members(members: &[(String, String)], out: &mut String) {
    for (at, (key, text)) in members.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        write_string(key, out);
        out.push(':');
        out.push_str(text);
    }
}

/// A top-level column, `[count, {…}]` where an object column does not tell its count.
fn top_column(writing: &mut Writing, value_type: &Type, values: &[ValueId], out: &mut String) {
    let mut column = String::new();
    let counts = writing.column(value_type, values, true, &mut column);
    if counts {
        out.push_str(&column);
    } else {
        out.push('[');
        out.push_str(&values.len().to_string());
        out.push(',');
        out.push_str(&column);
        out.push(']');
    }
}

struct Row {
    numbers: Vec<Nat>,
    inline: Vec<ValueId>,
}

fn column_index(planned: &Planned, column: usize) -> usize {
    planned.codings[..column]
        .iter()
        .filter(|coding| **coding == Coding::Inline)
        .count()
}

fn sorted_rows(
    document: &Document,
    planned: &Planned,
    code: &dyn Fn(usize, ValueId) -> Nat,
) -> Vec<Row> {
    let declared = &document.predicates[planned.predicate as usize];
    let relation = &planned.relation;
    let mut rows: Vec<Row> = (0..relation.len)
        .map(|at| {
            let mut numbers = Vec::with_capacity(declared.columns.len());
            let mut inline = Vec::new();
            for (column, sort) in declared.columns.iter().enumerate() {
                let number = relation.columns[column][at];
                match (sort, planned.codings[column]) {
                    (Sort::Word | Sort::Dependency | Sort::Workspace, _) => {
                        numbers.push(number as Nat)
                    }
                    (Sort::Group, _) => numbers.push((number - document.dependencies) as Nat),
                    (Sort::Node, _) if number < document.dependencies => {
                        numbers.push(2 * number as Nat)
                    }
                    (Sort::Node, _) => {
                        numbers.push(2 * (number - document.dependencies) as Nat + 1)
                    }
                    (Sort::Value(value_type), Coding::Scalar) => {
                        numbers.push(scalar_code(&document.values, value_type, number))
                    }
                    (Sort::Value(_), Coding::Table(table)) => numbers.push(code(table, number)),
                    (Sort::Value(_), Coding::Inline) => inline.push(number),
                    (Sort::Value(_), Coding::Unit) => {}
                    (Sort::Value(_), Coding::Term) => {
                        unreachable!("a value column coded as a term")
                    }
                }
            }
            Row { numbers, inline }
        })
        .collect();
    rows.sort_by(|x, y| {
        x.numbers
            .cmp(&y.numbers)
            .then_with(|| x.inline.cmp(&y.inline))
    });
    rows
}

fn table_of(
    tables: &mut Vec<Table>,
    value_type: &Type,
    key: &Option<String>,
    column: usize,
    value_columns: usize,
) -> usize {
    if matches!(&**value_type, ValueType::Named { .. }) {
        return tables
            .iter()
            .position(|table| same_type(&table.value_type, value_type))
            .expect("a named table");
    }
    let key = key.as_deref().expect("a written predicate");
    let key = table_key(key, column, value_columns);
    if let Some(found) = tables.iter().position(|table| table.key == key) {
        return found;
    }
    tables.push(Table {
        level: level(value_type),
        key,
        value_type: value_type.clone(),
        items: BTreeSet::new(),
    });
    tables.len() - 1
}

/// 0 for a type that names no table type, else one more than the highest it names.
fn level(value_type: &Type) -> usize {
    fn below(at: &ValueType, top: bool) -> usize {
        match at {
            ValueType::Named { value, .. } if !top && is_table_kind(at, false) => {
                1 + below(value, true)
            }
            ValueType::Named { value, .. } => below(value, top),
            ValueType::List { items: inner, .. } | ValueType::Map { values: inner, .. } => {
                deeper(|| below(inner, false))
            }
            ValueType::Union(alternatives) => alternatives
                .iter()
                .map(|(_, each)| deeper(|| below(each, false)))
                .max()
                .unwrap_or(0),
            ValueType::Object { properties, .. } => properties
                .iter()
                .map(|(_, each)| deeper(|| below(each, false)))
                .max()
                .unwrap_or(0),
            _ => 0,
        }
    }
    below(value_type, true)
}

fn nested(
    values: &Values,
    value_type: &Type,
    value: ValueId,
    found: &mut dyn FnMut(&Type, ValueId),
) {
    let child = |child_type: &Type, child: ValueId, found: &mut dyn FnMut(&Type, ValueId)| {
        if is_reference(child_type) {
            found(child_type, child);
        } else {
            deeper(|| nested(values, child_type, child, found));
        }
    };
    match (value_type.named(), values.get(value)) {
        (ValueType::List { items, .. }, Value::List(list)) => {
            for item in list.ids() {
                child(items, item, found);
            }
        }
        (ValueType::Map { values: below, .. }, Value::Object(object)) => {
            for (_, member) in object.ids() {
                child(below, member, found);
            }
        }
        (ValueType::Object { properties, .. }, Value::Object(object)) => {
            for (name, member) in object.ids() {
                if let Some((_, property)) = properties.iter().find(|(known, _)| known == name) {
                    child(property, member, found);
                }
            }
        }
        (ValueType::Union(alternatives), _) => {
            if let Some((_, alternative)) = alternatives
                .iter()
                .find(|(_, alternative)| values.accepts(alternative, value))
            {
                child(alternative, value, found);
            }
        }
        _ => {}
    }
}

/// Whether a column in place is shorter than the relation's distinct values and their codes, all on this relation alone.
fn inline_shorter(values: &Values, value_type: &Type, column: &[ValueId]) -> bool {
    let mut sorted: Vec<ValueId> = column.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut found: Vec<(Type, BTreeSet<ValueId>)> = Vec::new();
    let mut pending: Vec<(Type, ValueId)> = sorted
        .iter()
        .map(|&value| (value_type.clone(), value))
        .collect();
    while let Some((at_type, value)) = pending.pop() {
        nested(values, &at_type, value, &mut |named, item| {
            let fresh = match found.iter_mut().find(|(known, _)| same_type(known, named)) {
                Some((_, items)) => items.insert(item),
                None => {
                    found.push((named.clone(), BTreeSet::from([item])));
                    true
                }
            };
            if fresh {
                pending.push((named.clone(), item));
            }
        });
    }
    let local: Vec<(Type, Vec<ValueId>)> = found
        .into_iter()
        .map(|(named, items)| (named, items.into_iter().collect()))
        .collect();
    let code = |named: &Type, value: ValueId| -> Nat {
        let (_, items) = local
            .iter()
            .find(|(known, _)| same_type(known, named))
            .expect("a local table");
        items.binary_search(&value).expect("a local item") as Nat
    };
    let mut writing = Writing {
        values,
        pool: None,
        counted: None,
        code: &code,
    };
    let mut inline = String::new();
    top_column(&mut writing, value_type, column, &mut inline);
    let mut table = String::new();
    top_column(&mut writing, value_type, &sorted, &mut table);
    let codes: Vec<Nat> = column
        .iter()
        .map(|value| sorted.binary_search(value).expect("a distinct value") as Nat)
        .collect();
    numbers_json(&codes, &mut table);
    inline.len() < table.len()
}

struct Declarations {
    json: Vec<Json>,
    predicates: Vec<PredicateId>,
    types: Vec<Type>,
}

impl Declarations {
    fn of(document: &Document, used: &[bool]) -> Done<Declarations> {
        enum Entry {
            Type(Type),
            Predicate(PredicateId),
        }
        let mut entries: Vec<(Entry, Json, Vec<Type>)> = Vec::new();
        let mut types: Vec<Type> = Vec::new();
        let mut pending: Vec<Type> = Vec::new();
        for (predicate, declared) in document.predicates.iter().enumerate() {
            if declared.built_in || !used[predicate] {
                continue;
            }
            let mut columns = Vec::with_capacity(declared.columns.len());
            let mut uses: Vec<Type> = Vec::new();
            for sort in declared.columns.iter() {
                let Some((json, named)) = column_json(sort) else {
                    return error(format!("{} names two types of one name", declared.name));
                };
                columns.push(json);
                for (_, named) in named {
                    if !uses.iter().any(|known| same_type(known, &named)) {
                        uses.push(named.clone());
                        pending.push(named);
                    }
                }
            }
            let json = Json::Object(vec![
                ("c".to_string(), Json::Array(columns)),
                ("n".to_string(), Json::String(declared.name.to_string())),
            ]);
            entries.push((Entry::Predicate(predicate as PredicateId), json, uses));
        }
        while let Some(named) = pending.pop() {
            if types.iter().any(|known| same_type(known, &named)) {
                continue;
            }
            types.push(named.clone());
            let ValueType::Named { name, value, .. } = &*named else {
                unreachable!("a named type");
            };
            let Some((json, used_types)) = value.json() else {
                return error(format!("Type {name} names two types of one name"));
            };
            let uses: Vec<Type> = used_types.into_iter().map(|(_, used)| used).collect();
            pending.extend(uses.iter().cloned());
            let json = Json::Object(vec![
                ("n".to_string(), Json::String(name.clone())),
                ("v".to_string(), json),
            ]);
            entries.push((Entry::Type(named), json, uses));
        }
        let mut placed: Vec<Option<usize>> = vec![None; entries.len()];
        let mut order: Vec<usize> = Vec::with_capacity(entries.len());
        let mut json: Vec<Json> = Vec::with_capacity(entries.len());
        let type_entry = |named: &Type| {
            entries
                .iter()
                .position(
                    |(entry, _, _)| matches!(entry, Entry::Type(known) if same_type(known, named)),
                )
                .expect("a declared type")
        };
        while order.len() < entries.len() {
            let mut level: Vec<(usize, Json)> = Vec::new();
            for (at, (_, written, uses)) in entries.iter().enumerate() {
                if placed[at].is_some() {
                    continue;
                }
                let indices: Option<Vec<usize>> =
                    uses.iter().map(|used| placed[type_entry(used)]).collect();
                let Some(mut indices) = indices else {
                    continue;
                };
                indices.sort_unstable();
                let mut written = written.clone();
                if let Json::Object(members) = &mut written
                    && !indices.is_empty()
                {
                    members.push((
                        "u".to_string(),
                        Json::Array(indices.iter().map(|&at| Json::Number(at as f64)).collect()),
                    ));
                }
                level.push((at, written));
            }
            if level.is_empty() {
                return error("Named types name each other in a cycle");
            }
            level.sort_by(|x, y| compare_code_units(&x.1.canonical(), &y.1.canonical()));
            for (at, written) in level {
                placed[at] = Some(order.len());
                order.push(at);
                json.push(written);
            }
        }
        let mut predicates = Vec::new();
        let mut declared_types = Vec::new();
        for &at in &order {
            match &entries[at].0 {
                Entry::Predicate(predicate) => predicates.push(*predicate),
                Entry::Type(named) => declared_types.push(named.clone()),
            }
        }
        Ok(Declarations {
            json,
            predicates,
            types: declared_types,
        })
    }
}
