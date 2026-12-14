use std::alloc::{GlobalAlloc, Layout};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use serde::Deserialize;
use tikv_jemallocator::Jemalloc;

use micrograph::{
    Answer, Engine, HostMarks, LIMITS, Memory, Meter, Node, Overlays, ParamValue, Plan,
    RUN_CHUNK_BYTES, Records, Registry, RunOptions, Spec, Stats, ValuesBuilder, compile,
};

mod bridge;
mod checks;
mod concurrent;

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
// Off, threads allocating at once no longer contend on the counters; LIVE and PEAK then mean nothing.
static COUNTING: AtomicBool = AtomicBool::new(true);
// The live bytes when the audited run started, and the most any allocation of it passed what it counted by.
static START: AtomicUsize = AtomicUsize::new(usize::MAX);
static EXCESS: AtomicUsize = AtomicUsize::new(0);
static TRACED: AtomicUsize = AtomicUsize::new(0);
static TRACING: AtomicBool = AtomicBool::new(false);
static TRACE_FROM: AtomicUsize = AtomicUsize::new(usize::MAX);

fn grew(by: usize) {
    if !COUNTING.load(Ordering::Relaxed) {
        return;
    }
    let now = LIVE.fetch_add(by, Ordering::Relaxed) + by;
    PEAK.fetch_max(now, Ordering::Relaxed);
    audit(now, by);
}

fn shrank(by: usize) {
    if COUNTING.load(Ordering::Relaxed) {
        LIVE.fetch_sub(by, Ordering::Relaxed);
    }
}

pub(crate) fn uncounted() {
    COUNTING.store(false, Ordering::Relaxed);
}

fn audit(now: usize, by: usize) {
    let start = START.load(Ordering::Relaxed);
    if start == usize::MAX || TRACING.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: the bench runs one query at a time on this thread.
    let Some(counted) = (unsafe { micrograph::audit::counted() }) else {
        return;
    };
    let excess = now.saturating_sub(start).saturating_sub(counted);
    if excess <= EXCESS.load(Ordering::Relaxed) {
        return;
    }
    EXCESS.store(excess, Ordering::Relaxed);
    let traced = TRACED.load(Ordering::Relaxed);
    if excess >= TRACE_FROM.load(Ordering::Relaxed) && excess > traced + traced / 4 {
        TRACING.store(true, Ordering::Relaxed);
        TRACED.store(excess, Ordering::Relaxed);
        let trace = std::backtrace::Backtrace::force_capture().to_string();
        if std::env::var_os("AUDIT_RAW").is_some() {
            eprintln!("{trace}");
        }
        let frames: Vec<&str> = trace
            .lines()
            .map(str::trim)
            .filter(|line| line.contains("crates/micrograph/src/") && !line.contains("src/work.rs"))
            .map(|line| line.rsplit("crates/micrograph/src/").next().unwrap_or(line))
            .take(6)
            .collect();
        eprintln!(
            "excess {} MB, allocating {} MB:\n    {}",
            mb(excess as f64),
            mb(by as f64),
            frames.join("\n    ")
        );
        TRACING.store(false, Ordering::Relaxed);
    }
}

// SAFETY: forwards every call to jemalloc unchanged; only counts the sizes.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let at = unsafe { Jemalloc.alloc(layout) };
        if !at.is_null() {
            grew(layout.size());
        }
        at
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let at = unsafe { Jemalloc.alloc_zeroed(layout) };
        if !at.is_null() {
            grew(layout.size());
        }
        at
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        unsafe { Jemalloc.dealloc(at, layout) };
        shrank(layout.size());
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let moved = unsafe { Jemalloc.realloc(at, layout, size) };
        if !moved.is_null() {
            match size.checked_sub(layout.size()) {
                // A move holds both blocks at once.
                Some(_) if moved != at => {
                    grew(size);
                    shrank(layout.size());
                }
                Some(more) => grew(more),
                None => shrank(layout.size() - size),
            }
        }
        moved
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn live() -> usize {
    LIVE.load(Ordering::Relaxed)
}

