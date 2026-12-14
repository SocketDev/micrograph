use std::cmp::Ordering;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::util::bytes::HeapBytes;
use crate::util::id_sets::IdSets;
use crate::util::list_index::ListIndex;
use crate::util::lists::{Lists, for_each_strongly_connected};
use crate::util::refine::{Rankable, rank_by_first};

/// A member's dependencies as its lockfile writes them: each position's
/// content and the positions it depends on.
pub struct Graph {
    pub contents: Vec<i32>,
    pub child_start: Vec<u32>,
    pub children: Vec<u32>,
}

impl Graph {
    pub fn new(contents: Vec<i32>, children: &[Vec<u32>]) -> Graph {
        let mut child_start = Vec::with_capacity(children.len() + 1);
        child_start.push(0);
        let mut flat = Vec::new();
        for list in children {
            flat.extend_from_slice(list);
            child_start.push(flat.len() as u32);
        }
        Graph {
            contents,
            child_start,
            children: flat,
        }
    }

    fn children_of(&self, position: u32) -> &[u32] {
        let from = self.child_start[position as usize] as usize;
        let to = self.child_start[position as usize + 1] as usize;
        &self.children[from..to]
    }
}

pub struct AddedMember {
    pub groups: Vec<u32>,
    /// Dependency ids, read in `Encoding::dependency_of`.
    pub declarations: Vec<Vec<u32>>,
    /// Per group, each asked position's dependency id, or -1 where the
    /// group's tree does not reach it.
    pub uses: Vec<Vec<i32>>,
    /// Each position no group reaches, and its dependency id.
    pub unread: Vec<(u32, u32)>,
}

pub struct EncodedGroup {
    pub direct: Vec<u32>,
    /// Sorted by from.
    pub replacements: Vec<(u32, u32)>,
}

pub struct Encoding {
    pub contents: Vec<i32>,
    pub depends_on: Vec<Vec<u32>>,
    /// A dependency id's dependency, or -1 for one no dependency stands for.
    pub dependency_of: Vec<i32>,
    pub groups: Vec<EncodedGroup>,
    pub unreached: Vec<u32>,
    /// Each member, by the order added, and dependency it declares that
    /// none of its groups reaches: listed in `unreached`.
    pub declared_unreached: Vec<(usize, u32)>,
}

struct Group {
    direct: Vec<u32>,
    reached: u32,
    used: u32,
}

struct Unreached {
    id: u32,
    // A declared position whose class no group of its member reaches: listed
    // unless a group of the member reaches its dependency. Any other entry
    // is listed unless a group reads it alike.
    listed: bool,
    member: usize,
}

/// A workspace's members, encoded in lockfile form (§5) once all are added.
/// A content is a package or member, its label, shifted left by `flags` bits,
/// plus a bit per flag.
// A key is [content, ...refs], refs sorted without repeats. A ref >= 0 is a
// package or member, read as its usual dependency; !d is the dependency d.
pub struct Workspace {
    flags: u32,
    keys: ListIndex,
    groups: Vec<Group>,
    // Each group's reached and used ids; groups that reach alike trees share
    // one copy of each set.
    sets: IdSets,
    unreached: Vec<Unreached>,
    member_groups: Vec<Vec<u32>>,
    declared: Vec<u32>,
    exact: bool,
    marks: LabelMarks,
    id_marks: Marks,
}

impl HeapBytes for Group {
    fn heap_bytes(&self) -> usize {
        self.direct.heap_bytes()
    }
}

crate::util::bytes::flat!(Unreached);

impl HeapBytes for Workspace {
    fn heap_bytes(&self) -> usize {
        self.keys.heap_bytes()
            + self.groups.heap_bytes()
            + self.sets.heap_bytes()
            + self.unreached.heap_bytes()
            + self.member_groups.heap_bytes()
            + self.declared.heap_bytes()
            + self.marks.seen.stamps.heap_bytes()
            + self.marks.through.stamps.heap_bytes()
            + self.marks.ids.heap_bytes()
            + self.id_marks.stamps.heap_bytes()
    }
}

