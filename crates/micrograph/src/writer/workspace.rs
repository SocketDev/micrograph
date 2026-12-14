use crate::facts::predicates::{
    DECLARED_AT, DEPENDS_ON, DIRECT, GROUP, INCOMPLETE, MEMBER, MEMBER_PACKAGE, MODULE, NAME,
    PACKAGE, REPLACED, ROOT, UNREACHED, UNRESOLVED,
};
use crate::facts::{BNode, BWord, Builder, GraphBuilder, PredicateId, Term, ValueId, Values};
use crate::lockfile::encoding::{AddedMember, Encoding, Graph, Workspace};
use crate::util::js::compare_code_units;
use crate::util::seeded::HashMap;
use crate::work::{Done, Fail, error};
use crate::writer::{STATEMENT_WIDTH, Shape, TERM_WIDTH, Tag, Writer, json, located};

const UNRESOLVED_BIT: u8 = 1;
const INCOMPLETE_BIT: u8 = 2;
const FLAG_BITS: u32 = 2;

/// Statement rows (`STATEMENT_WIDTH` numbers each) and what they name; their
/// words are given beside them.
#[derive(Default)]
pub struct Statements {
    pub rows: Vec<u32>,
    /// The terms of `Terms` subjects, `TERM_WIDTH` numbers each (see `Tag`).
    pub terms: Vec<u32>,
    /// JSON texts, one after another, each ending where `ends` says.
    pub texts: Vec<u8>,
    pub ends: Vec<u32>,
}

/// The statements' values, read into values of their own.
pub(crate) struct Parsed {
    pub values: Values,
    ids: Vec<ValueId>,
}

impl Parsed {
    pub fn get(&self, at: u32) -> Option<ValueId> {
        self.ids.get(at as usize).copied()
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// `count` values from `start`, as terms; `check` has bounded them.
    pub fn held(&self, start: u32, count: u32) -> impl Iterator<Item = Term<'_>> {
        self.ids[start as usize..(start + count) as usize]
            .iter()
            .map(|&id| Term::Held(&self.values, id))
    }
}

impl Statements {
    pub(crate) fn terms(&self, start: u32, count: u32) -> Done<&[[u32; TERM_WIDTH]]> {
        let (terms, rest) = self.terms.as_chunks::<TERM_WIDTH>();
        if !rest.is_empty() {
            return error(format!("Terms hold {TERM_WIDTH} numbers each"));
        }
        match terms.get(start as usize..start as usize + count as usize) {
            Some(terms) => Ok(terms),
            None => error(format!(
                "No terms {start} to {}",
                start as u64 + count as u64
            )),
        }
    }

    #[cfg(test)]
    pub fn value(&mut self, text: &str) -> u32 {
        self.texts.extend_from_slice(text.as_bytes());
        self.ends.push(self.texts.len() as u32);
        self.ends.len() as u32 - 1
    }

    pub(crate) fn text(&self, at: u32) -> Done<&str> {
        let start = match at.checked_sub(1) {
            Some(before) => self.ends.get(before as usize).copied(),
            None => Some(0),
        };
        let bytes = start
            .zip(self.ends.get(at as usize).copied())
            .and_then(|(start, end)| self.texts.get(start as usize..end as usize));
        match bytes.map(std::str::from_utf8) {
            Some(Ok(text)) => Ok(text),
            Some(Err(_)) => error(format!("Value {at} is no UTF-8")),
            None => error(format!("No value {at}")),
        }
    }

    pub(crate) fn parsed(&self) -> Done<Parsed> {
        if self.ends.last().map_or(0, |&end| end as usize) != self.texts.len() {
            return error("Value texts run past their last end");
        }
        let mut values = Values::default();
        let mut reading = json::Reading::new(&mut values);
        let ids = (0..self.ends.len() as u32)
            .map(|at| {
                json::read(&mut reading, self.text(at)?)
                    .map_err(|problem| Fail::Error(format!("Value {at} is no I-JSON: {problem}")))
            })
            .collect::<Done<Vec<ValueId>>>()?;
        Ok(Parsed { values, ids })
    }
}

