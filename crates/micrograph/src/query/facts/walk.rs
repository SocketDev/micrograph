use std::ops::Range;
use std::sync::Arc;

use crate::facts::{Document, Place, PredicateId, Sort};
use crate::query::facts::stored::Facts;
use crate::spec::{Owner, Rewrite, Walk, WalkFlag};
use crate::util::bytes::HeapBytes;
use crate::util::lists::Lists;
use crate::util::lists::{has_bit, set_bit};
use crate::work::{Done, Ticket, Work};

const NODE: i32 = 0;
pub const FROM: i32 = 1;
const OWNER: i32 = 2;

/// Per key, where its targets start in `to`, then where the last key's end.
struct Keyed {
    start: Vec<u32>,
    to: Vec<i32>,
}

impl Keyed {
    fn of(&self, at: i32) -> &[i32] {
        range_of(&self.start, at).map_or(&[], |range| &self.to[range])
    }
}

impl HeapBytes for Keyed {
    fn heap_bytes(&self) -> usize {
        self.start.heap_bytes() + self.to.heap_bytes()
    }
}

/// A declared walk read from a document's facts: numbered as the engine numbers terms,
/// nodes of `N` from 0 and its sources after them.
pub struct WalkLists {
    document: Arc<Document>,
    pub name: String,
    pub nodes: u32,
    pub sources: u32,
    // Where the first source's term starts among the terms of its sort.
    source_base: u32,
    step: Keyed,
    roots: Keyed,
    replace: Option<(PredicateId, Vec<u32>, Vec<i32>)>,
    flagged: Vec<u64>,
    incomplete: Vec<u64>,
}

/// Per term of the walk's `from` sort, its source number: groups from their node number less
/// the dependencies, workspaces from their engine-wide number.
pub struct WalkSorts {
    pub nodes: u32,
    pub sources: u32,
    pub source_base: u32,
    pub stated_roots: bool,
}

pub fn starts(
    facts: Facts<'_>,
    keys: u32,
    base: u32,
    held: &mut Ticket,
    work: &mut Work,
) -> Done<Vec<u32>> {
    work.steps(facts.len() + keys as usize + 1)?;
    held.add((keys as usize + 1) * size_of::<u32>())?;
    let mut start = vec![0u32; keys as usize + 1];
    for key in facts.column(0).iter() {
        if let Some(at) = key.checked_sub(base).filter(|&at| at < keys) {
            start[at as usize + 1] += 1;
        }
    }
    for at in 0..keys as usize {
        start[at + 1] += start[at];
    }
    Ok(start)
}

/// Column 1 of a relation of `define` keyed by column 0, as lists.
fn keyed(
    facts: Facts<'_>,
    keys: u32,
    base: u32,
    held: &mut Ticket,
    work: &mut Work,
) -> Done<Keyed> {
    let start = starts(facts, keys, base, held, work)?;
    let (from, to) = (facts.column(0), facts.column(1));
    let first = from.seek(0, |key| key < base);
    let last = from.seek(first, |key| key - base < keys);
    held.add((last - first) * size_of::<i32>())?;
    Ok(Keyed {
        start,
        to: (first..last).map(|row| to.get(row) as i32).collect(),
    })
}

