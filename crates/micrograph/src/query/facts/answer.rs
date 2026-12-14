use serde_json::{Value as Json, json};

use crate::query::facts::eval::Run;
use crate::query::facts::paths;
use crate::query::facts::plan::{AnswerPlan, Plan, VSort};
use crate::query::facts::rows::Rows;
use crate::query::facts::space::json_of;
use crate::work::{Done, Work};

/// A run's value and its caveat.
pub struct Answer {
    pub value: Json,
    pub unresolved: Vec<u32>,
    pub incomplete: Vec<u32>,
}

pub fn answer(run: &Run, plan: &Plan, work: &mut Work) -> Done<Answer> {
    let value = match plan {
        Plan::Rows(plan) => {
            let rows = run.rows(plan, work)?;
            rows_json(run, &plan.sorts, &rows, work)?
        }
        Plan::Paths(_) => json!({"paths": true}),
        Plan::Answer(plan) => answer_plan(run, plan, work)?,
    };
    let (unresolved, incomplete) = run.caveat();
    Ok(Answer {
        value,
        unresolved,
        incomplete,
    })
}

fn answer_plan(run: &Run, plan: &AnswerPlan, work: &mut Work) -> Done<Json> {
    match plan {
        AnswerPlan::Let { slot, value, body } => {
            run.bind(*slot, value, work)?;
            answer_plan(run, body, work)
        }
        other => paths::answer(run, other, work),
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
