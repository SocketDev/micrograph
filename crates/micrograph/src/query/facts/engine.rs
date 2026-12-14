use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rustc_hash::FxHashSet;

use crate::cache::{Cache, Ledger, Settler, Victims, locked};
use crate::facts::{Document, PredicateId};
use crate::memory::{Drawn, Free, Memory};
use crate::query::cursor::Chunk as AnswerChunk;
use crate::query::engine::{Params, RUN_CHUNK_BYTES, check_params};
use crate::query::facts::answer;
use crate::query::facts::ast::Query;
use crate::query::facts::eval::Run;
use crate::query::facts::index::{self, Index};
use crate::query::facts::join::narrowed;
use crate::query::facts::plan::{Catalog, Compiled, Plan, VSort, compile};
use crate::query::facts::space::Space;
use crate::query::facts::spec::FactSpec;
use crate::query::facts::stored::Facts;
use crate::query::facts::stream::{FactAnswer, FactCursor};
use crate::query::facts::walk::{self, FROM, FactWalk, WalkLists, WalkSorts};
use crate::query::members::{IdentityHits, Reads, Unresolved};
use crate::query::model::{Model, Reverses};
use crate::query::node::Limits;
use crate::query::relation::{Bounds, Reading, Within};
use crate::util::bytes::{HeapBytes, arc_bytes, shared_bytes};
use crate::util::hybrid::{Chunk, Chunks, HybridSet};
use crate::work::{Done, Meter, Rule, Ticket, Work, default_cache_limit, error, query_error};

static ENGINES: AtomicU64 = AtomicU64::new(0);

/// Queries over a document of facts.
pub struct FactEngine {
    pub document: Arc<Document>,
    pub catalog: Catalog,
    pub space: Space,
    indexes: Cache<(usize, Vec<u32>), Arc<Index>>,
    walks: Cache<usize, Arc<WalkLists>>,
    models: Cache<usize, Arc<Model>>,
    reverses: Vec<Arc<Reverses>>,
    readings: Cache<(usize, i32), Arc<SourceReading>>,
    walk_readings: Cache<ReadingKey, Arc<Reading>>,
    // Per walk: a model with owners shares its base model's identities and flags.
    unresolved: Cache<usize, Arc<Unresolved>>,
    hits: Cache<usize, Arc<IdentityHits>>,
    starts: Cache<usize, Arc<Vec<u32>>>,
    chunks: Mutex<Chunks>,
    marks: Vec<u32>,
    ledger: Arc<Ledger>,
    settler: Settler,
    id: u64,
    _space: Drawn,
}

impl FactEngine {
    /// `marks`, a query of one column of dependencies, names nodes the host could not
    /// resolve: each counts as unresolved for the caveat.
    pub fn new(
        document: Arc<Document>,
        spec: Arc<FactSpec>,
        marks: Option<&Query>,
    ) -> Done<Arc<FactEngine>> {
        FactEngine::drawing(document, spec, marks, Memory::engine().clone())
    }