/// A workspace as a host states it: entries as a lockfile lists them, each a
/// package or a member, the entries each depends on, and the members with
/// their groups. Numbers index `words`, `entries`, `members` and `groups`.
#[derive(Default)]
pub struct WorkspaceInput {
    pub words: Vec<String>,
    /// A package id's word, or `!m` for member `m`.
    pub entries: Vec<i32>,
    /// Per entry: 1 unresolved, 2 incomplete.
    pub entry_flags: Vec<u8>,
    /// Pairs: an entry, then an entry it depends on.
    pub depends_on: Vec<u32>,
    /// Key words.
    pub members: Vec<u32>,
    pub roots: Vec<u32>,
    /// Pairs: a member, then a package id's word.
    pub member_packages: Vec<u32>,
    /// Pairs: a member, then a name word.
    pub groups: Vec<u32>,
    pub group_flags: Vec<u8>,
    /// Pairs: a group, then an entry.
    pub direct: Vec<u32>,
    /// Shapes: `Whole` the workspace, `One` member `a`, `Group` group `a`,
    /// `GroupDependency` group `a`'s entry `b`, `MemberDependency` member `a`'s entry `b`,
    /// `Terms` the `b` terms from `a` in `statements.terms`.
    pub statements: Statements,
}

/// What an entry stands for, before ranking.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Label {
    Package(u32),
    Member(u32),
}

struct Member {
    key: u32,
    groups: Vec<u32>,
}

struct Read {
    /// Per member, its distinct asked entries, sorted.
    asked: Vec<Vec<u32>>,
    /// Per member, each asked entry's slot in the encoder's answers, or
    /// `u32::MAX` where the member records no such entry.
    slots: Vec<Vec<u32>>,
    added: Vec<AddedMember>,
    /// Per member, its declared entries, sorted.
    declared: Vec<Vec<u32>>,
    encoding: Encoding,
    labels: Vec<Label>,
}

impl Read {
    fn slot(&self, member: usize, entry: u32) -> Option<usize> {
        let at = self.asked[member].binary_search(&entry).ok()?;
        let slot = self.slots[member][at];
        (slot != u32::MAX).then_some(slot as usize)
    }
}

/// Each word as the first of its text, wherever the input names one.
fn canonical_words(input: &mut WorkspaceInput) -> Done<()> {
    let mut first: HashMap<&str, u32> = HashMap::default();
    let canon: Vec<u32> = input
        .words
        .iter()
        .enumerate()
        .map(|(at, text)| *first.entry(text.as_str()).or_insert(at as u32))
        .collect();
    let canonical = |word: &mut u32| -> Done<()> {
        *word = canon[below(*word, canon.len(), "word")?];
        Ok(())
    };
    for entry in &mut input.entries {
        if *entry >= 0 {
            let mut word = *entry as u32;
            canonical(&mut word)?;
            *entry = word as i32;
        }
    }
    input.members.iter_mut().try_for_each(canonical)?;
    input
        .member_packages
        .iter_mut()
        .skip(1)
        .step_by(2)
        .try_for_each(canonical)?;
    input
        .groups
        .iter_mut()
        .skip(1)
        .step_by(2)
        .try_for_each(canonical)?;
    Ok(())
}

fn pairs<'a>(numbers: &'a [u32], what: &str) -> Done<impl Iterator<Item = (u32, u32)> + 'a> {
    if !numbers.len().is_multiple_of(2) {
        return error(format!("{what} come in pairs"));
    }
    Ok(numbers.as_chunks::<2>().0.iter().map(|&[x, y]| (x, y)))
}

pub(crate) fn below(number: u32, count: usize, what: &str) -> Done<usize> {
    if (number as usize) < count {
        Ok(number as usize)
    } else {
        error(format!("No {what} {number}"))
    }
}

struct Names<'a>(&'a WorkspaceInput);

