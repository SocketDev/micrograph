use std::sync::Arc;

use crate::graph::unknown::{Unknown, UnknownParts};
use crate::macrograph::given::{
    Declaration, Dependency, DependencyValues, Element, Field, Flag, Given, Group, Index, Listed,
    Member, Named, Package, PackageId, Producer, Raw, Root, Run, Values, Workspace, members_of,
};
use crate::overlay::declarations::{DeclarationMembers, Declared, read_declarations};
use crate::overlay::error::{OverlayError, Refusal};
use crate::overlay::ordered::Json;
use crate::overlay::registry::Declaration as Spec;
use crate::overlay::write::held::Held;
use crate::util::interner::Symbol;
use crate::util::js::{array_index, number};
use crate::util::seeded::{HashMap, HashSet};
use crate::work::Fail;

/// Why a macrograph is refused: by a rule of its own reading, or as a
/// document's records and overlays are.
#[derive(Debug)]
pub enum Refused {
    Macrograph { rule: &'static str, message: String },
    Read(Refusal),
}

impl From<Refusal> for Refused {
    fn from(refusal: Refusal) -> Self {
        Refused::Read(refusal)
    }
}

impl From<Fail> for Refused {
    fn from(fail: Fail) -> Self {
        Refused::Read(Refusal::Fail(fail))
    }
}

impl From<OverlayError> for Refused {
    fn from(error: OverlayError) -> Self {
        Refused::Read(Refusal::Overlay(error))
    }
}

pub type Reading<T> = Result<T, Refused>;

fn shape(at: &At, detail: &str) -> Refused {
    Refused::Macrograph {
        rule: "grammar",
        message: format!("Macrograph{} {detail}", at.text()),
    }
}

pub(crate) fn record(rule: &str, message: String) -> Refused {
    Fail::Record {
        rule: rule.into(),
        message,
    }
    .into()
}

/// Where a member is, as the reader names it: `.producers[0].tool`.
#[derive(Clone, Copy)]
pub struct At<'p> {
    up: Option<&'p At<'p>>,
    step: Step<'p>,
}

#[derive(Clone, Copy)]
enum Step<'p> {
    Root,
    Member(&'p str),
    Index(usize),
}

impl<'p> At<'p> {
    pub const ROOT: At<'static> = At {
        up: None,
        step: Step::Root,
    };

    pub fn member(&'p self, name: &'p str) -> At<'p> {
        At {
            up: Some(self),
            step: Step::Member(name),
        }
    }

    pub fn index(&'p self, at: usize) -> At<'p> {
        At {
            up: Some(self),
            step: Step::Index(at),
        }
    }

    pub fn text(&self) -> String {
        let mut steps = Vec::new();
        let mut next = Some(self);
        while let Some(at) = next {
            steps.push(at.step);
            next = at.up;
        }
        let mut text = String::new();
        for step in steps.into_iter().rev() {
            match step {
                Step::Root => {}
                Step::Member(name) => {
                    text.push('.');
                    text.push_str(name);
                }
                Step::Index(at) => {
                    text.push('[');
                    text.push_str(&at.to_string());
                    text.push(']');
                }
            }
        }
        text
    }
}

/// An overlay value the reader keeps: its owner, under its name or a namespace's member.
pub struct Kept<'a> {
    pub name: Symbol,
    pub member: Option<String>,
    pub owner: usize,
    pub value: Raw<'a>,
}

/// A subject's kept values and claims; none where it has neither.
pub struct SomeValues<'a> {
    pub overlays: Vec<Kept<'a>>,
    pub claims: Vec<Kept<'a>>,
}

impl SomeValues<'_> {
    pub fn is_empty(&self) -> bool {
        self.overlays.is_empty() && self.claims.is_empty()
    }
}

/// A macrograph's reader: what it refuses and skips, and the owners of the
/// overlays it keeps.
pub struct Reader<'r, 'a> {
    pub given: &'a Given,
    pub held: &'r mut Held,
    pub declarations: Vec<DeclarationRecord>,
    declared: Vec<Arc<Declared>>,
    by_name: HashMap<String, Vec<Arc<Declared>>>,
    names: HashSet<String>,
    namespaces: HashSet<String>,
    pub skipped: UnknownParts,
    // Skips are met once, on the first walk.
    skipping: bool,
}

