use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::query::counts::Count;
use crate::query::encode::Writer;
use crate::query::facts::answer::count_by;
use crate::query::facts::engine::{FactEngine, ReadingKey};
use crate::query::facts::eval::{PathsValue, Run, Slot};
use crate::query::facts::index::Table;
use crate::query::facts::join::matched;
use crate::query::facts::plan::{AnswerPlan, Attached, RowsPlan, Selector, VSort};
use crate::query::facts::rows::{Rows, sort_rows};
use crate::query::facts::spec::SpecDomain;
use crate::query::facts::stored::{Column, Facts};
use crate::query::facts::stream::{self, Flagged, Indexed, Items, RowItems, WriteAt};
use crate::query::facts::walk::WalkLists;
use crate::query::model::Model;
use crate::query::relation::{
    Chain, Chained, Cyclic, Depth, Dominated, Dropped, Explained, GraphItem, GraphItems,
    Introducing, Placed, Reach, Reading, Relation, ShortestItems, WhyItems,
};
use crate::query::subjects::{Listers, charge_sort};
use crate::util::bytes::HeapBytes;
use crate::util::hybrid::HybridSet;
use crate::util::lists::{Lists, has_bit, set_bit};
use crate::work::{Done, Ticket, Work};

/// The domain a domain operator was compiled against.
fn domain(engine: &FactEngine) -> &SpecDomain {
    engine
        .catalog
        .spec
        .domain
        .as_ref()
        .expect("compiled with a domain")
}

/// A walk read from the sources of some rows: each source, or each partition of them, an
/// answer's source.
struct Walked {
    walk: usize,
    model: Arc<Model>,
    // The owners' sources, each owner's list in turn, then where each list starts.
    owners: Vec<i32>,
    lists: Arc<WalkLists>,
    from: VSort,
    partition: Vec<VSort>,
    // Per owner, its partition's terms.
    partitions: Vec<u32>,
    sources: Vec<i32>,
    // Counts the lists here, the owners' lists the model holds and what the answer keeps.
    held: Ticket,
}

impl Walked {
    fn new(
        run: &Run,
        walk: usize,
        sources: &Rows,
        partition: &[VSort],
        work: &mut Work,
    ) -> Done<Walked> {
        let engine = run.engine;
        let lists = engine.walk_lists(walk, work)?;
        let width = partition.len();
        let mut held = work.ticket();
        let mut positions: Vec<i32> = Vec::new();
        let mut partitions: Vec<u32> = Vec::new();
        let mut owners = Lists::default();
        owners.start.clear();
        sources.each(work, &mut |row| {
            let Some(position) = lists.source_position(row[width]) else {
                return Ok(());
            };
            if width == 0 {
                held.room(&mut positions, 1)?;
                positions.push(position);
                return Ok(());
            }
            let fresh =
                partitions.len() < width || partitions[partitions.len() - width..] != row[..width];
            if fresh {
                held.room(&mut partitions, width)?;
                partitions.extend_from_slice(&row[..width]);
                held.room(&mut owners.start, 1)?;
                owners.start.push(owners.targets.len() as i32);
            }
            held.room(&mut owners.targets, 1)?;
            owners.targets.push(position);
            Ok(())
        })?;
        let mut owned = Vec::new();
        let model = match width {
            0 => {
                positions.dedup();
                engine.model(walk, None, work)?
            }
            _ => {
                held.room(&mut owners.start, 1)?;
                owners.start.push(owners.targets.len() as i32);
                for at in 0..owners.count() {
                    let (from, to) = (owners.start[at] as usize, owners.start[at + 1] as usize);
                    owners.targets[from..to].sort_unstable();
                }
                held.room(&mut owned, owners.targets.len() + owners.start.len())?;
                owned.extend_from_slice(&owners.targets);
                owned.extend_from_slice(&owners.start);
                let count = owners.count();
                let model = engine.model(walk, Some(owners), work)?;
                let first = model.size as i32 - count as i32;
                held.room(&mut positions, count)?;
                positions.extend(first..model.size as i32);
                model
            }
        };
        Ok(Walked {
            walk,
            model: Arc::new(model),
            owners: owned,
            from: engine.catalog.walks[walk].from.clone(),
            lists,
            partition: partition.to_vec(),
            partitions,
            sources: positions,
            held,
        })
    }

    /// The owner position of a partition's terms.
    fn owner(&self, terms: &[u32]) -> Option<i32> {
        let width = self.partition.len();
        let row = |at: usize| &self.partitions[at * width..(at + 1) * width];
        let (mut low, mut high) = (0, self.partitions.len() / width);
        while low < high {
            let middle = (low + high) / 2;
            match row(middle) < terms {
                true => low = middle + 1,
                false => high = middle,
            }
        }
        (low < self.sources.len() && row(low) == terms).then(|| self.sources[low])
    }

    fn is_owner(&self, position: i32) -> bool {
        !self.partition.is_empty() && position >= (self.lists.nodes + self.lists.sources) as i32
    }

    /// The terms of an owner's partition.
    fn partition_of(&self, position: i32) -> Option<&[u32]> {
        if !self.is_owner(position) {
            return None;
        }
        let at = (position as u32 - self.lists.nodes - self.lists.sources) as usize;
        let width = self.partition.len();
        Some(&self.partitions[at * width..(at + 1) * width])
    }

    /// An answer's source: its partition's terms, or the source's.
    fn source(&self, writer: &mut Writer, engine: &FactEngine, position: i32) -> Done<()> {
        match self.partition_of(position) {
            Some(terms) => stream::row(writer, engine, &self.partition, terms),
            None => stream::single(writer, engine, &self.from, self.lists.source_term(position)),
        }
    }

    /// A read's terms, written into a chain, place or state.
    fn read(
        &self,
        writer: &mut Writer,
        engine: &FactEngine,
        position: i32,
        first: &mut bool,
    ) -> Done<()> {
        let term = self.lists.source_term(position);
        stream::pieces(writer, engine, &self.from, term, first)
    }

    /// A read on its own: one piece, or its pieces in a list.
    fn read_alone(&self, writer: &mut Writer, engine: &FactEngine, position: i32) -> Done<()> {
        stream::single(writer, engine, &self.from, self.lists.source_term(position))
    }

