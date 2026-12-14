use std::ops::Range;
use std::sync::{Arc, Mutex};

use crate::cache::{Cache, Victims, locked};
use crate::graph::records::Records;
use crate::query::facts::walk::FactWalk;
use crate::query::hits::{Components, Replace};
use crate::query::subjects::charge_sort;
use crate::spec::{Spec, Walk};
use crate::util::bytes::{HeapBytes, arc_bytes, table_bytes_for};
use crate::util::hybrid::{Chunk, Chunks, HybridSet};
use crate::util::lists::{Adjacent, Lists, try_for_each_strongly_connected};
use crate::work::{Done, Paced, Ticket, Work, error};
use rustc_hash::{FxHashMap as FxMap, FxHashSet as FxSet};

/// Bytes of `count` lists of `total` targets in all.
fn lists_bytes(count: usize, total: usize) -> usize {
    (count + 1 + total) * size_of::<i32>()
}

/// The lists into each node, counted by `held` from before they are made.
pub fn reverse_of(size: usize, forward: &Lists, held: &mut Ticket, work: &mut Work) -> Done<Lists> {
    let fill_bytes = size * size_of::<i32>();
    let kept = held.bytes() + lists_bytes(size, forward.targets.len());
    held.resize(kept + fill_bytes)?;
    let mut start = vec![0i32; size + 1];
    for &target in &forward.targets {
        work.tick()?;
        if let Some(slot) = usize::try_from(target)
            .ok()
            .and_then(|at| start.get_mut(at + 1))
        {
            *slot += 1;
        }
    }
    for at in 0..size {
        work.tick()?;
        start[at + 1] += start[at];
    }
    let mut fill: Vec<i32> = start[..size].to_vec();
    let mut sources = vec![0i32; forward.targets.len()];
    for from in 0..size.min(forward.count()) {
        work.tick()?;
        for &target in forward.of(from as i32) {
            work.tick()?;
            if let Some(next) = usize::try_from(target).ok().and_then(|at| fill.get_mut(at)) {
                if let Some(slot) = sources.get_mut(*next as usize) {
                    *slot = from as i32;
                }
                *next += 1;
            }
        }
    }
    drop(fill);
    held.shrink(kept);
    Ok(Lists {
        start,
        targets: sources,
    })
}

/// Lists by node, kept only over the span of the nodes that have any.
#[derive(Default)]
pub struct Keyed {
    low: i32,
    lists: Lists,
}

impl Keyed {
    pub fn of(&self, at: i32) -> &[i32] {
        at.checked_sub(self.low).map_or(&[], |at| self.lists.of(at))
    }
}

/// The lists into each node below `size` from those `of` gives each of `sources`, each
/// ascending by source; counted by `held` from before they are made.
fn reverse<'a>(
    sources: Range<i32>,
    size: usize,
    of: impl Fn(i32) -> &'a [i32],
    held: &mut Ticket,
    work: &mut Work,
) -> Done<Keyed> {
    let kept = |target: &&i32| usize::try_from(**target).is_ok_and(|at| at < size);
    let (mut low, mut high, mut total) = (i32::MAX, i32::MIN, 0);
    for source in sources.clone() {
        work.tick()?;
        for &target in of(source).iter().filter(kept) {
            (low, high, total) = (low.min(target), high.max(target), total + 1);
        }
    }
    work.steps(sources.len() + total)?;
    if total == 0 {
        return Ok(Keyed::default());
    }
    let span = (high - low + 1) as usize;
    let fill_bytes = span * size_of::<i32>();
    held.add(lists_bytes(span, total) + fill_bytes)?;
    let mut start = vec![0i32; span + 1];
    for source in sources.clone() {
        work.tick()?;
        for &target in of(source).iter().filter(kept) {
            start[(target - low) as usize + 1] += 1;
        }
    }
    for at in 0..span {
        work.tick()?;
        start[at + 1] += start[at];
    }
    let mut fill: Vec<i32> = start[..span].to_vec();
    let mut targets = vec![0i32; total];
    for source in sources {
        work.tick()?;
        for &target in of(source).iter().filter(kept) {
            let next = &mut fill[(target - low) as usize];
            targets[*next as usize] = source;
            *next += 1;
        }
    }
    drop(fill);
    held.release(fill_bytes);
    Ok(Keyed {
        low,
        lists: Lists { start, targets },
    })
}