impl Workspace {
    pub fn new(flags: u32) -> Self {
        Workspace {
            flags,
            keys: ListIndex::default(),
            groups: Vec::new(),
            sets: IdSets::default(),
            unreached: Vec::new(),
            member_groups: Vec::new(),
            declared: Vec::new(),
            exact: false,
            marks: LabelMarks::default(),
            id_marks: Marks::default(),
        }
    }

    pub fn add_member(
        &mut self,
        graph: &Graph,
        group_directs: &[Vec<u32>],
        declarations: &[u32],
        asked: &[u32],
    ) -> AddedMember {
        let mut reading = MemberReading::new(graph, self.flags);
        let size = graph.contents.len();
        let mut any_group = vec![false; size];
        let mut groups_reached: Vec<(&[u32], Vec<u32>)> = Vec::new();
        for direct in group_directs {
            let reached = reading.reach(direct);
            for &position in &reached {
                any_group[position as usize] = true;
            }
            groups_reached.push((direct, reached));
        }
        // A declared copy no group reaches may still be alike to one a group
        // reaches: both are one dependency (§5).
        let alike = declarations
            .iter()
            .any(|&position| !any_group[position as usize])
            .then(|| reading.alike());
        let class_at = |position: u32| {
            alike
                .as_ref()
                .map_or(position, |alike| alike[position as usize])
        };
        let mut read: FxHashMap<u32, Vec<u32>> = FxHashMap::default();
        for &position in declarations {
            read.insert(class_at(position), Vec::new());
        }
        let declared = !read.is_empty();
        let mut group_ids = Vec::new();
        let mut asks = Vec::new();
        // A position's slot is only trusted where `reached` holds it there, so
        // groups need not clear it.
        let mut slot_in = vec![0u32; size];
        for (direct, reached) in groups_reached {
            let ids = self.read_group(&mut reading, &reached);
            let marks = self.marks.next(reading.label_count);
            let seen_ids = self.id_marks.next(self.keys.len());
            let mut labels = Vec::new();
            let mut reached_ids = Vec::with_capacity(reached.len());
            for (slot, &position) in reached.iter().enumerate() {
                let label = reading.label_at(position);
                let id = ids[slot];
                slot_in[position as usize] = slot as u32;
                if !seen_ids.has(id as usize) {
                    seen_ids.add(id as usize);
                    reached_ids.push(id);
                }
                if !marks.seen(label) {
                    marks.see(label, id as i32);
                    labels.push(label);
                } else if marks.id_of(label) != id as i32 {
                    marks.mark_twice(label);
                }
                for &child in graph.children_of(position) {
                    marks.mark_through(reading.label_at(child));
                }
                if declared && let Some(ids) = read.get_mut(&class_at(position)) {
                    ids.push(id);
                }
            }
            let slot_of = |position: u32| {
                let slot = slot_in[position as usize] as usize;
                (reached.get(slot) == Some(&position)).then_some(slot)
            };
            let id_at = |position: u32| match slot_of(position) {
                Some(slot) => ids[slot],
                None => panic!("Position {position} is not reached"),
            };
            asks.push(
                asked
                    .iter()
                    .map(|&position| slot_of(position).map_or(-1, |slot| ids[slot] as i32))
                    .collect(),
            );
            // A used id's label is its content's, so the ids alone are kept.
            let mut used: Vec<u32> = labels
                .iter()
                .filter(|&&label| !marks.is_twice(label) && marks.is_through(label))
                .map(|&label| marks.id_of(label) as u32)
                .collect();
            let reached = self.sets.intern(&mut reached_ids);
            let used = self.sets.intern(&mut used);
            self.groups.push(Group {
                direct: distinct(direct.iter().map(|&position| id_at(position))),
                reached,
                used,
            });
            group_ids.push((self.groups.len() - 1) as u32);
        }
        let unreached: Vec<u32> = (0..size as u32)
            .filter(|&position| !any_group[position as usize])
            .collect();
        let exact_at = self.read_exact(&mut reading, &unreached);
        self.member_groups.push(group_ids.clone());
        let member = self.member_groups.len() - 1;
        for &position in &unreached {
            self.unreached.push(Unreached {
                id: exact_at(position),
                listed: read.get(&class_at(position)).is_some_and(Vec::is_empty),
                member,
            });
        }
        let declaration_ids: Vec<Vec<u32>> = declarations
            .iter()
            .map(|&position| match read.get(&class_at(position)) {
                Some(ids) if !ids.is_empty() => distinct(ids.iter().copied()),
                _ => vec![exact_at(position)],
            })
            .collect();
        self.declared.extend(declaration_ids.iter().flatten());
        AddedMember {
            groups: group_ids,
            declarations: declaration_ids,
            uses: asks,
            unread: unreached
                .iter()
                .map(|&position| (position, exact_at(position)))
                .collect(),
        }
    }

