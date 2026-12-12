use std::cmp::Ordering;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::util::list_index::ListIndex;
use crate::util::lists::{Lists, for_each_strongly_connected};
use crate::util::refine::{Rankable, rank_in_order};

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

/// How contents name packages or members, and §5's tie order of both.
pub trait Order {
    fn label_of(&self, content: i32) -> u32;
    fn compare_labels(&self, a: u32, b: u32) -> Ordering;
    fn compare_contents(&self, a: i32, b: i32) -> Ordering;
}

/// Contents as a label shifted left by `flags` bits, plus a bit per flag;
/// labels in the order of their `rank`, contents by label then flag bits.
pub struct FlaggedOrder {
    pub flags: u32,
    pub rank: Vec<u32>,
}

impl Order for FlaggedOrder {
    fn label_of(&self, content: i32) -> u32 {
        (content >> self.flags) as u32
    }

    fn compare_labels(&self, a: u32, b: u32) -> Ordering {
        self.rank[a as usize].cmp(&self.rank[b as usize])
    }

    fn compare_contents(&self, a: i32, b: i32) -> Ordering {
        let mask = (1 << self.flags) - 1;
        self.compare_labels(self.label_of(a), self.label_of(b))
            .then_with(|| (a & mask).cmp(&(b & mask)))
    }
}

pub struct AddedMember {
    pub groups: Vec<u32>,
    /// Dependency ids, read in `Encoding::dependency_of`.
    pub declarations: Vec<Vec<u32>>,
    /// Per group, each asked position's dependency id, or -1 where the
    /// group's tree does not reach it.
    pub uses: Vec<Vec<i32>>,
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
}

struct Group {
    direct: Vec<u32>,
    reached: u32,
    used_labels: u32,
    used_ids: u32,
}

struct Unreached {
    id: u32,
    // A declaration's that no group of its member reaches, read only as
    // unreached; any other is dropped where a group reads it alike.
    listed: bool,
    member: usize,
}

struct Ranks {
    label: Vec<u32>,
    content: Vec<u32>,
}

/// A workspace's members, encoded in lockfile form (§5) once all are added.
// A key is [content, ...refs], refs sorted without repeats. A ref >= 0 is a
// package or member, read as its usual dependency; !d is the dependency d.
pub struct Workspace<O: Order> {
    order: O,
    keys: ListIndex,
    groups: Vec<Group>,
    // Groups that reach alike trees share one copy of each list.
    lists: ListIndex,
    unreached: Vec<Unreached>,
    member_groups: Vec<Vec<u32>>,
    declared: Vec<u32>,
    exact: bool,
    marks: LabelMarks,
    id_marks: Marks,
}

impl<O: Order> Workspace<O> {
    pub fn new(order: O) -> Self {
        Workspace {
            order,
            keys: ListIndex::default(),
            groups: Vec::new(),
            lists: ListIndex::default(),
            unreached: Vec::new(),
            member_groups: Vec::new(),
            declared: Vec::new(),
            exact: false,
            marks: LabelMarks::default(),
            id_marks: Marks::default(),
        }
    }

    pub fn order_mut(&mut self) -> &mut O {
        &mut self.order
    }