impl Names<'_> {
    fn word(&self, word: Option<&u32>) -> String {
        match word.and_then(|&word| self.0.words.get(word as usize)) {
            Some(text) => format!("{text:?}"),
            None => "?".into(),
        }
    }

    fn member(&self, member: u32) -> String {
        format!("Member {}", self.word(self.0.members.get(member as usize)))
    }

    fn group(&self, group: u32) -> String {
        let at = group as usize * 2;
        let key = match self.0.groups.get(at) {
            Some(&member) => self.word(self.0.members.get(member as usize)),
            None => "?".into(),
        };
        format!(
            "Group {} of member {key}",
            self.word(self.0.groups.get(at + 1))
        )
    }

    fn entry(&self, entry: u32) -> String {
        let text = match self.0.entries.get(entry as usize) {
            Some(&at) if at >= 0 => self.word(Some(&(at as u32))),
            Some(&at) => self.word(self.0.members.get(!at as usize)),
            None => "?".into(),
        };
        format!("entry {entry} ({text})")
    }

    fn subject(&self, row: &[u32; STATEMENT_WIDTH]) -> String {
        let (a, b) = (row[2], row[3]);
        match Shape::of(row[1]) {
            Ok(Shape::Whole) => "The workspace".into(),
            Ok(Shape::One) => self.member(a),
            Ok(Shape::Group) => self.group(a),
            Ok(Shape::GroupDependency) => format!("{}, {}", self.group(a), self.entry(b)),
            Ok(Shape::MemberDependency) => format!("{}, {}", self.member(a), self.entry(b)),
            Ok(Shape::Terms) => {
                let terms = match self.0.statements.terms(a, b) {
                    Ok(terms) => terms,
                    Err(_) => return "Terms".into(),
                };
                let named: Vec<String> = terms
                    .iter()
                    .map(|&[tag, a, b]| match Tag::of(tag) {
                        Ok(Tag::Word) => self.word(Some(&a)),
                        Ok(Tag::Workspace) => "the workspace".into(),
                        Ok(Tag::Group) => self.group(a),
                        Ok(Tag::MemberDependency) => {
                            format!("{}, {}", self.member(a), self.entry(b))
                        }
                        Ok(Tag::GroupDependency) => {
                            format!("{}, {}", self.group(a), self.entry(b))
                        }
                        Err(_) => "?".into(),
                    })
                    .collect();
                format!("Terms ({})", named.join("; "))
            }
            Err(_) => "A statement".into(),
        }
    }
}

/// The input made whole: members by key, groups by member and name.
struct Settled {
    member_of: Vec<u32>,
    members: Vec<Member>,
    group_of: Vec<u32>,
    groups: Vec<SettledGroup>,
    children: Children,
    /// Settled members.
    roots: Vec<u32>,
    /// Settled members, then package id words.
    member_packages: Vec<(u32, u32)>,
}

struct SettledGroup {
    member: u32,
    name: u32,
    flags: u8,
    direct: Vec<u32>,
}

/// Each entry's distinct children, sorted.
struct Children {
    start: Vec<u32>,
    children: Vec<u32>,
}

impl Children {
    fn of(&self, entry: u32) -> &[u32] {
        let entry = entry as usize;
        &self.children[self.start[entry] as usize..self.start[entry + 1] as usize]
    }
}

fn settle(input: &WorkspaceInput) -> Done<Settled> {
    let words = input.words.len();
    let entries = input.entries.len();
    if input.entry_flags.len() != entries {
        return error("Each entry has its flags");
    }
    let flagged = |flags: u8| match flags & !(UNRESOLVED_BIT | INCOMPLETE_BIT) {
        0 => Ok(flags),
        _ => error(format!("No flags {flags}")),
    };
    for &flags in &input.entry_flags {
        flagged(flags)?;
    }
    let mut by_key: HashMap<u32, u32> = HashMap::default();
    let mut members = Vec::new();
    let member_of = input
        .members
        .iter()
        .map(|&key| {
            below(key, words, "word")?;
            Ok(*by_key.entry(key).or_insert_with(|| {
                members.push(Member {
                    key,
                    groups: Vec::new(),
                });
                members.len() as u32 - 1
            }))
        })
        .collect::<Done<Vec<u32>>>()?;
    if input.group_flags.len() * 2 != input.groups.len() {
        return error("Each group has its flags");
    }
    let settled =
        |member: u32| -> Done<u32> { Ok(member_of[below(member, member_of.len(), "member")?]) };
    let mut by_name: HashMap<(u32, u32), u32> = HashMap::default();
    let mut groups: Vec<SettledGroup> = Vec::new();
    let mut group_of = Vec::with_capacity(input.group_flags.len());
    for ((member, name), &flags) in pairs(&input.groups, "Groups")?.zip(&input.group_flags) {
        let member = settled(member)?;
        below(name, words, "word")?;
        let group = *by_name.entry((member, name)).or_insert_with(|| {
            groups.push(SettledGroup {
                member,
                name,
                flags: 0,
                direct: Vec::new(),
            });
            members[member as usize]
                .groups
                .push(groups.len() as u32 - 1);
            groups.len() as u32 - 1
        });
        groups[group as usize].flags |= flagged(flags)?;
        group_of.push(group);
    }
    for (group, entry) in pairs(&input.direct, "Direct dependencies")? {
        let group = group_of[below(group, group_of.len(), "group")?];
        below(entry, entries, "entry")?;
        groups[group as usize].direct.push(entry);
    }
    for group in &mut groups {
        group.direct.sort_unstable();
        group.direct.dedup();
    }
    let roots = input
        .roots
        .iter()
        .map(|&root| settled(root))
        .collect::<Done<Vec<u32>>>()?;
    let member_packages = pairs(&input.member_packages, "Member packages")?
        .map(|(member, package)| {
            below(package, words, "word")?;
            Ok((settled(member)?, package))
        })
        .collect::<Done<Vec<(u32, u32)>>>()?;
    let mut edges = pairs(&input.depends_on, "Dependencies")?
        .map(|(parent, child)| {
            below(child, entries, "entry")?;
            Ok(u64::from(below(parent, entries, "entry")? as u32) << 32 | u64::from(child))
        })
        .collect::<Done<Vec<u64>>>()?;
    edges.sort_unstable();
    edges.dedup();
    let mut start = vec![0; entries + 1];
    for &edge in &edges {
        start[(edge >> 32) as usize + 1] += 1;
    }
    for at in 1..start.len() {
        start[at] += start[at - 1];
    }
    let children = Children {
        start,
        children: edges.into_iter().map(|edge| edge as u32).collect(),
    };
    for &entry in &input.entries {
        if entry >= 0 {
            below(entry as u32, words, "word")?;
        } else {
            below(!entry as u32, member_of.len(), "member")?;
        }
    }
    Ok(Settled {
        member_of,
        members,
        group_of,
        groups,
        children,
        roots,
        member_packages,
    })
}

