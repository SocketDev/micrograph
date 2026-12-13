use std::fmt;
use std::marker::PhantomData;

use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::value::RawValue;

use crate::graph::unknown::{Unknown, UnknownParts};
use crate::macrograph::digest::Hash;
use crate::macrograph::graph::{Input, PRODUCER, Path, Workspace, end_producer, settle};
use crate::macrograph::pending::{Entries, Flat, Hashed, Listed, Node, Slot};
use crate::macrograph::read::{
    Encoding, Field, Flag, Importer, Reading, Step, ValuesOf, empty, past, record, render, shape_at,
};
use crate::overlay::declarations::{DeclarationMembers, read_declarations};
use crate::overlay::json::{json_string as json, write_string};
use crate::overlay::ordered::{Json, canonical_object};
use crate::util::js::{compare_code_units, number};
use crate::work::Fail;

/// A JSON value read as `Kind` reads it.
pub(super) trait Kind<'de>: Sized {
    type Out;

    fn wrong(self) -> Self::Out;

    fn text(self, _: &str) -> Self::Out {
        self.wrong()
    }

    fn number(self, _: f64) -> Self::Out {
        self.wrong()
    }

    fn flag(self, _: bool) -> Self::Out {
        self.wrong()
    }

    fn list<A: SeqAccess<'de>>(self, mut list: A) -> Result<Self::Out, A::Error> {
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(self.wrong())
    }

    fn object<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Out, A::Error> {
        while object.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(self.wrong())
    }
}

pub(super) struct Seed<K>(pub(super) K);

impl<'de, K: Kind<'de>> DeserializeSeed<'de> for Seed<K> {
    type Value = K::Out;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<K::Out, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de, K: Kind<'de>> Visitor<'de> for Seed<K> {
    type Value = K::Out;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("JSON")
    }

    fn visit_bool<E>(self, flag: bool) -> Result<K::Out, E> {
        Ok(self.0.flag(flag))
    }

    fn visit_i64<E>(self, number: i64) -> Result<K::Out, E> {
        Ok(self.0.number(number as f64))
    }

    fn visit_u64<E>(self, number: u64) -> Result<K::Out, E> {
        Ok(self.0.number(number as f64))
    }

    fn visit_f64<E>(self, number: f64) -> Result<K::Out, E> {
        Ok(self.0.number(number))
    }

    fn visit_str<E>(self, text: &str) -> Result<K::Out, E> {
        Ok(self.0.text(text))
    }

    fn visit_unit<E>(self) -> Result<K::Out, E> {
        Ok(self.0.wrong())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, list: A) -> Result<K::Out, A::Error> {
        self.0.list(list)
    }

    fn visit_map<A: MapAccess<'de>>(self, object: A) -> Result<K::Out, A::Error> {
        self.0.object(object)
    }
}

// A member's name: one of those its object knows, by position, or another.
enum Key {
    Known(usize),
    Other(String),
}

struct KeyOf(&'static [&'static str]);

impl<'de> DeserializeSeed<'de> for KeyOf {
    type Value = Key;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Key, D::Error> {
        deserializer.deserialize_str(self)
    }
}

impl Visitor<'_> for KeyOf {
    type Value = Key;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a name")
    }

    fn visit_str<E>(self, name: &str) -> Result<Key, E> {
        Ok(match self.0.iter().position(|known| *known == name) {
            Some(at) => Key::Known(at),
            None => Key::Other(name.to_string()),
        })
    }
}

struct Text;

impl Kind<'_> for Text {
    type Out = Field<String>;

    fn wrong(self) -> Self::Out {
        Field::Wrong
    }

    fn text(self, text: &str) -> Self::Out {
        Field::Given(text.to_string())
    }
}

struct Number;

impl Kind<'_> for Number {
    type Out = Field<f64>;

    fn wrong(self) -> Self::Out {
        Field::Wrong
    }

    fn number(self, number: f64) -> Self::Out {
        Field::Given(number)
    }
}

/// An integer of at least 0, as a reader's index.
struct Index;

impl Kind<'_> for Index {
    type Out = Option<f64>;

    fn wrong(self) -> Self::Out {
        None
    }

    fn number(self, number: f64) -> Self::Out {
        (number.fract() == 0.0 && number >= 0.0).then_some(number + 0.0)
    }
}

struct FlagOf;

impl Kind<'_> for FlagOf {
    type Out = Flag;

    fn wrong(self) -> Flag {
        Flag::Other
    }

    fn flag(self, flag: bool) -> Flag {
        if flag { Flag::True } else { Flag::Other }
    }
}

struct Indices;

impl<'de> Kind<'de> for Indices {
    type Out = Field<Vec<Option<f64>>>;

    fn wrong(self) -> Self::Out {
        Field::Wrong
    }

    fn list<A: SeqAccess<'de>>(self, mut list: A) -> Result<Self::Out, A::Error> {
        let mut read = Vec::new();
        while let Some(index) = list.next_element_seed(Seed(Index))? {
            read.push(index);
        }
        Ok(Field::Given(read))
    }
}

fn field<'de, K: Kind<'de>, A: MapAccess<'de>>(
    object: &mut A,
    kind: K,
) -> Result<K::Out, A::Error> {
    object.next_value_seed(Seed(kind))
}

/// Whether a list is unresolved, refusing flags W2 refuses.
fn list_flags(unresolved: Flag, incomplete: Flag, at: &dyn Fn() -> String) -> Reading<bool> {
    let flag = |flag: Flag, name: &str| match flag {
        Flag::Other => Err(record(
            "W2",
            format!("W2: macrograph{}.{name} is other than true", at()),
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
                at()
            ),
        ));
    }
    Ok(unresolved)
}

// A list's elements, each read by `each` at its index; `None` where it is no list.
fn elements<'de, A: SeqAccess<'de>, T>(
    im: &mut Importer,
    mut list: A,
    mut each: impl FnMut(&mut Importer, &mut A) -> Result<Option<T>, A::Error>,
) -> Result<usize, A::Error> {
    let mut count = 0;
    loop {
        if im.ignoring() {
            while list.next_element::<IgnoredAny>()?.is_some() {}
            return Ok(count);
        }
        let read = im.within(Step::Index(count), &[count as u32], |im| {
            each(im, &mut list)
        })?;
        if read.is_none() {
            return Ok(count);
        }
        count += 1;
    }
}