/// Strongly connected components, numbered so each comes after those it reaches.
/// `per` steps paid per node and per edge before the walk reads them; the
/// scratch counted by `held` while it lives, and the components after.
pub(crate) fn components_of<E: Adjacent + ?Sized>(
    size: usize,
    edges: &E,
    per: usize,
    held: &mut Ticket,
    work: &mut Work,
) -> Done<Components> {
    let before = held.bytes();
    held.add(2 * size * size_of::<i32>())?;
    let mut of = vec![-1i32; size];
    let mut order = Vec::with_capacity(size);
    let mut start = Vec::new();
    held.room(&mut start, 1)?;
    start.push(0i32);
    let mut paced = Paced { work, held, per };
    try_for_each_strongly_connected(edges, &mut paced, &mut |paced, component| {
        let index = start.len() as i32 - 1;
        for &member in component.iter() {
            of[member as usize] = index;
            order.push(member);
        }
        paced.held.room(&mut start, 1)?;
        start.push(order.len() as i32);
        Ok(())
    })?;
    let components = Components {
        of,
        members: Lists {
            start,
            targets: order,
        },
    };
    held.shrink(before + components.heap_bytes());
    Ok(components)
}

/// The rewrite of a walk source: each `from` read as its `to`, keys in the
/// order a Map built from the pairs would iterate them.
pub struct Context {
    pub pairs: Vec<i32>,
    pub to_keys: Vec<i32>,
    pub from_keys: Vec<i32>,
    pub shadow: usize,
}

fn first_seen(values: impl ExactSizeIterator<Item = i32>) -> Vec<i32> {
    let mut seen = FxSet::with_capacity_and_hasher(values.len(), Default::default());
    let mut kept = Vec::with_capacity(values.len());
    kept.extend(values.filter(|&value| seen.insert(value)));
    kept
}

fn bit(bits: &[u64], at: i32) -> bool {
    usize::try_from(at)
        .ok()
        .and_then(|at| bits.get(at / 64).map(|word| word & (1 << (at % 64)) != 0))
        .unwrap_or(false)
}

/// The rewrites of a walk's sources: the distinct ones, each source's, and the nodes some
/// rewrite reads as another.
pub struct Contexts {
    pub contexts: Vec<Context>,
    // Per source from the first, its context; none when the walk rewrites nothing.
    context_of: Option<(i32, Vec<u32>)>,
    pub replace: Vec<Replace>,
    // Every rewrite some context makes, as (from, to) and as (to, from), ascending.
    rewrite_pairs: Vec<(i32, i32)>,
    rewrite_into: Vec<(i32, i32)>,
    // Bits by node: those some context rewrites.
    is_from: Vec<u64>,
}

impl Contexts {
    pub fn is_from(&self, node: i32) -> bool {
        bit(&self.is_from, node)
    }

    pub fn rewrites_of(&self, from: i32) -> impl Iterator<Item = i32> + '_ {
        keyed_by(&self.rewrite_pairs, from)
    }

    pub fn rewritten_into(&self, to: i32) -> impl Iterator<Item = i32> + '_ {
        keyed_by(&self.rewrite_into, to)
    }

    /// What a context reads `node` as: each node it is replaced by, or itself.
    pub fn rewritten(&self, context: usize, node: i32) -> impl Iterator<Item = i32> + '_ {
        let replaced = self.replace.get(context).map(|replace| replace.get(node));
        let own = replaced.is_none().then_some(node);
        own.into_iter().chain(replaced.into_iter().flatten())
    }
}

/// Sources grouped by context and roots: those of one identity read alike.
pub struct Identities {
    low: i32,
    identity_of: Vec<i32>,
    pub identity_context: Vec<i32>,
    identity_sources: Lists,
    // Per node, the identities whose context rewrites a node into it.
    pub replacing_to: Keyed,
}

impl Identities {
    pub fn identity(&self, source: i32) -> i32 {
        source
            .checked_sub(self.low)
            .and_then(|at| usize::try_from(at).ok())
            .and_then(|at| self.identity_of.get(at))
            .copied()
            .unwrap_or(-1)
    }

    pub fn sources_of(&self, identity: i32) -> &[i32] {
        self.identity_sources.of(identity)
    }