impl WalkLists {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        document: &Arc<Document>,
        name: &str,
        sorts: WalkSorts,
        workspace_starts: &[u32],
        roots: PredicateId,
        step: PredicateId,
        replace: Option<PredicateId>,
        flags: &[(PredicateId, bool)],
        held: &mut Ticket,
        work: &mut Work,
    ) -> Done<WalkLists> {
        let WalkSorts {
            nodes,
            sources,
            source_base,
            stated_roots,
        } = sorts;
        let step = keyed(Facts::define(document, step), nodes, 0, held, work)?;
        let roots = match stated_roots {
            false => keyed(
                Facts::define(document, roots),
                sources,
                source_base,
                held,
                work,
            )?,
            true => {
                held.add((sources as usize + 1) * size_of::<u32>())?;
                let mut start = vec![0u32; sources as usize + 1];
                let mut to = Vec::new();
                for (graph, stated) in document.graphs().enumerate() {
                    let Some(facts) = Facts::stated(stated, roots) else {
                        continue;
                    };
                    work.steps(facts.len())?;
                    let (workspaces, keys) = (facts.column(0), facts.column(1));
                    for row in 0..facts.rows() {
                        let source = workspace_starts[graph] + workspaces.get(row);
                        if source < sources {
                            start[source as usize + 1] += 1;
                            held.room(&mut to, 1)?;
                            to.push(keys.get(row) as i32);
                        }
                    }
                }
                for at in 0..sources as usize {
                    start[at + 1] += start[at];
                }
                Keyed { start, to }
            }
        };
        let replace = match replace {
            Some(predicate) => {
                let facts = Facts::define(document, predicate);
                let start = starts(facts, sources, source_base, held, work)?;
                work.steps(facts.len())?;
                held.add(facts.rows() * size_of::<i32>())?;
                let ids = (0..facts.rows() as i32).collect();
                Some((predicate, start, ids))
            }
            None => None,
        };
        let size = (nodes + sources) as usize;
        held.add(2 * size.div_ceil(64) * size_of::<u64>())?;
        let mut flagged = vec![0u64; size.div_ceil(64)];
        let mut incomplete = vec![0u64; size.div_ceil(64)];
        for &(predicate, is_incomplete) in flags {
            let relations: Vec<Facts> = match document.predicates()[predicate as usize].place {
                Place::Define => vec![Facts::define(document, predicate)],
                Place::Graph => document
                    .graphs()
                    .filter_map(|graph| Facts::stated(graph, predicate))
                    .collect(),
            };
            for facts in relations {
                work.steps(facts.len())?;
                let column = &document.predicates()[predicate as usize].columns[0];
                for raw in facts.column(0).iter() {
                    // A union numbers a group within groups, a group column as a node.
                    let node = match column {
                        Sort::Union(_) => match column.split(raw) {
                            (Sort::Group, group) => nodes + group,
                            (Sort::Dependency, dependency) => dependency,
                            _ => unreachable!("a flag holds dependencies or groups"),
                        },
                        _ => raw,
                    };
                    let Some(position) =
                        Self::position_of(nodes, sources, source_base, node, !stated_roots)
                    else {
                        continue;
                    };
                    set_bit(&mut flagged, position as usize);
                    if is_incomplete {
                        set_bit(&mut incomplete, position as usize);
                    }
                }
            }
        }
        Ok(WalkLists {
            document: document.clone(),
            name: name.to_string(),
            nodes,
            sources,
            source_base,
            step,
            roots,
            replace,
            flagged,
            incomplete,
        })
    }

    // A node term of a flag: a node of `N` below `nodes`, else a source where sources are nodes.
    fn position_of(
        nodes: u32,
        sources: u32,
        source_base: u32,
        node: u32,
        node_sources: bool,
    ) -> Option<u32> {
        if node < nodes {
            return Some(node);
        }
        if !node_sources {
            return None;
        }
        let local = node.checked_sub(source_base)?;
        (local < sources).then_some(nodes + local)
    }

    /// Marks more nodes of `N` unresolved: a host's `marks` query.
    pub fn mark(&mut self, nodes: &[u32]) {
        for &node in nodes {
            if node < self.nodes {
                set_bit(&mut self.flagged, node as usize);
            }
        }
    }

    pub fn source_position(&self, term: u32) -> Option<i32> {
        let local = term.checked_sub(self.source_base)?;
        (local < self.sources).then_some((self.nodes + local) as i32)
    }

    pub fn source_term(&self, position: i32) -> u32 {
        position as u32 - self.nodes + self.source_base
    }

    /// A node's number, or a source's term.
    pub fn term(&self, position: i32) -> u32 {
        match position < self.nodes as i32 {
            true => position as u32,
            false => self.source_term(position),
        }
    }

    pub fn step(&self, at: i32) -> &[i32] {
        self.step.of(at)
    }

    pub fn roots(&self, at: i32) -> &[i32] {
        match (at as u32).checked_sub(self.nodes) {
            Some(local) => self.roots.of(local as i32),
            None => &[],
        }
    }

    pub fn rewrites(&self, at: i32) -> &[i32] {
        let Some((_, start, ids)) = &self.replace else {
            return &[];
        };
        let Some(local) = (at as u32)
            .checked_sub(self.nodes)
            .filter(|&at| at < self.sources)
        else {
            return &[];
        };
        range_of(start, local as i32).map_or(&[], |range| &ids[range])
    }

    pub fn pair(&self, at: i32) -> (i32, i32) {
        let Some((predicate, _, _)) = &self.replace else {
            return (-1, -1);
        };
        let facts = Facts::define(&self.document, *predicate);
        match usize::try_from(at).ok().filter(|&at| at < facts.rows()) {
            Some(at) => (
                facts.column(1).get(at) as i32,
                facts.column(2).get(at) as i32,
            ),
            None => (-1, -1),
        }
    }

    pub fn unresolved(&self, at: i32) -> bool {
        usize::try_from(at).is_ok_and(|at| has_bit(&self.flagged, at))
    }

    /// The flagged nodes, then the flagged sources, each ascending.
    pub fn flagged(&self, held: &mut Ticket, work: &mut Work) -> Done<(Vec<i32>, Vec<i32>)> {
        let mut found = (Vec::new(), Vec::new());
        work.steps(self.flagged.len())?;
        for (word, &bits) in self.flagged.iter().enumerate() {
            let mut bits = bits;
            while bits != 0 {
                let at = (word * 64) as i32 + bits.trailing_zeros() as i32;
                bits &= bits - 1;
                let list = match at < self.nodes as i32 {
                    true => &mut found.0,
                    false => &mut found.1,
                };
                held.room(list, 1)?;
                list.push(at);
            }
        }
        Ok(found)
    }

    pub fn incomplete(&self, at: i32) -> bool {
        usize::try_from(at).is_ok_and(|at| has_bit(&self.incomplete, at))
    }

    pub fn rewrites_any(&self) -> bool {
        self.replace.is_some()
    }

    /// The nodes of `source`'s reading, ascending: its roots, and each node a step of one
    /// reaches, read through its replacements once.
    pub fn reading(&self, source: i32, held: &mut Ticket, work: &mut Work) -> Done<Vec<u32>> {
        let words = self.nodes.div_ceil(64) as usize;
        let rewrites = self.rewrites(source);
        work.steps(words + rewrites.len())?;
        held.add(words * size_of::<u64>() + rewrites.len() * size_of::<(i32, i32)>())?;
        let mut seen = vec![0u64; words];
        let mut found: Vec<u32> = Vec::new();
        let pairs: Vec<(i32, i32)> = rewrites.iter().map(|&at| self.pair(at)).collect();
        let mut visit = |node: i32, found: &mut Vec<u32>, held: &mut Ticket| -> Done<()> {
            if let Ok(at) = usize::try_from(node)
                && at < self.nodes as usize
                && !has_bit(&seen, at)
            {
                set_bit(&mut seen, at);
                held.room(found, 1)?;
                found.push(node as u32);
            }
            Ok(())
        };
        let roots = self.roots(source);
        work.steps(roots.len())?;
        for &root in roots {
            visit(root, &mut found, held)?;
        }
        let mut at = 0;
        while at < found.len() {
            let children = self.step(found[at] as i32);
            work.steps(children.len() + 1)?;
            for &child in children {
                let from = pairs.partition_point(|&(from, _)| from < child);
                let replaced = pairs[from..].iter().take_while(|&&(from, _)| from == child);
                let mut any = false;
                for &(_, to) in replaced {
                    any = true;
                    visit(to, &mut found, held)?;
                }
                if !any {
                    visit(child, &mut found, held)?;
                }
            }
            at += 1;
        }
        found.sort_unstable();
        Ok(found)
    }
}

