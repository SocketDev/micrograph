use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::value::RawValue;

use crate::graph::unknown::Unknown;
use crate::macrograph::graph::Path;
use crate::macrograph::read::{Reading, Refused, shape_at};
use crate::overlay::declarations::Declared;
use crate::overlay::error::OverlayError;
use crate::overlay::json::{View, write_string};
use crate::overlay::registry::{Declaration as Spec, Registry};
use crate::overlay::write::held::Held;
use crate::util::js::{array_index, compare_code_units, number};
use crate::util::seeded::{HashMap, HashSet};

/// Where a member is among its object's, as a JavaScript object orders
/// them: integer keys first, ascending, then the rest as given.
pub fn property(name: &str, position: u32) -> [u32; 2] {
    match array_index(name) {
        Some(index) => [0, index],
        None => [1, position],
    }
}

/// The overlay names a macrograph's values may have: built in, then declared.
pub struct Names {
    pub read: bool,
    declared: Vec<Arc<Declared>>,
    by_name: HashMap<String, Vec<Arc<Declared>>>,
    names: HashSet<String>,
    namespaces: HashSet<String>,
}

impl Names {
    pub fn new(built_ins: &Registry) -> Names {
        let mut names = Names {
            read: false,
            declared: Vec::new(),
            by_name: HashMap::default(),
            names: HashSet::default(),
            namespaces: HashSet::default(),
        };
        names.add(built_ins.entries.iter().map(|(name, _)| name.clone()));
        names
    }

    fn add(&mut self, names: impl Iterator<Item = String>) {
        for name in names {
            if let Some((space, _)) = name.split_once('.') {
                self.namespaces.insert(space.to_string());
            }
            self.names.insert(name);
        }
    }

    pub fn declare(&mut self, declared: Vec<Arc<Declared>>) {
        for one in &declared {
            if one.subject.is_some() {
                self.by_name
                    .entry(one.name.clone())
                    .or_default()
                    .push(one.clone());
            }
        }
        let names: Vec<String> = self.by_name.keys().cloned().collect();
        self.add(names.into_iter());
        self.declared = declared;
        self.read = true;
    }

    /// Whether declarations not read yet may change what `key` names, the
    /// namespace of built-in overlays aside.
    pub fn is_late(&self, held: &mut Held, key: &str) -> bool {
        self.is_late_name(held, key) && !self.namespaces.contains(key)
    }

    fn is_late_name(&self, held: &mut Held, name: &str) -> bool {
        !self.read && (name.contains('#') || held.owners_mut().built_in_at(name).is_none())
    }

    pub fn is_namespace(&self, key: &str) -> bool {
        self.namespaces.contains(key)
    }

    pub fn declares(&self, name: &str) -> bool {
        self.by_name.contains_key(name)
    }

    fn is_name(&self, key: &str) -> bool {
        let name = key.split_once('#').map_or(key, |(name, _)| name);
        self.names.contains(name)
    }

    // Keys of names no overlay has are skipped (E3).
    fn owner_of(
        &self,
        held: &mut Held,
        key: &str,
        place: &dyn Fn() -> String,
    ) -> Reading<Option<usize>> {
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
                return Err(shape_at(
                    &format!("{}.{key}", place()),
                    &format!("names no declared overlay {name}"),
                ));
            };
            return Ok(Some(held.owners_mut().declared_at(&declared)));
        }
        if let Some(built_in) = held.owners_mut().built_in_at(key) {
            return Ok(Some(built_in));
        }
        let declared = self.by_name.get(key).map_or(&[][..], Vec::as_slice);
        if declared.len() > 1 {
            return Err(shape_at(
                &format!("{}.{key}", place()),
                &format!("names {} declared overlays", declared.len()),
            ));
        }
        Ok(declared
            .first()
            .map(|one| held.owners_mut().declared_at(one)))
    }
}

/// A value kept for a subject: its overlay, and one value of the pool.
pub struct Kept {
    pub order: [u32; 5],
    pub owner: u32,
    pub value: u32,
    pub claims: bool,
}

/// What one member of a subject's overlays or claims gives: values kept,
/// parts skipped, and its value as the macrograph's canonical JSON has it,
/// empty where it keeps none.
#[derive(Default)]
pub struct Outcome {
    pub kept: Vec<Kept>,
    pub skips: Vec<(Unknown, Vec<u32>)>,
    pub text: String,
    /// A namespace's members read, and those to read once the declarations are.
    pub members: Vec<(String, String)>,
    pub late: Vec<(String, [u32; 2], String)>,
}

