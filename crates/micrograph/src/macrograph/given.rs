use std::cell::Cell;
use std::fmt;
use std::marker::PhantomData;
use std::rc::Rc;

use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::value::RawValue;

use crate::util::interner::{Interner, Symbol};
use crate::work::Fail;

/// A value's JSON text, with no whitespace outside its strings.
pub type Raw<'a> = &'a str;

/// A macrograph as given, its members read as far as their kinds, and each
/// member a kind refuses kept as such, for the reader to refuse in its order.
pub struct Given {
    pub texts: Interner,
    values: Interner,
    // Every object's overlays and claims, and its members of names no reader knows, by `Run`.
    named: Vec<(Symbol, Symbol)>,
    unknown: Vec<Symbol>,
    pub root: Root,
    /// Whether the text is a JSON object.
    pub object: bool,
}

impl Given {
    pub fn named(&self, run: Run) -> &[(Symbol, Symbol)] {
        &self.named[run.range()]
    }

    pub fn value(&self, value: Symbol) -> Raw<'_> {
        self.values.resolve(value)
    }

    pub fn unknown(&self, run: Run) -> &[Symbol] {
        &self.unknown[run.range()]
    }
}

/// Where one object's entries are in a list `Given` holds for every object.
#[derive(Clone, Copy, Default)]
pub struct Run {
    start: u32,
    len: u32,
}

impl Run {
    fn range(self) -> std::ops::Range<usize> {
        self.start as usize..(self.start + self.len) as usize
    }
}

#[derive(Default)]
pub enum Field<T> {
    #[default]
    Missing,
    /// Of another JSON kind than the member's.
    Wrong,
    Given(T),
}