/// Reads each member's entries from its groups, and encodes the workspace.
fn read(input: &WorkspaceInput, settled: &Settled) -> Done<Read> {
    let Settled {
        member_of,
        members,
        group_of,
        groups,
        children,
        ..
    } = settled;
    let entries = input.entries.len();
    let mut declared = vec![Vec::new(); members.len()];
    let mut asked = vec![Vec::new(); members.len()];
    let mut ask = |tag: Tag, a: u32, b: u32| -> Done<()> {
        let member = match tag {
            Tag::GroupDependency => {
                groups[group_of[below(a, group_of.len(), "group")?] as usize].member
            }
            Tag::MemberDependency => member_of[below(a, member_of.len(), "member")?],
            _ => return Ok(()),
        };
        asked[member as usize].push(below(b, entries, "entry")? as u32);
        Ok(())
    };
    for row in input.statements.rows.as_chunks::<STATEMENT_WIDTH>().0 {
        match Shape::of(row[1])? {
            Shape::Terms => {
                for &[tag, a, b] in input.statements.terms(row[2], row[3])? {
                    ask(Tag::of(tag)?, a, b)?;
                }
            }
            Shape::GroupDependency => ask(Tag::GroupDependency, row[2], row[3])?,
            Shape::MemberDependency => {
                ask(Tag::MemberDependency, row[2], row[3])?;
                if row[0] == DECLARED_AT {
                    declared[member_of[row[2] as usize] as usize].push(row[3]);
                }
            }
            _ => {}
        }
    }
    for list in declared.iter_mut().chain(&mut asked) {
        list.sort_unstable();
        list.dedup();
    }
    let mut labels: Vec<Label> = Vec::new();
    let mut label_at: HashMap<Label, u32> = HashMap::default();
    let entry_label: Vec<u32> = input
        .entries
        .iter()
        .map(|&entry| {
            let label = if entry >= 0 {
                Label::Package(entry as u32)
            } else {
                Label::Member(members[member_of[!entry as usize] as usize].key)
            };
            *label_at.entry(label).or_insert_with(|| {
                labels.push(label);
                labels.len() as u32 - 1
            })
        })
        .collect();
    if labels.len() as u64 >= 1 << (31 - FLAG_BITS) {
        return error(format!(
            "{} packages and members are more than a workspace takes",
            labels.len()
        ));
    }
    let content = |entry: u32| {
        ((entry_label[entry as usize] << FLAG_BITS)
            | u32::from(input.entry_flags[entry as usize] & 3)) as i32
    };
    let mut workspace = Workspace::new(FLAG_BITS);
    let mut position = vec![u32::MAX; entries];
    let mut recorded = vec![false; entries];
    let mut added = Vec::with_capacity(members.len());
    let mut slots = Vec::with_capacity(members.len());
    let mut graph = Graph {
        contents: Vec::new(),
        child_start: Vec::new(),
        children: Vec::new(),
    };
    let mut add = |workspace: &mut Workspace,
                   order: &mut Vec<u32>,
                   roots: &mut dyn Iterator<Item = u32>,
                   directs: &[&[u32]],
                   declared: &[u32],
                   asked: &[u32]| {
        order.clear();
        let visit = |entry: u32, order: &mut Vec<u32>, position: &mut [u32]| {
            if position[entry as usize] == u32::MAX {
                position[entry as usize] = order.len() as u32;
                order.push(entry);
            }
        };
        for entry in roots {
            visit(entry, order, &mut position);
        }
        let mut next = 0;
        while next < order.len() {
            for &child in children.of(order[next]) {
                visit(child, order, &mut position);
            }
            next += 1;
        }
        graph.contents.clear();
        graph.child_start.clear();
        graph.children.clear();
        graph.child_start.push(0);
        for &entry in order.iter() {
            graph.contents.push(content(entry));
            graph.children.extend(
                children
                    .of(entry)
                    .iter()
                    .map(|&child| position[child as usize]),
            );
            graph.child_start.push(graph.children.len() as u32);
        }
        let at = |entries: &[u32]| -> Vec<u32> {
            entries
                .iter()
                .filter(|&&entry| position[entry as usize] != u32::MAX)
                .map(|&entry| position[entry as usize])
                .collect()
        };
        let directs: Vec<Vec<u32>> = directs.iter().map(|direct| at(direct)).collect();
        let mut slots = Vec::with_capacity(asked.len());
        let mut positions = Vec::with_capacity(asked.len());
        for &entry in asked {
            let at = position[entry as usize];
            slots.push(if at == u32::MAX {
                u32::MAX
            } else {
                positions.len() as u32
            });
            if at != u32::MAX {
                positions.push(at);
            }
        }
        let member = workspace.add_member(&graph, &directs, &at(declared), &positions);
        for &entry in order.iter() {
            position[entry as usize] = u32::MAX;
        }
        (member, slots)
    };
    let mut order = Vec::new();
    for (member, entry) in members.iter().enumerate() {
        let directs: Vec<&[u32]> = entry
            .groups
            .iter()
            .map(|&group| groups[group as usize].direct.as_slice())
            .collect();
        let mut roots = directs
            .iter()
            .flat_map(|direct| direct.iter().copied())
            .chain(declared[member].iter().copied());
        let (member, member_slots) = add(
            &mut workspace,
            &mut order,
            &mut roots,
            &directs,
            &declared[member],
            &asked[member],
        );
        for &entry in &order {
            recorded[entry as usize] = true;
        }
        added.push(member);
        slots.push(member_slots);
    }
    let unrecorded: Vec<u32> = (0..entries as u32)
        .filter(|&entry| !recorded[entry as usize])
        .collect();
    if !unrecorded.is_empty() {
        add(
            &mut workspace,
            &mut order,
            &mut unrecorded.iter().copied(),
            &[],
            &[],
            &[],
        );
    }
    let rank = {
        let text = |label: &Label| match *label {
            Label::Package(word) | Label::Member(word) => input.words[word as usize].as_str(),
        };
        let mut sorted: Vec<u32> = (0..labels.len() as u32).collect();
        sorted.sort_by(|&x, &y| {
            let (x, y) = (&labels[x as usize], &labels[y as usize]);
            matches!(x, Label::Member(_))
                .cmp(&matches!(y, Label::Member(_)))
                .then_with(|| compare_code_units(text(x), text(y)))
        });
        let mut rank = vec![0; labels.len()];
        for (at, &label) in sorted.iter().enumerate() {
            rank[label as usize] = at as u32;
        }
        rank
    };
    Ok(Read {
        asked,
        slots,
        added,
        declared,
        encoding: workspace.finish(&rank),
        labels,
    })
}

