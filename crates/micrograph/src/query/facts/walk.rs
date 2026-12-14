use std::ops::Range;
use std::sync::Arc;

use crate::facts::{Document, Place, PredicateId, Relation};
use crate::spec::{Owner, Rewrite, Walk, WalkFlag};
use crate::util::bytes::HeapBytes;
use crate::util::lists::Lists;
use crate::util::lists::{has_bit, set_bit};
use crate::work::{Done, Ticket, Work};

const NODE: i32 = 0;
const FROM: i32 = 1;
const OWNER: i32 = 2;

/// Node and source numbers are below 2^31, so each reads as itself.
pub fn signed(list: &[u32]) -> &[i32] {
    // SAFETY: u32 and i32 share size and alignment, and every bit pattern is valid in both.
    unsafe { std::slice::from_raw_parts(list.as_ptr().cast::<i32>(), list.len()) }
}

/// Where a source's roots are: in `define`, or in one graph's relation.
enum Roots {
    Define {
        predicate: PredicateId,
        start: Vec<u32>,
    },
    Stated {
        predicate: PredicateId,
        // Per source: its graph, and its facts' range in that graph's relation.
        of: Vec<(u32, u32, u32)>,
    },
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
    step: PredicateId,
    step_start: Vec<u32>,
    roots: Roots,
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

fn starts(relation: Relation<'_>, keys: u32, base: u32, work: &mut Work) -> Done<Vec<u32>> {
    work.steps(relation.len() + keys as usize + 1)?;
    let mut start = vec![0u32; keys as usize + 1];
    if relation.is_empty() {
        return Ok(start);
    }
    for &key in relation.column(0) {
        if let Some(at) = key.checked_sub(base).filter(|&at| at < keys) {
            start[at as usize + 1] += 1;
        }
    }
    for at in 0..keys as usize {
        start[at + 1] += start[at];
    }
    Ok(start)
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
        work: &mut Work,
    ) -> Done<WalkLists> {
        let WalkSorts {
            nodes,
            sources,
            source_base,
            stated_roots,
        } = sorts;
        let step_start = starts(document.define(step), nodes, 0, work)?;
        let roots = match stated_roots {
            false => Roots::Define {
                predicate: roots,
                start: starts(document.define(roots), sources, source_base, work)?,
            },
            true => {
                let mut of = vec![(0, 0, 0); sources as usize];
                for (graph, facts) in document.graphs().iter().enumerate() {
                    let Some(relation) = facts.relation(roots) else {
                        continue;
                    };
                    work.steps(relation.len())?;
                    let base = workspace_starts[graph];
                    let column = if relation.is_empty() {
                        &[][..]
                    } else {
                        relation.column(0)
                    };
                    let mut at = 0;
                    while at < column.len() {
                        let workspace = column[at];
                        let end = at + column[at..].partition_point(|&next| next == workspace);
                        if let Some(slot) = of.get_mut((base + workspace) as usize) {
                            *slot = (graph as u32, at as u32, end as u32);
                        }
                        at = end;
                    }
                }
                Roots::Stated {
                    predicate: roots,
                    of,
                }
            }
        };
        let replace = match replace {
            Some(predicate) => {
                let relation = document.define(predicate);
                let start = starts(relation, sources, source_base, work)?;
                work.steps(relation.len())?;
                let ids = (0..relation.len() as i32).collect();
                Some((predicate, start, ids))
            }
            None => None,
        };
        let size = (nodes + sources) as usize;
        let mut flagged = vec![0u64; size.div_ceil(64)];
        let mut incomplete = vec![0u64; size.div_ceil(64)];
        for &(predicate, is_incomplete) in flags {
            let relations: Vec<Relation> = match document.predicates()[predicate as usize].place {
                Place::Define => vec![document.define(predicate)],
                Place::Graph => document
                    .graphs()
                    .iter()
                    .filter_map(|graph| graph.relation(predicate))
                    .collect(),
            };
            for relation in relations {
                if relation.is_empty() {
                    continue;
                }
                work.steps(relation.len())?;
                for &node in relation.column(0) {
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
            step_start,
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

    pub fn step(&self, at: i32) -> &[i32] {
        let Some(range) = range_of(&self.step_start, at) else {
            return &[];
        };
        signed(&self.document.define(self.step).column(1)[range])
    }

    pub fn roots(&self, at: i32) -> &[i32] {
        let Some(local) = (at as u32)
            .checked_sub(self.nodes)
            .filter(|&at| at < self.sources)
        else {
            return &[];
        };
        match &self.roots {
            Roots::Define { predicate, start } => match range_of(start, local as i32) {
                Some(range) => signed(&self.document.define(*predicate).column(1)[range]),
                None => &[],
            },
            Roots::Stated { predicate, of } => {
                let (graph, from, to) = of[local as usize];
                if from == to {
                    return &[];
                }
                match self.document.graphs()[graph as usize].relation(*predicate) {
                    Some(relation) => signed(&relation.column(1)[from as usize..to as usize]),
                    None => &[],
                }
            }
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
        let relation = self.document.define(*predicate);
        match usize::try_from(at).ok().filter(|&at| at < relation.len()) {
            Some(at) => (relation.column(1)[at] as i32, relation.column(2)[at] as i32),
            None => (-1, -1),
        }
    }

    pub fn unresolved(&self, at: i32) -> bool {
        usize::try_from(at).is_ok_and(|at| has_bit(&self.flagged, at))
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
        held.add(self.nodes.div_ceil(64) as usize * size_of::<u64>())?;
        let mut seen = vec![0u64; self.nodes.div_ceil(64) as usize];
        let mut found: Vec<u32> = Vec::new();
        let pairs: Vec<(i32, i32)> = self
            .rewrites(source)
            .iter()
            .map(|&at| self.pair(at))
            .collect();
        work.steps(pairs.len())?;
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
        let roots = match &self.roots {
            Roots::Define { start, .. } => start.heap_bytes(),
            Roots::Stated { of, .. } => of.capacity() * size_of::<(u32, u32, u32)>(),
        };
        let replace = self
            .replace
            .as_ref()
            .map_or(0, |(_, start, ids)| start.heap_bytes() + ids.heap_bytes());
        self.step_start.heap_bytes()
            + roots
            + replace
            + self.flagged.heap_bytes()
            + self.incomplete.heap_bytes()
    }
}