    /// `label_rank` orders the labels as §5's tie order of packages and
    /// members does, one rank per label.
    pub fn finish(&self, label_rank: &[u32]) -> Encoding {
        let (usual, class_of) = {
            let ranks = self.ranks(label_rank);
            let child_labels = self.child_labels(&ranks);
            if self.exact {
                let rank = self.reading_ranks(&ranks, &child_labels);
                let usual =
                    self.choose_usual(&rank, |a, b| rank[a as usize].cmp(&rank[b as usize]));
                let class_of = self.resolved_classes(&usual);
                (usual, class_of)
            } else {
                let identity: Vec<u32> = (0..self.keys.len() as u32).collect();
                let usual = self.choose_usual(&identity, |a, b| {
                    self.first(a, &ranks, &child_labels)
                        .cmp(&self.first(b, &ranks, &child_labels))
                });
                (usual, identity)
            }
        };
        let targets_of = |id: u32| {
            self.keys.at(id)[1..]
                .iter()
                .map(|&key_ref| target_of(key_ref, &usual))
        };
        let (representatives, dependency_of) = self.number_dependencies(&class_of, &targets_of);
        let dependency_at = |id: u32| -> u32 {
            u32::try_from(dependency_of[id as usize])
                .unwrap_or_else(|_| panic!("Dependency id {id} is not reached"))
        };
        let mut contents = Vec::with_capacity(representatives.len());
        let mut depends_on = Vec::with_capacity(representatives.len());
        for &id in &representatives {
            contents.push(self.keys.at(id)[0]);
            depends_on.push(sorted_distinct(targets_of(id).map(dependency_at)));
        }
        let encoded: Vec<EncodedGroup> = self
            .groups
            .iter()
            .map(|group| {
                let mut replacements = Vec::new();
                for to in self.sets.ids(group.used) {
                    let label = self.label_of(to);
                    let Some(&from) = usual.get(&label) else {
                        panic!("No group reaches package or member {label}");
                    };
                    let pair = (dependency_at(from), dependency_at(to));
                    if pair.0 != pair.1 {
                        replacements.push(pair);
                    }
                }
                replacements.sort_by_key(|&(from, _)| from);
                EncodedGroup {
                    direct: distinct(group.direct.iter().map(|&id| dependency_at(id))),
                    replacements,
                }
            })
            .collect();
        let (unreached, declared_unreached) =
            self.unreached_dependencies(&encoded, &depends_on, &dependency_at);
        Encoding {
            contents,
            depends_on,
            dependency_of,
            groups: encoded,
            unreached,
            declared_unreached,
        }
    }