// The kinds of the macrograph's members, each reading into the importer.
macro_rules! kind {
    ($name:ident $(<$($field:ident: $type:ty),*>)?) => {
        pub(super) struct $name<'i, 's, 'de> {
            pub(super) im: &'i mut Importer<'s>,
            $($(pub(super) $field: $type,)*)?
            pub(super) _de: PhantomData<&'de ()>,
        }
    };
}

kind!(RootOf);

impl<'de> Kind<'de> for RootOf<'_, '_, 'de> {
    type Out = Option<(Encoding, Option<Hash>)>;

    fn wrong(self) -> Self::Out {
        None
    }

    fn object<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Out, A::Error> {
        const NAMES: &[&str] = &[
            "encoding",
            "spec",
            "version",
            "declarations",
            "producers",
            "packages",
        ];
        let im = self.im;
        let mut encoding = Encoding::Missing;
        let (mut spec, mut version) = (false, false);
        let mut producers: Option<Listed> = None;
        let mut hashed = Hashed::default();
        let mut packages = Entries::default();
        let mut position = 0;
        while let Some(name) = object.next_key_seed(KeyOf(NAMES))? {
            position += 1;
            if let Key::Known(0) = name {
                im.encoding.set(true);
                encoding = match field(&mut object, Text)? {
                    Field::Given(text) => Encoding::Named(text),
                    _ => Encoding::Wrong,
                };
                continue;
            }
            if im.ignoring() {
                object.next_value::<IgnoredAny>()?;
                continue;
            }
            match name {
                Key::Known(1) => {
                    spec = true;
                    if !matches!(field(&mut object, Text)?, Field::Given(text) if text == im.spec.name)
                    {
                        let name = im.spec.name.clone();
                        im.fail(record("W0", format!("W0: the macrograph is no {name}")));
                    }
                }
                Key::Known(2) => {
                    version = true;
                    if !matches!(field(&mut object, Number)?, Field::Given(number) if number == im.spec.version)
                    {
                        let version = number(im.spec.version);
                        im.fail(record(
                            "E5",
                            format!("E5: the macrograph is not of version {version}"),
                        ));
                    }
                }
                Key::Known(3) => {
                    let text = im.within(Step::Name("declarations"), &[], |im| {
                        object.next_value_seed(Seed(DeclarationsOf {
                            im,
                            _de: PhantomData,
                        }))
                    })?;
                    if let Some(text) = text {
                        hashed.text("declarations", &text);
                    }
                }
                Key::Known(4) => {
                    let mut hash = Listed::default();
                    let read = im.within(Step::Name("producers"), &[2], |im| {
                        object.next_value_seed(Seed(ListOf {
                            im,
                            each: ProducerEach(&mut hash),
                            _de: PhantomData,
                        }))
                    })?;
                    producers = read.map(|_| hash);
                }
                Key::Known(_) => {
                    let each = PackageEntryEach(&mut packages);
                    let count = im.listed(&mut object, "packages", &[1], each)?;
                    im.nonempty(count, "packages");
                }
                Key::Other(key) => {
                    object.next_value::<IgnoredAny>()?;
                    im.unknown(None, key, position - 1);
                }
            }
        }
        if !im.ignoring() {
            if !spec {
                let name = im.spec.name.clone();
                im.fail(record("W0", format!("W0: the macrograph is no {name}")));
            } else if !version {
                let version = number(im.spec.version);
                im.fail(record(
                    "E5",
                    format!("E5: the macrograph is not of version {version}"),
                ));
            } else if producers.is_none() {
                im.shape(Some("producers"), "is no list");
            }
        }
        let digest = match (im.root_end(), producers) {
            (Some(late), Some(producers)) => {
                hashed.text("encoding", "\"macrograph\"");
                if let Some(packages) = packages.finish() {
                    hashed.add("packages", packages);
                }
                hashed.add("producers", producers.finish());
                hashed.text("spec", &json(&im.spec.name));
                hashed.text("version", &number(im.spec.version));
                Some(hashed.finish().settle(&late))
            }
            _ => None,
        };
        Ok(Some((encoding, digest)))
    }
}

kind!(DeclarationsOf);

impl<'de> Kind<'de> for DeclarationsOf<'_, '_, 'de> {
    type Out = Option<String>;

    fn wrong(self) -> Self::Out {
        self.im.shape(None, "is no list");
        None
    }

    fn list<A: SeqAccess<'de>>(self, list: A) -> Result<Self::Out, A::Error> {
        let im = self.im;
        let mut records: Vec<(usize, DeclarationMembers)> = Vec::new();
        let count = elements(im, list, |im, list| {
            let Some(read) = list.next_element_seed(Seed(DeclarationOf {
                im,
                _de: PhantomData,
            }))?
            else {
                return Ok(None);
            };
            if let Some(members) = read {
                records.push((records.len(), members));
            }
            Ok(Some(()))
        })?;
        if im.ignoring() {
            return Ok(None);
        }
        if count == 0 {
            let at = im.at();
            let (at, name) = at.rsplit_once('.').expect("declarations are a member");
            im.fail(empty(at, name));
            return Ok(None);
        }
        let subjects: Vec<String> = im
            .spec
            .subjects
            .iter()
            .map(|subject| subject.name.clone())
            .collect();
        let built_ins = im.held.owners().built_ins.clone();
        let read = match read_declarations(&records, &subjects, &built_ins) {
            Ok(read) => read,
            Err(error) => {
                im.fail(error.into());
                return Ok(None);
            }
        };
        let mut skipped = UnknownParts::default();
        for each in &read.skipped {
            skipped.add(Unknown::Declaration {
                at: each.at as usize,
                name: each.name.clone(),
            });
        }
        if let Some(refused) = skipped.refusal(&im.spec.rules.unknown) {
            im.fail(refused.into());
            return Ok(None);
        }
        im.names.declare(
            read.read
                .into_iter()
                .map(|(_, declared, _)| declared)
                .collect(),
        );
        if let Some(key) = im.early.iter().find(|key| im.names.declares(key)) {
            let message = format!(
                "Overlay {key} is named as the namespace of built-in overlays, so a macrograph cannot group them"
            );
            im.fail(Fail::Error(message).into());
            return Ok(None);
        }
        let mut text = String::from("[");
        for (at, (_, members)) in records.iter().enumerate() {
            if at > 0 {
                text.push(',');
            }
            text.push_str(&canonical_object(&members.known));
        }
        text.push(']');
        Ok(Some(text))
    }
}

