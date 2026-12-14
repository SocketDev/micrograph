use rustc_hash::FxHashMap as HashMap;
use std::sync::atomic::{AtomicBool, Ordering, fence};
use std::sync::{Arc, Mutex};

use serde::Serialize;

use crate::cache::{Cache, Ledger, Nested, Victims, locked, try_locked};
use crate::graph::records::Records;
use crate::memory::{Drawn, Free, Memory};
use crate::overlay::subject_graph::Graph;
use crate::query::counts::Count;
use crate::query::cursor::Cursor;
use crate::query::encode;
use crate::query::ends::{Ends, Positions, words_for};
use crate::query::explain::{Attributing, Explaining};
use crate::query::grouped::{self, CountedBy};
use crate::query::introduced::Introductions;
use crate::query::members::{IdentityHits, Reads, Unresolved};
use crate::query::model::{Model, Reverses, span_of};
use crate::query::node::{Arg, Limits, Node, Plan, SetOperation, Test};
use crate::query::overlays::{OverlayIndex, Overlays, Predicate};
use crate::query::relation::{
    Bounds, Chained, Cyclic, Depth, Dominated, Dropped, Near, Placed, Reach, Reading, Relation,
    ShortestListing, WhyListing, Within,
};
use crate::query::subjects::{
    EndPositions, Lift, LiftType, List, Listers, Operation, Row, SetBuilder, Space, SubjectSet,
    charge_sort, combine_sets, lift_to, lower_one, lower_to, sorted_unique,
};
use crate::spec::{Domain, Level, PathTrie, Spec, UnionPart};
use crate::util::bytes::{HeapBytes, arc_bytes, shared_bytes, table_bytes, table_bytes_for};
use crate::util::hybrid::HybridSet;
use crate::util::interner::Symbol;
use crate::util::order::NodeSet;
use crate::work::{
    Counted, Done, Fail, Held, Meter, Rule, Stats, Ticket, Work, default_cache_limit, error,
    query_error,
};
use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};

pub type Params = HashMap<String, ParamValue>;

pub enum ParamValue {
    One(String),
    Many(Vec<String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Follow {
    Follow,
    Listers(i32),
}

impl Follow {
    fn name(self) -> &'static str {
        match self {
            Follow::Follow => "follow",
            Follow::Listers(_) => "listers",
        }
    }

    fn kind(self) -> Option<i32> {
        match self {
            Follow::Follow => None,
            Follow::Listers(kind) => Some(kind),
        }
    }
}

/// Every node of a derived kind; keyed by how it is derived, so the engine
/// lists each universe once.
pub struct Universe {
    pub key: String,
    // None when the universe holds nodes of any kind.
    pub kind: Option<i32>,
    source: UniverseSource,
}

enum UniverseSource {
    Ends {
        kind: String,
    },
    Followed {
        op: Follow,
        slot: String,
        above: Option<Arc<Universe>>,
    },
}

pub struct UniverseNodes {
    pub nodes: Vec<i32>,
    has: FxSet<i32>,
}

impl HeapBytes for UniverseNodes {
    fn heap_bytes(&self) -> usize {
        self.nodes.heap_bytes() + self.has.heap_bytes()
    }
}

#[derive(Clone)]
pub struct Nodes {
    pub nodes: Arc<Vec<i32>>,
    // Every node of `universe` but `nodes`, which lie in it.
    pub complemented: bool,
    pub universe: Option<Arc<Universe>>,
    // The key of a universe `nodes` are known to lie in.
    pub within: Option<String>,
}

impl Nodes {
    fn plain(nodes: Vec<i32>) -> Nodes {
        Nodes {
            nodes: Arc::new(nodes),
            complemented: false,
            universe: None,
            within: None,
        }
    }
}

#[derive(Clone)]
pub struct Occurrences {
    pub kind: String,
    pub targets: Arc<Vec<i32>>,
    pub reached: SubjectSet,
}

pub struct Variant {
    pub workspace: Vec<i32>,
    pub package: i32,
    pub dependencies: Vec<i32>,
}

pub struct RewriteUse {
    pub pair: i32,
    pub from: i32,
    pub to: i32,
    pub sources: Vec<i32>,
}

#[derive(Clone)]
pub enum Value {
    Nodes(Nodes),
    Subjects(SubjectSet),
    Occurrences(Occurrences),
    Rewrites(Arc<Vec<RewriteUse>>),
    Relation(Arc<Relation>),
    PathCounts(Arc<Vec<(i32, i32, Count)>>),
    Depths(Arc<Vec<Depth>>),
    Components(Arc<Vec<Cyclic>>),
    Reaches(Arc<Vec<Reach>>),
    Graphs(Arc<Relation>),
    Shortest(Arc<ShortestListing>),
    Dominators(Arc<Chained<Dominated>>),
    All(Arc<Placed>),
    Why(Arc<WhyListing>),
    Dropped(Arc<Vec<Dropped>>),
    Variants(Arc<Vec<Variant>>),
    CountBy(Arc<CountedBy>),
    Introduced(Arc<Introductions>),
    Explain(Arc<Explaining>),
}

// Sets and relations hold their own bytes; a shared list counts once per answer.
impl HeapBytes for Value {
    fn heap_bytes(&self) -> usize {
        match self {
            Value::Nodes(found) => {
                shared_bytes(&found.nodes)
                    + found.within.heap_bytes()
                    + found.universe.as_ref().map_or(0, |universe| {
                        arc_bytes::<Universe>() + universe.key.heap_bytes()
                    })
            }
            Value::Subjects(_) | Value::Relation(_) | Value::Graphs(_) => 0,
            Value::Occurrences(found) => found.kind.heap_bytes() + shared_bytes(&found.targets),
            Value::Rewrites(uses) => shared_bytes(uses),
            Value::PathCounts(counts) => shared_bytes(counts),
            Value::Depths(depths) => shared_bytes(depths),
            Value::Components(found) => shared_bytes(found),
            Value::Reaches(reaches) => shared_bytes(reaches),
            Value::Shortest(found) => shared_bytes(found),
            Value::Dominators(found) => shared_bytes(found),
            Value::All(found) => shared_bytes(found),
            Value::Why(found) => shared_bytes(found),
            Value::Dropped(found) => shared_bytes(found),
            Value::Variants(found) => shared_bytes(found),
            Value::CountBy(found) => shared_bytes(found),
            Value::Introduced(found) => shared_bytes(found),
            Value::Explain(found) => shared_bytes(found),
        }
    }
}

impl HeapBytes for RewriteUse {
    fn heap_bytes(&self) -> usize {
        self.sources.heap_bytes()
    }
}

impl HeapBytes for Variant {
    fn heap_bytes(&self) -> usize {
        self.workspace.heap_bytes() + self.dependencies.heap_bytes()
    }
}

impl Value {
    pub(crate) fn sort(&self) -> &'static str {
        match self {
            Value::Nodes(_) => "nodes",
            Value::Subjects(_) => "subjects",
            Value::Occurrences(_) => "occurrences",
            Value::Rewrites(_) => "rewrites",
            Value::Relation(_) => "relation",
            Value::PathCounts(_) => "count",
            Value::Depths(_) => "depth",
            Value::Components(_) => "components",
            Value::Reaches(_) => "reaches",
            Value::Graphs(_) => "graph",
            Value::Why(_) => "why",
            Value::Dropped(_) => "dropped",
            Value::Variants(_) => "variants",
            Value::CountBy(_) => "countBy",
            Value::Introduced(_) => "introducedBy",
            Value::Explain(_) => "explain",
            Value::Shortest(_) => "shortest",
            Value::Dominators(_) => "dominators",
            Value::All(_) => "all",
        }
    }
}

/// The bytes of items a run's chunks hold unless a stream asks otherwise.
pub const RUN_CHUNK_BYTES: usize = 65_536;

fn packages_named(graph: &Graph, domain: &Domain, node: i32, work: &mut Work) -> Done<Vec<i32>> {
    let listed = graph.targets(node, domain.dependencies.slot)?;
    work.steps(listed.len() + 1)?;
    Ok(listed
        .iter()
        .copied()
        .filter(|&listed| graph.kind_of(listed) == domain.package)
        .collect())
}

/// At most `most` nodes, sorted and without repeats, counted before they are collected.
fn unique(
    most: usize,
    nodes: impl IntoIterator<Item = i32>,
    work: &mut Work,
) -> Done<Counted<Vec<i32>>> {
    let mut list = Counted::collect(most, nodes, work)?;
    list.update(work, |list, _| {
        list.sort_unstable();
        list.dedup();
        Ok(())
    })?;
    Ok(list)
}

fn listed(nodes: &[i32], work: &mut Work) -> Done<Counted<Vec<i32>>> {
    Counted::build(size_of_val(nodes), || nodes.to_vec(), work)
}

fn node_set(nodes: &[i32], work: &mut Work) -> Done<Counted<FxSet<i32>>> {
    Counted::build(
        table_bytes_for::<i32>(nodes.len()),
        || nodes.iter().copied().collect(),
        work,
    )
}

fn sorted_set(operation: SetOperation, left: &[i32], right: &[i32]) -> Vec<i32> {
    let in_right: FxSet<i32> = right.iter().copied().collect();
    match operation {
        SetOperation::Union => sorted_unique(left.iter().chain(right).copied()),
        SetOperation::Intersect => left
            .iter()
            .copied()
            .filter(|at| in_right.contains(at))
            .collect(),
        SetOperation::Except => left
            .iter()
            .copied()
            .filter(|at| !in_right.contains(at))
            .collect(),
    }
}

/// `*` matches any code points, `?` one, the rest literally.
pub fn glob_matches(glob: &str, text: &str) -> bool {
    let glob: Vec<char> = glob.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut g, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if g < glob.len() && (glob[g] == '?' || (glob[g] != '*' && glob[g] == text[t])) {
            g += 1;
            t += 1;
        } else if g < glob.len() && glob[g] == '*' {
            star = Some((g, t));
            g += 1;
        } else if let Some((at, from)) = star {
            g = at + 1;
            t = from + 1;
            star = Some((at, from + 1));
        } else {
            return false;
        }
    }
    glob[g..].iter().all(|&char| char == '*')
}

/// Overlays whose subjects a host could not resolve, each in its registry.
#[derive(Clone, Default)]
pub struct HostMarks(Vec<String>);