    // Each class's dependency, numbered in the order a depth-first walk from
    // the declarations, unreached and reached sets, each from its last,
    // first meets it.
    fn number_dependencies<T: Iterator<Item = u32>>(
        &self,
        class_of: &[u32],
        targets_of: &impl Fn(u32) -> T,
    ) -> (Vec<u32>, Vec<i32>) {
        let mut dependency_of_class = vec![-1i32; self.keys.len()];
        let mut representatives: Vec<u32> = Vec::new();
        let mut pending: Vec<u32> = Vec::new();
        let mut walk = |root: u32, pending: &mut Vec<u32>| {
            pending.push(root);
            while let Some(id) = pending.pop() {
                let found = class_of[id as usize] as usize;
                if dependency_of_class[found] >= 0 {
                    continue;
                }
                dependency_of_class[found] = representatives.len() as i32;
                pending.extend(targets_of(id));
                representatives.push(id);
            }
        };
        for &id in self.declared.iter().rev() {
            walk(id, &mut pending);
        }
        for entry in self.unreached.iter().rev() {
            walk(entry.id, &mut pending);
        }
        let mut sets_seen = FxHashSet::default();
        let sets: Vec<u32> = self
            .groups
            .iter()
            .map(|group| group.reached)
            .filter(|&set| sets_seen.insert(set))
            .collect();
        let mut ids = Vec::new();
        for &set in sets.iter().rev() {
            ids.clear();
            ids.extend(self.sets.ids(set));
            for &id in ids.iter().rev() {
                walk(id, &mut pending);
            }
        }
        let dependency_of = class_of
            .iter()
            .map(|&found| dependency_of_class[found as usize])
            .collect();
        (representatives, dependency_of)
    }

    fn unreached_dependencies(
        &self,
        encoded: &[EncodedGroup],
        depends_on: &[Vec<u32>],
        dependency_at: &impl Fn(u32) -> u32,
    ) -> (Vec<u32>, Vec<(usize, u32)>) {
        let read = self.read_alike(encoded, depends_on, dependency_at);
        // A listed declaration's dependency may still be one a group of its
        // member reaches, read with a replacement below it; the document then
        // reads the declaration through that group (§5).
        let mut reached_by: Option<(usize, FxHashSet<u32>)> = None;
        let mut unreached = Vec::new();
        let mut declared = Vec::new();
        for &Unreached { id, listed, member } in &self.unreached {
            let dependency = dependency_at(id);
            let unread = listed && {
                if reached_by.as_ref().is_none_or(|&(of, _)| of != member) {
                    let mut reached = FxHashSet::default();
                    let mut sets = FxHashSet::default();
                    for &group in &self.member_groups[member] {
                        let set = self.groups[group as usize].reached;
                        if sets.insert(set) {
                            reached.extend(self.sets.ids(set).map(dependency_at));
                        }
                    }
                    reached_by = Some((member, reached));
                }
                !reached_by
                    .as_ref()
                    .is_some_and(|(_, reached)| reached.contains(&dependency))
            };
            if unread {
                declared.push((member, dependency));
            }
            if unread || !read.contains(&dependency) {
                unreached.push(dependency);
            }
        }
        declared.sort_unstable();
        declared.dedup();
        (distinct(unreached.into_iter()), declared)
    }

    // The unreached dependencies a group reads with no replacement in its
    // tree: none of its replacements' froms lies below them.
    fn read_alike(
        &self,
        encoded: &[EncodedGroup],
        depends_on: &[Vec<u32>],
        dependency_at: &impl Fn(u32) -> u32,
    ) -> FxHashSet<u32> {
        let unreached: FxHashSet<u32> = self
            .unreached
            .iter()
            .map(|entry| dependency_at(entry.id))
            .collect();
        let mut asked: Vec<(Vec<u32>, Vec<u32>)> = Vec::new();
        let mut from_ids: FxHashMap<Vec<u32>, usize> = FxHashMap::default();
        let mut seen = FxHashSet::default();
        for (group, encoded) in self.groups.iter().zip(encoded) {
            let froms: Vec<u32> = encoded.replacements.iter().map(|&(from, _)| from).collect();
            let from = *from_ids.entry(froms).or_insert_with_key(|froms| {
                asked.push((froms.clone(), Vec::new()));
                asked.len() - 1
            });
            if seen.insert((group.reached, from)) {
                asked[from].1.extend(
                    self.sets
                        .ids(group.reached)
                        .map(dependency_at)
                        .filter(|dependency| unreached.contains(dependency)),
                );
            }
        }
        // A set with no froms reads all it reaches without a walk, so it goes
        // first, and a walk is only made for dependencies no set has read.
        asked.sort_by_key(|(froms, _)| !froms.is_empty());
        let parents = parents_of(depends_on);
        let mut below = Marks::default();
        let mut pending = Vec::new();
        let mut read = FxHashSet::default();
        for (froms, mut dependencies) in asked {
            dependencies.retain(|dependency| !read.contains(dependency));
            if dependencies.is_empty() {
                continue;
            }
            let below = below.next(depends_on.len());
            pending.extend_from_slice(&froms);
            while let Some(next) = pending.pop() {
                if !below.has(next as usize) {
                    below.add(next as usize);
                    pending.extend(parents.of(next as i32).iter().map(|&parent| parent as u32));
                }
            }
            read.extend(
                dependencies
                    .into_iter()
                    .filter(|&dependency| !below.has(dependency as usize)),
            );
        }
        read
    }

