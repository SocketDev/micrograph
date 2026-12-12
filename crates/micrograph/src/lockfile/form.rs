use std::cmp::Ordering;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::document::NodeProblem;
use crate::graph::records::Records;
use crate::lockfile::encoding::{Encoding, Graph, Order, Workspace};
use crate::spec::{Extension, Param, Spec};
use crate::util::js::compare_code_units;
use crate::util::refine::{Rankable, rank_in_order};
use crate::work::{Done, error};

/// The paths of the overlay the extension's `declarations` names: each
/// path's node positions, a level after another.
pub struct Declared<'a> {
    pub levels: Vec<i32>,
    pub paths: &'a [i32],
}

struct Shape {
    scope: i32,
    members: usize,
    member: i32,
    groups: usize,
    group: i32,
    group_name: String,
    unreached: usize,
    direct: usize,
    replacements: usize,
    from: usize,
    to: usize,
    dependency: i32,
    depends_on: usize,
    via: usize,
    flags: Vec<usize>,
    labels: Vec<i32>,
    declarations: String,
}

/// W13 as the spec's `lockfileForm` extension states it.
pub struct LockfileForm {
    pub rule: String,
    shape: Shape,
}

struct Params<'a> {
    spec: &'a Spec,
    extension: &'a Extension,
}

impl Params<'_> {
    fn fail<T>(&self, detail: String) -> Done<T> {
        error(format!("Spec extension {}: {detail}", self.extension.name))
    }

    fn param(&self, name: &str) -> Option<&Param> {
        let params = &self.extension.params;
        params
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }

    fn text(&self, name: &str) -> Done<&str> {
        match self.param(name) {
            Some(Param::One(value)) => Ok(value),
            _ => self.fail(format!("has no {name}")),
        }
    }

    fn texts(&self, name: &str) -> Done<&[String]> {
        match self.param(name) {
            Some(Param::Many(values)) => Ok(values),
            _ => self.fail(format!("has no list {name}")),
        }
    }

    fn kind(&self, name: &str) -> Done<i32> {
        match self.spec.kind_named(self.text(name)?) {
            Some(kind) => Ok(kind as i32),
            None => self.fail(format!("names no kind for {name}")),
        }
    }

    fn kinds(&self, name: &str) -> Done<Vec<i32>> {
        self.texts(name)?
            .iter()
            .map(|kind| match self.spec.kind_named(kind) {
                Some(kind) => Ok(kind as i32),
                None => self.fail(format!("names no kind {kind}")),
            })
            .collect()
    }

    fn slot(&self, kind: i32, name: &str) -> Done<usize> {
        let role = self.text(name)?;
        match self.spec.kind(kind).and_then(|kind| kind.role(role)) {
            Some(slot) => Ok(slot),
            None => self.fail(format!("names no slot {role}")),
        }
    }

    fn target_of(&self, kind: i32, slot: usize) -> i32 {
        self.spec
            .kind(kind)
            .and_then(|kind| kind.forms[kind.default_form].slots.get(slot))
            .map_or(-1, |slot| slot.target_kind)
    }

    fn flags(&self, kind: i32, name: &str) -> Done<Vec<usize>> {
        let names = self
            .spec
            .kind(kind)
            .map_or(&[][..], |kind| &kind.flag_names);
        self.texts(name)?
            .iter()
            .map(|flag| match names.iter().position(|known| known == flag) {
                Some(at) => Ok(at),
                None => self.fail(format!("names no flag {flag}")),
            })
            .collect()
    }

    fn walk(&self, name: &str) -> Done<&crate::spec::Walk> {
        match self.spec.walk(self.text(name)?) {
            Some(walk) => Ok(walk),
            None => self.fail(format!("names no walk for {name}")),
        }
    }

    fn expect(&self, holds: bool, detail: &str) -> Done<()> {
        if holds {
            Ok(())
        } else {
            self.fail(detail.to_string())
        }
    }
}

impl LockfileForm {
    pub const NAME: &str = "lockfileForm";

