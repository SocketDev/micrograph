use std::time::{Duration, Instant};

const STEPS_PER_CLOCK: u64 = 4096;
const ABSENT: i32 = -2;
const MANY: i32 = -1;

pub struct Lists {
    pub start: Vec<i32>,
    pub targets: Vec<i32>,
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

pub struct Components {
    pub of: Vec<i32>,
    pub members: Lists,
}

impl Components {
    fn of(&self, node: i32) -> i32 {
        at(&self.of, node).unwrap_or(0)
    }
}

/// One context's rewrites, sorted by the node rewritten.
#[derive(Default)]
pub struct Replace(Vec<(i32, i32)>);

impl Replace {
    // The last pair for a node wins, as when the pairs fill a map in order.
    pub fn new(pairs: &[i32]) -> Self {
        let mut sorted: Vec<(i32, i32)> = pairs
            .as_chunks::<2>()
            .0
            .iter()
            .rev()
            .map(|&[from, to]| (from, to))
            .collect();
        sorted.sort_by_key(|&(from, _)| from);
        sorted.dedup_by_key(|&mut (from, _)| from);
        Replace(sorted)
    }

    fn get(&self, node: i32) -> i32 {
        self.0
            .binary_search_by_key(&node, |&(from, _)| from)
            .map_or(node, |at| self.0[at].1)
    }
}

pub struct Model {
    pub step: Lists,
    pub reverse_step: Lists,
    pub root_listers: Lists,
    pub identity_of: Vec<i32>,
    pub identity_roots: Lists,
    pub identity_context: Vec<i32>,
    pub full: Components,
    pub cut: Components,
    pub is_from: Vec<u8>,
    pub frontiers: Lists,
    pub frontier_many: Vec<u8>,
    pub replace: Vec<Replace>,
    pub replacing_to: Lists,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Steps,
    Time,
}

pub struct Meter {
    pub spent: u64,
    left: f64,
    started: Instant,
    time_left: Option<Duration>,
    clock_at: u64,
}

impl Meter {
    pub fn new(left: f64, started: Instant, time_left_ms: f64, steps_to_clock: f64) -> Self {
        let time_left = time_left_ms
            .is_finite()
            .then(|| Duration::from_secs_f64(time_left_ms.max(0.0) / 1000.0));
        Meter {
            spent: 0,
            left,
            started,
            time_left,
            clock_at: if time_left.is_some() {
                steps_to_clock as u64
            } else {
                u64::MAX
            },
        }
    }

    fn step(&mut self, count: usize) -> Result<(), Stop> {
        self.spent += count as u64;
        if self.spent as f64 > self.left {
            return Err(Stop::Steps);
        }
        if self.spent >= self.clock_at {
            self.clock_at = self.spent + STEPS_PER_CLOCK;
            if self
                .time_left
                .is_some_and(|limit| self.started.elapsed() > limit)
            {
                return Err(Stop::Time);
            }
        }
        Ok(())
    }
}

fn at<T: Copy>(values: &[T], index: i32) -> Option<T> {
    usize::try_from(index)
        .ok()
        .and_then(|index| values.get(index).copied())
}

fn cut_at(cut: Option<&[u8]>, node: i32) -> bool {
    cut.is_some_and(|cut| at(cut, node).unwrap_or(0) != 0)
}

struct Marks {
    marks: Vec<u32>,
    tag: u32,
}

impl Marks {
    fn new(size: usize) -> Self {
        Marks {
            marks: vec![0; size],
            tag: 0,
        }
    }

    fn next(&mut self) {
        if self.tag == u32::MAX {
            self.marks.fill(0);
            self.tag = 0;
        }
        self.tag += 1;
    }

    fn has(&self, node: i32) -> bool {
        at(&self.marks, node) == Some(self.tag)
    }

    // A node outside the graph is never marked, as a typed array drops the write.
    fn mark(&mut self, node: i32) -> bool {
        match usize::try_from(node)
            .ok()
            .and_then(|node| self.marks.get_mut(node))
        {
            Some(mark) if *mark == self.tag => false,
            Some(mark) => {
                *mark = self.tag;
                true
            }
            None => true,
        }
    }
}

/// Nodes in the order first marked.
struct Marked {
    marks: Marks,
    list: Vec<i32>,
}

impl Marked {
    fn new(size: usize) -> Self {
        Marked {
            marks: Marks::new(size),
            list: Vec::new(),
        }
    }

    fn begin(&mut self) {
        self.marks.next();
        self.list.clear();
    }