    // Its first source, whose roots are every source's of it.
    pub fn first(&self, identity: i32) -> i32 {
        self.sources_of(identity).first().copied().unwrap_or(-1)
    }
}

// Parts of a model, each built when a run first needs it and kept as its own entry (B6).
type Part<K, T> = Cache<K, Arc<T>>;

/// Per kind and slot, the lists into each node from the nodes of that kind listing it there;
/// shared by the walks, and the parts of walks, that read one slot alike.
#[derive(Default)]
pub struct Reverses(Part<(i32, usize), Keyed>);

impl Reverses {
    pub fn evict(&self, victims: &Victims) {
        self.0.evict(victims);
    }
}

#[derive(Default)]
struct Shadows {
    sets: Cache<usize, HybridSet>,
    chunks: Mutex<Chunks>,
}

/// What a walk reads: a document's records, or its facts.
enum Data {
    Records {
        spec: Arc<Spec>,
        records: Arc<Records>,
        pair_kind: i32,
        // Per form of `N`, and of `from`, whether it carries the walk's `unresolved` or
        // `incomplete` flag.
        flagged: [Vec<bool>; 2],
    },
    Facts(Arc<FactWalk>),
}

/// The parts of a model that depend on its walk's sources alone, shared by the models
/// of one walk that differ in their owners.
#[derive(Default)]
struct Parts {
    contexts: Part<(), Contexts>,
    identities: Part<(), Identities>,
    shadows: Shadows,
}

/// One declared walk of a document, read from its records or facts; what a query needs
/// beyond them is built when it first does.
pub struct Model {
    pub size: usize,
    pub walk: usize,
    data: Data,
    nodes: Range<i32>,
    sources: Range<i32>,
    owners: Range<i32>,
    reverses: Arc<Reverses>,
    owned_by: Part<(), Keyed>,
    parts: Arc<Parts>,
}

pub fn span_of(block: &[i32]) -> Range<i32> {
    match (block.first(), block.last()) {
        (Some(&first), Some(&last)) => first..last + 1,
        _ => 0..0,
    }
}

impl Model {
    /// The model of a walk, its kinds' nodes in `spans` (of `N`, `from` and its owner's).
    pub fn load(
        spec: &Arc<Spec>,
        walk_name: &str,
        records: &Arc<Records>,
        spans: impl Fn(i32) -> Range<i32>,
        reverses: &Arc<Reverses>,
        work: &mut Work,
    ) -> Done<Model> {
        let Some(walk_at) = spec.walks.iter().position(|walk| walk.name == walk_name) else {
            return error(format!("The spec has no walk {walk_name}"));
        };
        let walk = &spec.walks[walk_at];
        let pair_kind = walk.rewrite.map_or(-1, |rewrite| {
            spec.kind(walk.from)
                .and_then(|kind| kind.forms.get(kind.default_form))
                .and_then(|form| form.slots.get(rewrite.slot))
                .map_or(-1, |slot| slot.target_kind)
        });
        let flagged = [walk.node, walk.from].map(|kind| {
            let forms = spec.kind(kind).map_or(0, |kind| kind.forms.len());
            let set = |form: usize, flag: Option<crate::spec::WalkFlag>| {
                flag.and_then(|flag| flag.of(walk, kind))
                    .is_some_and(|flag| spec.form_has(kind, form, flag))
            };
            (0..forms)
                .map(|form| set(form, walk.unresolved) || set(form, walk.incomplete))
                .collect::<Vec<bool>>()
        });
        work.steps(flagged.iter().map(Vec::len).sum::<usize>() + 1)?;
        Ok(Model {
            size: records.size,
            walk: walk_at,
            nodes: spans(walk.node),
            sources: spans(walk.from),
            owners: walk.owner.map_or(0..0, |owner| spans(owner.kind)),
            data: Data::Records {
                spec: spec.clone(),
                records: records.clone(),
                pair_kind,
                flagged,
            },
            reverses: reverses.clone(),
            owned_by: Part::default(),
            parts: Arc::default(),
        })
    }

    /// The model of a walk over facts: its nodes, then its sources, then its owners.
    pub fn of_facts(walk: Arc<FactWalk>, reverses: &Arc<Reverses>) -> Model {
        let (nodes, sources, owners) = walk.spans();
        Model {
            size: owners.end as usize,
            walk: 0,
            nodes,
            sources,
            owners,
            data: Data::Facts(walk),
            reverses: reverses.clone(),
            owned_by: Part::default(),
            parts: Arc::default(),
        }
    }

