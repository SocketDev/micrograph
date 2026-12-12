use std::cell::RefCell;
use std::sync::Arc;

use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};

use crate::query::model::{Contexts, Entering, Keyed, Model};
use crate::query::subjects::{charge_sort, sorted_unique};
use crate::util::bytes::{HeapBytes, table_bytes, table_bytes_for};
use crate::work::{Done, Ticket, Work};

/// The nodes a reading keeps states of: every path an answer reads lies among them.
pub struct Within {
    parts: Parts,
    nodes: Index,
    count: usize,
    shadows: RefCell<Shadows>,
    held: RefCell<Ticket>,
}

#[derive(Default)]
struct Shadows {
    of_context: FxMap<usize, Arc<Shade>>,
    of_keys: FxMap<Vec<i32>, Arc<Shade>>,
}

// Each node's index here: looked up when few, listed by node when many.
enum Index {
    Few(FxMap<i32, u32>),
    Many(Vec<u32>),
}

const ABSENT: u32 = u32::MAX;

impl Index {
    fn get(&self, node: i32) -> Option<u32> {
        match self {
            Index::Few(nodes) => nodes.get(&node).copied(),
            Index::Many(nodes) => usize::try_from(node)
                .ok()
                .and_then(|node| nodes.get(node))
                .copied()
                .filter(|&at| at != ABSENT),
        }
    }

    fn each(&self) -> Box<dyn Iterator<Item = i32> + '_> {
        match self {
            Index::Few(nodes) => Box::new(nodes.keys().copied()),
            Index::Many(nodes) => {
                Box::new((0..nodes.len() as i32).filter(|&node| nodes[node as usize] != ABSENT))
            }
        }
    }
}

/// Nodes here, by their index here: as bits, or ascending where that is smaller.
pub enum Shade {
    Bits(Vec<u64>),
    Sorted(Vec<u32>),
}

struct Parts {
    reverse: Arc<Keyed>,
    contexts: Arc<Contexts>,
    listers: Arc<Keyed>,
    entering: Arc<Entering>,
}

// Each edge some reading of the walk may have into or out of a node: a step, a step a
// context rewrites, and, when `crossing`, a crossing into each root of each source it enters.
struct Edges<'a> {
    model: &'a Model,
    parts: &'a Parts,
    crossing: bool,
}

impl Edges<'_> {
    fn toward(&self, node: i32, work: &mut Work, add: &mut dyn FnMut(i32) -> Done<()>) -> Done<()> {
        let parts = self.parts;
        let mut from = |at: i32, work: &mut Work| {
            let sources = parts.reverse.of(at);
            work.steps(sources.len() + 1)?;
            sources.iter().try_for_each(|&source| add(source))
        };
        from(node, work)?;
        for rewritten in parts.contexts.rewritten_into(node) {
            from(rewritten, work)?;
        }
        if !self.crossing {
            return Ok(());
        }
        for &source in parts.listers.of(node) {
            for &member in parts.entering.owners.of(source) {
                let crossings = parts.entering.by_into.of(member);
                work.steps(crossings.len() + 1)?;
                crossings.iter().try_for_each(|&crossing| add(crossing))?;
            }
        }
        Ok(())
    }

    fn onward(&self, node: i32, work: &mut Work, add: &mut dyn FnMut(i32) -> Done<()>) -> Done<()> {
        let model = self.model;
        let children = model.step(node);
        work.steps(children.len() + 1)?;
        for &child in children {
            add(child)?;
            for to in self.parts.contexts.rewrites_of(child) {
                work.one()?;
                add(to)?;
            }
        }
        if !self.crossing || !model.crossing(node) {
            return Ok(());
        }
        for &source in model.enter(model.subject_of(node)) {
            let roots = model.roots(source);
            work.steps(roots.len() + 1)?;
            roots.iter().try_for_each(|&root| add(root))?;
        }
        Ok(())
    }
}

