use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::facts::Value;
use crate::query::engine::glob_matches;
use crate::query::facts::eval::Run;
use crate::query::facts::index::{GRAPH, Index, Table, facts, is_identity, natural};
use crate::query::facts::plan::{Atom, MatchPlan, TestPlan, VSort};
use crate::query::facts::rows::{Rows, sort_rows, sort_tails};
use crate::query::facts::walk::WalkLists;
use crate::query::predicate::{Order, Resolved};
use crate::util::hybrid::HybridSet;
use crate::util::lists::{has_bit, set_bit};
use crate::work::{Done, Ticket, Work};

/// A test of one variable's terms, each term tested once a run.
enum Check {
    Words(Vec<u32>),
    Pred {
        test: Resolved,
        word: bool,
        known: Vec<u64>,
        holds: Vec<u64>,
    },
}

/// What one pattern says of the variable a level binds.
enum Access<'a> {
    /// Rows sorted by `vars` in the order they are bound.
    Table { table: Table<'a>, vars: Vec<usize> },
    Walk {
        lists: Arc<WalkLists>,
        walk: usize,
        source: usize,
        node: usize,
    },
    Closure {
        table: Table<'a>,
        back: Table<'a>,
        from: usize,
        to: usize,
        depth: Option<u32>,
        reflexive: bool,
        below: u32,
        first: u32,
    },
}

/// Where a level's candidates come from.
enum Driver {
    Range {
        atom: usize,
        column: usize,
        from: usize,
        to: usize,
    },
    Set(HybridSet),
    // The words of the variable's check at this position.
    Words(usize),
    Every(u32, u32),
}

const DEDUPE_FROM: usize = 1 << 16;

struct Join<'a, 'r> {
    run: &'r Run<'a>,
    plan: &'r MatchPlan,
    order: Vec<usize>,
    level_of: Vec<usize>,
    accesses: Vec<Access<'r>>,
    checks: Vec<Vec<Check>>,
    bound: Vec<u32>,
    ranges: Vec<(usize, usize)>,
    last_selected: usize,
    tail: bool,
    out: Vec<u32>,
    tails: Vec<HybridSet>,
    sets: FxHashMap<(usize, u32), HybridSet>,
    visited: Vec<u64>,
    kept: Ticket,
    // The length of `out` when last deduped.
    deduped: usize,
}