    fn add(&mut self, node: i32) {
        if self.marks.mark(node) {
            self.list.push(node);
        }
    }
}

// Each component's set, stored shifted by two so a fresh table is all zeroes
// and costs nothing until a component is written.
struct Below {
    of: Vec<u32>,
    sets: Vec<Vec<i32>>,
}

impl Below {
    fn get(&self, component: i32) -> i32 {
        at(&self.of, component).map_or(ABSENT, |stored| stored as i32 + ABSENT)
    }

    fn set(&mut self, component: i32, set: i32) {
        if let Some(slot) = usize::try_from(component)
            .ok()
            .and_then(|component| self.of.get_mut(component))
        {
            *slot = (set - ABSENT) as u32;
        }
    }

    fn add_to(&self, set: i32, found: &mut Marked) {
        if let Ok(set) = usize::try_from(set) {
            self.sets[set].iter().for_each(|&target| found.add(target));
        }
    }
}

/// The condensation a walk reads, with what reaches a target in it.
struct Side<'a> {
    components: &'a Components,
    cut: Option<&'a [u8]>,
    cone: Marked,
    below: Below,
}

struct Scratch {
    is_target: Marks,
    seen: Marks,
    found: Marked,
    stack: Vec<i32>,
}

pub struct Hits {
    pub identities: Vec<i32>,
    pub start: Vec<i32>,
    pub targets: Vec<i32>,
}

impl Hits {
    fn push(&mut self, identity: i32, found: &mut Marked) {
        if found.list.is_empty() {
            return;
        }
        found.list.sort_unstable();
        self.identities.push(identity);
        self.targets.extend_from_slice(&found.list);
        self.start.push(self.targets.len() as i32);
    }
}

impl Model {
    /// Mirrors `GraphQueryModel.identityHits`, step for step.
    pub fn hits(&self, targets: &[i32], meter: &mut Meter) -> Result<Hits, Stop> {
        let mut hits = Hits {
            identities: Vec::new(),
            start: vec![0],
            targets: Vec::new(),
        };
        if targets.is_empty() {
            return Ok(hits);
        }
        let size = self.step.count();
        let mut scratch = Scratch {
            is_target: Marks::new(size),
            seen: Marks::new(size),
            found: Marked::new(size),
            stack: Vec::new(),
        };
        scratch.is_target.next();
        for &target in targets {
            scratch.is_target.mark(target);
        }
        let full = self.side(&self.full, None, targets, &scratch.is_target, meter)?;
        let (plain, rewritten) = self.identities_reaching(&full.cone.list);
        meter.step(plain.len() + rewritten.len())?;
        for &identity in &plain {
            scratch.seen.next();
            scratch.found.begin();
            for &root in self.identity_roots.of(identity) {
                if full.cone.marks.has(root) {
                    self.collect(&full, root, &mut scratch, meter)?;
                }
            }
            hits.push(identity, &mut scratch.found);
        }
        if rewritten.is_empty() {
            return Ok(hits);
        }
        let is_from = Some(self.is_from.as_slice());
        let cut = self.side(&self.cut, is_from, targets, &scratch.is_target, meter)?;
        let mut visited = Marks::new(self.cut.members.start.len());
        let mut pending = Vec::new();
        let unreplaced = Replace::default();
        for &identity in &rewritten {
            let context = at(&self.identity_context, identity).unwrap_or(0);
            let replace = usize::try_from(context)
                .ok()
                .and_then(|context| self.replace.get(context))
                .unwrap_or(&unreplaced);
            scratch.seen.next();
            scratch.found.begin();
            visited.next();
            let mut enter = |node: i32, pending: &mut Vec<i32>, meter: &mut Meter| {
                if visited.mark(self.cut.of(node)) {
                    pending.push(node);
                    return meter.step(1);
                }
                Ok(())
            };
            for &root in self.identity_roots.of(identity) {
                enter(root, &mut pending, meter)?;
            }
            while let Some(node) = pending.pop() {
                if cut.cone.marks.has(node) {
                    self.collect(&cut, node, &mut scratch, meter)?;
                }
                let component = self.cut.of(node);
                if at(&self.frontier_many, component) != Some(1) {
                    let frontier = self.frontiers.of(component);
                    meter.step(frontier.len())?;
                    for &source in frontier {
                        enter(replace.get(source), &mut pending, meter)?;
                    }
                    continue;
                }
                for &member in self.cut.members.of(component) {
                    for &child in self.step.of(member) {
                        meter.step(1)?;
                        let next = if cut_at(is_from, child) {
                            replace.get(child)
                        } else {
                            child
                        };
                        enter(next, &mut pending, meter)?;
                    }
                }
            }
            hits.push(identity, &mut scratch.found);
        }
        Ok(hits)
    }