    pub fn bind(spec: &Spec, extension: &Extension) -> Done<LockfileForm> {
        let params = Params { spec, extension };
        let scope = params.kind("scope")?;
        let members = params.slot(scope, "members")?;
        let member = params.target_of(scope, members);
        let groups = params.slot(member, "groups")?;
        let walk = params.walk("walk")?;
        let unreached = params.walk("unreached")?;
        params.expect(
            walk.from == params.target_of(member, groups),
            "walks from no group its members list",
        )?;
        params.expect(walk.rewrite.is_some(), "walks with no replacements")?;
        params.expect(
            unreached.from == scope && unreached.node == walk.node && unreached.step == walk.step,
            "reads its unreached otherwise than its groups",
        )?;
        let via = params.slot(walk.node, "via")?;
        let Some(rewrite) = walk.rewrite else {
            return params.fail("walks with no replacements".into());
        };
        let shape = Shape {
            scope,
            members,
            member,
            groups,
            group: walk.from,
            group_name: spec
                .kind(walk.from)
                .map_or_else(String::new, |kind| kind.name.clone()),
            unreached: unreached.roots,
            direct: walk.roots,
            replacements: rewrite.slot,
            from: rewrite.from,
            to: rewrite.to,
            dependency: walk.node,
            depends_on: walk.step,
            via,
            flags: params.flags(walk.node, "flags")?,
            labels: params.kinds("labels")?,
            declarations: params.text("declarations")?.to_string(),
        };
        Ok(LockfileForm {
            rule: extension.rule.clone(),
            shape,
        })
    }

    /// The overlay whose paths `breaks` reads which `unreached` a workspace lists by.
    pub fn declarations(&self) -> &str {
        &self.shape.declarations
    }

    /// Costs the size of every group's tree, not of the document. Without
    /// `declared`, which unreached a workspace lists is not checked.
    pub fn breaks(
        &self,
        spec: &Spec,
        records: &Records,
        declared: Option<&Declared>,
    ) -> Done<Vec<NodeProblem>> {
        let shape = &self.shape;
        let of_kind = |kind: i32| -> Vec<i32> {
            (0..records.size as i32)
                .filter(|&at| records.kind_of(at) == kind)
                .collect()
        };
        let groups_of_kind = of_kind(shape.group);
        let doc = Document {
            spec,
            records,
            shape,
            declared_by: declared.map(|declared| DeclaredBy::new(shape, declared)),
            groups: &groups_of_kind,
        };
        let labels = Labels::new(&doc, &of_kind(shape.dependency))?;
        let mut problems = Vec::new();
        for workspace in of_kind(shape.scope) {
            if let Some(detail) = doc.lockfile_form_break(&labels, workspace) {
                problems.push(NodeProblem::at(&self.rule, workspace as usize, detail));
            }
        }
        Ok(problems)
    }
}

struct DeclaredBy {
    by_member: FxHashMap<(i32, i32), Vec<i32>>,
}

impl DeclaredBy {
    fn new(shape: &Shape, declared: &Declared) -> DeclaredBy {
        let level = |kind: i32| declared.levels.iter().position(|&level| level == kind);
        let mut by_member: FxHashMap<(i32, i32), Vec<i32>> = FxHashMap::default();
        let width = declared.levels.len();
        if let (Some(scope), Some(member), Some(dependency), true) = (
            level(shape.scope),
            level(shape.member),
            level(shape.dependency),
            width > 0,
        ) {
            for path in declared.paths.chunks_exact(width) {
                by_member
                    .entry((path[scope], path[member]))
                    .or_default()
                    .push(path[dependency]);
            }
        }
        DeclaredBy { by_member }
    }

    fn of(&self, workspace: i32, member: i32) -> &[i32] {
        self.by_member
            .get(&(workspace, member))
            .map_or(&[], Vec::as_slice)
    }
}

struct Document<'a> {
    spec: &'a Spec,
    records: &'a Records,
    shape: &'a Shape,
    // The dependencies a member of the workspace declares (§8).
    declared_by: Option<DeclaredBy>,
    groups: &'a [i32],
}

// Labels are numbered in §5's order of the subjects' kinds, then their
// identities, so they compare as numbers. A content is its label, shifted
// left by the number of flags, plus a bit for each flag set.
struct Labels {
    contents: Vec<i32>,
    shift: u32,
}