fn range_of(start: &[u32], at: i32) -> Option<Range<usize>> {
    let at = usize::try_from(at).ok()?;
    let from = *start.get(at)? as usize;
    let to = *start.get(at + 1)? as usize;
    Some(from..to)
}

/// A walk over facts with the owners one query's sources name: each a partition standing
/// for the sources listed with it.
pub struct FactWalk {
    lists: Arc<WalkLists>,
    walk: Walk,
    owners: Lists,
}

impl FactWalk {
    pub fn new(lists: Arc<WalkLists>, owners: Option<Lists>) -> FactWalk {
        let walk = Walk {
            name: lists.name.clone(),
            from: FROM,
            roots: 0,
            step: 0,
            node: NODE,
            rewrite: lists.rewrites_any().then_some(Rewrite {
                slot: 1,
                from: 0,
                to: 1,
            }),
            owner: owners.is_some().then_some(Owner {
                kind: OWNER,
                sources: 0,
            }),
            marks: None,
            unresolved: Some(WalkFlag {
                node: Some(0),
                from: Some(0),
            }),
            incomplete: None,
        };
        FactWalk {
            lists,
            walk,
            owners: owners.unwrap_or_default(),
        }
    }

    pub fn lists(&self) -> &Arc<WalkLists> {
        &self.lists
    }

    pub fn walk(&self) -> &Walk {
        &self.walk
    }

    /// Nodes of `N`, sources, owners.
    pub fn spans(&self) -> (Range<i32>, Range<i32>, Range<i32>) {
        let nodes = self.lists.nodes as i32;
        let sources = nodes + self.lists.sources as i32;
        let owners = sources + self.owners.count() as i32;
        (0..nodes, nodes..sources, sources..owners)
    }

    pub fn kind(&self, at: i32) -> i32 {
        let (nodes, sources, owners) = self.spans();
        if nodes.contains(&at) {
            NODE
        } else if sources.contains(&at) {
            FROM
        } else if owners.contains(&at) {
            OWNER
        } else {
            -1
        }
    }

    pub fn list(&self, kind: i32, at: i32, slot: usize) -> &[i32] {
        if self.kind(at) != kind {
            return &[];
        }
        match (kind, slot) {
            (NODE, 0) => self.lists.step(at),
            (FROM, 0) => self.lists.roots(at),
            (FROM, 1) => self.lists.rewrites(at),
            (OWNER, 0) => self.owned(at),
            _ => &[],
        }
    }

    pub fn pair(&self, at: i32) -> (i32, i32) {
        self.lists.pair(at)
    }

    pub fn unresolved(&self, at: i32) -> bool {
        self.lists.unresolved(at)
    }

    pub fn owned(&self, owner: i32) -> &[i32] {
        let (_, _, owners) = self.spans();
        match owners.contains(&owner) {
            true => self.owners.of(owner - owners.start),
            false => &[],
        }
    }
}

impl HeapBytes for WalkLists {
    fn heap_bytes(&self) -> usize {
        let replace = self
            .replace
            .as_ref()
            .map_or(0, |(_, start, ids)| start.heap_bytes() + ids.heap_bytes());
        self.step.heap_bytes()
            + self.roots.heap_bytes()
            + replace
            + self.flagged.heap_bytes()
            + self.incomplete.heap_bytes()
    }
}