    // Readings that share a class are alike; `compare` breaks ties.
    fn choose_usual(
        &self,
        class_of: &[u32],
        compare: impl Fn(u32, u32) -> Ordering,
    ) -> FxHashMap<u32, u32> {
        let size = self.keys.len();
        let mut count = vec![0u32; size];
        let mut counted = vec![0usize; size];
        let mut representatives = Vec::new();
        for (index, group) in self.groups.iter().enumerate() {
            for id in self.sets.ids(group.reached) {
                let found = class_of[id as usize] as usize;
                if counted[found] != index + 1 {
                    counted[found] = index + 1;
                    if count[found] == 0 {
                        representatives.push(id);
                    }
                    count[found] += 1;
                }
            }
        }
        let mut usual: FxHashMap<u32, u32> = FxHashMap::default();
        for id in representatives {
            let times = count[class_of[id as usize] as usize];
            let label = self.label_of(id);
            let better = match usual.get(&label) {
                None => true,
                Some(&best) => {
                    let best_times = count[class_of[best as usize] as usize];
                    times > best_times || (times == best_times && compare(id, best).is_lt())
                }
            };
            if better {
                usual.insert(label, id);
            }
        }
        usual
    }

    // §5's tie order: a ref to a package or member sorts before any exact ref.
    fn reading_ranks(&self, label_rank: &[u32], child_labels: &Lists) -> Vec<u32> {
        let mut nodes = Rankable::new();
        for id in 0..self.keys.len() as u32 {
            for &key_ref in &self.keys.at(id)[1..] {
                nodes.target(if key_ref >= 0 {
                    !(label_rank[key_ref as usize] as i32)
                } else {
                    !key_ref
                });
            }
            nodes.end_list(false);
            nodes.end_node();
        }
        rank_by_first(
            &nodes,
            (0..self.keys.len() as u32).map(|id| self.first(id, label_rank, child_labels)),
        )
    }

    // The labels the keys name, ranked apart in the order of `label_rank`.
    fn ranks(&self, label_rank: &[u32]) -> Vec<u32> {
        let mut labels = Vec::new();
        let mut labels_seen = FxHashSet::default();
        for id in 0..self.keys.len() as u32 {
            let own = self.label_of(id);
            if labels_seen.insert(own) {
                labels.push(own);
            }
            for &key_ref in &self.keys.at(id)[1..] {
                let label = self.ref_label(key_ref);
                if labels_seen.insert(label) {
                    labels.push(label);
                }
            }
        }
        labels.sort_by_key(|&label| label_rank[label as usize]);
        let mut rank = vec![0u32; labels.iter().max().map_or(0, |&most| most as usize + 1)];
        for (at, &label) in labels.iter().enumerate() {
            rank[label as usize] = at as u32;
        }
        rank
    }