impl Within {
    /// The nodes with a path to a target in some reading of the walk, crossed when `crossing`,
    /// and when `onward` every node a target reaches likewise.
    pub fn new(
        model: &Model,
        targets: &[i32],
        (crossing, onward): (bool, bool),
        work: &mut Work,
    ) -> Done<Within> {
        let parts = Parts {
            reverse: model.reverse(work)?,
            contexts: model.contexts(work)?,
            listers: model.listers(work)?,
            entering: model.entering(work)?,
        };
        let mut within = Within {
            parts,
            nodes: Index::Few(FxMap::default()),
            count: 0,
            shadows: RefCell::default(),
            held: RefCell::new(work.ticket()),
        };
        let edges = Edges {
            model,
            parts: &within.parts,
            crossing,
        };
        let mut held = within.held.borrow_mut();
        let mut found = closure(targets, &mut held, work, |node, work, add| {
            edges.toward(node, work, add)
        })?;
        if onward {
            let below = closure(targets, &mut held, work, |node, work, add| {
                edges.onward(node, work, add)
            })?;
            held.room(&mut found, below.len())?;
            work.steps(below.len())?;
            let below_bytes = table_bytes::<i32>(below.capacity());
            found.extend(below);
            held.release(below_bytes);
        }
        drop(held);
        within.index(model, found, work)?;
        Ok(within)
    }

    // Numbers the nodes, whose set `held` counts until then.
    fn index(&mut self, model: &Model, found: FxSet<i32>, work: &mut Work) -> Done<()> {
        let held = self.held.get_mut();
        let found_bytes = table_bytes::<i32>(found.capacity());
        self.count = found.len();
        let numbered = found
            .into_iter()
            .enumerate()
            .map(|(at, node)| (node, at as u32));
        if table_bytes_for::<(i32, u32)>(self.count) < model.size * size_of::<u32>() {
            let mut nodes = FxMap::default();
            held.room(&mut nodes, self.count)?;
            work.steps(self.count)?;
            nodes.extend(numbered);
            self.nodes = Index::Few(nodes);
        } else {
            held.add(model.size * size_of::<u32>())?;
            work.steps(model.size + self.count)?;
            let mut nodes = vec![ABSENT; model.size];
            for (node, at) in numbered {
                nodes[node as usize] = at;
            }
            self.nodes = Index::Many(nodes);
        }
        held.release(found_bytes);
        Ok(())
    }

    pub fn has(&self, node: i32) -> bool {
        self.nodes.get(node).is_some()
    }

    pub fn shades(&self, shade: &Shade, node: i32) -> bool {
        self.nodes.get(node).is_some_and(|at| match shade {
            Shade::Bits(bits) => is_set(bits, at),
            Shade::Sorted(sorted) => sorted.binary_search(&at).is_ok(),
        })
    }

    /// The sources among `sources`, ascending, that walk a root kept here: a source of the
    /// walk's `from` its own, one of its `into` those it enters.
    pub fn sources(&self, sources: &[i32], work: &mut Work) -> Done<Vec<i32>> {
        let listed = |source: &i32| sources.binary_search(source).is_ok();
        let mut found = Vec::new();
        let mut held = self.held.borrow_mut();
        for node in self.nodes.each() {
            let walked = self.parts.listers.of(node);
            work.steps(walked.len() + 1)?;
            for &source in walked {
                if listed(&source) {
                    held.room(&mut found, 1)?;
                    found.push(source);
                }
                let entering = self.parts.entering.owners.of(source);
                work.steps(entering.len())?;
                for member in entering.iter().filter(|member| listed(member)) {
                    held.room(&mut found, 1)?;
                    found.push(*member);
                }
            }
        }
        charge_sort(found.len(), work)?;
        Ok(sorted_unique(found))
    }