    /// This model with other owners, sharing every part its sources alone decide.
    pub fn with_owners(&self, walk: Arc<FactWalk>) -> Model {
        let (_, _, owners) = walk.spans();
        Model {
            size: owners.end as usize,
            walk: self.walk,
            nodes: self.nodes.clone(),
            sources: self.sources.clone(),
            owners,
            data: Data::Facts(walk),
            reverses: self.reverses.clone(),
            owned_by: Part::default(),
            parts: self.parts.clone(),
        }
    }

    #[cfg(feature = "measure")]
    pub fn parts(self) -> Vec<(&'static str, Box<dyn std::any::Any>)> {
        let flagged = match self.data {
            Data::Records { flagged, .. } => flagged,
            Data::Facts(_) => Default::default(),
        };
        let parts = Arc::try_unwrap(self.parts).ok().unwrap_or_default();
        vec![
            ("model.flagged", Box::new(flagged)),
            ("model.owned_by", Box::new(self.owned_by)),
            ("model.identities", Box::new(parts.identities)),
            ("model.shadows", Box::new(parts.shadows)),
            ("model.contexts", Box::new(parts.contexts)),
        ]
    }

    pub fn walk_of(&self) -> &Walk {
        match &self.data {
            Data::Records { spec, .. } => &spec.walks[self.walk],
            Data::Facts(walk) => walk.walk(),
        }
    }

    pub fn nodes(&self) -> Range<i32> {
        self.nodes.clone()
    }

    pub fn kind(&self, at: i32) -> i32 {
        match &self.data {
            Data::Records { records, .. } => records.kind_of(at),
            Data::Facts(walk) => walk.kind(at),
        }
    }

    pub fn is_source(&self, at: i32) -> bool {
        let from = self.walk_of().from;
        from >= 0 && self.kind(at) == from
    }

    fn slot(&self, kind: i32, at: i32, slot: usize) -> &[i32] {
        match &self.data {
            Data::Records { records, .. } if kind >= 0 && records.kind_of(at) == kind => {
                records.list(at, slot)
            }
            Data::Records { .. } => &[],
            Data::Facts(walk) => walk.list(kind, at, slot),
        }
    }

    pub fn step(&self, at: i32) -> &[i32] {
        let walk = self.walk_of();
        self.slot(walk.node, at, walk.step)
    }

    pub fn roots(&self, at: i32) -> &[i32] {
        let walk = self.walk_of();
        self.slot(walk.from, at, walk.roots)
    }

    pub fn rewrites(&self, at: i32) -> &[i32] {
        let walk = self.walk_of();
        match walk.rewrite {
            Some(rewrite) => self.slot(walk.from, at, rewrite.slot),
            None => &[],
        }
    }

    /// The `from` and `to` of a rewrite pair, each -1 where it names none.
    pub fn pair(&self, at: i32) -> (i32, i32) {
        let Some(rewrite) = self.walk_of().rewrite else {
            return (-1, -1);
        };
        let (records, pair_kind) = match &self.data {
            Data::Records {
                records, pair_kind, ..
            } => (records, *pair_kind),
            Data::Facts(walk) => return walk.pair(at),
        };
        let first = |slot| match pair_kind >= 0 && records.kind_of(at) == pair_kind {
            true => records.list(at, slot).first().copied(),
            false => None,
        };
        (
            first(rewrite.from).unwrap_or(-1),
            first(rewrite.to).unwrap_or(-1),
        )
    }

    pub fn unresolved(&self, at: i32) -> bool {
        let (records, flagged) = match &self.data {
            Data::Records {
                records, flagged, ..
            } => (records, flagged),
            Data::Facts(walk) => return walk.unresolved(at),
        };
        let walk = self.walk_of();
        let kind = records.kind_of(at);
        if kind < 0 {
            return false;
        }
        let flags = match kind {
            _ if kind == walk.node => &flagged[0],
            _ if kind == walk.from => &flagged[1],
            _ => return false,
        };
        let form = records.form_of(at).unwrap_or(0);
        flags.get(form).copied().unwrap_or(false)
    }

