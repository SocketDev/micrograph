use std::time::Instant;

use micrograph::facts::Document;
use micrograph::workspace::{cut, lockfile_form_breaks, project};
use micrograph::{Meter, Work};

use crate::{mb, peak, peak_from_now};

/// Times W13, every workspace's projection and a cut of the first direct
/// dependency of the first graph's first group, each with the most it
/// allocated above the document.
pub(crate) fn checked(doc: &Document, meter: &Meter) -> Result<(), String> {
    let mut work = Work::new("checks", meter);
    timed("W13", || {
        let breaks = lockfile_form_breaks(doc, &mut work).map_err(refused)?;
        Ok(format!("{} breaks", breaks.len()))
    })?;
    timed("project", || {
        let mut records = 0;
        for graph in 0..doc.graphs().len() as u32 {
            for projection in project(doc, graph, &mut work).map_err(refused)? {
                records += projection.records.len();
            }
        }
        Ok(format!("{records} records"))
    })?;
    let Some(dependency) = first_direct(doc) else {
        return Ok(());
    };
    timed("cut", || {
        let cut = cut(doc, 0, 0, &[dependency], &mut work).map_err(refused)?;
        Ok(format!(
            "{} of {} dependencies left, {} dropped",
            cut.document.dependencies(),
            doc.dependencies(),
            cut.dropped
        ))
    })
}

fn refused<T>(_: T) -> String {
    "the check refused".to_string()
}

fn timed(name: &str, run: impl FnOnce() -> Result<String, String>) -> Result<(), String> {
    let held = peak_from_now();
    let started = Instant::now();
    let shown = run()?;
    println!(
        "{name} {:.0} ms, peak {} MB above the document, {shown}",
        started.elapsed().as_secs_f64() * 1000.0,
        mb((peak() - held) as f64)
    );
    Ok(())
}

fn first_direct(doc: &Document) -> Option<u32> {
    let group = doc.graphs().first()?.relation(doc.predicate("group")?)?;
    let at = group
        .column(0)
        .iter()
        .position(|&workspace| workspace == 0)?;
    let first = group.column(2)[at];
    let direct = doc.define(doc.predicate("direct")?);
    let at = direct.column(0).partition_point(|&group| group < first);
    (direct.column(0).get(at) == Some(&first)).then(|| direct.column(1)[at])
}
