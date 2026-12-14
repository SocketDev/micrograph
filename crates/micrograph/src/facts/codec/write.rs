use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;

use crate::facts::codec::columns::{Writing, scalar_code};
use crate::facts::codec::layout::{
    CONTEXTS, column_json, context, has_value, is_reference, is_table_kind, is_unit, keys,
    named_tables, same_context, table_key, type_name,
};
use crate::facts::codec::numbers::{Nat, POSITIONS, Runs, numbers_json, write_tuples};
use crate::facts::codec::positions::{Universes, positional};
use crate::facts::cover::Reach;
use crate::facts::predicates::{GROUP, PACKAGE, UNREACHED, structural};

use crate::facts::model::{
    Document, Expander, Place, Predicate, PredicateId, Relation, Sort, Stored, Tuples, ValueId,
};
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
    codings: Vec<Coding>,
}

/// Plans each relation's columns, collecting the values tables hold and
/// counting the strings columns write.
struct Planner<'d> {
    document: &'d Document,
    key: &'d [Option<String>],
    expander: Expander<'d>,
    counted: HashMap<Box<str>, usize>,
    inline_values: Vec<(Type, ValueId)>,
}

impl Planner<'_> {
    fn plan(
        &mut self,
        predicate: PredicateId,
        relation: Relation<'_>,
        tables: &mut Vec<Table>,
    ) -> Planned {
        let document = self.document;
        let values = &document.values;
        let declared = &document.predicates[predicate as usize];
        let value_columns = declared
            .columns
            .iter()
            .filter(|sort| matches!(sort, Sort::Value(_)))
            .count();
        let mut codings: Vec<Coding> = declared
            .columns
            .iter()
            .map(|sort| match sort {
                Sort::Value(value_type) if is_unit(value_type) => Coding::Unit,
                Sort::Value(value_type) if is_table_kind(value_type, true) => {
                    Coding::Table(usize::MAX)
                }
                Sort::Value(_) => Coding::Scalar,
                _ => Coding::Term,
            })
            .collect();
        if !codings
            .iter()
            .any(|coding| matches!(coding, Coding::Table(_)))
        {
            return Planned { predicate, codings };
        }
        let rows = Rows::of(
            document,
            predicate,
            &codings,
            relation,
            &mut self.expander,
            &|_, value| Nat::from(value),
        );
        let mut slot = 0;
        for (column, sort) in declared.columns.iter().enumerate() {
            if codings[column] == Coding::Unit {
                continue;
            }
            slot += 1;
            let (Coding::Table(_), Sort::Value(value_type)) = (codings[column], sort) else {
                continue;
            };
            let table = table_of(
                tables,
                value_type,
                &self.key[predicate as usize],
                column,
                value_columns,
            );
            let column_values: Vec<ValueId> = (0..rows.len)
                .map(|at| rows.row(at)[slot - 1] as ValueId)
                .collect();
            let mut distinct = column_values.clone();
            distinct.sort_unstable();
            distinct.dedup();
            codings[column] = if inline_shorter(values, value_type, &column_values) {
                let mut writing = Writing {
                    values,
                    pool: None,
                    counted: Some(&mut self.counted),
                    code: &|_, _| 0,
                };
                writing.column(value_type, &column_values, true, &mut String::new());
                self.inline_values.extend(
                    distinct
                        .into_iter()
                        .map(|value| (value_type.clone(), value)),
                );
                Coding::Inline
            } else {
                tables[table].items.extend(distinct);
                Coding::Table(table)
            };
        }
        Planned { predicate, codings }
    }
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
    let key_of = |predicate: PredicateId| key[predicate as usize].as_deref().expect("a key");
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

    let mut planner = Planner {
        document,
        key: &key,
        expander: document.expander(),
        counted: HashMap::default(),
        inline_values: Vec::new(),
    };
    let mut define = Vec::new();
    for (predicate, declared) in document.predicates.iter().enumerate() {
        if declared.place == Place::Define && document.define[predicate].len > 0 {
            let predicate = predicate as PredicateId;
            define.push(planner.plan(predicate, document.define(predicate), &mut tables));
        }
    }
    define.sort_by(|x, y| compare_code_units(key_of(x.predicate), key_of(y.predicate)));
    let mut graphs: Vec<Vec<Planned>> = Vec::with_capacity(document.graphs().len());
    for graph in document.graphs() {
        graphs.push(
            graph
                .relations()
                .map(|(predicate, relation)| planner.plan(predicate, relation, &mut tables))
                .collect(),
        );
    }
    let Planner {
        mut expander,
        mut counted,
        inline_values,
        ..
    } = planner;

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
    drop(pool_texts);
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
    let rows_of = |expander: &mut Expander, planned: &Planned, relation: Relation<'_>| {
        Rows::of(
            document,
            planned.predicate,
            &planned.codings,
            relation,
            expander,
            &anonymous_code,
        )
    };

    out.push_str(",\"f\":{");
    for (at, planned) in define.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        write_string(key_of(planned.predicate), &mut out);
        out.push(':');
        let rows = rows_of(&mut expander, planned, document.define(planned.predicate));
        write_relation(&mut out, &mut writing, document, planned, &rows, None, None);
    }
    out.push_str("},\"g\":[");
    let mut universes = Universes::new(
        Reach::indexed(&document.define, document.dependencies),
        document.define[PACKAGE as usize].all(),
        Vec::new(),
    );
    let graphs_start = out.len();
    let mut written: Vec<Range<usize>> = Vec::with_capacity(graphs.len());
    for (graph, planned) in document.graphs().zip(&graphs) {
        let relations: Vec<Relation<'_>> =
            graph.relations().map(|(_, relation)| relation).collect();
        let stored = |expander: &mut Expander, predicate: PredicateId| -> Stored {
            planned
                .iter()
                .position(|relation| relation.predicate == predicate)
                .map(|at| expander.whole(relations[at]))
                .unwrap_or_default()
        };
        let groups = stored(&mut expander, GROUP);
        let unreached = stored(&mut expander, UNREACHED);
        universes.graph(groups, unreached);
        let mut by_key: Vec<usize> = (0..planned.len()).collect();
        by_key.sort_by(|&x, &y| {
            compare_code_units(key_of(planned[x].predicate), key_of(planned[y].predicate))
        });
        let mut signatures: Vec<(&[Sort], Vec<usize>)> = Vec::new();
        for &at in &by_key {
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
        let mut held: Vec<Option<Rows>> = (0..planned.len()).map(|_| None).collect();
        let mut lists: Vec<Rows> = Vec::with_capacity(signatures.len());
        let mut list_of: Vec<Option<usize>> = vec![None; planned.len()];
        for (context, members) in &signatures {
            let width = context.len();
            let mut contexts: Vec<Nat> = Vec::new();
            for &member in members {
                let rows = rows_of(&mut expander, &planned[member], relations[member]);
                for at in 0..rows.len {
                    contexts.extend_from_slice(&rows.row(at)[..width]);
                }
                held[member] = Some(rows);
                list_of[member] = Some(lists.len());
            }
            lists.push(Rows::sorted(contexts.len() / width, width, 0, contexts));
        }
        let mut members = by_key;
        members.sort_by_key(|&at| {
            let predicate = planned[at].predicate;
            (
                !structural(predicate),
                structural(predicate).then_some(predicate),
            )
        });
        let start = out.len();
        if !written.is_empty() {
            out.push(',');
        }
        let graph_start = out.len();
        out.push('{');
        let mut first = true;
        let mut separate = |out: &mut String| {
            if !std::mem::take(&mut first) {
                out.push(',');
            }
        };
        let mut lists_written = lists.is_empty();
        for at in members {
            let predicate = planned[at].predicate;
            if !lists_written && !structural(predicate) {
                separate(&mut out);
                write_string(CONTEXTS, &mut out);
                out.push_str(":[");
                for (list, (rows, (sorts, _))) in lists.iter().zip(&signatures).enumerate() {
                    if list > 0 {
                        out.push(',');
                    }
                    write_numbers_of(
                        &mut out,
                        rows,
                        sorts,
                        Some(&mut universes),
                        document.dependencies,
                    );
                }
                out.push(']');
                lists_written = true;
            }
            separate(&mut out);
            write_string(key_of(predicate), &mut out);
            out.push(':');
            let rows = match held[at].take() {
                Some(rows) => rows,
                None => rows_of(&mut expander, &planned[at], relations[at]),
            };
            let shared = list_of[at].map(|list| (list, &lists[list]));
            write_relation(
                &mut out,
                &mut writing,
                document,
                &planned[at],
                &rows,
                shared,
                Some(&mut universes),
            );
        }
        out.push('}');
        let range = graph_start..out.len();
        let fresh = written
            .iter()
            .all(|known: &Range<usize>| out[known.clone()] != out[range.clone()]);
        if fresh {
            written.push(range);
        } else {
            out.truncate(start);
        }
    }
    let sorted = written
        .windows(2)
        .all(|pair| compare_code_units(&out[pair[0].clone()], &out[pair[1].clone()]).is_lt());
    if !sorted {
        let region = out.split_off(graphs_start);
        written.sort_by(|x, y| {
            compare_code_units(
                &region[x.start - graphs_start..x.end - graphs_start],
                &region[y.start - graphs_start..y.end - graphs_start],
            )
        });
        for (at, range) in written.iter().enumerate() {
            if at > 0 {
                out.push(',');
            }
            out.push_str(&region[range.start - graphs_start..range.end - graphs_start]);
        }
    }
    out.push_str("]}");
    Ok(out)
}