impl HostMarks {
    /// `registered` is the host's registry, if it has one.
    pub fn new(names: Vec<String>, registered: Option<&dyn Fn(&str) -> bool>) -> Done<HostMarks> {
        if let Some(name) = names.first()
            && registered.is_none()
        {
            return query_error(
                Rule::Overlay,
                format!("The engine has no overlays, so none names {name}"),
            );
        }
        if let Some(registered) = registered
            && let Some(name) = names.iter().find(|name| !registered(name))
        {
            return query_error(Rule::Overlay, format!("No overlay {name} names subjects"));
        }
        Ok(HostMarks(names))
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ReadingKey {
    walk: usize,
    sources: Vec<i32>,
    // A reading narrowed to what paths to the targets, or also from them, lie on.
    narrowed: Option<(Span, Vec<i32>)>,
    through: Option<Arc<Vec<i32>>>,
}

impl HeapBytes for ReadingKey {
    fn heap_bytes(&self) -> usize {
        self.sources.heap_bytes()
            + self
                .narrowed
                .as_ref()
                .map_or(0, |(_, targets)| targets.heap_bytes())
            + self
                .through
                .as_ref()
                .map_or(0, |through| through.heap_bytes())
    }
}

/// The overlays revisions runs read: the newest asked for, which later runs
/// read until a newer one is, and each run's own until it ends.
#[derive(Default)]
struct Revisions {
    newest: (f64, u64),
    running: FxMap<u64, usize>,
}

/// A run's overlays revision, whose entries stay while the run goes on.
pub struct RunRevision {
    revisions: Arc<Mutex<Revisions>>,
    revision: u64,
}

impl RunRevision {
    fn enter(revisions: &Arc<Mutex<Revisions>>, overlays: &Overlays) -> RunRevision {
        let revision = overlays.revision_key();
        let mut held = locked(revisions);
        // A run started on an older snapshot may enter after one on a newer.
        if overlays.revision >= held.newest.0 {
            held.newest = (overlays.revision, revision);
        }
        *held.running.entry(revision).or_default() += 1;
        RunRevision {
            revisions: revisions.clone(),
            revision,
        }
    }
}

impl Drop for RunRevision {
    fn drop(&mut self) {
        let mut held = locked(&self.revisions);
        if let Some(count) = held.running.get_mut(&self.revision) {
            *count -= 1;
            if *count == 0 {
                held.running.remove(&self.revision);
            }
        }
    }
}

/// Queries over a document of any spec: its subjects, walks and overlays.
pub struct Engine {
    pub spec: Arc<Spec>,
    pub records: Arc<Records>,
    pub space: Space,
    overlay_index: OverlayIndex,
    host_marks: HostMarks,
    models: Cache<String, Arc<Model>>,
    reverses: Arc<Reverses>,
    ends: Cache<String, Arc<Vec<i32>>>,
    universes: Cache<String, Arc<UniverseNodes>>,
    // Per subject kind and end nodes asked about, how many subjects end in each.
    end_totals: Cache<(String, Vec<i32>), Arc<Vec<f64>>>,
    // Per slot name, the nodes that list each node in it; built on first use.
    listers_by_slot: Cache<String, Arc<FxMap<i32, Vec<i32>>>>,
    readings: Cache<ReadingKey, Arc<Reading>>,
    // By the overlays' revision, which fixes the host's marks, then by walk.
    unresolved: Cache<u64, Nested<String, Arc<Unresolved>>>,
    unresolved_hits: Cache<u64, Nested<String, Arc<IdentityHits>>>,
    revisions: Arc<Mutex<Revisions>>,
    settling: Mutex<()>,
    resettle: AtomicBool,
    // The (kind, form) pairs that carry some walk's `incomplete` flag.
    incomplete_forms: FxSet<(i32, usize)>,
    ledger: Arc<Ledger>,
    // Draws its index's bytes; its records draw through their share.
    _index: Drawn,
}

#[derive(Serialize)]
pub struct Failure {
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<&'static str>,
    pub message: String,
}

pub struct Answer {
    pub outcome: Result<Value, Failure>,
    pub unresolved: Vec<i32>,
    pub incomplete: Vec<i32>,
    pub stats: Stats,
}

// A run reports what the query or the data rule out, and throws the rest.
pub(crate) fn reported<T>(outcome: Done<T>) -> Done<Result<T, Failure>> {
    let (kind, rule, message) = match outcome {
        Ok(value) => return Ok(Ok(value)),
        Err(Fail::Budget { budget, message }) => (budget.name(), None, message),
        Err(Fail::Steps(message)) => ("steps", None, message),
        Err(Fail::Unanswerable(message)) => ("unanswerable", None, message),
        Err(Fail::Query { rule, message }) => ("query", Some(rule.name()), message),
        Err(fail @ (Fail::Record { .. } | Fail::Text(_) | Fail::Type(_) | Fail::Error(_))) => {
            return Err(fail);
        }
    };
    Ok(Err(Failure {
        kind,
        rule,
        message,
    }))
}

pub struct RunOptions {
    pub params: Params,
    pub limits: Limits,
    pub meter: Meter,
}

impl Engine {
    /// The entries the engine's caches keep, and their limit, which a host
    /// may set while runs go on.
    pub fn ledger(&self) -> &Arc<Ledger> {
        &self.ledger
    }

    /// The bytes of the per-node tables it builds over its records, apart
    /// from those its ledger counts.
    pub fn index_bytes(&self) -> usize {
        index_bytes(&self.space)
    }

    /// An engine drawing on the process's memory (`Memory::engine`).
    pub fn new(spec: Arc<Spec>, records: Arc<Records>, host_marks: HostMarks) -> Done<Arc<Engine>> {
        Engine::drawing(spec, records, host_marks, Memory::engine().clone())
    }

    /// An engine drawing on `memory`, which frees its cache entries no run
    /// uses when short.
    pub fn drawing(
        spec: Arc<Spec>,
        records: Arc<Records>,
        host_marks: HostMarks,
        memory: Arc<Memory>,
    ) -> Done<Arc<Engine>> {
        let ledger = Ledger::new(default_cache_limit(records.heap_bytes()), memory);
        Engine::with_ledger(spec, records, host_marks, ledger, true)
    }

    // A replacement draws past the limit, since what it replaces is drawn already.
    fn with_ledger(
        spec: Arc<Spec>,
        records: Arc<Records>,
        host_marks: HostMarks,
        ledger: Arc<Ledger>,
        within: bool,
    ) -> Done<Arc<Engine>> {
        let memory = ledger.memory().clone();
        records
            .share
            .draw(&memory, BUILDING, shared_bytes(&records))?;
        let graph = Graph::new(&spec, records.clone());
        let space = Space::new(spec.clone(), graph)?;
        let index = if within {
            memory.draw(BUILDING, index_bytes(&space))?
        } else {
            let mut index = memory.none();
            index.settle(index_bytes(&space));
            index
        };
        let mut incomplete_forms = FxSet::default();
        for walk in &spec.walks {
            for kind in [walk.node, walk.from] {
                let Some(flag) = walk.incomplete.and_then(|flag| flag.of(walk, kind)) else {
                    continue;
                };
                let forms = spec.kind(kind).map_or(0, |kind| kind.forms.len());
                incomplete_forms.extend(
                    (0..forms)
                        .filter(|&form| spec.form_has(kind, form, flag))
                        .map(|form| (kind, form)),
                );
            }
        }
        let engine = Arc::new(Engine {
            spec,
            records,
            space,
            overlay_index: OverlayIndex::default(),
            host_marks,
            models: Cache::default(),
            reverses: Arc::default(),
            ends: Cache::default(),
            universes: Cache::default(),
            end_totals: Cache::default(),
            listers_by_slot: Cache::default(),
            readings: Cache::default(),
            unresolved: Cache::default(),
            unresolved_hits: Cache::default(),
            revisions: Arc::default(),
            settling: Mutex::default(),
            resettle: AtomicBool::new(false),
            incomplete_forms,
            ledger,
            _index: index,
        });
        let freer: std::sync::Weak<Engine> = Arc::downgrade(&engine);
        memory.register(freer);
        Ok(engine)
    }

    /// A run of this engine, whose cache entries it keeps.
    pub fn work(&self, operator: &str, meter: &Meter) -> Work {
        Work::of(operator, meter, self.ledger.clone())
    }

    /// Drops the entries of revisions no run reads, then those no run uses
    /// that take the cache past its limit. A thread that finds another
    /// settling leaves it to settle once more, so neither waits.
    pub fn settle(&self) {
        self.resettle.store(true, Ordering::Release);
        // Orders each flag access against the lock's: else a caller that finds
        // it held and the holder that lets it go can both miss the flag.
        fence(Ordering::SeqCst);
        loop {
            let Some(settling) = try_locked(&self.settling) else {
                return;
            };
            while self.resettle.swap(false, Ordering::AcqRel) {
                self.settle_once();
            }
            drop(settling);
            fence(Ordering::SeqCst);
            if !self.resettle.load(Ordering::Acquire) {
                return;
            }
        }
    }

    fn settle_once(&self) {
        self.evict_stale_revisions();
        self.evict_within(None, Victims::waiting);
    }

    fn evict_within(&self, limit: Option<f64>, victims_of: fn(FxSet<u64>) -> Victims) {
        let mut held = FxSet::default();
        loop {
            let victims = self.ledger.victims_within(limit, &held);
            if victims.is_empty() {
                return;
            }
            let victims = victims_of(victims);
            self.evict(&victims);
            held.extend(
                victims
                    .into_ids()
                    .into_iter()
                    .filter(|&id| self.ledger.alive(id)),
            );
        }
    }

    fn evict_stale_revisions(&self) {
        fn by_walk<V>(walks: &Nested<String, V>, into: &mut FxSet<u64>) {
            walks.ids(into, |_| true, |_, _| {});
        }
        let mut stale = FxSet::default();
        // A run entering a revision found stale keeps what it pins by then, and builds the rest.
        let (newest, running): (u64, FxSet<u64>) = {
            let revisions = locked(&self.revisions);
            (
                revisions.newest.1,
                revisions.running.keys().copied().collect(),
            )
        };
        let live = |revision: u64| revision == newest || running.contains(&revision);
        let old = |revision: &u64| !live(*revision);
        self.unresolved.ids(&mut stale, old, by_walk);
        self.unresolved_hits.ids(&mut stale, old, by_walk);
        self.overlay_index.ids_outside(live, &mut stale);
        if !stale.is_empty() {
            self.evict(&Victims::waiting(stale));
        }
    }

    fn evict(&self, victims: &Victims) {
        self.models
            .evict_nested(victims, |model| model.evict(victims));
        self.reverses.evict(victims);
        self.space.evict(victims);
        self.ends.evict(victims);
        self.universes.evict(victims);
        self.end_totals.evict(victims);
        self.listers_by_slot.evict(victims);
        self.readings.evict(victims);
        self.unresolved
            .evict_nested(victims, |walks| walks.evict(victims));
        self.unresolved_hits
            .evict_nested(victims, |walks| walks.evict(victims));
        self.overlay_index.evict(victims);
    }
}

const BUILDING: &str = "Building an engine";

fn index_bytes(space: &Space) -> usize {
    space.graph.index_bytes() + space.index.index_bytes()
}

// Within a run's draw, so it takes no lock another holder has, which may be
// that run, and never waits on one.
impl Free for Engine {
    fn free(&self, bytes: usize) -> bool {
        let before = self.ledger.bytes();
        let within = before.saturating_sub(bytes) as f64;
        self.evict_within(Some(within), Victims::at_once);
        self.ledger.bytes() < before
    }
}

impl Engine {
    #[cfg(feature = "measure")]
    pub fn parts(self) -> Vec<(&'static str, Box<dyn std::any::Any>)> {
        let Engine {
            spec,
            records,
            space,
            overlay_index,
            host_marks,
            models,
            reverses,
            ends,
            universes,
            end_totals,
            listers_by_slot,
            readings,
            unresolved,
            unresolved_hits,
            revisions: _,
            settling: _,
            resettle: _,
            incomplete_forms,
            ledger: _,
            _index: _,
        } = self;
        let mut parts: Vec<(&'static str, Box<dyn std::any::Any>)> = Vec::new();
        for model in models.into_values() {
            match Arc::try_unwrap(model) {
                Ok(model) => parts.extend(model.parts()),
                Err(shared) => parts.push(("model (shared)", Box::new(shared))),
            }
        }
        match Arc::try_unwrap(reverses) {
            Ok(reverses) => parts.push(("reverses", Box::new(reverses))),
            Err(shared) => parts.push(("reverses (shared)", Box::new(shared))),
        }
        parts.extend(space.parts());
        parts.extend([
            ("ends", Box::new(ends) as Box<dyn std::any::Any>),
            ("universes", Box::new(universes)),
            ("end_totals", Box::new(end_totals)),
            ("listers_by_slot", Box::new(listers_by_slot)),
            ("readings", Box::new(readings)),
            ("unresolved", Box::new(unresolved)),
            ("unresolved_hits", Box::new(unresolved_hits)),
            ("overlay_index", Box::new(overlay_index)),
            ("host_marks", Box::new(host_marks)),
            ("incomplete_forms", Box::new(incomplete_forms)),
            ("spec (shared)", Box::new(spec)),
            ("records (shared)", Box::new(records)),
        ]);
        parts
    }

    /// An engine over the same document with nothing cached, under the same cache limit.
    pub fn fresh(&self) -> Done<Arc<Engine>> {
        Engine::with_ledger(
            self.spec.clone(),
            self.records.clone(),
            self.host_marks.clone(),
            Ledger::new(self.ledger.limit(), self.ledger.memory().clone()),
            true,
        )
    }

    /// An engine over the same document with nothing cached, under this one's cache limit
    /// as the host goes on to set it.
    pub fn renewed(&self) -> Done<Arc<Engine>> {
        Engine::with_ledger(
            self.spec.clone(),
            self.records.clone(),
            self.host_marks.clone(),
            self.ledger.clone(),
            false,
        )
    }

    pub fn model(&self, walk: &str, work: &mut Work) -> Done<Arc<Model>> {
        let graph = &self.space.graph;
        let spans = |kind: i32| span_of(graph.block(kind));
        let load = |_: &mut Ticket, work: &mut Work| {
            Model::load(&self.spec, walk, &self.records, spans, &self.reverses, work)
        };
        let hold = |model: &Arc<Model>, id| model.held_by(id);
        self.models.get_holding(work, walk, load, hold)
    }

    /// Fails with a result, not a throw, for what the query or the data rule out.
    /// Writes its answer as a stream would, and pays for it.
    pub fn run(
        &self,
        node: &Node,
        plan: &Plan,
        options: &RunOptions,
        overlays: Overlays,
    ) -> Done<Answer> {
        let mut cursor = self.start(node, plan, options, overlays)?;
        while !cursor.next(self, RUN_CHUNK_BYTES, usize::MAX)?.end {}
        Ok(cursor.into_answer())
    }

    /// Runs the query, keeping its answer and meter to write in chunks.
    pub fn start(
        &self,
        node: &Node,
        plan: &Plan,
        options: &RunOptions,
        overlays: Overlays,
    ) -> Done<Cursor> {
        let revision = RunRevision::enter(&self.revisions, &overlays);
        self.settle();
        let mut work = self.work("query", &options.meter);
        let caveat = Caveat::new(&work);
        let values = work.ticket();
        let mut evaluation = Evaluation {
            engine: self,
            overlays: &overlays,
            params: &options.params,
            work: &mut work,
            caveat,
            values,
        };
        let mut outcome = options
            .meter
            .checked()
            .and_then(|()| evaluation.evaluate(node, plan, &options.limits))
            .and_then(|value| {
                evaluation.values.shrink(0);
                Counted::new(value, evaluation.work)
            });
        let caveat = evaluation.caveat;
        let (unresolved, incomplete, mut held) = caveat.split(self);
        let bytes = unresolved.heap_bytes() + incomplete.heap_bytes();
        if let Err(fail) = held.resize(bytes)
            && outcome.is_ok()
        {
            outcome = Err(fail);
        }
        Ok(Cursor::new(
            reported(outcome)?,
            (unresolved, incomplete, held),
            work,
            Some(revision),
        ))
    }

    /// Every path of a set's subjects, in the spec's subject order, as a
    /// listing's JSON of at most `largest` bytes; metered like a run.
    pub fn subject_paths(&self, set: &SubjectSet, meter: &Meter, largest: usize) -> Done<String> {
        self.listing(meter, largest, |engine, work| {
            let ordered = set.ordered_paths(&engine.space, work)?;
            encode::listing_value(&ordered, work, largest)
        })
    }

    /// A universe's nodes, listed once and kept like a run's, as a listing's
    /// JSON of at most `largest` bytes.
    pub fn universe_listing(
        &self,
        universe: &Universe,
        meter: &Meter,
        largest: usize,
    ) -> Done<String> {
        self.listing(meter, largest, |engine, work| {
            let nodes = engine.universe_nodes(universe, work)?;
            work.steps(nodes.nodes.len())?;
            encode::listing_value(&nodes.nodes, work, largest)
        })
    }

    fn listing(
        &self,
        meter: &Meter,
        largest: usize,
        list: impl FnOnce(&Engine, &mut Work) -> Done<Vec<u8>>,
    ) -> Done<String> {
        self.settle();
        let mut work = self.work("listing", meter);
        let outcome = meter.checked().and_then(|()| list(self, &mut work));
        work.unpin();
        self.settle();
        encode::listing(reported(outcome)?, &work.stats(), largest)
    }

    fn universe_nodes(&self, universe: &Universe, work: &mut Work) -> Done<Arc<UniverseNodes>> {
        self.universes.get(work, &universe.key, |held, work| {
            let nodes = self.list_universe(universe, work)?;
            held.add(size_of_val(nodes.as_slice()) + table_bytes_for::<i32>(nodes.len()))?;
            let has = nodes.iter().copied().collect();
            Ok(UniverseNodes { nodes, has })
        })
    }

    /// The nodes some subject of the kind ends in; listed once.
    fn ends_of(&self, kind: &str, work: &mut Work) -> Done<Arc<Vec<i32>>> {
        self.ends
            .get(work, kind, |_, work| self.list_ends(kind, work))
    }

    fn list_ends(&self, kind: &str, work: &mut Work) -> Done<Vec<i32>> {
        let mut found = FxSet::default();
        if self.space.shape(kind)?.paired {
            self.each_end(kind, work, &mut |end, _| {
                found.insert(end);
            })?;
        } else {
            let universe = SubjectSet::universe(&self.space, kind, work)?;
            self.space.all_but(&universe, work, &mut |_, _, row| {
                found.insert(row.a);
                Ok(())
            })?;
        }
        Ok(sorted_unique(found))
    }

    /// Visits each end once per anchor or prefix reaching it, with the subjects that adds.
    fn each_end(&self, kind: &str, work: &mut Work, visit: &mut dyn FnMut(i32, usize)) -> Done<()> {
        let space = &self.space;
        let shape = space.shape_at(kind)?;
        let fixed = space.shape_by(shape).fixed_ends;
        let (anchor, _) = space.cell_kinds(kind)?;
        for &a in space.graph.block(anchor) {
            work.one()?;
            let prefixes = space.total_by(shape, a, work)?;
            let rounds = if fixed { prefixes.min(1) } else { prefixes };
            for p in 0..rounds as u32 {
                let ends = space.end_list(shape, a, p, work)?;
                work.steps(ends.len() + 1)?;
                for end in ends.iter() {
                    visit(end, if fixed { prefixes } else { 1 });
                }
            }
        }
        Ok(())
    }

    fn reads(&self, walk: &str, overlays: &Overlays, work: &mut Work) -> Done<Reads> {
        let (model, unresolved) = self.unresolved_of(walk, overlays, work)?;
        let reaching = match unresolved.nodes.is_empty() {
            true => None,
            false => Some((
                model.identities(work)?,
                self.unresolved_hits(walk, overlays, work)?,
            )),
        };
        Ok(Reads {
            model,
            unresolved,
            reaching,
        })
    }

    fn reading(
        &self,
        model: &Model,
        (sources, through): (&[i32], Through),
        work: &mut Work,
    ) -> Done<Arc<Reading>> {
        work.steps(sources.len() + through.map_or(0, |through| through.len()))?;
        let keyed = work.take(size_of_val(sources))?;
        let key = ReadingKey {
            walk: model.walk,
            sources: sources.to_vec(),
            narrowed: None,
            through: through.cloned(),
        };
        let reading = self.readings.get(work, &key, |held, work| {
            let from = self.spec.walks[model.walk].from;
            let passing = passing(through, model.size, work)?;
            let bounds = Bounds {
                within: None,
                through: passing.as_ref(),
            };
            let (reading, holding) = Reading::read(model, from, sources, bounds, work)?;
            drop(passing);
            held.join(holding);
            Ok(reading)
        })?;
        drop(keyed);
        Ok(reading)
    }

    /// The reading of the states on paths from `sources` to `targets`, or also from them.
    fn narrowed(
        &self,
        model: &Model,
        (span, sources, targets): (Span, &[i32], &[i32]),
        work: &mut Work,
    ) -> Done<Arc<Reading>> {
        work.steps(sources.len() + targets.len())?;
        let keyed = work.take(size_of_val(sources) + size_of_val(targets))?;
        let key = ReadingKey {
            walk: model.walk,
            sources: sources.to_vec(),
            narrowed: Some((span, targets.to_vec())),
            through: None,
        };
        let reading = self.readings.get(work, &key, |held, work| {
            let onward = span == Span::Around;
            let within = Within::new(model, targets, onward, work)?;
            let read = within.sources(sources, work)?;
            let from = self.spec.walks[model.walk].from;
            let bounds = Bounds {
                within: Some(&within),
                through: None,
            };
            let (reading, holding) = Reading::read(model, from, &read, bounds, work)?;
            drop((read, within));
            held.join(holding);
            Ok(reading)
        })?;
        drop(keyed);
        Ok(reading)
    }

    fn unresolved_of(
        &self,
        walk: &str,
        overlays: &Overlays,
        work: &mut Work,
    ) -> Done<(Arc<Model>, Arc<Unresolved>)> {
        let model = self.model(walk, work)?;
        let revision = overlays.revision_key();
        let walks = self.unresolved.within(work, &revision)?;
        let unresolved = walks.get(work, walk, |held, work| {
            let marks = self.unresolved_marks(overlays, &model, work)?;
            let (built, building) = Unresolved::load(&model, work, &marks)?;
            held.join(building);
            drop(marks);
            Ok(built)
        })?;
        Ok((model, unresolved))
    }

    fn unresolved_hits(
        &self,
        walk: &str,
        overlays: &Overlays,
        work: &mut Work,
    ) -> Done<Arc<IdentityHits>> {
        let (model, unresolved) = self.unresolved_of(walk, overlays, work)?;
        let revision = overlays.revision_key();
        let hits = self.unresolved_hits.within(work, &revision)?;
        hits.get(work, walk, |held, work| {
            let (built, building) = unresolved.hits(&model, work)?;
            held.join(building);
            Ok(built)
        })
    }

    fn is_incomplete(&self, node: i32) -> bool {
        let form = self.records.form_of(node).unwrap_or(0);
        self.incomplete_forms
            .contains(&(self.records.kind_of(node), form))
    }

    // Sized up front, so callers can count both lists before they are made.
    fn split(&self, caveat: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        let incomplete = caveat
            .iter()
            .filter(|&&node| self.is_incomplete(node))
            .count();
        let mut lists = (
            Vec::with_capacity(caveat.len() - incomplete),
            Vec::with_capacity(incomplete),
        );
        for node in caveat {
            match self.is_incomplete(node) {
                true => lists.1.push(node),
                false => lists.0.push(node),
            }
        }
        lists
    }

    fn unresolved_marks(
        &self,
        overlays: &Overlays,
        model: &Model,
        work: &mut Work,
    ) -> Done<Vec<i32>> {
        let mut subjects = FxSet::default();
        for name in &self.host_marks.0 {
            if let Some(values) = overlays.values.get(name) {
                work.steps(values.len())?;
                for at in 0..values.len() {
                    subjects.insert(values.last(at));
                }
            }
        }
        let node = self.spec.walks[model.walk].node;
        let mut marks: Vec<i32> = subjects
            .iter()
            .copied()
            .filter(|&at| model.kind(at) == node)
            .collect();
        if subjects.is_empty() {
            return Ok(marks);
        }
        let mut slots: Vec<usize> = self
            .spec
            .walks
            .iter()
            .filter(|walk| walk.node == node)
            .filter_map(|walk| walk.marks)
            .collect();
        slots.sort_unstable();
        slots.dedup();
        if slots.is_empty() {
            return Ok(marks);
        }
        let block = self.space.graph.block(node);
        work.steps(block.len())?;
        for &at in block {
            for &slot in &slots {
                let named = self.records.list(at, slot);
                work.steps(named.len())?;
                if named.iter().any(|target| subjects.contains(target)) {
                    marks.push(at);
                    break;
                }
            }
        }
        Ok(marks)
    }

    fn walk_ending(&self, kind: &str) -> Done<String> {
        let subject = self.space.shape(kind)?.subject;
        match self.spec.subjects[subject].levels.last() {
            Some(Level::Walk { walk, .. }) => Ok(walk.clone()),
            _ => query_error(Rule::Spec, format!("No walk ends subject kind {kind}")),
        }
    }
}

// How much of a walk's readings a relation reads: all of them, or only what a path to its
// targets, or also from them, lies on.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Span {
    Whole,
    Toward,
    Around,
}

type Through<'a> = Option<&'a Arc<Vec<i32>>>;

fn passing(through: Through, size: usize, work: &mut Work) -> Done<Option<HybridSet>> {
    through
        .map(|through| HybridSet::below(through.iter().map(|&node| node as u32), size as u32, work))
        .transpose()
}

type Keep<'a> = dyn FnMut(&Engine, &mut Work, &[i32]) -> Done<bool> + 'a;

type ByLevel = Vec<(usize, Vec<i32>)>;

#[derive(Clone, Copy)]
enum Source {
    Anchor,
    Slot(usize),
    Above,
}

// `values` counts the values operators hand on until the run ends, so none
// is uncounted while it lives.
struct Scope<'a> {
    overlays: &'a Overlays,
    params: &'a Params,
    work: &'a mut Work,
    caveat: &'a mut Caveat,
    values: &'a mut Ticket,
}

struct Evaluation<'a> {
    engine: &'a Engine,
    overlays: &'a Overlays,
    params: &'a Params,
    work: &'a mut Work,
    caveat: Caveat,
    values: Ticket,
}

/// The unresolved nodes the search passed, each of which may hide matches,
/// counted with the room to list them.
struct Caveat {
    nodes: FxSet<i32>,
    held: Ticket,
}

impl Caveat {
    fn new(work: &Work) -> Caveat {
        Caveat {
            nodes: FxSet::default(),
            held: work.ticket(),
        }
    }

    fn insert(&mut self, node: i32) -> Done<()> {
        if !self.nodes.contains(&node) {
            self.held.room(&mut self.nodes, 1)?;
            self.held.add(size_of::<i32>())?;
            self.nodes.insert(node);
        }
        Ok(())
    }

    fn extend(&mut self, nodes: impl IntoIterator<Item = i32>) -> Done<()> {
        nodes.into_iter().try_for_each(|node| self.insert(node))
    }