pub struct DeclarationRecord {
    pub name: Symbol,
    pub value: Symbol,
    pub subject: Option<Symbol>,
    pub repeatable: bool,
    pub shared: bool,
    pub uses: Option<Vec<f64>>,
}

/// The JavaScript property order of `names`: integer keys first, ascending, then the rest as given.
fn property_order<'s>(names: impl Iterator<Item = &'s str>) -> Vec<usize> {
    let mut order: Vec<(u32, u32, usize)> = names
        .enumerate()
        .map(|(at, name)| match array_index(name) {
            Some(index) => (0, index, at),
            None => (1, 0, at),
        })
        .collect();
    order.sort_unstable();
    order.into_iter().map(|(.., at)| at).collect()
}

impl<'r, 'a> Reader<'r, 'a> {
    /// Reads the declarations, refusing those it does not know (E8).
    pub fn new(
        given: &'a Given,
        held: &'r mut Held,
        subjects: &[String],
        unknown: &str,
    ) -> Reading<Self> {
        let at = At::ROOT;
        let mut records = Vec::new();
        if let Some(listed) = optional(&given.root.declarations, &at, "declarations")? {
            let declarations = at.member("declarations");
            for (index, element) in listed.iter().enumerate() {
                let place = declarations.index(index);
                let Element::Given(declaration) = element else {
                    return Err(shape(&place, "is no object"));
                };
                records.push(declaration_record(declaration, &place)?);
            }
        }
        let members: Vec<(usize, DeclarationMembers)> = records
            .iter()
            .enumerate()
            .map(|(at, record)| Ok((at, record.members(given)?)))
            .collect::<Reading<_>>()?;
        let built_ins = held.owners().built_ins.clone();
        let read = read_declarations(&members, subjects, &built_ins)?;
        let mut skipped = UnknownParts::default();
        for each in &read.skipped {
            skipped.add(Unknown::Declaration {
                at: each.at as usize,
                name: each.name.clone(),
            });
        }
        if let Some(refused) = skipped.refusal(unknown) {
            return Err(refused.into());
        }
        let declared: Vec<Arc<Declared>> = read
            .read
            .into_iter()
            .map(|(_, declared, _)| declared)
            .collect();
        let mut by_name: HashMap<String, Vec<Arc<Declared>>> = HashMap::default();
        for declared in &declared {
            if declared.subject.is_some() {
                by_name
                    .entry(declared.name.clone())
                    .or_default()
                    .push(declared.clone());
            }
        }
        let mut names: HashSet<String> = built_ins
            .entries
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        names.extend(by_name.keys().cloned());
        let namespaces = names
            .iter()
            .filter_map(|name| name.split_once('.').map(|(space, _)| space.to_string()))
            .collect();
        Ok(Reader {
            given,
            held,
            declarations: records,
            declared,
            by_name,
            names,
            namespaces,
            skipped: UnknownParts::default(),
            skipping: true,
        })
    }