    fn chains(&self, writer: &mut Writer, engine: &FactEngine, chains: &[Chain]) -> Done<()> {
        writer.raw("[");
        for (at, chain) in chains.iter().enumerate() {
            writer.element()?;
            writer.comma(at);
            writer.raw("[");
            let mut first = true;
            self.read(writer, engine, chain.read, &mut first)?;
            writer.raw(",");
            writer.number(chain.node);
            if let Some(next) = chain.next() {
                writer.raw(",");
                writer.number(next);
            }
            writer.raw("]");
        }
        writer.raw("]");
        Ok(())
    }

    /// Writes `,"key":` and the flagged positions apart by sort, or nothing where none are.
    fn flagged(
        &self,
        writer: &mut Writer,
        engine: &FactEngine,
        key: &str,
        positions: &[i32],
    ) -> Done<()> {
        if positions.is_empty() {
            return Ok(());
        }
        let nodes = self.lists.nodes as i32;
        let terms = positions.iter().map(|&at| match at < nodes {
            true => (false, self.lists.term(at)),
            false => (true, self.lists.term(at) - engine.space.dependencies),
        });
        writer.raw(&format!(r#","{key}":"#));
        writer.json(&Flagged::of(terms));
        Ok(())
    }

    /// The relation of the walk read from the sources to `targets`: of the paths toward
    /// them, also those on from them (`Around`), or every state (`Whole`). Reads its caveat
    /// into the run unless `caveat` is false, where the run has read it already.
    fn relation(
        &self,
        run: &Run,
        targets: &[i32],
        within: Option<&HybridSet>,
        (span, caveat): (Span, bool),
        work: &mut Work,
    ) -> Done<Relation> {
        let engine = run.engine;
        let _key = work.take(
            (self.owners.len()
                + self.sources.len()
                + within.map_or(0, |within| within.len() as usize)
                + targets.len())
                * size_of::<u32>(),
        )?;
        let mut key = ReadingKey {
            walk: self.walk,
            owners: self.owners.clone(),
            sources: self.sources.clone(),
            narrowed: None,
            through: within.map(|within| within.iter().collect()),
        };
        if within.is_some() || span == Span::Whole {
            let reading = engine.walk_reading(&self.model, &key, within, work)?;
            return self.build(run, reading, targets, within, work);
        }
        key.narrowed = Some((span == Span::Around, targets.to_vec()));
        let reading = engine.walk_reading(&self.model, &key, None, work)?;
        let asked = (Arc::new(key.sources), self.walk);
        let relation = Relation::narrowed(reading, targets, asked, work)?;
        if caveat {
            let reads = engine.reads(self.walk, self.model.clone(), work)?;
            let (read, _held) = reads.caveat(&self.sources, work)?;
            for position in read {
                run.read(&self.lists, position)?;
            }
        }
        Ok(relation)
    }

    fn build(
        &self,
        run: &Run,
        reading: Arc<Reading>,
        targets: &[i32],
        within: Option<&HybridSet>,
        work: &mut Work,
    ) -> Done<Relation> {
        let unresolved = run.engine.unresolved(self.walk, &self.model, work)?;
        let mut held = work.ticket();
        let mut read: Vec<i32> = Vec::new();
        held.room(&mut read, unresolved.nodes.len() + unresolved.sources.len())?;
        read.extend(
            unresolved
                .nodes
                .iter()
                .copied()
                .filter(|&node| within.is_none_or(|within| within.contains(node as u32))),
        );
        read.extend_from_slice(&unresolved.sources);
        read.sort_unstable();
        let relation = Relation::build(reading, targets, &read, work)?;
        for position in relation.caveat() {
            run.read(&self.lists, position)?;
        }
        Ok(relation)
    }
}

/// What of a walk's reading a relation keeps: the paths toward its targets, also those on
/// from them, or every state.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Span {
    Whole,
    Toward,
    Around,
}

fn nodes_of(rows: &Rows, work: &mut Work) -> Done<(Vec<i32>, Ticket)> {
    let (nodes, held) = rows.column(0, work)?;
    Ok((nodes.into_iter().map(|node| node as i32).collect(), held))
}

fn through(run: &Run, within: Option<&Rows>, work: &mut Work) -> Done<Option<HybridSet>> {
    within
        .map(|within| within.set(run.engine.space.dependencies, work))
        .transpose()
}

/// Per package word asked, its dependencies: `deps(x)`.
struct Listed {
    listers: Arc<Listers>,
    named: Vec<i32>,
    targets: Vec<i32>,
    held: Ticket,
}

fn listers(run: &Run, packages: &Rows, work: &mut Work) -> Done<Listed> {
    let engine = run.engine;
    let domain = domain(run.engine);
    let index = engine.index(domain.package, &[1, 0], &[], &[], work)?;
    let table = Table::Rows(&index.data, index.width);
    let mut held = work.ticket();
    let mut listers: Listers = FxHashMap::default();
    let mut named = Vec::new();
    let mut targets = Vec::new();
    let (words, _words) = packages.column(0, work)?;
    for word in words {
        let rows = table.range(0, table.len(), 0, word);
        work.steps(rows.len() + 1)?;
        if rows.is_empty() {
            continue;
        }
        held.room(&mut targets, rows.len())?;
        targets.extend(rows.clone().map(|row| table.get(row, 1) as i32));
        held.add(rows.len() * size_of::<i32>())?;
        let deps: Vec<i32> = rows.map(|row| table.get(row, 1) as i32).collect();
        held.room(&mut listers, 1)?;
        listers.insert(word as i32, deps);
        held.room(&mut named, 1)?;
        named.push(word as i32);
    }
    targets.sort_unstable();
    targets.dedup();
    Ok(Listed {
        listers: Arc::new(listers),
        named,
        targets,
        held,
    })
}

/// The package words each dependency names.
struct Namer<'e> {
    starts: Arc<Vec<u32>>,
    words: Option<Column<'e>>,
}

impl<'e> Namer<'e> {
    fn new(engine: &'e FactEngine, work: &mut Work) -> Done<Namer<'e>> {
        let domain = domain(engine);
        let &[id] = engine.catalog.predicates[domain.package].ids.as_slice() else {
            return Ok(Namer {
                starts: Arc::default(),
                words: None,
            });
        };
        Ok(Namer {
            starts: engine.starts(id, work)?,
            words: Some(Facts::define(&engine.document, id).column(1)),
        })
    }

    fn named(&self, node: i32, work: &mut Work) -> Done<impl Iterator<Item = i32> + 'e> {
        let at = node as usize;
        let rows = match (self.starts.get(at), self.starts.get(at + 1)) {
            (Some(&from), Some(&to)) => from as usize..to as usize,
            _ => 0..0,
        };
        work.steps(rows.len() + 1)?;
        let words = self.words;
        Ok(rows.map(move |row| words.map_or(0, |words| words.get(row)) as i32))
    }
}