    pub fn add_member(
        &mut self,
        graph: &Graph,
        group_directs: &[Vec<u32>],
        declarations: &[u32],
        asked: &[u32],
    ) -> AddedMember {
        let mut reading = MemberReading::new(graph, &self.order);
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
            .then(|| reading.alike().to_vec());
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
                    reached_ids.push(id as i32);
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
            let mut used_labels = Vec::new();
            let mut used_ids = Vec::new();
            for &label in &labels {
                if !marks.is_twice(label) && marks.is_through(label) {
                    used_labels.push(label as i32);
                    used_ids.push(marks.id_of(label));
                }
            }
            let reached_list = self.lists.intern(&reached_ids);
            let used_labels = self.lists.intern(&used_labels);
            let used_ids = self.lists.intern(&used_ids);
            self.groups.push(Group {
                direct: distinct(direct.iter().map(|&position| id_at(position))),
                reached: reached_list,
                used_labels,
                used_ids,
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
        }
    }

    pub fn finish(&self) -> Encoding {
        let ranks = self.ranks();
        let child_labels = self.child_labels(&ranks.label);
        let usual = if self.exact {
            let rank = self.reading_ranks(&ranks, &child_labels);
            self.choose_usual(&rank, |a, b| rank[a as usize].cmp(&rank[b as usize]))
        } else {
            let identity: Vec<u32> = (0..self.keys.len() as u32).collect();
            self.choose_usual(&identity, |a, b| {
                self.compare_first(a, b, &ranks, &child_labels)
            })
        };
        let class_of = if self.exact {
            self.resolved_classes(&usual)
        } else {
            (0..self.keys.len() as u32).collect()
        };
        let targets_of = |id: u32| -> Vec<u32> {
            self.keys.at(id)[1..]
                .iter()
                .map(|&key_ref| target_of(key_ref, &usual))
                .collect()
        };

        let mut dependency_of_class = vec![-1i32; self.keys.len()];
        let mut representatives: Vec<(u32, Vec<u32>)> = Vec::new();
        let mut pending: Vec<u32> = Vec::new();
        let mut lists_seen = FxHashSet::default();
        for group in &self.groups {
            if lists_seen.insert(group.reached) {
                pending.extend(self.lists.at(group.reached).iter().map(|&id| id as u32));
            }
        }
        pending.extend(self.unreached.iter().map(|entry| entry.id));
        pending.extend_from_slice(&self.declared);
        while let Some(id) = pending.pop() {
            let found = class_of[id as usize] as usize;
            if dependency_of_class[found] >= 0 {
                continue;
            }
            let targets = targets_of(id);
            dependency_of_class[found] = representatives.len() as i32;
            pending.extend_from_slice(&targets);
            representatives.push((id, targets));
        }
        let dependency_of: Vec<i32> = class_of
            .iter()
            .map(|&found| dependency_of_class[found as usize])
            .collect();
        let dependency_at = |id: u32| -> u32 {
            u32::try_from(dependency_of[id as usize])
                .unwrap_or_else(|_| panic!("Dependency id {id} is not reached"))
        };
        let mut contents = Vec::with_capacity(representatives.len());
        let mut depends_on = Vec::with_capacity(representatives.len());
        for (id, targets) in &representatives {
            contents.push(self.keys.at(*id)[0]);
            depends_on.push(sorted_distinct(
                targets.iter().map(|&target| dependency_at(target)),
            ));
        }
        let encoded: Vec<EncodedGroup> = self
            .groups
            .iter()
            .map(|group| {
                let used_labels = self.lists.at(group.used_labels);
                let used_ids = self.lists.at(group.used_ids);
                let mut replacements = Vec::new();
                for (&label, &to) in used_labels.iter().zip(used_ids) {
                    let Some(&from) = usual.get(&(label as u32)) else {
                        panic!("No group reaches package or member {label}");
                    };
                    let pair = (dependency_at(from), dependency_at(to as u32));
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
        let mut read_alike = ReadAlike::new(self, &encoded, &depends_on, &dependency_at);
        // A listed declaration's dependency may still be one a group of its
        // member reaches, read with a replacement below it; the document then
        // reads the declaration through that group (§5).
        let mut reached_by: FxHashMap<usize, FxHashSet<u32>> = FxHashMap::default();
        let mut unreached = Vec::new();
        for &Unreached { id, listed, member } in &self.unreached {
            let dependency = dependency_at(id);
            let unread = listed
                && !reached_by
                    .entry(member)
                    .or_insert_with(|| {
                        let mut reached = FxHashSet::default();
                        let mut lists = FxHashSet::default();
                        for &group in &self.member_groups[member] {
                            let list = self.groups[group as usize].reached;
                            if lists.insert(list) {
                                reached.extend(
                                    self.lists
                                        .at(list)
                                        .iter()
                                        .map(|&id| dependency_at(id as u32)),
                                );
                            }
                        }
                        reached
                    })
                    .contains(&dependency);
            if unread || !read_alike.reads(dependency) {
                unreached.push(dependency);
            }
        }
        Encoding {
            contents,
            depends_on,
            dependency_of,
            groups: encoded,
            unreached: distinct(unreached.into_iter()),
        }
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
            for &id in self.lists.at(group.reached) {
                let found = class_of[id as usize] as usize;
                if counted[found] != index + 1 {
                    counted[found] = index + 1;
                    if count[found] == 0 {
                        representatives.push(id as u32);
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
    fn reading_ranks(&self, ranks: &Ranks, child_labels: &Lists) -> Vec<u32> {
        let mut nodes = Rankable::new();
        for id in 0..self.keys.len() as u32 {
            for &key_ref in &self.keys.at(id)[1..] {
                nodes.target(if key_ref >= 0 {
                    !(ranks.label[key_ref as usize] as i32)
                } else {
                    !key_ref
                });
            }
            nodes.end_list(false);
            nodes.end_node();
        }
        rank_in_order(&nodes, |a, b| self.compare_first(a, b, ranks, child_labels))
    }

    fn ranks(&self) -> Ranks {
        let mut contents = Vec::new();
        let mut contents_seen = FxHashSet::default();
        let mut labels = Vec::new();
        let mut labels_seen = FxHashSet::default();
        for id in 0..self.keys.len() as u32 {
            let key = self.keys.at(id);
            if contents_seen.insert(key[0]) {
                contents.push(key[0]);
            }
            let own = self.label_of(id);
            if labels_seen.insert(own) {
                labels.push(own);
            }
            for &key_ref in &key[1..] {
                let label = self.ref_label(key_ref);
                if labels_seen.insert(label) {
                    labels.push(label);
                }
            }
        }
        labels.sort_by(|&a, &b| self.order.compare_labels(a, b));
        let mut label = vec![0u32; labels.iter().max().map_or(0, |&most| most as usize + 1)];
        for (rank, &at) in labels.iter().enumerate() {
            label[at as usize] = rank as u32;
        }
        contents.sort_by(|&a, &b| {
            label[self.order.label_of(a) as usize]
                .cmp(&label[self.order.label_of(b) as usize])
                .then_with(|| self.order.compare_contents(a, b))
        });
        let mut content = vec![0u32; contents.iter().max().map_or(0, |&most| most as usize + 1)];
        for (rank, &at) in contents.iter().enumerate() {
            content[at as usize] = rank as u32;
        }
        Ranks { label, content }
    }

    fn compare_first(&self, a: u32, b: u32, ranks: &Ranks, child_labels: &Lists) -> Ordering {
        ranks.label[self.label_of(a) as usize]
            .cmp(&ranks.label[self.label_of(b) as usize])
            .then_with(|| child_labels.of(a as i32).cmp(child_labels.of(b as i32)))
            .then_with(|| {
                ranks.content[self.keys.at(a)[0] as usize]
                    .cmp(&ranks.content[self.keys.at(b)[0] as usize])
            })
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
        rank_in_order(&nodes, |a, b| self.keys.at(a)[0].cmp(&self.keys.at(b)[0]))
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
        let alike = reading.alike().to_vec();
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
    ) -> impl Fn(u32) -> u32 + use<O> {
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
        self.order.label_of(self.keys.at(id)[0])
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

/// Whether a group reads a dependency with no replacement in its tree.
struct ReadAlike {
    any: bool,
    // Each distinct set of a group's replacements' froms.
    froms: Vec<Vec<u32>>,
    readings: FxHashMap<u32, FxHashSet<usize>>,
    parents: Option<Lists>,
    ancestors: Vec<Option<Vec<bool>>>,
    size: usize,
}

impl ReadAlike {
    fn new<O: Order>(
        workspace: &Workspace<O>,
        encoded: &[EncodedGroup],
        depends_on: &[Vec<u32>],
        dependency_at: &impl Fn(u32) -> u32,
    ) -> ReadAlike {
        let mut read_alike = ReadAlike {
            any: !workspace.unreached.is_empty(),
            froms: Vec::new(),
            readings: FxHashMap::default(),
            parents: None,
            ancestors: Vec::new(),
            size: depends_on.len(),
        };
        if !read_alike.any {
            return read_alike;
        }
        let mut from_ids: FxHashMap<Vec<u32>, usize> = FxHashMap::default();
        for (group, encoded) in workspace.groups.iter().zip(encoded) {
            let key: Vec<u32> = encoded.replacements.iter().map(|&(from, _)| from).collect();
            let from = *from_ids.entry(key).or_insert_with_key(|key| {
                read_alike.froms.push(key.clone());
                read_alike.froms.len() - 1
            });
            for &id in workspace.lists.at(group.reached) {
                read_alike
                    .readings
                    .entry(dependency_at(id as u32))
                    .or_default()
                    .insert(from);
            }
        }
        read_alike.ancestors = vec![None; read_alike.froms.len()];
        let mut parents: Vec<Vec<u32>> = vec![Vec::new(); depends_on.len()];
        for (node, targets) in depends_on.iter().enumerate() {
            for &target in targets {
                parents[target as usize].push(node as u32);
            }
        }
        let mut lists = Lists::default();
        for list in parents {
            lists
                .targets
                .extend(list.iter().map(|&parent| parent as i32));
            lists.start.push(lists.targets.len() as i32);
        }
        read_alike.parents = Some(lists);
        read_alike
    }

    fn reads(&mut self, dependency: u32) -> bool {
        if !self.any {
            return false;
        }
        let Some(froms) = self.readings.get(&dependency) else {
            return false;
        };
        let froms: Vec<usize> = froms.iter().copied().collect();
        froms.into_iter().any(|from| {
            self.froms[from].is_empty() || !self.ancestors_of(from)[dependency as usize]
        })
    }

    fn ancestors_of(&mut self, from: usize) -> &[bool] {
        if self.ancestors[from].is_none() {
            let parents = self
                .parents
                .as_ref()
                .expect("parents are read with the groups");
            let mut found = vec![false; self.size];
            let mut pending: Vec<u32> = self.froms[from].clone();
            while let Some(next) = pending.pop() {
                if !found[next as usize] {
                    found[next as usize] = true;
                    pending.extend(parents.of(next as i32).iter().map(|&parent| parent as u32));
                }
            }
            self.ancestors[from] = Some(found);
        }
        self.ancestors[from].as_deref().unwrap_or(&[])
    }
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
    alike: Option<Vec<u32>>,
}

impl<'g> MemberReading<'g> {
    fn new(graph: &'g Graph, order: &impl Order) -> Self {
        let size = graph.contents.len();
        let labels: Vec<u32> = graph
            .contents
            .iter()
            .map(|&content| order.label_of(content))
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

    fn alike(&mut self) -> &[u32] {
        let graph = self.graph;
        self.alike.get_or_insert_with(|| {
            let size = graph.contents.len();
            let nodes = Rankable {
                size,
                lists_at: (0..=size as u32).collect(),
                ordered: vec![false; size],
                targets_at: graph.child_start.clone(),
                targets: graph.children.iter().map(|&child| child as i32).collect(),
            };
            rank_in_order(&nodes, |a, b| {
                graph.contents[a as usize].cmp(&graph.contents[b as usize])
            })
        })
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