kind!(DeclarationOf);

impl<'de> Kind<'de> for DeclarationOf<'_, '_, 'de> {
    type Out = Option<DeclarationMembers>;

    fn wrong(self) -> Self::Out {
        self.im.shape(None, "is no object");
        None
    }

    fn object<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Out, A::Error> {
        const NAMES: &[&str] = &["name", "subject", "uses", "repeatable", "shared", "value"];
        let im = self.im;
        let (mut name, mut subject, mut uses) = (Field::Missing, Field::Missing, Field::Missing);
        let (mut repeatable, mut shared) = (Flag::Missing, Flag::Missing);
        let mut value: Option<Box<RawValue>> = None;
        while let Some(key) = object.next_key_seed(KeyOf(NAMES))? {
            match key {
                Key::Known(0) => name = field(&mut object, Text)?,
                Key::Known(1) => subject = field(&mut object, Text)?,
                Key::Known(2) => uses = field(&mut object, Indices)?,
                Key::Known(3) => repeatable = field(&mut object, FlagOf)?,
                Key::Known(4) => shared = field(&mut object, FlagOf)?,
                Key::Known(_) => value = Some(object.next_value()?),
                Key::Other(_) => {
                    object.next_value::<IgnoredAny>()?;
                }
            }
        }
        if im.ignoring() {
            return Ok(None);
        }
        let read = declaration(im, name, subject, uses, (repeatable, shared), value);
        Ok(im.check(read))
    }
}

fn declaration(
    im: &Importer,
    name: Field<String>,
    subject: Field<String>,
    uses: Field<Vec<Option<f64>>>,
    (repeatable, shared): (Flag, Flag),
    value: Option<Box<RawValue>>,
) -> Reading<DeclarationMembers> {
    let at = im.at();
    let subject = match subject {
        Field::Missing => None,
        Field::Wrong => return Err(shape_at(&format!("{at}.subject"), "is no string")),
        Field::Given(subject) => Some(subject),
    };
    let uses = match uses {
        Field::Missing => None,
        Field::Wrong => return Err(shape_at(&format!("{at}.uses"), "is no list")),
        Field::Given(uses) if uses.is_empty() => return Err(empty(&at, "uses")),
        Field::Given(uses) => {
            let mut read = Vec::with_capacity(uses.len());
            for (index, use_) in uses.into_iter().enumerate() {
                let Some(position) = use_ else {
                    return Err(shape_at(&format!("{at}.uses[{index}]"), "is no index"));
                };
                read.push(Json::Number(position));
            }
            Some(read)
        }
    };
    let flag = |flag: Flag, name: &str| match flag {
        Flag::Other => Err(shape_at(&format!("{at}.{name}"), "is other than true")),
        flag => Ok(flag == Flag::True),
    };
    let repeatable = flag(repeatable, "repeatable")?;
    let shared = flag(shared, "shared")?;
    let Some(value) = value else {
        return Err(shape_at(&format!("{at}.value"), "is missing"));
    };
    let name = match name {
        Field::Missing => return Err(shape_at(&format!("{at}.name"), "is missing")),
        Field::Wrong => return Err(shape_at(&format!("{at}.name"), "is no string")),
        Field::Given(name) => name,
    };
    let value: Json = serde_json::from_str(value.get())
        .map_err(|problem| Fail::Error(format!("A declaration's value is no JSON: {problem}")))?;
    let mut known = vec![
        ("name".to_string(), Json::String(name)),
        ("value".to_string(), value),
    ];
    if let Some(subject) = subject {
        known.push(("subject".into(), Json::String(subject)));
    }
    if repeatable {
        known.push(("repeatable".into(), Json::Bool(true)));
    }
    if shared {
        known.push(("shared".into(), Json::Bool(true)));
    }
    if let Some(uses) = uses {
        known.push(("uses".into(), Json::Array(uses)));
    }
    Ok(DeclarationMembers {
        known,
        unknown: Vec::new(),
    })
}

/// An element of a list, read into what the list's reader keeps.
pub(super) trait Element<'de> {
    // Reads the next element; false once there are no more.
    fn next<A: SeqAccess<'de>>(
        &mut self,
        im: &mut Importer,
        list: &mut A,
    ) -> Result<bool, A::Error>;
}

pub(super) struct ListOf<'i, 's, 'de, E> {
    pub(super) im: &'i mut Importer<'s>,
    pub(super) each: E,
    pub(super) _de: PhantomData<&'de ()>,
}

impl<'de, E: Element<'de>> Kind<'de> for ListOf<'_, '_, 'de, E> {
    type Out = Option<usize>;

    fn wrong(self) -> Self::Out {
        None
    }

    fn list<A: SeqAccess<'de>>(mut self, list: A) -> Result<Self::Out, A::Error> {
        let each = &mut self.each;
        elements(self.im, list, |im, list| {
            Ok(each.next(im, list)?.then_some(()))
        })
        .map(Some)
    }
}

fn string(im: &mut Importer, given: Field<String>, name: &str) -> Option<String> {
    match given {
        Field::Given(text) => Some(text),
        Field::Missing => {
            im.shape(Some(name), "is missing");
            None
        }
        Field::Wrong => {
            im.shape(Some(name), "is no string");
            None
        }
    }
}

impl Importer<'_> {
    pub(super) fn end_dependencies(&mut self) {
        if let Some((at, index)) = self.workspace.end_dependencies() {
            let size = self.workspace.size();
            self.fail(past(&at, index, size));
        }
    }

    // The ref of the workspace's dependency `index`, named at the reader's
    // place and `tail`, refusing one past them (W1).
    pub(super) fn dependency(&mut self, index: f64, tail: &dyn Fn(&mut String)) -> Option<i32> {
        let site = self.site();
        let steps = &self.steps;
        let at = || {
            let mut text = render(steps);
            tail(&mut text);
            text
        };
        if let Some(found) = self.workspace.dependency(index, site, at) {
            return Some(found);
        }
        let mut at = self.at();
        tail(&mut at);
        let size = self.workspace.size();
        self.fail(past(&at, index, size));
        None
    }
}