/// Rows of the variables `plan` selects, for every binding of its variables that its
/// patterns and tests hold for.
pub fn matched(run: &Run, plan: &MatchPlan, work: &mut Work) -> Done<Rows> {
    let mut rows: Vec<(usize, Arc<Rows>)> = Vec::new();
    for (at, atom) in plan.atoms.iter().enumerate() {
        if let Atom::Rows { rows: query, .. } = atom {
            rows.push((at, run.rows(query, work)?));
        }
    }
    let unmet = plan.atoms.iter().enumerate().any(|(at, atom)| match atom {
        Atom::Fact {
            predicate,
            slots,
            graph: None,
        } if slots.iter().all(Option::is_none) => {
            facts(
                &run.engine.document,
                &run.engine.catalog.predicates[*predicate],
            ) == 0
        }
        Atom::Rows { slots, .. } if slots.iter().all(Option::is_none) => rows
            .iter()
            .any(|(atom, rows)| *atom == at && rows.is_empty()),
        _ => false,
    });
    if unmet {
        return Ok(Rows {
            width: plan.select.len(),
            data: Vec::new(),
            tails: None,
            _held: work.ticket(),
        });
    }
    let (checks, _checking) = checks(run, plan, work)?;
    let order = order(run, plan, &rows, &checks);
    let mut level_of = vec![usize::MAX; plan.vars.len()];
    for (level, &var) in order.iter().enumerate() {
        level_of[var] = level;
    }
    let mut kept_indexes: Vec<Arc<Index>> = Vec::new();
    let mut kept_rows: Vec<Arc<Rows>> = Vec::new();
    let mut specs: Vec<Spec> = Vec::new();
    for (at, atom) in plan.atoms.iter().enumerate() {
        specs.push(access_spec(
            run,
            atom,
            at,
            &level_of,
            &rows,
            &mut kept_indexes,
            &mut kept_rows,
            work,
        )?);
    }
    let accesses: Vec<Access> = specs
        .into_iter()
        .map(|spec| spec.access(run, &kept_indexes, &kept_rows))
        .collect();
    let last_selected = plan
        .select
        .iter()
        .map(|&var| level_of[var])
        .max()
        .unwrap_or(0);
    let last_var = order.get(last_selected).copied();
    let tail = last_var.is_some_and(|var| {
        let mut providers = accesses.iter().filter(|access| access.binds(var));
        Some(var) == plan.select.last().copied()
            && last_selected + 1 == order.len()
            && checks[var].is_empty()
            && match (providers.next(), providers.next()) {
                (Some(Access::Walk { source, node, .. }), None) => *node == var && *source != var,
                (Some(Access::Closure { from, to, .. }), None) => from != to,
                _ => false,
            }
    });
    let mut join = Join {
        run,
        plan,
        level_of,
        accesses,
        checks,
        bound: vec![0; plan.vars.len()],
        ranges: Vec::new(),
        last_selected,
        tail,
        out: Vec::new(),
        tails: Vec::new(),
        sets: FxHashMap::default(),
        visited: Vec::new(),
        kept: work.ticket(),
        deduped: 0,
        order,
    };
    join.ranges = join
        .accesses
        .iter()
        .map(|access| match access {
            Access::Table { table, .. } => (0, table.len()),
            _ => (0, 0),
        })
        .collect();
    let mut held = work.ticket();
    if !join.order.is_empty() {
        join.level(0, &mut held, work)?;
    }
    let width = plan.select.len();
    let Join { mut out, tails, .. } = join;
    if tail {
        debug_assert_eq!(out.len(), tails.len() * (width - 1));
        let (data, tails) = sort_tails(width, out, tails, &mut held, work)?;
        return Ok(Rows {
            width,
            data,
            tails: Some(tails),
            _held: held,
        });
    }
    sort_rows(width, &mut out, &mut held, work)?;
    Ok(Rows {
        width,
        data: out,
        tails: None,
        _held: held,
    })
}

/// How to reach one pattern's rows once the variable order is known.
enum Spec {
    Index {
        kept: Option<usize>,
        predicate: usize,
        vars: Vec<usize>,
    },
    Rows {
        kept: usize,
        vars: Vec<usize>,
    },
    Walk {
        walk: usize,
        lists: Arc<WalkLists>,
        source: usize,
        node: usize,
    },
    Closure {
        forward: Option<usize>,
        back: usize,
        predicate: usize,
        from: usize,
        to: usize,
        depth: Option<u32>,
        reflexive: bool,
        sort: VSort,
    },
}

impl Spec {
    fn access<'r>(
        self,
        run: &'r Run,
        indexes: &'r [Arc<Index>],
        rows: &'r [Arc<Rows>],
    ) -> Access<'r> {
        let table_of = |kept: Option<usize>, predicate: usize| match kept {
            Some(at) => Table::Rows(&indexes[at].data, indexes[at].width),
            None => {
                let known = &run.engine.catalog.predicates[predicate];
                match known.id {
                    Some(id) => {
                        let tuples = run.engine.document.define(id).stated();
                        let columns = (0..known.columns.len())
                            .map(|at| tuples.column(at))
                            .collect();
                        Table::Columns(columns, tuples.len())
                    }
                    None => Table::Rows(&[], known.columns.len()),
                }
            }
        };
        match self {
            Spec::Index {
                kept,
                predicate,
                vars,
            } => Access::Table {
                table: table_of(kept, predicate),
                vars,
            },
            Spec::Rows { kept, vars } => Access::Table {
                table: Table::Rows(&rows[kept].data, rows[kept].width),
                vars,
            },
            Spec::Walk {
                walk,
                lists,
                source,
                node,
            } => Access::Walk {
                lists,
                walk,
                source,
                node,
            },
            Spec::Closure {
                forward,
                back,
                predicate,
                from,
                to,
                depth,
                reflexive,
                sort,
            } => Access::Closure {
                table: table_of(forward, predicate),
                back: Table::Rows(&indexes[back].data, indexes[back].width),
                from,
                to,
                depth,
                reflexive,
                below: run.engine.space.below(&sort),
                first: run.engine.space.first(&sort),
            },
        }
    }
}

