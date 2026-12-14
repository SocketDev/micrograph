use std::collections::BTreeMap;
use std::sync::{Arc, Barrier, Mutex, PoisonError};
use std::time::Instant;

use serde::Deserialize;

use micrograph::{
    Engine, LIMITS, Memory, Meter, Node, Overlays, ParamValue, Plan, RUN_CHUNK_BYTES, Records,
    RunOptions, Spec, Waits,
};

use crate::{
    Queries, cache_limit, engine_of, failed, mb, memory_limit, overlays, peak, peak_from_now,
    plans, read, uncounted,
};

struct Query {
    name: String,
    node: Node,
    plan: Plan,
    params: Vec<(String, Vec<String>)>,
}

struct Mix {
    spec: Arc<Spec>,
    path: String,
    overlays: Overlays,
    queries: Vec<Query>,
}

impl Mix {
    fn read(dir: &str) -> Result<Mix, String> {
        let spec = Arc::new(
            Spec::compile(&read(&format!("{dir}/spec.json"))?).map_err(|e| e.to_string())?,
        );
        let overlays = overlays(dir, &spec)?;
        let listed = Queries::read(dir)?;
        let mut queries = Vec::new();
        for (name, node, plan) in plans(&spec, &overlays, &listed)? {
            let params = plan
                .params
                .iter()
                .map(|param| {
                    let values = listed.params.get(param).cloned();
                    values
                        .map(|values| (param.clone(), values))
                        .ok_or_else(|| format!("The queries give no parameter {param}"))
                })
                .collect::<Result<_, _>>()?;
            queries.push(Query {
                name,
                node,
                plan,
                params,
            });
        }
        Ok(Mix {
            spec,
            path: format!("{dir}/doc.json"),
            overlays,
            queries,
        })
    }