    /// The unresolved nodes and the incomplete ones, each ascending, and the
    /// ticket counting both.
    fn split(self, engine: &Engine) -> (Vec<i32>, Vec<i32>, Ticket) {
        let Caveat { nodes, held } = self;
        let incomplete = nodes
            .iter()
            .filter(|&&node| engine.is_incomplete(node))
            .count();
        let mut lists = (
            Vec::with_capacity(nodes.len() - incomplete),
            Vec::with_capacity(incomplete),
        );
        for node in nodes {
            match engine.is_incomplete(node) {
                true => lists.1.push(node),
                false => lists.0.push(node),
            }
        }
        lists.0.sort_unstable();
        lists.1.sort_unstable();
        (lists.0, lists.1, held)
    }
}

/// An argument's values: its literal, or the param's.
pub(crate) fn arg_values(params: &Params, arg: &Arg) -> Done<Vec<String>> {
    match arg {
        Arg::Literal { value } => Ok(vec![value.clone()]),
        Arg::Param { name } => match params.get(name) {
            None => query_error(Rule::Param, format!("No value for ${name}")),
            Some(ParamValue::One(value)) => Ok(vec![value.clone()]),
            Some(ParamValue::Many(values)) => Ok(values.clone()),
        },
    }
}

/// Every param a plan names has a value, and none more values than `max`.
pub(crate) fn check_params(params: &Params, names: &[String], max: f64) -> Done<()> {
    for name in names {
        match params.get(name) {
            None => return query_error(Rule::Param, format!("No value for ${name}")),
            Some(ParamValue::Many(values)) if values.len() as f64 > max => {
                return query_error(
                    Rule::Limit,
                    format!(
                        "${name} has more than {} values",
                        crate::util::js::number(max)
                    ),
                );
            }
            _ => {}
        }
    }
    Ok(())
}

impl Evaluation<'_> {
    fn evaluate(&mut self, node: &Node, plan: &Plan, limits: &Limits) -> Done<Value> {
        check_params(self.params, &plan.params, limits.max_param_values)?;
        let mut scope = HashMap::default();
        match self.run(node, &mut scope)? {
            Value::Relation(_) => query_error(
                Rule::Sort,
                "A query answers nodes, subjects or a selector, not paths".into(),
            ),
            value => Ok(value),
        }
    }

    fn scope(&mut self) -> (&Engine, Scope<'_>) {
        (
            self.engine,
            Scope {
                overlays: self.overlays,
                params: self.params,
                work: self.work,
                caveat: &mut self.caveat,
                values: &mut self.values,
            },
        )
    }

    fn run(&mut self, at: &Node, scope: &mut HashMap<String, Value>) -> Done<Value> {
        let (engine, mut context) = self.scope();
        context.run(engine, at, scope)
    }
}