    pub fn flagged(&self, held: &mut Ticket, work: &mut Work) -> Done<(Vec<i32>, Vec<i32>)> {
        let mut found = (Vec::new(), Vec::new());
        let walk = self.walk_of();
        let any = match &self.data {
            Data::Records { flagged, .. } => flagged.each_ref().map(|flags| flags.contains(&true)),
            Data::Facts(walk) => return walk.lists().flagged(held, work),
        };
        let spans = [
            (walk.node, &self.nodes, &mut found.0),
            (walk.from, &self.sources, &mut found.1),
        ];
        // A source of a walk from `N` is a node of `N`, flagged as one.
        let both = [true, walk.from != walk.node];
        for (((kind, span, list), any), read) in spans.into_iter().zip(any).zip(both) {
            if !read || !any {
                continue;
            }
            work.steps(span.len())?;
            for at in span.clone() {
                work.tick()?;
                if self.kind(at) == kind && self.unresolved(at) {
                    held.room(list, 1)?;
                    list.push(at);
                }
            }
        }
        Ok(found)
    }

    /// The sources an owner stands for, from its own slot.
    pub fn owned(&self, owner: i32) -> &[i32] {
        match (&self.data, self.walk_of().owner) {
            (Data::Facts(walk), _) => walk.owned(owner),
            (_, Some(of)) => self.slot(of.kind, owner, of.sources),
            (_, None) => &[],
        }
    }

    pub fn reverse(&self, work: &mut Work) -> Done<Arc<Keyed>> {
        let walk = self.walk_of();
        self.reversed((walk.node, walk.step), self.nodes.clone(), work)
    }

    pub fn listers(&self, work: &mut Work) -> Done<Arc<Keyed>> {
        let walk = self.walk_of();
        self.reversed((walk.from, walk.roots), self.sources.clone(), work)
    }

    // `span` holds every node of the key's kind.
    fn reversed(&self, key: (i32, usize), span: Range<i32>, work: &mut Work) -> Done<Arc<Keyed>> {
        let (kind, slot) = key;
        self.reverses.0.get(work, &key, |held, work| {
            reverse(span, self.size, |at| self.slot(kind, at, slot), held, work)
        })
    }

    /// Per source, the owners that stand for it.
    pub fn owned_by(&self, work: &mut Work) -> Done<Arc<Keyed>> {
        self.owned_by.get(work, &(), |held, work| {
            reverse(
                self.owners.clone(),
                self.size,
                |at| self.owned(at),
                held,
                work,
            )
        })
    }

    pub fn contexts(&self, work: &mut Work) -> Done<Arc<Contexts>> {
        self.parts
            .contexts
            .get(work, &(), |held, work| self.index_contexts(held, work))
    }

    pub fn identities(&self, work: &mut Work) -> Done<Arc<Identities>> {
        let contexts = self.contexts(work)?;
        self.parts.identities.get(work, &(), |held, work| {
            self.index_identities(&contexts, held, work)
        })
    }

    /// The context of a source of the walk; none for a node that is none.
    pub fn context_of(&self, contexts: &Contexts, source: i32) -> Option<usize> {
        if !self.is_source(source) {
            return None;
        }
        let Some((low, of)) = &contexts.context_of else {
            return Some(0);
        };
        let at = usize::try_from(source - low).ok()?;
        of.get(at).map(|&context| context as usize)
    }