pub(crate) fn peak_from_now() -> usize {
    let now = live();
    PEAK.store(now, Ordering::Relaxed);
    now
}

pub(crate) fn peak() -> usize {
    PEAK.load(Ordering::Relaxed)
}

const USAGE: &str = "usage: micrograph-bench <dir> list
       micrograph-bench <dir> <query> cold|warm <runs>
       micrograph-bench <dir> <query> mem
       micrograph-bench <dir> <query> digest
       micrograph-bench <dir> <query> stream
       micrograph-bench <dir> <query> bound
       micrograph-bench <dir> session <rounds> [revised]
       micrograph-bench <dir> concurrent one|free|many <clients> <rounds>
       micrograph-bench bridge <spec.json> <document.json> <registry.json>...

<dir> holds spec.json, doc.json, queries.json ({params, queries: [{name, node}]})
and optionally overlays.json ([{name, starts, paths, texts}]) with declarations.json,
the overlays' declaration block, its records by their members' names.
MEMORY_LIMIT_MB sets each run's memory limit; ENGINE_MEMORY_MB, the engine's.
HOST_MARKS names the overlays whose subjects the host could not resolve, comma-separated.
CACHE_LIMIT_MB sets the cache limit of `mem`, `session` and each engine of `concurrent`.
`bound` runs the query under a fraction of each limit it needs warm, and reports how far
each refusal passed its limit and how far its allocations passed the bytes it counted;
AUDIT_TRACE_MB prints where allocations first pass what is counted by that much.
`stream` reads a cold run's chunks as a host would, dropping each, and reports when the
first came, the whole run's time and the most it allocated.
`session` runs every query in turn on one engine, `rounds` times, and reports per round
what the runs built and what the cache keeps; `revised` sends each run the overlays
under a new revision, as a host whose overlays change between runs does.
`bridge` loads a document's records and overlays, the registries its built-ins, then
bridges them to facts, and reports each step's time and the most it allocated.
`concurrent` runs every query in turn from each of a number of clients at once, for
each count in the comma-separated `clients`, after a warm round: on one engine
locked per call as a host does, on one engine running them at once, or on an engine
of its own per client. It reports throughput and latency of the runs that end ok,
those that fail, the most the runs allocated together and what the cache keeps.
`free` runs its cold round from every client at once too, and reports how often
runs waited on another's build of an entry and how many of those used it.
Runs have no memory limit of their own unless MEMORY_LIMIT_MB sets one.
UNCOUNTED turns off counting allocations, so clients allocating at once do not contend
on the counters; it then reports no bytes.";

#[derive(Deserialize)]
struct Query {
    name: String,
    node: serde_json::Value,
}

#[derive(Deserialize)]
pub(crate) struct Queries {
    #[serde(default)]
    pub(crate) params: HashMap<String, Vec<String>>,
    queries: Vec<Query>,
}

#[derive(Deserialize)]
struct Overlay {
    name: String,
    starts: Vec<u32>,
    paths: Vec<i32>,
    texts: Vec<String>,
}

struct Setup {
    spec: Arc<Spec>,
    records: Arc<Records>,
    overlays: Overlays,
    node: Node,
    plan: Plan,
    params: HashMap<String, Vec<String>>,
}

pub(crate) fn mb(bytes: f64) -> String {
    format!("{:.2}", bytes / (1024.0 * 1024.0))
}

impl Queries {
    fn read(dir: &str) -> Result<Queries, String> {
        serde_json::from_str(&read(&format!("{dir}/queries.json"))?).map_err(|e| e.to_string())
    }
}

pub(crate) fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|problem| format!("{path}: {problem}"))
}

pub(crate) fn failed(fail: micrograph::Fail) -> String {
    format!("{fail:?}")
}