/// A relation's facts as written, sorted and distinct: per fact its numbers,
/// then its values in place.
struct Rows {
    len: usize,
    width: usize,
    inline_width: usize,
    rows: Vec<Nat>,
}

impl Rows {
    fn of(
        document: &Document,
        predicate: PredicateId,
        codings: &[Coding],
        relation: Relation<'_>,
        expander: &mut Expander,
        code: &dyn Fn(usize, ValueId) -> Nat,
    ) -> Rows {
        let declared = &document.predicates[predicate as usize];
        let inline_width = codings
            .iter()
            .filter(|coding| **coding == Coding::Inline)
            .count();
        let width = codings
            .iter()
            .filter(|coding| !matches!(coding, Coding::Inline | Coding::Unit))
            .count();
        let mut rows = Vec::with_capacity(relation.len() * (width + inline_width));
        let mut inline = Vec::with_capacity(inline_width);
        let mut len = 0;
        expander.each_fact(relation, |tuple| {
            len += 1;
            for ((sort, coding), &number) in declared.columns.iter().zip(codings).zip(tuple) {
                rows.push(match (sort, *coding) {
                    (Sort::Word | Sort::Dependency | Sort::Workspace | Sort::Union(_), _) => {
                        number as Nat
                    }
                    (Sort::Group, _) => (number - document.dependencies) as Nat,
                    (Sort::Value(value_type), Coding::Scalar) => {
                        scalar_code(&document.values, value_type, number)
                    }
                    (Sort::Value(_), Coding::Table(table)) => code(table, number),
                    (Sort::Value(_), Coding::Inline) => {
                        inline.push(Nat::from(number));
                        continue;
                    }
                    (Sort::Value(_), Coding::Unit) => continue,
                    (Sort::Value(_), Coding::Term) => {
                        unreachable!("a value column coded as a term")
                    }
                });
            }
            rows.append(&mut inline);
        });
        Rows::sorted(len, width, inline_width, rows)
    }