pub(crate) fn commit(writer: &Writer, graph: u32, input: WorkspaceInput) -> Done<Vec<String>> {
    committed(writer, graph, input).map_err(|fail| located(fail, || writer.producer_name(graph)))
}

fn committed(writer: &Writer, graph: u32, mut input: WorkspaceInput) -> Done<Vec<String>> {
    super::json::i_json_words(input.words.iter())?;
    canonical_words(&mut input)?;
    let values = input.statements.parsed()?;
    let (members, groups, entries) = (
        input.members.len(),
        input.groups.len() / 2,
        input.entries.len(),
    );
    let starts = writer.check(
        &input.statements,
        &values,
        true,
        |shape, a, b| {
            let (subject, count) = match shape {
                Shape::Whole | Shape::Terms => return Ok(()),
                Shape::One | Shape::MemberDependency => (a, members),
                Shape::Group | Shape::GroupDependency => (a, groups),
            };
            let what = match shape {
                Shape::One | Shape::MemberDependency => "member",
                _ => "group",
            };
            below(subject, count, what)?;
            if matches!(shape, Shape::GroupDependency | Shape::MemberDependency) {
                below(b, entries, "entry")?;
            }
            Ok(())
        },
        |tag, a, b| {
            match tag {
                Tag::Word => below(a, input.words.len(), "word")?,
                Tag::Workspace => below(a, 1, "workspace")?,
                Tag::Group => below(a, groups, "group")?,
                Tag::MemberDependency => {
                    below(a, members, "member").and(below(b, entries, "entry"))?
                }
                Tag::GroupDependency => {
                    below(a, groups, "group").and(below(b, entries, "entry"))?
                }
            };
            Ok(())
        },
        |row| Names(&input).subject(row),
    )?;
    let settled = settle(&input)?;
    let read = read(&input, &settled)?;
    let Resolution {
        statements,
        slots,
        positions,
        unnamed,
    } = resolved(writer, &input, &settled, &read, &starts)?;
    writer.writing(Some(graph), |held| {
        let builder = &mut held.builder;
        let words = input
            .words
            .iter()
            .map(|text| builder.word(text))
            .collect::<Done<Vec<BWord>>>()?;
        let Written {
            dependencies,
            groups: group_nodes,
        } = written(builder, &read, &settled, &words)?;
        let mut graph = builder.graph_at(graph);
        let workspace = graph.workspace();
        let w = || Term::Workspace(workspace);
        for member in &settled.members {
            graph.state(MEMBER, &[w(), Term::Word(words[member.key as usize])])?;
            for &group in &member.groups {
                graph.state(
                    GROUP,
                    &[
                        w(),
                        Term::Word(words[member.key as usize]),
                        Term::Node(group_nodes[group as usize]),
                    ],
                )?;
            }
        }
        let key = |member: u32| Term::Word(words[settled.members[member as usize].key as usize]);
        for &root in &settled.roots {
            graph.state(ROOT, &[w(), key(root)])?;
        }
        for &(member, package) in &settled.member_packages {
            graph.state(
                MEMBER_PACKAGE,
                &[w(), key(member), Term::Word(words[package as usize])],
            )?;
        }
        for &unreached in &read.encoding.unreached {
            graph.state(
                UNREACHED,
                &[w(), Term::Node(dependencies[unreached as usize])],
            )?;
        }
        let named = Named {
            workspace,
            words: &words,
            groups: &group_nodes,
            dependencies: &dependencies,
            positions: &positions,
            slots: &slots,
        };
        let mut terms: Vec<Term> = Vec::with_capacity(8);
        let mut tail: Vec<Term> = Vec::new();
        for statement in &statements {
            tail.clear();
            tail.extend(values.held(statement.value, statement.values));
            named.each(
                &mut graph,
                statement.predicate,
                statement.slots.clone(),
                &mut terms,
                &tail,
            )?;
        }
        Ok(unnamed)
    })
}

