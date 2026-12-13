use std::cmp::Ordering;

use super::{Numbering, Prefix};
use crate::graph::nodes::slots_of;
use crate::graph::records::Records;
use crate::spec::{Arity, IdentityField, PathTrie, Spec};
use crate::util::interner::Symbol;
use crate::util::js::compare_code_units;
use crate::util::lists::{has_bit, post_order, set_bit};
use crate::util::refine::{Rankable, rank_in_order};
use crate::util::seeded::HashMap;
use crate::work::{Done, Fail};

/// The nodes `starts` reach, in the order a walk first meets them, and each
/// node's index there or -1.
pub(super) fn reachable(spec: &Spec, rows: &Records, starts: &[i32]) -> (Vec<i32>, Vec<i32>) {
    let mut reached = Vec::new();
    let mut local = vec![-1i32; rows.size];
    let mut pending = starts.to_vec();
    while let Some(node) = pending.pop() {
        if local[node as usize] != -1 {
            continue;
        }
        local[node as usize] = reached.len() as i32;
        reached.push(node);
        for slot in 0..slots_of(spec, rows, node).len() {
            pending.extend_from_slice(rows.list(node, slot));
        }
    }
    (reached, local)
}

/// Each node of a root kind among the first `size`, in the order they were added.
pub(super) fn roots(spec: &Spec, rows: &Records, size: usize) -> Vec<i32> {
    (0..size as i32)
        .filter(|&node| spec.roots.contains(&rows.kind_of(node)))
        .collect()
}

// Each string's rank in code-unit order, by symbol.
fn text_ranks(rows: &Records) -> Vec<u32> {
    let count = rows.string_count();
    let symbol = |id: usize| Symbol::from_first_seen(id as u32);
    let mut order: Vec<usize> = (1..=count).collect();
    order.sort_by(|&x, &y| compare_code_units(rows.resolve(symbol(x)), rows.resolve(symbol(y))));
    let mut rank = vec![0u32; count + 1];
    for (at, id) in order.into_iter().enumerate() {
        rank[id] = at as u32;
    }
    rank
}

// Nodes by kind and identity fields, as §6's first round sorts them.
fn identity_order<'a>(
    spec: &'a Spec,
    rows: &'a Records,
    text_rank: &'a [u32],
) -> impl Fn(i32, i32) -> Ordering + 'a {
    let compare_text = |x: Option<Symbol>, y: Option<Symbol>| match (x, y) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(x), Some(y)) => {
            text_rank[x.first_seen() as usize].cmp(&text_rank[y.first_seen() as usize])
        }
    };
    move |left, right| {
        let kind = rows.kind_of(left);
        let kinds = kind.cmp(&rows.kind_of(right));
        if kinds != Ordering::Equal {
            return kinds;
        }
        let (left_form, right_form) = (rows.form_of(left), rows.form_of(right));
        let flag = |form: Option<usize>, flag: usize| spec.form_has(kind, form.unwrap_or(0), flag);
        for field in &spec.kinds[kind as usize].identity {
            let order = match *field {
                IdentityField::Flag(at) => flag(left_form, at).cmp(&flag(right_form, at)),
                IdentityField::String(column) => {
                    compare_text(rows.symbol(left, column), rows.symbol(right, column))
                }
            };
            if order != Ordering::Equal {
                return order;
            }
        }
        // Members the spec does not know are one identity field, after its own (§6).
        let known = spec.kinds[kind as usize].strings.len();
        let unknown = |node: i32| rows.strings_of(node).get(known).copied().flatten();
        compare_text(unknown(left), unknown(right))
    }
}