    /// An engine drawing on `memory`, which frees its cache entries no run
    /// uses when short.
    pub fn drawing(
        document: Arc<Document>,
        spec: Arc<FactSpec>,
        marks: Option<&Query>,
        memory: Arc<Memory>,
    ) -> Done<Arc<FactEngine>> {
        let bytes = shared_bytes(&document);
        document.share.draw(&memory, BUILDING, bytes)?;
        let meter = Meter {
            budget: f64::INFINITY,
            time_limit_ms: f64::INFINITY,
            memory_limit: f64::INFINITY,
            asked: std::time::Instant::now(),
        };
        let catalog = Catalog::new(spec, &document)?;
        let mut space_drawn = memory.draw(BUILDING, 0)?;
        let space = Space::new(&document, &mut space_drawn, &mut Work::new("space", &meter))?;
        let unions = catalog.predicates.iter().flat_map(|known| &known.columns);
        for column in unions {
            if let VSort::Union(union) = column
                && !space.numbers(*union)
            {
                return error("The document has more terms than a union column numbers");
            }
        }
        let reverses = catalog.walks.iter().map(|_| Arc::default()).collect();
        let mut engine = FactEngine {
            document,
            catalog,
            space,
            indexes: Cache::default(),
            walks: Cache::default(),
            models: Cache::default(),
            reverses,
            readings: Cache::default(),
            walk_readings: Cache::default(),
            unresolved: Cache::default(),
            hits: Cache::default(),
            starts: Cache::default(),
            chunks: Mutex::default(),
            marks: Vec::new(),
            ledger: Ledger::new(default_cache_limit(bytes), memory.clone()),
            settler: Settler::default(),
            id: ENGINES.fetch_add(1, Ordering::Relaxed),
            _space: space_drawn,
        };
        if let Some(marks) = marks {
            let compiled = engine.compile(marks, crate::query::node::LIMITS)?;
            let Plan::Rows(rows) = &compiled.plan else {
                return query_error(Rule::Sort, "The marks are rows of dependencies".into());
            };
            let dependencies = match rows.sorts.as_slice() {
                [sort] => VSort::Dependency.meet(sort).is_some(),
                _ => false,
            };
            if !dependencies {
                return query_error(
                    Rule::Sort,
                    "The marks are one column of dependencies".into(),
                );
            }
            let marked = {
                let mut work = engine.work("marks", &meter);
                let params = Params::default();
                let run = Run::new(&engine, &params, compiled.slots, &work);
                let found = run.rows(rows, &mut work)?;
                let found = narrowed(&run, &found, &rows.sorts, &[VSort::Dependency], &mut work)?;
                found.column(0, &mut work)?.0
            };
            engine.marks = marked;
            engine.walks = Cache::default();
            engine.models = Cache::default();
            engine.reverses = engine
                .catalog
                .walks
                .iter()
                .map(|_| Arc::default())
                .collect();
            engine.readings = Cache::default();
            engine.walk_readings = Cache::default();
            engine.unresolved = Cache::default();
            engine.hits = Cache::default();
        }
        let engine = Arc::new(engine);
        let freer: std::sync::Weak<FactEngine> = Arc::downgrade(&engine);
        memory.register(freer);
        Ok(engine)
    }

    pub fn ledger(&self) -> &Arc<Ledger> {
        &self.ledger
    }

    pub fn work(&self, operator: &str, meter: &Meter) -> Work {
        Work::of(operator, meter, self.ledger.clone())
    }

    pub fn compile(&self, query: &Query, limits: Limits) -> Done<Compiled> {
        limits.checked()?;
        compile(self.id, &self.catalog, query, limits)
    }

    /// Runs a compiled query, keeping its answer and meter to write in chunks.
    pub fn start(&self, compiled: &Compiled, params: &Params, meter: &Meter) -> Done<FactCursor> {
        if compiled.engine != self.id {
            return error("The plan was compiled for another engine");
        }
        self.settle();
        let mut work = self.work("query", meter);
        let mut caveat = Default::default();
        let outcome = meter
            .checked()
            .and_then(|()| check_params(params, &compiled.params, compiled.max_param_values))
            .and_then(|()| {
                let run = Run::new(self, params, compiled.slots, &work);
                let items = answer::answer(&run, &compiled.plan, &mut work);
                caveat = run.caveat();
                items
            });
        FactCursor::new(outcome, caveat, work)
    }

    /// Runs a compiled query and writes its answer's chunks to `each`, as a stream would.
    pub fn run(
        &self,
        compiled: &Compiled,
        params: &Params,
        meter: &Meter,
        each: &mut dyn FnMut(&AnswerChunk),
    ) -> Done<FactAnswer> {
        let mut cursor = self.start(compiled, params, meter)?;
        loop {
            let chunk = cursor.next(self, RUN_CHUNK_BYTES, usize::MAX)?;
            each(&chunk);
            if chunk.end {
                return Ok(cursor.into_answer());
            }
        }
    }

    /// Drops the entries no run uses that take the cache past its limit.
    pub fn settle(&self) {
        self.settler.settle(|| self.settle_once());
    }

    fn settle_once(&self) {
        self.evict_within(None, Victims::waiting);
        locked(&self.chunks).prune();
    }

    fn evict_within(&self, limit: Option<f64>, victims_of: fn(FxHashSet<u64>) -> Victims) {
        let mut held = FxHashSet::default();
        loop {
            let victims = self.ledger.victims_within(limit, &held);
            if victims.is_empty() {
                return;
            }
            let victims = victims_of(victims);
            // Holders first: a model holds its walk's lists.
            self.models
                .evict_nested(&victims, |model| model.evict(&victims));
            for reverses in &self.reverses {
                reverses.evict(&victims);
            }
            self.readings.evict(&victims);
            self.walk_readings.evict(&victims);
            self.hits.evict(&victims);
            self.unresolved.evict(&victims);
            self.starts.evict(&victims);
            self.walks.evict(&victims);
            self.indexes.evict(&victims);
            held.extend(
                victims
                    .into_ids()
                    .into_iter()
                    .filter(|&id| self.ledger.alive(id)),
            );
        }
    }