impl Labels {
    fn new(doc: &Document, dependencies: &[i32]) -> Done<Labels> {
        let Document {
            spec,
            records,
            shape,
            ..
        } = doc;
        let shift = shape.flags.len() as u32;
        let mut texts = Vec::with_capacity(dependencies.len());
        for &dependency in dependencies {
            let subject = records.list(dependency, shape.via).first().copied();
            let order = subject.and_then(|subject| {
                let kind = records.kind_of(subject);
                shape.labels.iter().position(|&label| label == kind)
            });
            let identity = subject
                .and_then(|subject| records.symbol(subject, 0))
                .map(|symbol| records.resolve(symbol));
            let (Some(order), Some(identity)) = (order, identity) else {
                return error(format!("Record {dependency} is no dependency"));
            };
            let kind = records.kind_of(dependency);
            let form = records.form_of(dependency).unwrap_or(0);
            let bits = shape
                .flags
                .iter()
                .enumerate()
                .fold(0, |bits, (bit, &flag)| {
                    bits | if spec.form_has(kind, form, flag) {
                        1 << bit
                    } else {
                        0
                    }
                });
            texts.push((dependency, order, identity, bits));
        }
        let mut keyed: Vec<(usize, &str)> = texts
            .iter()
            .map(|&(_, order, identity, _)| (order, identity))
            .collect::<FxHashSet<_>>()
            .into_iter()
            .collect();
        keyed.sort_by(|&(a, x), &(b, y)| a.cmp(&b).then_with(|| compare_code_units(x, y)));
        let label_of: FxHashMap<(usize, &str), i32> = keyed
            .into_iter()
            .enumerate()
            .map(|(label, key)| (key, label as i32))
            .collect();
        let mut contents = vec![
            0i32;
            dependencies
                .iter()
                .map(|&at| at as usize + 1)
                .max()
                .unwrap_or(0)
        ];
        for (dependency, order, identity, bits) in texts {
            contents[dependency as usize] = (label_of[&(order, identity)] << shift) | bits;
        }
        Ok(Labels { contents, shift })
    }

    fn of(&self, dependency: i32) -> i32 {
        usize::try_from(dependency)
            .ok()
            .and_then(|at| self.contents.get(at).copied())
            .unwrap_or(-1)
    }
}

impl Order for &Labels {
    fn label_of(&self, content: i32) -> u32 {
        (content >> self.shift) as u32
    }

    fn compare_labels(&self, a: u32, b: u32) -> Ordering {
        a.cmp(&b)
    }

    fn compare_contents(&self, a: i32, b: i32) -> Ordering {
        a.cmp(&b)
    }
}

// A member's trees, one position per dependency and set of replacements it is
// read under, so groups with the same replacements share their readings.
struct MemberTrees<'a> {
    records: &'a Records,
    depends_on: usize,
    labels: &'a Labels,
    contents: Vec<i32>,
    children: Vec<Vec<u32>>,
    positions: Vec<FxHashMap<i32, u32>>,
    pending: Vec<(u32, i32, usize)>,
}

impl<'a> MemberTrees<'a> {
    fn new(records: &'a Records, depends_on: usize, labels: &'a Labels) -> Self {
        MemberTrees {
            records,
            depends_on,
            labels,
            contents: Vec::new(),
            children: Vec::new(),
            positions: Vec::new(),
            pending: Vec::new(),
        }
    }

    fn has(&self, context: usize, dependency: i32) -> bool {
        self.positions
            .get(context)
            .is_some_and(|positions| positions.contains_key(&dependency))
    }

    fn position(&mut self, context: usize, dependency: i32) -> u32 {
        if self.positions.len() <= context {
            self.positions.resize_with(context + 1, FxHashMap::default);
        }
        if let Some(&position) = self.positions[context].get(&dependency) {
            return position;
        }
        let position = self.contents.len() as u32;
        self.contents.push(self.labels.of(dependency));
        self.children.push(Vec::new());
        self.positions[context].insert(dependency, position);
        self.pending.push((position, dependency, context));
        position
    }