    fn index_contexts(&self, held: &mut Ticket, work: &mut Work) -> Done<Contexts> {
        let mut contexts = Contexts {
            contexts: Vec::new(),
            context_of: None,
            replace: Vec::new(),
            rewrite_pairs: Vec::new(),
            rewrite_into: Vec::new(),
            is_from: Vec::new(),
        };
        held.room(&mut contexts.contexts, 1)?;
        contexts.contexts.push(Context {
            pairs: Vec::new(),
            to_keys: Vec::new(),
            from_keys: Vec::new(),
            shadow: 0,
        });
        if self.walk_of().rewrite.is_some() {
            let mut scratch = work.ticket();
            let span = self.sources.clone();
            held.add(span.len() * size_of::<u32>())?;
            let mut context_of = Vec::with_capacity(span.len());
            let words = self.size.div_ceil(64);
            held.add(words * size_of::<u64>())?;
            contexts.is_from = vec![0; words];
            let mut known: FxMap<Vec<i32>, u32> = FxMap::default();
            scratch.room(&mut known, 1)?;
            known.insert(Vec::new(), 0);
            work.steps(span.len())?;
            for source in span.clone() {
                work.tick()?;
                if !self.is_source(source) {
                    context_of.push(0);
                    continue;
                }
                let rewrites = self.rewrites(source);
                let pairs_bytes = 2 * rewrites.len() * size_of::<i32>();
                work.steps(rewrites.len())?;
                scratch.add(pairs_bytes)?;
                let mut pairs = Vec::with_capacity(2 * rewrites.len());
                for &rewrite in rewrites {
                    let (from, to) = self.pair(rewrite);
                    pairs.extend([from, to]);
                }
                let context = match known.get(&pairs) {
                    Some(&context) => {
                        drop(pairs);
                        scratch.release(pairs_bytes);
                        context
                    }
                    None => {
                        let context = contexts.contexts.len() as u32;
                        for [from, _] in pairs.as_chunks::<2>().0 {
                            if let Ok(at) = usize::try_from(*from)
                                && at < self.size
                            {
                                contexts.is_from[at / 64] |= 1 << (at % 64);
                            }
                        }
                        held.room(&mut contexts.contexts, 1)?;
                        scratch.room(&mut known, 1)?;
                        // The pairs' copy and the keys each side lists, and one side's set of seen keys at a time.
                        let seen = table_bytes_for::<i32>(pairs.len() / 2);
                        held.add(2 * pairs_bytes)?;
                        scratch.add(seen)?;
                        contexts.contexts.push(Context {
                            to_keys: first_seen(
                                pairs.as_chunks::<2>().0.iter().map(|[from, _]| *from),
                            ),
                            from_keys: first_seen(
                                pairs.as_chunks::<2>().0.iter().map(|[_, to]| *to),
                            ),
                            pairs: pairs.clone(),
                            shadow: 0,
                        });
                        scratch.release(seen);
                        known.insert(pairs, context);
                        context
                    }
                };
                context_of.push(context);
            }
            drop(known);
            contexts.context_of = Some((span.start, context_of));
        }
        let pairs = contexts
            .contexts
            .iter()
            .map(|context| context.pairs.len() / 2);
        let replace_bytes = pairs.sum::<usize>() * size_of::<(i32, i32)>();
        held.add(contexts.contexts.len() * size_of::<Replace>() + replace_bytes)?;
        let mut replace = Vec::with_capacity(contexts.contexts.len());
        for context in &contexts.contexts {
            work.tick()?;
            replace.push(match self.data {
                Data::Facts(_) => Replace::every(&context.pairs),
                Data::Records { .. } => Replace::new(&context.pairs),
            });
        }
        contexts.replace = replace;
        let total = contexts.replace.iter().map(|replace| replace.pairs().len());
        let total = total.sum::<usize>();
        work.steps(2 * total)?;
        charge_sort(2 * total, work)?;
        held.add(2 * total * size_of::<(i32, i32)>())?;
        let mut pairs = Vec::with_capacity(total);
        for replace in &contexts.replace {
            pairs.extend_from_slice(replace.pairs());
        }
        pairs.sort_unstable();
        pairs.dedup();
        let mut into: Vec<(i32, i32)> = pairs.iter().map(|&(from, to)| (to, from)).collect();
        into.sort_unstable();
        contexts.rewrite_pairs = pairs;
        contexts.rewrite_into = into;
        let mut scratch = work.ticket();
        let mut shadows: FxMap<Vec<i32>, usize> = FxMap::default();
        for (context, replace) in contexts.contexts.iter_mut().zip(&contexts.replace) {
            let bytes = replace.pairs().len() * size_of::<i32>();
            scratch.add(bytes)?;
            let mut nodes = Vec::with_capacity(replace.pairs().len());
            for node in replace.nodes() {
                work.tick()?;
                nodes.push(node);
            }
            let next = shadows.len();
            context.shadow = match shadows.get(&nodes) {
                Some(&shadow) => {
                    drop(nodes);
                    scratch.release(bytes);
                    shadow
                }
                None => {
                    scratch.room(&mut shadows, 1)?;
                    shadows.insert(nodes, next);
                    next
                }
            };
        }
        Ok(contexts)
    }