    // Contents of one label differ only in their flag bits, so they compare
    // as numbers.
    fn first<'a>(
        &self,
        id: u32,
        label_rank: &[u32],
        child_labels: &'a Lists,
    ) -> (u32, &'a [i32], i32) {
        (
            label_rank[self.label_of(id) as usize],
            child_labels.of(id as i32),
            self.keys.at(id)[0],
        )
    }

    fn child_labels(&self, label_rank: &[u32]) -> Lists {
        let mut lists = Lists::default();
        for id in 0..self.keys.len() as u32 {
            let from = lists.targets.len();
            lists.targets.extend(
                self.keys.at(id)[1..]
                    .iter()
                    .map(|&key_ref| label_rank[self.ref_label(key_ref) as usize] as i32),
            );
            let labels = &mut lists.targets[from..];
            labels.sort_unstable();
            let kept = dedup(labels);
            lists.targets.truncate(from + kept);
            lists.start.push(lists.targets.len() as i32);
        }
        lists
    }

    fn resolved_classes(&self, usual: &FxHashMap<u32, u32>) -> Vec<u32> {
        let mut nodes = Rankable::new();
        for id in 0..self.keys.len() as u32 {
            for &key_ref in &self.keys.at(id)[1..] {
                nodes.target(target_of(key_ref, usual) as i32);
            }
            nodes.end_list(false);
            nodes.end_node();
        }
        rank_by_first(
            &nodes,
            (0..self.keys.len() as u32).map(|id| self.keys.at(id)[0]),
        )
    }

    // A package or member the group reaches as two dependencies gets exact
    // refs. The ids are in the order of `reached`.
    fn read_group(&mut self, reading: &mut MemberReading, reached: &[u32]) -> Vec<u32> {
        let plain_ids: Vec<u32> = reached
            .iter()
            .map(|&position| reading.plain_id(position, &mut self.keys))
            .collect();
        if self.labels_twice(reached, reading, &plain_ids).is_empty() {
            return plain_ids;
        }
        let alike = reading.alike();
        let classes: Vec<u32> = reached
            .iter()
            .map(|&position| alike[position as usize])
            .collect();
        let twice = self.labels_twice(reached, reading, &classes);
        let mut slot_of: FxHashMap<u32, u32> = FxHashMap::default();
        let mut representatives = Vec::new();
        for &position in reached {
            slot_of.entry(alike[position as usize]).or_insert_with(|| {
                representatives.push(position);
                (representatives.len() - 1) as u32
            });
        }
        let slot = |position: u32| match slot_of.get(&alike[position as usize]) {
            Some(&slot) => slot,
            None => panic!("Position {position} is not reached"),
        };
        let mut edges = Lists::default();
        for &position in &representatives {
            for &child in reading.graph.children_of(position) {
                if twice.contains(&reading.label_at(child)) {
                    edges.targets.push(slot(child) as i32);
                }
            }
            edges.start.push(edges.targets.len() as i32);
        }
        let mut id_of = vec![0u32; representatives.len()];
        self.intern_components(&edges, &mut id_of, |index, id_of| {
            reading.key(representatives[index], |child, label| {
                if twice.contains(&label) {
                    !(id_of[slot(child) as usize] as i32)
                } else {
                    label as i32
                }
            })
        });
        reached
            .iter()
            .map(|&position| id_of[slot(position) as usize])
            .collect()
    }

    fn read_exact(
        &mut self,
        reading: &mut MemberReading,
        starts: &[u32],
    ) -> impl Fn(u32) -> u32 + use<> {
        let positions = reading.reach(starts);
        let mut local: FxHashMap<u32, u32> = FxHashMap::default();
        for (index, &position) in positions.iter().enumerate() {
            local.insert(position, index as u32);
        }
        let index_of = move |position: u32| match local.get(&position) {
            Some(&index) => index,
            None => panic!("Position {position} is not read exactly"),
        };
        let mut edges = Lists::default();
        for &position in &positions {
            edges.targets.extend(
                reading
                    .graph
                    .children_of(position)
                    .iter()
                    .map(|&child| index_of(child) as i32),
            );
            edges.start.push(edges.targets.len() as i32);
        }
        let mut id_of = vec![0u32; positions.len()];
        self.intern_components(&edges, &mut id_of, |index, id_of| {
            reading.key(positions[index], |child, _| {
                !(id_of[index_of(child) as usize] as i32)
            })
        });
        move |position| id_of[index_of(position) as usize]
    }

    // A cycle's ids are numbered apart, then their keys filled in; finish finds
    // alike ones again.
    fn intern_components(
        &mut self,
        edges: &Lists,
        ids: &mut [u32],
        key_of: impl Fn(usize, &[u32]) -> Vec<i32>,
    ) {
        let keys = &mut self.keys;
        let exact = &mut self.exact;
        let mut key_with_refs = |node: usize, ids: &[u32]| {
            let key = key_of(node, ids);
            if key[1..].iter().any(|&key_ref| key_ref < 0) {
                *exact = true;
            }
            key
        };
        for_each_strongly_connected(edges, &mut |members| {
            let only = members[0];
            if members.len() == 1 && !edges.of(only).contains(&only) {
                let key = key_with_refs(only as usize, ids);
                ids[only as usize] = keys.intern(&key);
                return;
            }
            for &node in members.iter() {
                ids[node as usize] = keys.add(&[-1]);
            }
            for &node in members.iter() {
                let key = key_with_refs(node as usize, ids);
                keys.replace(ids[node as usize], &key);
            }
        });
    }

    fn label_of(&self, id: u32) -> u32 {
        (self.keys.at(id)[0] >> self.flags) as u32
    }

    fn ref_label(&self, key_ref: i32) -> u32 {
        if key_ref >= 0 {
            key_ref as u32
        } else {
            self.label_of(!key_ref as u32)
        }
    }

    fn labels_twice(
        &mut self,
        reached: &[u32],
        reading: &MemberReading,
        classes: &[u32],
    ) -> FxHashSet<u32> {
        let marks = self.marks.next(reading.label_count);
        let mut twice = FxHashSet::default();
        for (&position, &id) in reached.iter().zip(classes) {
            let label = reading.label_at(position);
            if !marks.seen(label) {
                marks.see(label, id as i32);
            } else if marks.id_of(label) != id as i32 {
                twice.insert(label);
            }
        }
        twice
    }
}