#[derive(Clone, Copy)]
enum Slot {
    Workspace,
    Word(u32),
    Group(u32),
    /// Each dependency at the positions from the first number to the second.
    Dependencies(u32, u32),
    Every,
}

/// A statement row, its subject resolved into slots.
struct Resolved {
    predicate: PredicateId,
    slots: std::ops::Range<usize>,
    value: u32,
    values: u32,
}

struct Resolution {
    statements: Vec<Resolved>,
    slots: Vec<Slot>,
    positions: Vec<u32>,
    /// A message for each statement whose subject reaches nothing.
    unnamed: Vec<String>,
}

/// What slots name, once the builder has the workspace's terms.
struct Named<'a> {
    workspace: u32,
    words: &'a [BWord],
    groups: &'a [BNode],
    dependencies: &'a [BNode],
    positions: &'a [u32],
    slots: &'a [Slot],
}

impl Named<'_> {
    /// States one fact for each choice of a dependency in each slot that has several.
    fn each<'v>(
        &self,
        graph: &mut GraphBuilder,
        predicate: PredicateId,
        mut slots: std::ops::Range<usize>,
        terms: &mut Vec<Term<'v>>,
        tail: &[Term<'v>],
    ) -> Done<()> {
        let Some(at) = slots.next() else {
            let length = terms.len();
            terms.extend_from_slice(tail);
            graph.state(predicate, terms)?;
            terms.truncate(length);
            return Ok(());
        };
        let term = match self.slots[at] {
            Slot::Workspace => Term::Workspace(self.workspace),
            Slot::Word(word) => Term::Word(self.words[word as usize]),
            Slot::Group(group) => Term::Node(self.groups[group as usize]),
            Slot::Every => Term::Every,
            Slot::Dependencies(start, end) => {
                for &position in &self.positions[start as usize..end as usize] {
                    terms.push(Term::Node(self.dependencies[position as usize]));
                    self.each(graph, predicate, slots.clone(), terms, tail)?;
                    terms.pop();
                }
                return Ok(());
            }
        };
        terms.push(term);
        self.each(graph, predicate, slots, terms, tail)?;
        terms.pop();
        Ok(())
    }
}