    fn text(&self, symbol: Symbol) -> &'a str {
        self.given.texts.resolve(symbol)
    }

    fn skip(&mut self, part: Unknown) {
        if self.skipping {
            self.skipped.add(part);
        }
    }

    // Skips the members of `unknown`, of `block`'s object or, with none, of the macrograph.
    fn known(&mut self, unknown: Run, block: Option<&str>) {
        let unknown = self.given.unknown(unknown);
        for at in property_order(unknown.iter().map(|&key| self.text(key))) {
            let key = self.text(unknown[at]).to_string();
            self.skip(match block {
                None => Unknown::Block(key),
                Some(block) => Unknown::Member {
                    block: block.into(),
                    key,
                },
            });
        }
    }

    /// Checks the macrograph, refusing the first member in reading order it
    /// refuses, and skips what it does not know.
    pub fn check(&mut self, spec_name: &str, version: f64) -> Reading<()> {
        let root = &self.given.root;
        let at = At::ROOT;
        if root.spec.given().map(|&spec| self.text(spec)) != Some(spec_name) {
            return Err(record(
                "W0",
                format!("W0: the macrograph is no {spec_name}"),
            ));
        }
        if root.version.given() != Some(&version) {
            return Err(record(
                "E5",
                format!("E5: the macrograph is not of version {}", number(version)),
            ));
        }
        let Field::Given(producers) = &root.producers else {
            return Err(shape(&at.member("producers"), "is no list"));
        };
        self.known(root.unknown, None);
        self.package_values(root)?;
        let listed = at.member("producers");
        for (index, producer) in producers.iter().enumerate() {
            self.producer(producer, &listed.index(index))?;
        }
        self.skipping = false;
        Ok(())
    }

    fn producer(&mut self, producer: &Element<Producer>, at: &At) -> Reading<()> {
        let producer = fields(producer, at)?;
        self.known(producer.unknown, Some("producer"));
        optional_string(&producer.source, at, "source")?;
        optional_string(&producer.run, at, "run")?;
        self.values(&producer.values, at, "producer")?;
        string(&producer.tool, at, "tool")?;
        let workspaces = required(&producer.workspaces, at, "workspaces")?;
        let listed = at.member("workspaces");
        for (index, workspace) in workspaces.iter().enumerate() {
            self.workspace(workspace, &listed.index(index))?;
        }
        Ok(())
    }

    fn workspace(&mut self, workspace: &Element<Workspace>, at: &At) -> Reading<()> {
        let workspace = fields(workspace, at)?;
        self.known(workspace.unknown, Some("workspace"));
        let size = match &workspace.dependencies {
            Field::Given(listed) => listed.len(),
            _ => 0,
        };
        if let Some(dependencies) = optional(&workspace.dependencies, at, "dependencies")? {
            let listed = at.member("dependencies");
            for (index, dependency) in dependencies.iter().enumerate() {
                self.dependency(dependency, &listed.index(index), size)?;
            }
        }
        if let Some(unreached) = optional(&workspace.unreached, at, "unreached")? {
            indices(unreached, &at.member("unreached"), size)?;
        }
        self.values(&workspace.values, at, "workspace")?;
        string(&workspace.root, at, "root")?;
        let members = required(&workspace.members, at, "members")?;
        let listed = at.member("members");
        for (index, member) in members.iter().enumerate() {
            self.member(member, &listed.index(index), size)?;
        }
        Ok(())
    }

    fn member(&mut self, member: &Element<Member>, at: &At, size: usize) -> Reading<()> {
        let member = fields(member, at)?;
        self.known(member.unknown, Some("member"));
        if let Some(groups) = optional(&member.groups, at, "dependencyGroups")? {
            let listed = at.member("dependencyGroups");
            for (index, group) in groups.iter().enumerate() {
                self.group(group, &listed.index(index), size)?;
            }
        }
        self.values(&member.values, at, "member")?;
        self.dependency_values(
            &member.dependencies,
            at,
            "dependencies",
            "memberDependency",
            size,
        )?;
        string(&member.key, at, "key")?;
        if let Some(package) = &member.package {
            self.package(package, &at.member("package"))?;
        }
        Ok(())
    }

    fn group(&mut self, group: &Element<Group>, at: &At, size: usize) -> Reading<()> {
        let group = fields(group, at)?;
        self.known(group.unknown, Some("dependencyGroup"));
        if let Some(direct) = optional(&group.direct, at, "direct")? {
            indices(direct, &at.member("direct"), size)?;
        }
        if let Some(replacements) = optional(&group.replacements, at, "replacements")? {
            let listed = at.member("replacements");
            for (index, replacement) in replacements.iter().enumerate() {
                let place = listed.index(index);
                let pair = fields(replacement, &place)?;
                self.known(pair.unknown, Some("replacement"));
                index_in(pair.from, &place.member("from"), size)?;
                index_in(pair.to, &place.member("to"), size)?;
            }
        }
        self.values(&group.values, at, "group")?;
        self.dependency_values(&group.uses, at, "uses", "use", size)?;
        string(&group.name, at, "name")?;
        list_flags(group.unresolved, group.incomplete, at)?;
        Ok(())
    }

    fn package(&mut self, package: &Element<Package>, at: &At) -> Reading<()> {
        let package = fields(package, at)?;
        self.known(package.unknown, Some("package"));
        string(&package.id, at, "id")?;
        self.values(&package.values, at, "producerPackage")?;
        Ok(())
    }

    fn dependency(
        &mut self,
        dependency: &Element<Dependency>,
        at: &At,
        size: usize,
    ) -> Reading<()> {
        let dependency = fields(dependency, at)?;
        self.known(dependency.unknown, Some("dependency"));
        let member = optional_string(&dependency.member, at, "member")?;
        let unresolved = list_flags(dependency.unresolved, dependency.incomplete, at)?;
        if let Some(depends_on) = optional(&dependency.depends_on, at, "dependsOn")? {
            indices(depends_on, &at.member("dependsOn"), size)?;
        }
        if member.is_none() == dependency.package.is_none() {
            let names = if member.is_none() { "neither" } else { "both" };
            return Err(record(
                "W2",
                format!(
                    "W2: macrograph{} names {names} a member and a package",
                    at.text()
                ),
            ));
        }
        match &dependency.package {
            Some(package) if member.is_none() => self.package(package, &at.member("package")),
            _ if unresolved => Err(record(
                "W2",
                format!("W2: macrograph{} is an unresolved module", at.text()),
            )),
            _ => Ok(()),
        }
    }

    fn package_values(&mut self, root: &Root) -> Reading<()> {
        let at = At::ROOT;
        let Some(listed) = optional(&root.packages, &at, "packages")? else {
            return Ok(());
        };
        let packages = at.member("packages");
        for (index, entry) in listed.iter().enumerate() {
            let place = packages.index(index);
            let entry = fields(entry, &place)?;
            self.known(entry.unknown, Some("package"));
            let id = package_id(&entry.package, &place.member("package"))?;
            self.known(id.unknown, Some("package"));
            self.entry_values(&entry.values, &place, "package")?;
        }
        Ok(())
    }

    fn dependency_values(
        &mut self,
        listed: &Listed<DependencyValues>,
        at: &At,
        name: &str,
        kind: &str,
        size: usize,
    ) -> Reading<()> {
        let Some(entries) = optional(listed, at, name)? else {
            return Ok(());
        };
        let list = at.member(name);
        for (index, entry) in entries.iter().enumerate() {
            let place = list.index(index);
            let entry = fields(entry, &place)?;
            self.known(entry.unknown, Some(kind));
            index_in(entry.dependency, &place.member("dependency"), size)?;
            self.entry_values(&entry.values, &place, kind)?;
        }
        Ok(())
    }

    fn entry_values(&mut self, values: &Values, at: &At, kind: &str) -> Reading<()> {
        if matches!(values.overlays, Field::Missing) && matches!(values.claims, Field::Missing) {
            return Err(shape(&at.member("overlays"), "is missing"));
        }
        self.values(values, at, kind)?;
        Ok(())
    }

    /// A subject's kept values and claims, as the reader keeps them.
    pub fn values(&mut self, values: &Values, at: &At, kind: &str) -> Reading<SomeValues<'a>> {
        Ok(SomeValues {
            overlays: self.overlays(&values.overlays, at, kind, "overlays")?,
            claims: self.overlays(&values.claims, at, kind, "claims")?,
        })
    }

    // Skips overlays the document neither declares nor has built in, and those
    // writers leave out, as a micrograph's reader and writer do.
    fn overlays(
        &mut self,
        named: &Named,
        at: &At,
        kind: &str,
        member: &str,
    ) -> Reading<Vec<Kept<'a>>> {
        let place = at.member(member);
        let given = match named {
            Field::Missing => return Ok(Vec::new()),
            Field::Wrong => return Err(shape(&place, "is no object")),
            Field::Given(run) => self.given.named(*run),
        };
        if given.is_empty() {
            return Err(shape(&place, "is empty"));
        }
        let mut kept = Vec::new();
        for index in property_order(given.iter().map(|&(name, _)| self.text(name))) {
            let (name, value) = given[index];
            let value = self.given.value(value);
            let text = self.text(name);
            if self.is_name(text) {
                let owner = self.owner_of(text, &place)?;
                if self.keeps(owner, at, kind)? {
                    kept.push(Kept {
                        name,
                        member: None,
                        owner: owner.expect("a kept overlay has an owner"),
                        value,
                    });
                }
            } else if self.namespaces.contains(text) {
                let members = match members_of(value) {
                    Some(members) if !members.is_empty() => members,
                    _ => return Err(shape(&place.member(text), "is no object with members")),
                };
                for at_member in property_order(members.iter().map(|(member, _)| &**member)) {
                    let (member, held) = &members[at_member];
                    let full = format!("{text}.{member}");
                    let owner = self.owner_of(&full, &place)?;
                    if owner.is_none() {
                        self.skip(Unknown::Overlay(full.clone()));
                    }
                    if self.keeps(owner, at, kind)? {
                        kept.push(Kept {
                            name,
                            member: Some(member.to_string()),
                            owner: owner.expect("a kept overlay has an owner"),
                            value: held,
                        });
                    }
                }
            } else {
                self.skip(Unknown::Overlay(text.to_string()));
            }
        }
        Ok(kept)
    }
}