impl<T> Field<T> {
    pub fn given(&self) -> Option<&T> {
        match self {
            Field::Given(value) => Some(value),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Flag {
    #[default]
    Missing,
    True,
    Other,
}

/// A JSON number that is an integer of at least 0, as the reader's index; or not.
#[derive(Clone, Copy, PartialEq)]
pub struct Index(f64);

impl Index {
    const NOT: Index = Index(-1.0);

    pub fn position(self) -> Option<f64> {
        (self.0 >= 0.0).then_some(self.0)
    }
}

impl Default for Index {
    fn default() -> Self {
        Index::NOT
    }
}

pub type Listed<T> = Field<Vec<Element<T>>>;

pub enum Element<T> {
    /// Not an object.
    Wrong,
    Given(T),
}

/// Members of an object, in the order given, each value as its text.
pub type Named = Field<Run>;

#[derive(Default)]
pub struct Values {
    pub overlays: Named,
    pub claims: Named,
}

#[derive(Default)]
pub struct Root {
    pub spec: Field<Symbol>,
    pub encoding: Field<Symbol>,
    pub version: Field<f64>,
    pub declarations: Listed<Declaration>,
    pub producers: Listed<Producer>,
    pub packages: Listed<PackageValues>,
    pub unknown: Run,
}

#[derive(Default)]
pub struct Declaration {
    pub name: Field<Symbol>,
    pub subject: Field<Symbol>,
    pub uses: Field<Vec<Index>>,
    pub repeatable: Flag,
    pub shared: Flag,
    pub value: Option<Symbol>,
}

#[derive(Default)]
pub struct Producer {
    pub tool: Field<Symbol>,
    pub source: Field<Symbol>,
    pub run: Field<Symbol>,
    pub workspaces: Listed<Workspace>,
    pub values: Values,
    pub unknown: Run,
}

#[derive(Default)]
pub struct Workspace {
    pub root: Field<Symbol>,
    pub members: Listed<Member>,
    pub dependencies: Listed<Dependency>,
    pub unreached: Field<Vec<Index>>,
    pub values: Values,
    pub unknown: Run,
}

#[derive(Default)]
pub struct Member {
    pub key: Field<Symbol>,
    pub package: Option<Element<Package>>,
    pub groups: Listed<Group>,
    pub values: Values,
    pub dependencies: Listed<DependencyValues>,
    pub unknown: Run,
}

#[derive(Default)]
pub struct Package {
    pub id: Field<Symbol>,
    pub values: Values,
    pub unknown: Run,
}

#[derive(Default)]
pub struct Group {
    pub name: Field<Symbol>,
    pub unresolved: Flag,
    pub incomplete: Flag,
    pub direct: Field<Vec<Index>>,
    pub replacements: Listed<Replacement>,
    pub values: Values,
    pub uses: Listed<DependencyValues>,
    pub unknown: Run,
}

#[derive(Default)]
pub struct Replacement {
    pub from: Index,
    pub to: Index,
    pub unknown: Run,
}

#[derive(Default)]
pub struct Dependency {
    pub member: Field<Symbol>,
    pub package: Option<Element<Package>>,
    pub unresolved: Flag,
    pub incomplete: Flag,
    pub depends_on: Field<Vec<Index>>,
    pub unknown: Run,
}

#[derive(Default)]
pub struct DependencyValues {
    pub dependency: Index,
    pub values: Values,
    pub unknown: Run,
}

#[derive(Default)]
pub struct PackageId {
    pub id: Field<Symbol>,
    pub unknown: Run,
}

#[derive(Default)]
pub struct PackageValues {
    pub package: Option<Element<PackageId>>,
    pub values: Values,
    pub unknown: Run,
}

/// Reads `input`, its member names and strings as their texts and its values
/// as `Raw`. Sets `encoding` once its object names one.
pub fn given(input: impl std::io::Read, encoding: Rc<Cell<bool>>) -> serde_json::Result<Given> {
    let mut parts = Parts {
        encoding,
        ..Parts::default()
    };
    let mut deserializer = serde_json::Deserializer::from_reader(input);
    let root = Read::<RootOf>::new(&mut parts).deserialize(&mut deserializer)?;
    deserializer.end()?;
    let (root, object) = match root {
        Element::Given(root) => (root, true),
        Element::Wrong => (Root::default(), false),
    };
    let Parts {
        texts,
        mut values,
        mut named,
        mut unknown,
        ..
    } = parts;
    values.shrink_to_fit();
    named.shrink_to_fit();
    unknown.shrink_to_fit();
    Ok(Given {
        texts,
        values,
        named,
        unknown,
        root,
        object,
    })
}

#[derive(Default)]
struct Parts {
    texts: Interner,
    values: Interner,
    named: Vec<(Symbol, Symbol)>,
    unknown: Vec<Symbol>,
    encoding: Rc<Cell<bool>>,
    minified: String,
}

impl Parts {
    fn intern<E: serde::de::Error>(&mut self, text: &str) -> Result<Symbol, E> {
        self.texts.intern(text).map_err(interning)
    }

    fn value<E: serde::de::Error>(&mut self, raw: &RawValue) -> Result<Symbol, E> {
        minify(raw.get(), &mut self.minified);
        self.values.intern(&self.minified).map_err(interning)
    }
}

fn interning<E: serde::de::Error>(fail: Fail) -> E {
    match fail {
        Fail::Error(message) => E::custom(message),
        other => E::custom(format!("{other:?}")),
    }
}

// JSON's whitespace outside strings dropped: values that differ only in layout are one.
fn minify(text: &str, into: &mut String) {
    into.clear();
    let (mut from, mut in_string, mut escaped) = (0, false, false);
    for (at, byte) in text.bytes().enumerate() {
        match (in_string, byte) {
            (true, _) if escaped => escaped = false,
            (true, b'\\') => escaped = true,
            (_, b'"') => in_string = !in_string,
            (false, b' ' | b'\t' | b'\n' | b'\r') => {
                into.push_str(&text[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    into.push_str(&text[from..]);
}

fn run(start: usize, end: usize) -> Run {
    let fit = |at: usize| u32::try_from(at).expect("a macrograph's members fit a run");
    Run {
        start: fit(start),
        len: fit(end - start),
    }
}

// A value of the kind `T` reads; any other kind read through and kept as such.
struct Read<'t, 'de, T> {
    parts: &'t mut Parts,
    kind: PhantomData<(T, &'de ())>,
}

impl<'t, 'de, T> Read<'t, 'de, T> {
    fn new(parts: &'t mut Parts) -> Self {
        Read {
            parts,
            kind: PhantomData,
        }
    }
}

trait Kind<'de>: Sized {
    type Out;

    fn wrong() -> Self::Out;

    fn text<E: serde::de::Error>(_: &mut Parts, _: &str) -> Result<Self::Out, E> {
        Ok(Self::wrong())
    }

    fn number(_: f64) -> Self::Out {
        Self::wrong()
    }

    fn flag(_: bool) -> Self::Out {
        Self::wrong()
    }

    fn list<A: SeqAccess<'de>>(_: &mut Parts, mut list: A) -> Result<Self::Out, A::Error> {
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Self::wrong())
    }

    fn object<A: MapAccess<'de>>(_: &mut Parts, mut object: A) -> Result<Self::Out, A::Error> {
        while object.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(Self::wrong())
    }
}

impl<'de, T: Kind<'de>> DeserializeSeed<'de> for Read<'_, 'de, T> {
    type Value = T::Out;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<T::Out, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de, T: Kind<'de>> Visitor<'de> for Read<'_, 'de, T> {
    type Value = T::Out;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("JSON")
    }

    fn visit_bool<E>(self, flag: bool) -> Result<T::Out, E> {
        Ok(T::flag(flag))
    }

    fn visit_i64<E>(self, number: i64) -> Result<T::Out, E> {
        Ok(T::number(number as f64))
    }

    fn visit_u64<E>(self, number: u64) -> Result<T::Out, E> {
        Ok(T::number(number as f64))
    }

    fn visit_f64<E>(self, number: f64) -> Result<T::Out, E> {
        Ok(T::number(number))
    }

    fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<T::Out, E> {
        T::text(self.parts, text)
    }

    fn visit_unit<E>(self) -> Result<T::Out, E> {
        Ok(T::wrong())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, list: A) -> Result<T::Out, A::Error> {
        T::list(self.parts, list)
    }

    fn visit_map<A: MapAccess<'de>>(self, object: A) -> Result<T::Out, A::Error> {
        T::object(self.parts, object)
    }
}

struct Text;

impl<'de> Kind<'de> for Text {
    type Out = Field<Symbol>;

    fn wrong() -> Field<Symbol> {
        Field::Wrong
    }

    fn text<E: serde::de::Error>(parts: &mut Parts, text: &str) -> Result<Field<Symbol>, E> {
        parts.intern(text).map(Field::Given)
    }
}

struct Float;

impl Kind<'_> for Float {
    type Out = Field<f64>;

    fn wrong() -> Field<f64> {
        Field::Wrong
    }

    fn number(number: f64) -> Field<f64> {
        Field::Given(number)
    }
}

struct Number;

impl Kind<'_> for Number {
    type Out = Index;

    fn wrong() -> Index {
        Index::NOT
    }

    fn number(number: f64) -> Index {
        if number.fract() == 0.0 && number >= 0.0 {
            Index(number)
        } else {
            Index::NOT
        }
    }
}

struct FlagOf;

impl Kind<'_> for FlagOf {
    type Out = Flag;