struct ProducerEach<'a>(&'a mut Listed);

impl<'de> Element<'de> for ProducerEach<'_> {
    fn next<A: SeqAccess<'de>>(
        &mut self,
        im: &mut Importer,
        list: &mut A,
    ) -> Result<bool, A::Error> {
        let Some(read) = list.next_element_seed(Seed(ProducerOf {
            im,
            _de: PhantomData,
        }))?
        else {
            return Ok(false);
        };
        if let Some(node) = read {
            self.0.add(node);
        }
        Ok(true)
    }
}

kind!(ProducerOf);

impl<'de> Kind<'de> for ProducerOf<'_, '_, 'de> {
    type Out = Option<Node>;

    fn wrong(self) -> Self::Out {
        self.im.shape(None, "is no object");
        None
    }

    fn object<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Out, A::Error> {
        const NAMES: &[&str] = &["tool", "source", "run", "workspaces", "overlays", "claims"];
        let im = self.im;
        let (from, late) = (im.waiting.subjects.len(), im.late.len());
        let mut strings: [Field<String>; 3] = Default::default();
        let (mut workspaces, mut nodes, mut listed) = (Listed::default(), Vec::new(), false);
        let mut values = ValuesOf::default();
        let mut position = 0;
        while let Some(name) = object.next_key_seed(KeyOf(NAMES))? {
            position += 1;
            if im.ignoring() {
                object.next_value::<IgnoredAny>()?;
                continue;
            }
            match name {
                Key::Known(at @ 0..=2) => strings[at] = field(&mut object, Text)?,
                Key::Known(3) => {
                    let each = WorkspaceEach(&mut workspaces, &mut nodes);
                    let count = im.listed(&mut object, "workspaces", &[2], each)?;
                    listed = im.nonempty(count, "workspaces");
                }
                Key::Known(at) => im.values(&mut object, at == 5, "producer", 1, &mut values)?,
                Key::Other(key) => {
                    object.next_value::<IgnoredAny>()?;
                    im.unknown(Some("producer"), key, position - 1);
                }
            }
        }
        if im.ignoring() {
            return Ok(None);
        }
        let [tool, source, run] = strings;
        let mut given = Vec::new();
        for (name, field) in [("source", source), ("run", run)] {
            match field {
                Field::Missing => {}
                Field::Wrong => im.shape(Some(name), "is no string"),
                Field::Given(text) => given.push((name, text)),
            }
        }
        let Some(tool) = string(im, tool, "tool") else {
            return Ok(None);
        };
        if !listed {
            im.shape(Some("workspaces"), "is missing");
        }
        if im.ignoring() {
            return Ok(None);
        }
        given.push(("tool", tool));
        let texts = im.subject(values, Path::of(&[PRODUCER]));
        let strings: Vec<(&str, &str)> = given
            .iter()
            .map(|(name, text)| (*name, text.as_str()))
            .collect();
        let spec = im.spec.clone();
        let ended = end_producer(
            im.store,
            im.held,
            (&spec.kinds[im.kinds.producer], &strings, &nodes),
            (&mut im.waiting, from),
            &mut im.late[late..],
        );
        if im.check(ended).is_none() {
            return Ok(None);
        }
        let mut hashed = Hashed::default();
        hashed.values(texts);
        for (name, text) in &given {
            hashed.text(name, &json(text));
        }
        hashed.add("workspaces", workspaces.finish());
        Ok(Some(hashed.finish()))
    }
}

struct WorkspaceEach<'a>(&'a mut Listed, &'a mut Vec<i32>);

impl<'de> Element<'de> for WorkspaceEach<'_> {
    fn next<A: SeqAccess<'de>>(
        &mut self,
        im: &mut Importer,
        list: &mut A,
    ) -> Result<bool, A::Error> {
        let Some(read) = list.next_element_seed(Seed(WorkspaceOf {
            im,
            _de: PhantomData,
        }))?
        else {
            return Ok(false);
        };
        if let Some((hashed, node)) = read {
            self.0.add(hashed);
            self.1.push(node);
        }
        Ok(true)
    }
}

kind!(WorkspaceOf);

impl<'de> Kind<'de> for WorkspaceOf<'_, '_, 'de> {
    type Out = Option<(Node, i32)>;

    fn wrong(self) -> Self::Out {
        self.im.shape(None, "is no object");
        None
    }

    fn object<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Out, A::Error> {
        const NAMES: &[&str] = &[
            "root",
            "members",
            "dependencies",
            "unreached",
            "overlays",
            "claims",
        ];
        let im = self.im;
        im.workspace = Workspace::new(im.waiting.subjects.len(), im.late.len());
        let mut root = Field::Missing;
        let (mut members, mut listed) = (Listed::default(), false);
        let mut dependencies = Entries::default();
        let mut unreached: Option<(Vec<i32>, String)> = None;
        let mut values = ValuesOf::default();
        let mut position = 0;
        while let Some(name) = object.next_key_seed(KeyOf(NAMES))? {
            position += 1;
            if im.ignoring() {
                object.next_value::<IgnoredAny>()?;
                continue;
            }
            match name {
                Key::Known(0) => root = field(&mut object, Text)?,
                Key::Known(1) => {
                    let count =
                        im.listed(&mut object, "members", &[3], MemberEach(&mut members))?;
                    listed = im.nonempty(count, "members");
                }
                Key::Known(2) => {
                    let each = DependencyEach(&mut dependencies);
                    let count = im.listed(&mut object, "dependencies", &[1], each)?;
                    if im.nonempty(count, "dependencies") {
                        im.end_dependencies();
                    }
                }
                Key::Known(3) => {
                    let given = field(&mut object, Indices)?;
                    unreached = im.indices("unreached", given);
                }
                Key::Known(at) => im.values(&mut object, at == 5, "workspace", 2, &mut values)?,
                Key::Other(key) => {
                    object.next_value::<IgnoredAny>()?;
                    im.unknown(Some("workspace"), key, position - 1);
                }
            }
        }
        if im.ignoring() {
            return Ok(None);
        }
        if !listed {
            im.shape(Some("members"), "is missing");
            return Ok(None);
        }
        let Some(root) = string(im, root, "root") else {
            return Ok(None);
        };
        if !im.workspace.ended {
            im.end_dependencies();
        }
        if im.ignoring() {
            return Ok(None);
        }
        im.workspace.unreached = unreached.as_ref().map(|(refs, _)| refs.clone());
        let texts = im.subject(values, Path::of(&[PRODUCER, im.workspace.at]));
        let ended = im.workspace.end(&im.kinds, &im.spec, &root, im.store);
        let Some(nodes) = im.check(ended) else {
            return Ok(None);
        };
        settle(&mut im.waiting, &mut im.late, &im.workspace, &nodes);
        let node = nodes[!im.workspace.at as usize];
        let mut hashed = Hashed::default();
        hashed.values(texts);
        if let Some(dependencies) = dependencies.finish() {
            hashed.add("dependencies", dependencies);
        }
        hashed.add("members", members.finish());
        hashed.text("root", &json(&root));
        if let Some((_, text)) = &unreached {
            hashed.text("unreached", text);
        }
        Ok(Some((hashed.finish(), node)))
    }
}