// Each node's kind and identity fields, as §6's first round compares them,
// packed as far as they fit; the lowest bit is set where they do not all fit.
fn prefixes(spec: &Spec, rows: &Records, reached: &[i32], text_rank: &[u32]) -> Vec<u64> {
    let string = u64::BITS - (text_rank.len() as u64).leading_zeros();
    let below_kind = (spec.kinds.len() as u64).leading_zeros();
    reached
        .iter()
        .map(|&node| {
            let kind = rows.kind_of(node);
            let declared = &spec.kinds[kind as usize];
            let form = rows.form_of(node).unwrap_or(0);
            let mut prefix = (kind as u64) << below_kind;
            let mut free = below_kind;
            let mut whole = rows.strings_of(node).len() <= declared.strings.len();
            for field in &declared.identity {
                let (bits, value) = match *field {
                    IdentityField::Flag(at) => (1, u64::from(spec.form_has(kind, form, at))),
                    IdentityField::String(column) => (
                        string,
                        rows.symbol(node, column).map_or(0, |symbol| {
                            u64::from(text_rank[symbol.first_seen() as usize]) + 1
                        }),
                    ),
                };
                if bits >= free {
                    whole = false;
                    break;
                }
                free -= bits;
                prefix |= value << free;
            }
            prefix | u64::from(!whole)
        })
        .collect()
}

fn by_prefix(x: u64, y: u64, compare_rest: impl FnOnce() -> Ordering) -> Ordering {
    match (x >> 1).cmp(&(y >> 1)) {
        Ordering::Equal if (x | y) & 1 == 0 => Ordering::Equal,
        Ordering::Equal => compare_rest(),
        order => order,
    }
}

// Positions by rank, those of one rank in position order.
fn by_rank(ranks: &[u32]) -> Vec<u32> {
    let mut start = vec![0u32; ranks.len() + 1];
    for &rank in ranks {
        start[rank as usize + 1] += 1;
    }
    for at in 0..ranks.len() {
        start[at + 1] += start[at];
    }
    let mut order = vec![0u32; ranks.len()];
    for (at, &rank) in ranks.iter().enumerate() {
        order[start[rank as usize] as usize] = at as u32;
        start[rank as usize] += 1;
    }
    order
}

impl Prefix {
    /// Numbers what the first `size` nodes' roots reach, which no later node joins.
    pub(super) fn number(&self) -> Done<Numbering> {
        let size = self.size;
        let spec = self.spec();
        let rows = self.records();
        let (reached, local) = reachable(spec, rows, &roots(spec, rows, size));
        let mut edges = Rankable::new();
        for &node in &reached {
            let slots = slots_of(spec, rows, node);
            for (slot, declared) in slots.iter().enumerate() {
                for &target in rows.list(node, slot) {
                    edges.target(local[target as usize]);
                }
                edges.end_list(declared.arity != Arity::Set);
            }
            edges.end_node();
        }
        let text_rank = text_ranks(rows);
        let prefix = prefixes(spec, rows, &reached, &text_rank);
        let order = identity_order(spec, rows, &text_rank);
        let nodes = &reached;
        let rank = rank_in_order(&edges, move |x, y| {
            by_prefix(prefix[x as usize], prefix[y as usize], || {
                order(nodes[x as usize], nodes[y as usize])
            })
        });
        let by_rank = by_rank(&rank);
        let numbering = spec.numbering.as_ref();
        let mut tables: Vec<Vec<i32>> = vec![Vec::new(); spec.kinds.len()];
        for &at in &by_rank {
            let node = reached[at as usize];
            tables[rows.kind_of(node) as usize].push(node);
        }
        if let Some(numbering) = numbering {
            let rank_of = |node: i32| rank[local[node as usize] as usize];
            let in_rank = |nodes: &[i32]| {
                let mut sorted = nodes.to_vec();
                sorted.sort_by_key(|&node| rank_of(node));
                sorted
            };
            let (children, numbered) = self.children_first(&tables, &rank_of, &in_rank);
            for &node in &reached {
                if rows.kind_of(node) == numbering.kind && !numbered[node as usize] {
                    let name = &spec.kinds[numbering.kind as usize].name;
                    return Err(Fail::Error(format!(
                        "{}: {name} {node} is reached from none of the numbering's roots",
                        numbering.rule
                    )));
                }
            }
            tables[numbering.kind as usize] = children;
        }
        Numbering::new(spec, tables, size)
    }