    fn wrong() -> Flag {
        Flag::Other
    }

    fn flag(flag: bool) -> Flag {
        if flag { Flag::True } else { Flag::Other }
    }
}

struct Indices;

impl<'de> Kind<'de> for Indices {
    type Out = Field<Vec<Index>>;

    fn wrong() -> Self::Out {
        Field::Wrong
    }

    fn list<A: SeqAccess<'de>>(parts: &mut Parts, mut list: A) -> Result<Self::Out, A::Error> {
        let mut read = Vec::new();
        while let Some(index) = list.next_element_seed(Read::<Number>::new(parts))? {
            read.push(index);
        }
        read.shrink_to_fit();
        Ok(Field::Given(read))
    }
}

struct ListOf<T>(PhantomData<T>);

impl<'de, T: Kind<'de, Out = Element<O>>, O> Kind<'de> for ListOf<T> {
    type Out = Listed<O>;

    fn wrong() -> Self::Out {
        Field::Wrong
    }

    fn list<A: SeqAccess<'de>>(parts: &mut Parts, mut list: A) -> Result<Self::Out, A::Error> {
        let mut read = Vec::new();
        while let Some(element) = list.next_element_seed(Read::<T>::new(parts))? {
            read.push(element);
        }
        read.shrink_to_fit();
        Ok(Field::Given(read))
    }
}

struct NamedOf;

impl<'de> Kind<'de> for NamedOf {
    type Out = Named;

    fn wrong() -> Self::Out {
        Field::Wrong
    }

    fn object<A: MapAccess<'de>>(parts: &mut Parts, mut object: A) -> Result<Self::Out, A::Error> {
        let start = parts.named.len();
        while let Some(name) = object.next_key::<std::borrow::Cow<str>>()? {
            let value: Box<RawValue> = object.next_value()?;
            let name = parts.intern(&name)?;
            let value = parts.value(&value)?;
            parts.named.push((name, value));
        }
        Ok(Field::Given(run(start, parts.named.len())))
    }
}