/// Each statement's subject as the encoding resolves it; none of it needs the builder.
fn resolved(
    writer: &Writer,
    input: &WorkspaceInput,
    settled: &Settled,
    read: &Read,
    starts: &[u32],
) -> Done<Resolution> {
    let entry_name = |entry: u32| -> String {
        let at = input.entries[entry as usize];
        let text = if at >= 0 {
            &input.words[at as usize]
        } else {
            &input.words[settled.members[settled.member_of[!at as usize] as usize].key as usize]
        };
        format!("entry {entry} ({text})")
    };
    let key = |member: u32| settled.members[member as usize].key;
    let position = |id: i32| -> Option<u32> {
        let id = usize::try_from(id).ok()?;
        u32::try_from(read.encoding.dependency_of[id]).ok()
    };
    let reading = |tag: Tag, a: u32, entry: u32, positions: &mut Vec<u32>| -> Result<(), String> {
        let start = positions.len();
        if tag == Tag::GroupDependency {
            let group = settled.group_of[a as usize];
            let SettledGroup { member, name, .. } = settled.groups[group as usize];
            let at = settled.members[member as usize]
                .groups
                .iter()
                .position(|&own| own == group)
                .expect("a member's own group");
            let id = read
                .slot(member as usize, entry)
                .map_or(-1, |slot| read.added[member as usize].uses[at][slot]);
            positions.extend(position(id));
            return match positions.len() > start {
                true => Ok(()),
                false => Err(format!(
                    "Group {} of member {} reaches no {}",
                    input.words[name as usize],
                    input.words[key(member) as usize],
                    entry_name(entry)
                )),
            };
        }
        let member = settled.member_of[a as usize];
        let added = &read.added[member as usize];
        match read.declared[member as usize].binary_search(&entry) {
            Ok(at) => positions.extend(
                added.declarations[at]
                    .iter()
                    .filter_map(|&id| position(id as i32)),
            ),
            Err(_) => {
                if let Some(slot) = read.slot(member as usize, entry) {
                    positions.extend(added.uses.iter().filter_map(|uses| position(uses[slot])));
                }
            }
        }
        positions[start..].sort_unstable();
        let mut kept = start;
        for at in start..positions.len() {
            if kept == start || positions[at] != positions[kept - 1] {
                positions[kept] = positions[at];
                kept += 1;
            }
        }
        positions.truncate(kept);
        match kept > start {
            true => Ok(()),
            false => Err(format!(
                "Member {} reaches no {}",
                input.words[key(member) as usize],
                entry_name(entry)
            )),
        }
    };
    let owner = |group: u32| {
        let group = settled.group_of[group as usize];
        (key(settled.groups[group as usize].member), group)
    };
    let rows = input.statements.rows.as_chunks::<STATEMENT_WIDTH>().0;
    let mut statements = Vec::with_capacity(rows.len());
    let mut slots: Vec<Slot> = Vec::new();
    let mut positions: Vec<u32> = Vec::new();
    let mut unnamed = Vec::new();
    for (row, &value) in rows.iter().zip(starts) {
        let shape = Shape::of(row[1])?;
        let signature = writer.signature(row[0])?;
        let first = slots.len();
        let placed = positions.len();
        let mut dependency = |tag: Tag, a: u32, entry: u32, slots: &mut Vec<Slot>| {
            let start = positions.len() as u32;
            match reading(tag, a, entry, &mut positions) {
                Ok(()) => {
                    slots.push(Slot::Dependencies(start, positions.len() as u32));
                    true
                }
                Err(message) => {
                    unnamed.push(format!("{}: {message}", signature.name));
                    false
                }
            }
        };
        let reached = match shape {
            Shape::Whole => {
                slots.push(Slot::Workspace);
                true
            }
            Shape::One => {
                let member = settled.member_of[row[2] as usize];
                slots.extend([Slot::Workspace, Slot::Word(key(member))]);
                true
            }
            Shape::Group | Shape::GroupDependency => {
                let (key, group) = owner(row[2]);
                slots.extend([Slot::Workspace, Slot::Word(key), Slot::Group(group)]);
                if shape == Shape::GroupDependency {
                    dependency(Tag::GroupDependency, row[2], row[3], &mut slots)
                } else {
                    if signature.covers(shape) {
                        slots.push(Slot::Every);
                    }
                    true
                }
            }
            Shape::MemberDependency => {
                let member = settled.member_of[row[2] as usize];
                slots.extend([Slot::Workspace, Slot::Word(key(member))]);
                dependency(Tag::MemberDependency, row[2], row[3], &mut slots)
            }
            Shape::Terms => {
                let mut reached = true;
                for &[tag, a, b] in input.statements.terms(row[2], row[3])? {
                    match Tag::of(tag)? {
                        Tag::Workspace => slots.push(Slot::Workspace),
                        Tag::Word => slots.push(Slot::Word(a)),
                        Tag::Group => slots.push(Slot::Group(owner(a).1)),
                        tag => reached = dependency(tag, a, b, &mut slots),
                    }
                    if !reached {
                        break;
                    }
                }
                reached
            }
        };
        if reached {
            statements.push(Resolved {
                predicate: row[0],
                slots: first..slots.len(),
                value,
                values: signature.values(),
            });
        } else {
            slots.truncate(first);
            positions.truncate(placed);
        }
    }
    Ok(Resolution {
        statements,
        slots,
        positions,
        unnamed,
    })
}