    /// The nodes here that reach, by steps between nodes here, a node with a step into one
    /// the context rewrites where that node or what it is rewritten to is here. Outside them
    /// a context's reading keeps the same paths here as the reading without rewrites.
    pub fn shadow(&self, context: usize, work: &mut Work) -> Done<Arc<Shade>> {
        if let Some(known) = self.shadows.borrow().of_context.get(&context) {
            return Ok(known.clone());
        }
        let mut keys = Vec::new();
        let mut held = self.held.borrow_mut();
        if let Some(replace) = self.parts.contexts.replace.get(context) {
            work.steps(replace.pairs().len())?;
            for &(from, to) in replace.pairs() {
                if self.has(from) || self.has(to) {
                    held.room(&mut keys, 1)?;
                    keys.push(from);
                }
            }
        }
        let known = self.shadows.borrow().of_keys.get(&keys).cloned();
        let found = match known {
            Some(known) => {
                held.release(keys.heap_bytes());
                known
            }
            None => {
                let found = self.above(&keys, &mut held, work)?;
                let mut shadows = self.shadows.borrow_mut();
                held.room(&mut shadows.of_keys, 1)?;
                shadows.of_keys.insert(keys, found.clone());
                found
            }
        };
        let mut shadows = self.shadows.borrow_mut();
        held.room(&mut shadows.of_context, 1)?;
        shadows.of_context.insert(context, found.clone());
        Ok(found)
    }

    fn above(&self, keys: &[i32], held: &mut Ticket, work: &mut Work) -> Done<Arc<Shade>> {
        let words = self.count.div_ceil(64);
        held.add(words * size_of::<u64>())?;
        work.steps(words)?;
        let mut bits = vec![0u64; words];
        let mut walk = Vec::new();
        let mut walking = held.split(0)?;
        let mut count = 0;
        let mut parents_of =
            |node: i32, bits: &mut Vec<u64>, walk: &mut Vec<i32>, work: &mut Work| {
                let parents = self.parts.reverse.of(node);
                work.steps(parents.len() + 1)?;
                for &parent in parents {
                    if let Some(at) = self.nodes.get(parent)
                        && !is_set(bits, at)
                    {
                        bits[at as usize / 64] |= 1 << (at % 64);
                        count += 1;
                        walking.room(walk, 1)?;
                        walk.push(parent);
                    }
                }
                Ok(())
            };
        for &key in keys {
            parents_of(key, &mut bits, &mut walk, work)?;
        }
        while let Some(node) = walk.pop() {
            parents_of(node, &mut bits, &mut walk, work)?;
        }
        drop((walk, walking));
        if count * size_of::<u32>() >= words * size_of::<u64>() {
            return Ok(Arc::new(Shade::Bits(bits)));
        }
        held.add(count * size_of::<u32>())?;
        work.steps(count)?;
        let mut sorted = Vec::with_capacity(count);
        for (at, &word) in bits.iter().enumerate() {
            let mut word = word;
            while word != 0 {
                sorted.push((at * 64) as u32 + word.trailing_zeros());
                word &= word - 1;
            }
        }
        drop(bits);
        held.release(words * size_of::<u64>());
        Ok(Arc::new(Shade::Sorted(sorted)))
    }
}

fn is_set(bits: &[u64], at: u32) -> bool {
    bits.get(at as usize / 64)
        .is_some_and(|word| word & (1 << (at % 64)) != 0)
}

struct Reached<'a> {
    found: FxSet<i32>,
    walk: Vec<i32>,
    held: &'a mut Ticket,
    scratch: Ticket,
}

impl Reached<'_> {
    fn add(&mut self, node: i32) -> Done<()> {
        if node < 0 || self.found.contains(&node) {
            return Ok(());
        }
        self.held.room(&mut self.found, 1)?;
        self.scratch.room(&mut self.walk, 1)?;
        self.found.insert(node);
        self.walk.push(node);
        Ok(())
    }
}

fn closure(
    starts: &[i32],
    held: &mut Ticket,
    work: &mut Work,
    mut next: impl FnMut(i32, &mut Work, &mut dyn FnMut(i32) -> Done<()>) -> Done<()>,
) -> Done<FxSet<i32>> {
    let scratch = held.split(0)?;
    let mut reached = Reached {
        found: FxSet::default(),
        walk: Vec::new(),
        held,
        scratch,
    };
    work.steps(starts.len())?;
    for &start in starts {
        reached.add(start)?;
    }
    while let Some(node) = reached.walk.pop() {
        next(node, work, &mut |node| reached.add(node))?;
    }
    Ok(reached.found)
}

impl HeapBytes for Within {
    fn heap_bytes(&self) -> usize {
        match &self.nodes {
            Index::Few(nodes) => table_bytes_for::<(i32, u32)>(nodes.len()),
            Index::Many(nodes) => nodes.heap_bytes(),
        }
    }
}