fn split(walked: &Walked, caveat: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
    let (incomplete, unresolved): (Vec<i32>, Vec<i32>) = caveat
        .into_iter()
        .partition(|&at| walked.lists.incomplete(at));
    (unresolved, incomplete)
}

pub fn sources(run: &Run, paths: &PathsValue, work: &mut Work) -> Done<Rows> {
    let walked = Walked::new(run, paths.walk, &paths.sources, &paths.partition, work)?;
    let (targets, _held) = nodes_of(&paths.targets, work)?;
    let within = through(run, paths.within.as_deref(), work)?;
    let relation = walked.relation(run, &targets, within.as_ref(), (Span::Toward, true), work)?;
    let width = paths.partition.len().max(1);
    let mut held = work.ticket();
    let (sources, _sources) = {
        let mut held = work.ticket();
        (relation.sources(&mut held)?, held)
    };
    let mut data = Vec::new();
    for position in sources {
        work.one()?;
        held.room(&mut data, width)?;
        match walked.partition_of(position) {
            Some(terms) => data.extend_from_slice(terms),
            None => data.push(walked.lists.source_term(position)),
        }
    }
    sort_rows(width, &mut data, &mut held, work)?;
    Ok(Rows {
        width,
        data,
        tails: None,
        _held: held,
    })
}

/// Packages named by nodes with a path to (`dependents`) or from the packages' dependencies
/// in some reading of the domain's walks.
pub fn reach(
    run: &Run,
    packages: &Rows,
    depth: Option<u32>,
    within: Option<&Rows>,
    dependents: bool,
    work: &mut Work,
) -> Done<Rows> {
    let engine = run.engine;
    let domain = domain(run.engine);
    let Listed {
        targets,
        held: _targets,
        ..
    } = listers(run, packages, work)?;
    let through = through(run, within, work)?;
    let mut found_held = work.ticket();
    let mut found: Vec<i32> = Vec::new();
    for walk in std::iter::once(domain.walk).chain(domain.unreached) {
        let lists = engine.walk_lists(walk, work)?;
        let every = every_source(&lists, work)?;
        let walked = Walked::new(run, walk, &every, &[], work)?;
        if dependents {
            let mut held = work.ticket();
            let (nodes, sources) = walked.model.flagged(&mut held, work)?;
            for position in nodes.into_iter().chain(sources) {
                run.read(&lists, position)?;
            }
        }
        let span = match dependents {
            true => (Span::Toward, false),
            false => (Span::Around, true),
        };
        let relation = walked.relation(run, &targets, None, span, work)?;
        let depth = depth.map(f64::from);
        let (near, _held) = match dependents {
            true => relation.within(depth, through.as_ref(), work)?,
            false => relation.onward(depth, through.as_ref(), work)?,
        };
        found_held.room(&mut found, near.len())?;
        found.extend(near);
    }
    let namer = Namer::new(engine, work)?;
    let mut held = work.ticket();
    let mut data: Vec<u32> = Vec::new();
    for node in found {
        for word in namer.named(node, work)? {
            held.room(&mut data, 1)?;
            data.push(word as u32);
        }
    }
    sort_rows(1, &mut data, &mut held, work)?;
    Ok(Rows {
        width: 1,
        data,
        tails: None,
        _held: held,
    })
}

fn every_source(lists: &WalkLists, work: &mut Work) -> Done<Rows> {
    let first = lists.source_term(lists.nodes as i32);
    work.steps(lists.sources as usize)?;
    let mut held = work.ticket();
    held.add(lists.sources as usize * size_of::<u32>())?;
    Ok(Rows {
        width: 1,
        data: (first..first + lists.sources).collect(),
        tails: None,
        _held: held,
    })
}

/// The domain's source rows with each direct dependency that brings a package in appended.
pub fn introduced(run: &Run, packages: &Rows, work: &mut Work) -> Done<Rows> {
    let (walked, relation, _) = introductions(run, packages, work)?;
    let mut held = work.ticket();
    let mut rooted: Vec<(i32, i32)> = Vec::new();
    relation.each_rooted(work, |source, node| {
        held.room(&mut rooted, 1)?;
        rooted.push((source, node));
        Ok(())
    })?;
    uses(run.engine, &walked, &rooted, work)
}

/// The domain walk read from every source, its relation to the packages' dependencies, and
/// per package asked its dependencies.
fn introductions(run: &Run, packages: &Rows, work: &mut Work) -> Done<(Walked, Relation, Listed)> {
    let engine = run.engine;
    let domain = domain(run.engine);
    let listed = listers(run, packages, work)?;
    let lists = engine.walk_lists(domain.walk, work)?;
    let every = every_source(&lists, work)?;
    let walked = Walked::new(run, domain.walk, &every, &[], work)?;
    let relation = walked.relation(run, &listed.targets, None, (Span::Toward, true), work)?;
    Ok((walked, relation, listed))
}

/// The source rows of each read source, with the root node appended.
fn uses(
    engine: &FactEngine,
    walked: &Walked,
    rooted: &[(i32, i32)],
    work: &mut Work,
) -> Done<Rows> {
    let domain = domain(engine);
    let sources = domain.sources;
    let known = &engine.catalog.predicates[sources];
    let terms = known.terms();
    let last = (terms - 1) as u32;
    let mut layout = vec![last];
    layout.extend(0..last);
    let index = engine.index(sources, &layout, &[], &[], work)?;
    let table = Table::Rows(&index.data, index.width);
    let mut held = work.ticket();
    let mut data = Vec::new();
    for &(source, node) in rooted {
        let term = walked.lists.source_term(source);
        let rows = table.range(0, table.len(), 0, term);
        work.steps(rows.len() + 1)?;
        for row in rows {
            held.room(&mut data, terms + 1)?;
            data.extend((1..terms).map(|column| table.get(row, column)));
            data.extend([term, node as u32]);
        }
    }
    sort_rows(terms + 1, &mut data, &mut held, work)?;
    Ok(Rows {
        width: terms + 1,
        data,
        tails: None,
        _held: held,
    })
}