impl<'r, 'a> Reader<'r, 'a> {
    fn is_name(&self, key: &str) -> bool {
        let name = key.split_once('#').map_or(key, |(name, _)| name);
        self.names.contains(name)
    }

    // Keys of names no overlay has are skipped (E3).
    fn owner_of(&mut self, key: &str, at: &At) -> Reading<Option<usize>> {
        if let Some((name, index)) = key.split_once('#') {
            let position = index.parse::<f64>().ok().filter(|&position| {
                position.fract() == 0.0 && position >= 0.0 && number(position) == index
            });
            let (true, Some(position)) = (self.names.contains(name), position) else {
                return Ok(None);
            };
            let found = self
                .declared
                .get(position as usize)
                .filter(|declared| {
                    position < self.declared.len() as f64
                        && declared.name == name
                        && declared.subject.is_some()
                })
                .cloned();
            let Some(declared) = found else {
                return Err(shape(
                    &at.member(key),
                    &format!("names no declared overlay {name}"),
                ));
            };
            return Ok(Some(self.held.owners_mut().declared_at(&declared)));
        }
        if let Some(built_in) = self.held.owners_mut().built_in_at(key) {
            return Ok(Some(built_in));
        }
        let declared = self.by_name.get(key).cloned().unwrap_or_default();
        if declared.len() > 1 {
            return Err(shape(
                &at.member(key),
                &format!("names {} declared overlays", declared.len()),
            ));
        }
        Ok(declared
            .first()
            .map(|one| self.held.owners_mut().declared_at(one)))
    }

