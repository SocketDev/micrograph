use serde_json::Value as Json;

use crate::query::facts::eval::{PathsValue, Run};
use crate::query::facts::plan::AnswerPlan;
use crate::query::facts::rows::Rows;
use crate::work::{Done, Work, error};

pub fn sources(run: &Run, paths: &PathsValue, work: &mut Work) -> Done<Rows> {
    let _ = (run, paths, work);
    error("sources")
}

pub fn reach(
    run: &Run,
    packages: &Rows,
    depth: Option<u32>,
    within: Option<&Rows>,
    dependents: bool,
    work: &mut Work,
) -> Done<Rows> {
    let _ = (run, packages, depth, within, dependents, work);
    error("reach")
}

pub fn introduced(run: &Run, packages: &Rows, work: &mut Work) -> Done<Rows> {
    let _ = (run, packages, work);
    error("introduced")
}

pub fn answer(run: &Run, plan: &AnswerPlan, work: &mut Work) -> Done<Json> {
    let _ = (run, plan, work);
    error("answer")
}