struct Written {
    dependencies: Vec<BNode>,
    /// Per settled group.
    groups: Vec<BNode>,
}

fn flags(builder: &mut Builder, node: BNode, flags: u8) -> Done<()> {
    for (bit, predicate) in [(UNRESOLVED_BIT, UNRESOLVED), (INCOMPLETE_BIT, INCOMPLETE)] {
        if flags & bit != 0 {
            builder.define(predicate, &[Term::Node(node)])?;
        }
    }
    Ok(())
}

/// The workspace's dependencies and groups, as identifying facts.
fn written(
    builder: &mut Builder,
    read: &Read,
    settled: &Settled,
    words: &[BWord],
) -> Done<Written> {
    let encoding = &read.encoding;
    let dependencies = (0..encoding.contents.len())
        .map(|_| builder.dependency())
        .collect::<Done<Vec<BNode>>>()?;
    for (at, &content) in encoding.contents.iter().enumerate() {
        let content = content as u32;
        let node = || Term::Node(dependencies[at]);
        match read.labels[(content >> FLAG_BITS) as usize] {
            Label::Package(word) => {
                builder.define(PACKAGE, &[node(), Term::Word(words[word as usize])])?
            }
            Label::Member(key) => {
                builder.define(MODULE, &[node(), Term::Word(words[key as usize])])?
            }
        }
        flags(builder, dependencies[at], (content & 3) as u8)?;
        for &child in &encoding.depends_on[at] {
            builder.define(
                DEPENDS_ON,
                &[node(), Term::Node(dependencies[child as usize])],
            )?;
        }
    }
    let mut groups = vec![None; settled.groups.len()];
    for (member, entry) in settled.members.iter().enumerate() {
        for (&group, &encoded) in entry.groups.iter().zip(&read.added[member].groups) {
            let SettledGroup {
                name,
                flags: group_flags,
                ..
            } = settled.groups[group as usize];
            let node = builder.group()?;
            builder.define(NAME, &[Term::Node(node), Term::Word(words[name as usize])])?;
            let encoded = &encoding.groups[encoded as usize];
            for &direct in &encoded.direct {
                builder.define(
                    DIRECT,
                    &[Term::Node(node), Term::Node(dependencies[direct as usize])],
                )?;
            }
            for &(from, to) in &encoded.replacements {
                builder.define(
                    REPLACED,
                    &[
                        Term::Node(node),
                        Term::Node(dependencies[from as usize]),
                        Term::Node(dependencies[to as usize]),
                    ],
                )?;
            }
            flags(builder, node, group_flags)?;
            groups[group as usize] = Some(node);
        }
    }
    Ok(Written {
        dependencies,
        groups: groups
            .into_iter()
            .map(|node| node.expect("every group is a member's"))
            .collect(),
    })
}