    fn index_identities(
        &self,
        contexts: &Contexts,
        held: &mut Ticket,
        work: &mut Work,
    ) -> Done<Identities> {
        let span = self.sources.clone();
        let mut scratch = work.ticket();
        held.add(span.len() * size_of::<i32>())?;
        let mut identity_of = vec![-1; span.len()];
        let mut identity_of_key: FxMap<(usize, &[i32]), usize> = FxMap::default();
        let mut contexts_of: Vec<i32> = Vec::new();
        let mut sources: Vec<Vec<i32>> = Vec::new();
        work.steps(span.len())?;
        for source in span.clone() {
            work.tick()?;
            let Some(context) = self.context_of(contexts, source) else {
                continue;
            };
            let listed = self.roots(source);
            let next = contexts_of.len();
            let identity = match identity_of_key.get(&(context, listed)) {
                Some(&identity) => identity,
                None => {
                    scratch.room(&mut identity_of_key, 1)?;
                    held.room(&mut contexts_of, 1)?;
                    scratch.room(&mut sources, 1)?;
                    identity_of_key.insert((context, listed), next);
                    contexts_of.push(context as i32);
                    sources.push(Vec::new());
                    next
                }
            };
            scratch.room(&mut sources[identity], 1)?;
            sources[identity].push(source);
            identity_of[(source - span.start) as usize] = identity as i32;
        }
        drop(identity_of_key);
        let count = contexts_of.len();
        let identity_sources = lists_of(count, |at| Some(&sources[at]), held, work)?;
        drop(sources);
        let replacing_to = reverse(
            0..count as i32,
            self.size,
            |identity| &contexts.contexts[contexts_of[identity as usize] as usize].from_keys,
            held,
            work,
        )?;
        Ok(Identities {
            low: span.start,
            identity_of,
            identity_context: contexts_of,
            identity_sources,
            replacing_to,
        })
    }

    /// The nodes that reach, unrewritten, a node with a step into one the
    /// context rewrites. Built on first use, once for all contexts rewriting
    /// the same nodes.
    pub fn shadow(&self, context: usize, work: &mut Work) -> Done<HybridSet> {
        let contexts = self.contexts(work)?;
        let Some(of) = contexts.contexts.get(context) else {
            return error(format!("The walk has no context {context}"));
        };
        let reverse = self.reverse(work)?;
        let build = |scratch: &mut Ticket, work: &mut Work| {
            scratch.add(self.size * size_of::<bool>())?;
            let mut marked = vec![false; self.size];
            let mut found: Vec<u32> = Vec::new();
            let mut add_parents = |node: i32, found: &mut Vec<u32>| -> Done<()> {
                for &parent in reverse.of(node) {
                    if let Some(mark) = marked.get_mut(parent as usize)
                        && !*mark
                    {
                        *mark = true;
                        scratch.room(found, 1)?;
                        found.push(parent as u32);
                    }
                }
                Ok(())
            };
            for &from in &of.to_keys {
                work.steps(reverse.of(from).len())?;
                add_parents(from, &mut found)?;
            }
            let mut at = 0;
            while at < found.len() {
                let node = found[at] as i32;
                work.steps(reverse.of(node).len() + 1)?;
                add_parents(node, &mut found)?;
                at += 1;
            }
            let found = HybridSet::built(
                found,
                self.size as u32,
                &mut locked(&self.parts.shadows.chunks),
                work,
            )?;
            let bytes = found.heap_bytes() + found.chunks() * arc_bytes::<Chunk>();
            Ok((found, bytes))
        };
        self.parts
            .shadows
            .sets
            .get_with(work, &of.shadow, HybridSet::clone, build)
    }

    pub fn held_by(&self, owner: u64) {
        self.owned_by.held_by(owner);
        self.parts.identities.held_by(owner);
        self.parts.contexts.held_by(owner);
        self.parts.shadows.sets.held_by(owner);
    }

    pub fn evict(&self, victims: &Victims) {
        self.owned_by.evict(victims);
        self.parts.identities.evict(victims);
        self.parts.contexts.evict(victims);
        self.parts.shadows.sets.evict(victims);
        if let Some(mut chunks) = victims.lock(&self.parts.shadows.chunks) {
            chunks.prune();
        }
    }
}

