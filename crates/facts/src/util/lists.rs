use crate::work::Done;

pub struct Lists {
    pub start: Vec<i32>,
    pub targets: Vec<i32>,
}

impl Default for Lists {
    fn default() -> Self {
        Lists {
            start: vec![0],
            targets: Vec::new(),
        }
    }
}

impl Lists {
    pub fn of(&self, at: i32) -> &[i32] {
        let Ok(at) = usize::try_from(at) else {
            return &[];
        };
        let from = self.start.get(at).copied().unwrap_or(0) as usize;
        let to = self.start.get(at + 1).copied().unwrap_or(0) as usize;
        self.targets.get(from..to).unwrap_or(&[])
    }

    pub fn count(&self) -> usize {
        self.start.len().saturating_sub(1)
    }
}

pub trait Adjacent {
    fn count(&self) -> usize;

    fn of(&self, node: i32) -> &[i32];
}

impl Adjacent for Lists {
    fn count(&self) -> usize {
        Lists::count(self)
    }

    fn of(&self, node: i32) -> &[i32] {
        Lists::of(self, node)
    }
}

/// What a walk over a graph pays before it does the work: a unit per node,
/// and per edge as it enters the node the edge leaves; and the bytes of its
/// scratch before they are made.
pub trait Pacer {
    fn pay(&mut self, units: usize) -> Done<()>;

    fn take(&mut self, bytes: usize) -> Done<()>;

    /// Room for one entry more in `list`.
    fn room(&mut self, list: &mut Vec<i32>) -> Done<()>;
}

/// A walk no budget meters.
pub struct Unpaced;

impl Pacer for Unpaced {
    fn pay(&mut self, _: usize) -> Done<()> {
        Ok(())
    }

    fn take(&mut self, _: usize) -> Done<()> {
        Ok(())
    }

    fn room(&mut self, _: &mut Vec<i32>) -> Done<()> {
        Ok(())
    }
}

pub fn starts_cover(starts: &[u32], values: usize) -> bool {
    starts.first() == Some(&0)
        && starts.windows(2).all(|pair| pair[0] <= pair[1])
        && starts.last().copied() == u32::try_from(values).ok()
}

pub fn for_each_strongly_connected<E: Adjacent + ?Sized>(
    edges: &E,
    visit: &mut dyn FnMut(&mut Vec<i32>),
) {
    let unpaced = try_for_each_strongly_connected(edges, &mut Unpaced, &mut |_, members| {
        visit(members);
        Ok(())
    });
    unpaced.expect("an unpaced walk never fails");
}

/// The bytes a walk over `size` nodes takes before it grows its stacks.
fn strongly_connected_scratch(size: usize) -> usize {
    size * (2 * size_of::<i32>() + size_of::<bool>())
}

// No recursion, as a walk can be deeper than the call stack allows. Each
// component comes after every component it reaches.
pub fn try_for_each_strongly_connected<P: Pacer, E: Adjacent + ?Sized>(
    edges: &E,
    pacer: &mut P,
    visit: &mut dyn FnMut(&mut P, &mut Vec<i32>) -> Done<()>,
) -> Done<()> {
    let size = edges.count();
    pacer.take(strongly_connected_scratch(size))?;
    let mut order = vec![-1i32; size];
    let mut low = vec![0i32; size];
    let mut open = vec![false; size];
    let mut stack: Vec<i32> = Vec::new();
    let mut path: Vec<i32> = Vec::new();
    let mut next_edge: Vec<i32> = Vec::new();
    let mut visited = 0;
    let enter = |pacer: &mut P,
                 node: i32,
                 order: &mut Vec<i32>,
                 low: &mut Vec<i32>,
                 open: &mut Vec<bool>,
                 stack: &mut Vec<i32>,
                 path: &mut Vec<i32>,
                 next_edge: &mut Vec<i32>,
                 visited: &mut i32|
     -> Done<()> {
        pacer.pay(1 + edges.of(node).len())?;
        pacer.room(stack)?;
        pacer.room(path)?;
        pacer.room(next_edge)?;
        order[node as usize] = *visited;
        low[node as usize] = *visited;
        *visited += 1;
        stack.push(node);
        open[node as usize] = true;
        path.push(node);
        next_edge.push(0);
        Ok(())
    };
    let mut members = Vec::new();
    for root in 0..size as i32 {
        if order[root as usize] != -1 {
            continue;
        }
        enter(
            pacer,
            root,
            &mut order,
            &mut low,
            &mut open,
            &mut stack,
            &mut path,
            &mut next_edge,
            &mut visited,
        )?;
        while let Some(&node) = path.last() {
            let depth = path.len() - 1;
            let edge = next_edge[depth];
            if let Some(&target) = edges.of(node).get(edge as usize) {
                next_edge[depth] = edge + 1;
                if order[target as usize] == -1 {
                    enter(
                        pacer,
                        target,
                        &mut order,
                        &mut low,
                        &mut open,
                        &mut stack,
                        &mut path,
                        &mut next_edge,
                        &mut visited,
                    )?;
                } else if open[target as usize] {
                    low[node as usize] = low[node as usize].min(order[target as usize]);
                }
                continue;
            }
            path.pop();
            next_edge.pop();
            if let Some(&parent) = path.last() {
                low[parent as usize] = low[parent as usize].min(low[node as usize]);
            }
            if low[node as usize] == order[node as usize] {
                members.clear();
                loop {
                    let member = stack.pop().unwrap_or(node);
                    open[member as usize] = false;
                    pacer.room(&mut members)?;
                    members.push(member);
                    if member == node {
                        break;
                    }
                }
                members.sort_unstable();
                visit(pacer, &mut members)?;
            }
        }
    }
    Ok(())
}