    fn keeps(&self, owner: Option<usize>, at: &At, kind: &str) -> Reading<bool> {
        let Some(owner) = owner else {
            return Ok(false);
        };
        let owner = &self.held.owners().all()[owner];
        match &owner.spec {
            Spec::Shared { .. } => Err(OverlayError::new(
                "O1",
                owner.name.clone(),
                format!("is a shared type, but has a value at {}", at.text()),
            )
            .into()),
            Spec::Overlay { written: false, .. } => Ok(false),
            Spec::Overlay { subject, .. } if subject != kind => Err(OverlayError::new(
                "O1",
                owner.name.clone(),
                format!(
                    "is of {subject} subjects, but has a value on a {kind} at {}",
                    at.text()
                ),
            )
            .into()),
            Spec::Overlay { .. } => Ok(true),
        }
    }
}

fn fields<'e, T>(element: &'e Element<T>, at: &At) -> Reading<&'e T> {
    match element {
        Element::Given(given) => Ok(given),
        Element::Wrong => Err(shape(at, "is no object")),
    }
}

fn string(field: &Field<Symbol>, at: &At, name: &str) -> Reading<Symbol> {
    match optional_string(field, at, name)? {
        Some(&symbol) => Ok(symbol),
        None => Err(shape(&at.member(name), "is missing")),
    }
}

fn optional_string<'g>(
    field: &'g Field<Symbol>,
    at: &At,
    name: &str,
) -> Reading<Option<&'g Symbol>> {
    match field {
        Field::Missing => Ok(None),
        Field::Wrong => Err(shape(&at.member(name), "is no string")),
        Field::Given(symbol) => Ok(Some(symbol)),
    }
}

fn optional<'g, T>(field: &'g Field<Vec<T>>, at: &At, name: &str) -> Reading<Option<&'g [T]>> {
    match field {
        Field::Missing => Ok(None),
        Field::Wrong => Err(shape(&at.member(name), "is no list")),
        Field::Given(listed) if listed.is_empty() => Err(record(
            "W5",
            format!("W5: macrograph{}.{name} is empty", at.text()),
        )),
        Field::Given(listed) => Ok(Some(listed)),
    }
}

