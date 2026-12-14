use std::cell::RefCell;
use std::sync::Arc;

use rustc_hash::FxHashSet;

use crate::query::engine::{Params, arg_values};
use crate::query::facts::engine::FactEngine;
use crate::query::facts::join::{matched, narrowed};
use crate::query::facts::paths;
use crate::query::facts::plan::{Bound, PathsNode, PathsPlan, RowsNode, RowsPlan, VSort};
use crate::query::facts::rows::{Rows, set_operation};
use crate::query::facts::stream::Flagged;
use crate::query::facts::walk::WalkLists;
use crate::query::node::Arg;
use crate::util::hybrid::HybridSet;
use crate::work::{Done, Rule, Ticket, Work, query_error};

/// A `paths` with its operands evaluated.
pub struct PathsValue {
    pub walk: usize,
    pub partition: Vec<VSort>,
    pub sources: Arc<Rows>,
    pub targets: Arc<Rows>,
    pub within: Option<Arc<Rows>>,
}

#[derive(Clone)]
pub enum Slot {
    Rows(Arc<Rows>),
    Paths(Arc<PathsValue>),
}

/// One run of a query: its engine, params, and what its `let`s bind.
pub struct Run<'e> {
    pub engine: &'e FactEngine,
    pub params: &'e Params,
    pub slots: RefCell<Vec<Option<Slot>>>,
    // Terms whose lists the run read and that may hide more, those that do, and their charge.
    caveat: RefCell<(FxHashSet<Flag>, FxHashSet<Flag>, Ticket)>,
}

// Whether a term is a group, then its number.
type Flag = (bool, u32);

impl<'e> Run<'e> {
    pub fn new(engine: &'e FactEngine, params: &'e Params, slots: usize, work: &Work) -> Run<'e> {
        Run {
            engine,
            params,
            slots: RefCell::new(vec![None; slots]),
            caveat: RefCell::new((FxHashSet::default(), FxHashSet::default(), work.ticket())),
        }
    }

    /// Adds a node of `lists`' walk to the caveat where it may hide more.
    pub fn read(&self, lists: &WalkLists, position: i32) -> Done<()> {
        if !lists.unresolved(position) {
            return Ok(());
        }
        let node = match position < lists.nodes as i32 {
            true => (false, lists.term(position)),
            false => (true, lists.term(position) - self.engine.space.dependencies),
        };
        let (unresolved, incomplete, held) = &mut *self.caveat.borrow_mut();
        let set = match lists.incomplete(position) {
            true => incomplete,
            false => unresolved,
        };
        held.room(set, 1)?;
        set.insert(node);
        Ok(())
    }

    /// The unresolved terms the run read, then the incomplete.
    pub fn caveat(&self) -> (Flagged, Flagged) {
        let caveat = self.caveat.borrow();
        let incomplete = Flagged::of(caveat.1.iter().copied());
        let unresolved = Flagged::of(
            caveat
                .0
                .iter()
                .copied()
                .filter(|term| !caveat.1.contains(term)),
        );
        (unresolved, incomplete)
    }

    pub fn values(&self, arg: &Arg) -> Done<Vec<String>> {
        arg_values(self.params, arg)
    }

    pub fn keep(&self, slot: usize, value: Slot) {
        self.slots.borrow_mut()[slot] = Some(value);
    }

    fn slot(&self, slot: usize) -> Done<Slot> {
        match &self.slots.borrow()[slot] {
            Some(value) => Ok(value.clone()),
            None => query_error(Rule::Ref, "A ref read before its let".into()),
        }
    }

    pub fn bind(&self, slot: usize, value: &Bound, work: &mut Work) -> Done<()> {
        let value = match value {
            Bound::Rows(rows) => Slot::Rows(self.rows(rows, work)?),
            Bound::Paths(paths) => Slot::Paths(self.paths(paths, work)?),
        };
        self.keep(slot, value);
        Ok(())
    }

    pub fn rows(&self, plan: &RowsPlan, work: &mut Work) -> Done<Arc<Rows>> {
        let engine = self.engine;
        let rows = match &plan.node {
            RowsNode::Match(plan) => matched(self, plan, work)?,
            RowsNode::Terms(sort) => {
                let (first, below) = (engine.space.first(sort), engine.space.below(sort));
                let set = HybridSet::below(first..below, below, work)?;
                let mut held = work.ticket();
                held.add(size_of::<HybridSet>())?;
                Rows {
                    width: 1,
                    data: Vec::new(),
                    tails: Some(vec![set]),
                    _held: held,
                }
            }
            RowsNode::Graphs => {
                let graphs = engine.space.graphs() as u32;
                work.steps(graphs as usize)?;
                let mut held = work.ticket();
                held.add(graphs as usize * size_of::<u32>())?;
                Rows {
                    width: 1,
                    data: (0..graphs).collect(),
                    tails: None,
                    _held: held,
                }
            }
            RowsNode::Sources(input) => {
                let paths = self.paths(input, work)?;
                paths::sources(self, &paths, work)?
            }
            RowsNode::Reach {
                packages,
                depth,
                within,
                dependents,
            } => {
                let packages = self.rows(packages, work)?;
                let within = within
                    .as_ref()
                    .map(|within| self.rows(within, work))
                    .transpose()?;
                paths::reach(
                    self,
                    &packages,
                    *depth,
                    within.as_deref(),
                    *dependents,
                    work,
                )?
            }
            RowsNode::IntroducedBy(packages) => {
                let packages = self.rows(packages, work)?;
                paths::introduced(self, &packages, work)?
            }
            RowsNode::Set {
                operation,
                left,
                right,
            } => {
                let left = self.rows(left, work)?;
                let right = self.rows(right, work)?;
                let below = plan.sorts.last().map_or(0, |sort| engine.space.below(sort));
                set_operation(*operation, &left, &right, below, work)?
            }
            RowsNode::Let { slot, value, body } => {
                self.bind(*slot, value, work)?;
                return self.rows(body, work);
            }
            RowsNode::Narrow(input) => {
                let rows = self.rows(input, work)?;
                narrowed(self, &rows, &input.sorts, &plan.sorts, work)?
            }
            RowsNode::Ref(slot) => match self.slot(*slot)? {
                Slot::Rows(rows) => return Ok(rows),
                Slot::Paths(_) => {
                    return query_error(Rule::Sort, "A ref to paths read as rows".into());
                }
            },
        };
        Ok(Arc::new(rows))
    }

    pub fn paths(&self, plan: &PathsPlan, work: &mut Work) -> Done<Arc<PathsValue>> {
        match &plan.node {
            PathsNode::Paths {
                sources,
                targets,
                within,
            } => Ok(Arc::new(PathsValue {
                walk: plan.walk,
                partition: plan.partition.clone(),
                sources: self.rows(sources, work)?,
                targets: self.rows(targets, work)?,
                within: within
                    .as_ref()
                    .map(|within| self.rows(within, work))
                    .transpose()?,
            })),
            PathsNode::Let { slot, value, body } => {
                self.bind(*slot, value, work)?;
                self.paths(body, work)
            }
            PathsNode::Ref(slot) => match self.slot(*slot)? {
                Slot::Paths(paths) => Ok(paths),
                Slot::Rows(_) => query_error(Rule::Sort, "A ref to rows read as paths".into()),
            },
        }
    }
}