/// The nodes below `size` that `roots` reach, each after the nodes it
/// reaches first, following each node's targets in the order `targets_of`
/// appends them; and which nodes it entered.
pub fn post_order(
    size: usize,
    roots: impl IntoIterator<Item = usize>,
    mut targets_of: impl FnMut(usize, &mut Vec<usize>),
) -> (Vec<usize>, Vec<bool>) {
    let mut entered = vec![false; size];
    let mut order = Vec::new();
    let mut targets = Vec::new();
    // Each node the walk is following: its first target in `targets`, and its next.
    let mut path: Vec<(usize, usize, usize)> = Vec::new();
    for root in roots {
        let mut next = Some(root);
        loop {
            if let Some(node) = next.take().filter(|&node| !entered[node]) {
                entered[node] = true;
                let start = targets.len();
                targets_of(node, &mut targets);
                path.push((node, start, start));
            }
            let Some(top) = path.last_mut() else {
                break;
            };
            if top.2 < targets.len() {
                next = Some(targets[top.2]);
                top.2 += 1;
            } else {
                order.push(top.0);
                targets.truncate(top.1);
                path.pop();
            }
        }
    }
    (order, entered)
}

pub fn has_bit(bits: &[u64], at: usize) -> bool {
    bits[at / 64] & 1 << (at % 64) != 0
}

pub fn set_bit(bits: &mut [u64], at: usize) {
    bits[at / 64] |= 1 << (at % 64);
}

#[cfg(test)]
mod tests {
    use super::post_order;

    fn walk(size: usize, roots: &[usize], edges: &[&[usize]]) -> Vec<usize> {
        post_order(size, roots.iter().copied(), |node, targets| {
            targets.extend_from_slice(edges[node])
        })
        .0
    }

    #[test]
    fn numbers_each_node_after_those_it_reaches_first() {
        assert_eq!(walk(3, &[0], &[&[1], &[2], &[]]), [2, 1, 0]);
        assert_eq!(walk(4, &[0], &[&[1, 2], &[3], &[3], &[]]), [3, 1, 2, 0]);
    }

    #[test]
    fn puts_a_node_still_followed_after_one_leading_back_to_it() {
        assert_eq!(walk(2, &[0], &[&[1], &[0]]), [1, 0]);
        assert_eq!(walk(1, &[0], &[&[0]]), [0]);
    }

    #[test]
    fn skips_roots_entered_and_nodes_no_root_reaches() {
        let (order, entered) = post_order(3, [1, 0, 1], |node, targets| {
            targets.extend_from_slice([&[1][..], &[], &[]][node])
        });
        assert_eq!(order, [1, 0]);
        assert_eq!(entered, [true, true, false]);
    }

    #[test]
    fn follows_a_chain_deeper_than_the_stack() {
        let size = 1_000_000;
        let (order, _) = post_order(size, [0], |node, targets| {
            if node + 1 < size {
                targets.push(node + 1);
            }
        });
        assert_eq!(order.first(), Some(&(size - 1)));
        assert_eq!(order.last(), Some(&0));
    }
}