struct DependencyEach<'a>(&'a mut Entries);

impl<'de> Element<'de> for DependencyEach<'_> {
    fn next<A: SeqAccess<'de>>(
        &mut self,
        im: &mut Importer,
        list: &mut A,
    ) -> Result<bool, A::Error> {
        let Some(read) = list.next_element_seed(Seed(DependencyOf {
            im,
            _de: PhantomData,
        }))?
        else {
            return Ok(false);
        };
        if let Some(flat) = read {
            self.0.add(flat);
        }
        Ok(true)
    }
}

kind!(DependencyOf);

impl<'de> Kind<'de> for DependencyOf<'_, '_, 'de> {
    type Out = Option<Flat>;

    fn wrong(self) -> Self::Out {
        self.im.shape(None, "is no object");
        None
    }

    fn object<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Out, A::Error> {
        const NAMES: &[&str] = &["member", "package", "unresolved", "incomplete", "dependsOn"];
        let im = self.im;
        let at = im.workspace.next_dependency();
        let mut member = Field::Missing;
        let mut package: Option<Option<(i32, Flat)>> = None;
        let (mut unresolved, mut incomplete) = (Flag::Missing, Flag::Missing);
        let mut depends_on: Option<(Vec<i32>, String)> = None;
        let mut position = 0;
        while let Some(name) = object.next_key_seed(KeyOf(NAMES))? {
            position += 1;
            if im.ignoring() {
                object.next_value::<IgnoredAny>()?;
                continue;
            }
            match name {
                Key::Known(0) => member = field(&mut object, Text)?,
                Key::Known(1) => {
                    package = Some(im.within(Step::Name("package"), &[1], |im| {
                        object.next_value_seed(Seed(PackageOf {
                            im,
                            _de: PhantomData,
                        }))
                    })?)
                }
                Key::Known(2) => unresolved = field(&mut object, FlagOf)?,
                Key::Known(3) => incomplete = field(&mut object, FlagOf)?,
                Key::Known(_) => {
                    let given = field(&mut object, Indices)?;
                    depends_on = im.indices("dependsOn", given);
                }
                Key::Other(key) => {
                    object.next_value::<IgnoredAny>()?;
                    im.unknown(Some("dependency"), key, position - 1);
                }
            }
        }
        if im.ignoring() {
            return Ok(None);
        }
        if matches!(member, Field::Wrong) {
            im.shape(Some("member"), "is no string");
            return Ok(None);
        }
        let flags = list_flags(unresolved, incomplete, &|| im.at());
        let Some(unresolved) = im.check(flags) else {
            return Ok(None);
        };
        let named = matches!(member, Field::Given(_));
        if named == package.is_some() {
            let names = if named { "both" } else { "neither" };
            im.fail(record(
                "W2",
                format!(
                    "W2: macrograph{} names {names} a member and a package",
                    im.at()
                ),
            ));
            return Ok(None);
        }
        let mut members = Vec::with_capacity(4);
        let depends: &[i32] = depends_on.as_ref().map_or(&[], |(refs, _)| refs);
        match (member, package) {
            (Field::Given(member), _) => {
                if unresolved {
                    im.fail(record(
                        "W2",
                        format!("W2: macrograph{} is an unresolved module", im.at()),
                    ));
                    return Ok(None);
                }
                im.workspace.module(at, &member, depends.to_vec());
                members.push(("member", Flat::Text(json(&member))));
            }
            (_, Some(Some((package, given)))) => {
                let target = [package];
                let mut inputs = vec![("package", Input::Refs(&target))];
                if !depends.is_empty() {
                    inputs.push(("dependsOn", Input::Refs(depends)));
                }
                let incomplete = unresolved && incomplete == Flag::True;
                if unresolved {
                    inputs.push(("unresolved", Input::True));
                    members.push(("unresolved", Flat::Text("true".into())));
                }
                if incomplete {
                    inputs.push(("incomplete", Input::True));
                    members.push(("incomplete", Flat::Text("true".into())));
                }
                let kind = &im.spec.kinds[im.kinds.dependency];
                im.workspace.batch.define(at, kind, &[], &inputs);
                members.push(("package", given));
            }
            _ => {
                im.shape(Some("package"), "is no object");
                return Ok(None);
            }
        }
        if let Some((_, given)) = depends_on {
            members.push(("dependsOn", Flat::Text(given)));
        }
        members.sort_by(|(x, _), (y, _)| compare_code_units(x, y));
        Ok(Some(Flat::object(members)))
    }
}

kind!(PackageOf);