fn field<'de, T: Kind<'de>, A: MapAccess<'de>>(
    parts: &mut Parts,
    object: &mut A,
) -> Result<T::Out, A::Error> {
    object.next_value_seed(Read::<T>::new(parts))
}

// Names an object's reader does not know, met between its other members.
fn unknown<'de, A: MapAccess<'de>>(
    parts: &mut Parts,
    object: &mut A,
    name: &str,
    into: &mut Vec<Symbol>,
) -> Result<(), A::Error> {
    object.next_value::<IgnoredAny>()?;
    into.push(parts.intern(name)?);
    Ok(())
}

fn unknown_run(parts: &mut Parts, names: Vec<Symbol>) -> Run {
    let start = parts.unknown.len();
    parts.unknown.extend(names);
    run(start, parts.unknown.len())
}

fn values<'de, A: MapAccess<'de>>(
    parts: &mut Parts,
    object: &mut A,
    name: &str,
    values: &mut Values,
) -> Result<bool, A::Error> {
    match name {
        "overlays" => values.overlays = field::<NamedOf, A>(parts, object)?,
        "claims" => values.claims = field::<NamedOf, A>(parts, object)?,
        _ => return Ok(false),
    }
    Ok(true)
}

// Each object kind's members: `name => (Kind, field)`; values and unknown names besides.
macro_rules! objects {
    ($($kind:ident: $out:ident { $($name:literal => ($of:ty, $field:ident)),* $(,)? } $values:tt;)*) => {
        $(
            struct $kind;

            impl<'de> Kind<'de> for $kind {
                type Out = Element<$out>;

                fn wrong() -> Self::Out {
                    Element::Wrong
                }

                fn object<A: MapAccess<'de>>(
                    parts: &mut Parts,
                    mut object: A,
                ) -> Result<Self::Out, A::Error> {
                    let mut read: $out = Default::default();
                    let mut unknown = Vec::new();
                    while let Some(name) = object.next_key::<std::borrow::Cow<str>>()? {
                        match &*name {
                            $($name => read.$field = field::<$of, A>(parts, &mut object)?,)*
                            name => objects!(@values $values, parts, object, name, read, unknown),
                        }
                    }
                    read.unknown = unknown_run(parts, unknown);
                    Ok(Element::Given(read))
                }
            }
        )*
    };
    (@values values, $parts:ident, $object:ident, $name:ident, $read:ident, $unknown:ident) => {
        if !values($parts, &mut $object, $name, &mut $read.values)? {
            unknown($parts, &mut $object, $name, &mut $unknown)?;
        }
    };
    (@values none, $parts:ident, $object:ident, $name:ident, $read:ident, $unknown:ident) => {
        unknown($parts, &mut $object, $name, &mut $unknown)?
    };
}

struct Optional<T>(PhantomData<T>);

impl<'de, T: Kind<'de>> Kind<'de> for Optional<T> {
    type Out = Option<T::Out>;

    fn wrong() -> Self::Out {
        Some(T::wrong())
    }

    fn text<E: serde::de::Error>(parts: &mut Parts, text: &str) -> Result<Self::Out, E> {
        T::text(parts, text).map(Some)
    }

    fn number(number: f64) -> Self::Out {
        Some(T::number(number))
    }

    fn flag(flag: bool) -> Self::Out {
        Some(T::flag(flag))
    }

    fn list<A: SeqAccess<'de>>(parts: &mut Parts, list: A) -> Result<Self::Out, A::Error> {
        T::list(parts, list).map(Some)
    }

    fn object<A: MapAccess<'de>>(parts: &mut Parts, object: A) -> Result<Self::Out, A::Error> {
        T::object(parts, object).map(Some)
    }
}

struct DeclarationOf;

impl<'de> Kind<'de> for DeclarationOf {
    type Out = Element<Declaration>;

    fn wrong() -> Self::Out {
        Element::Wrong
    }

