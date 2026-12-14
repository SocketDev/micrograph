use std::sync::Arc;

use rustc_hash::FxHashMap;
use serde_json::{Value as Json, json};

use crate::query::counts::Count;
use crate::query::facts::answer::{answer_plan, count_by, row_json, term_json};
use crate::query::facts::eval::{PathsValue, Run, Slot};
use crate::query::facts::index::Table;
use crate::query::facts::join::matched;
use crate::query::facts::plan::{AnswerPlan, Attached, RowsPlan, Selector, VSort};
use crate::query::facts::rows::{Rows, sort_rows};
use crate::query::facts::walk::WalkLists;
use crate::query::model::Model;
use crate::query::relation::{
    Bounds, Chain, GraphItem, GraphItems, Reading, Relation, ShortestItems, WhyItems,
};
use crate::query::subjects::Listers;
use crate::util::hybrid::HybridSet;
use crate::util::lists::Lists;
use crate::work::{Done, Ticket, Work};

const FROM: i32 = 1;

/// A walk read from the sources of some rows: each source, or each partition of them, an
/// answer's source.
struct Walked {
    model: Model,
    lists: Arc<WalkLists>,
    from: VSort,
    partition: Vec<VSort>,
    // Per owner, its partition's terms.
    partitions: Vec<u32>,
    sources: Vec<i32>,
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
        let mut positions: Vec<i32> = Vec::new();
        let mut partitions: Vec<u32> = Vec::new();
        let mut owners = Lists::default();
        owners.start.clear();
        sources.each(work, &mut |row| {
            let Some(position) = lists.source_position(row[width]) else {
                return Ok(());
            };
            if width == 0 {
                positions.push(position);
                return Ok(());
            }
            let fresh =
                partitions.len() < width || partitions[partitions.len() - width..] != row[..width];
            if fresh {
                partitions.extend_from_slice(&row[..width]);
                owners.start.push(owners.targets.len() as i32);
            }
            owners.targets.push(position);
            Ok(())
        })?;
        let model = match width {
            0 => {
                positions.dedup();
                engine.model(walk, None, work)?
            }
            _ => {
                owners.start.push(owners.targets.len() as i32);
                for at in 0..owners.count() {
                    let (from, to) = (owners.start[at] as usize, owners.start[at + 1] as usize);
                    owners.targets[from..to].sort_unstable();
                }
                let count = owners.count();
                let model = engine.model(walk, Some(owners), work)?;
                let first = model.size as i32 - count as i32;
                positions = (first..model.size as i32).collect();
                model
            }
        };
        Ok(Walked {
            model,
            from: engine.catalog.walks[walk].from.clone(),
            lists,
            partition: partition.to_vec(),
            partitions,
            sources: positions,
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

    /// An answer's source: its partition's terms, or the source's.
    fn source(&self, run: &Run, position: i32) -> Json {
        if self.is_owner(position) {
            let at = (position as u32 - self.lists.nodes - self.lists.sources) as usize;
            let width = self.partition.len();
            return row_json(
                run,
                &self.partition,
                &self.partitions[at * width..(at + 1) * width],
            );
        }
        let mut out = Vec::new();
        term_json(run, &self.from, self.lists.source_term(position), &mut out);
        match out.as_slice() {
            [one] => one.clone(),
            _ => Json::Array(out),
        }
    }

    /// A read's terms, written into a chain, place or state.
    fn read(&self, run: &Run, position: i32, out: &mut Vec<Json>) {
        term_json(run, &self.from, self.lists.source_term(position), out);
    }

    /// The node numbers of positions read for the caveat: dependencies and sources alike.
    fn node(&self, position: i32) -> u32 {
        match position < self.lists.nodes as i32 {
            true => position as u32,
            false => self.lists.source_term(position),
        }
    }

    fn relation(
        &self,
        run: &Run,
        targets: &[i32],
        within: Option<&HybridSet>,
        work: &mut Work,
    ) -> Done<(Arc<Relation>, Ticket)> {
        let bounds = Bounds {
            within: None,
            through: within,
        };
        let (reading, holding) = Reading::read(&self.model, FROM, &self.sources, bounds, work)?;
        let mut held = work.ticket();
        let (nodes, sources) = self.model.flagged(&mut held, work)?;
        let mut unresolved: Vec<i32> = match within {
            Some(within) => nodes
                .into_iter()
                .filter(|&node| within.contains(node as u32))
                .collect(),
            None => nodes,
        };
        unresolved.extend(sources);
        unresolved.sort_unstable();
        let relation = Relation::build(Arc::new(reading), targets, &unresolved, work)?;
        for position in relation.caveat() {
            run.read(&self.lists, position);
        }
        Ok((Arc::new(relation), holding))
    }
}

fn chains_json(walked: &Walked, run: &Run, chains: &[Chain]) -> Vec<Json> {
    chains
        .iter()
        .map(|chain| {
            let mut out = Vec::new();
            walked.read(run, chain.read, &mut out);
            out.push(json!(chain.node));
            if let Some(next) = chain.next() {
                out.push(json!(next));
            }
            Json::Array(out)
        })
        .collect()
}

fn count_json(count: &Count) -> Json {
    match count {
        Count::Small(small) => json!(small),
        Count::Big(big) => json!({ "$bigint": big.to_string() }),
    }
}

fn nodes_of(rows: &Rows, work: &mut Work) -> Done<Vec<i32>> {
    Ok(rows
        .column(0, work)?
        .into_iter()
        .map(|node| node as i32)
        .collect())
}

fn through(run: &Run, within: Option<&Rows>, work: &mut Work) -> Done<Option<HybridSet>> {
    within
        .map(|within| within.set(run.engine.space.dependencies, work))
        .transpose()
}

/// Per package word asked, its dependencies: `deps(x)`.
fn listers(
    run: &Run,
    packages: &Rows,
    work: &mut Work,
) -> Done<(Arc<Listers>, Vec<i32>, Vec<i32>)> {
    let engine = run.engine;
    let domain = engine
        .catalog
        .spec
        .domain
        .as_ref()
        .expect("compiled with a domain");
    let package = engine
        .catalog
        .predicate(&engine.catalog.spec.predicates[domain.package].name)
        .expect("a spec predicate");
    let index = engine.index(package, &[1, 0], &[], work)?;
    let table = Table::Rows(&index.data, index.width);
    let mut listers: Listers = FxHashMap::default();
    let mut named = Vec::new();
    let mut targets = Vec::new();
    for word in packages.column(0, work)? {
        let low = table.seek(0, table.len(), 0, word);
        let high = table.seek(low, table.len(), 0, word.saturating_add(1));
        work.steps(high - low + 1)?;
        if low == high {
            continue;
        }
        let deps: Vec<i32> = (low..high).map(|row| table.get(row, 1) as i32).collect();
        targets.extend_from_slice(&deps);
        listers.insert(word as i32, deps);
        named.push(word as i32);
    }
    targets.sort_unstable();
    targets.dedup();
    Ok((Arc::new(listers), named, targets))
}

/// The package words a dependency names.
fn named_by(run: &Run, node: i32, work: &mut Work) -> Done<Vec<i32>> {
    let engine = run.engine;
    let domain = engine
        .catalog
        .spec
        .domain
        .as_ref()
        .expect("compiled with a domain");
    let known = &engine.catalog.predicates[engine
        .catalog
        .predicate(&engine.catalog.spec.predicates[domain.package].name)
        .expect("a spec predicate")];
    let Some(id) = known.id else {
        return Ok(Vec::new());
    };
    let tuples = engine.document.define(id).stated();
    if tuples.is_empty() {
        return Ok(Vec::new());
    }
    let (nodes, words) = (tuples.column(0), tuples.column(1));
    let low = nodes.partition_point(0..tuples.len(), |at| (at as i32) < node);
    let high = nodes.partition_point(low..tuples.len(), |at| (at as i32) <= node);
    work.steps(high - low + 1)?;
    Ok((low..high).map(|row| words.get(row) as i32).collect())
}

fn split(walked: &Walked, caveat: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
    let (incomplete, unresolved): (Vec<i32>, Vec<i32>) = caveat
        .into_iter()
        .partition(|&at| walked.lists.incomplete(at));
    (unresolved, incomplete)
}

fn node_list(walked: &Walked, positions: &[i32]) -> Vec<u32> {
    let mut nodes: Vec<u32> = positions.iter().map(|&at| walked.node(at)).collect();
    nodes.sort_unstable();
    nodes
}

pub fn sources(run: &Run, paths: &PathsValue, work: &mut Work) -> Done<Rows> {
    let walked = Walked::new(run, paths.walk, &paths.sources, &paths.partition, work)?;
    let targets = nodes_of(&paths.targets, work)?;
    let within = through(run, paths.within.as_deref(), work)?;
    let (relation, _holding) = walked.relation(run, &targets, within.as_ref(), work)?;
    let width = paths.partition.len().max(1);
    let mut held = work.ticket();
    let mut data = Vec::new();
    for position in relation.sources() {
        work.one()?;
        held.room(&mut data, width)?;
        match walked.is_owner(position) {
            true => {
                let at = (position as u32 - walked.lists.nodes - walked.lists.sources) as usize;
                data.extend_from_slice(&walked.partitions[at * width..(at + 1) * width]);
            }
            false => data.push(walked.lists.source_term(position)),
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
    let domain = engine
        .catalog
        .spec
        .domain
        .as_ref()
        .expect("compiled with a domain");
    let (_, _, targets) = listers(run, packages, work)?;
    let through = through(run, within, work)?;
    let mut found: Vec<i32> = Vec::new();
    for walk in std::iter::once(domain.walk).chain(domain.unreached) {
        let lists = engine.walk_lists(walk, work)?;
        let every = every_source(&lists, work)?;
        let walked = Walked::new(run, walk, &every, &[], work)?;
        if dependents {
            let mut held = work.ticket();
            let (nodes, sources) = walked.model.flagged(&mut held, work)?;
            for position in nodes.into_iter().chain(sources) {
                run.read(&lists, position);
            }
        }
        let (relation, _holding) = walked.relation(run, &targets, None, work)?;
        let depth = depth.map(f64::from);
        let (near, _held) = match dependents {
            true => relation.within(depth, through.as_ref(), work)?,
            false => relation.onward(depth, through.as_ref(), work)?,
        };
        found.extend(near);
    }
    let mut held = work.ticket();
    let mut data: Vec<u32> = Vec::new();
    for node in found {
        for word in named_by(run, node, work)? {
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
    let (walked, relation, _, _) = introductions(run, packages, work)?;
    let mut rooted: Vec<(i32, i32)> = Vec::new();
    relation.each_rooted(work, |source, node| {
        rooted.push((source, node));
        Ok(())
    })?;
    uses(run, &walked, &rooted, work)
}

/// The domain walk read from every source, its relation to the packages' dependencies, and
/// per package asked its dependencies.
fn introductions(
    run: &Run,
    packages: &Rows,
    work: &mut Work,
) -> Done<(Walked, Relation, Arc<Listers>, Vec<i32>)> {
    let engine = run.engine;
    let domain = engine
        .catalog
        .spec
        .domain
        .as_ref()
        .expect("compiled with a domain");
    let (listers, named, targets) = listers(run, packages, work)?;
    let lists = engine.walk_lists(domain.walk, work)?;
    let every = every_source(&lists, work)?;
    let walked = Walked::new(run, domain.walk, &every, &[], work)?;
    let (relation, _holding) = walked.relation(run, &targets, None, work)?;
    let relation = Arc::try_unwrap(relation).ok().expect("one holder");
    Ok((walked, relation, listers, named))
}

/// The source rows of each read source, with the root node appended.
fn uses(run: &Run, walked: &Walked, rooted: &[(i32, i32)], work: &mut Work) -> Done<Rows> {
    let engine = run.engine;
    let domain = engine
        .catalog
        .spec
        .domain
        .as_ref()
        .expect("compiled with a domain");
    let sources = engine
        .catalog
        .predicate(&engine.catalog.spec.predicates[domain.sources].name)
        .expect("a spec predicate");
    let known = &engine.catalog.predicates[sources];
    let terms = known
        .columns
        .iter()
        .take_while(|sort| !matches!(sort, VSort::Value(_)))
        .count();
    let last = (terms - 1) as u32;
    let mut layout = vec![last];
    layout.extend(0..last);
    let index = engine.index(sources, &layout, &[], work)?;
    let table = Table::Rows(&index.data, index.width);
    let mut held = work.ticket();
    let mut data = Vec::new();
    for &(source, node) in rooted {
        let term = walked.lists.source_term(source);
        let low = table.seek(0, table.len(), 0, term);
        let high = table.seek(low, table.len(), 0, term.saturating_add(1));
        work.steps(high - low + 1)?;
        for row in low..high {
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

pub fn answer(run: &Run, plan: &AnswerPlan, work: &mut Work) -> Done<Json> {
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
        AnswerPlan::Let { .. } => answer_plan(run, plan, work),
    }
}

fn select(run: &Run, selector: &Selector, paths: &PathsValue, work: &mut Work) -> Done<Json> {
    let walked = Walked::new(run, paths.walk, &paths.sources, &paths.partition, work)?;
    let targets = nodes_of(&paths.targets, work)?;
    let within = through(run, paths.within.as_deref(), work)?;
    let (relation, _holding) = walked.relation(run, &targets, within.as_ref(), work)?;
    let source = |position: i32| walked.source(run, position);
    let items: Vec<Json> = match selector {
        Selector::Count => relation
            .counts(work)?
            .iter()
            .map(|(from, target, count)| json!({"source": source(*from), "target": target, "count": count_json(count)}))
            .collect(),
        Selector::Depth { by_source } => relation
            .depths(*by_source, work)?
            .iter()
            .map(|depth| {
                let mut item = json!({"target": depth.target, "depth": depth.depth});
                if let Some(from) = depth.source {
                    item["source"] = source(from);
                }
                item
            })
            .collect(),
        Selector::Shortest { k } => {
            let listing = Relation::shortest(relation.clone(), *k, work)?;
            let mut items = ShortestItems::new(Arc::new(listing), work)?;
            let mut out = Vec::new();
            while let Some(item) = items.next(work)? {
                out.push(json!({
                    "source": source(item.source),
                    "target": item.target,
                    "chains": chains_json(&walked, run, &item.chains),
                    "paths": item.paths,
                }));
                items.written();
            }
            out
        }
        Selector::All => {
            let placed = relation.all(work)?;
            (0..placed.len())
                .map(|at| {
                    let ((from, target), places, starts) = placed.item(at);
                    let places: Vec<Json> = places
                        .map(|id| {
                            let place = placed.places[id];
                            let mut out = Vec::new();
                            walked.read(run, place.read, &mut out);
                            out.push(json!(place.node));
                            out.extend(placed.next(id).iter().map(|&next| json!(next)));
                            Json::Array(out)
                        })
                        .collect();
                    json!({
                        "source": source(from),
                        "target": target,
                        "count": count_json(&placed.counts.get(at)),
                        "places": places,
                        "starts": starts,
                    })
                })
                .collect()
        }
        Selector::Reaches => {
            let split = |caveat| split(&walked, caveat);
            relation
                .reaches(work, None, split)?
                .into_vec()
                .iter()
                .map(|reach| {
                    json!({
                        "source": source(reach.source),
                        "reaches": reach.reaches,
                        "unresolved": node_list(&walked, &reach.unresolved),
                        "incomplete": node_list(&walked, &reach.incomplete),
                    })
                })
                .collect()
        }
        Selector::Graph => {
            let mut items = GraphItems::new(relation.clone(), work)?;
            let mut out = Vec::new();
            while let Some(item) = items.next(work)? {
                out.push(match item {
                    GraphItem::Block(block) => {
                        let mut read = Vec::new();
                        walked.read(run, block.read, &mut read);
                        json!({"read": unwrap_one(read), "nodes": block.nodes, "edges": block.edges})
                    }
                    GraphItem::Source { source: from, reads } => {
                        let reads: Vec<Json> = reads
                            .iter()
                            .map(|&read| {
                                let mut out = Vec::new();
                                walked.read(run, read, &mut out);
                                unwrap_one(out)
                            })
                            .collect();
                        json!({"source": source(from), "reads": reads})
                    }
                });
            }
            out
        }
        Selector::Components => relation
            .cyclic(work)?
            .into_vec()
            .iter()
            .map(|cyclic| {
                let reads: Vec<Json> = cyclic
                    .reads
                    .iter()
                    .map(|&read| {
                        let mut out = Vec::new();
                        walked.read(run, read, &mut out);
                        unwrap_one(out)
                    })
                    .collect();
                json!({"reads": reads, "nodes": cyclic.nodes})
            })
            .collect(),
        Selector::Dominators { by_source } => {
            let found = relation.dominators(*by_source, work)?;
            (0..found.items.len())
                .map(|at| {
                    let (&(from, target), chains, nearest) = found.item(at);
                    let mut item = json!({"chains": chains_json(&walked, run, chains), "target": target});
                    if let Some(&nearest) = nearest.first() {
                        item["dominators"] = json!(nearest);
                    }
                    if let Some(from) = from {
                        item["source"] = source(from);
                    }
                    item
                })
                .collect()
        }
    };
    Ok(Json::Array(items))
}

fn unwrap_one(mut out: Vec<Json>) -> Json {
    match out.len() {
        1 => out.pop().expect("one"),
        _ => Json::Array(out),
    }
}

fn why(
    run: &Run,
    (packages, sources, within): (&RowsPlan, &RowsPlan, Option<&RowsPlan>),
    (k, total, by_source): (usize, bool, bool),
    work: &mut Work,
) -> Done<Json> {
    let engine = run.engine;
    let domain = engine
        .catalog
        .spec
        .domain
        .as_ref()
        .expect("compiled with a domain");
    let partition = sources.sorts[..sources.sorts.len() - 1].to_vec();
    let packages = run.rows(packages, work)?;
    let sources = run.rows(sources, work)?;
    let within = within.map(|within| run.rows(within, work)).transpose()?;
    let walked = Walked::new(run, domain.walk, &sources, &partition, work)?;
    let (listers, named, targets) = listers(run, &packages, work)?;
    let through = through(run, within.as_deref(), work)?;
    let (relation, _holding) = walked.relation(run, &targets, through.as_ref(), work)?;
    let relation = Arc::try_unwrap(relation).ok().expect("one holder");
    let listing = relation.why(listers, named, (k, total, by_source), work)?;
    let mut items = WhyItems::new(Arc::new(listing), work)?;
    let mut out = Vec::new();
    while let Some(item) = items.next(work)? {
        let mut written = json!({
            "package": item.package,
            "chains": chains_json(&walked, run, &item.chains),
            "paths": item.paths,
        });
        if let Some(from) = item.source {
            written["source"] = walked.source(run, from);
        }
        if let Some(total) = &item.total {
            written["total"] = count_json(total);
        }
        out.push(written);
        items.written();
    }
    Ok(Json::Array(out))
}

fn dropped(
    run: &Run,
    packages: &RowsPlan,
    sources: &RowsPlan,
    by_source: bool,
    work: &mut Work,
) -> Done<Json> {
    let engine = run.engine;
    let domain = engine
        .catalog
        .spec
        .domain
        .as_ref()
        .expect("compiled with a domain");
    let partition = sources.sorts[..sources.sorts.len() - 1].to_vec();
    let packages = run.rows(packages, work)?;
    let sources = run.rows(sources, work)?;
    let walked = Walked::new(run, domain.walk, &sources, &partition, work)?;
    let (_, named, targets) = listers(run, &packages, work)?;
    let (relation, _holding) = walked.relation(run, &targets, None, work)?;
    let found = relation.dropped(
        by_source,
        &named,
        |node, work| match node < walked.lists.nodes as i32 {
            true => named_by(run, node, work),
            false => Ok(Vec::new()),
        },
        |caveat| split(&walked, caveat),
        work,
    )?;
    Ok(Json::Array(
        found
            .into_vec()
            .iter()
            .map(|item| {
                let mut written = json!({
                    "nodes": item.nodes,
                    "packages": item.packages,
                    "unresolved": node_list(&walked, &item.unresolved),
                    "incomplete": node_list(&walked, &item.incomplete),
                });
                if let Some(from) = item.source {
                    written["source"] = walked.source(run, from);
                }
                written
            })
            .collect(),
    ))
}

fn variants(run: &Run, workspaces: Option<&RowsPlan>, work: &mut Work) -> Done<Json> {
    let engine = run.engine;
    let domain = engine
        .catalog
        .spec
        .domain
        .as_ref()
        .expect("compiled with a domain");
    let sources = engine
        .catalog
        .predicate(&engine.catalog.spec.predicates[domain.sources].name)
        .expect("a spec predicate");
    let known = &engine.catalog.predicates[sources];
    let terms = known
        .columns
        .iter()
        .take_while(|sort| !matches!(sort, VSort::Value(_)))
        .count();
    let index = engine.index(sources, &[0, (terms - 1) as u32], &[], work)?;
    let table = Table::Rows(&index.data, index.width);
    let asked: Option<Vec<u32>> = workspaces
        .map(|workspaces| run.rows(workspaces, work)?.column(0, work))
        .transpose()?;
    let lists = engine.walk_lists(domain.walk, work)?;
    let unreached = domain
        .unreached
        .map(|walk| engine.walk_lists(walk, work).map(|lists| (walk, lists)))
        .transpose()?;
    let mut out = Vec::new();
    let mut row = 0;
    while row < table.len() {
        let workspace = table.get(row, 0);
        let end = table.seek(row, table.len(), 0, workspace.saturating_add(1));
        let wanted = asked
            .as_ref()
            .is_none_or(|asked| asked.binary_search(&workspace).is_ok());
        if wanted {
            let mut nodes: Vec<u32> = Vec::new();
            for at in row..end {
                let Some(position) = lists.source_position(table.get(at, 1)) else {
                    continue;
                };
                run.read(&lists, position);
                let reading = engine.reading(domain.walk, &lists, position, work)?;
                for &node in &reading.flagged {
                    run.read(&lists, node);
                }
                work.steps(reading.set.len() as usize)?;
                nodes.extend(reading.set.iter());
            }
            if let Some((walk, lists)) = &unreached
                && let Some(position) = lists.source_position(workspace)
            {
                let reading = engine.reading(*walk, lists, position, work)?;
                for &node in &reading.flagged {
                    run.read(lists, node);
                }
                work.steps(reading.set.len() as usize)?;
                nodes.extend(reading.set.iter());
            }
            nodes.sort_unstable();
            nodes.dedup();
            let mut named: Vec<(i32, u32)> = Vec::new();
            for node in nodes {
                for word in named_by(run, node as i32, work)? {
                    named.push((word, node));
                }
            }
            named.sort_unstable();
            named.dedup();
            for group in named.chunk_by(|x, y| x.0 == y.0) {
                if group.len() > 1 {
                    let mut place = Vec::new();
                    term_json(run, &known.columns[0], workspace, &mut place);
                    out.push(json!({
                        "workspace": unwrap_one(place),
                        "package": group[0].0,
                        "dependencies": group.iter().map(|&(_, node)| node).collect::<Vec<u32>>(),
                    }));
                }
            }
        }
        row = end;
    }
    Ok(Json::Array(out))
}

fn introduced_by_package(run: &Run, packages: &RowsPlan, work: &mut Work) -> Done<Json> {
    let engine = run.engine;
    let domain = engine
        .catalog
        .spec
        .domain
        .as_ref()
        .expect("compiled with a domain");
    let sources = engine
        .catalog
        .predicate(&engine.catalog.spec.predicates[domain.sources].name)
        .expect("a spec predicate");
    let known = &engine.catalog.predicates[sources];
    let terms = known
        .columns
        .iter()
        .take_while(|sort| !matches!(sort, VSort::Value(_)))
        .count();
    let mut sorts: Vec<VSort> = known.columns[..terms].to_vec();
    sorts.push(VSort::Dependency);
    let packages = run.rows(packages, work)?;
    let (walked, relation, listers, named) = introductions(run, &packages, work)?;
    let mut rooted: Vec<((i32, i32), u32)> = Vec::new();
    relation.each_rooted(work, |source, node| {
        rooted.push(((source, node), 0));
        Ok(())
    })?;
    rooted.sort_unstable();
    rooted.dedup();
    for (rank, start) in rooted.iter_mut().enumerate() {
        start.1 = rank as u32;
    }
    let mut search = relation.introducing(&rooted, work)?;
    let mut out = Vec::new();
    for word in named {
        let targets = listers.get(&word).map_or(&[][..], Vec::as_slice);
        let mut held = work.ticket();
        let ranks = search.starts_to(&relation, targets, &mut held, work)?;
        let starts: Vec<(i32, i32)> = ranks.iter().map(|&rank| rooted[rank as usize].0).collect();
        let uses = uses(run, &walked, &starts, work)?;
        if uses.is_empty() {
            continue;
        }
        let mut listed = Vec::new();
        uses.each(work, &mut |row| {
            listed.push(row_json(run, &sorts, row));
            Ok(())
        })?;
        out.push(json!({"package": word, "uses": listed}));
    }
    Ok(Json::Array(out))
}

/// One attach's matches: read, owner (or -1), node (or -1 at root states), value term.
type Matches = Vec<(i32, i32, i32, u32)>;

fn explain(
    run: &Run,
    (packages, sources, slot): (&RowsPlan, &RowsPlan, usize),
    attach: &[Attached],
    work: &mut Work,
) -> Done<Json> {
    let engine = run.engine;
    let domain = engine
        .catalog
        .spec
        .domain
        .as_ref()
        .expect("compiled with a domain");
    let partition = sources.sorts[..sources.sorts.len() - 1].to_vec();
    let packages = run.rows(packages, work)?;
    let sources = run.rows(sources, work)?;
    run.keep(slot, Slot::Rows(sources.clone()));
    let walked = Walked::new(run, domain.walk, &sources, &partition, work)?;
    let (listers, named, targets) = listers(run, &packages, work)?;
    let (relation, _holding) = walked.relation(run, &targets, None, work)?;
    let mut held = work.ticket();
    let mut matches: Vec<Matches> = Vec::new();
    for attached in attach {
        let rows = matched(run, &attached.plan, work)?;
        let width = partition.len();
        let mut found: Matches = Vec::new();
        rows.each(work, &mut |row| {
            let Some(read) = walked.lists.source_position(row[width]) else {
                return Ok(());
            };
            let owner = match width {
                0 => -1,
                _ => walked.owner(&row[..width]).unwrap_or(-1),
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
        matches.push(found);
    }
    let value_sorts: Vec<&VSort> = attach
        .iter()
        .map(|attached| &attached.plan.vars[*attached.plan.select.last().expect("a value")].sort)
        .collect();
    let mut out = Vec::new();
    for &package in &named {
        let targets = listers.get(&package).map_or(&[][..], Vec::as_slice);
        let (explained, _explaining) = relation.explained(targets, work)?;
        if explained.states.is_empty() {
            continue;
        }
        let mut routes = explained.routes.clone();
        routes.sort_unstable();
        let admitted =
            |read: i32, owner: i32| owner < 0 || routes.binary_search(&(read, owner)).is_ok();
        let mut states = Vec::new();
        let mut attributions = Vec::new();
        for (state, &(read, node)) in explained.states.iter().enumerate() {
            work.one()?;
            let mut written = Vec::new();
            walked.read(run, read, &mut written);
            written.push(json!(node));
            states.push(Json::Array(written));
            let root = walked.lists.roots(read).binary_search(&node).is_ok();
            for (at, found) in matches.iter().enumerate() {
                let anchor = match attach[at].at_node {
                    true => node,
                    false if root => -1,
                    false => continue,
                };
                let low = found.partition_point(|entry| entry.0 < read);
                let high = found.partition_point(|entry| entry.0 <= read);
                work.steps(high - low + 1)?;
                let mut values: Vec<u32> = found[low..high]
                    .iter()
                    .filter(|entry| entry.2 == anchor && admitted(read, entry.1))
                    .map(|entry| entry.3)
                    .collect();
                values.sort_unstable();
                values.dedup();
                for value in values {
                    let mut written = Vec::new();
                    term_json(run, value_sorts[at], value, &mut written);
                    attributions.push(json!({
                        "state": state,
                        "name": attach[at].name,
                        "value": unwrap_one(written),
                    }));
                }
            }
        }
        out.push(json!({
            "package": package,
            "states": states,
            "edges": explained.edges.iter().map(|&(from, to)| json!([from, to])).collect::<Vec<Json>>(),
            "attributions": attributions,
        }));
    }
    Ok(Json::Array(out))
}