    fn read(&mut self, contexts: &[FxHashMap<i32, i32>]) {
        while let Some((position, dependency, context)) = self.pending.pop() {
            let replaced = &contexts[context];
            for &child in self.records.list(dependency, self.depends_on) {
                let child = replaced.get(&child).copied().unwrap_or(child);
                let at = self.position(context, child);
                self.children[position as usize].push(at);
            }
        }
    }

    fn graph(mut self, contexts: &[FxHashMap<i32, i32>]) -> Graph {
        self.read(contexts);
        Graph::new(self.contents, &self.children)
    }
}

struct Group {
    at: i32,
    direct: Vec<i32>,
    replacements: Vec<(i32, i32)>,
}

const UNWRITTEN: &str = "its dependencies are not the ones its trees are written as";

impl Document<'_> {
    fn targets(&self, at: i32, slot: usize) -> &[i32] {
        self.records.list(at, slot)
    }

    fn group_named(&self, group: i32) -> String {
        let index = self.groups.iter().position(|&at| at == group);
        format!(
            "{} {}",
            self.shape.group_name,
            index.map_or(-1, |index| index as i64)
        )
    }

    fn lockfile_form_break(&self, labels: &Labels, workspace: i32) -> Option<String> {
        let shape = self.shape;
        let mut encoder = Workspace::new(labels);
        let mut context_ids: FxHashMap<Vec<(i32, i32)>, usize> = FxHashMap::default();
        context_ids.insert(Vec::new(), 0);
        let mut contexts: Vec<FxHashMap<i32, i32>> = vec![FxHashMap::default()];
        let mut groups: Vec<Group> = Vec::new();
        for &member in self.targets(workspace, shape.members) {
            let mut trees = MemberTrees::new(self.records, shape.depends_on, labels);
            let mut member_contexts: Vec<usize> = Vec::new();
            let mut directs: Vec<Vec<u32>> = Vec::new();
            for &group in self.targets(member, shape.groups) {
                let replacements: Vec<(i32, i32)> = self
                    .targets(group, shape.replacements)
                    .iter()
                    .map(|&replacement| {
                        let end = |slot| {
                            self.targets(replacement, slot)
                                .first()
                                .copied()
                                .unwrap_or(-1)
                        };
                        (end(shape.from), end(shape.to))
                    })
                    .collect();
                let direct = self.targets(group, shape.direct).to_vec();
                let context = *context_ids.entry(replacements.clone()).or_insert_with(|| {
                    contexts.push(replacements.iter().copied().collect());
                    contexts.len() - 1
                });
                if !member_contexts.contains(&context) {
                    member_contexts.push(context);
                }
                directs.push(
                    direct
                        .iter()
                        .map(|&dependency| trees.position(context, dependency))
                        .collect(),
                );
                trees.read(&contexts);
                groups.push(Group {
                    at: group,
                    direct,
                    replacements,
                });
            }
            let declared: Vec<u32> = self
                .declared_by
                .as_ref()
                .map_or(&[][..], |declared| declared.of(workspace, member))
                .iter()
                .map(|&dependency| {
                    let context = member_contexts
                        .iter()
                        .copied()
                        .find(|&context| trees.has(context, dependency));
                    trees.position(context.unwrap_or(0), dependency)
                })
                .collect();
            encoder.add_member(&trees.graph(&contexts), &directs, &declared, &[]);
        }
        let mut unread = MemberTrees::new(self.records, shape.depends_on, labels);
        let unreached = self.targets(workspace, shape.unreached);
        for &dependency in unreached {
            unread.position(0, dependency);
        }
        encoder.add_member(&unread.graph(&contexts), &[], &[], &[]);
        self.differs(labels, &encoder.finish(), &groups, unreached)
    }

    fn differs(
        &self,
        labels: &Labels,
        encoding: &Encoding,
        groups: &[Group],
        unreached: &[i32],
    ) -> Option<String> {
        let shape = self.shape;
        let mut recorded: Vec<i32> = Vec::new();
        let mut local_of: FxHashMap<i32, u32> = FxHashMap::default();
        let mut local = |dependency: i32, recorded: &mut Vec<i32>| -> u32 {
            *local_of.entry(dependency).or_insert_with(|| {
                recorded.push(dependency);
                (recorded.len() - 1) as u32
            })
        };
        for Group {
            direct,
            replacements,
            ..
        } in groups
        {
            for &dependency in direct {
                local(dependency, &mut recorded);
            }
            for &(from, to) in replacements {
                local(from, &mut recorded);
                local(to, &mut recorded);
            }
        }
        for &dependency in unreached {
            local(dependency, &mut recorded);
        }
        let mut edges = Rankable::new();
        let mut at = 0;
        while at < recorded.len() {
            for &child in self.targets(recorded[at], shape.depends_on) {
                edges.target(local(child, &mut recorded) as i32);
            }
            edges.end_list(false);
            edges.end_node();
            at += 1;
        }
        let written = recorded.len();
        if encoding.contents.len() != written {
            return Some(UNWRITTEN.into());
        }
        for targets in &encoding.depends_on {
            for &target in targets {
                edges.target((target as usize + written) as i32);
            }
            edges.end_list(false);
            edges.end_node();
        }
        let size = 2 * written;
        let firsts: Vec<i32> = recorded
            .iter()
            .map(|&dependency| labels.of(dependency))
            .chain(encoding.contents.iter().copied())
            .collect();
        let rank = rank_in_order(&edges, |a, b| firsts[a as usize].cmp(&firsts[b as usize]));
        let local_at: FxHashMap<i32, u32> = recorded
            .iter()
            .enumerate()
            .map(|(at, &dependency)| (dependency, at as u32))
            .collect();
        let of_document = |dependency: i32| local_at.get(&dependency).map(|&at| rank[at as usize]);
        let of_encoding = |dependency: u32| Some(rank[dependency as usize + written]);
        let mut sides = vec![0u8; size];
        for at in 0..written {
            sides[rank[at] as usize] |= 1;
            sides[rank[at + written] as usize] |= 2;
        }
        if sides.iter().any(|&side| side == 1 || side == 2) {
            return Some(UNWRITTEN.into());
        }
        for (index, group) in groups.iter().enumerate() {
            let encoded = encoding.groups.get(index);
            let same_direct = encoded.is_some_and(|encoded| {
                group
                    .direct
                    .iter()
                    .map(|&dependency| of_document(dependency))
                    .eq(encoded
                        .direct
                        .iter()
                        .map(|&dependency| of_encoding(dependency)))
            });
            let Some(encoded) = encoded.filter(|_| same_direct) else {
                return Some(format!(
                    "{} has direct dependencies its tree does not write",
                    self.group_named(group.at)
                ));
            };
            let mut have: Vec<_> = group
                .replacements
                .iter()
                .map(|&(from, to)| (of_document(from), of_document(to)))
                .collect();
            let mut want: Vec<_> = encoded
                .replacements
                .iter()
                .map(|&(from, to)| (of_encoding(from), of_encoding(to)))
                .collect();
            have.sort_unstable();
            want.sort_unstable();
            if have != want {
                return Some(format!(
                    "{} has replacements its tree does not write",
                    self.group_named(group.at)
                ));
            }
        }
        self.declared_by.as_ref()?;
        // Which dependencies a member records is not in the document, so only the
        // unreached it lists are checked, not the ones it might leave out.
        let listable: FxHashSet<Option<u32>> = encoding
            .unreached
            .iter()
            .map(|&dependency| of_encoding(dependency))
            .collect();
        unreached
            .iter()
            .find(|&&dependency| !listable.contains(&of_document(dependency)))
            .map(|unlisted| format!("it lists {unlisted} as unreached, which a group reads alike"))
    }
}

pub fn bind_extensions(spec: &Spec) -> Done<Vec<LockfileForm>> {
    spec.extensions
        .iter()
        .map(|extension| {
            if extension.name == LockfileForm::NAME {
                LockfileForm::bind(spec, extension)
            } else {
                error(format!(
                    "Spec extension {} has no registered check",
                    extension.name
                ))
            }
        })
        .collect()
}