    fn sorted(len: usize, width: usize, inline_width: usize, mut rows: Vec<Nat>) -> Rows {
        let len = match width + inline_width {
            0 => usize::from(len > 0),
            1 => distinct::<1>(&mut rows),
            2 => distinct::<2>(&mut rows),
            3 => distinct::<3>(&mut rows),
            4 => distinct::<4>(&mut rows),
            5 => distinct::<5>(&mut rows),
            6 => distinct::<6>(&mut rows),
            stride => {
                let mut sorted: Vec<&[Nat]> = rows.chunks_exact(stride).collect();
                sorted.sort_unstable();
                sorted.dedup();
                let flat: Vec<Nat> = sorted.concat();
                rows = flat;
                rows.len() / stride
            }
        };
        Rows {
            len,
            width,
            inline_width,
            rows,
        }
    }

    fn row(&self, at: usize) -> &[Nat] {
        let start = at * (self.width + self.inline_width);
        &self.rows[start..start + self.width]
    }

    fn inline(&self, at: usize, slot: usize) -> ValueId {
        self.rows[at * (self.width + self.inline_width) + self.width + slot] as ValueId
    }
}

/// Sorts rows of `W` numbers and keeps one of each; how many are left.
fn distinct<const W: usize>(rows: &mut Vec<Nat>) -> usize {
    let (chunks, _) = rows.as_chunks_mut::<W>();
    chunks.sort_unstable();
    let mut kept = 0;
    for at in 0..chunks.len() {
        if kept == 0 || chunks[at] != chunks[kept - 1] {
            chunks[kept] = chunks[at];
            kept += 1;
        }
    }
    rows.truncate(kept * W);
    kept
}