    fn children_first(
        &self,
        tables: &[Vec<i32>],
        rank_of: &dyn Fn(i32) -> u32,
        in_rank: &dyn Fn(&[i32]) -> Vec<i32>,
    ) -> (Vec<i32>, Vec<bool>) {
        let spec = self.spec();
        let rows = self.records();
        let Some(numbering) = &spec.numbering else {
            return (Vec::new(), Vec::new());
        };
        let mut roots = Vec::new();
        let mut visited = Visited::default();
        for (&kind, paths) in spec.roots.iter().zip(&numbering.roots) {
            for &root in &tables[kind as usize] {
                if kind == numbering.kind {
                    roots.push(root);
                }
                visit(spec, rows, root, paths, in_rank, &mut visited, &mut roots);
            }
        }
        let step_is_set = spec.kinds[numbering.kind as usize].arities[numbering.step] == Arity::Set;
        let (order, entered) = post_order(
            rows.size,
            roots.into_iter().map(|root| root as usize),
            |node, targets| {
                let start = targets.len();
                let listed = rows.list(node as i32, numbering.step);
                targets.extend(listed.iter().map(|&target| target as usize));
                if step_is_set {
                    targets[start..].sort_by_key(|&target| rank_of(target as i32));
                }
            },
        );
        (order.into_iter().map(|node| node as i32).collect(), entered)
    }
}

#[derive(Default)]
struct Visited(HashMap<*const PathTrie, Vec<u64>>);

// Recurses only as deep as the spec's paths. Each node is visited once per
// level: again, it would push only roots already pushed.
fn visit(
    spec: &Spec,
    rows: &Records,
    node: i32,
    tries: &[PathTrie],
    in_rank: &dyn Fn(&[i32]) -> Vec<i32>,
    visited: &mut Visited,
    roots: &mut Vec<i32>,
) {
    let bits = visited
        .0
        .entry(tries.as_ptr())
        .or_insert_with(|| vec![0; rows.size.div_ceil(64)]);
    if has_bit(bits, node as usize) {
        return;
    }
    set_bit(bits, node as usize);
    let kind = &spec.kinds[rows.kind_of(node) as usize];
    for trie in tries {
        let listed = rows.list(node, trie.slot);
        let targets = if kind.arities[trie.slot] == Arity::Set {
            in_rank(listed)
        } else {
            listed.to_vec()
        };
        for target in targets {
            if trie.leaf {
                roots.push(target);
            }
            if !trie.below.is_empty() {
                visit(spec, rows, target, &trie.below, in_rank, visited, roots);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{by_prefix, identity_order, prefixes, text_ranks};
    use crate::spec::Spec;
    use crate::store::Store;

    #[test]
    fn packed_identities_order_nodes_as_their_fields_do() {
        let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/");
        let read = |path: &str| std::fs::read_to_string(format!("{corpus}{path}")).expect(path);
        let spec = Arc::new(Spec::compile(&read("specs/micro-sbom.json")).expect("a spec"));
        let document = read("documents/spec-example.json");
        // The first package again, told apart only by a member the spec does not know.
        let key = document.find(r#""k""#).expect("a package block");
        let open = key + document[key..].find('{').expect("a package");
        let first = &document[open..open + document[open..].find('}').expect("its end")];
        let end = open + document[open..].find(']').expect("the block's end");
        let extended = format!(
            "{},{first},\"z\":1}}{}",
            document[..end].trim_end(),
            &document[end..]
        );
        for text in [document, extended] {
            let mut store = Store::new(spec.clone());
            store.load(text.as_bytes()).expect("loads");
            let prefix = store.prefix(store.size()).expect("a prefix");
            let rows = prefix.records();
            let nodes: Vec<i32> = (0..rows.size as i32).collect();
            let text_rank = text_ranks(rows);
            let packed = prefixes(&spec, rows, &nodes, &text_rank);
            let order = identity_order(&spec, rows, &text_rank);
            for &x in &nodes {
                for &y in &nodes {
                    let (px, py) = (packed[x as usize], packed[y as usize]);
                    assert_eq!(by_prefix(px, py, || order(x, y)), order(x, y), "{x} {y}");
                }
            }
        }
    }
}