impl<'de> Kind<'de> for PackageOf<'_, '_, 'de> {
    type Out = Option<(i32, Flat)>;

    fn wrong(self) -> Self::Out {
        None
    }

    fn object<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Out, A::Error> {
        const NAMES: &[&str] = &["id", "overlays", "claims"];
        let im = self.im;
        let mut id = Field::Missing;
        let mut values = ValuesOf::default();
        let mut position = 0;
        while let Some(name) = object.next_key_seed(KeyOf(NAMES))? {
            position += 1;
            if im.ignoring() {
                object.next_value::<IgnoredAny>()?;
                continue;
            }
            match name {
                Key::Known(0) => id = field(&mut object, Text)?,
                Key::Known(at) => {
                    im.values(&mut object, at == 2, "producerPackage", 1, &mut values)?
                }
                Key::Other(key) => {
                    object.next_value::<IgnoredAny>()?;
                    im.unknown(Some("package"), key, position - 1);
                }
            }
        }
        if im.ignoring() {
            return Ok(None);
        }
        let Some(id) = string(im, id, "id") else {
            return Ok(None);
        };
        let package = im.workspace.package(&im.kinds, &im.spec, &id);
        let [overlays, claims] = im.subject(values, Path::of(&[PRODUCER, package]));
        let mut members = Vec::with_capacity(3);
        members.extend(claims.map(|claims| ("claims", claims)));
        members.push(("id", Flat::Text(json(&id))));
        members.extend(overlays.map(|overlays| ("overlays", overlays)));
        Ok(Some((package, Flat::object(members))))
    }
}

struct MemberEach<'a>(&'a mut Listed);

impl<'de> Element<'de> for MemberEach<'_> {
    fn next<A: SeqAccess<'de>>(
        &mut self,
        im: &mut Importer,
        list: &mut A,
    ) -> Result<bool, A::Error> {
        let Some(read) = list.next_element_seed(Seed(MemberOf {
            im,
            _de: PhantomData,
        }))?
        else {
            return Ok(false);
        };
        if let Some(node) = read {
            self.0.add(node);
        }
        Ok(true)
    }
}

kind!(MemberOf);

impl<'de> Kind<'de> for MemberOf<'_, '_, 'de> {
    type Out = Option<Node>;

    fn wrong(self) -> Self::Out {
        self.im.shape(None, "is no object");
        None
    }

    fn object<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Out, A::Error> {
        const NAMES: &[&str] = &[
            "key",
            "package",
            "dependencyGroups",
            "dependencies",
            "overlays",
            "claims",
        ];
        let im = self.im;
        let at = im.workspace.batch.reserve();
        im.workspace.members.push(at);
        let workspace = im.workspace.at;
        let mut name = Field::Missing;
        let mut package: Option<Option<(i32, Flat)>> = None;
        let (mut groups, mut refs, mut listed) = (Listed::default(), Vec::new(), false);
        let mut entries = Entries::default();
        let mut values = ValuesOf::default();
        let mut position = 0;
        while let Some(key) = object.next_key_seed(KeyOf(NAMES))? {
            position += 1;
            if im.ignoring() {
                object.next_value::<IgnoredAny>()?;
                continue;
            }
            match key {
                Key::Known(0) => {
                    name = field(&mut object, Text)?;
                    if let Field::Given(name) = &name {
                        let keyed = im.workspace.key(name, at);
                        im.check(keyed);
                    }
                }
                Key::Known(1) => {
                    package = Some(im.within(Step::Name("package"), &[4], |im| {
                        object.next_value_seed(Seed(PackageOf {
                            im,
                            _de: PhantomData,
                        }))
                    })?)
                }
                Key::Known(2) => {
                    let each = GroupEach {
                        hash: &mut groups,
                        refs: &mut refs,
                        member: at,
                    };
                    let count = im.listed(&mut object, "dependencyGroups", &[1], each)?;
                    listed = im.nonempty(count, "dependencyGroups");
                }
                Key::Known(3) => {
                    let each = EntryEach {
                        entries: &mut entries,
                        kind: "memberDependency",
                        path: Path::of(&[PRODUCER, workspace, at]),
                    };
                    let count = im.listed(&mut object, "dependencies", &[3], each)?;
                    im.nonempty(count, "dependencies");
                }
                Key::Known(at) => im.values(&mut object, at == 5, "member", 2, &mut values)?,
                Key::Other(key) => {
                    object.next_value::<IgnoredAny>()?;
                    im.unknown(Some("member"), key, position - 1);
                }
            }
        }
        if im.ignoring() {
            return Ok(None);
        }
        let Some(name) = string(im, name, "key") else {
            return Ok(None);
        };
        let package = match package {
            None => None,
            Some(Some(package)) => Some(package),
            Some(None) => {
                im.shape(Some("package"), "is no object");
                return Ok(None);
            }
        };
        let (target, package) = match package {
            Some((at, flat)) => (Some([at]), Some(flat)),
            None => (None, None),
        };
        let mut inputs = Vec::new();
        if let Some(target) = &target {
            inputs.push(("package", Input::Refs(target)));
        }
        if !refs.is_empty() {
            inputs.push(("dependencyGroups", Input::Refs(&refs)));
        }
        let kind = &im.spec.kinds[im.kinds.member];
        im.workspace
            .batch
            .define(at, kind, &[("key", &name)], &inputs);
        let texts = im.subject(values, Path::of(&[PRODUCER, workspace, at]));
        let mut hashed = Hashed::default();
        hashed.values(texts);
        if let Some(entries) = entries.finish() {
            hashed.add("dependencies", entries);
        }
        if listed {
            hashed.add("dependencyGroups", groups.finish());
        }
        hashed.text("key", &json(&name));
        if let Some(package) = package {
            hashed.add("package", Slot::text(package));
        }
        Ok(Some(hashed.finish()))
    }
}

struct GroupEach<'a> {
    hash: &'a mut Listed,
    refs: &'a mut Vec<i32>,
    member: i32,
}

impl<'de> Element<'de> for GroupEach<'_> {
    fn next<A: SeqAccess<'de>>(
        &mut self,
        im: &mut Importer,
        list: &mut A,
    ) -> Result<bool, A::Error> {
        let group = GroupOf {
            im,
            member: self.member,
            _de: PhantomData,
        };
        let Some(read) = list.next_element_seed(Seed(group))? else {
            return Ok(false);
        };
        if let Some((node, at)) = read {
            self.hash.add(node);
            self.refs.push(at);
        }
        Ok(true)
    }
}

kind!(GroupOf<member: i32>);