    // Each engine reads the document into records of its own, as a host's engines do.
    fn engine(&self, mode: Mode) -> Result<Shared, String> {
        let bytes =
            std::fs::read(&self.path).map_err(|problem| format!("{}: {problem}", self.path))?;
        let records = Arc::new(Records::parse(&self.spec, bytes).map_err(failed)?);
        let engine = engine_of(&self.spec, records, &self.overlays)?;
        cache_limit(&engine)?;
        Ok(match mode {
            Mode::Free => Shared::Free(engine),
            Mode::One | Mode::Many => Shared::Locked(Mutex::new(engine)),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    One,
    Free,
    Many,
}

enum Shared {
    Locked(Mutex<Arc<Engine>>),
    Free(Arc<Engine>),
}

impl Shared {
    fn with<R>(&self, call: impl FnOnce(&Engine) -> R) -> R {
        match self {
            Shared::Locked(engine) => call(&engine.lock().unwrap_or_else(PoisonError::into_inner)),
            Shared::Free(engine) => call(engine),
        }
    }
}

#[derive(Deserialize)]
struct End {
    error: Option<Failed>,
}

#[derive(Deserialize)]
struct Failed {
    kind: String,
}

#[derive(Default)]
struct Ran {
    ms: Vec<(usize, f64)>,
    failed: BTreeMap<String, usize>,
}

impl Ran {
    fn fail(&mut self, what: String) {
        *self.failed.entry(what).or_default() += 1;
    }

    fn absorb(&mut self, other: Ran) {
        self.ms.extend(other.ms);
        for (what, count) in other.failed {
            *self.failed.entry(what).or_default() += count;
        }
    }
}

// As a host runs a query: one call at a time on the engine for its start,
// each chunk and each listing, so runs of other clients interleave between them.
fn run(mix: &Mix, engine: &Shared, at: usize, limit: f64, ran: &mut Ran) -> Result<(), String> {
    let query = &mix.queries[at];
    let asked = Instant::now();
    let meter = Meter {
        budget: f64::INFINITY,
        time_limit_ms: f64::INFINITY,
        memory_limit: limit,
        asked,
    };
    let options = RunOptions {
        params: query
            .params
            .iter()
            .map(|(name, values)| (name.clone(), ParamValue::Many(values.clone())))
            .collect(),
        limits: LIMITS,
        meter,
    };
    let mut cursor = engine
        .with(|engine| engine.start(&query.node, &query.plan, &options, mix.overlays.clone()))
        .map_err(failed)?;
    loop {
        let chunk = engine
            .with(|engine| cursor.next(engine, RUN_CHUNK_BYTES, usize::MAX))
            .map_err(failed)?;
        if chunk.end {
            let end: End = serde_json::from_str(&chunk.json).map_err(|e| e.to_string())?;
            if let Some(Failed { kind }) = end.error {
                ran.fail(format!("{} {kind}", query.name));
                return Ok(());
            }
            break;
        }
        let meter = &options.meter;
        let sets = chunk.handles.sets.iter();
        let universes = chunk.handles.universes.iter();
        let listings = sets
            .map(|set| engine.with(|engine| engine.subject_paths(set, meter, usize::MAX)))
            .chain(universes.map(|universe| {
                engine.with(|engine| engine.universe_listing(universe, meter, usize::MAX))
            }));
        for listing in listings {
            if listing.map_err(failed)?.starts_with(r#"{"ok":false"#) {
                ran.fail(format!("{} listing", query.name));
                return Ok(());
            }
        }
    }
    ran.ms.push((at, asked.elapsed().as_secs_f64() * 1000.0));
    Ok(())
}

fn rounds(
    mix: &Mix,
    engine: &Shared,
    first: usize,
    rounds: usize,
    limit: f64,
) -> Result<Ran, String> {
    let mut ran = Ran::default();
    let count = mix.queries.len();
    for _ in 0..rounds {
        for at in 0..count {
            run(mix, engine, (first + at) % count, limit, &mut ran)?;
        }
    }
    Ok(ran)
}

fn joined<T>(handle: std::thread::ScopedJoinHandle<'_, Result<T, String>>) -> Result<T, String> {
    handle.join().map_err(|_| "a client panicked".to_string())?
}

fn quantile(sorted: &[f64], q: f64) -> f64 {
    let at = (sorted.len().saturating_sub(1) as f64 * q).round() as usize;
    sorted.get(at).copied().unwrap_or(f64::NAN)
}

fn waited(before: Waits, after: Waits) -> String {
    format!(
        "waits {}, deduplicated {}, refused {}",
        after.waited - before.waited,
        after.deduplicated - before.deduplicated,
        after.refused - before.refused
    )
}

fn measure(
    mix: &Mix,
    mode: Mode,
    clients: usize,
    count: usize,
    counted: bool,
) -> Result<(), String> {
    let engines = (0..if mode == Mode::Many { clients } else { 1 })
        .map(|_| mix.engine(mode))
        .collect::<Result<Vec<_>, _>>()?;
    let limit = memory_limit()?;
    let refused = Memory::engine().drawing().refused;
    let warmers = if mode == Mode::Free {
        clients
    } else {
        engines.len()
    };
    let cold = Instant::now();
    peak_from_now();
    std::thread::scope(|scope| {
        let warming: Vec<_> = (0..warmers)
            .map(|client| {
                let engine = &engines[client % engines.len()];
                let first = client * mix.queries.len() / warmers;
                scope.spawn(move || rounds(mix, engine, first, 1, limit))
            })
            .collect();
        warming
            .into_iter()
            .try_for_each(|warming| joined(warming).map(drop))
    })?;
    let cold_ms = cold.elapsed().as_secs_f64() * 1000.0;
    let cold_peak = peak();
    let waits_of = |engine: &Shared| engine.with(|engine| engine.ledger().waits());
    let cold_waits = waits_of(&engines[0]);
    let start = peak_from_now();
    let barrier = Barrier::new(clients + 1);
    let (ran, wall) = std::thread::scope(|scope| {
        let barrier = &barrier;
        let engines = &engines;
        let running: Vec<_> = (0..clients)
            .map(|client| {
                scope.spawn(move || {
                    let engine = &engines[client % engines.len()];
                    let first = client * mix.queries.len() / clients;
                    barrier.wait();
                    rounds(mix, engine, first, count, limit)
                })
            })
            .collect();
        barrier.wait();
        let began = Instant::now();
        let mut all = Ran::default();
        for running in running {
            all.absorb(joined(running)?);
        }
        Ok::<_, String>((all, began.elapsed().as_secs_f64()))
    })?;
    let runs_peak = peak().saturating_sub(start);
    let drawing = Memory::engine().drawing();
    let cache: usize = engines
        .iter()
        .map(|engine| engine.with(|engine| engine.ledger().bytes()))
        .sum();
    let mut by_query = vec![Vec::new(); mix.queries.len()];
    for &(at, ms) in &ran.ms {
        by_query[at].push(ms);
    }
    let mut mix_ms = 0.0;
    for ms in by_query.iter_mut().filter(|ms| !ms.is_empty()) {
        ms.sort_by(f64::total_cmp);
        mix_ms += quantile(ms, 0.5);
    }
    let mut ms: Vec<f64> = ran.ms.iter().map(|&(_, ms)| ms).collect();
    ms.sort_by(f64::total_cmp);
    let (name, warmed) = match mode {
        Mode::One => ("one engine", "cold round"),
        Mode::Free => ("one engine at once", "cold rounds at once"),
        Mode::Many => ("engines", "cold rounds at once"),
    };
    let bytes = match counted {
        true => format!(
            " | runs peak {} MB, counted peak {} MB, cold counted peak {} MB, cache {} MB",
            mb(runs_peak as f64),
            mb((start + runs_peak) as f64),
            mb(cold_peak as f64),
            mb(cache as f64)
        ),
        false => String::new(),
    };
    let waits = match mode {
        Mode::Free => format!(
            " | cold {}; warm {}",
            waited(Waits::default(), cold_waits),
            waited(cold_waits, waits_of(&engines[0]))
        ),
        Mode::One | Mode::Many => String::new(),
    };
    println!(
        "{name} k={clients}: runs {} in {wall:.2} s, {:.2} runs/s, median {:.1} ms, p90 {:.1} ms, mix {mix_ms:.1} ms, {warmed} {cold_ms:.0} ms{bytes}{waits} | engine draws {} MB of {} MB, refused {}{}",
        ms.len(),
        ms.len() as f64 / wall,
        quantile(&ms, 0.5),
        quantile(&ms, 0.9),
        mb(drawing.used as f64),
        mb(drawing.limit),
        drawing.refused - refused,
        failures(&ran.failed),
    );
    Ok(())
}

fn failures(failed: &BTreeMap<String, usize>) -> String {
    if failed.is_empty() {
        return String::new();
    }
    let listed: Vec<String> = failed
        .iter()
        .map(|(what, count)| format!("{what} x{count}"))
        .collect();
    format!(", failed: {}", listed.join(", "))
}

pub fn concurrent(dir: &str, mode: &str, clients: &str, rounds: usize) -> Result<(), String> {
    let mode = match mode {
        "one" => Mode::One,
        "free" => Mode::Free,
        "many" => Mode::Many,
        _ => return Err(format!("The mode is one, free or many, not {mode}")),
    };
    let clients: Vec<usize> = clients
        .split(',')
        .map(|count| count.parse::<usize>().ok().filter(|&count| count > 0))
        .collect::<Option<_>>()
        .ok_or_else(|| format!("The clients are counts above 0, comma-separated, not {clients}"))?;
    if rounds == 0 {
        return Err("A client runs the mix at least once".to_string());
    }
    let counted = std::env::var_os("UNCOUNTED").is_none();
    let mix = Mix::read(dir)?;
    if !counted {
        uncounted();
    }
    if mix.queries.is_empty() {
        return Err("no queries".to_string());
    }
    println!(
        "{} queries, {rounds} round(s) per client",
        mix.queries.len()
    );
    for count in clients {
        measure(&mix, mode, count, rounds, counted)?;
    }
    Ok(())
}
