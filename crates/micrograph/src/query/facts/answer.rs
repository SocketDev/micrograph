use serde_json::{Value as Json, json};

use crate::facts::{Value, ValueId, Values};
use crate::query::facts::eval::{Run, Slot};
use crate::query::facts::join::matched;
use crate::query::facts::paths;
use crate::query::facts::plan::{MatchPlan, Plan, RowsPlan, VSort};
use crate::query::facts::rows::Rows;
use crate::query::facts::space::json_of;
use crate::work::{Done, Ticket, Work};

/// A run's value and its caveat.
pub struct Answer {
    pub value: Json,
    pub unresolved: Vec<u32>,
    pub incomplete: Vec<u32>,
    _held: Ticket,
}

pub fn answer(run: &Run, plan: &Plan, work: &mut Work) -> Done<Answer> {
    let value = match plan {
        Plan::Rows(plan) => {
            let rows = run.rows(plan, work)?;
            rows_json(run, &plan.sorts, &rows, work)?
        }
        Plan::Paths(_) => unreachable!("compile refuses paths as an answer"),
        Plan::Answer(plan) => paths::answer(run, plan, work)?,
    };
    let (unresolved, incomplete) = run.caveat();
    let bytes = json_bytes(&value) + (unresolved.len() + incomplete.len()) * size_of::<u32>();
    Ok(Answer {
        value,
        unresolved,
        incomplete,
        _held: work.take(bytes)?,
    })
}

// What a JSON tree holds on the heap, near enough to count an answer against the memory limit.
fn json_bytes(json: &Json) -> usize {
    match json {
        Json::String(text) => text.capacity(),
        Json::Array(items) => {
            items.capacity() * size_of::<Json>() + items.iter().map(json_bytes).sum::<usize>()
        }
        Json::Object(members) => members
            .iter()
            .map(|(key, value)| {
                key.capacity() + size_of::<Json>() + 3 * size_of::<usize>() + json_bytes(value)
            })
            .sum(),
        _ => 0,
    }
}

/// One term: a word's index, a node's number, a workspace's graph and number, or a value.
pub fn term_json(run: &Run, sort: &VSort, term: u32, out: &mut Vec<Json>) {
    let space = &run.engine.space;
    match sort {
        VSort::Group => out.push(json!(term - space.dependencies)),
        VSort::Workspace => {
            let (graph, workspace) = space.workspace(term);
            out.push(json!(graph));
            out.push(json!(workspace));
        }
        VSort::Value(_) => out.push(json_of(run.engine.document.values().get(space.value(term)))),
        _ => out.push(json!(term)),
    }
}

pub fn row_json(run: &Run, sorts: &[VSort], row: &[u32]) -> Json {
    let mut out = Vec::new();
    for (sort, &term) in sorts.iter().zip(row) {
        term_json(run, sort, term, &mut out);
    }
    Json::Array(out)
}

pub fn rows_json(run: &Run, sorts: &[VSort], rows: &Rows, work: &mut Work) -> Done<Json> {
    let mut out = Vec::new();
    rows.each(work, &mut |row| {
        out.push(row_json(run, sorts, row));
        Ok(())
    })?;
    Ok(Json::Array(out))
}

/// `countBy`: per key, the input rows the patterns give it for, then those they give none.
pub fn count_by(
    run: &Run,
    (input, slot, plan): (&RowsPlan, usize, &MatchPlan),
    by: &[String],
    subjects: bool,
    work: &mut Work,
) -> Done<Json> {
    let space = &run.engine.space;
    let values = run.engine.document.values();
    let input = run.rows(input, work)?;
    run.keep(slot, Slot::Rows(input.clone()));
    let width = input.width;
    let key_sort = &plan.vars[*plan.select.last().expect("a key")].sort;
    let rows = matched(run, plan, work)?;
    let mut held = work.ticket();
    // Each matched subject once, in row order, and per key the subjects' ordinals.
    let mut keyed_subjects: Vec<u32> = Vec::new();
    let mut keys: Vec<(u32, u32)> = Vec::new();
    let mut last_keyed: Option<u32> = None;
    rows.each(work, &mut |row| {
        let key = match key_sort {
            VSort::Value(_) => {
                member(values, space.value(row[width]), by).map(|id| space.term(key_sort, 0, id))
            }
            _ if by.is_empty() => Some(row[width]),
            _ => None,
        };
        let Some(key) = key else {
            return Ok(());
        };
        let subject = &row[..width];
        let fresh = last_keyed.is_none_or(|at| {
            let at = at as usize * width;
            keyed_subjects[at..at + width] != *subject
        });
        if fresh {
            held.room(&mut keyed_subjects, width)?;
            keyed_subjects.extend_from_slice(subject);
            last_keyed = Some(last_keyed.map_or(0, |at| at + 1));
        }
        held.room(&mut keys, 1)?;
        keys.push((key, last_keyed.expect("a subject")));
        Ok(())
    })?;
    work.steps(keys.len())?;
    keys.sort_unstable();
    keys.dedup();
    let input_sorts: Vec<VSort> = plan.vars[..width]
        .iter()
        .map(|var| var.sort.clone())
        .collect();
    let mut out = Vec::new();
    for group in keys.chunk_by(|x, y| x.0 == y.0) {
        let mut key = Vec::new();
        term_json(run, key_sort, group[0].0, &mut key);
        let mut item = json!({"count": group.len(), "key": key.pop().expect("one term")});
        if subjects {
            let listed: Vec<Json> = group
                .iter()
                .map(|&(_, at)| {
                    let at = at as usize * width;
                    row_json(run, &input_sorts, &keyed_subjects[at..at + width])
                })
                .collect();
            item["subjects"] = Json::Array(listed);
        }
        out.push(item);
    }
    let mut none = 0;
    let mut listed = Vec::new();
    let mut next = 0;
    input.each(work, &mut |row| {
        while next * width < keyed_subjects.len()
            && keyed_subjects[next * width..(next + 1) * width] < *row
        {
            next += 1;
        }
        let keyed = next * width < keyed_subjects.len()
            && keyed_subjects[next * width..(next + 1) * width] == *row;
        if !keyed {
            none += 1;
            if subjects {
                listed.push(row_json(run, &input_sorts, row));
            }
        }
        Ok(())
    })?;
    if none > 0 {
        let mut item = json!({ "none": none });
        if subjects {
            item["subjects"] = Json::Array(listed);
        }
        out.push(item);
    }
    Ok(Json::Array(out))
}

/// The value `by`'s names reach in turn from `value`, if each names a member of an object.
fn member(values: &Values, mut value: ValueId, by: &[String]) -> Option<ValueId> {
    for name in by {
        let Value::Object(object) = values.get(value) else {
            return None;
        };
        value = object.ids().find(|(member, _)| member == name)?.1;
    }
    Some(value)
}