    fn identities_reaching(&self, nodes: &[i32]) -> (Vec<i32>, Vec<i32>) {
        let mut plain = Vec::new();
        let mut rewritten = Vec::new();
        for &node in nodes {
            for &source in self.root_listers.of(node) {
                let identity = at(&self.identity_of, source).unwrap_or(-1);
                if at(&self.identity_context, identity) == Some(0) {
                    plain.push(identity);
                } else {
                    rewritten.push(identity);
                }
            }
            rewritten.extend_from_slice(self.replacing_to.of(node));
        }
        for list in [&mut plain, &mut rewritten] {
            list.sort_unstable();
            list.dedup();
        }
        (plain, rewritten)
    }

    fn side<'a>(
        &self,
        components: &'a Components,
        cut: Option<&'a [u8]>,
        targets: &[i32],
        is_target: &Marks,
        meter: &mut Meter,
    ) -> Result<Side<'a>, Stop> {
        let cone = self.cone(targets, cut, meter)?;
        let below = self.below_sets(components, &cone, is_target, cut, meter)?;
        Ok(Side {
            components,
            cut,
            cone,
            below,
        })
    }

    fn cone(&self, targets: &[i32], cut: Option<&[u8]>, meter: &mut Meter) -> Result<Marked, Stop> {
        let mut cone = Marked::new(self.step.count());
        cone.begin();
        for &target in targets {
            cone.add(target);
        }
        let mut next = 0;
        while let Some(&node) = cone.list.get(next) {
            next += 1;
            if cut_at(cut, node) {
                continue;
            }
            let sources = self.reverse_step.of(node);
            meter.step(sources.len() + 1)?;
            for &source in sources {
                cone.add(source);
            }
        }
        Ok(cone)
    }

    fn below_sets(
        &self,
        components: &Components,
        cone: &Marked,
        is_target: &Marks,
        cut: Option<&[u8]>,
        meter: &mut Meter,
    ) -> Result<Below, Stop> {
        let mut order: Vec<i32> = cone.list.iter().map(|&node| components.of(node)).collect();
        order.sort_unstable();
        order.dedup();
        meter.step(order.len())?;
        let mut budget = 8 * (cone.list.len() as i64 + 1) + 64;
        let mut below = Below {
            of: vec![0; components.members.count()],
            sets: Vec::new(),
        };
        let mut own = Vec::new();
        let mut sets: Vec<i32> = Vec::new();
        for &component in &order {
            own.clear();
            sets.clear();
            for &member in components.members.of(component) {
                if is_target.has(member) {
                    own.push(member);
                }
                for &target in self.step.of(member) {
                    if cut_at(cut, target) || !cone.marks.has(target) {
                        continue;
                    }
                    let child = components.of(target);
                    if child != component {
                        let known = below.get(child);
                        if known != ABSENT && !sets.contains(&known) {
                            sets.push(known);
                        }
                    }
                }
            }
            own.sort_unstable();
            let set = if sets.contains(&MANY) {
                MANY
            } else if let [only] = sets[..]
                && own
                    .iter()
                    .all(|target| below.sets[only as usize].binary_search(target).is_ok())
            {
                only
            } else if !own.is_empty() || !sets.is_empty() {
                let cost = own.len()
                    + sets
                        .iter()
                        .map(|&set| below.sets[set as usize].len())
                        .sum::<usize>();
                meter.step(cost)?;
                if cost as i64 > budget {
                    MANY
                } else {
                    budget -= cost as i64;
                    let mut union = Vec::with_capacity(cost);
                    union.extend_from_slice(&own);
                    for &set in &sets {
                        union.extend_from_slice(&below.sets[set as usize]);
                    }
                    union.sort_unstable();
                    union.dedup();
                    below.sets.push(union);
                    (below.sets.len() - 1) as i32
                }
            } else {
                ABSENT
            };
            below.set(component, set);
        }
        Ok(below)
    }

    fn collect(
        &self,
        side: &Side,
        root: i32,
        scratch: &mut Scratch,
        meter: &mut Meter,
    ) -> Result<(), Stop> {
        let known = side.below.get(side.components.of(root));
        if known != MANY {
            side.below.add_to(known, &mut scratch.found);
            return Ok(());
        }
        scratch.stack.clear();
        scratch.stack.push(root);
        while let Some(node) = scratch.stack.pop() {
            if scratch.seen.has(node) {
                continue;
            }
            scratch.seen.mark(node);
            meter.step(1)?;
            if scratch.is_target.has(node) {
                scratch.found.add(node);
            }
            let set = side.below.get(side.components.of(node));
            if set != MANY && node != root {
                side.below.add_to(set, &mut scratch.found);
                continue;
            }
            for &child in self.step.of(node) {
                if side.cone.marks.has(child)
                    && !cut_at(side.cut, child)
                    && !scratch.seen.has(child)
                {
                    scratch.stack.push(child);
                }
            }
        }
        Ok(())
    }
}