/// A member of a subject's overlays or claims, as the reader meets it.
pub struct Given<'g> {
    pub key: &'g str,
    pub property: [u32; 2],
    pub value: &'g str,
    pub claims: bool,
    pub kind: &'static str,
}

impl Given<'_> {
    fn member(&self) -> &'static str {
        if self.claims { "claims" } else { "overlays" }
    }
}

/// Reads `given` as `names` name it, `at` naming its subject's object.
pub fn read(
    names: &Names,
    held: &mut Held,
    given: &Given,
    at: &dyn Fn() -> String,
) -> Reading<Outcome> {
    let mut outcome = Outcome::default();
    let place = || format!("{}.{}", at(), given.member());
    let claims = u32::from(given.claims);
    if names.is_name(given.key) {
        let owner = names.owner_of(held, given.key, &place)?;
        if let Some(owner) = keeps(held, owner, at, given.kind)? {
            let order = [claims, given.property[0], given.property[1], 0, 0];
            outcome.text = keep(
                held,
                owner,
                given.value,
                given.claims,
                order,
                &mut outcome.kept,
            )?;
        }
    } else if names.namespaces.contains(given.key) {
        let members = match members_of(given.value) {
            Some(members) if !members.is_empty() => members,
            _ => {
                return Err(shape_at(
                    &format!("{}.{}", place(), given.key),
                    "is no object with members",
                ));
            }
        };
        for (position, (member, value)) in members.iter().enumerate() {
            let property = property(member, position as u32);
            if names.is_late_name(held, &format!("{}.{member}", given.key)) {
                outcome
                    .late
                    .push((member.to_string(), property, value.to_string()));
                continue;
            }
            if let Some(text) = read_member(
                names,
                held,
                given,
                member,
                property,
                value,
                at,
                &mut outcome,
            )? {
                outcome.members.push((member.to_string(), text));
            }
        }
        if outcome.late.is_empty() && !outcome.members.is_empty() {
            outcome
                .members
                .sort_by(|(x, _), (y, _)| compare_code_units(x, y));
            object_text(
                outcome
                    .members
                    .iter()
                    .map(|(name, text)| (name.as_str(), text.as_str())),
                &mut outcome.text,
            );
        }
    } else {
        outcome.skips.push((
            Unknown::Overlay(given.key.to_string()),
            given.property.to_vec(),
        ));
    }
    Ok(outcome)
}

/// Reads member `member` of namespace `given`, into `outcome`; its text if kept.
#[allow(clippy::too_many_arguments)]
pub fn read_member(
    names: &Names,
    held: &mut Held,
    given: &Given,
    member: &str,
    [rank, index]: [u32; 2],
    value: &str,
    at: &dyn Fn() -> String,
    outcome: &mut Outcome,
) -> Reading<Option<String>> {
    let full = format!("{}.{member}", given.key);
    let place = || format!("{}.{}", at(), given.member());
    let owner = names.owner_of(held, &full, &place)?;
    let [key_rank, key_index] = given.property;
    if owner.is_none() {
        outcome.skips.push((
            Unknown::Overlay(full),
            vec![key_rank, key_index, rank, index],
        ));
        return Ok(None);
    }
    let Some(owner) = keeps(held, owner, at, given.kind)? else {
        return Ok(None);
    };
    let order = [u32::from(given.claims), key_rank, key_index, rank, index];
    keep(held, owner, value, given.claims, order, &mut outcome.kept).map(Some)
}

/// A member of values read before the declarations, kept to read once they are.
pub struct Late {
    pub path: Path,
    pub package: Option<usize>,
    pub key: Box<str>,
    /// A member of the namespace `key`, by name and place among its members.
    pub member: Option<(Box<str>, [u32; 2])>,
    pub property: [u32; 2],
    pub value: Box<str>,
    pub claims: bool,
    pub kind: &'static str,
    pub at: Box<str>,
    pub walk: Vec<u32>,
}