impl<'de> Kind<'de> for GroupOf<'_, '_, 'de> {
    type Out = Option<(Node, i32)>;

    fn wrong(self) -> Self::Out {
        self.im.shape(None, "is no object");
        None
    }

    fn object<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Out, A::Error> {
        const NAMES: &[&str] = &[
            "name",
            "unresolved",
            "incomplete",
            "direct",
            "replacements",
            "uses",
            "overlays",
            "claims",
        ];
        let im = self.im;
        let at = im.workspace.batch.reserve();
        let path = Path::of(&[PRODUCER, im.workspace.at, self.member, at]);
        let mut name = Field::Missing;
        let (mut unresolved, mut incomplete) = (Flag::Missing, Flag::Missing);
        let mut direct: Option<(Vec<i32>, String)> = None;
        let (mut replacements, mut replaced, mut listed) = (Vec::new(), String::new(), false);
        let mut uses = Entries::default();
        let mut values = ValuesOf::default();
        let mut position = 0;
        while let Some(key) = object.next_key_seed(KeyOf(NAMES))? {
            position += 1;
            if im.ignoring() {
                object.next_value::<IgnoredAny>()?;
                continue;
            }
            match key {
                Key::Known(0) => name = field(&mut object, Text)?,
                Key::Known(1) => unresolved = field(&mut object, FlagOf)?,
                Key::Known(2) => incomplete = field(&mut object, FlagOf)?,
                Key::Known(3) => {
                    let given = field(&mut object, Indices)?;
                    direct = im.indices("direct", given);
                }
                Key::Known(4) => {
                    let each = ReplacementEach(&mut replacements, &mut replaced);
                    let count = im.listed(&mut object, "replacements", &[1], each)?;
                    listed = im.nonempty(count, "replacements");
                }
                Key::Known(5) => {
                    let each = EntryEach {
                        entries: &mut uses,
                        kind: "use",
                        path,
                    };
                    let count = im.listed(&mut object, "uses", &[3], each)?;
                    im.nonempty(count, "uses");
                }
                Key::Known(at) => im.values(&mut object, at == 7, "group", 2, &mut values)?,
                Key::Other(key) => {
                    object.next_value::<IgnoredAny>()?;
                    im.unknown(Some("dependencyGroup"), key, position - 1);
                }
            }
        }
        if im.ignoring() {
            return Ok(None);
        }
        let Some(name) = string(im, name, "name") else {
            return Ok(None);
        };
        let flags = list_flags(unresolved, incomplete, &|| im.at());
        let Some(unresolved) = im.check(flags) else {
            return Ok(None);
        };
        let incomplete = unresolved && incomplete == Flag::True;
        let mut inputs = Vec::new();
        if unresolved {
            inputs.push(("unresolved", Input::True));
        }
        if incomplete {
            inputs.push(("incomplete", Input::True));
        }
        if let Some((refs, _)) = &direct {
            inputs.push(("direct", Input::Refs(refs)));
        }
        if listed {
            inputs.push(("replacements", Input::Refs(&replacements)));
        }
        let kind = &im.spec.kinds[im.kinds.group];
        im.workspace
            .batch
            .define(at, kind, &[("name", &name)], &inputs);
        let texts = im.subject(values, path);
        let mut hashed = Hashed::default();
        hashed.values(texts);
        if let Some((_, text)) = &direct {
            hashed.text("direct", text);
        }
        if incomplete {
            hashed.text("incomplete", "true");
        }
        hashed.text("name", &json(&name));
        if listed {
            replaced.push(']');
            hashed.text("replacements", &replaced);
        }
        if unresolved {
            hashed.text("unresolved", "true");
        }
        if let Some(uses) = uses.finish() {
            hashed.add("uses", uses);
        }
        Ok(Some((hashed.finish(), at)))
    }
}

struct ReplacementEach<'a>(&'a mut Vec<i32>, &'a mut String);

impl<'de> Element<'de> for ReplacementEach<'_> {
    fn next<A: SeqAccess<'de>>(
        &mut self,
        im: &mut Importer,
        list: &mut A,
    ) -> Result<bool, A::Error> {
        let Some(read) = list.next_element_seed(Seed(ReplacementOf {
            im,
            _de: PhantomData,
        }))?
        else {
            return Ok(false);
        };
        if let Some((at, text)) = read {
            self.0.push(at);
            self.1.push(if self.1.is_empty() { '[' } else { ',' });
            self.1.push_str(&text);
        }
        Ok(true)
    }
}

kind!(ReplacementOf);

impl<'de> Kind<'de> for ReplacementOf<'_, '_, 'de> {
    type Out = Option<(i32, String)>;

    fn wrong(self) -> Self::Out {
        self.im.shape(None, "is no object");
        None
    }

    fn object<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Out, A::Error> {
        const NAMES: &[&str] = &["from", "to"];
        let im = self.im;
        let mut ends: [Option<f64>; 2] = [None, None];
        let mut position = 0;
        while let Some(key) = object.next_key_seed(KeyOf(NAMES))? {
            position += 1;
            if im.ignoring() {
                object.next_value::<IgnoredAny>()?;
                continue;
            }
            match key {
                Key::Known(at) => ends[at] = field(&mut object, Index)?,
                Key::Other(key) => {
                    object.next_value::<IgnoredAny>()?;
                    im.unknown(Some("replacement"), key, position - 1);
                }
            }
        }
        if im.ignoring() {
            return Ok(None);
        }
        let mut refs = [0; 2];
        let mut text = String::from("{");
        for (at, name) in NAMES.iter().enumerate() {
            let Some(index) = ends[at] else {
                im.shape(Some(name), "is no index");
                return Ok(None);
            };
            let Some(found) = im.dependency(index, &|out: &mut String| {
                out.push('.');
                out.push_str(name);
            }) else {
                return Ok(None);
            };
            refs[at] = found;
            if at > 0 {
                text.push(',');
            }
            write_string(name, &mut text);
            text.push(':');
            text.push_str(itoa::Buffer::new().format(index as u64));
        }
        text.push('}');
        let (from, to) = ([refs[0]], [refs[1]]);
        let kind = &im.spec.kinds[im.kinds.replacement];
        let inputs = [("from", Input::Refs(&from)), ("to", Input::Refs(&to))];
        let at = im.workspace.batch.add(kind, &[], &inputs);
        Ok(Some((at, text)))
    }
}

struct EntryEach<'a> {
    entries: &'a mut Entries,
    kind: &'static str,
    path: Path,
}