fn required<'g, T>(field: &'g Field<Vec<T>>, at: &At, name: &str) -> Reading<&'g [T]> {
    match optional(field, at, name)? {
        Some(listed) => Ok(listed),
        None => Err(shape(&at.member(name), "is missing")),
    }
}

fn indices(listed: &[Index], at: &At, size: usize) -> Reading<()> {
    for (index, &each) in listed.iter().enumerate() {
        index_in(each, &at.index(index), size)?;
    }
    Ok(())
}

fn index_in(index: Index, at: &At, size: usize) -> Reading<usize> {
    let Some(index) = index.position() else {
        return Err(shape(at, "is no index"));
    };
    if index >= size as f64 {
        return Err(record(
            "W1",
            format!(
                "W1: macrograph{} is {}, past the workspace's {size} dependencies",
                at.text(),
                number(index)
            ),
        ));
    }
    Ok(index as usize)
}

/// Whether the list is unresolved, refusing flags W2 refuses.
fn list_flags(unresolved: Flag, incomplete: Flag, at: &At) -> Reading<bool> {
    let flag = |flag: Flag, name: &str| match flag {
        Flag::Other => Err(record(
            "W2",
            format!("W2: macrograph{}.{name} is other than true", at.text()),
        )),
        flag => Ok(flag == Flag::True),
    };
    let unresolved = flag(unresolved, "unresolved")?;
    let incomplete = flag(incomplete, "incomplete")?;
    if incomplete && !unresolved {
        return Err(record(
            "W2",
            format!(
                "W2: macrograph{} is incomplete only when unresolved too",
                at.text()
            ),
        ));
    }
    Ok(unresolved)
}

fn package_id<'g>(package: &'g Option<Element<PackageId>>, at: &At) -> Reading<&'g PackageId> {
    let id = match package {
        Some(Element::Given(id)) => id,
        _ => return Err(shape(at, "is no object")),
    };
    string(&id.id, at, "id")?;
    Ok(id)
}

fn declaration_record(given: &Declaration, at: &At) -> Reading<DeclarationRecord> {
    let subject = optional_string(&given.subject, at, "subject")?.copied();
    let uses = match optional(&given.uses, at, "uses")? {
        None => None,
        Some(uses) => {
            let listed = at.member("uses");
            let mut read = Vec::with_capacity(uses.len());
            for (index, &use_) in uses.iter().enumerate() {
                let Some(position) = use_.position() else {
                    return Err(shape(&listed.index(index), "is no index"));
                };
                read.push(position);
            }
            Some(read)
        }
    };
    let flag = |flag: Flag, name: &str| match flag {
        Flag::Other => Err(shape(&at.member(name), "is other than true")),
        flag => Ok(flag == Flag::True),
    };
    let repeatable = flag(given.repeatable, "repeatable")?;
    let shared = flag(given.shared, "shared")?;
    let Some(value) = given.value else {
        return Err(shape(&at.member("value"), "is missing"));
    };
    let name = string(&given.name, at, "name")?;
    Ok(DeclarationRecord {
        name,
        value,
        subject,
        repeatable,
        shared,
        uses,
    })
}

impl DeclarationRecord {
    // Its members as the record writes them, for the declarations' reader.
    pub(crate) fn members(&self, given: &Given) -> Reading<DeclarationMembers> {
        let texts = &given.texts;
        let value: Json = serde_json::from_str(given.value(self.value)).map_err(|problem| {
            Fail::Error(format!("A declaration's value is no JSON: {problem}"))
        })?;
        let mut known = vec![
            (
                "name".to_string(),
                Json::String(texts.resolve(self.name).to_string()),
            ),
            ("value".to_string(), value),
        ];
        if let Some(subject) = self.subject {
            known.push((
                "subject".into(),
                Json::String(texts.resolve(subject).to_string()),
            ));
        }
        if self.repeatable {
            known.push(("repeatable".into(), Json::Bool(true)));
        }
        if self.shared {
            known.push(("shared".into(), Json::Bool(true)));
        }
        if let Some(uses) = &self.uses {
            known.push((
                "uses".into(),
                Json::Array(uses.iter().map(|&at| Json::Number(at)).collect()),
            ));
        }
        Ok(DeclarationMembers {
            known,
            unknown: Vec::new(),
        })
    }
}
