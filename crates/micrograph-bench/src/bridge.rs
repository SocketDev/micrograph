use std::sync::Arc;
use std::time::Instant;

use micrograph::bridge::bridge;
use micrograph::{LoadOptions, Meter, Records, Registry, Spec, Work, load_overlays};

use crate::{failed, live, mb, peak, peak_from_now, read};

/// Bridges a document's records and loaded overlays to facts, reporting the
/// time and the most it allocated above what loading left. The registries
/// are the built-ins, registered too.
pub(crate) fn bridged(spec: &str, document: &str, registries: &[String]) -> Result<(), String> {
    let spec = Arc::new(Spec::compile(&read(spec)?).map_err(|fail| format!("{fail:?}"))?);
    let subjects: Vec<String> = spec
        .subjects
        .iter()
        .map(|subject| subject.name.clone())
        .collect();
    let sets = registries
        .iter()
        .map(|path| read(path))
        .collect::<Result<Vec<_>, _>>()?;
    let sets: Vec<&str> = sets.iter().map(String::as_str).collect();
    let registry = Registry::compile(&sets, &subjects).map_err(|problem| problem.0)?;
    let built_ins = registry.clone();
    let start = live();
    let text = std::fs::read(document).map_err(|problem| format!("{document}: {problem}"))?;
    let loading = Instant::now();
    let base = peak_from_now();
    let records = Arc::new(Records::parse(&spec, &text).map_err(failed)?);
    let mut loaded = load_overlays(
        spec.clone(),
        &text,
        records.clone(),
        &registry,
        built_ins,
        LoadOptions::default(),
    )
    .map_err(|refusal| format!("{refusal:?}"))?;
    drop(text);
    let load_ms = loading.elapsed().as_secs_f64() * 1000.0;
    let load_peak = peak() - base;
    let held = peak_from_now();
    let meter = Meter {
        budget: f64::INFINITY,
        time_limit_ms: f64::INFINITY,
        memory_limit: f64::INFINITY,
        asked: Instant::now(),
    };
    let mut work = Work::new("bridge", &meter);
    let started = Instant::now();
    let bridged = bridge(&spec, &records, &mut loaded, &mut work)
        .map_err(|refusal| format!("{refusal:?}"))?;
    let bridge_ms = started.elapsed().as_secs_f64() * 1000.0;
    let bridge_peak = peak() - held;
    let after = live();
    println!(
        "load {load_ms:.0} ms, peak {} MB above start, records and overlays {} MB",
        mb(load_peak as f64),
        mb(held.saturating_sub(start) as f64)
    );
    println!(
        "bridge {bridge_ms:.0} ms, peak {} MB above records and overlays, document {} MB, {} graphs",
        mb(bridge_peak as f64),
        mb(after.saturating_sub(held) as f64),
        bridged.document.graphs().len()
    );
    drop(loaded);
    drop(records);
    crate::checks::checked(&bridged.document, &meter)
}