pub(crate) fn overlays(dir: &str, spec: &Spec) -> Result<Overlays, String> {
    let path = format!("{dir}/overlays.json");
    if !std::fs::exists(&path).map_err(|problem| problem.to_string())? {
        return Ok(Overlays::default());
    }
    let listed: Vec<Overlay> = serde_json::from_str(&read(&path)?).map_err(|e| e.to_string())?;
    let mut overlays = Overlays {
        present: true,
        revision: 1.0,
        ..Overlays::default()
    };
    let subjects: Vec<String> = spec
        .subjects
        .iter()
        .map(|subject| subject.name.clone())
        .collect();
    let declarations = read(&format!("{dir}/declarations.json"))
        .map_err(|problem| format!("overlays.json needs declarations.json: {problem}"))?;
    overlays.declare(&Registry::declared(&declarations, &subjects, &[]).map_err(|e| e.0)?);
    for Overlay {
        name,
        starts,
        paths,
        texts,
    } in listed
    {
        let values = ValuesBuilder::listed(&starts, &paths, &texts)
            .ok_or_else(|| format!("The values of {name} do not start where their paths do"))?;
        overlays.values.insert(name, Arc::new(values));
    }
    Ok(overlays)
}

impl Setup {
    fn read(dir: &str, name: &str) -> Result<Setup, String> {
        let spec = Spec::compile(&read(&format!("{dir}/spec.json"))?).map_err(|e| e.to_string())?;
        let spec = Arc::new(spec);
        let queries = Queries::read(dir)?;
        let query = queries
            .queries
            .iter()
            .find(|query| query.name == name)
            .ok_or_else(|| format!("{name} is not in the queries"))?;
        let overlays = overlays(dir, &spec)?;
        let node = Node::parse(&query.node.to_string()).map_err(failed)?;
        let declared = |name: &str| overlays.declared.get(name).cloned();
        let plan = compile(&spec, &node, &declared, LIMITS).map_err(failed)?;
        let document = format!("{dir}/doc.json");
        let bytes = std::fs::read(&document).map_err(|problem| format!("{document}: {problem}"))?;
        let records = Arc::new(Records::parse(&spec, &bytes).map_err(failed)?);
        Ok(Setup {
            spec,
            records,
            overlays,
            node,
            plan,
            params: queries.params,
        })
    }

    fn engine(&self) -> Result<Arc<Engine>, String> {
        engine_of(&self.spec, self.records.clone(), &self.overlays)
    }

    fn options(&self) -> Result<RunOptions, String> {
        let memory_limit = memory_limit()?;
        let mut params = micrograph::Params::default();
        for name in &self.plan.params {
            let values = self
                .params
                .get(name)
                .ok_or_else(|| format!("The queries give no parameter {name}"))?;
            params.insert(name.clone(), ParamValue::Many(values.clone()));
        }
        Ok(RunOptions {
            params,
            limits: LIMITS,
            meter: Meter {
                budget: f64::INFINITY,
                time_limit_ms: f64::INFINITY,
                memory_limit,
                asked: Instant::now(),
            },
        })
    }

    fn limited(&self, engine: &Engine, meter: Meter) -> Result<Answer, String> {
        let options = RunOptions {
            meter,
            ..self.options()?
        };
        engine
            .run(&self.node, &self.plan, &options, self.overlays.clone())
            .map_err(failed)
    }

    fn run(&self, engine: &Engine) -> Result<Answer, String> {
        let options = self.options()?;
        let answer = engine
            .run(&self.node, &self.plan, &options, self.overlays.clone())
            .map_err(failed)?;
        if let Err(failure) = &answer.outcome {
            return Err(format!("failed: {}: {}", failure.kind, failure.message));
        }
        Ok(answer)
    }
}