impl<'de> Element<'de> for EntryEach<'_> {
    fn next<A: SeqAccess<'de>>(
        &mut self,
        im: &mut Importer,
        list: &mut A,
    ) -> Result<bool, A::Error> {
        let entry = EntryOf {
            im,
            kind: self.kind,
            path: self.path,
            _de: PhantomData,
        };
        let Some(read) = list.next_element_seed(Seed(entry))? else {
            return Ok(false);
        };
        if let Some(flat) = read {
            self.entries.add(flat);
        }
        Ok(true)
    }
}

kind!(EntryOf<kind: &'static str, path: Path>);

impl<'de> Kind<'de> for EntryOf<'_, '_, 'de> {
    type Out = Option<Flat>;

    fn wrong(self) -> Self::Out {
        self.im.shape(None, "is no object");
        None
    }

    fn object<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Out, A::Error> {
        const NAMES: &[&str] = &["dependency", "overlays", "claims"];
        let im = self.im;
        let mut dependency = None;
        let mut values = ValuesOf::default();
        let mut position = 0;
        while let Some(key) = object.next_key_seed(KeyOf(NAMES))? {
            position += 1;
            if im.ignoring() {
                object.next_value::<IgnoredAny>()?;
                continue;
            }
            match key {
                Key::Known(0) => dependency = field(&mut object, Index)?,
                Key::Known(at) => im.values(&mut object, at == 2, self.kind, 1, &mut values)?,
                Key::Other(key) => {
                    object.next_value::<IgnoredAny>()?;
                    im.unknown(Some(self.kind), key, position - 1);
                }
            }
        }
        if im.ignoring() {
            return Ok(None);
        }
        let Some(index) = dependency else {
            im.shape(Some("dependency"), "is no index");
            return Ok(None);
        };
        if !values.given {
            im.shape(Some("overlays"), "is missing");
            return Ok(None);
        }
        let Some(found) = im.dependency(index, &|out: &mut String| out.push_str(".dependency"))
        else {
            return Ok(None);
        };
        let values = im.subject(values, self.path.with(found));
        let index = itoa::Buffer::new().format(index as u64).to_string();
        Ok(Flat::entry(("dependency", Flat::Text(index)), values))
    }
}

struct PackageEntryEach<'a>(&'a mut Entries);

impl<'de> Element<'de> for PackageEntryEach<'_> {
    fn next<A: SeqAccess<'de>>(
        &mut self,
        im: &mut Importer,
        list: &mut A,
    ) -> Result<bool, A::Error> {
        let Some(read) = list.next_element_seed(Seed(PackageEntryOf {
            im,
            _de: PhantomData,
        }))?
        else {
            return Ok(false);
        };
        if let Some(flat) = read {
            self.0.add(flat);
        }
        Ok(true)
    }
}

kind!(PackageEntryOf);

impl<'de> Kind<'de> for PackageEntryOf<'_, '_, 'de> {
    type Out = Option<Flat>;

    fn wrong(self) -> Self::Out {
        self.im.shape(None, "is no object");
        None
    }

    fn object<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Out, A::Error> {
        const NAMES: &[&str] = &["package", "overlays", "claims"];
        let im = self.im;
        let mut package: Option<Option<Field<String>>> = None;
        let mut values = ValuesOf::default();
        let mut position = 0;
        while let Some(key) = object.next_key_seed(KeyOf(NAMES))? {
            position += 1;
            if im.ignoring() {
                object.next_value::<IgnoredAny>()?;
                continue;
            }
            match key {
                Key::Known(0) => {
                    package = Some(im.within(Step::Name("package"), &[1], |im| {
                        object.next_value_seed(Seed(PackageIdOf {
                            im,
                            _de: PhantomData,
                        }))
                    })?)
                }
                Key::Known(at) => im.values(&mut object, at == 2, "package", 2, &mut values)?,
                Key::Other(key) => {
                    object.next_value::<IgnoredAny>()?;
                    im.unknown(Some("package"), key, position - 1);
                }
            }
        }
        if im.ignoring() {
            return Ok(None);
        }
        let id = match package {
            Some(Some(Field::Given(id))) => id,
            Some(Some(missing)) => {
                let detail = match missing {
                    Field::Missing => "is missing",
                    _ => "is no string",
                };
                im.shape(Some("package.id"), detail);
                return Ok(None);
            }
            _ => {
                im.shape(Some("package"), "is no object");
                return Ok(None);
            }
        };
        if !values.given {
            im.shape(Some("overlays"), "is missing");
            return Ok(None);
        }
        let package = format!("{{\"id\":{}}}", json(&id));
        let values = im.package_values(values, id.into());
        Ok(Flat::entry(("package", Flat::Text(package)), values))
    }
}

kind!(PackageIdOf);

impl<'de> Kind<'de> for PackageIdOf<'_, '_, 'de> {
    type Out = Option<Field<String>>;

    fn wrong(self) -> Self::Out {
        None
    }

    fn object<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Out, A::Error> {
        let im = self.im;
        let mut id = Field::Missing;
        let mut position = 0;
        while let Some(key) = object.next_key_seed(KeyOf(&["id"]))? {
            position += 1;
            if im.ignoring() {
                object.next_value::<IgnoredAny>()?;
                continue;
            }
            match key {
                Key::Known(_) => id = field(&mut object, Text)?,
                Key::Other(key) => {
                    object.next_value::<IgnoredAny>()?;
                    im.unknown(Some("package"), key, position - 1);
                }
            }
        }
        Ok(Some(id))
    }
}

kind!(ValuesSeed<claims: bool, kind: &'static str, into: &'i mut ValuesOf>);

impl<'de> Kind<'de> for ValuesSeed<'_, '_, 'de> {
    type Out = ();

    fn wrong(self) {
        self.im.shape(None, "is no object");
    }

    fn object<A: MapAccess<'de>>(self, mut object: A) -> Result<(), A::Error> {
        let im = self.im;
        let mut position = 0;
        while let Some(key) = object.next_key::<String>()? {
            if im.ignoring() {
                object.next_value::<IgnoredAny>()?;
                continue;
            }
            let raw: Box<RawValue> = object.next_value()?;
            im.value(key, position, &raw, self.claims, self.kind, self.into);
            position += 1;
        }
        if position == 0 && !im.ignoring() {
            im.shape(None, "is empty");
        }
        Ok(())
    }
}