fn parents_of(depends_on: &[Vec<u32>]) -> Lists {
    let mut start = vec![0i32; depends_on.len() + 1];
    for targets in depends_on {
        for &target in targets {
            start[target as usize + 1] += 1;
        }
    }
    for at in 1..start.len() {
        start[at] += start[at - 1];
    }
    let mut next = start.clone();
    let mut targets = vec![0i32; *start.last().unwrap_or(&0) as usize];
    for (node, children) in depends_on.iter().enumerate() {
        for &child in children {
            targets[next[child as usize] as usize] = node as i32;
            next[child as usize] += 1;
        }
    }
    Lists { start, targets }
}

// Starting a pass clears the last one's marks.
#[derive(Default)]
struct Marks {
    stamps: Vec<u32>,
    turn: u32,
}

impl Marks {
    fn next(&mut self, size: usize) -> &mut Self {
        if size > self.stamps.len() {
            self.stamps.resize(size.max(self.stamps.len() * 2), 0);
        }
        self.turn += 1;
        self
    }

    fn has(&self, index: usize) -> bool {
        self.stamps[index] == self.turn
    }

    fn add(&mut self, index: usize) {
        self.stamps[index] = self.turn;
    }
}

#[derive(Default)]
struct LabelMarks {
    seen: Marks,
    through: Marks,
    ids: Vec<i32>,
}

impl LabelMarks {
    fn next(&mut self, labels: usize) -> &mut Self {
        self.seen.next(labels);
        self.through.next(labels);
        if labels > self.ids.len() {
            self.ids.resize(labels.max(self.ids.len() * 2), 0);
        }
        self
    }

    fn seen(&self, label: u32) -> bool {
        self.seen.has(label as usize)
    }

    fn see(&mut self, label: u32, id: i32) {
        self.seen.add(label as usize);
        self.ids[label as usize] = id;
    }

    fn id_of(&self, label: u32) -> i32 {
        self.ids[label as usize]
    }

    // Ids are never negative.
    fn mark_twice(&mut self, label: u32) {
        self.ids[label as usize] = -1;
    }

    fn is_twice(&self, label: u32) -> bool {
        self.ids[label as usize] < 0
    }