pub(crate) fn plans(
    spec: &Spec,
    overlays: &Overlays,
    queries: &Queries,
) -> Result<Vec<(String, Node, Plan)>, String> {
    let declared = |name: &str| overlays.declared.get(name).cloned();
    queries
        .queries
        .iter()
        .map(|query| {
            let node = Node::parse(&query.node.to_string()).map_err(failed)?;
            let plan = compile(spec, &node, &declared, LIMITS).map_err(failed)?;
            Ok((query.name.clone(), node, plan))
        })
        .collect()
}

pub(crate) fn engine_of(
    spec: &Arc<Spec>,
    records: Arc<Records>,
    overlays: &Overlays,
) -> Result<Arc<Engine>, String> {
    let names: Vec<String> = std::env::var("HOST_MARKS")
        .map(|names| {
            names
                .split(',')
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let registered = |name: &str| overlays.kind_of(name).is_some();
    let marks = HostMarks::new(names, Some(&registered)).map_err(failed)?;
    Engine::new(spec.clone(), records, marks).map_err(failed)
}

fn megabytes(name: &str) -> Result<Option<f64>, String> {
    std::env::var(name)
        .ok()
        .map(|mb| match mb.parse::<f64>() {
            Ok(megabytes) if megabytes >= 0.0 => Ok(megabytes * 1024.0 * 1024.0),
            _ => Err(format!("{name} is no number of megabytes: {mb}")),
        })
        .transpose()
}

pub(crate) fn memory_limit() -> Result<f64, String> {
    Ok(megabytes("MEMORY_LIMIT_MB")?.unwrap_or(f64::INFINITY))
}

fn main() -> ExitCode {
    match megabytes("ENGINE_MEMORY_MB") {
        Ok(Some(limit)) => Memory::engine().set_limit(limit),
        Ok(None) => {}
        Err(problem) => {
            eprintln!("{problem}");
            return ExitCode::FAILURE;
        }
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match &args[..] {
        [dir, list] if list == "list" => listed(dir),
        [dir, name, round, runs] if round == "cold" || round == "warm" => runs
            .parse::<usize>()
            .map_err(|_| USAGE.to_string())
            .and_then(|runs| timed(dir, name, round == "warm", runs)),
        [dir, name, mem] if mem == "mem" => measured(dir, name),
        [dir, name, digest] if digest == "digest" => digested(dir, name),
        [dir, name, stream] if stream == "stream" => streamed(dir, name),
        [dir, name, bound] if bound == "bound" => bounded(dir, name),
        [dir, session, rounds, revised @ ..]
            if session == "session" && matches!(revised, [] | [_]) =>
        {
            let revised = revised.first().map(String::as_str);
            match (rounds.parse::<usize>(), revised) {
                (Ok(rounds), None | Some("revised")) => sessions(dir, rounds, revised.is_some()),
                _ => Err(USAGE.to_string()),
            }
        }
        [dir, concurrent, mode, clients, rounds] if concurrent == "concurrent" => rounds
            .parse::<usize>()
            .map_err(|_| USAGE.to_string())
            .and_then(|rounds| concurrent::concurrent(dir, mode, clients, rounds)),
        [mode, spec, document, registries @ ..] if mode == "bridge" && !registries.is_empty() => {
            bridge::bridged(spec, document, registries)
        }
        _ => Err(USAGE.to_string()),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}

fn listed(dir: &str) -> Result<(), String> {
    let queries = Queries::read(dir)?;
    for query in queries.queries {
        println!("{}", query.name);
    }
    Ok(())
}

fn timed(dir: &str, name: &str, warm: bool, runs: usize) -> Result<(), String> {
    let setup = Setup::read(dir, name)?;
    let mut kept = None;
    let mut ms = Vec::with_capacity(runs);
    for _ in 0..runs.max(1) {
        if !warm {
            kept = None;
        }
        let engine = match &mut kept {
            Some(engine) => engine,
            None => {
                let engine = setup.engine()?;
                if warm {
                    setup.run(&engine)?;
                }
                kept.insert(engine)
            }
        };
        let started = Instant::now();
        let answer = setup.run(engine)?;
        ms.push(started.elapsed().as_secs_f64() * 1000.0);
        drop(std::hint::black_box(answer));
    }
    ms.sort_by(f64::total_cmp);
    let round = if warm { "warm" } else { "cold" };
    println!(
        "{name} {round}: runs {} min {:.1} median {:.1} ms",
        ms.len(),
        ms[0],
        ms[ms.len() / 2]
    );
    Ok(())
}

pub(crate) fn cache_limit(engine: &Engine) -> Result<(), String> {
    if let Some(limit) = megabytes("CACHE_LIMIT_MB")? {
        engine.ledger().set_limit(limit);
    }
    Ok(())
}

fn sessions(dir: &str, rounds: usize, revised: bool) -> Result<(), String> {
    let queries = Queries::read(dir)?;
    let first = queries.queries.first().ok_or("no queries")?;
    let setup = Setup::read(dir, &first.name)?;
    let engine = setup.engine()?;
    cache_limit(&engine)?;
    println!("cache limit {} MB", mb(engine.ledger().limit()));
    let plans = plans(&setup.spec, &setup.overlays, &queries)?;
    if revised && !setup.overlays.present {
        return Err(
            "revised needs overlays.json: without overlays no entry reads a revision".into(),
        );
    }
    let mut overlays = setup.overlays.clone();
    for round in 0..rounds {
        let (mut built, mut found, mut most, mut failed_runs) = (0.0, 0, 0, 0);
        for (_, node, plan) in &plans {
            if revised {
                overlays.revision += 1.0;
            }
            let mut params = micrograph::Params::default();
            for name in &plan.params {
                let values = setup.params.get(name).cloned().unwrap_or_default();
                params.insert(name.clone(), ParamValue::Many(values));
            }
            let options = RunOptions {
                params,
                ..setup.options()?
            };
            let answer = engine
                .run(node, plan, &options, overlays.clone())
                .map_err(failed)?;
            failed_runs += usize::from(answer.outcome.is_err());
            built += answer.stats.built;
            found += usize::from(answer.stats.built == 0.0);
            most = most.max(engine.ledger().bytes());
        }
        println!(
            "round {round}: runs {} built nothing {found} failed {failed_runs} built {} MB cache kept {} MB, after a run at most {} MB",
            plans.len(),
            mb(built),
            mb(engine.ledger().bytes() as f64),
            mb(most as f64)
        );
    }
    Ok(())
}

fn digested(dir: &str, name: &str) -> Result<(), String> {
    let setup = Setup::read(dir, name)?;
    let engine = setup.engine()?;
    let options = setup.options()?;
    let mut cursor = engine
        .start(&setup.node, &setup.plan, &options, setup.overlays.clone())
        .map_err(failed)?;
    let mut hasher = DefaultHasher::new();
    let mut listed = 0.0;
    loop {
        let chunk = cursor
            .next(&engine, RUN_CHUNK_BYTES, usize::MAX)
            .map_err(failed)?;
        if !chunk.end {
            chunk.json.hash(&mut hasher);
            let meter = &options.meter;
            let mut listings = Vec::new();
            for set in &chunk.handles.sets {
                listings.push(engine.subject_paths(set, meter, usize::MAX));
            }
            for universe in &chunk.handles.universes {
                listings.push(engine.universe_listing(universe, meter, usize::MAX));
            }
            for listing in listings {
                let (listing, steps) = without_stats(&listing.map_err(failed)?)?;
                if listing["ok"] != true {
                    return Err(format!("listing failed: {listing}"));
                }
                listing.to_string().hash(&mut hasher);
                listed += steps;
            }
            continue;
        }
        let (end, steps) = without_stats(&chunk.json)?;
        if end["status"] != "ok" {
            return Err(format!("failed: {end}"));
        }
        end.to_string().hash(&mut hasher);
        println!(
            "{name}: digest {:016x} steps {steps} listing steps {listed}",
            hasher.finish()
        );
        return Ok(());
    }
}

fn streamed(dir: &str, name: &str) -> Result<(), String> {
    let setup = Setup::read(dir, name)?;
    let engine = setup.engine()?;
    let options = setup.options()?;
    let start = peak_from_now();
    let started = Instant::now();
    let mut cursor = engine
        .start(&setup.node, &setup.plan, &options, setup.overlays.clone())
        .map_err(failed)?;
    let (mut first, mut chunks, mut bytes) = (None, 0, 0);
    loop {
        let chunk = cursor
            .next(&engine, RUN_CHUNK_BYTES, usize::MAX)
            .map_err(failed)?;
        first.get_or_insert_with(|| started.elapsed().as_secs_f64() * 1000.0);
        if chunk.end {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            let end: serde_json::Value =
                serde_json::from_str(&chunk.json).map_err(|e| e.to_string())?;
            println!(
                "{name} stream: first {:.1} ms, total {ms:.1} ms, chunks {chunks}, items {} MB, held {} MB | peak {} MB, {}",
                first.unwrap_or(ms),
                mb(bytes as f64),
                mb(end["stats"]["held"].as_f64().unwrap_or(0.0)),
                mb(peak().saturating_sub(start) as f64),
                end["status"]
            );
            return Ok(());
        }
        chunks += 1;
        bytes += chunk.json.len();
    }
}

fn without_stats(json: &str) -> Result<(serde_json::Value, f64), String> {
    let mut value: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let steps = value["stats"]["steps"]
        .as_f64()
        .ok_or_else(|| format!("no steps in {json}"))?;
    if let Some(value) = value.as_object_mut() {
        value.remove("stats");
    }
    Ok((value, steps))
}

fn row(part: &str, bytes: usize) {
    println!("  {part:<30} {:>10} MB", mb(bytes as f64));
}

fn freed(part: &str, release: impl FnOnce()) -> usize {
    let before = live();
    release();
    let bytes = before.saturating_sub(live());
    row(part, bytes);
    bytes
}

fn measured(dir: &str, name: &str) -> Result<(), String> {
    let before_setup = live();
    let setup = Setup::read(dir, name)?;
    let setup_bytes = live().saturating_sub(before_setup);
    let engine = setup.engine()?;
    cache_limit(&engine)?;
    for round in ["cold", "warm"] {
        let start = peak_from_now();
        let started = Instant::now();
        let answer = setup.run(&engine)?;
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        let run_peak = peak().saturating_sub(start);
        let with_answer = live();
        let stats = &answer.stats;
        let (steps, held, built) = (stats.steps, stats.held, stats.built);
        drop(answer);
        let after = live();
        println!(
            "{name} {round}: {ms:.1} ms, steps {steps}, held {} MB, built {} MB | peak {} MB, answer {} MB, kept {} MB",
            mb(held),
            mb(built),
            mb(run_peak as f64),
            mb(with_answer as f64 - after as f64),
            mb(after as f64 - start as f64),
        );
    }
    println!("{name} parts, bytes each frees when dropped:");
    let before_parts = live();
    let mut listed = 0;
    let engine = Arc::try_unwrap(engine).map_err(|_| "the engine is still shared".to_string())?;
    for (part, value) in engine.parts() {
        listed += freed(part, || drop(value));
    }
    let mut total = before_parts.saturating_sub(live());
    row("engine (unlisted)", total.saturating_sub(listed));
    let Setup {
        spec,
        records,
        overlays,
        node,
        plan,
        params,
    } = setup;
    total += freed("query", || drop((node, plan, params)));
    total += freed("overlays", || drop(overlays));
    total += freed("records", || drop(records));
    total += freed("spec", || drop(spec));
    row("total", total);
    row("setup read", setup_bytes);
    Ok(())
}

fn bounded(dir: &str, name: &str) -> Result<(), String> {
    if let Ok(from) = std::env::var("AUDIT_TRACE_MB") {
        let from = from
            .parse::<f64>()
            .map_err(|_| format!("AUDIT_TRACE_MB is no number: {from}"))?;
        TRACE_FROM.store((from * 1048576.0) as usize, Ordering::Relaxed);
    }
    let budget = match std::env::var("AUDIT_BUDGET") {
        Ok(budget) => budget
            .parse::<f64>()
            .map_err(|_| format!("AUDIT_BUDGET is no number: {budget}"))?,
        Err(_) => f64::INFINITY,
    };
    let setup = Setup::read(dir, name)?;
    let unlimited = || Meter {
        budget,
        time_limit_ms: f64::INFINITY,
        memory_limit: f64::INFINITY,
        asked: Instant::now(),
    };
    let mut engine = setup.engine()?;
    let cold = audited(&setup, &engine, unlimited())?;
    report(name, "cold", &cold, None);
    let warm = audited(&setup, &engine, unlimited())?;
    report(name, "warm", &warm, None);
    let Stats {
        steps, held, ms, ..
    } = warm.answer.stats;
    let cases = [
        ("memory/4 cold", "memory", held / 4.0, true),
        ("memory/4", "memory", held / 4.0, false),
        ("memory/2", "memory", held / 2.0, false),
        ("steps/4", "steps", (steps / 4.0).floor(), false),
        ("time/4", "time", ms / 4.0, false),
    ];
    for (case, limit, value, fresh) in cases {
        let mut meter = unlimited();
        match limit {
            "memory" => meter.memory_limit = value,
            "steps" => meter.budget = value,
            _ => meter.time_limit_ms = value,
        }
        if fresh {
            engine = setup.engine()?;
        }
        let run = audited(&setup, &engine, meter)?;
        report(name, case, &run, Some((limit, value)));
    }
    Ok(())
}

struct Audited {
    answer: Answer,
    peak: usize,
    excess: usize,
}

fn audited(setup: &Setup, engine: &Engine, meter: Meter) -> Result<Audited, String> {
    EXCESS.store(0, Ordering::Relaxed);
    TRACED.store(0, Ordering::Relaxed);
    let start = peak_from_now();
    let timing = std::env::var_os("AUDIT_GAPS").is_some();
    micrograph::audit::gaps();
    micrograph::audit::TIMING.store(timing, Ordering::Relaxed);
    START.store(start, Ordering::Relaxed);
    let answer = setup.limited(engine, meter);
    START.store(usize::MAX, Ordering::Relaxed);
    micrograph::audit::TIMING.store(false, Ordering::Relaxed);
    if timing {
        for gap in micrograph::audit::gaps() {
            eprintln!(
                "gap {:.1} ms: {} ({}) to {} ({})",
                gap.ms, gap.from, gap.charged, gap.to, gap.charging
            );
        }
    }
    Ok(Audited {
        answer: answer?,
        peak: peak().saturating_sub(start),
        excess: EXCESS.load(Ordering::Relaxed),
    })
}

fn report(name: &str, case: &str, run: &Audited, limit: Option<(&str, f64)>) {
    let stats = &run.answer.stats;
    let outcome = match &run.answer.outcome {
        Ok(_) => "ok",
        Err(failure) => failure.kind,
    };
    let past = match limit {
        Some(("memory", value)) => format!(
            " limit {} MB, held past {} MB",
            mb(value),
            mb(stats.held - value)
        ),
        Some(("steps", value)) => format!(" budget {value}, past {}", stats.steps - value),
        Some((_, value)) => format!(" limit {value:.1} ms, past {:.1} ms", stats.ms - value),
        None => String::new(),
    };
    println!(
        "{name} {case}: {outcome}, {:.1} ms, steps {}, held {} MB, built {} MB, peak {} MB, uncounted {} MB;{past}",
        stats.ms,
        stats.steps,
        mb(stats.held),
        mb(stats.built),
        mb(run.peak as f64),
        mb(run.excess as f64),
    );
}