    /// The facts of a predicate over `layout`, as an index built once.
    pub fn index(
        &self,
        predicate: usize,
        layout: &[u32],
        equal: &[(u32, u32)],
        narrow: &[(u32, VSort)],
        work: &mut Work,
    ) -> Done<Arc<Index>> {
        let mut key = layout.to_vec();
        key.push(index::GRAPH - 1);
        key.extend(equal.iter().flat_map(|&(x, y)| [x, y]));
        key.push(index::GRAPH - 1);
        key.extend(
            narrow
                .iter()
                .flat_map(|(column, sort)| [*column, index::sort_code(sort)]),
        );
        let known = &self.catalog.predicates[predicate];
        self.indexes.get(work, &(predicate, key), |held, work| {
            index::build(
                &self.document,
                &self.space,
                known,
                layout,
                equal,
                narrow,
                held,
                work,
            )
        })
    }

    /// Whether a term of the walk may be flagged: marked, or named by a flag predicate.
    pub fn flags_any(&self, walk: usize) -> bool {
        !self.marks.is_empty()
            || self.catalog.walks[walk]
                .flags
                .iter()
                .any(|&(at, _)| index::facts(&self.document, &self.catalog.predicates[at]) > 0)
    }

    pub fn walk_lists(&self, walk: usize, work: &mut Work) -> Done<Arc<WalkLists>> {
        self.walks.get(work, &walk, |held, work| {
            let known = &self.catalog.walks[walk];
            let id = |at: usize| self.catalog.predicates[at].ids[0];
            let sorts = match known.from {
                VSort::Group => WalkSorts {
                    nodes: self.space.dependencies,
                    sources: self.space.groups,
                    source_base: self.space.dependencies,
                    stated_roots: false,
                },
                _ => WalkSorts {
                    nodes: self.space.dependencies,
                    sources: self.space.below(&VSort::Workspace),
                    source_base: 0,
                    stated_roots: true,
                },
            };
            let flags: Vec<(u32, bool)> = known
                .flags
                .iter()
                .flat_map(|&(at, incomplete)| {
                    self.catalog.predicates[at]
                        .ids
                        .iter()
                        .map(move |&id| (id, incomplete))
                })
                .collect();
            let mut lists = WalkLists::new(
                &self.document,
                &known.name,
                sorts,
                &self.space.workspace_starts,
                id(known.roots),
                id(known.step),
                known.replace.map(id),
                &flags,
                held,
                work,
            )?;
            lists.mark(&self.marks);
            Ok(lists)
        })
    }

    /// The walk's model with the owners `owners` lists, sharing what its sources decide.
    pub fn model(
        &self,
        walk: usize,
        owners: Option<crate::util::lists::Lists>,
        work: &mut Work,
    ) -> Done<Model> {
        let lists = self.walk_lists(walk, work)?;
        let load = |_: &mut Ticket, _: &mut Work| {
            Ok(Model::of_facts(
                Arc::new(FactWalk::new(lists.clone(), None)),
                &self.reverses[walk],
            ))
        };
        let hold = |model: &Arc<Model>, id| model.held_by(id);
        let base = self.models.get_holding(work, &walk, load, hold)?;
        Ok(base.with_owners(Arc::new(FactWalk::new(lists, owners))))
    }

    /// The nodes of a source's reading, built once while the cache keeps it.
    pub fn reading(
        &self,
        walk: usize,
        lists: &WalkLists,
        source: i32,
        work: &mut Work,
    ) -> Done<Arc<SourceReading>> {
        self.readings
            .get_with(work, &(walk, source), Arc::clone, |held, work| {
                let nodes = lists.reading(source, held, work)?;
                let mut flagged: Vec<i32> = Vec::new();
                for node in nodes.iter().map(|&node| node as i32) {
                    if lists.unresolved(node) {
                        held.room(&mut flagged, 1)?;
                        flagged.push(node);
                    }
                }
                let set = HybridSet::built(nodes, lists.nodes, &mut locked(&self.chunks), work)?;
                let bytes =
                    set.heap_bytes() + set.chunks() * arc_bytes::<Chunk>() + flagged.heap_bytes();
                Ok((Arc::new(SourceReading { set, flagged }), bytes))
            })
    }