pub fn answer(run: &Run, plan: &AnswerPlan, work: &mut Work) -> Done<Box<dyn Items>> {
    match plan {
        AnswerPlan::Select { selector, input } => {
            let paths = run.paths(input, work)?;
            select(run, selector, &paths, work)
        }
        AnswerPlan::Why {
            packages,
            k,
            sources,
            within,
            total,
            by_source,
        } => why(
            run,
            (packages, sources, within.as_ref()),
            (*k, *total, *by_source),
            work,
        ),
        AnswerPlan::Dropped {
            packages,
            sources,
            by_source,
        } => dropped(run, packages, sources, *by_source, work),
        AnswerPlan::Variants { workspaces } => variants(run, workspaces.as_ref(), work),
        AnswerPlan::IntroducedByPackage { packages } => introduced_by_package(run, packages, work),
        AnswerPlan::CountBy {
            input,
            slot,
            plan,
            by,
            subjects,
        } => count_by(run, (input, *slot, plan), by, *subjects, work),
        AnswerPlan::Explain {
            packages,
            sources,
            slot,
            attach,
        } => explain(run, (packages, sources, *slot), attach, work),
        AnswerPlan::Let { slot, value, body } => {
            run.bind(*slot, value, work)?;
            answer(run, body, work)
        }
    }
}

/// A list's items with the walk that names their sources and reads.
type Named<T> = (Arc<Walked>, T);

fn listed<T: HeapBytes + Send + Sync + 'static>(
    sort: &'static str,
    walked: Arc<Walked>,
    list: Vec<T>,
    write: WriteAt<Named<Vec<T>>>,
    work: &mut Work,
) -> Done<Box<dyn Items>> {
    let held = work.take(list.heap_bytes())?;
    let len = list.len();
    Ok(Indexed::boxed(sort, (walked, list), len, write, held))
}

fn select(
    run: &Run,
    selector: &Selector,
    paths: &PathsValue,
    work: &mut Work,
) -> Done<Box<dyn Items>> {
    let walked = Arc::new(Walked::new(
        run,
        paths.walk,
        &paths.sources,
        &paths.partition,
        work,
    )?);
    let (targets, _held) = nodes_of(&paths.targets, work)?;
    let within = through(run, paths.within.as_deref(), work)?;
    let span = (Span::Toward, true);
    let relation = Arc::new(walked.relation(run, &targets, within.as_ref(), span, work)?);
    Ok(match selector {
        Selector::Count => listed("count", walked, relation.counts(work)?, write_count, work)?,
        Selector::Depth { by_source } => listed(
            "depth",
            walked,
            relation.depths(*by_source, work)?,
            write_depth,
            work,
        )?,
        Selector::Shortest { k } => {
            let listing = Relation::shortest(relation, *k, work)?;
            Box::new(Lazy {
                sort: "shortest",
                walked,
                items: ShortestItems::new(Arc::new(listing), work)?,
            })
        }
        Selector::All => {
            let placed = relation.all(work)?;
            let held = work.take(placed.heap_bytes())?;
            let len = placed.items.len();
            Indexed::boxed("all", (walked, placed), len, write_all, held)
        }
        Selector::Reaches => {
            let reads = match relation.narrowed_walk() {
                Some(walk) => Some(run.engine.reads(walk, walked.model.clone(), work)?),
                None => None,
            };
            let split = |caveat| split(&walked, caveat);
            let (reaches, held) = relation.reaches(work, reads.as_ref(), split)?.into_parts();
            let len = reaches.len();
            Indexed::boxed("reaches", (walked, reaches), len, write_reach, held)
        }
        Selector::Graph => Box::new(Lazy {
            sort: "graph",
            walked,
            items: GraphItems::new(relation, work)?,
        }),
        Selector::Components => {
            let (cyclic, held) = relation.cyclic(work)?.into_parts();
            let len = cyclic.len();
            Indexed::boxed("components", (walked, cyclic), len, write_cyclic, held)
        }
        Selector::Dominators { by_source } => {
            let found = relation.dominators(*by_source, work)?;
            let held = work.take(found.heap_bytes())?;
            let len = found.items.len();
            Indexed::boxed("dominators", (walked, found), len, write_dominators, held)
        }
    })
}