// Counted before it is made, and paced a node at a time.
fn lists_of<'a>(
    size: usize,
    of: impl Fn(usize) -> Option<&'a [i32]>,
    held: &mut Ticket,
    work: &mut Work,
) -> Done<Lists> {
    let mut total = 0;
    for at in 0..size {
        work.tick()?;
        total += of(at).map_or(0, <[i32]>::len);
    }
    held.add(lists_bytes(size, total))?;
    let mut start = Vec::with_capacity(size + 1);
    let mut targets = Vec::with_capacity(total);
    start.push(0);
    for at in 0..size {
        work.tick()?;
        if let Some(list) = of(at) {
            targets.extend_from_slice(list);
        }
        start.push(targets.len() as i32);
    }
    Ok(Lists { start, targets })
}

fn keyed_by(pairs: &[(i32, i32)], key: i32) -> impl Iterator<Item = i32> + '_ {
    let start = pairs.partition_point(|&(at, _)| at < key);
    pairs[start..]
        .iter()
        .take_while(move |&&(at, _)| at == key)
        .map(|&(_, value)| value)
}

impl HeapBytes for Keyed {
    fn heap_bytes(&self) -> usize {
        self.lists.heap_bytes()
    }
}

impl HeapBytes for Context {
    fn heap_bytes(&self) -> usize {
        self.pairs.heap_bytes() + self.to_keys.heap_bytes() + self.from_keys.heap_bytes()
    }
}

impl HeapBytes for Contexts {
    fn heap_bytes(&self) -> usize {
        self.contexts.heap_bytes()
            + self
                .context_of
                .as_ref()
                .map_or(0, |(_, of)| of.heap_bytes())
            + self.replace.heap_bytes()
            + self.rewrite_pairs.heap_bytes()
            + self.rewrite_into.heap_bytes()
            + self.is_from.heap_bytes()
    }
}

impl HeapBytes for Identities {
    fn heap_bytes(&self) -> usize {
        self.identity_of.heap_bytes()
            + self.identity_context.heap_bytes()
            + self.identity_sources.heap_bytes()
            + self.replacing_to.heap_bytes()
    }
}

impl HeapBytes for Model {
    fn heap_bytes(&self) -> usize {
        match &self.data {
            Data::Records { flagged, .. } => flagged.iter().map(HeapBytes::heap_bytes).sum(),
            Data::Facts(_) => 0,
        }
    }
}

#[cfg(test)]
impl Model {
    /// A walk's model over records, each kind's span found by scanning them.
    pub fn testing(spec: &Arc<Spec>, walk: &str, records: Records) -> Model {
        let records = Arc::new(records);
        let spans = |kind: i32| {
            let block: Vec<i32> = (0..records.size as i32)
                .filter(|&at| records.kind_of(at) == kind)
                .collect();
            span_of(&block)
        };
        let reverses = Arc::new(Reverses::default());
        let mut work = crate::work::unmetered();
        Model::load(spec, walk, &records, spans, &reverses, &mut work).expect("model")
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::Model;
    use crate::graph::records::Records;
    use crate::spec::Spec;
    use crate::testing::{ROUTE_DOCUMENT, ROUTES};
    use crate::work::unmetered;

    fn routes() -> Model {
        let spec = Arc::new(Spec::compile(ROUTES).expect("spec"));
        let records = Records::parse(&spec, ROUTE_DOCUMENT).expect("records");
        Model::testing(&spec, "route", records)
    }

    #[test]
    fn shares_a_shadow_between_contexts_and_charges_each_run_for_it() {
        let model = routes();
        let contexts = model.contexts(&mut unmetered()).expect("contexts");
        let (Some(one), Some(other)) = (
            model.context_of(&contexts, 6),
            model.context_of(&contexts, 7),
        ) else {
            panic!("both routes rewrite");
        };
        assert_ne!(one, other);
        let mut work = unmetered();
        let first = model.shadow(one, &mut work).expect("shadow");
        let held = work.held();
        assert!(held > 0.0);
        let second = model.shadow(other, &mut work).expect("shadow");
        assert_eq!(first, second);
        assert_eq!(first.iter().collect::<Vec<u32>>(), [0]);
        assert_eq!(work.held(), held);
        let mut later = unmetered();
        let found = model.shadow(other, &mut later).expect("shadow");
        assert_eq!(found, first);
        assert_eq!(
            (later.held(), later.spent, later.built),
            (held, work.spent, 0.0)
        );
    }
}