impl Scope<'_> {
    fn values(&self, arg: &Arg) -> Done<Vec<String>> {
        arg_values(self.params, arg)
    }

    fn kind_index(engine: &Engine, kind: &str) -> Done<i32> {
        match engine.spec.kind_named(kind) {
            Some(index) => Ok(index as i32),
            None => query_error(Rule::Spec, format!("The spec has no kind {kind}")),
        }
    }

    fn kind_name(engine: &Engine, kind: i32) -> String {
        engine
            .spec
            .kind(kind)
            .map_or_else(|| "undefined".to_string(), |kind| kind.name.clone())
    }

    fn field_of(engine: &Engine, kind: i32, field: &str) -> Done<usize> {
        let at = engine.spec.kind(kind).and_then(|each| each.field(field));
        match at {
            Some(at) => Ok(at),
            None => query_error(
                Rule::Spec,
                format!(
                    "Kind {} has no field {field}",
                    Self::kind_name(engine, kind)
                ),
            ),
        }
    }

    fn role_of(engine: &Engine, kind: i32, slot: &str) -> Option<usize> {
        engine.spec.kind(kind)?.role(slot)
    }

    fn slot_of(engine: &Engine, kind: i32, slot: &str) -> Done<usize> {
        match Self::role_of(engine, kind, slot) {
            Some(at) => Ok(at),
            None => query_error(
                Rule::Spec,
                format!("Kind {} has no slot {slot}", Self::kind_name(engine, kind)),
            ),
        }
    }

    fn matching(
        &mut self,
        engine: &Engine,
        kind: i32,
        field: Option<&str>,
        match_: Option<&Arg>,
        exact: bool,
    ) -> Done<Vec<i32>> {
        let nodes = engine.space.graph.block(kind);
        let (Some(field), Some(match_)) = (field, match_) else {
            self.work.steps(nodes.len())?;
            return Ok(nodes.to_vec());
        };
        let at = Self::field_of(engine, kind, field)?;
        let globs = self.values(match_)?;
        let records = &engine.records;
        let symbol = |node: i32| records.symbol(node, at);
        if exact {
            let wanted: FxSet<Symbol> = globs
                .iter()
                .filter_map(|glob| records.symbol_of(glob))
                .collect();
            self.work.steps(nodes.len())?;
            return Ok(nodes
                .iter()
                .copied()
                .filter(|&node| symbol(node).is_some_and(|symbol| wanted.contains(&symbol)))
                .collect());
        }
        let mut matched: FxMap<Symbol, bool> = FxMap::default();
        let mut found = Vec::new();
        for &node in nodes {
            self.work.steps(globs.len())?;
            let Some(symbol) = symbol(node) else {
                continue;
            };
            let matches = *matched.entry(symbol).or_insert_with(|| {
                let text = records.resolve(symbol);
                globs.iter().any(|glob| glob_matches(glob, text))
            });
            if matches {
                found.push(node);
            }
        }
        Ok(found)
    }

    fn run(
        &mut self,
        engine: &Engine,
        at: &Node,
        scope: &mut HashMap<String, Value>,
    ) -> Done<Value> {
        match at {
            Node::Nodes {
                kind,
                field,
                match_,
                exact,
            } => {
                let kind = Self::kind_index(engine, kind)?;
                let nodes = self.matching(
                    engine,
                    kind,
                    field.as_deref(),
                    match_.as_ref(),
                    exact.unwrap_or(false),
                )?;
                Ok(Value::Nodes(Nodes::plain(nodes)))
            }
            Node::Follow { input, slot } => {
                let input = self.node_value(engine, input, scope)?;
                self.passed_followed(engine, slot, &input)?;
                self.followed(engine, Follow::Follow, slot, &input)
                    .map(Value::Nodes)
            }
            Node::Listers { input, slot, kind } => {
                let kind = Self::kind_index(engine, kind)?;
                let input = self.node_value(engine, input, scope)?;
                let at = Self::slot_of(engine, kind, slot)?;
                let hidden = self.hiding(engine, kind, at)?;
                self.caveat.extend(hidden.iter().copied())?;
                self.followed(engine, Follow::Listers(kind), slot, &input)
                    .map(Value::Nodes)
            }
            Node::Subjects {
                kind,
                field,
                match_,
            } => {
                self.passed_all(engine, kind)?;
                if field.is_none() {
                    return Ok(Value::Subjects(SubjectSet::universe(
                        &engine.space,
                        kind,
                        self.work,
                    )?));
                }
                let mut out = SetBuilder::new(&engine.space, kind, self.work)?;
                let (a, _) = engine.space.cell_kinds(kind)?;
                let anchors = self.matching(engine, a, field.as_deref(), match_.as_ref(), false)?;
                for &anchor in anchors.iter() {
                    self.work.one()?;
                    out.every_at(&engine.space, anchor, self.work)?;
                }
                Ok(Value::Subjects(out.done(&engine.space, self.work)?))
            }
            Node::Up { input, kind } => {
                let set = self.set_of(engine, input, scope)?;
                Ok(Value::Subjects(lift_to(
                    &engine.space,
                    &set,
                    kind,
                    self.work,
                )?))
            }
            Node::Under { input, kind } => {
                let set = self.set_of(engine, input, scope)?;
                Ok(Value::Subjects(self.under(engine, &set, kind)?))
            }
            Node::At { input, nodes } => {
                let set = self.set_of(engine, input, scope)?;
                let nodes = self.nodes_of(engine, nodes, scope)?;
                self.at(engine, &set, &nodes).map(Value::Subjects)
            }
            Node::Ends { input } => {
                let set = self.set_of(engine, input, scope)?;
                self.ends(engine, &set).map(Value::Nodes)
            }
            Node::Where {
                input,
                overlay,
                test,
                equals,
                match_,
                negate,
                via,
            } => {
                let set = self.set_of(engine, input, scope)?;
                let predicate = match (test, equals, match_) {
                    (Test::Eq, Some(equals), _) => Predicate::Eq(equals.clone()),
                    (Test::Exists, _, _) => Predicate::Exists,
                    (Test::Match, _, Some(pred)) => {
                        Predicate::Match(pred.resolve(&mut |arg| self.values(arg))?)
                    }
                    _ => return error("A compiled where has its test's value"),
                };
                self.where_(engine, &set, overlay, &predicate, *negate, via.as_deref())
                    .map(Value::Subjects)
            }
            Node::Set {
                operation,
                left,
                right,
            } => {
                let left = self.run(engine, left, scope)?;
                let right = self.run(engine, right, scope)?;
                match (left, right) {
                    (Value::Subjects(left), Value::Subjects(right)) => {
                        Ok(Value::Subjects(combine_sets(
                            &engine.space,
                            &left,
                            &right,
                            operation_of(*operation),
                            self.work,
                        )?))
                    }
                    (Value::Nodes(left), Value::Nodes(right)) => {
                        self.work.steps(left.nodes.len() + right.nodes.len())?;
                        self.combine_nodes(engine, *operation, &left, &right)
                            .map(Value::Nodes)
                    }
                    (left, right) => query_error(
                        Rule::Sort,
                        format!(
                            "{} of {} and {}",
                            operation.name(),
                            left.sort(),
                            right.sort()
                        ),
                    ),
                }
            }
            Node::Let { name, value, body } => {
                let bound = self.run(engine, value, scope)?;
                let _bound = self.work.take(bound.heap_bytes())?;
                let mut inner = scope.clone();
                inner.insert(name.clone(), bound);
                self.run(engine, body, &mut inner)
            }
            Node::Ref { name } => match scope.get(name) {
                Some(value) => Ok(value.clone()),
                None => query_error(Rule::Ref, format!("{name} is not bound")),
            },
            Node::Occurrences { kind, input } => {
                let walk = engine.walk_ending(kind)?;
                self.passed_everything(engine, &walk)?;
                let targets = self.nodes_of(engine, input, scope)?;
                self.occurrences(engine, kind, targets)
                    .map(Value::Occurrences)
            }
            Node::Reaching { input } => {
                let occurrences = self.occurrences_of(engine, input, scope)?;
                Ok(Value::Subjects(occurrences.reached))
            }
            Node::Direct { input } => match self.run(engine, input, scope)? {
                Value::Occurrences(occurrences) => {
                    self.direct(engine, &occurrences).map(Value::Occurrences)
                }
                Value::Subjects(set) => self.direct_subjects(engine, &set).map(Value::Subjects),
                other => query_error(
                    Rule::Sort,
                    format!("Expected subjects, not {}", other.sort()),
                ),
            },
            Node::Steps { walk, input, depth } => {
                self.steps(engine, walk, input, *depth, true, scope)
            }
            Node::ReverseSteps { walk, input, depth } => {
                self.steps(engine, walk, input, *depth, false, scope)
            }
            Node::Rewrites { walk, input } => {
                let nodes = self.nodes_of(engine, input, scope)?;
                self.rewrites(engine, walk, &nodes)
                    .map(|uses| Value::Rewrites(Arc::new(uses)))
            }
            Node::Shortest { input, k } => {
                let relation = self.relation_of(engine, input, scope)?;
                Ok(Value::Shortest(Arc::new(Relation::shortest(
                    relation,
                    *k as usize,
                    self.work,
                )?)))
            }
            Node::All { input } => {
                let relation = self.relation_of(engine, input, scope)?;
                Ok(Value::All(Arc::new(relation.all(self.work)?)))
            }
            Node::Count { input } => {
                let relation = self.relation_of(engine, input, scope)?;
                Ok(Value::PathCounts(Arc::new(relation.counts(self.work)?)))
            }
            Node::Depth { input, by_source } => {
                let relation = self.relation_of(engine, input, scope)?;
                Ok(Value::Depths(Arc::new(
                    relation.depths(*by_source, self.work)?,
                )))
            }
            Node::Components { input } => {
                let relation = self.relation_of(engine, input, scope)?;
                Ok(Value::Components(Arc::new(
                    relation.cyclic(self.work)?.into_vec(),
                )))
            }
            Node::Dominators { input, by_source } => {
                let relation = self.relation_of(engine, input, scope)?;
                Ok(Value::Dominators(Arc::new(
                    relation.dominators(*by_source, self.work)?,
                )))
            }
            Node::Paths {
                walk,
                sources,
                targets,
                within,
            } => {
                let sources = self.nodes_of(engine, sources, scope)?;
                let counted = self.work.take(shared_bytes(&sources))?;
                let targets = self.nodes_of(engine, targets, scope)?;
                let _targets = self.work.take(shared_bytes(&targets))?;
                let (through, _through) = self.through_of(engine, within.as_deref(), scope)?;
                let relation = self.paths_relation(
                    engine,
                    (walk, Span::Toward, through.as_ref()),
                    &sources,
                    &targets,
                    true,
                )?;
                // The relation counts the sources it keeps.
                drop(counted);
                Ok(Value::Relation(Arc::new(relation)))
            }
            Node::Reaches { input } => {
                let relation = self.relation_of(engine, input, scope)?;
                let reads = match relation.narrowed_walk() {
                    Some(walk) => {
                        let walk = engine.spec.walks[walk].name.clone();
                        Some(engine.reads(&walk, self.overlays, self.work)?)
                    }
                    None => None,
                };
                let split = |caveat| engine.split(caveat);
                let reaches = relation.reaches(self.work, reads.as_ref(), split)?;
                Ok(Value::Reaches(Arc::new(reaches.into_vec())))
            }
            Node::IntroducedBy {
                packages,
                by_package,
            } => {
                let spec = &engine.spec;
                let (domain, walk) = spec.domain_walk()?;
                let uses = domain.uses()?;
                let packages = self.nodes_of(engine, packages, scope)?;
                let _packages = self.work.take(shared_bytes(&packages))?;
                let listers = Self::named_by(engine, domain, self.work)?;
                let (packages, targets) = dependencies_of(&packages, &listers, self.work)?;
                let _targets = self.work.take(targets.heap_bytes())?;
                let sources = Arc::new(self.matching(engine, walk.from, None, None, false)?);
                let counted = self.work.take(shared_bytes(&sources))?;
                let relation = self.paths_relation(
                    engine,
                    (&domain.walk, Span::Toward, None),
                    &sources,
                    &targets,
                    true,
                )?;
                // The relation counts the sources it keeps.
                drop(counted);
                if *by_package {
                    return Ok(Value::Introduced(Arc::new(Introductions {
                        uses: uses.to_string(),
                        relation,
                        listers,
                        packages,
                    })));
                }
                let mut found = SetBuilder::new(&engine.space, uses, self.work)?;
                relation.each_rooted(self.work, |source, node| found.end_at_every(source, node))?;
                Ok(Value::Subjects(found.done(&engine.space, self.work)?))
            }
            Node::CountBy {
                input,
                overlay,
                by,
                via,
                subjects,
            } => {
                let set = self.set_of(engine, input, scope)?;
                let held = self.where_(
                    engine,
                    &set,
                    overlay,
                    &Predicate::Exists,
                    false,
                    via.as_deref(),
                )?;
                let values = self.overlays.values.get(overlay).cloned();
                let steps = match (via, &values) {
                    (Some(via), Some(_)) => Self::lifts_to(engine, &set.kind, via)?,
                    _ => Vec::new(),
                };
                let by = by.as_deref().unwrap_or_default();
                let asked = (overlay.as_str(), by, steps.as_slice());
                let space = &engine.space;
                let found = match (*subjects, values) {
                    (true, values) => {
                        grouped::count_by_listed(space, values.as_deref(), &set, asked, self.work)?
                    }
                    (false, Some(values)) => {
                        grouped::count_by(space, &values, (&set, &held), asked, self.work)?
                    }
                    (false, None) => grouped::count_by_none(space, &set, self.work)?,
                };
                let _found = self.work.take(found.heap_bytes())?;
                Ok(Value::CountBy(Arc::new(found)))
            }
            Node::Variants { workspaces } => {
                let spec = &engine.spec;
                let (domain, _) = spec.domain_walk()?;
                let (workspace, reads) = (domain.workspace()?, domain.reads()?);
                let workspaces = match workspaces {
                    Some(workspaces) => self.set_of(engine, workspaces, scope)?,
                    None => SubjectSet::universe(&engine.space, workspace, self.work)?,
                };
                let read = self.under(engine, &workspaces, reads)?;
                let width = spec.subjects[engine.space.shape(workspace)?.subject]
                    .levels
                    .len();
                let shape = engine.space.shape_at(reads)?;
                let paired = engine.space.shape_by(shape).paired;
                let mut groups: FxMap<Vec<i32>, usize> = FxMap::default();
                let mut grouping = self.work.ticket();
                let mut rows = Counted::new(Vec::<(usize, Row)>::new(), self.work)?;
                read.each_row(&engine.space, self.work, &mut |space, work, row| {
                    let path = space.anchor_path(shape, row.a, row.p, work)?;
                    let Some(prefix) = path.get(..width) else {
                        return error(format!("{reads} has no {workspace} prefix"));
                    };
                    work.steps(width)?;
                    let group = match groups.get(prefix) {
                        Some(&group) => group,
                        None => {
                            let group = groups.len();
                            grouping.add(size_of_val(prefix))?;
                            grouping.room(&mut groups, 1)?;
                            groups.insert(prefix.to_vec(), group);
                            group
                        }
                    };
                    rows.push((group, row.clone()))
                })?;
                self.work.steps(groups.len() * width)?;
                let mut keys = Held::with_capacity(groups.len(), self.work)?;
                for key in groups.keys() {
                    keys.push_with(size_of_val(key.as_slice()), || key.clone())?;
                }
                let ordered = engine.space.in_subject_order(workspace, keys, self.work)?;
                let _ranking = self.work.take(groups.len() * size_of::<usize>())?;
                let mut rank = vec![0; groups.len()];
                for (at, prefix) in ordered.iter().enumerate() {
                    rank[groups[prefix]] = at;
                }
                charge_sort(rows.len(), self.work)?;
                rows.update(self.work, |rows, _| {
                    rows.sort_unstable_by_key(|&(group, _)| rank[group]);
                    Ok(())
                })?;
                let size = engine.space.graph.size();
                let mut found = Held::new(self.work);
                for (prefix, chunk) in ordered.iter().zip(rows.chunk_by(|x, y| x.0 == y.0)) {
                    let mut read = NodeSet::new(size, self.work);
                    for (_, row) in chunk {
                        if !paired {
                            self.work.one()?;
                            read.add(row.a)?;
                            continue;
                        }
                        let list = engine.space.end_list(shape, row.a, row.p, self.work)?;
                        let len = list.len() as u32;
                        self.work.steps(row.ends.count(len) as usize)?;
                        for (_, node) in list.at_each(row.ends.each(len)) {
                            read.add(node)?;
                        }
                    }
                    self.work.step(read.cost())?;
                    let mut named = Counted::new(Vec::new(), self.work)?;
                    let (dependencies, _read) = read.sorted()?;
                    for dependency in dependencies {
                        let packages =
                            packages_named(&engine.space.graph, domain, dependency, self.work)?;
                        named.extend(
                            packages.len(),
                            packages.into_iter().map(|package| (package, dependency)),
                        )?;
                    }
                    charge_sort(named.len(), self.work)?;
                    named.update(self.work, |named, _| {
                        named.sort_unstable();
                        named.dedup();
                        Ok(())
                    })?;
                    for group in named.chunk_by(|a, b| a.0 == b.0) {
                        self.work.steps(group.len())?;
                        if let [(package, _), _, ..] = *group {
                            let variant = Variant {
                                workspace: prefix.clone(),
                                package,
                                dependencies: group
                                    .iter()
                                    .map(|&(_, dependency)| dependency)
                                    .collect(),
                            };
                            found.push(variant)?;
                        }
                    }
                }
                Ok(Value::Variants(Arc::new(found.into_vec())))
            }
            Node::Dependents {
                packages,
                depth,
                within,
            } => {
                let spec = &engine.spec;
                let (domain, walk) = spec.domain_walk()?;
                // §7: what asks what reaches a node reads every unresolved node of its walks.
                self.passed_everything(engine, &walk.name)?;
                if let Some(unreached) = &domain.unreached {
                    self.passed_everything(engine, unreached)?;
                }
                let near = (Relation::within as Near, Span::Toward);
                let asked = (packages.as_ref(), *depth, within.as_deref());
                self.packages_near(engine, asked, scope, near)
            }
            Node::Dependencies {
                packages,
                depth,
                within,
            } => {
                let near = (Relation::onward as Near, Span::Around);
                let asked = (packages.as_ref(), *depth, within.as_deref());
                self.packages_near(engine, asked, scope, near)
            }
            Node::Why {
                packages,
                k,
                sources,
                within,
                total,
                by_source,
            } => {
                let (through, _through) = self.through_of(engine, within.as_deref(), scope)?;
                let asked = (packages.as_ref(), sources, Span::Toward);
                let (relation, listers, packages) =
                    self.domain_relation(engine, asked, through.as_ref(), scope)?;
                let asked = (*k as usize, *total, *by_source);
                Ok(Value::Why(Arc::new(
                    relation.why(listers, packages, asked, self.work)?,
                )))
            }
            Node::Dropped {
                packages,
                sources,
                by_source,
            } => {
                let spec = &engine.spec;
                let (domain, _) = spec.domain_walk()?;
                let found = self.domain_paths(
                    engine,
                    (packages, sources, Span::Whole),
                    scope,
                    |relation, named, engine, work| {
                        let asked: Vec<i32> = named.iter().map(|&(package, _)| package).collect();
                        let graph = &engine.space.graph;
                        relation.dropped(
                            *by_source,
                            &asked,
                            |node, work| {
                                if graph.kind_of(node) == domain.dependencies.kind {
                                    packages_named(graph, domain, node, work)
                                } else {
                                    Ok(Vec::new())
                                }
                            },
                            |caveat| engine.split(caveat),
                            work,
                        )
                    },
                )?;
                Ok(Value::Dropped(Arc::new(found.into_vec())))
            }
            Node::Explain {
                packages,
                overlays,
                sources,
            } => {
                let spec = &engine.spec;
                let (domain, walk) = spec.domain_walk()?;
                let attributing = Attributing::new(spec, walk, self.overlays, overlays, self.work)?;
                let model = engine.model(&domain.walk, self.work)?;
                let (relation, listers, packages) =
                    self.domain_relation(engine, (packages, sources, Span::Toward), None, scope)?;
                Ok(Value::Explain(Arc::new(Explaining {
                    spec: spec.clone(),
                    relation,
                    listers,
                    packages,
                    attributing,
                    model,
                })))
            }
            Node::Graph { input } => Ok(Value::Graphs(self.relation_of(engine, input, scope)?)),
            Node::Sources { input } => {
                let relation = self.relation_of(engine, input, scope)?;
                let sources = relation.sources(&mut self.work.ticket())?;
                Ok(Value::Nodes(Nodes::plain(sources)))
            }
        }
    }

    fn packages_near(
        &mut self,
        engine: &Engine,
        (packages, depth, within): (&Node, Option<f64>, Option<&Node>),
        scope: &mut HashMap<String, Value>,
        (near, span): (Near, Span),
    ) -> Done<Value> {
        let spec = &engine.spec;
        let (domain, walk) = spec.domain_walk()?;
        let unreached = domain
            .unreached
            .as_deref()
            .map(|name| spec.walk_named(name))
            .transpose()?;
        let packages = self.nodes_of(engine, packages, scope)?;
        let (through, counted) = self.through_of(engine, within, scope)?;
        let passing = passing(through.as_ref(), engine.space.graph.size(), self.work)?;
        drop((through, counted));
        let listers = Self::named_by(engine, domain, self.work)?;
        let (_, targets) = dependencies_of(&packages, &listers, self.work)?;
        let _targets = self.work.take(targets.heap_bytes())?;
        let mut found = Counted::new(Vec::new(), self.work)?;
        // §7: `dependents` reads every unresolved node and source of its walks already.
        let caveat = matches!(span, Span::Around);
        for walk in std::iter::once(walk).chain(unreached) {
            let sources = Arc::new(self.matching(engine, walk.from, None, None, false)?);
            let counted = self.work.take(shared_bytes(&sources))?;
            let relation =
                self.paths_relation(engine, (&walk.name, span, None), &sources, &targets, caveat)?;
            // The relation counts the sources it keeps.
            drop(counted);
            let (near, held) = near(&relation, depth, passing.as_ref(), self.work)?;
            found.extend(near.len(), near)?;
            drop(held);
        }
        let graph = &engine.space.graph;
        let mut named = Counted::new(Vec::new(), self.work)?;
        for &node in found.iter() {
            let packages = packages_named(graph, domain, node, self.work)?;
            named.extend(packages.len(), packages)?;
        }
        charge_sort(named.len(), self.work)?;
        let (named, held) = named.into_parts();
        self.values.join(held);
        Ok(Value::Nodes(Nodes::plain(sorted_unique(named))))
    }

    // §5's reach from `sources` to every package's dependencies, given per package to `then`.
    fn domain_paths<T>(
        &mut self,
        engine: &Engine,
        asked: (&Node, &Option<Box<Node>>, Span),
        scope: &mut HashMap<String, Value>,
        then: impl FnOnce(&Relation, Named, &Engine, &mut Work) -> Done<T>,
    ) -> Done<T> {
        let (relation, listers, packages) = self.domain_relation(engine, asked, None, scope)?;
        let named = named_in(&packages, &listers);
        then(&relation, named, engine, self.work)
    }

    // The relation from the sources to the packages' dependencies, the packages' dependencies
    // and the packages that have any.
    fn domain_relation(
        &mut self,
        engine: &Engine,
        (packages, sources, span): (&Node, &Option<Box<Node>>, Span),
        through: Through,
        scope: &mut HashMap<String, Value>,
    ) -> Done<(Relation, Arc<Listers>, Vec<i32>)> {
        let spec = &engine.spec;
        let (domain, walk) = spec.domain_walk()?;
        let source_kind = walk.owner.map_or(walk.from, |owner| owner.kind);
        let packages = self.nodes_of(engine, packages, scope)?;
        let sources = match sources {
            Some(sources) => self.nodes_of(engine, sources, scope)?,
            None => Arc::new(self.matching(engine, source_kind, None, None, false)?),
        };
        let listers = Self::named_by(engine, domain, self.work)?;
        let (packages, targets) = dependencies_of(&packages, &listers, self.work)?;
        let relation = self.paths_relation(
            engine,
            (&domain.walk, span, through),
            &sources,
            &targets,
            true,
        )?;
        Ok((relation, listers, packages))
    }

    fn named_by(engine: &Engine, domain: &Domain, work: &mut Work) -> Done<Arc<Listers>> {
        engine.space.listers_of(
            &Level::Slot {
                slot: domain.dependencies.slot,
                kind: domain.package,
            },
            &Level::Block {
                kind: domain.dependencies.kind,
            },
            work,
        )
    }

    // `caveat` false where the run's caveat already holds what the relation's reads.
    fn paths_relation(
        &mut self,
        engine: &Engine,
        (walk, span, through): (&str, Span, Through),
        sources: &Arc<Vec<i32>>,
        targets: &[i32],
        caveat: bool,
    ) -> Done<Relation> {
        let (model, unresolved) = engine.unresolved_of(walk, self.overlays, self.work)?;
        if let Some(through) = through {
            let reading = engine.reading(&model, (sources, Some(through)), self.work)?;
            // §7: a state the walk does not pass reads no list.
            self.work.steps(unresolved.nodes.len() + through.len())?;
            let passed = self.work.take(size_of_val(unresolved.nodes.as_slice()))?;
            let read = sorted_set(SetOperation::Intersect, through, &unresolved.nodes);
            let relation = Relation::build(reading, targets, &read, self.work)?;
            drop((read, passed));
            if caveat {
                self.caveat.extend(relation.caveat())?;
            }
            return Ok(relation);
        }
        if let Span::Whole = span {
            let reading = engine.reading(&model, (sources, None), self.work)?;
            let relation = Relation::build(reading, targets, &unresolved.nodes, self.work)?;
            if caveat {
                self.caveat.extend(relation.caveat())?;
            }
            return Ok(relation);
        }
        let asked = (span, sources.as_slice(), targets);
        let reading = engine.narrowed(&model, asked, self.work)?;
        let asked = (sources.clone(), model.walk);
        let relation = Relation::narrowed(reading, targets, asked, self.work)?;
        if caveat {
            let reads = engine.reads(walk, self.overlays, self.work)?;
            let (read, _held) = reads.caveat(sources, self.work)?;
            self.caveat.extend(read)?;
        }
        Ok(relation)
    }

    fn through_of(
        &mut self,
        engine: &Engine,
        within: Option<&Node>,
        scope: &mut HashMap<String, Value>,
    ) -> Done<(Option<Arc<Vec<i32>>>, Ticket)> {
        let through = within
            .map(|within| self.nodes_of(engine, within, scope))
            .transpose()?;
        let counted = self.work.take(through.as_ref().map_or(0, shared_bytes))?;
        Ok((through, counted))
    }

    fn relation_of(
        &mut self,
        engine: &Engine,
        at: &Node,
        scope: &mut HashMap<String, Value>,
    ) -> Done<Arc<Relation>> {
        match self.run(engine, at, scope)? {
            Value::Relation(relation) => Ok(relation),
            other => query_error(Rule::Sort, format!("Expected paths, not {}", other.sort())),
        }
    }

    fn node_value(
        &mut self,
        engine: &Engine,
        at: &Node,
        scope: &mut HashMap<String, Value>,
    ) -> Done<Nodes> {
        match self.run(engine, at, scope)? {
            Value::Nodes(nodes) => Ok(nodes),
            other => query_error(Rule::Sort, format!("Expected nodes, not {}", other.sort())),
        }
    }

    fn nodes_of(
        &mut self,
        engine: &Engine,
        at: &Node,
        scope: &mut HashMap<String, Value>,
    ) -> Done<Arc<Vec<i32>>> {
        let value = self.node_value(engine, at, scope)?;
        self.explicit_nodes(engine, &value)
    }

    fn set_of(
        &mut self,
        engine: &Engine,
        at: &Node,
        scope: &mut HashMap<String, Value>,
    ) -> Done<SubjectSet> {
        match self.run(engine, at, scope)? {
            Value::Subjects(set) => Ok(set),
            other => query_error(
                Rule::Sort,
                format!("Expected subjects, not {}", other.sort()),
            ),
        }
    }

    fn occurrences_of(
        &mut self,
        engine: &Engine,
        at: &Node,
        scope: &mut HashMap<String, Value>,
    ) -> Done<Occurrences> {
        match self.run(engine, at, scope)? {
            Value::Occurrences(occurrences) => Ok(occurrences),
            other => query_error(
                Rule::Sort,
                format!("Expected occurrences, not {}", other.sort()),
            ),
        }
    }

    fn explicit_nodes(&mut self, engine: &Engine, value: &Nodes) -> Done<Arc<Vec<i32>>> {
        if !value.complemented {
            return Ok(value.nodes.clone());
        }
        let listed = self.universe_list(engine, value)?;
        self.work.steps(listed.len())?;
        Ok(Arc::new(sorted_set(
            SetOperation::Except,
            &listed,
            &value.nodes,
        )))
    }

    fn universe_list(&mut self, engine: &Engine, value: &Nodes) -> Done<Vec<i32>> {
        match &value.universe {
            Some(universe) => Ok(engine.universe_nodes(universe, self.work)?.nodes.clone()),
            None => Ok(Vec::new()),
        }
    }

    fn holding(&mut self, engine: &Engine, value: &Nodes, nodes: &[i32]) -> Done<FxSet<i32>> {
        match &value.universe {
            Some(universe) => self.universe_holding(engine, universe, nodes),
            None => Ok(FxSet::default()),
        }
    }

    fn universe_holding(
        &mut self,
        engine: &Engine,
        universe: &Universe,
        nodes: &[i32],
    ) -> Done<FxSet<i32>> {
        if engine.universes.used(self.work, &universe.key) {
            return self.listed_holding(engine, universe, nodes);
        }
        let Some(kind) = universe.kind else {
            return self.held_by(engine, universe, nodes);
        };
        let of_kind: Vec<i32> = nodes
            .iter()
            .copied()
            .filter(|&node| engine.space.graph.kind_of(node) == kind)
            .collect();
        self.held_by(engine, universe, &of_kind)
    }

    fn listed_holding(
        &mut self,
        engine: &Engine,
        universe: &Universe,
        nodes: &[i32],
    ) -> Done<FxSet<i32>> {
        let listed = engine.universe_nodes(universe, self.work)?;
        Ok(nodes
            .iter()
            .copied()
            .filter(|node| listed.has.contains(node))
            .collect())
    }

    fn held_by(&mut self, engine: &Engine, universe: &Universe, nodes: &[i32]) -> Done<FxSet<i32>> {
        match &universe.source {
            UniverseSource::Ends { kind } => {
                let totals = self.end_totals(engine, kind, nodes)?;
                Ok(nodes
                    .iter()
                    .zip(totals.iter().copied())
                    .filter(|&(_, total)| total > 0.0)
                    .map(|(&node, _)| node)
                    .collect())
            }
            UniverseSource::Followed {
                op, slot, above, ..
            } => {
                let Some(above) = above else {
                    return Ok(FxSet::default());
                };
                let mut from = Held::with_capacity(nodes.len(), self.work)?;
                for &node in nodes {
                    let mut counted = self.work.ticket();
                    let found = self.counterparts(engine, *op, slot, node, &mut counted)?;
                    from.push_held(found, counted)?;
                }
                let flat = unique(
                    from.iter().map(Vec::len).sum(),
                    from.iter().flatten().copied(),
                    self.work,
                )?;
                let held = self.universe_holding(engine, above, &flat)?;
                Ok(nodes
                    .iter()
                    .zip(from.iter())
                    .filter(|(_, from)| from.iter().any(|node| held.contains(node)))
                    .map(|(&node, _)| node)
                    .collect())
            }
        }
    }

    fn counterparts(
        &mut self,
        engine: &Engine,
        op: Follow,
        slot: &str,
        node: i32,
        held: &mut Ticket,
    ) -> Done<Vec<i32>> {
        let found = match op {
            Follow::Follow => self.back_of(engine, node, slot, held)?,
            Follow::Listers(_) => self.forward_of(engine, node, slot, held)?,
        };
        self.work.steps(found.len() + 1)?;
        Ok(found)
    }

    fn followed(&mut self, engine: &Engine, op: Follow, slot: &str, input: &Nodes) -> Done<Nodes> {
        if !input.complemented {
            return Ok(Nodes::plain(engine.follow_step(
                self.work,
                op,
                slot,
                &input.nodes,
            )?));
        }
        // All but A: the nodes whose every counterpart in the universe is in A.
        let left = node_set(&input.nodes, self.work)?;
        let candidates = engine.follow_step(self.work, op, slot, &input.nodes)?;
        let mut around = Held::with_capacity(candidates.len(), self.work)?;
        for &node in &candidates {
            let mut counted = self.work.ticket();
            let found = self.counterparts(engine, op, slot, node, &mut counted)?;
            around.push_held(found, counted)?;
        }
        let unlisted = unique(
            around.iter().map(Vec::len).sum(),
            around
                .iter()
                .flatten()
                .copied()
                .filter(|node| !left.contains(node)),
            self.work,
        )?;
        let in_universe = self.holding(engine, input, &unlisted)?;
        let covered = Counted::collect(
            candidates.len(),
            candidates
                .iter()
                .zip(around.iter())
                .filter(|(_, around)| {
                    around
                        .iter()
                        .all(|node| left.contains(node) || !in_universe.contains(node))
                })
                .map(|(&node, _)| node),
            self.work,
        )?
        .into_parts();
        self.values.join(covered.1);
        let covered = covered.0;
        let above = input.universe.clone();
        let universe = Universe {
            key: format!(
                "{} {} {slot} {}",
                above.as_ref().map_or("", |above| above.key.as_str()),
                op.name(),
                op.kind().unwrap_or(-1)
            ),
            kind: op.kind(),
            source: UniverseSource::Followed {
                op,
                slot: slot.to_string(),
                above,
            },
        };
        Ok(Nodes {
            nodes: Arc::new(covered),
            complemented: true,
            universe: Some(Arc::new(universe)),
            within: None,
        })
    }

    fn back_of(
        &mut self,
        engine: &Engine,
        node: i32,
        slot: &str,
        held: &mut Ticket,
    ) -> Done<Vec<i32>> {
        let index = engine
            .listers_by_slot
            .get(self.work, slot, |building, work| {
                let graph = &engine.space.graph;
                work.steps(graph.size())?;
                let mut index: FxMap<i32, Vec<i32>> = FxMap::default();
                for at in 0..graph.size() as i32 {
                    work.tick()?;
                    let kind = graph.kind_of(at);
                    let Some(role) = (kind >= 0)
                        .then(|| Self::role_of(engine, kind, slot))
                        .flatten()
                    else {
                        continue;
                    };
                    for &listed in graph.targets(at, role)? {
                        if !index.contains_key(&listed) {
                            building.room(&mut index, 1)?;
                        }
                        let listers = index.entry(listed).or_default();
                        building.room(listers, 1)?;
                        listers.push(at);
                    }
                }
                Ok(index)
            })?;
        let listers = index.get(&node).map_or(&[][..], Vec::as_slice);
        held.add(size_of_val(listers))?;
        Ok(listers.to_vec())
    }

    fn forward_of(
        &mut self,
        engine: &Engine,
        node: i32,
        slot: &str,
        held: &mut Ticket,
    ) -> Done<Vec<i32>> {
        let graph = &engine.space.graph;
        let at = Self::slot_of(engine, graph.kind_of(node), slot)?;
        let targets = graph.targets(node, at)?;
        held.add(size_of_val(targets))?;
        Ok(targets.to_vec())
    }

    fn under(&mut self, engine: &Engine, set: &SubjectSet, kind: &str) -> Done<SubjectSet> {
        let steps = Self::lifts_to(engine, kind, &set.kind)?;
        self.under_steps(engine, set, &steps)
    }

    fn under_steps(
        &mut self,
        engine: &Engine,
        set: &SubjectSet,
        steps: &[Lift],
    ) -> Done<SubjectSet> {
        let Some(kind) = steps.first().map(|step| step.from.as_str()) else {
            return Ok(set.clone());
        };
        if steps.iter().any(|step| !matches!(step.lift, LiftType::End)) {
            let mut found = set.clone();
            for step in steps.iter().rev() {
                found = match step.lift {
                    LiftType::End => self.lowered(engine, &found, &step.from)?,
                    _ => self.preimage(engine, &found, step)?,
                };
            }
            return Ok(found);
        }
        if !set.complemented {
            return self.lowered(engine, set, kind);
        }
        self.passed_lowering(engine, set, kind)?;
        let lowered = self.lowered_all_but(engine, &set.plain(), kind)?;
        Ok(SubjectSet {
            complemented: true,
            ..lowered
        })
    }

    // A subject outside a lift's domain lifts to none, so the preimage of all
    // but some subjects is no complement and needs them written out.
    fn preimage(&mut self, engine: &Engine, set: &SubjectSet, step: &Lift) -> Done<SubjectSet> {
        let set = engine.space.explicit(set, self.work)?;
        let ends = self.ends(engine, &set)?.nodes;
        let named = match step.lift {
            LiftType::Reach { slot, .. } | LiftType::Name { slot, .. } => {
                let name = self.slot_name(engine, step, slot)?;
                let mut listers = Counted::new(Vec::new(), self.work)?;
                for &end in ends.iter() {
                    let mut counted = self.work.ticket();
                    let found = self.back_of(engine, end, &name, &mut counted)?;
                    self.work.steps(found.len() + 1)?;
                    listers.extend(found.len(), found)?;
                }
                let subject = engine.space.shape(&step.from)?.subject;
                let end = engine.spec.subjects[subject]
                    .levels
                    .last()
                    .map_or(-1, Level::kind);
                charge_sort(listers.len(), self.work)?;
                let graph = &engine.space.graph;
                listers.update(self.work, |listers, _| {
                    listers.retain(|&node| graph.kind_of(node) == end);
                    listers.sort_unstable();
                    listers.dedup();
                    Ok(())
                })?;
                let (listers, held) = listers.into_parts();
                self.values.join(held);
                Arc::new(listers)
            }
            _ => ends,
        };
        self.passed_all(engine, &step.from)?;
        let candidates = self.ending_in(engine, &step.from, &named)?;
        // A name lift's subjects are its nodes, so every candidate is in the preimage.
        if matches!(step.lift, LiftType::Name { .. }) {
            return Ok(candidates);
        }
        let steps = [step.clone()];
        let mut positions = EndPositions::new(self.work)?;
        self.filtered(engine, &candidates, &mut |engine, work, path| {
            for lifted in engine.space.lifted_through(&steps, path)? {
                work.one()?;
                if Self::holds(engine, work, &set, &lifted, &mut positions)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    fn at(&mut self, engine: &Engine, set: &SubjectSet, nodes: &[i32]) -> Done<SubjectSet> {
        let by_level = self.by_level(engine, &set.kind, nodes)?;
        if !set.complemented {
            let wanted = node_set(nodes, self.work)?;
            let levels: Vec<usize> = by_level.iter().map(|(level, _)| *level).collect();
            return self.filtered(engine, set, &mut |_, work, path| {
                work.steps(levels.len())?;
                Ok(levels
                    .iter()
                    .any(|&level| path.get(level).is_some_and(|node| wanted.contains(node))))
            });
        }
        let mut found = SubjectSet::empty(&engine.space, &set.kind, self.work)?;
        for (level, held) in by_level.iter() {
            let more = self.holding_at(engine, &set.kind, *level, held)?;
            found = combine_sets(&engine.space, &found, &more, Operation::Union, self.work)?;
        }
        combine_sets(&engine.space, set, &found, Operation::Intersect, self.work)
    }

    fn by_level(&mut self, engine: &Engine, kind: &str, nodes: &[i32]) -> Done<Counted<ByLevel>> {
        let subject = engine.space.shape(kind)?.subject;
        let levels = &engine.spec.subjects[subject].levels;
        let mut by_level = Counted::new(Vec::new(), self.work)?;
        for &node in nodes {
            self.work.one()?;
            let node_kind = engine.space.graph.kind_of(node);
            let mut holding = (0..levels.len()).filter(|&at| levels[at].kind() == node_kind);
            let (Some(level), None) = (holding.next(), holding.next()) else {
                return error(format!("No one level of {kind} holds node {node}"));
            };
            by_level.grow(self.work, |by_level: &mut ByLevel, held, _| {
                match by_level.iter_mut().find(|(at, _)| *at == level) {
                    Some((_, nodes)) => {
                        held.room(nodes, 1)?;
                        nodes.push(node);
                    }
                    None => {
                        held.room(by_level, 1)?;
                        held.add(size_of::<i32>())?;
                        by_level.push((level, vec![node]));
                    }
                }
                Ok(())
            })?;
        }
        Ok(by_level)
    }

    fn holding_at(
        &mut self,
        engine: &Engine,
        kind: &str,
        level: usize,
        nodes: &[i32],
    ) -> Done<SubjectSet> {
        let shape = engine.space.shape_at(kind)?;
        let (subject, anchor, paired) = {
            let shape = engine.space.shape_by(shape);
            (shape.subject, shape.at, shape.paired)
        };
        if level > anchor {
            return self.ending_in(engine, kind, nodes);
        }
        if level == anchor {
            let mut out = SetBuilder::new(&engine.space, kind, self.work)?;
            for &a in nodes {
                self.work.one()?;
                out.every_at(&engine.space, a, self.work)?;
            }
            return out.done(&engine.space, self.work);
        }
        let spec = &engine.spec;
        let levels = &spec.subjects[subject].levels;
        let mut anchors = listed(nodes, self.work)?;
        for below in &levels[level + 1..=anchor] {
            let &Level::Slot { slot, kind: listed } = below else {
                return error(format!("{kind} reaches its anchor by no slot"));
            };
            let mut next = Counted::new(Vec::new(), self.work)?;
            for &node in anchors.iter() {
                let targets = engine.space.graph.targets(node, slot)?;
                self.work.steps(targets.len() + 1)?;
                next.extend(
                    targets.len(),
                    targets
                        .iter()
                        .copied()
                        .filter(|&target| engine.space.graph.kind_of(target) == listed),
                )?;
            }
            charge_sort(next.len(), self.work)?;
            next.update(self.work, |next, _| {
                next.sort_unstable();
                next.dedup();
                Ok(())
            })?;
            anchors = next;
        }
        let wanted = node_set(nodes, self.work)?;
        let mut out = SetBuilder::new(&engine.space, kind, self.work)?;
        for &a in anchors.iter() {
            self.work.one()?;
            for p in 0..engine.space.total_by(shape, a, self.work)? as u32 {
                self.work.one()?;
                let prefix = engine.space.prefix(kind, a, p, self.work)?;
                let held = prefix.get(level).is_some_and(|node| wanted.contains(node));
                if held && (!paired || !engine.space.end_list(shape, a, p, self.work)?.is_empty()) {
                    out.row(a, p, Ends::Every)?;
                }
            }
        }
        out.done(&engine.space, self.work)
    }

    fn ending_in(&mut self, engine: &Engine, kind: &str, nodes: &[i32]) -> Done<SubjectSet> {
        let shape = engine.space.shape(kind)?;
        let (subject, anchor, paired) = (shape.subject, shape.at, shape.paired);
        if !paired {
            return self.holding_at(engine, kind, anchor, nodes);
        }
        let spec = &engine.spec;
        if let Some(Level::Walk { walk, .. }) = spec.subjects[subject].levels.last() {
            let model = engine.model(walk, self.work)?;
            let identities = model.identities(self.work)?;
            let mut reached = SetBuilder::new(&engine.space, kind, self.work)?;
            model.each_hit(nodes, self.work, &mut |work, identity, found| {
                for &source in identities.sources_of(identity) {
                    for &node in found {
                        work.one()?;
                        reached.end_at_every(source, node)?;
                    }
                }
                Ok(())
            })?;
            return reached.done(&engine.space, self.work);
        }
        let wanted = node_set(nodes, self.work)?;
        let universe = SubjectSet::universe(&engine.space, kind, self.work)?;
        let all = engine.space.explicit(&universe, self.work)?;
        self.filtered(engine, &all, &mut |_, work, path| {
            work.one()?;
            Ok(path.last().is_some_and(|node| wanted.contains(node)))
        })
    }

    fn direct_subjects(&mut self, engine: &Engine, set: &SubjectSet) -> Done<SubjectSet> {
        let walk = engine.walk_ending(&set.kind)?;
        let (from, roots) = {
            let walk = engine.spec.walk_named(&walk)?;
            (walk.from, walk.roots)
        };
        for &source in self.hiding(engine, from, roots)?.iter() {
            if set.holds_at(&engine.space, source, self.work)? {
                self.caveat.insert(source)?;
            }
        }
        let model = engine.model(&walk, self.work)?;
        let shape = engine.space.shape_at(&set.kind)?;
        let sources = if set.complemented {
            let (anchor, _) = engine.space.cell_kinds(&set.kind)?;
            listed(engine.space.graph.block(anchor), self.work)?
        } else {
            let mut listed = Counted::new(Vec::new(), self.work)?;
            for row in set.rows.iter() {
                self.work.one()?;
                if listed.last() != Some(&row.a) {
                    listed.push(row.a)?;
                }
            }
            listed
        };
        let mut rooted = SetBuilder::new(&engine.space, &set.kind, self.work)?;
        for &a in sources.iter() {
            self.work.one()?;
            if engine.space.total_by(shape, a, self.work)? == 0 {
                continue;
            }
            let roots = model.roots(a);
            self.work.steps(roots.len())?;
            for &root in roots {
                rooted.end_at_every(a, root)?;
            }
        }
        let rooted = rooted.done(&engine.space, self.work)?;
        combine_sets(&engine.space, set, &rooted, Operation::Intersect, self.work)
    }

    fn lowered(&mut self, engine: &Engine, set: &SubjectSet, kind: &str) -> Done<SubjectSet> {
        self.passed_lowering(engine, set, kind)?;
        let mut read = Held::new(self.work);
        let lowered = lower_to(&engine.space, set, kind, self.work, &mut |_, a, p| {
            read.push((a, p))
        })?;
        self.passed_below(engine, kind, &read)?;
        Ok(lowered)
    }

    /// The walks a kind's last level reads, each with where its sources are.
    fn walks_below(engine: &Engine, kind: &str) -> Done<Vec<(String, Source)>> {
        let subject = engine.space.shape(kind)?.subject;
        Ok(match engine.spec.subjects[subject].levels.last() {
            Some(Level::Walk { walk, .. }) => vec![(walk.clone(), Source::Anchor)],
            Some(Level::Union { parts, .. }) => parts
                .iter()
                .map(|part| match part {
                    UnionPart::Each { each, walk } => (walk.clone(), Source::Slot(*each)),
                    UnionPart::Level { walk } => (walk.clone(), Source::Above),
                })
                .collect(),
            _ => Vec::new(),
        })
    }

    fn passed_below(&mut self, engine: &Engine, kind: &str, read: &[(i32, u32)]) -> Done<()> {
        if Self::reaches_below(engine, kind)? {
            let mut anchors = Counted::new(Vec::new(), self.work)?;
            for &(a, _) in read {
                if anchors.last() != Some(&a) {
                    anchors.push(a)?;
                }
            }
            let anchors = Self::sorted(anchors, self.work)?;
            self.passed_reach(engine, kind, &anchors)?;
        }
        let walks = Self::walks_below(engine, kind)?;
        if walks.is_empty() || read.is_empty() {
            return Ok(());
        }
        for (walk, source) in walks {
            let mut sources = Counted::new(Vec::new(), self.work)?;
            let mut last = None;
            for &(a, p) in read {
                self.work.one()?;
                if !matches!(source, Source::Above) && last == Some(a) {
                    continue;
                }
                last = Some(a);
                self.source_at(engine, kind, source, a, p, &mut sources)?;
            }
            self.passed_sources(engine, &walk, sources)?;
        }
        Ok(())
    }

    fn source_at(
        &mut self,
        engine: &Engine,
        kind: &str,
        source: Source,
        a: i32,
        p: u32,
        sources: &mut Counted<Vec<i32>>,
    ) -> Done<()> {
        match source {
            Source::Anchor => sources.push(a),
            Source::Slot(slot) => {
                let targets = engine.space.graph.targets(a, slot)?;
                self.work.steps(targets.len())?;
                sources.extend(targets.len(), targets.iter().copied())
            }
            Source::Above => {
                let at = engine.space.shape(kind)?.at;
                let prefix = engine.space.prefix(kind, a, p, self.work)?;
                match at.checked_sub(1).and_then(|above| prefix.get(above)) {
                    Some(&above) if sources.last() != Some(&above) => sources.push(above),
                    _ => Ok(()),
                }
            }
        }
    }

    fn passed_sources(
        &mut self,
        engine: &Engine,
        walk: &str,
        sources: Counted<Vec<i32>>,
    ) -> Done<()> {
        let sources = Self::sorted(sources, self.work)?;
        self.passed_from(engine, walk, &sources)
    }

    // The lowering of a set whose complement is asked for: every anchor and
    // prefix outside its lowering to the level above `kind` reads its ends.
    fn lowered_all_but(
        &mut self,
        engine: &Engine,
        set: &SubjectSet,
        kind: &str,
    ) -> Done<SubjectSet> {
        let parent = engine.space.lift_path(kind, &set.kind).and_then(|path| {
            path.first()
                .filter(|step| matches!(step.lift, LiftType::End))
                .map(|step| step.to.clone())
        });
        let reads =
            !Self::walks_below(engine, kind)?.is_empty() || Self::reaches_below(engine, kind)?;
        let (Some(parent), true) = (parent, reads) else {
            return lower_to(&engine.space, set, kind, self.work, &mut |_, _, _| Ok(()));
        };
        let above = lower_to(
            &engine.space,
            set,
            &parent,
            self.work,
            &mut |_, _, _| Ok(()),
        )?;
        let mut read = Held::new(self.work);
        engine.space.all_but(&above, self.work, &mut |_, _, row| {
            read.push((row.a, row.p))
        })?;
        self.passed_below(engine, kind, &read)?;
        drop(read);
        lower_one(
            &engine.space,
            &above,
            kind,
            self.work,
            &mut |_, _, _| Ok(()),
        )
    }

    // The nodes subjects end in; for all but A, every end node but those whose
    // every subject is in A, which are among A's own.
    fn ends(&mut self, engine: &Engine, set: &SubjectSet) -> Done<Nodes> {
        let shape_at = engine.space.shape_at(&set.kind)?;
        let paired = engine.space.shape_by(shape_at).paired;
        let size = engine.space.graph.size();
        let (mut ends, mut order) = (NodeSet::new(size, self.work), NodeSet::new(size, self.work));
        let (mut left, mut tallied) = (FxMap::<i32, f64>::default(), self.work.ticket());
        let mut add = |end: i32| -> Done<()> {
            if !set.complemented {
                return ends.add(end);
            }
            if let Some(count) = left.get_mut(&end) {
                *count += 1.0;
                return Ok(());
            }
            tallied.room(&mut left, 1)?;
            order.add(end)?;
            left.insert(end, 1.0);
            Ok(())
        };
        let mut last: Option<(List, &Ends)> = None;
        for row in set.rows.iter() {
            self.work.one()?;
            if !paired {
                add(row.a)?;
                continue;
            }
            let list = engine.space.end_list(shape_at, row.a, row.p, self.work)?;
            let seen = last
                .as_ref()
                .is_some_and(|(known, ends)| known.same(&list) && ends.shares(&row.ends));
            if seen && !set.complemented {
                continue;
            }
            for (_, node) in list.at_each(row.ends.each(list.len() as u32)) {
                self.work.one()?;
                add(node)?;
            }
            last = Some((list, &row.ends));
        }
        if !set.complemented {
            self.work.step(ends.cost())?;
            let (sorted, held) = ends.sorted()?;
            self.values.join(held);
            return Ok(Nodes {
                nodes: Arc::new(sorted),
                complemented: false,
                universe: None,
                within: Some(ends_key(&set.kind)),
            });
        }
        let kind = &set.kind;
        let (a, b) = engine.space.cell_kinds(kind)?;
        let universe = Universe {
            key: ends_key(kind),
            kind: Some(if paired { b } else { a }),
            source: UniverseSource::Ends { kind: kind.clone() },
        };
        self.work.step(order.cost())?;
        let (candidates, _candidates) = order.sorted()?;
        let totals = self.end_totals(engine, kind, &candidates)?;
        let covered = Counted::collect(
            candidates.len(),
            candidates
                .iter()
                .copied()
                .zip(totals.iter().copied())
                .filter(|(node, total)| left.get(node).copied().unwrap_or(0.0) >= *total)
                .map(|(node, _)| node),
            self.work,
        )?
        .into_parts();
        self.values.join(covered.1);
        let covered = covered.0;
        Ok(Nodes {
            nodes: Arc::new(covered),
            complemented: true,
            universe: Some(Arc::new(universe)),
            within: None,
        })
    }

    fn end_totals(&mut self, engine: &Engine, kind: &str, ends: &[i32]) -> Done<Arc<Vec<f64>>> {
        self.work.steps(ends.len())?;
        let keyed = self.work.take(size_of_val(ends))?;
        let key = (kind.to_string(), ends.to_vec());
        let totals = engine.end_totals.get(self.work, &key, |_, work| {
            Self::count_ends(engine, kind, ends, work)
        })?;
        drop(keyed);
        Ok(totals)
    }

    fn count_ends(engine: &Engine, kind: &str, ends: &[i32], work: &mut Work) -> Done<Vec<f64>> {
        let shape_at = engine.space.shape_at(kind)?;
        let (paired, subject) = {
            let shape = engine.space.shape_by(shape_at);
            (shape.paired, shape.subject)
        };
        let mut totals = Held::with_capacity(ends.len(), work)?;
        if !paired {
            for &node in ends {
                let total = engine.space.total_by(shape_at, node, work)? as f64;
                totals.push(total)?;
            }
            return Ok(totals.into_parts().0);
        }
        for _ in ends {
            totals.push(0.0)?;
        }
        let (mut totals, held) = totals.into_parts();
        let slot_of = {
            let mut building = work.take(table_bytes_for::<(i32, usize)>(ends.len()))?;
            let slot_of: FxMap<i32, usize> = ends
                .iter()
                .enumerate()
                .map(|(at, &node)| (node, at))
                .collect();
            building.join(held);
            (slot_of, building)
        };
        let spec = &engine.spec;
        if let Some(Level::Walk { walk, .. }) = spec.subjects[subject].levels.last() {
            let model = engine.model(walk, work)?;
            let identities = model.identities(work)?;
            let space = &engine.space;
            model.each_hit(ends, work, &mut |work, identity, reached| {
                let mut total = 0.0;
                work.steps(identities.sources_of(identity).len())?;
                for &source in identities.sources_of(identity) {
                    total += space.total_by(shape_at, source, work)? as f64;
                }
                work.steps(reached.len())?;
                for node in reached {
                    if let Some(&slot) = slot_of.0.get(node) {
                        totals[slot] += total;
                    }
                }
                Ok(())
            })?;
        } else {
            engine.each_end(kind, work, &mut |end, subjects| {
                if let Some(&slot) = slot_of.0.get(&end) {
                    totals[slot] += subjects as f64;
                }
            })?;
        }
        for (at, node) in ends.iter().enumerate() {
            totals[at] = totals[slot_of.0[node]];
        }
        Ok(totals)
    }

    // Complemented values are relative to their universe, so a listed node not
    // known to lie in it is tested against it.
    fn combine_nodes(
        &mut self,
        engine: &Engine,
        operation: SetOperation,
        left: &Nodes,
        right: &Nodes,
    ) -> Done<Nodes> {
        let nodes = |list: Vec<i32>, within: Option<String>| Nodes {
            nodes: Arc::new(list),
            complemented: false,
            universe: None,
            within,
        };
        if !left.complemented && !right.complemented {
            let within = match operation {
                SetOperation::Union => {
                    if left.within == right.within {
                        left.within.clone()
                    } else {
                        None
                    }
                }
                SetOperation::Intersect => left.within.clone().or_else(|| right.within.clone()),
                SetOperation::Except => left.within.clone(),
            };
            return Ok(nodes(
                sorted_set(operation, &left.nodes, &right.nodes),
                within,
            ));
        }
        let key = |value: &Nodes| value.universe.as_ref().map(|universe| universe.key.clone());
        if left.complemented && right.complemented && key(left) != key(right) {
            let explicit = self.explicit_nodes(engine, right)?;
            return self.combine_nodes(engine, operation, left, &Nodes::plain(explicit.to_vec()));
        }
        let universe = left.universe.clone().or_else(|| right.universe.clone());
        let in_universe = universe.as_ref().map(|universe| universe.key.clone());
        let flipped = |list: Vec<i32>| Nodes {
            nodes: Arc::new(list),
            complemented: true,
            universe: universe.clone(),
            within: None,
        };
        if left.complemented && right.complemented {
            return Ok(match operation {
                SetOperation::Union => flipped(sorted_set(
                    SetOperation::Intersect,
                    &left.nodes,
                    &right.nodes,
                )),
                SetOperation::Intersect => {
                    flipped(sorted_set(SetOperation::Union, &left.nodes, &right.nodes))
                }
                SetOperation::Except => nodes(
                    sorted_set(SetOperation::Except, &right.nodes, &left.nodes),
                    in_universe,
                ),
            });
        }
        let (all, listed) = if left.complemented {
            (left, right)
        } else {
            (right, left)
        };
        let split =
            |this: &mut Self, engine: &Engine, list: &[i32]| -> Done<(Vec<i32>, Vec<i32>)> {
                if listed.within.is_some() && listed.within == key(all) {
                    return Ok((list.to_vec(), Vec::new()));
                }
                let marks = this.holding(engine, all, list)?;
                Ok(list.iter().partition(|at| marks.contains(at)))
            };
        Ok(match operation {
            SetOperation::Union => {
                let (_, outside) = split(self, engine, &listed.nodes)?;
                if !outside.is_empty() {
                    let explicit = self.explicit_nodes(engine, all)?;
                    nodes(
                        sorted_set(SetOperation::Union, &explicit, &listed.nodes),
                        None,
                    )
                } else {
                    flipped(sorted_set(SetOperation::Except, &all.nodes, &listed.nodes))
                }
            }
            SetOperation::Intersect => {
                let (inside, _) = split(self, engine, &listed.nodes)?;
                nodes(
                    sorted_set(SetOperation::Except, &inside, &all.nodes),
                    in_universe,
                )
            }
            SetOperation::Except => {
                if left.complemented {
                    let (inside, _) = split(self, engine, &listed.nodes)?;
                    flipped(sorted_set(SetOperation::Union, &all.nodes, &inside))
                } else {
                    let (inside, outside) = split(self, engine, &listed.nodes)?;
                    let kept = sorted_set(
                        SetOperation::Union,
                        &sorted_set(SetOperation::Intersect, &inside, &all.nodes),
                        &outside,
                    );
                    let within = if outside.is_empty() {
                        in_universe
                    } else {
                        None
                    };
                    nodes(kept, within)
                }
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn steps(
        &mut self,
        engine: &Engine,
        walk: &str,
        input: &Node,
        depth: Option<f64>,
        forward: bool,
        scope: &mut HashMap<String, Value>,
    ) -> Done<Value> {
        let model = engine.model(walk, self.work)?;
        let seeds = self.nodes_of(engine, input, scope)?;
        let reverse = match forward {
            true => None,
            false => Some(model.reverse(self.work)?),
        };
        let edges = |node: i32| match &reverse {
            Some(reverse) => reverse.of(node),
            None => model.step(node),
        };
        if !forward {
            self.passed_steps(engine, walk)?;
        }
        self.work.steps(seeds.len())?;
        // Whether a step reaches each node queued; seeds start unreached.
        let mut held = self.work.ticket();
        let mut reached: FxMap<i32, bool> = FxMap::default();
        held.room(&mut reached, seeds.len())?;
        reached.extend(seeds.iter().map(|&seed| (seed, false)));
        let mut queue: Vec<i32> = Vec::new();
        held.room(&mut queue, reached.len())?;
        queue.extend(reached.keys().copied());
        let (mut head, mut level, mut level_end) = (0, 0.0, queue.len());
        while head < queue.len() {
            if head == level_end {
                level += 1.0;
                level_end = queue.len();
            }
            if depth.is_some_and(|depth| level >= depth) {
                break;
            }
            let next = edges(queue[head]);
            head += 1;
            self.work.steps(next.len() + 1)?;
            for &child in next {
                if let Some(seen) = reached.get_mut(&child) {
                    *seen = true;
                    continue;
                }
                held.room(&mut reached, 1)?;
                held.room(&mut queue, 1)?;
                reached.insert(child, true);
                queue.push(child);
            }
        }
        if forward {
            let (kind, step) = {
                let walk = engine.spec.walk_named(walk)?;
                (walk.node, walk.step)
            };
            let lists = self.hidden_lists(engine, kind, step)?;
            self.work.steps(head)?;
            self.caveat.extend(
                queue[..head]
                    .iter()
                    .copied()
                    .filter(|&node| Self::hides(&lists, node)),
            )?;
        }
        let found = Counted::collect(
            reached.len(),
            reached
                .into_iter()
                .filter_map(|(node, reached)| reached.then_some(node)),
            self.work,
        )?;
        charge_sort(found.len(), self.work)?;
        let (found, held) = found.into_parts();
        self.values.join(held);
        Ok(Value::Nodes(Nodes::plain(sorted_unique(found))))
    }

    fn rewrites(&mut self, engine: &Engine, walk: &str, nodes: &[i32]) -> Done<Vec<RewriteUse>> {
        let model = engine.model(walk, self.work)?;
        let wanted = node_set(nodes, self.work)?;
        let (mut by_pair, mut held) = (FxMap::<i32, Vec<i32>>::default(), self.work.ticket());
        for source in 0..model.size as i32 {
            let pairs = model.rewrites(source);
            self.work.steps(pairs.len() + 1)?;
            for &pair in pairs {
                let (from, _) = model.pair(pair);
                if !wanted.contains(&from) {
                    continue;
                }
                if !by_pair.contains_key(&pair) {
                    held.room(&mut by_pair, 1)?;
                    by_pair.insert(pair, Vec::new());
                }
                let sources = by_pair.get_mut(&pair).expect("inserted above");
                held.room(sources, 1)?;
                sources.push(source);
            }
        }
        held.add(by_pair.len() * size_of::<RewriteUse>())?;
        let mut uses: Vec<RewriteUse> = by_pair
            .into_iter()
            .map(|(pair, sources)| RewriteUse {
                pair,
                from: model.pair(pair).0,
                to: model.pair(pair).1,
                sources,
            })
            .collect();
        uses.sort_unstable_by_key(|each| each.pair);
        Ok(uses)
    }

    // Each walk identity that reaches a target, read by its sources.
    fn occurrences(
        &mut self,
        engine: &Engine,
        kind: &str,
        targets: Arc<Vec<i32>>,
    ) -> Done<Occurrences> {
        let walk_name = engine.walk_ending(kind)?;
        let model = engine.model(&walk_name, self.work)?;
        let identities = model.identities(self.work)?;
        let mut reached = SetBuilder::new(&engine.space, kind, self.work)?;
        model.each_hit(&targets, self.work, &mut |work, identity, found| {
            for &source in identities.sources_of(identity) {
                for &node in found {
                    work.one()?;
                    reached.end_at_every(source, node)?;
                }
            }
            Ok(())
        })?;
        let reached = reached.done(&engine.space, self.work)?;
        Ok(Occurrences {
            kind: kind.to_string(),
            targets,
            reached,
        })
    }

    fn direct(&mut self, engine: &Engine, occurrences: &Occurrences) -> Done<Occurrences> {
        Ok(Occurrences {
            reached: self.direct_subjects(engine, &occurrences.reached)?,
            ..occurrences.clone()
        })
    }

    // Overlay values name subjects the document has, so the subjects of a
    // whole kind holding one are the matches, and with `via` the matches' own
    // subjects written out below them.
    fn where_(
        &mut self,
        engine: &Engine,
        input: &SubjectSet,
        overlay: &str,
        predicate: &Predicate,
        negate: bool,
        via: Option<&str>,
    ) -> Done<SubjectSet> {
        if !self.overlays.present {
            return query_error(Rule::Overlay, "The engine has no overlays".to_string());
        }
        let matched = engine.overlay_index.matching(
            &engine.space,
            self.overlays,
            overlay,
            predicate,
            self.work,
        )?;
        let holding = match via {
            None => combine_sets(
                &engine.space,
                input,
                &matched,
                Operation::Intersect,
                self.work,
            )?,
            Some(via) => {
                self.passed_all(engine, via)?;
                if input.complemented {
                    let below = self.under(engine, &matched, &input.kind)?;
                    combine_sets(
                        &engine.space,
                        input,
                        &below,
                        Operation::Intersect,
                        self.work,
                    )?
                } else {
                    self.passed_under(engine, &matched, &input.kind)?;
                    self.semi_join(engine, input, &matched, via)?
                }
            }
        };
        if negate {
            combine_sets(&engine.space, input, &holding, Operation::Except, self.work)
        } else {
            Ok(holding)
        }
    }

    fn lifts_to(engine: &Engine, from: &str, to: &str) -> Done<Vec<Lift>> {
        match engine.space.lift_path(from, to) {
            Some(path) => Ok(path),
            None => Err(Fail::Unanswerable(format!(
                "No lift takes {from} subjects to {to}"
            ))),
        }
    }

    fn holds(
        engine: &Engine,
        work: &mut Work,
        set: &SubjectSet,
        path: &[i32],
        positions: &mut EndPositions,
    ) -> Done<bool> {
        let shape = engine.space.shape_at(&set.kind)?;
        let Some((a, p, end)) = engine.space.subject_at(shape, path, work)? else {
            return Ok(false);
        };
        let held = match (set.row(a, p), end) {
            (None, _) => false,
            (Some(row), None) => {
                debug_assert_eq!(row.ends, Ends::Every);
                true
            }
            (Some(row), Some(b)) => positions
                .in_row(&engine.space, shape, (a, p), b, work)?
                .is_some_and(|at| row.ends.contains(at)),
        };
        Ok(held != set.complemented)
    }

    /// The subjects of a plain set that `keep` holds for.
    fn filtered(&mut self, engine: &Engine, set: &SubjectSet, keep: &mut Keep) -> Done<SubjectSet> {
        let shape = engine.space.shape_at(&set.kind)?;
        let mut out = SetBuilder::new(&engine.space, &set.kind, self.work)?;
        for row in set.rows.iter() {
            self.work.one()?;
            let (mut path, list) = engine.space.row_path(shape, row, self.work)?;
            let Some(list) = list else {
                if keep(engine, self.work, &path)? {
                    out.row(row.a, row.p, Ends::Every)?;
                }
                continue;
            };
            let len = list.len() as u32;
            self.work.steps(words_for(list.len()))?;
            path.push(0);
            let last = path.len() - 1;
            let mut kept = Vec::new();
            for (at, node) in list.at_each(row.ends.each(len)) {
                self.work.one()?;
                path[last] = node;
                if keep(engine, self.work, &path)? {
                    kept.push(at);
                }
            }
            if let Some(ends) = Positions::of(kept, len, self.work)? {
                out.row(row.a, row.p, ends)?;
            }
        }
        out.done(&engine.space, self.work)
    }

    /// The input subjects whose lifted subject is in `matched`.
    fn semi_join(
        &mut self,
        engine: &Engine,
        input: &SubjectSet,
        matched: &SubjectSet,
        via: &str,
    ) -> Done<SubjectSet> {
        let steps = Self::lifts_to(engine, &input.kind, via)?;
        let mut positions = EndPositions::new(self.work)?;
        self.filtered(engine, input, &mut |engine, work, path| {
            for lifted in engine.space.lifted_through(&steps, path)? {
                work.one()?;
                if Self::holds(engine, work, matched, &lifted, &mut positions)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    // What `under` reads, without lowering into `kind` itself.
    fn passed_under(&mut self, engine: &Engine, set: &SubjectSet, kind: &str) -> Done<()> {
        debug_assert!(!set.complemented, "a match is plain");
        let steps = Self::lifts_to(engine, kind, &set.kind)?;
        self.passed_under_steps(engine, set, &steps)
    }

    fn passed_under_steps(
        &mut self,
        engine: &Engine,
        set: &SubjectSet,
        steps: &[Lift],
    ) -> Done<()> {
        let Some((last, above)) = steps.split_first() else {
            return Ok(());
        };
        if !matches!(last.lift, LiftType::End) {
            self.passed_under_steps(engine, set, above)?;
            return self.passed_all(engine, &last.from);
        }
        let found = self.under_steps(engine, set, above)?;
        self.passed_lowering(engine, &found, &last.from)?;
        if !engine.space.is_paired(&last.from)? {
            return Ok(());
        }
        let mut read = Held::with_capacity(found.rows.len(), self.work)?;
        for row in found.rows.iter() {
            self.work.one()?;
            read.push((row.a, row.p))?;
        }
        drop(found);
        self.passed_below(engine, &last.from, &read)
    }

    fn slot_name(&self, engine: &Engine, lift: &Lift, slot: usize) -> Done<String> {
        let subject = engine.space.shape(&lift.from)?.subject;
        let end = engine.spec.subjects[subject]
            .levels
            .last()
            .map_or(-1, Level::kind);
        match engine.spec.kind(end).and_then(|kind| kind.roles.get(slot)) {
            Some(role) => Ok(role.clone()),
            None => error(format!("{} ends in no kind with slot {slot}", lift.from)),
        }
    }

    // §7 counts a source that lists no roots too.
    fn passed_all(&mut self, engine: &Engine, kind: &str) -> Done<()> {
        self.passed_slots(engine, kind)?;
        let walks = Self::walks_below(engine, kind)?;
        let reach = Self::reaches_below(engine, kind)?;
        if walks.is_empty() && !reach {
            return Ok(());
        }
        let shape = engine.space.shape_at(kind)?;
        let (anchor, _) = engine.space.cell_kinds(kind)?;
        let block = listed(engine.space.graph.block(anchor), self.work)?;
        if reach {
            let mut rooted = Counted::new(Vec::new(), self.work)?;
            for &a in block.iter() {
                if engine.space.total_by(shape, a, self.work)? > 0 {
                    rooted.push(a)?;
                }
            }
            self.passed_reach(engine, kind, &rooted)?;
        }
        for (walk, source) in walks {
            let mut sources = Counted::new(Vec::new(), self.work)?;
            for &a in block.iter() {
                let total = engine.space.total_by(shape, a, self.work)?;
                let read = match source {
                    Source::Above => total,
                    _ => total.min(1),
                };
                self.work.steps(read.max(1))?;
                for p in 0..read as u32 {
                    self.source_at(engine, kind, source, a, p, &mut sources)?;
                }
            }
            self.passed_sources(engine, &walk, sources)?;
        }
        Ok(())
    }

    fn reaches_below(engine: &Engine, kind: &str) -> Done<bool> {
        Ok(matches!(
            engine.space.levels(kind)?.last(),
            Some(Level::Reach { .. })
        ))
    }

    fn listing_walks(
        engine: &Engine,
        kind: i32,
        slot: usize,
    ) -> impl Iterator<Item = (&str, bool)> {
        engine.spec.walks.iter().flat_map(move |walk| {
            let roots = walk.from == kind && walk.roots == slot;
            let steps = walk.node == kind && walk.step == slot;
            // A walk from its own node kind files flagged sources as nodes.
            [
                roots.then_some((walk.name.as_str(), walk.from != walk.node)),
                steps.then_some((walk.name.as_str(), false)),
            ]
            .into_iter()
            .flatten()
        })
    }

    // §7: an unresolved node may hide roots or steps beyond the list it holds.
    fn hidden_lists(
        &mut self,
        engine: &Engine,
        kind: i32,
        slot: usize,
    ) -> Done<Vec<(Arc<Unresolved>, bool)>> {
        let walks: Vec<(String, bool)> = Self::listing_walks(engine, kind, slot)
            .map(|(walk, roots)| (walk.to_owned(), roots))
            .collect();
        let mut lists = Vec::with_capacity(walks.len());
        for (walk, roots) in walks {
            let (_, unresolved) = engine.unresolved_of(&walk, self.overlays, self.work)?;
            lists.push((unresolved, roots));
        }
        Ok(lists)
    }

    fn listed(unresolved: &Unresolved, roots: bool) -> &[i32] {
        if roots {
            &unresolved.sources
        } else {
            &unresolved.nodes
        }
    }

    fn hides(lists: &[(Arc<Unresolved>, bool)], node: i32) -> bool {
        lists.iter().any(|(unresolved, roots)| {
            Self::listed(unresolved, *roots)
                .binary_search(&node)
                .is_ok()
        })
    }

    fn hiding(&mut self, engine: &Engine, kind: i32, slot: usize) -> Done<Counted<Vec<i32>>> {
        let lists = self.hidden_lists(engine, kind, slot)?;
        let mut hidden = Counted::new(Vec::new(), self.work)?;
        for (unresolved, roots) in &lists {
            let listed = Self::listed(unresolved, *roots);
            self.work.steps(listed.len())?;
            hidden.extend(listed.len(), listed.iter().copied())?;
        }
        if lists.len() > 1 {
            return Self::sorted(hidden, self.work);
        }
        Ok(hidden)
    }

    fn sorted(mut nodes: Counted<Vec<i32>>, work: &mut Work) -> Done<Counted<Vec<i32>>> {
        charge_sort(nodes.len(), work)?;
        nodes.update(work, |nodes, _| {
            nodes.sort_unstable();
            nodes.dedup();
            Ok(())
        })?;
        Ok(nodes)
    }

    fn passed_followed(&mut self, engine: &Engine, slot: &str, input: &Nodes) -> Done<()> {
        let mut read = Vec::new();
        let spec = &engine.spec;
        for walk in &spec.walks {
            for (kind, listed) in [(walk.from, walk.roots), (walk.node, walk.step)] {
                if Self::role_of(engine, kind, slot) == Some(listed) && !read.contains(&kind) {
                    read.push(kind);
                }
            }
        }
        for kind in read {
            let at = Self::slot_of(engine, kind, slot)?;
            if !input.complemented {
                let lists = self.hidden_lists(engine, kind, at)?;
                self.work.steps(input.nodes.len())?;
                self.caveat.extend(
                    input
                        .nodes
                        .iter()
                        .copied()
                        .filter(|&node| Self::hides(&lists, node)),
                )?;
                continue;
            }
            let hidden = self.hiding(engine, kind, at)?;
            self.work.steps(hidden.len())?;
            let mut outside = Counted::new(Vec::new(), self.work)?;
            outside.extend(
                hidden.len(),
                hidden
                    .iter()
                    .copied()
                    .filter(|node| input.nodes.binary_search(node).is_err()),
            )?;
            let held = self.holding(engine, input, &outside)?;
            let _held = self.work.take(table_bytes::<i32>(held.capacity()))?;
            self.caveat
                .extend(outside.iter().copied().filter(|node| held.contains(node)))?;
        }
        Ok(())
    }

    fn passed_slots(&mut self, engine: &Engine, kind: &str) -> Done<()> {
        let levels = engine.space.levels(kind)?;
        for (level, pair) in levels.windows(2).enumerate() {
            let [above, Level::Slot { slot, .. }] = pair else {
                continue;
            };
            for &node in self.hiding(engine, above.kind(), *slot)?.iter() {
                if engine.space.has_path(kind, level, node, self.work)? {
                    self.caveat.insert(node)?;
                }
            }
        }
        Ok(())
    }

    // §7: lowering through a slot reads that slot of each subject it lowers.
    fn passed_lowering(&mut self, engine: &Engine, set: &SubjectSet, kind: &str) -> Done<()> {
        let Some(path) = engine.space.lift_path(kind, &set.kind) else {
            return Ok(());
        };
        let mut reads = Vec::with_capacity(path.len());
        for step in &path {
            let levels = engine.space.levels(&step.from)?;
            reads.push(match levels {
                [.., above, Level::Slot { slot, .. }]
                    if Self::listing_walks(engine, above.kind(), *slot)
                        .next()
                        .is_some() =>
                {
                    Some((above.kind(), *slot))
                }
                _ => None,
            });
        }
        let Some(lowest) = reads.iter().position(Option::is_some) else {
            return Ok(());
        };
        let mut above = set.clone();
        for (at, step) in path.iter().enumerate().rev() {
            if let Some((kind, slot)) = reads[at] {
                for &node in self.hiding(engine, kind, slot)?.iter() {
                    if above.holds_at(&engine.space, node, self.work)? {
                        self.caveat.insert(node)?;
                    }
                }
            }
            if at == lowest {
                break;
            }
            let lowered = lower_one(
                &engine.space,
                &above.plain(),
                &step.from,
                self.work,
                &mut |_, _, _| Ok(()),
            )?;
            above = SubjectSet {
                complemented: set.complemented,
                ..lowered
            };
        }
        Ok(())
    }

    fn passed_reach(&mut self, engine: &Engine, kind: &str, anchors: &[i32]) -> Done<()> {
        let Some(Level::Reach {
            roots,
            step,
            collect,
            reached,
            ..
        }) = engine.space.levels(kind)?.last()
        else {
            return Ok(());
        };
        let mut slots = vec![*step, *reached];
        trie_slots(roots, &mut slots);
        trie_slots(collect, &mut slots);
        let mut pairs = Vec::new();
        for walk in &engine.spec.walks {
            for pair in [(walk.from, walk.roots), (walk.node, walk.step)] {
                if slots.contains(&pair.1) && !pairs.contains(&pair) {
                    pairs.push(pair);
                }
            }
        }
        let mut hidden = Vec::new();
        for (kind, slot) in pairs {
            let lists = self.hidden_lists(engine, kind, slot)?;
            if lists
                .iter()
                .any(|(unresolved, roots)| !Self::listed(unresolved, *roots).is_empty())
            {
                hidden.push((kind, slot, lists));
            }
        }
        if hidden.is_empty() {
            return Ok(());
        }
        let graph = &engine.space.graph;
        let caveat = &mut self.caveat;
        engine.space.index.reach_reads(
            graph,
            roots,
            *step,
            collect,
            *reached,
            anchors,
            self.work,
            &mut |node, slot| {
                let kind = graph.kind_of(node);
                if hidden.iter().any(|(listed, at, lists)| {
                    *listed == kind && *at == slot && Self::hides(lists, node)
                }) {
                    caveat.insert(node)?;
                }
                Ok(())
            },
        )
    }

    fn passed_everything(&mut self, engine: &Engine, walk: &str) -> Done<()> {
        let unresolved = self.passed_steps(engine, walk)?;
        self.work.steps(unresolved.sources.len())?;
        self.caveat.extend(unresolved.sources.iter().copied())?;
        Ok(())
    }

    fn passed_steps(&mut self, engine: &Engine, walk: &str) -> Done<Arc<Unresolved>> {
        let (_, unresolved) = engine.unresolved_of(walk, self.overlays, self.work)?;
        self.work.steps(unresolved.nodes.len())?;
        self.caveat.extend(unresolved.nodes.iter().copied())?;
        Ok(unresolved)
    }

    fn passed_from(&mut self, engine: &Engine, walk: &str, sources: &[i32]) -> Done<()> {
        let (model, unresolved) = engine.unresolved_of(walk, self.overlays, self.work)?;
        let identities = model.identities(self.work)?;
        let found = engine.unresolved_hits(walk, self.overlays, self.work)?;
        for &source in sources {
            let hits = found.get(identities.identity(source));
            self.work.steps(1 + hits.len())?;
            self.caveat.extend(hits.iter().copied())?;
            if unresolved.sources.binary_search(&source).is_ok() {
                self.caveat.insert(source)?;
            }
        }
        Ok(())
    }
}

impl Engine {
    fn list_universe(&self, universe: &Universe, work: &mut Work) -> Done<Vec<i32>> {
        match &universe.source {
            UniverseSource::Ends { kind } => Ok(self.ends_of(kind, work)?.to_vec()),
            UniverseSource::Followed { op, slot, above } => {
                let listed = match above {
                    Some(above) => self.universe_nodes(above, work)?.nodes.clone(),
                    None => Vec::new(),
                };
                self.follow_step(work, *op, slot, &listed)
            }
        }
    }

    fn follow_step(
        &self,
        work: &mut Work,
        op: Follow,
        slot: &str,
        nodes: &[i32],
    ) -> Done<Vec<i32>> {
        let mut found = FxSet::default();
        let graph = &self.space.graph;
        match op {
            Follow::Follow => {
                for &node in nodes {
                    work.steps(1)?;
                    let Some(at) = Scope::role_of(self, graph.kind_of(node), slot) else {
                        continue;
                    };
                    let targets = graph.targets(node, at)?;
                    work.steps(targets.len())?;
                    found.extend(targets.iter().copied());
                }
            }
            Follow::Listers(kind) => {
                let wanted: FxSet<i32> = nodes.iter().copied().collect();
                let at = Scope::slot_of(self, kind, slot)?;
                for &lister in graph.block(kind) {
                    let targets = graph.targets(lister, at)?;
                    work.steps(targets.len() + 1)?;
                    if targets.iter().any(|target| wanted.contains(target)) {
                        found.insert(lister);
                    }
                }
            }
        }
        Ok(sorted_unique(found))
    }
}

// Per package with dependencies, those naming it, ascending.
type Named<'a> = Vec<(i32, &'a [i32])>;

// The packages some dependency names, and those dependencies, ascending.
fn dependencies_of(
    packages: &[i32],
    listers: &Listers,
    work: &mut Work,
) -> Done<(Vec<i32>, Vec<i32>)> {
    work.steps(packages.len())?;
    let named: Vec<i32> = packages
        .iter()
        .copied()
        .filter(|package| listers.contains_key(package))
        .collect();
    let mut targets: Vec<i32> = named_in(&named, listers)
        .iter()
        .flat_map(|(_, listers)| listers.iter().copied())
        .collect();
    charge_sort(targets.len(), work)?;
    targets.sort_unstable();
    targets.dedup();
    Ok((named, targets))
}

fn named_in<'a>(packages: &[i32], listers: &'a Listers) -> Named<'a> {
    packages
        .iter()
        .filter_map(|package| Some((*package, listers.get(package)?.as_slice())))
        .collect()
}

fn operation_of(operation: SetOperation) -> Operation {
    match operation {
        SetOperation::Union => Operation::Union,
        SetOperation::Intersect => Operation::Intersect,
        SetOperation::Except => Operation::Except,
    }
}

fn ends_key(kind: &str) -> String {
    format!("ends {kind}")
}

fn trie_slots(tries: &[PathTrie], slots: &mut Vec<usize>) {
    for trie in tries {
        slots.push(trie.slot);
        trie_slots(&trie.below, slots);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use std::time::Instant;

    use super::{
        Caveat, Engine, HostMarks, Params, RunOptions, RunRevision, Scope, SetBuilder, SubjectSet,
    };
    use crate::graph::records::Records;
    use crate::memory::Memory;
    use crate::overlay::types::ValueType;
    use crate::query::cursor::Cursor;
    use crate::query::model::Model;
    use crate::query::node::{LIMITS, Node, compile};
    use crate::query::overlays::{Overlays, Predicate, ValuesBuilder};
    use crate::query::predicate::{Order, Resolved};
    use crate::spec::Spec;
    use crate::testing::{ROUTE_DOCUMENT, ROUTES};
    use crate::work::{Fail, Meter, Rule, Work, unmetered};

    #[test]
    fn reads_without_the_last_lowering_what_under_reads() {
        let workspaces: &[u8] = include_bytes!("../../../../corpus/documents/workspaces-2.json");
        let atlas: &[u8] = include_bytes!("../../../../corpus/documents/atlas.json");
        for (spec, document) in [
            (
                include_str!("../../../../corpus/specs/micro-sbom.json"),
                workspaces,
            ),
            (
                include_str!("../../../../corpus/specs/micro-sbom-reading-direct.json"),
                workspaces,
            ),
            (
                include_str!("../../../../corpus/specs/atlas-with-hops.json"),
                atlas,
            ),
        ] {
            let spec = Arc::new(Spec::compile(spec).expect("spec"));
            let records = Arc::new(Records::parse(&spec, document).expect("records"));
            let engine = Engine::new(spec.clone(), records, HostMarks::default()).expect("engine");
            under_reads_alike(engine, &spec);
        }
    }

    fn under_reads_alike(engine: Arc<Engine>, spec: &Spec) {
        let params = Params::default();
        let mut work = unmetered();
        for from in &spec.subjects {
            for to in &spec.subjects {
                if from.name == to.name || engine.space.lift_path(&from.name, &to.name).is_none() {
                    continue;
                }
                let every = SubjectSet::universe(&engine.space, &to.name, &mut work).expect("set");
                let every = engine.space.explicit(&every, &mut work).expect("set");
                let mut half = SetBuilder::new(&engine.space, &to.name, &mut work).expect("set");
                for row in every.rows.iter().step_by(2) {
                    half.row(row.a, row.p, row.ends.clone()).expect("row");
                }
                let half = half.done(&engine.space, &mut work).expect("set");
                let (mut under, mut passed) = (Caveat::new(&work), Caveat::new(&work));
                let mut values = work.ticket();
                Scope {
                    overlays: &Overlays::default(),
                    params: &params,
                    work: &mut work,
                    caveat: &mut under,
                    values: &mut values,
                }
                .under(&engine, &half, &from.name)
                .expect("under");
                Scope {
                    overlays: &Overlays::default(),
                    params: &params,
                    work: &mut work,
                    caveat: &mut passed,
                    values: &mut values,
                }
                .passed_under(&engine, &half, &from.name)
                .expect("passed");
                let sorted = |caveat: Caveat| {
                    let mut caveat: Vec<i32> = caveat.nodes.into_iter().collect();
                    caveat.sort_unstable();
                    caveat
                };
                assert_eq!(
                    sorted(passed),
                    sorted(under),
                    "{} under {}",
                    from.name,
                    to.name
                );
            }
        }
    }

    fn engine() -> Arc<Engine> {
        engine_of(ROUTE_DOCUMENT)
    }

    fn engine_of(document: &[u8]) -> Arc<Engine> {
        let spec = Arc::new(Spec::compile(ROUTES).expect("spec"));
        let records = Arc::new(Records::parse(&spec, document).expect("records"));
        Engine::new(spec, records, HostMarks::default()).expect("engine")
    }

    fn run_of(engine: &Engine, budget: f64, memory_limit: f64) -> Work {
        engine.work(
            "test",
            &Meter {
                budget,
                time_limit_ms: f64::INFINITY,
                memory_limit,
                asked: Instant::now(),
            },
        )
    }

    // A model and one of its shadows, as a run builds them.
    fn shadowed(engine: &Engine, work: &mut Work) -> Result<(), Fail> {
        let model = engine.model("route", work)?;
        let contexts = model.contexts(work)?;
        let context = model.context_of(&contexts, 7).expect("a rewrite");
        model.shadow(context, work).map(|_| ())
    }

    #[test]
    fn charges_a_found_entry_what_building_it_cost() {
        let engine = engine();
        let mut cold = run_of(&engine, f64::INFINITY, f64::INFINITY);
        shadowed(&engine, &mut cold).expect("cold");
        let built = (cold.spent, cold.held());
        drop(cold);
        let mut warm = run_of(&engine, f64::INFINITY, f64::INFINITY);
        shadowed(&engine, &mut warm).expect("warm");
        assert_eq!((warm.spent, warm.held()), built);
        assert_eq!(warm.built, 0.0);
        shadowed(&engine, &mut warm).expect("again");
        assert_eq!(warm.spent, built.0);
    }

    #[test]
    fn fails_a_found_entry_where_building_it_fails() {
        let engine = engine();
        let mut cold = run_of(&engine, f64::INFINITY, f64::INFINITY);
        shadowed(&engine, &mut cold).expect("cold");
        let (steps, held) = (cold.spent, cold.held());
        drop(cold);
        for (budget, memory_limit) in [(steps - 1.0, f64::INFINITY), (f64::INFINITY, held - 1.0)] {
            let failed = |engine: &Engine| {
                let mut work = run_of(engine, budget, memory_limit);
                let fail = shadowed(engine, &mut work).expect_err("past a limit");
                let Fail::Budget { budget, .. } = fail else {
                    panic!("a budget's failure");
                };
                (budget, work.spent, work.held())
            };
            let fresh = engine.fresh().expect("fresh");
            assert_eq!(failed(&engine), failed(&fresh));
        }
    }

    #[test]
    fn is_shared_across_threads() {
        fn shared<T: Send + Sync>() {}
        shared::<Engine>();
    }

    #[test]
    fn drops_the_least_recently_used_past_the_cache_limit() {
        let (engine, _) = three_routes();
        let read = |engine: &Engine, sources: &[i32]| {
            let before = engine.ledger.bytes();
            let mut work = run_of(engine, f64::INFINITY, f64::INFINITY);
            let model = engine.model("route", &mut work).expect("model");
            engine
                .reading(&model, (sources, None), &mut work)
                .expect("reading");
            engine.ledger.bytes() - before
        };
        let sizes: Vec<usize> = [&[3][..], &[4], &[5]]
            .into_iter()
            .map(|sources| read(&engine, sources))
            .collect();
        read(&engine, &[3]);
        let total = engine.ledger.bytes();
        engine.ledger.set_limit((total - sizes[1]) as f64);
        engine.settle();
        let model = engine.models.peek("route").expect("model");
        let kept = |sources: &[i32]| {
            engine.readings.contains_key(&super::ReadingKey {
                walk: model.walk,
                sources: sources.to_vec(),
                narrowed: None,
                through: None,
            })
        };
        assert_eq!((kept(&[3]), kept(&[4]), kept(&[5])), (true, false, true));
    }

    #[test]
    fn drops_an_entry_before_the_entries_it_was_built_from() {
        let (engine, _) = three_routes();
        let mut work = run_of(&engine, f64::INFINITY, f64::INFINITY);
        let model = engine.model("route", &mut work).expect("model");
        engine
            .reading(&model, (&[3], None), &mut work)
            .expect("reading");
        work.unpin();
        drop((work, model));
        engine.ledger.set_limit((engine.ledger.bytes() - 1) as f64);
        engine.settle();
        assert!(engine.readings.is_empty());
        assert!(engine.models.contains_key("route"));
        assert_eq!(engine.ledger.entries(), 2);
    }

    #[test]
    fn holds_an_entry_past_the_limit_only_while_a_run_or_value_holds_it() {
        let (engine, model) = three_routes();
        engine.ledger.set_limit(0.0);
        let mut work = run_of(&engine, f64::INFINITY, f64::INFINITY);
        let reading = engine
            .reading(&model, (&[3], None), &mut work)
            .expect("reading");
        engine.settle();
        assert_eq!(engine.readings.len(), 1);
        let again = engine
            .reading(&model, (&[3], None), &mut work)
            .expect("again");
        assert!(Arc::ptr_eq(&reading, &again));
        work.unpin();
        engine.settle();
        assert_eq!(engine.readings.len(), 1);
        drop((reading, again, model));
        engine.settle();
        assert!(engine.readings.is_empty());
        assert_eq!(engine.ledger.bytes(), 0);
    }

    fn tagged(revision: f64) -> Overlays {
        Overlays {
            present: true,
            revision,
            declared: [(
                "tag".to_string(),
                ("route".to_string(), Arc::new(ValueType::Json)),
            )]
            .into_iter()
            .collect(),
            values: [(
                "tag".to_string(),
                Arc::new({
                    let mut values = ValuesBuilder::default();
                    values.push_text(&[7], "1");
                    values.push_text(&[8], "2");
                    values.done()
                }),
            )]
            .into_iter()
            .collect(),
        }
    }

    #[test]
    fn keeps_the_latest_and_each_running_runs_revision_at_settle() {
        let (overlays, revised) = (tagged(1.0), tagged(2.0));
        let engine = engine();
        for predicate in [
            Predicate::Exists,
            Predicate::Eq(json!(1)),
            Predicate::Match(Resolved::Cmp(Order::Above, 1.0)),
        ] {
            let mut work = run_of(&engine, f64::INFINITY, f64::INFINITY);
            engine
                .overlay_index
                .matching(&engine.space, &overlays, "tag", &predicate, &mut work)
                .expect("set");
        }
        let mut work = run_of(&engine, f64::INFINITY, f64::INFINITY);
        engine
            .overlay_index
            .matching(
                &engine.space,
                &revised,
                "tag",
                &Predicate::Exists,
                &mut work,
            )
            .expect("set");
        drop(work);
        let first = RunRevision::enter(&engine.revisions, &overlays);
        engine.settle();
        assert_eq!(engine.overlay_index.indexed("tag", &overlays), Some(3));
        assert_eq!(engine.overlay_index.indexed("tag", &revised), None);
        let held = engine.ledger.bytes();
        let second = RunRevision::enter(&engine.revisions, &revised);
        engine.settle();
        assert_eq!(engine.overlay_index.indexed("tag", &overlays), Some(3));
        drop(first);
        engine.settle();
        assert_eq!(engine.overlay_index.indexed("tag", &overlays), None);
        assert!(engine.ledger.bytes() < held);
        drop(second);
        engine.ledger.set_limit(0.0);
        engine.settle();
        assert_eq!(engine.ledger.bytes(), 0);
    }

    #[test]
    fn keeps_a_revisions_entries_while_a_stream_on_it_is_open() {
        let (first, second) = (tagged(1.0), tagged(2.0));
        let engine = engine();
        let node = Node::parse(
            r#"{"op":"where","input":{"op":"subjects","kind":"route"},"overlay":"tag","test":"exists","negate":false}"#,
        )
        .expect("query");
        let declared = |name: &str| first.declared.get(name).cloned();
        let plan = compile(&engine.spec, &node, &declared, LIMITS).expect("plan");
        let start = |overlays: &Overlays| {
            let options = RunOptions {
                params: Params::default(),
                limits: LIMITS,
                meter: Meter {
                    budget: f64::INFINITY,
                    time_limit_ms: f64::INFINITY,
                    memory_limit: f64::INFINITY,
                    asked: Instant::now(),
                },
            };
            engine
                .start(&node, &plan, &options, overlays.clone())
                .expect("cursor")
        };
        let built = |cursor: &mut Cursor| loop {
            let chunk = cursor.next(&engine, usize::MAX, usize::MAX).expect("chunk");
            if chunk.end {
                let end: serde_json::Value = serde_json::from_str(&chunk.json).expect("JSON");
                break end["stats"]["built"].as_f64().expect("built");
            }
        };
        let indexed = |overlays: &Overlays| engine.overlay_index.indexed("tag", overlays);
        let mut reading_first = start(&first);
        let mut reading_second = start(&second);
        let mut late_on_first = start(&first);
        assert_eq!((indexed(&first), indexed(&second)), (Some(1), Some(1)));
        assert!(built(&mut reading_second) > 0.0);
        assert_eq!(indexed(&first), Some(1));
        built(&mut reading_first);
        assert_eq!(indexed(&first), Some(1));
        assert_eq!(built(&mut late_on_first), 0.0);
        assert_eq!((indexed(&first), indexed(&second)), (None, Some(1)));
        assert_eq!(built(&mut start(&second)), 0.0);
        assert!(built(&mut start(&first)) > 0.0);
        assert_eq!((indexed(&first), indexed(&second)), (None, Some(1)));
        let left_open = start(&first);
        assert_eq!(indexed(&first), Some(1));
        drop(left_open);
        engine.settle();
        assert_eq!((indexed(&first), indexed(&second)), (None, Some(1)));
    }

    // Runs started at once on a fresh engine keep each entry once: what they
    // built together is what one cold run builds, whichever built what.
    #[test]
    fn runs_at_once_build_each_entry_once() {
        let overlays = tagged(1.0);
        let node = Node::parse(
            r#"{"op":"where","input":{"op":"subjects","kind":"route"},"overlay":"tag","test":"exists","negate":false}"#,
        )
        .expect("query");
        let declared = |name: &str| overlays.declared.get(name).cloned();
        let spec = Spec::compile(ROUTES).expect("spec");
        let plan = compile(&spec, &node, &declared, LIMITS).expect("plan");
        let options = RunOptions {
            params: Params::default(),
            limits: LIMITS,
            meter: Meter {
                budget: f64::INFINITY,
                time_limit_ms: f64::INFINITY,
                memory_limit: f64::INFINITY,
                asked: Instant::now(),
            },
        };
        let answered = |engine: &Engine| {
            let mut cursor = engine
                .start(&node, &plan, &options, overlays.clone())
                .expect("cursor");
            let mut items = Vec::new();
            loop {
                let chunk = cursor.next(engine, usize::MAX, usize::MAX).expect("chunk");
                if chunk.end {
                    let end: serde_json::Value = serde_json::from_str(&chunk.json).expect("JSON");
                    assert_eq!(end["status"], "ok");
                    break (items, end["stats"]["built"].as_f64().expect("built"));
                }
                items.push(chunk.json);
            }
        };
        let (alone, built) = answered(&engine());
        for _ in 0..20 {
            let engine = engine();
            let start = std::sync::Barrier::new(4);
            let answers: Vec<_> = std::thread::scope(|scope| {
                let running: Vec<_> = (0..4)
                    .map(|_| {
                        scope.spawn(|| {
                            start.wait();
                            answered(&engine)
                        })
                    })
                    .collect();
                running
                    .into_iter()
                    .map(|running| running.join().expect("a run"))
                    .collect()
            });
            assert!(answers.iter().all(|(value, _)| *value == alone));
            assert_eq!(answers.iter().map(|(_, built)| built).sum::<f64>(), built);
            let waits = engine.ledger.waits();
            assert_eq!((waits.waited, waits.refused), (waits.deduplicated, 0));
        }
    }

    #[test]
    fn settles_from_many_threads_while_runs_go_on() {
        let engine = engine();
        engine.ledger.set_limit(0.0);
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for at in 0..4 {
                let (engine, start) = (&engine, &start);
                scope.spawn(move || {
                    start.wait();
                    for round in 0..200 {
                        let mut work = run_of(engine, f64::INFINITY, f64::INFINITY);
                        let model = engine.model("route", &mut work).expect("model");
                        let sources: &[i32] = if (round + at) % 2 == 0 { &[3, 4] } else { &[5] };
                        engine
                            .reading(&model, (sources, None), &mut work)
                            .expect("reading");
                        drop((work, model));
                        engine.settle();
                    }
                });
            }
        });
        assert_eq!((engine.ledger.entries(), engine.ledger.bytes()), (0, 0));
        assert!(engine.models.is_empty() && engine.readings.is_empty());
    }

    fn drawing_on(memory: &Arc<Memory>) -> Arc<Engine> {
        let spec = Arc::new(Spec::compile(ROUTES).expect("spec"));
        let records = Arc::new(Records::parse(&spec, ROUTE_DOCUMENT).expect("records"));
        Engine::drawing(spec, records, HostMarks::default(), memory.clone()).expect("engine")
    }

    fn limited(memory_limit: f64, time_limit_ms: f64) -> RunOptions {
        RunOptions {
            params: Params::default(),
            limits: LIMITS,
            meter: Meter {
                budget: f64::INFINITY,
                time_limit_ms,
                memory_limit,
                asked: Instant::now(),
            },
        }
    }

    // The items and `end` of a run of a query whose answer and cache entries hold bytes.
    fn tag_run(engine: &Engine, options: &RunOptions) -> (Vec<String>, serde_json::Value) {
        let overlays = tagged(1.0);
        let node = Node::parse(
            r#"{"op":"where","input":{"op":"subjects","kind":"route"},"overlay":"tag","test":"exists","negate":false}"#,
        )
        .expect("query");
        let declared = |name: &str| overlays.declared.get(name).cloned();
        let plan = compile(&engine.spec, &node, &declared, LIMITS).expect("plan");
        let mut cursor = engine
            .start(&node, &plan, options, overlays.clone())
            .expect("cursor");
        let mut items = Vec::new();
        loop {
            let chunk = cursor.next(engine, usize::MAX, usize::MAX).expect("chunk");
            if chunk.end {
                let end = serde_json::from_str(&chunk.json).expect("JSON");
                return (items, end);
            }
            items.push(chunk.json);
        }
    }

    #[test]
    fn draws_runs_and_kept_entries_from_one_memory_and_gives_them_back() {
        let memory = Memory::new(f64::INFINITY);
        let engine = drawing_on(&memory);
        let held = memory.drawing().used;
        assert_eq!(
            held,
            crate::util::bytes::shared_bytes(&engine.records) + engine.index_bytes()
        );
        let (_, end) = tag_run(&engine, &limited(f64::INFINITY, f64::INFINITY));
        assert_eq!(end["status"], "ok");
        let kept = memory.drawing().used - held;
        assert!(kept > 0 && kept <= engine.ledger.bytes());
        engine.ledger.set_limit(0.0);
        engine.settle();
        assert_eq!(memory.drawing().used, held);
        tag_run(&engine, &limited(f64::INFINITY, f64::INFINITY));
        drop(engine);
        assert_eq!(memory.drawing().used, 0);
    }

    #[test]
    fn draws_records_a_store_and_its_engine_share_once() {
        use crate::util::bytes::shared_bytes;
        let memory = Memory::new(f64::INFINITY);
        let spec = Arc::new(Spec::compile(ROUTES).expect("spec"));
        let mut store = crate::store::Store::drawing(spec.clone(), &memory);
        let numbering = store
            .load(br#"{"spec": "routes", "version": 1, "s": [{"n": [1]}, {}], "r": [{"s": [0]}]}"#)
            .expect("load");
        store.settle();
        assert_eq!(memory.drawing().used, store.held_bytes());
        let prefix = store.prefix(store.size()).expect("prefix");
        let records = prefix.numbered_records(&numbering).expect("records");
        drop(prefix);
        assert!(std::ptr::eq(&*records, store.records()));
        let engine = Engine::drawing(spec.clone(), records, HostMarks::default(), memory.clone())
            .expect("engine");
        let index = engine.index_bytes();
        assert_eq!(memory.drawing().used, store.held_bytes() + index);
        store = crate::store::Store::drawing(spec, &memory);
        store.settle();
        let kept = shared_bytes(&engine.records) + shared_bytes(&numbering) + index;
        assert_eq!(memory.drawing().used, kept + store.held_bytes());
        drop((engine, numbering, store));
        assert_eq!(memory.drawing().used, 0);
    }

    #[test]
    fn refuses_a_store_write_the_engine_has_no_room_for_writing_nothing() {
        let memory = Memory::new(f64::INFINITY);
        let spec = Arc::new(Spec::compile(ROUTES).expect("spec"));
        let mut store = crate::store::Store::drawing(spec.clone(), &memory);
        let numbering = store
            .load(br#"{"spec": "routes", "version": 1, "s": [{"n": [1]}, {}], "r": [{"s": [0]}]}"#)
            .expect("load");
        store.settle();
        let prefix = store.prefix(store.size()).expect("prefix");
        let records = prefix.numbered_records(&numbering).expect("records");
        drop(prefix);
        let engine =
            Engine::drawing(spec, records, HostMarks::default(), memory.clone()).expect("engine");
        let (size, used) = (store.size(), memory.drawing().used);
        let more = br#"{"spec": "routes", "version": 1, "s": [{"n": [1]}, {"n": [2]}, {}], "r": [{"s": [0]}]}"#;
        let write = |store: &mut crate::store::Store| {
            let undo = store.undo_point();
            store.add_document(more, false).expect("added");
            store.draw_since(undo, "A build step", &mut memory.none())
        };
        memory.set_limit(used as f64);
        assert!(write(&mut store).is_err());
        assert_eq!((store.size(), memory.drawing().used), (size, used));
        assert!(std::ptr::eq(store.records(), &*engine.records));
        memory.set_limit(f64::INFINITY);
        write(&mut store).expect("room");
        assert!(store.size() > size);
        drop((engine, numbering));
        assert_eq!(memory.drawing().used, store.held_bytes());
    }

    #[test]
    fn fails_a_run_the_engine_has_no_room_for_while_a_build_step_draws_it() {
        let memory = Memory::new(1e9);
        let engine = drawing_on(&memory);
        let options = limited(f64::INFINITY, f64::INFINITY);
        let alone = tag_run(&drawing_on(&Memory::new(f64::INFINITY)), &options).0;
        let build = memory
            .draw("A build step", 1e9 as usize - memory.drawing().used - 64)
            .expect("room");
        let (_, end) = tag_run(&engine, &options);
        assert_eq!(end["error"]["kind"], "memory");
        assert_eq!(
            end["error"]["message"],
            "query takes the engine past its memory limit of 1000000000 bytes"
        );
        drop(build);
        let (items, end) = tag_run(&engine, &options);
        assert_eq!((items, &end["status"]), (alone, &json!("ok")));
        assert!(memory.drawing().refused > 0);
    }

    #[test]
    fn frees_cache_entries_no_run_uses_before_refusing_to_draw() {
        let memory = Memory::new(f64::INFINITY);
        let (first, second) = (drawing_on(&memory), drawing_on(&memory));
        let held = memory.drawing().used;
        for engine in [&first, &second] {
            tag_run(engine, &limited(f64::INFINITY, f64::INFINITY));
        }
        let kept = memory.drawing().used - held;
        memory.set_limit((held + kept) as f64);
        let drawn = memory.draw("A build step", kept).expect("room once freed");
        assert_eq!((first.ledger.bytes(), second.ledger.bytes()), (0, 0));
        assert!(memory.draw("A build step", 1).is_err());
        drop(drawn);
        assert_eq!(memory.drawing().used, held);
    }

    #[test]
    fn fails_a_run_over_its_own_limit_while_others_go_on() {
        let memory = Memory::new(f64::INFINITY);
        let engine = drawing_on(&memory);
        let free = limited(f64::INFINITY, f64::INFINITY);
        let alone = tag_run(&drawing_on(&Memory::new(f64::INFINITY)), &free).0;
        let start = std::sync::Barrier::new(4);
        let ends: Vec<_> = std::thread::scope(|scope| {
            let running: Vec<_> = [1.0, f64::INFINITY, f64::INFINITY, f64::INFINITY]
                .into_iter()
                .map(|memory_limit| {
                    let (engine, start) = (&engine, &start);
                    scope.spawn(move || {
                        start.wait();
                        tag_run(engine, &limited(memory_limit, f64::INFINITY))
                    })
                })
                .collect();
            running
                .into_iter()
                .map(|running| running.join().expect("a run"))
                .collect()
        });
        assert_eq!(
            ends[0].1["error"]["message"],
            "query holds more than 1 bytes"
        );
        for (items, end) in &ends[1..] {
            assert_eq!((items, &end["status"]), (&alone, &json!("ok")));
        }
    }

    // Under a limit that leaves room for few runs at once, each run answers
    // as it does alone or fails `memory`, and nothing stays drawn after.
    #[test]
    fn shares_one_memory_limit_across_runs_at_once() {
        let unlimited = Memory::new(f64::INFINITY);
        let free = limited(f64::INFINITY, f64::INFINITY);
        let probe = drawing_on(&unlimited);
        let alone = tag_run(&probe, &free).0;
        let kept = unlimited.drawing().used;
        for room in [0, kept, 2 * kept, 8 * kept] {
            let memory = Memory::new((kept + room) as f64);
            let engine = drawing_on(&memory);
            let held = memory.drawing().used;
            let start = std::sync::Barrier::new(6);
            let answered = std::sync::atomic::AtomicUsize::new(0);
            std::thread::scope(|scope| {
                for _ in 0..6 {
                    let (engine, start, alone, free) = (&engine, &start, &alone, &free);
                    let answered = &answered;
                    scope.spawn(move || {
                        start.wait();
                        for _ in 0..20 {
                            let (items, end) = tag_run(engine, free);
                            match end["status"].as_str() {
                                Some("ok") => {
                                    assert_eq!(&items, alone);
                                    answered.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                }
                                _ => assert_eq!(end["error"]["kind"], "memory"),
                            }
                        }
                    });
                }
            });
            if room >= kept {
                assert!(answered.into_inner() > 0, "room {room}");
            }
            engine.ledger.set_limit(0.0);
            engine.settle();
            assert_eq!(memory.drawing().used, held, "room {room}");
        }
    }

    fn three_routes() -> (Arc<Engine>, Arc<Model>) {
        let engine = engine_of(
            br#"{
                "spec": "routes", "version": 1,
                "s": [{ "n": [1] }, { "n": [2] }, {}],
                "r": [{ "s": [0] }, { "s": [1] }, { "s": [2] }]
            }"#,
        );
        let mut work = run_of(&engine, f64::INFINITY, f64::INFINITY);
        let model = engine.model("route", &mut work).expect("model");
        (engine, model)
    }

    fn rule(found: Result<HostMarks, Fail>) -> Option<Rule> {
        match found {
            Err(Fail::Query { rule, .. }) => Some(rule),
            _ => None,
        }
    }

    #[test]
    fn refuses_a_mark_outside_the_registry() {
        let names = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
        let registry = |name: &str| name == "closed";
        assert!(HostMarks::new(names(&["closed"]), Some(&registry)).is_ok());
        assert!(HostMarks::new(names(&[]), None).is_ok());
        let misspelt = HostMarks::new(names(&["closed", "closd"]), Some(&registry));
        assert_eq!(rule(misspelt), Some(Rule::Overlay));
        assert_eq!(
            rule(HostMarks::new(names(&["closed"]), None)),
            Some(Rule::Overlay)
        );
    }
}
