use std::sync::Arc;

use crate::facts::{Value, ValueId, Values};
use crate::query::encode::Writer;
use crate::query::facts::engine::FactEngine;
use crate::query::facts::eval::{Run, Slot};
use crate::query::facts::join::matched;
use crate::query::facts::paths;
use crate::query::facts::plan::{MatchPlan, Plan, RowsPlan, VSort};
use crate::query::facts::rows::Rows;
use crate::query::facts::stream::{self, Indexed, Items, RowItems};
use crate::work::{Done, Work};

/// A run's answer, held binary to be written as it streams.
pub fn answer(run: &Run, plan: &Plan, work: &mut Work) -> Done<Box<dyn Items>> {
    match plan {
        Plan::Rows(plan) => {
            let rows = run.rows(plan, work)?;
            Ok(Box::new(RowItems::new(rows, plan.sorts.clone())))
        }
        Plan::Paths(_) => unreachable!("compile refuses paths as an answer"),
        Plan::Answer(plan) => paths::answer(run, plan, work),
    }
}

/// `countBy`: per key, the input rows the patterns give it for, then those they give none.
pub fn count_by(
    run: &Run,
    (input, slot, plan): (&RowsPlan, usize, &MatchPlan),
    by: &[String],
    subjects: bool,
    work: &mut Work,
) -> Done<Box<dyn Items>> {
    let space = &run.engine.space;
    let values = run.engine.document.values();
    let input_sorts = input.sorts.clone();
    let input = run.rows(input, work)?;
    run.keep(slot, Slot::Rows(input.clone()));
    let width = input.width;
    let key_sort = plan.vars[*plan.select.last().expect("a key")].sort.clone();
    let rows = matched(run, plan, work)?;
    let mut held = work.ticket();
    // Each matched subject once, in row order, and per key the subjects' ordinals.
    let mut keyed_subjects: Vec<u32> = Vec::new();
    let mut keys: Vec<(u32, u32)> = Vec::new();
    let mut last_keyed: Option<u32> = None;
    rows.each(work, &mut |row| {
        let key = match &key_sort {
            VSort::Value(_) => {
                member(values, space.value(row[width]), by).map(|id| space.term(&key_sort, 0, id))
            }
            _ if by.is_empty() => Some(row[width]),
            _ => None,
        };
        let Some(key) = key else {
            return Ok(());
        };
        // Matched terms are of the variables' sorts, which may narrow the input's; read
        // back as the input's, in the same order.
        let subject = row[..width]
            .iter()
            .zip(&plan.vars[..width])
            .zip(&input_sorts)
            .map(|((&term, var), sort)| space.narrow(&var.sort, sort, term).expect("a wider sort"));
        let fresh = last_keyed.is_none_or(|at| {
            let at = at as usize * width;
            !keyed_subjects[at..at + width]
                .iter()
                .copied()
                .eq(subject.clone())
        });
        if fresh {
            held.room(&mut keyed_subjects, width)?;
            keyed_subjects.extend(subject);
            last_keyed = Some(last_keyed.map_or(0, |at| at + 1));
        }
        held.room(&mut keys, 1)?;
        keys.push((key, last_keyed.expect("a subject")));
        Ok(())
    })?;
    drop(rows);
    work.steps(keys.len())?;
    keys.sort_unstable();
    keys.dedup();
    let mut groups: Vec<usize> = Vec::new();
    let mut at = 0;
    while at < keys.len() {
        held.room(&mut groups, 1)?;
        groups.push(at);
        at += keys[at..].partition_point(|key| key.0 == keys[at].0);
    }
    let mut unkeyed: Vec<u32> = Vec::new();
    let mut none = 0;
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
                held.room(&mut unkeyed, width)?;
                unkeyed.extend_from_slice(row);
            }
        }
        Ok(())
    })?;
    let len = groups.len() + usize::from(none > 0);
    let counted = Counted {
        key_sort,
        input_sorts,
        width,
        keyed_subjects,
        keys,
        groups,
        none,
        unkeyed,
        subjects,
        _input: input,
    };
    Ok(Indexed::boxed("countBy", counted, len, write_counted, held))
}

struct Counted {
    key_sort: VSort,
    input_sorts: Vec<VSort>,
    width: usize,
    keyed_subjects: Vec<u32>,
    keys: Vec<(u32, u32)>,
    // Where each key's entries start in `keys`.
    groups: Vec<usize>,
    none: usize,
    unkeyed: Vec<u32>,
    subjects: bool,
    _input: Arc<Rows>,
}

fn write_counted(found: &Counted, at: usize, writer: &mut Writer, engine: &FactEngine) -> Done<()> {
    let width = found.width;
    let subject =
        |writer: &mut Writer, terms: &[u32]| stream::row(writer, engine, &found.input_sorts, terms);
    let Some(&start) = found.groups.get(at) else {
        writer.raw(r#"{"none":"#);
        writer.number(found.none);
        if found.subjects {
            writer.raw(r#","subjects":["#);
            for at in 0..found.none {
                writer.element()?;
                writer.comma(at);
                subject(writer, &found.unkeyed[at * width..(at + 1) * width])?;
            }
            writer.raw("]");
        }
        writer.raw("}");
        return Ok(());
    };
    let end = found
        .groups
        .get(at + 1)
        .copied()
        .unwrap_or(found.keys.len());
    let group = &found.keys[start..end];
    writer.raw(r#"{"count":"#);
    writer.number(group.len());
    writer.raw(r#","key":"#);
    stream::single(writer, engine, &found.key_sort, group[0].0)?;
    if found.subjects {
        writer.raw(r#","subjects":["#);
        for (at, &(_, ordinal)) in group.iter().enumerate() {
            writer.element()?;
            writer.comma(at);
            let at = ordinal as usize * width;
            subject(writer, &found.keyed_subjects[at..at + width])?;
        }
        writer.raw("]");
    }
    writer.raw("}");
    Ok(())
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