    // Members of no name it knows are not the reader's to name.
    fn object<A: MapAccess<'de>>(parts: &mut Parts, mut object: A) -> Result<Self::Out, A::Error> {
        let mut read = Declaration::default();
        while let Some(name) = object.next_key::<std::borrow::Cow<str>>()? {
            match &*name {
                "name" => read.name = field::<Text, A>(parts, &mut object)?,
                "subject" => read.subject = field::<Text, A>(parts, &mut object)?,
                "uses" => read.uses = field::<Indices, A>(parts, &mut object)?,
                "repeatable" => read.repeatable = field::<FlagOf, A>(parts, &mut object)?,
                "shared" => read.shared = field::<FlagOf, A>(parts, &mut object)?,
                "value" => {
                    let value: Box<RawValue> = object.next_value()?;
                    read.value = Some(parts.value(&value)?);
                }
                _ => {
                    object.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(Element::Given(read))
    }
}

struct RootOf;

impl<'de> Kind<'de> for RootOf {
    type Out = Element<Root>;

    fn wrong() -> Self::Out {
        Element::Wrong
    }

    fn object<A: MapAccess<'de>>(parts: &mut Parts, mut object: A) -> Result<Self::Out, A::Error> {
        let mut read = Root::default();
        let mut skipped = Vec::new();
        while let Some(name) = object.next_key::<std::borrow::Cow<str>>()? {
            match &*name {
                "spec" => read.spec = field::<Text, A>(parts, &mut object)?,
                "encoding" => {
                    parts.encoding.set(true);
                    read.encoding = field::<Text, A>(parts, &mut object)?;
                }
                "version" => read.version = field::<Float, A>(parts, &mut object)?,
                "declarations" => {
                    read.declarations = field::<ListOf<DeclarationOf>, A>(parts, &mut object)?
                }
                "producers" => read.producers = field::<ListOf<ProducerOf>, A>(parts, &mut object)?,
                "packages" => {
                    read.packages = field::<ListOf<PackageValuesOf>, A>(parts, &mut object)?
                }
                name => unknown(parts, &mut object, name, &mut skipped)?,
            }
        }
        read.unknown = unknown_run(parts, skipped);
        Ok(Element::Given(read))
    }
}

objects! {
    ProducerOf: Producer {
        "tool" => (Text, tool),
        "source" => (Text, source),
        "run" => (Text, run),
        "workspaces" => (ListOf<WorkspaceOf>, workspaces),
    } values;
    WorkspaceOf: Workspace {
        "root" => (Text, root),
        "members" => (ListOf<MemberOf>, members),
        "dependencies" => (ListOf<DependencyOf>, dependencies),
        "unreached" => (Indices, unreached),
    } values;
    MemberOf: Member {
        "key" => (Text, key),
        "package" => (Optional<PackageOf>, package),
        "dependencyGroups" => (ListOf<GroupOf>, groups),
        "dependencies" => (ListOf<DependencyValuesOf>, dependencies),
    } values;
    PackageOf: Package {
        "id" => (Text, id),
    } values;
    GroupOf: Group {
        "name" => (Text, name),
        "unresolved" => (FlagOf, unresolved),
        "incomplete" => (FlagOf, incomplete),
        "direct" => (Indices, direct),
        "replacements" => (ListOf<ReplacementOf>, replacements),
        "uses" => (ListOf<DependencyValuesOf>, uses),
    } values;
    ReplacementOf: Replacement {
        "from" => (Number, from),
        "to" => (Number, to),
    } none;
    DependencyOf: Dependency {
        "member" => (Text, member),
        "package" => (Optional<PackageOf>, package),
        "unresolved" => (FlagOf, unresolved),
        "incomplete" => (FlagOf, incomplete),
        "dependsOn" => (Indices, depends_on),
    } none;
    DependencyValuesOf: DependencyValues {
        "dependency" => (Number, dependency),
    } values;
    PackageIdOf: PackageId {
        "id" => (Text, id),
    } none;
    PackageValuesOf: PackageValues {
        "package" => (Optional<PackageIdOf>, package),
    } values;
}

/// An object's members, each value as its text, in the order given; none for another kind.
pub fn members_of(raw: Raw<'_>) -> Option<Vec<(std::borrow::Cow<'_, str>, Raw<'_>)>> {
    struct Members;

    impl<'de> Visitor<'de> for Members {
        type Value = Option<Vec<(std::borrow::Cow<'de, str>, Raw<'de>)>>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("JSON")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut object: A) -> Result<Self::Value, A::Error> {
            let mut read = Vec::new();
            while let Some(name) = object.next_key::<std::borrow::Cow<'de, str>>()? {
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