    /// A walk's reading from some of its sources, built once while the cache keeps it:
    /// narrowed to the states on paths to the targets, or also from them, or bounded by
    /// `through`, whose nodes the key lists.
    pub fn walk_reading(
        &self,
        model: &Model,
        key: &ReadingKey,
        through: Option<&HybridSet>,
        work: &mut Work,
    ) -> Done<Arc<Reading>> {
        work.steps(key.sources.len())?;
        let _keyed = work.take(key.heap_bytes())?;
        self.walk_readings.get(work, key, |held, work| {
            let (reading, holding) = match &key.narrowed {
                Some((onward, targets)) => {
                    let within = Within::new(model, targets, *onward, work)?;
                    let read = within.sources(&key.sources, work)?;
                    let bounds = Bounds {
                        within: Some(&within),
                        through: None,
                    };
                    Reading::read(model, FROM, &read, bounds, work)?
                }
                None => {
                    let bounds = Bounds {
                        within: None,
                        through,
                    };
                    Reading::read(model, FROM, &key.sources, bounds, work)?
                }
            };
            held.join(holding);
            Ok(reading)
        })
    }

    /// Per dependency, where its facts of a `define` predicate keyed by dependency start.
    pub fn starts(&self, predicate: PredicateId, work: &mut Work) -> Done<Arc<Vec<u32>>> {
        self.starts.get(work, &(predicate as usize), |held, work| {
            let facts = Facts::define(&self.document, predicate);
            walk::starts(facts, self.space.dependencies, 0, held, work)
        })
    }

    /// The walk's nodes and sources whose lists may not be all.
    pub fn unresolved(&self, walk: usize, model: &Model, work: &mut Work) -> Done<Arc<Unresolved>> {
        self.unresolved.get(work, &walk, |held, work| {
            let (unresolved, holding) = Unresolved::load(model, work, &[])?;
            held.join(holding);
            Ok(unresolved)
        })
    }

    /// What reading the walk reads, by source (§7), over `model`, the walk's with any owners.
    pub fn reads(&self, walk: usize, model: Arc<Model>, work: &mut Work) -> Done<Reads> {
        let unresolved = self.unresolved(walk, &model, work)?;
        let reaching = match unresolved.nodes.is_empty() {
            true => None,
            false => {
                let hits = self.hits.get(work, &walk, |held, work| {
                    let (hits, holding) = unresolved.hits(&model, work)?;
                    held.join(holding);
                    Ok(hits)
                })?;
                Some((model.identities(work)?, hits))
            }
        };
        Ok(Reads {
            model,
            unresolved,
            reaching,
        })
    }
}

/// A walk's reading as the engine keeps it: from its sources (owners' where `owners` lists
/// any), narrowed to the paths to
/// `targets` (or also from them, `onward`), or bounded to edges out of `through`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ReadingKey {
    pub walk: usize,
    pub owners: Vec<i32>,
    pub sources: Vec<i32>,
    pub narrowed: Option<(bool, Vec<i32>)>,
    pub through: Option<Vec<u32>>,
}

impl HeapBytes for ReadingKey {
    fn heap_bytes(&self) -> usize {
        self.owners.heap_bytes()
            + self.sources.heap_bytes()
            + self
                .narrowed
                .as_ref()
                .map_or(0, |(_, targets)| targets.heap_bytes())
            + self.through.as_ref().map_or(0, HeapBytes::heap_bytes)
    }
}

/// A source's reading: its nodes, and those of them that may hide more.
pub struct SourceReading {
    pub set: HybridSet,
    pub flagged: Vec<i32>,
}

const BUILDING: &str = "Building a fact engine";

// Within a run's draw, so it takes no lock another holder has, which may be
// that run, and never waits on one.
impl Free for FactEngine {
    fn free(&self, bytes: usize) -> bool {
        let before = self.ledger.bytes();
        let within = before.saturating_sub(bytes) as f64;
        self.evict_within(Some(within), Victims::at_once);
        self.ledger.bytes() < before
    }
}