fn write_count(
    (walked, counts): &Named<Vec<(i32, i32, Count)>>,
    at: usize,
    writer: &mut Writer,
    engine: &FactEngine,
) -> Done<()> {
    let (source, target, count) = &counts[at];
    writer.raw(r#"{"count":"#);
    writer.count(count);
    writer.raw(r#","source":"#);
    walked.source(writer, engine, *source)?;
    writer.raw(r#","target":"#);
    writer.number(*target);
    writer.raw("}");
    Ok(())
}

fn write_depth(
    (walked, depths): &Named<Vec<Depth>>,
    at: usize,
    writer: &mut Writer,
    engine: &FactEngine,
) -> Done<()> {
    let depth = &depths[at];
    writer.raw(r#"{"depth":"#);
    writer.number(depth.depth);
    if let Some(source) = depth.source {
        writer.raw(r#","source":"#);
        walked.source(writer, engine, source)?;
    }
    writer.raw(r#","target":"#);
    writer.number(depth.target);
    writer.raw("}");
    Ok(())
}

fn write_all(
    (walked, placed): &Named<Placed>,
    at: usize,
    writer: &mut Writer,
    engine: &FactEngine,
) -> Done<()> {
    let ((source, target), places, starts) = placed.item(at);
    writer.raw(r#"{"count":"#);
    writer.count(&placed.counts.get(at));
    writer.raw(r#","places":["#);
    for id in places.clone() {
        writer.element()?;
        writer.comma(id - places.start);
        let place = placed.places[id];
        writer.raw("[");
        let mut first = true;
        walked.read(writer, engine, place.read, &mut first)?;
        writer.raw(",");
        writer.number(place.node);
        for &next in placed.next(id) {
            writer.element()?;
            writer.raw(",");
            writer.number(next);
        }
        writer.raw("]");
    }
    writer.raw(r#"],"source":"#);
    walked.source(writer, engine, source)?;
    writer.raw(r#","starts":"#);
    writer.list(starts, |writer, start| writer.number(start))?;
    writer.raw(r#","target":"#);
    writer.number(target);
    writer.raw("}");
    Ok(())
}

fn write_reach(
    (walked, reaches): &Named<Vec<Reach>>,
    at: usize,
    writer: &mut Writer,
    engine: &FactEngine,
) -> Done<()> {
    let reach = &reaches[at];
    writer.raw(r#"{"reaches":"#);
    writer.bool(reach.reaches);
    walked.flagged(writer, engine, "incomplete", &reach.incomplete)?;
    writer.raw(r#","source":"#);
    walked.source(writer, engine, reach.source)?;
    walked.flagged(writer, engine, "unresolved", &reach.unresolved)?;
    writer.raw("}");
    Ok(())
}

fn write_cyclic(
    (walked, cyclic): &Named<Vec<Cyclic>>,
    at: usize,
    writer: &mut Writer,
    engine: &FactEngine,
) -> Done<()> {
    let cyclic = &cyclic[at];
    writer.raw(r#"{"dependencies":"#);
    writer.numbers(&cyclic.nodes)?;
    writer.raw(r#","reads":["#);
    for (at, &read) in cyclic.reads.iter().enumerate() {
        writer.element()?;
        writer.comma(at);
        walked.read_alone(writer, engine, read)?;
    }
    writer.raw("]}");
    Ok(())
}

fn write_dominators(
    (walked, found): &Named<Chained<Dominated>>,
    at: usize,
    writer: &mut Writer,
    engine: &FactEngine,
) -> Done<()> {
    let (&(source, target), chains, nearest) = found.item(at);
    writer.raw(r#"{"chains":"#);
    walked.chains(writer, engine, chains)?;
    if let Some(&nearest) = nearest.first() {
        writer.raw(r#","dominators":"#);
        writer.number(nearest);
    }
    if let Some(source) = source {
        writer.raw(r#","source":"#);
        walked.source(writer, engine, source)?;
    }
    writer.raw(r#","target":"#);
    writer.number(target);
    writer.raw("}");
    Ok(())
}

/// Items a relation lists as they are written, with the walk that names them.
struct Lazy<I> {
    sort: &'static str,
    walked: Arc<Walked>,
    items: I,
}

impl Items for Lazy<ShortestItems> {
    fn sort(&self) -> &'static str {
        self.sort
    }

    fn done(&self) -> bool {
        self.items.done()
    }

    fn write(&mut self, writer: &mut Writer, engine: &FactEngine) -> Done<()> {
        let Some(item) = self.items.next(writer.work())? else {
            unreachable!("shortest's items are written until done");
        };
        writer.raw(r#"{"chains":"#);
        self.walked.chains(writer, engine, &item.chains)?;
        writer.raw(r#","paths":"#);
        writer.list(&item.paths, |writer, path| writer.number(path))?;
        writer.raw(r#","source":"#);
        self.walked.source(writer, engine, item.source)?;
        writer.raw(r#","target":"#);
        writer.number(item.target);
        writer.raw("}");
        Ok(())
    }

    fn advance(&mut self, _engine: &FactEngine, _work: &mut Work) {
        self.items.written();
    }
}

impl Items for Lazy<GraphItems> {
    fn sort(&self) -> &'static str {
        self.sort
    }

    fn done(&self) -> bool {
        self.items.done()
    }

    fn write(&mut self, writer: &mut Writer, engine: &FactEngine) -> Done<()> {
        let Some(item) = self.items.next(writer.work())? else {
            unreachable!("graphs are written until done");
        };
        match item {
            GraphItem::Block(block) => {
                writer.raw(r#"{"dependencies":"#);
                writer.numbers(&block.nodes)?;
                writer.raw(r#","edges":"#);
                writer.pairs(&block.edges)?;
                writer.raw(r#","read":"#);
                self.walked.read_alone(writer, engine, block.read)?;
                writer.raw("}");
            }
            GraphItem::Source { source, reads } => {
                writer.raw(r#"{"reads":["#);
                for (at, &read) in reads.iter().enumerate() {
                    writer.element()?;
                    writer.comma(at);
                    self.walked.read_alone(writer, engine, read)?;
                }
                writer.raw(r#"],"source":"#);
                self.walked.source(writer, engine, source)?;
                writer.raw("}");
            }
        }
        Ok(())
    }
}

impl Items for Lazy<WhyItems> {
    fn sort(&self) -> &'static str {
        self.sort
    }

    fn done(&self) -> bool {
        self.items.done()
    }

    fn write(&mut self, writer: &mut Writer, engine: &FactEngine) -> Done<()> {
        let Some(item) = self.items.next(writer.work())? else {
            unreachable!("why's items are written until done");
        };
        writer.raw(r#"{"chains":"#);
        self.walked.chains(writer, engine, &item.chains)?;
        writer.raw(r#","package":"#);
        writer.number(item.package);
        writer.raw(r#","paths":"#);
        writer.list(&item.paths, |writer, path| writer.number(path))?;
        if let Some(source) = item.source {
            writer.raw(r#","source":"#);
            self.walked.source(writer, engine, source)?;
        }
        if let Some(total) = &item.total {
            writer.raw(r#","total":"#);
            writer.count(total);
        }
        writer.raw("}");
        Ok(())
    }

    fn advance(&mut self, _engine: &FactEngine, _work: &mut Work) {
        self.items.written();
    }
}

/// The domain walk read from the sources' rows, each partition one answer source, and its
/// relation to the packages' dependencies.
struct Packaged {
    walked: Walked,
    relation: Relation,
    listers: Arc<Listers>,
    named: Vec<i32>,
    sources: Arc<Rows>,
}

fn packaged(
    run: &Run,
    (packages, sources, within): (&RowsPlan, &RowsPlan, Option<&RowsPlan>),
    span: Span,
    work: &mut Work,
) -> Done<Packaged> {
    let partition = &sources.sorts[..sources.sorts.len() - 1];
    let packages = run.rows(packages, work)?;
    let sources = run.rows(sources, work)?;
    let within = within.map(|within| run.rows(within, work)).transpose()?;
    let mut walked = Walked::new(run, domain(run.engine).walk, &sources, partition, work)?;
    let Listed {
        listers,
        named,
        targets,
        held,
    } = listers(run, &packages, work)?;
    walked.held.join(held);
    let through = through(run, within.as_deref(), work)?;
    let relation = walked.relation(run, &targets, through.as_ref(), (span, true), work)?;
    Ok(Packaged {
        walked,
        relation,
        listers,
        named,
        sources,
    })
}

fn why(
    run: &Run,
    (packages, sources, within): (&RowsPlan, &RowsPlan, Option<&RowsPlan>),
    (k, total, by_source): (usize, bool, bool),
    work: &mut Work,
) -> Done<Box<dyn Items>> {
    let Packaged {
        walked,
        relation,
        listers,
        named,
        ..
    } = packaged(run, (packages, sources, within), Span::Toward, work)?;
    let listing = relation.why(listers, named, (k, total, by_source), work)?;
    Ok(Box::new(Lazy {
        sort: "why",
        walked: Arc::new(walked),
        items: WhyItems::new(Arc::new(listing), work)?,
    }))
}

fn dropped(
    run: &Run,
    packages: &RowsPlan,
    sources: &RowsPlan,
    by_source: bool,
    work: &mut Work,
) -> Done<Box<dyn Items>> {
    let Packaged {
        walked,
        relation,
        named,
        ..
    } = packaged(run, (packages, sources, None), Span::Whole, work)?;
    let namer = Namer::new(run.engine, work)?;
    let (found, held) = relation
        .dropped(
            by_source,
            &named,
            |node, work| match node < walked.lists.nodes as i32 {
                true => Ok(namer.named(node, work)?.collect()),
                false => Ok(Vec::new()),
            },
            |caveat| split(&walked, caveat),
            work,
        )?
        .into_parts();
    let len = found.len();
    Ok(Indexed::boxed(
        "dropped",
        (Arc::new(walked), found),
        len,
        write_dropped,
        held,
    ))
}

fn write_dropped(
    (walked, found): &Named<Vec<Dropped>>,
    at: usize,
    writer: &mut Writer,
    engine: &FactEngine,
) -> Done<()> {
    let item = &found[at];
    writer.raw(r#"{"dependencies":"#);
    writer.numbers(&item.nodes)?;
    walked.flagged(writer, engine, "incomplete", &item.incomplete)?;
    writer.raw(r#","packages":"#);
    writer.numbers(&item.packages)?;
    if let Some(source) = item.source {
        writer.raw(r#","source":"#);
        walked.source(writer, engine, source)?;
    }
    walked.flagged(writer, engine, "unresolved", &item.unresolved)?;
    writer.raw("}");
    Ok(())
}

/// Per workspace, each package two or more of its dependencies name: the workspace, the
/// package, where its dependencies start in `dependencies`.
struct Variants {
    sort: VSort,
    items: Vec<(u32, i32, u32)>,
    dependencies: Vec<u32>,
}

fn variants(run: &Run, workspaces: Option<&RowsPlan>, work: &mut Work) -> Done<Box<dyn Items>> {
    let engine = run.engine;
    let domain = domain(run.engine);
    let sources = domain.sources;
    let known = &engine.catalog.predicates[sources];
    let terms = known.terms();
    let index = engine.index(sources, &[0, (terms - 1) as u32], &[], &[], work)?;
    let table = Table::Rows(&index.data, index.width);
    let asked: Option<(Vec<u32>, Ticket)> = workspaces
        .map(|workspaces| run.rows(workspaces, work)?.column(0, work))
        .transpose()?;
    let lists = engine.walk_lists(domain.walk, work)?;
    let unreached = domain
        .unreached
        .map(|walk| engine.walk_lists(walk, work))
        .transpose()?;
    let namer = Namer::new(engine, work)?;
    let nodes = unreached
        .as_ref()
        .map_or(lists.nodes, |unreached| unreached.nodes.max(lists.nodes));
    let _seen = work.take(nodes.div_ceil(64) as usize * size_of::<u64>())?;
    let mut seen = vec![0u64; nodes.div_ceil(64) as usize];
    let mut found = Variants {
        sort: known.columns[0].clone(),
        items: Vec::new(),
        dependencies: Vec::new(),
    };
    let mut held = work.ticket();
    let mut row = 0;
    while row < table.len() {
        let workspace = table.get(row, 0);
        let end = table.range(row, table.len(), 0, workspace).end;
        let wanted = asked
            .as_ref()
            .is_none_or(|(asked, _)| asked.binary_search(&workspace).is_ok());
        if wanted {
            let mut scratch = work.ticket();
            let mut nodes: Vec<u32> = Vec::new();
            for at in row..end {
                let Some(position) = lists.source_position(table.get(at, 1)) else {
                    continue;
                };
                add(
                    run,
                    &lists,
                    position,
                    &mut seen,
                    &mut nodes,
                    &mut scratch,
                    work,
                )?;
            }
            if let Some(lists) = &unreached
                && let Some(position) = lists.source_position(workspace)
            {
                add(
                    run,
                    lists,
                    position,
                    &mut seen,
                    &mut nodes,
                    &mut scratch,
                    work,
                )?;
            }
            let mut named: Vec<(i32, u32)> = Vec::new();
            for &node in &nodes {
                seen[node as usize / 64] &= !(1 << (node % 64));
                for word in namer.named(node as i32, work)? {
                    scratch.room(&mut named, 1)?;
                    named.push((word, node));
                }
            }
            work.steps(named.len())?;
            named.sort_unstable();
            named.dedup();
            for group in named.chunk_by(|x, y| x.0 == y.0) {
                if group.len() > 1 {
                    held.room(&mut found.items, 1)?;
                    found
                        .items
                        .push((workspace, group[0].0, found.dependencies.len() as u32));
                    held.room(&mut found.dependencies, group.len())?;
                    found
                        .dependencies
                        .extend(group.iter().map(|&(_, node)| node));
                }
            }
        }
        row = end;
    }
    let len = found.items.len();
    Ok(Indexed::boxed("variants", found, len, write_variant, held))
}

/// Adds the nodes of a source's reading not yet `seen` to `nodes`, and its caveat to the run.
/// Read afresh, not kept: a run over every source would hold every reading.
fn add(
    run: &Run,
    lists: &WalkLists,
    source: i32,
    seen: &mut [u64],
    nodes: &mut Vec<u32>,
    scratch: &mut Ticket,
    work: &mut Work,
) -> Done<()> {
    run.read(lists, source)?;
    let mut held = work.ticket();
    let reading = lists.reading(source, &mut held, work)?;
    work.steps(reading.len())?;
    for &node in &reading {
        run.read(lists, node as i32)?;
        if !has_bit(seen, node as usize) {
            set_bit(seen, node as usize);
            scratch.room(nodes, 1)?;
            nodes.push(node);
        }
    }
    Ok(())
}

fn write_variant(
    found: &Variants,
    at: usize,
    writer: &mut Writer,
    engine: &FactEngine,
) -> Done<()> {
    let (workspace, package, start) = found.items[at];
    let end = found
        .items
        .get(at + 1)
        .map_or(found.dependencies.len(), |next| next.2 as usize);
    writer.raw(r#"{"dependencies":"#);
    writer.list(&found.dependencies[start as usize..end], |writer, node| {
        writer.number(node)
    })?;
    writer.raw(r#","package":"#);
    writer.number(package);
    writer.raw(r#","workspace":"#);
    stream::single(writer, engine, &found.sort, workspace)?;
    writer.raw("}");
    Ok(())
}

/// Per package asked, the sources' rows that bring it in, built as they are written.
struct Introduced {
    walked: Walked,
    relation: Relation,
    listers: Arc<Listers>,
    named: Vec<i32>,
    rooted: Vec<((i32, i32), u32)>,
    search: Introducing,
    sorts: Vec<VSort>,
    at: usize,
    // The next package with its uses, once found.
    next: Option<Done<(i32, Rows)>>,
    _held: Ticket,
}

impl Introduced {
    // Finds the next package asked that some row brings in.
    fn find(&mut self, engine: &FactEngine, work: &mut Work) -> Done<Option<(i32, Rows)>> {
        while let Some(&word) = self.named.get(self.at) {
            self.at += 1;
            let targets = self.listers.get(&word).map_or(&[][..], Vec::as_slice);
            let mut held = work.ticket();
            let ranks = self
                .search
                .starts_to(&self.relation, targets, &mut held, work)?;
            held.add(ranks.len() * size_of::<(i32, i32)>())?;
            let starts: Vec<(i32, i32)> = ranks
                .iter()
                .map(|&rank| self.rooted[rank as usize].0)
                .collect();
            let uses = uses(engine, &self.walked, &starts, work)?;
            if !uses.is_empty() {
                return Ok(Some((word, uses)));
            }
        }
        Ok(None)
    }
}

impl Items for Introduced {
    fn sort(&self) -> &'static str {
        "introducedBy"
    }

    fn done(&self) -> bool {
        self.next.is_none()
    }

    fn write(&mut self, writer: &mut Writer, engine: &FactEngine) -> Done<()> {
        let (package, uses) = match self.next.take() {
            Some(found) => found?,
            None => unreachable!("introductions are written until done"),
        };
        writer.raw(r#"{"package":"#);
        writer.number(package);
        writer.raw(r#","uses":["#);
        let mut rows = RowItems::new(Arc::new(uses), self.sorts.clone());
        let mut at = 0;
        while !rows.done() {
            writer.element()?;
            writer.comma(at);
            rows.write(writer, engine)?;
            rows.advance(engine, writer.work());
            at += 1;
        }
        writer.raw("]}");
        Ok(())
    }

    fn advance(&mut self, engine: &FactEngine, work: &mut Work) {
        self.next = self.find(engine, work).transpose();
    }
}

fn introduced_by_package(run: &Run, packages: &RowsPlan, work: &mut Work) -> Done<Box<dyn Items>> {
    let engine = run.engine;
    let known = &engine.catalog.predicates[domain(engine).sources];
    let terms = known.terms();
    let mut sorts: Vec<VSort> = known.columns[..terms].to_vec();
    sorts.push(VSort::Dependency);
    let packages = run.rows(packages, work)?;
    let (walked, relation, listed) = introductions(run, &packages, work)?;
    let Listed {
        listers,
        named,
        mut held,
        ..
    } = listed;
    let mut rooted: Vec<((i32, i32), u32)> = Vec::new();
    relation.each_rooted(work, |source, node| {
        held.room(&mut rooted, 1)?;
        rooted.push(((source, node), 0));
        Ok(())
    })?;
    work.steps(rooted.len())?;
    rooted.sort_unstable();
    rooted.dedup();
    for (rank, start) in rooted.iter_mut().enumerate() {
        start.1 = rank as u32;
    }
    let search = relation.introducing(&rooted, work)?;
    let mut introduced = Introduced {
        walked,
        relation,
        listers,
        named,
        rooted,
        search,
        sorts,
        at: 0,
        next: None,
        _held: held,
    };
    introduced.next = introduced.find(engine, work).transpose();
    Ok(Box::new(introduced))
}

/// One attach's matches: read, owner (or -1), node (or -1 at root states), value term.
type Matches = Vec<(i32, i32, i32, u32)>;

/// Per package asked that some state explains, its states, edges and attributions, built as
/// they are written.
struct Explaining {
    walked: Walked,
    relation: Relation,
    listers: Arc<Listers>,
    named: Vec<i32>,
    // Per attach: its name, whether it is at a node, its value's sort and its matches.
    attach: Vec<(String, bool, VSort, Matches)>,
    at: usize,
    next: Option<Done<Explanation>>,
    _held: Ticket,
}

struct Explanation {
    package: i32,
    explained: Explained,
    // Per attribution: its state, attach and value term.
    attributions: Vec<(usize, usize, u32)>,
    _held: Ticket,
}

impl Explaining {
    fn find(&mut self, work: &mut Work) -> Done<Option<Explanation>> {
        while let Some(&package) = self.named.get(self.at) {
            self.at += 1;
            let targets = self.listers.get(&package).map_or(&[][..], Vec::as_slice);
            let (explained, mut held) = self.relation.explained(targets, work)?;
            if explained.states.is_empty() {
                continue;
            }
            let routes = &explained.routes;
            let admitted =
                |read: i32, owner: i32| owner < 0 || routes.binary_search(&(read, owner)).is_ok();
            let mut attributions = Vec::new();
            for (state, &(read, node)) in explained.states.iter().enumerate() {
                work.one()?;
                let root = self.walked.lists.roots(read).binary_search(&node).is_ok();
                for (at, (_, at_node, _, found)) in self.attach.iter().enumerate() {
                    let anchor = match at_node {
                        true => node,
                        false if root => -1,
                        false => continue,
                    };
                    let low = found.partition_point(|entry| entry.0 < read);
                    let high = found.partition_point(|entry| entry.0 <= read);
                    work.steps(high - low + 1)?;
                    let start = attributions.len();
                    for entry in &found[low..high] {
                        if entry.2 == anchor && admitted(read, entry.1) {
                            held.room(&mut attributions, 1)?;
                            attributions.push((state, at, entry.3));
                        }
                    }
                    work.steps(attributions.len() - start)?;
                    attributions[start..].sort_unstable();
                    let mut kept = start;
                    for each in start..attributions.len() {
                        if each == start || attributions[each] != attributions[kept - 1] {
                            attributions[kept] = attributions[each];
                            kept += 1;
                        }
                    }
                    attributions.truncate(kept);
                }
            }
            return Ok(Some(Explanation {
                package,
                explained,
                attributions,
                _held: held,
            }));
        }
        Ok(None)
    }
}

impl Items for Explaining {
    fn sort(&self) -> &'static str {
        "explain"
    }

    fn done(&self) -> bool {
        self.next.is_none()
    }

    fn write(&mut self, writer: &mut Writer, engine: &FactEngine) -> Done<()> {
        let explanation = match self.next.take() {
            Some(found) => found?,
            None => unreachable!("explanations are written until done"),
        };
        writer.raw(r#"{"attributions":["#);
        for (at, &(state, attach, value)) in explanation.attributions.iter().enumerate() {
            writer.element()?;
            writer.comma(at);
            let (name, _, sort, _) = &self.attach[attach];
            writer.raw(r#"{"name":"#);
            writer.json(name);
            writer.raw(r#","state":"#);
            writer.number(state);
            writer.raw(r#","value":"#);
            stream::single(writer, engine, sort, value)?;
            writer.raw("}");
        }
        writer.raw(r#"],"edges":"#);
        writer.pairs(&explanation.explained.edges)?;
        writer.raw(r#","package":"#);
        writer.number(explanation.package);
        writer.raw(r#","states":["#);
        for (at, &(read, node)) in explanation.explained.states.iter().enumerate() {
            writer.element()?;
            writer.comma(at);
            writer.raw("[");
            let mut first = true;
            self.walked.read(writer, engine, read, &mut first)?;
            writer.raw(",");
            writer.number(node);
            writer.raw("]");
        }
        writer.raw("]}");
        Ok(())
    }

    fn advance(&mut self, _engine: &FactEngine, work: &mut Work) {
        self.next = self.find(work).transpose();
    }
}

/// Per state on a path to a package asked, each source row of its read with its node: where
/// an attach at a node is matched.
fn state_rows(
    walked: &Walked,
    relation: &Relation,
    (listers, named): (&Listers, &[i32]),
    (data, width): (&[u32], usize),
    work: &mut Work,
) -> Done<Rows> {
    let mut held = work.ticket();
    let mut targets: Vec<i32> = Vec::new();
    for package in named {
        let listed = listers.get(package).map_or(&[][..], Vec::as_slice);
        held.room(&mut targets, listed.len())?;
        targets.extend_from_slice(listed);
    }
    charge_sort(targets.len(), work)?;
    targets.sort_unstable();
    targets.dedup();
    let (explained, _scratch) = relation.explained(&targets, work)?;
    drop(targets);
    let partition = walked.partition.len();
    let mut reads: Vec<(i32, usize)> = Vec::new();
    for (at, row) in data.chunks_exact(width).enumerate() {
        if let Some(position) = walked.lists.source_position(row[partition]) {
            held.room(&mut reads, 1)?;
            reads.push((position, at));
        }
    }
    charge_sort(reads.len(), work)?;
    reads.sort_unstable();
    let mut rows = Vec::new();
    for &(read, node) in &explained.states {
        let low = reads.partition_point(|entry| entry.0 < read);
        let high = reads.partition_point(|entry| entry.0 <= read);
        work.steps(high - low + 1)?;
        for &(_, at) in &reads[low..high] {
            held.room(&mut rows, width + 1)?;
            rows.extend_from_slice(&data[at * width..(at + 1) * width]);
            rows.push(node as u32);
        }
    }
    drop(reads);
    sort_rows(width + 1, &mut rows, &mut held, work)?;
    Ok(Rows {
        width: width + 1,
        data: rows,
        tails: None,
        _held: held,
    })
}

fn explain(
    run: &Run,
    (packages, sources, slot): (&RowsPlan, &RowsPlan, usize),
    attach: &[Attached],
    work: &mut Work,
) -> Done<Box<dyn Items>> {
    let Packaged {
        walked,
        relation,
        listers,
        named,
        sources,
    } = packaged(run, (packages, sources, None), Span::Toward, work)?;
    let width = walked.partition.len();
    let mut on_path_held = work.ticket();
    let mut on_path = relation.sources(&mut on_path_held)?;
    on_path.sort_unstable();
    let mut kept = work.ticket();
    let mut data = Vec::new();
    sources.each(work, &mut |row| {
        let position = match width {
            0 => walked.lists.source_position(row[0]),
            _ => walked.owner(&row[..width]),
        };
        if position.is_some_and(|position| on_path.binary_search(&position).is_ok()) {
            kept.room(&mut data, row.len())?;
            data.extend_from_slice(row);
        }
        Ok(())
    })?;
    drop((on_path, on_path_held));
    if attach.iter().any(|attached| attached.at_node) {
        let states = state_rows(
            &walked,
            &relation,
            (&listers, &named),
            (&data, sources.width),
            work,
        )?;
        run.keep(slot + 1, Slot::Rows(Arc::new(states)));
    }
    let read = Rows {
        width: sources.width,
        data,
        tails: None,
        _held: kept,
    };
    run.keep(slot, Slot::Rows(Arc::new(read)));
    let mut held = work.ticket();
    let mut matches = Vec::new();
    for attached in attach {
        let rows = matched(run, &attached.plan, work)?;
        let mut found: Matches = Vec::new();
        rows.each(work, &mut |row| {
            let Some(read) = walked.lists.source_position(row[width]) else {
                return Ok(());
            };
            let owner = match width {
                0 => -1,
                _ => match walked.owner(&row[..width]) {
                    Some(owner) => owner,
                    None => return Ok(()),
                },
            };
            let node = match attached.at_node {
                true => row[width + 1] as i32,
                false => -1,
            };
            held.room(&mut found, 1)?;
            found.push((read, owner, node, *row.last().expect("a value")));
            Ok(())
        })?;
        work.steps(found.len())?;
        found.sort_unstable();
        let sort = attached.plan.vars[*attached.plan.select.last().expect("a value")]
            .sort
            .clone();
        matches.push((attached.name.clone(), attached.at_node, sort, found));
    }
    let mut explaining = Explaining {
        walked,
        relation,
        listers,
        named,
        attach: matches,
        at: 0,
        next: None,
        _held: held,
    };
    explaining.next = explaining.find(work).transpose();
    Ok(Box::new(explaining))
}