impl Late {
    pub fn given(&self) -> Given<'_> {
        Given {
            key: &self.key,
            property: self.property,
            value: &self.value,
            claims: self.claims,
            kind: self.kind,
        }
    }

    /// Reads it as `names` name it.
    pub fn read(&self, names: &Names, held: &mut Held) -> Reading<Outcome> {
        let at = || self.at.to_string();
        let given = self.given();
        let Some((member, property)) = &self.member else {
            return read(names, held, &given, &at);
        };
        let mut outcome = Outcome::default();
        if let Some(text) = read_member(
            names,
            held,
            &given,
            member,
            *property,
            &self.value,
            &at,
            &mut outcome,
        )? {
            outcome.text = text;
        }
        Ok(outcome)
    }
}

// The owner of a value kept, if kept: not one whose writers leave it out.
fn keeps(
    held: &Held,
    owner: Option<usize>,
    at: &dyn Fn() -> String,
    kind: &str,
) -> Reading<Option<usize>> {
    let Some(at_owner) = owner else {
        return Ok(None);
    };
    let owner = &held.owners().all()[at_owner];
    match &owner.spec {
        Spec::Shared { .. } => Err(OverlayError::new(
            "O1",
            owner.name.clone(),
            format!("is a shared type, but has a value at {}", at()),
        )
        .into()),
        Spec::Overlay { written: false, .. } => Ok(None),
        Spec::Overlay { subject, .. } if subject != kind => Err(OverlayError::new(
            "O1",
            owner.name.clone(),
            format!(
                "is of {subject} subjects, but has a value on a {kind} at {}",
                at()
            ),
        )
        .into()),
        Spec::Overlay { .. } => Ok(Some(at_owner)),
    }
}

fn o3(name: &str, detail: &str) -> Refused {
    OverlayError::new("O3", name, detail).into()
}

// Pools a value of `owner`, each of a list's checked against its type; its text.
fn keep(
    held: &mut Held,
    owner: usize,
    text: &str,
    claims: bool,
    order: [u32; 5],
    into: &mut Vec<Kept>,
) -> Reading<String> {
    let Spec::Overlay { repeatable, .. } = held.owners().all()[owner].spec else {
        unreachable!("the reader keeps only overlays' values");
    };
    let name = |held: &Held| held.owners().all()[owner].name.clone();
    if claims && repeatable {
        return Err(o3(&name(held), "is repeatable, but has claims"));
    }
    let value = held.value(text)?;
    let pool = held.pool();
    let id = pool.id(value).expect("the pool holds the value it read");
    let start = into.len();
    if repeatable || claims {
        match pool.view(id) {
            View::Array(elements) if !elements.is_empty() => {
                into.extend(elements.iter().map(|element| Kept {
                    order,
                    owner: owner as u32,
                    value: element.index() as u32,
                    claims,
                }))
            }
            _ => {
                let what = if claims {
                    "has claims"
                } else {
                    "is repeatable, but a value is"
                };
                return Err(o3(&name(held), &format!("{what} no list of values")));
            }
        }
    } else {
        into.push(Kept {
            order,
            owner: owner as u32,
            value,
            claims,
        });
    }
    let type_ = held.owners().all()[owner].spec.value();
    for kept in &into[start..] {
        let element = pool
            .id(kept.value)
            .expect("the pool holds the value it read");
        if !type_.accepts(pool, element) {
            return Err(o3(&name(held), "has a value its spec refuses"));
        }
    }
    let mut written = String::new();
    pool.write(id, &mut written);
    Ok(written)
}

/// Writes `{"name":text,…}`, the names given in code-unit order.
pub fn object_text<'t>(members: impl Iterator<Item = (&'t str, &'t str)>, out: &mut String) {
    out.push('{');
    for (at, (name, text)) in members.enumerate() {
        if at > 0 {
            out.push(',');
        }
        write_string(name, out);
        out.push(':');
        out.push_str(text);
    }
    out.push('}');
}

/// An object's members, each value as its text, in the order given; none for another kind.
fn members_of(raw: &str) -> Option<Vec<(Cow<'_, str>, &str)>> {
    struct Members;

    impl<'de> Visitor<'de> for Members {
        type Value = Option<Vec<(Cow<'de, str>, &'de str)>>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("JSON")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Value, A::Error> {
            let mut read = Vec::new();
            while let Some(name) = object.next_key::<Cow<'de, str>>()? {
                read.push((name, object.next_value::<&RawValue>()?.get()));
            }
            Ok(Some(read))
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Self::Value, A::Error> {
            while list.next_element::<IgnoredAny>()?.is_some() {}
            Ok(None)
        }

        fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
    }

    let mut deserializer = serde_json::Deserializer::from_str(raw);
    deserializer.deserialize_any(Members).ok().flatten()
}