fn write_relation(
    out: &mut String,
    writing: &mut Writing,
    document: &Document,
    planned: &Planned,
    rows: &Rows,
    shared: Option<(usize, &Rows)>,
    universes: Option<&mut Universes<Tuples>>,
) {
    let declared = &document.predicates[planned.predicate as usize];
    let inline = rows.inline_width > 0;
    if shared.is_none() && !inline {
        let universes = universes.filter(|_| !structural(planned.predicate));
        write_numbers_of(
            out,
            rows,
            context(declared),
            universes,
            document.dependencies,
        );
        return;
    }
    out.push('[');
    match shared {
        Some((list, contexts)) => {
            out.push_str(&list.to_string());
            out.push(',');
            let context_width = contexts.width;
            let mut positions = Vec::with_capacity(rows.len);
            let mut position = 0;
            for at in 0..rows.len {
                let context = &rows.row(at)[..context_width];
                while contexts.row(position) != context {
                    position += 1;
                }
                positions.push(position as Nat);
            }
            let width = 1 + rows.width - context_width;
            let number = |at: usize, column: usize| match column {
                0 => positions[at],
                _ => rows.row(at)[context_width + column - 1],
            };
            out.push('"');
            let mut runs = Runs::new(out);
            write_tuples(rows.len, width, number, &mut runs);
            runs.end();
            out.push('"');
        }
        None => {
            let universes = universes.filter(|_| !structural(planned.predicate));
            write_numbers_of(
                out,
                rows,
                context(declared),
                universes,
                document.dependencies,
            );
        }
    }
    if inline {
        let mut slot = 0;
        let mut column_values = Vec::with_capacity(rows.len);
        for (column, sort) in declared.columns.iter().enumerate() {
            let Sort::Value(value_type) = sort else {
                continue;
            };
            out.push(',');
            if planned.codings[column] == Coding::Inline {
                column_values.clear();
                column_values.extend((0..rows.len).map(|at| rows.inline(at, slot)));
                top_column(writing, value_type, &column_values, out);
                slot += 1;
            } else {
                out.push_str("\"\"");
            }
        }
    }
    out.push(']');
}

/// `rows` as a `Numbers` string, the positional column of their leading
/// `sorts` as positions where every value is in its universe and that is shorter.
fn write_numbers_of(
    out: &mut String,
    rows: &Rows,
    sorts: &[Sort],
    universes: Option<&mut Universes<Tuples>>,
    dependencies: u32,
) {
    let start = out.len();
    let number = |at: usize, column: usize| rows.row(at)[column];
    out.push('"');
    let mut runs = Runs::new(out);
    write_tuples(rows.len, rows.width, number, &mut runs);
    runs.end();
    out.push('"');
    let (Some(universes), Some((column, universe))) = (universes, positional(sorts)) else {
        return;
    };
    let mut positions: Vec<Nat> = Vec::with_capacity(rows.len);
    let mut tuple: Vec<u32> = Vec::with_capacity(column);
    let mut within: Option<Rc<[u32]>> = None;
    for at in 0..rows.len {
        let row = rows.row(at);
        let leading = sorts[..column]
            .iter()
            .zip(row)
            .map(|(sort, &number)| match sort {
                Sort::Group => dependencies + number as u32,
                _ => number as u32,
            });
        if within.is_none() || !tuple.iter().copied().eq(leading.clone()) {
            tuple.clear();
            tuple.extend(leading);
            within = Some(universes.of(universe, &tuple));
        }
        let Ok(position) = within
            .as_deref()
            .expect("a universe")
            .binary_search(&(row[column] as u32))
        else {
            return;
        };
        positions.push(position as Nat);
    }
    let mut text = String::from('"');
    text.push(POSITIONS);
    let number = |at: usize, at_column: usize| match at_column == column {
        true => positions[at],
        false => rows.row(at)[at_column],
    };
    let mut runs = Runs::new(&mut text);
    write_tuples(rows.len, rows.width, number, &mut runs);
    runs.end();
    text.push('"');
    if text.len() < out.len() - start {
        out.truncate(start);
        out.push_str(&text);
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