    fn mark_through(&mut self, label: u32) {
        self.through.add(label as usize);
    }

    fn is_through(&self, label: u32) -> bool {
        self.through.has(label as usize)
    }
}

struct MemberReading<'g> {
    graph: &'g Graph,
    stamp: Vec<u32>,
    // The same in every group of the member.
    plain_ids: Vec<i32>,
    turn: u32,
    labels: Vec<u32>,
    label_count: usize,
    alike: Option<Rc<[u32]>>,
}

impl<'g> MemberReading<'g> {
    fn new(graph: &'g Graph, flags: u32) -> Self {
        let size = graph.contents.len();
        let labels: Vec<u32> = graph
            .contents
            .iter()
            .map(|&content| (content >> flags) as u32)
            .collect();
        let label_count = labels.iter().max().map_or(0, |&top| top as usize + 1);
        MemberReading {
            graph,
            stamp: vec![0; size],
            plain_ids: vec![-1; size],
            turn: 0,
            labels,
            label_count,
            alike: None,
        }
    }

    fn plain_id(&mut self, position: u32, keys: &mut ListIndex) -> u32 {
        let known = self.plain_ids[position as usize];
        if known >= 0 {
            return known as u32;
        }
        let id = keys.intern(&self.key(position, |_, label| label as i32));
        self.plain_ids[position as usize] = id as i32;
        id
    }

    fn label_at(&self, position: u32) -> u32 {
        self.labels[position as usize]
    }

    fn alike(&mut self) -> Rc<[u32]> {
        let graph = self.graph;
        let alike = self.alike.get_or_insert_with(|| {
            let size = graph.contents.len();
            let nodes = Rankable {
                size,
                lists_at: (0..=size as u32).collect(),
                ordered: vec![false; size],
                targets_at: graph.child_start.clone(),
                targets: graph.children.iter().map(|&child| child as i32).collect(),
            };
            rank_by_first(&nodes, graph.contents.iter().copied()).into()
        });
        alike.clone()
    }

    fn reach(&mut self, starts: &[u32]) -> Vec<u32> {
        self.turn += 1;
        let turn = self.turn;
        let mut reached = Vec::new();
        let mut pending = starts.to_vec();
        while let Some(position) = pending.pop() {
            if self.stamp[position as usize] == turn {
                continue;
            }
            self.stamp[position as usize] = turn;
            reached.push(position);
            pending.extend_from_slice(self.graph.children_of(position));
        }
        reached
    }

    fn key(&self, position: u32, mut ref_of: impl FnMut(u32, u32) -> i32) -> Vec<i32> {
        let mut key = Vec::with_capacity(self.graph.children_of(position).len() + 1);
        key.push(self.graph.contents[position as usize]);
        for &child in self.graph.children_of(position) {
            key.push(ref_of(child, self.label_at(child)));
        }
        key[1..].sort_unstable();
        let kept = dedup(&mut key[1..]);
        key.truncate(1 + kept);
        key
    }
}

// Keeps each value of a sorted slice once at its front; gives how many.
fn dedup(values: &mut [i32]) -> usize {
    let mut kept = 0;
    for at in 0..values.len() {
        if kept == 0 || values[kept - 1] != values[at] {
            values[kept] = values[at];
            kept += 1;
        }
    }
    kept
}

fn distinct(values: impl Iterator<Item = u32>) -> Vec<u32> {
    let mut seen = FxHashSet::default();
    values.filter(|&value| seen.insert(value)).collect()
}

fn sorted_distinct(values: impl Iterator<Item = u32>) -> Vec<u32> {
    let mut sorted: Vec<u32> = values.collect();
    sorted.sort_unstable();
    sorted.dedup();
    sorted
}

fn target_of(key_ref: i32, usual: &FxHashMap<u32, u32>) -> u32 {
    if key_ref < 0 {
        return !key_ref as u32;
    }
    match usual.get(&(key_ref as u32)) {
        Some(&target) => target,
        None => panic!("No group reaches package or member {key_ref}"),
    }
}
