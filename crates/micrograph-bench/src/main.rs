use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use cap::Cap;
use mimalloc::MiMalloc;
use serde::Deserialize;

use micrograph::{
    Engine, HostMarks, LIMITS, Meter, Node, Overlays, Records, RunOptions, Spec, compile,
};

#[global_allocator]
static ALLOCATOR: Cap<MiMalloc> = Cap::new(MiMalloc, usize::MAX);

const USAGE: &str = "usage: micrograph-bench <spec.json> <document.json> <queries.json> <query>";

#[derive(Deserialize)]
struct Query {
    name: String,
    node: serde_json::Value,
}

fn heap() -> usize {
    ALLOCATOR.allocated()
}

fn report(part: &str, bytes: usize) {
    let tenths = bytes * 10 / (1024 * 1024);
    println!("{part:<28} {:>8}.{} MB", tenths / 10, tenths % 10);
}

fn freed(part: &str, release: impl FnOnce()) {
    let before = heap();
    release();
    report(part, before.saturating_sub(heap()));
}

fn replaced(
    part: &str,
    engine: &mut Engine,
    swap: impl FnOnce(&mut Engine, &mut Engine),
) -> Result<(), String> {
    let before = heap();
    let mut fresh = engine.fresh().map_err(failed)?;
    swap(engine, &mut fresh);
    drop(fresh);
    report(part, before.saturating_sub(heap()));
    Ok(())
}

fn read<'a, T>(
    path: &'a str,
    read: impl FnOnce(&'a str) -> std::io::Result<T>,
) -> Result<T, String> {
    read(path).map_err(|problem| format!("{path}: {problem}"))
}

fn failed(fail: micrograph::Fail) -> String {
    format!("{fail:?}")
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [spec, document, queries, name] = &args[..] else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match measure(spec, document, queries, name) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}

// One cold run on a fresh engine per process: the allocator's peak is never reset.
fn measure(spec: &str, document: &str, queries: &str, name: &str) -> Result<(), String> {
    let spec = Arc::new(
        Spec::compile(&read(spec, std::fs::read_to_string)?).map_err(|error| error.to_string())?,
    );
    let queries: Vec<Query> = serde_json::from_str(&read(queries, std::fs::read_to_string)?)
        .map_err(|problem| problem.to_string())?;
    let query = queries
        .into_iter()
        .find(|query| query.name == name)
        .ok_or_else(|| format!("{name} is not in the queries"))?;
    let node = Node::parse(&query.node.to_string()).map_err(failed)?;
    let plan = compile(&spec, &node, &|_| None, LIMITS).map_err(failed)?;
    if !plan.params.is_empty() {
        return Err(format!(
            "{name} takes parameters, which the bench does not pass"
        ));
    }
    let start = heap();
    let setup_peak = ALLOCATOR.max_allocated();
    let bytes = read(document, std::fs::read)?;
    let records = Arc::new(Records::parse(&spec, &bytes).map_err(failed)?);
    drop(bytes);
    let mut engine = Engine::new(spec, records, HostMarks::default()).map_err(failed)?;
    let options = RunOptions {
        params: Default::default(),
        limits: LIMITS,
        meter: Meter {
            budget: f64::INFINITY,
            time_limit_ms: f64::INFINITY,
            memory_limit: f64::INFINITY,
            asked: Instant::now(),
        },
    };
    let started = Instant::now();
    let answer = engine
        .run(&node, &plan, &options, Overlays::default())
        .map_err(failed)?;
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    if let Err(failure) = &answer.outcome {
        return Err(format!(
            "{name} failed: {}: {}",
            failure.kind, failure.message
        ));
    }
    if ALLOCATOR.max_allocated() <= setup_peak {
        return Err(
            "The heap peaked before the document was read, so the run's peak is unknown".into(),
        );
    }
    let peak = ALLOCATOR.max_allocated().saturating_sub(start);
    let live = heap().saturating_sub(start);
    println!("{name}: {ms:.0} ms");
    report("peak heap", peak);
    report("live after the run", live);
    report("peak over live", peak.saturating_sub(live));
    freed("answer", || drop(answer));
    replaced("subject index, over fresh", &mut engine, |engine, fresh| {
        std::mem::swap(&mut engine.space.index, &mut fresh.space.index)
    })?;
    replaced("space caches, over fresh", &mut engine, |engine, fresh| {
        std::mem::swap(&mut engine.space, &mut fresh.space)
    })?;
    replaced("other caches, over fresh", &mut engine, std::mem::swap)?;
    let records = engine.records.clone();
    let spec = engine.spec.clone();
    freed("fresh engine", || drop(engine));
    drop(spec);
    let records = Arc::try_unwrap(records).map_err(|_| "The records are still shared")?;
    let mut interner = None;
    freed("records but the interner", || {
        interner = Some(records.into_interner())
    });
    freed("interner", || drop(interner));
    Ok(())
}