impl Access<'_> {
    fn binds(&self, var: usize) -> bool {
        match self {
            Access::Table { vars, .. } => vars.contains(&var),
            Access::Walk { source, node, .. } => *source == var || *node == var,
            Access::Closure { from, to, .. } => *from == var || *to == var,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn access_spec(
    run: &Run,
    atom: &Atom,
    at: usize,
    level_of: &[usize],
    evaluated: &[(usize, Arc<Rows>)],
    indexes: &mut Vec<Arc<Index>>,
    kept_rows: &mut Vec<Arc<Rows>>,
    work: &mut Work,
) -> Done<Spec> {
    let engine = run.engine;
    // The columns that name a variable, each variable's first, in the order bound.
    let layout = |slots: &[Option<usize>], graph: Option<usize>| {
        let mut named: Vec<(usize, u32)> = Vec::new();
        let mut equal: Vec<(u32, u32)> = Vec::new();
        for (column, slot) in slots.iter().enumerate() {
            if let Some(var) = slot {
                match named.iter().find(|(known, _)| known == var) {
                    Some(&(_, first)) => equal.push((first, column as u32)),
                    None => named.push((*var, column as u32)),
                }
            }
        }
        if let Some(var) = graph {
            named.push((var, GRAPH));
        }
        named.sort_by_key(|&(var, _)| level_of[var]);
        let vars: Vec<usize> = named.iter().map(|&(var, _)| var).collect();
        let columns: Vec<u32> = named.iter().map(|&(_, column)| column).collect();
        (vars, columns, equal)
    };
    Ok(match atom {
        Atom::Fact {
            predicate,
            slots,
            graph,
        } => {
            let (vars, columns, equal) = layout(slots, *graph);
            let known = &engine.catalog.predicates[*predicate];
            let kept = match natural(known, &columns, &equal) {
                true => None,
                false => {
                    indexes.push(engine.index(*predicate, &columns, &equal, work)?);
                    Some(indexes.len() - 1)
                }
            };
            Spec::Index {
                kept,
                predicate: *predicate,
                vars,
            }
        }
        Atom::Rows { slots, .. } => {
            let rows = &evaluated
                .iter()
                .find(|(atom, _)| *atom == at)
                .expect("evaluated")
                .1;
            let (vars, columns, equal) = layout(slots, None);
            let identity = equal.is_empty() && is_identity(&columns, rows.width);
            let kept = match (identity, &rows.tails) {
                (true, None) => rows.clone(),
                _ => Arc::new(project(rows, &columns, &equal, work)?),
            };
            kept_rows.push(kept);
            Spec::Rows {
                kept: kept_rows.len() - 1,
                vars,
            }
        }
        Atom::Walk { walk, source, node } => Spec::Walk {
            walk: *walk,
            lists: engine.walk_lists(*walk, work)?,
            source: *source,
            node: *node,
        },
        Atom::Closure {
            predicate,
            from,
            to,
            depth,
            reflexive,
        } => {
            let known = &engine.catalog.predicates[*predicate];
            let forward = match natural(known, &[0, 1], &[]) {
                true => None,
                false => {
                    indexes.push(engine.index(*predicate, &[0, 1], &[], work)?);
                    Some(indexes.len() - 1)
                }
            };
            indexes.push(engine.index(*predicate, &[1, 0], &[], work)?);
            Spec::Closure {
                forward,
                back: indexes.len() - 1,
                predicate: *predicate,
                from: *from,
                to: *to,
                depth: *depth,
                reflexive: *reflexive,
                sort: known.columns[0].clone(),
            }
        }
    })
}

/// Rows over `columns` of `rows`, in that order, those with equal terms in each pair of
/// `equal`.
fn project(rows: &Rows, columns: &[u32], equal: &[(u32, u32)], work: &mut Work) -> Done<Rows> {
    let mut held = work.ticket();
    let mut data = Vec::new();
    rows.each(work, &mut |row| {
        if equal
            .iter()
            .all(|&(x, y)| row[x as usize] == row[y as usize])
        {
            held.room(&mut data, columns.len())?;
            data.extend(columns.iter().map(|&column| row[column as usize]));
        }
        Ok(())
    })?;
    sort_rows(columns.len(), &mut data, &mut held, work)?;
    Ok(Rows {
        width: columns.len(),
        data,
        tails: None,
        _held: held,
    })
}

fn checks(run: &Run, plan: &MatchPlan, work: &mut Work) -> Done<(Vec<Vec<Check>>, Ticket)> {
    let mut held = work.ticket();
    let mut checks: Vec<Vec<Check>> = (0..plan.vars.len()).map(|_| Vec::new()).collect();
    for (var, test) in &plan.tests {
        let check = match test {
            TestPlan::Words(arg) => {
                let mut found: Vec<u32> = Vec::new();
                for text in run.values(arg)? {
                    work.one()?;
                    if let Some(word) = run.engine.document.words().find(&text) {
                        held.room(&mut found, 1)?;
                        found.push(word);
                    }
                }
                found.sort_unstable();
                found.dedup();
                Check::Words(found)
            }
            TestPlan::Pred(pred) => {
                let test = pred.resolve(&mut |arg| run.values(arg))?;
                let word = matches!(plan.vars[*var].sort, VSort::Word);
                let below = run.engine.space.below(&plan.vars[*var].sort) as usize;
                work.steps(below / 32 + 1)?;
                held.add(below.div_ceil(64) * 2 * size_of::<u64>())?;
                Check::Pred {
                    test,
                    word,
                    known: vec![0; below.div_ceil(64)],
                    holds: vec![0; below.div_ceil(64)],
                }
            }
        };
        checks[*var].push(check);
    }
    Ok((checks, held))
}

/// The order variables are bound in: tested and small first, each next to those bound,
/// a walk's source before its nodes.
fn order(
    run: &Run,
    plan: &MatchPlan,
    rows: &[(usize, Arc<Rows>)],
    checks: &[Vec<Check>],
) -> Vec<usize> {
    let engine = run.engine;
    let sizes: Vec<f64> = plan
        .atoms
        .iter()
        .enumerate()
        .map(|(at, atom)| match atom {
            Atom::Fact { predicate, .. } => {
                facts(&engine.document, &engine.catalog.predicates[*predicate]) as f64
            }
            Atom::Rows { .. } => rows
                .iter()
                .find(|(atom, _)| *atom == at)
                .map_or(0.0, |(_, rows)| rows.len() as f64),
            Atom::Walk { .. } | Atom::Closure { .. } => engine.space.dependencies as f64,
        })
        .collect();
    let vars_of = |atom: &Atom| -> Vec<usize> {
        match atom {
            Atom::Fact { slots, graph, .. } => {
                slots.iter().flatten().copied().chain(*graph).collect()
            }
            Atom::Rows { slots, .. } => slots.iter().flatten().copied().collect(),
            Atom::Walk { source, node, .. } => vec![*source, *node],
            Atom::Closure { from, to, .. } => vec![*from, *to],
        }
    };
    let used: Vec<bool> = (0..plan.vars.len())
        .map(|var| plan.atoms.iter().any(|atom| vars_of(atom).contains(&var)))
        .collect();
    let mut bound = vec![false; plan.vars.len()];
    let mut order = Vec::new();
    let total = used.iter().filter(|&&used| used).count();
    while order.len() < total {
        let mut best: Option<(bool, f64, bool, usize)> = None;
        for var in 0..plan.vars.len() {
            if bound[var] || !used[var] {
                continue;
            }
            let waits = plan.atoms.iter().any(|atom| {
                matches!(atom, Atom::Walk { source, node, .. } if *node == var && !bound[*source] && *source != var)
            });
            if waits {
                continue;
            }
            let mut connected = false;
            let mut estimate = f64::INFINITY;
            for (at, atom) in plan.atoms.iter().enumerate() {
                let vars = vars_of(atom);
                if !vars.contains(&var) {
                    continue;
                }
                let bound_here = vars
                    .iter()
                    .filter(|&&other| other != var && bound[other])
                    .count();
                connected |= bound_here > 0;
                let size = sizes[at].max(1.0);
                let guess = match atom {
                    Atom::Walk { node, .. } if *node == var => size / 4.0,
                    Atom::Walk { .. } => engine.space.groups.max(1) as f64,
                    Atom::Closure { .. } if bound_here > 0 => size / 4.0,
                    Atom::Closure { .. } => size,
                    _ => size / 16f64.powi(bound_here as i32),
                };
                estimate = estimate.min(guess.max(1.0));
            }
            for check in &checks[var] {
                estimate = match check {
                    Check::Words(words) => estimate.min(words.len() as f64),
                    Check::Pred { .. } => estimate / 4.0,
                };
            }
            let rank = (
                !(connected || order.is_empty()),
                estimate,
                !plan.select.contains(&var),
                var,
            );
            if best.as_ref().is_none_or(|known| rank < *known) {
                best = Some(rank);
            }
        }
        let Some((_, _, _, var)) = best else {
            break;
        };
        bound[var] = true;
        order.push(var);
    }
    order
}

impl Join<'_, '_> {
    fn check(&mut self, var: usize, term: u32, work: &mut Work) -> Done<bool> {
        let engine = self.run.engine;
        for check in &mut self.checks[var] {
            let holds = match check {
                Check::Words(words) => words.binary_search(&term).is_ok(),
                Check::Pred {
                    test,
                    word,
                    known,
                    holds,
                } => {
                    let at = term as usize;
                    if !has_bit(known, at) {
                        set_bit(known, at);
                        let value = match word {
                            true => Value::Text(engine.document.words().get(term)),
                            false => engine.document.values().get(engine.space.value(term)),
                        };
                        let held = self::holds(test, Some(value), work)?;
                        if held {
                            set_bit(holds, at);
                        }
                    }
                    has_bit(holds, at)
                }
            };
            if !holds {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether `term` reaches itself through each closure from `var` to `var`.
    fn onto_itself(&mut self, var: usize, term: u32, work: &mut Work) -> Done<bool> {
        for atom in 0..self.accesses.len() {
            let Access::Closure {
                table,
                from,
                to,
                depth,
                reflexive,
                below,
                first,
                ..
            } = &self.accesses[atom]
            else {
                continue;
            };
            if *from != var || *to != var {
                continue;
            }
            let set = match self.sets.get(&(atom, term)) {
                Some(set) => set.clone(),
                None => {
                    let reach = Reach {
                        depth: *depth,
                        reflexive: *reflexive,
                        below: *below,
                        first: *first,
                    };
                    let set = closure(table, term, reach, &mut self.visited, &mut self.kept, work)?;
                    self.kept.room(&mut self.sets, 1)?;
                    self.sets.insert((atom, term), set.clone());
                    set
                }
            };
            if !set.contains(term) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn set(&mut self, atom: usize, var: usize, work: &mut Work) -> Done<Option<HybridSet>> {
        let bound = &self.bound;
        Ok(match &self.accesses[atom] {
            Access::Walk {
                lists,
                walk,
                source,
                node,
            } if *node == var => {
                let term = bound[*source];
                if let Some(set) = self.sets.get(&(atom, term)) {
                    return Ok(Some(set.clone()));
                }
                let set = match lists.source_position(term) {
                    Some(position) => {
                        let reading = self.run.engine.reading(*walk, lists, position, work)?;
                        self.run.read(lists, position)?;
                        for &node in &reading.flagged {
                            self.run.read(lists, node)?;
                        }
                        reading.set.clone()
                    }
                    None => HybridSet::below([], lists.nodes, work)?,
                };
                self.kept.room(&mut self.sets, 1)?;
                self.sets.insert((atom, term), set.clone());
                Some(set)
            }
            Access::Closure {
                table,
                back,
                from,
                to,
                depth,
                reflexive,
                below,
                first,
            } => {
                let (start, table) = match (var == *to, var == *from) {
                    (true, _) if self.level_of[*from] < self.level_of[*to] => (bound[*from], table),
                    (_, true) if self.level_of[*to] < self.level_of[*from] => (bound[*to], back),
                    _ => return Ok(None),
                };
                if let Some(set) = self.sets.get(&(atom, start)) {
                    return Ok(Some(set.clone()));
                }
                let reach = Reach {
                    depth: *depth,
                    reflexive: *reflexive,
                    below: *below,
                    first: *first,
                };
                let set = closure(table, start, reach, &mut self.visited, &mut self.kept, work)?;
                self.kept.room(&mut self.sets, 1)?;
                self.sets.insert((atom, start), set.clone());
                Some(set)
            }
            _ => None,
        })
    }

    fn level(&mut self, level: usize, held: &mut Ticket, work: &mut Work) -> Done<bool> {
        if level == self.order.len() {
            return Ok(true);
        }
        let var = self.order[level];
        let existential = level > self.last_selected;
        let mut sets: Vec<HybridSet> = Vec::new();
        let mut tables: Vec<(usize, usize)> = Vec::new();
        for atom in 0..self.accesses.len() {
            match &self.accesses[atom] {
                Access::Table { vars, .. } => {
                    if let Some(column) = vars.iter().position(|&known| known == var) {
                        tables.push((atom, column));
                    }
                }
                _ => {
                    if self.accesses[atom].binds(var)
                        && let Some(set) = self.set(atom, var, work)?
                    {
                        sets.push(set);
                    }
                }
            }
        }
        if self.tail && level == self.order.len() - 1 && tables.is_empty() && sets.len() == 1 {
            let set = sets.pop().expect("one set");
            if set.is_empty() {
                return Ok(false);
            }
            let prefix: Vec<u32> = self.plan.select[..self.plan.select.len() - 1]
                .iter()
                .map(|&var| self.bound[var])
                .collect();
            held.room(&mut self.out, prefix.len())?;
            self.out.extend_from_slice(&prefix);
            held.room(&mut self.tails, 1)?;
            self.tails.push(set);
            work.one()?;
            return Ok(true);
        }
        let driver = self.driver(var, &tables, &sets);
        let mut found = false;
        let mut each = |join: &mut Self, term: u32, work: &mut Work| -> Done<bool> {
            work.one()?;
            for set in &sets {
                if !set.contains(term) {
                    return Ok(false);
                }
            }
            if !join.check(var, term, work)? || !join.onto_itself(var, term, work)? {
                return Ok(false);
            }
            let saved: Vec<(usize, usize)> =
                tables.iter().map(|&(atom, _)| join.ranges[atom]).collect();
            let mut empty = false;
            for &(atom, column) in &tables {
                let (from, to) = join.ranges[atom];
                let Access::Table { table, .. } = &join.accesses[atom] else {
                    unreachable!("a table");
                };
                let rows = table.range(from, to, column, term);
                let (low, high) = (rows.start, rows.end);
                if low == high {
                    empty = true;
                    break;
                }
                join.ranges[atom] = (low, high);
            }
            let mut kept = false;
            if !empty {
                join.bound[var] = term;
                if level == join.last_selected {
                    if join.level(level + 1, held, work)? {
                        let width = join.plan.select.len();
                        held.room(&mut join.out, width)?;
                        let bound = &join.bound;
                        join.out
                            .extend(join.plan.select.iter().map(|&var| bound[var]));
                        // Rows repeat where a variable bound before is not selected: dedupe as
                        // they double, so they stay near the answer's size.
                        if join.out.len() >= 2 * join.deduped.max(DEDUPE_FROM) {
                            sort_rows(width, &mut join.out, held, work)?;
                            join.deduped = join.out.len();
                        }
                        kept = true;
                    }
                } else {
                    kept = join.level(level + 1, held, work)?;
                }
            }
            for (&(atom, _), range) in tables.iter().zip(saved) {
                join.ranges[atom] = range;
            }
            Ok(kept)
        };
        match driver {
            Driver::Range {
                atom,
                column,
                from,
                to,
            } => {
                let mut row = from;
                while row < to {
                    let term = {
                        let Access::Table { table, .. } = &self.accesses[atom] else {
                            unreachable!("a table");
                        };
                        table.get(row, column)
                    };
                    found |= each(self, term, work)?;
                    if found && existential {
                        return Ok(true);
                    }
                    let Access::Table { table, .. } = &self.accesses[atom] else {
                        unreachable!("a table");
                    };
                    row = match term {
                        u32::MAX => to,
                        _ => table.seek(row, to, column, term + 1),
                    };
                }
            }
            Driver::Set(set) => {
                for term in set.iter() {
                    found |= each(self, term, work)?;
                    if found && existential {
                        return Ok(true);
                    }
                }
            }
            Driver::Words(check) => {
                let mut at = 0;
                while let Check::Words(words) = &self.checks[var][check]
                    && let Some(&term) = words.get(at)
                {
                    found |= each(self, term, work)?;
                    if found && existential {
                        return Ok(true);
                    }
                    at += 1;
                }
            }
            Driver::Every(first, below) => {
                for term in first..below {
                    found |= each(self, term, work)?;
                    if found && existential {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(found)
    }

    fn driver(&self, var: usize, tables: &[(usize, usize)], sets: &[HybridSet]) -> Driver {
        let mut best: Option<(usize, Driver)> = None;
        let offer = |size: usize, driver: Driver, best: &mut Option<(usize, Driver)>| {
            if best.as_ref().is_none_or(|(known, _)| size < *known) {
                *best = Some((size, driver));
            }
        };
        for &(atom, column) in tables {
            let (from, to) = self.ranges[atom];
            offer(
                to - from,
                Driver::Range {
                    atom,
                    column,
                    from,
                    to,
                },
                &mut best,
            );
        }
        for set in sets {
            offer(set.len() as usize, Driver::Set(set.clone()), &mut best);
        }
        for (at, check) in self.checks[var].iter().enumerate() {
            if let Check::Words(words) = check {
                offer(words.len(), Driver::Words(at), &mut best);
            }
        }
        match best {
            Some((_, driver)) => driver,
            None => {
                let sort = &self.plan.vars[var].sort;
                let space = &self.run.engine.space;
                let walk_from = self.accesses.iter().find_map(|access| match access {
                    Access::Walk { lists, source, .. } if *source == var => Some(lists),
                    _ => None,
                });
                match walk_from {
                    Some(lists) => {
                        let base = lists.source_term(lists.nodes as i32);
                        Driver::Every(base, base + lists.sources)
                    }
                    None => Driver::Every(space.first(sort), space.below(sort)),
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Reach {
    depth: Option<u32>,
    reflexive: bool,
    below: u32,
    first: u32,
}

/// The terms reached from `start` by 1 to `depth` rows of `table` (0 to `depth` with
/// `reflexive`), each visited once; `visited` is clear before and after.
fn closure(
    table: &Table,
    start: u32,
    reach: Reach,
    visited: &mut Vec<u64>,
    kept: &mut Ticket,
    work: &mut Work,
) -> Done<HybridSet> {
    let Reach {
        depth,
        reflexive,
        below,
        first,
    } = reach;
    let words = (below.saturating_sub(first) as usize).div_ceil(64);
    if visited.len() < words {
        work.steps(words - visited.len())?;
        kept.room(visited, words - visited.len())?;
        visited.resize(words, 0);
    }
    let mut held = work.ticket();
    let mut found: Vec<u32> = Vec::new();
    let mut frontier = vec![start];
    let mut steps = 0;
    if reflexive && start >= first && start < below {
        set_bit(visited, (start - first) as usize);
        found.push(start);
    }
    let reached = (|| -> Done<()> {
        while !frontier.is_empty() && depth.is_none_or(|depth| steps < depth) {
            steps += 1;
            let mut next = Vec::new();
            for &node in &frontier {
                let rows = table.range(0, table.len(), 0, node);
                work.steps(rows.len() + 1)?;
                for row in rows {
                    let child = table.get(row, 1);
                    if child < first || child >= below {
                        continue;
                    }
                    let at = (child - first) as usize;
                    if !has_bit(visited, at) {
                        set_bit(visited, at);
                        held.room(&mut found, 1)?;
                        found.push(child);
                        held.room(&mut next, 1)?;
                        next.push(child);
                    }
                }
            }
            frontier = next;
        }
        Ok(())
    })();
    for &term in &found {
        let at = (term - first) as usize;
        visited[at / 64] &= !(1 << (at % 64));
    }
    reached?;
    HybridSet::below(found, below, work)
}

fn equal(value: &Value<'_>, json: &serde_json::Value) -> bool {
    use serde_json::Value as Json;
    match (value, json) {
        (Value::Null, Json::Null) => true,
        (Value::Bool(x), Json::Bool(y)) => x == y,
        (Value::Number(x), Json::Number(y)) => y.as_f64() == x.parse().ok(),
        (Value::Text(x), Json::String(y)) => x == y,
        (Value::List(list), Json::Array(items)) => {
            list.len() == items.len() && list.iter().zip(items).all(|(x, y)| equal(&x, y))
        }
        (Value::Object(object), Json::Object(members)) => {
            object.iter().count() == members.len()
                && members.iter().all(|(name, member)| {
                    object.get(name).is_some_and(|value| equal(&value, member))
                })
        }
        _ => false,
    }
}

fn holds(test: &Resolved, value: Option<Value<'_>>, work: &mut Work) -> Done<bool> {
    work.one()?;
    let Some(value) = value else {
        return Ok(false);
    };
    Ok(match test {
        Resolved::Eq(wanted) => equal(&value, wanted),
        Resolved::In(wanted) => wanted.iter().any(|wanted| equal(&value, wanted)),
        Resolved::Cmp(op, bound) => {
            matches!(value, Value::Number(text) if text.parse().is_ok_and(|number| order_holds(*op, number, *bound)))
        }
        Resolved::Glob(globs) => match value {
            Value::Text(text) => {
                let mut found = false;
                for glob in globs {
                    work.steps(1 + glob.len() * text.len() / 8)?;
                    if glob_matches(glob, text) {
                        found = true;
                        break;
                    }
                }
                found
            }
            _ => false,
        },
        Resolved::Field(name, test) => match value {
            Value::Object(object) => holds(test, object.get(name), work)?,
            _ => false,
        },
        Resolved::Any(test) => match value {
            Value::List(list) => {
                let mut found = false;
                for item in list.iter() {
                    if holds(test, Some(item), work)? {
                        found = true;
                        break;
                    }
                }
                found
            }
            _ => false,
        },
        Resolved::And(tests) => {
            for test in tests {
                if !holds(test, Some(value), work)? {
                    return Ok(false);
                }
            }
            true
        }
        Resolved::Or(tests) => {
            for test in tests {
                if holds(test, Some(value), work)? {
                    return Ok(true);
                }
            }
            false
        }
        Resolved::Not(test) => !holds(test, Some(value), work)?,
        Resolved::Exists => true,
    })
}

fn order_holds(op: Order, x: f64, y: f64) -> bool {
    match op {
        Order::Below => x < y,
        Order::AtMost => x <= y,
        Order::Above => x > y,
        Order::AtLeast => x >= y,
    }
}
