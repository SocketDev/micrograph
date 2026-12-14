use std::hash::Hash;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::lockfile::encoding::Encoding;
use crate::util::refine::{Rankable, rank_by_first};

/// A group as a document states it.
pub(crate) struct StatedGroup<N> {
    pub direct: Vec<N>,
    pub replacements: Vec<(N, N)>,
}

/// A workspace's groups, in the order its members were encoded, and its
/// `unreached`.
pub(crate) struct Stated<'a, N> {
    pub groups: &'a [StatedGroup<N>],
    pub unreached: &'a [N],
    /// The dependencies its members declare.
    pub declared: &'a [N],
    /// Whether its members' declarations are known, so which dependencies
    /// it lists as unreached can be checked.
    pub listing: bool,
}

/// The first way a workspace's dependencies are not in lockfile form (§5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FormDiff<N> {
    /// Its dependencies are not the ones its trees are written as.
    Unwritten,
    /// The group at this index has direct dependencies its tree does not write.
    Direct(usize),
    /// The group at this index has replacements its tree does not write.
    Replacements(usize),
    /// It lists the dependency as unreached, though a group reads it alike.
    Listed(N),
    /// The member at this index, in the order encoded, declares the
    /// dependency and none of its groups reaches it, but it is not listed.
    Unlisted(usize, N),
}

/// Compares what a workspace states with `encoding`, its trees in lockfile
/// form. Node numbers differ between the two, so they are compared by
/// refinement over both at once. `children` puts a dependency's children
/// in the list it is given.
pub(crate) fn compare<N: Copy + Eq + Hash, E>(
    stated: &Stated<'_, N>,
    encoding: &Encoding,
    mut children: impl FnMut(N, &mut Vec<N>) -> Result<(), E>,
    content: impl Fn(N) -> i32,
) -> Result<Option<FormDiff<N>>, E> {
    let mut recorded: Vec<N> = Vec::new();
    let mut local_of: FxHashMap<N, u32> = FxHashMap::default();
    let local = |local_of: &mut FxHashMap<N, u32>, dependency: N, recorded: &mut Vec<N>| -> u32 {
        *local_of.entry(dependency).or_insert_with(|| {
            recorded.push(dependency);
            (recorded.len() - 1) as u32
        })
    };
    for group in stated.groups {
        let pairs = group.replacements.iter().flat_map(|&(from, to)| [from, to]);
        for dependency in group.direct.iter().copied().chain(pairs) {
            local(&mut local_of, dependency, &mut recorded);
        }
    }
    let declared = stated.declared.iter().filter(|_| stated.listing);
    for &dependency in stated.unreached.iter().chain(declared) {
        local(&mut local_of, dependency, &mut recorded);
    }
    let mut edges = Rankable::new();
    let mut below = Vec::new();
    let mut at = 0;
    while at < recorded.len() {
        below.clear();
        children(recorded[at], &mut below)?;
        for &child in &below {
            edges.target(local(&mut local_of, child, &mut recorded) as i32);
        }
        edges.end_list(false);
        edges.end_node();
        at += 1;
    }
    let written = recorded.len();
    if encoding.contents.len() != written {
        return Ok(Some(FormDiff::Unwritten));
    }
    for targets in &encoding.depends_on {
        for &target in targets {
            edges.target((target as usize + written) as i32);
        }
        edges.end_list(false);
        edges.end_node();
    }
    let firsts = recorded
        .iter()
        .map(|&dependency| content(dependency))
        .chain(encoding.contents.iter().copied());
    let rank = rank_by_first(&edges, firsts);
    let of_document = |dependency: N| rank[local_of[&dependency] as usize];
    let of_encoding = |dependency: u32| rank[dependency as usize + written];
    let mut sides = vec![0u8; 2 * written];
    for at in 0..written {
        sides[rank[at] as usize] |= 1;
        sides[rank[at + written] as usize] |= 2;
    }
    if sides.iter().any(|&side| side == 1 || side == 2) {
        return Ok(Some(FormDiff::Unwritten));
    }
    for (index, group) in stated.groups.iter().enumerate() {
        let Some(encoded) = encoding.groups.get(index) else {
            return Ok(Some(FormDiff::Unwritten));
        };
        let have = group.direct.iter().map(|&at| of_document(at));
        let want = encoded.direct.iter().map(|&at| of_encoding(at));
        if !same_set(have, want) {
            return Ok(Some(FormDiff::Direct(index)));
        }
        let have = group
            .replacements
            .iter()
            .map(|&(from, to)| (of_document(from), of_document(to)));
        let want = encoded
            .replacements
            .iter()
            .map(|&(from, to)| (of_encoding(from), of_encoding(to)));
        if !same_set(have, want) {
            return Ok(Some(FormDiff::Replacements(index)));
        }
    }
    if !stated.listing {
        return Ok(None);
    }
    // Which dependencies a member records is not in the document, so of
    // those the encoding lists, only its members' declarations are required.
    let listable: FxHashSet<u32> = encoding
        .unreached
        .iter()
        .map(|&at| of_encoding(at))
        .collect();
    if let Some(&listed) = stated
        .unreached
        .iter()
        .find(|&&dependency| !listable.contains(&of_document(dependency)))
    {
        return Ok(Some(FormDiff::Listed(listed)));
    }
    let listed: FxHashSet<u32> = stated.unreached.iter().map(|&at| of_document(at)).collect();
    let unlisted = encoding
        .declared_unreached
        .iter()
        .find(|&&(_, dependency)| !listed.contains(&of_encoding(dependency)));
    Ok(unlisted.map(|&(member, dependency)| {
        let wanted = of_encoding(dependency);
        let node = recorded.iter().find(|&&node| of_document(node) == wanted);
        FormDiff::Unlisted(member, *node.expect("each rank on both sides"))
    }))
}

fn same_set<T: Ord>(have: impl Iterator<Item = T>, want: impl Iterator<Item = T>) -> bool {
    let set = |mut items: Vec<T>| {
        items.sort_unstable();
        items.dedup();
        items
    };
    set(have.collect()) == set(want.collect())
}
