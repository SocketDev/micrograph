use std::fmt::{self, Write};
use std::rc::Rc;

use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::value::RawValue;

use crate::facts::build::Builder;
use crate::facts::codec::declare;
use crate::facts::macrograph::{DECLARATION_KEYS, MEMBERS, Nest, WORKSPACES, keys};
use crate::facts::model::{Document, PredicateId, Skipped, Sort};
use crate::util::i_json::{text_break, whole};
use crate::util::seeded::{HashMap, HashSet};
use crate::work::{Done, Fail, Work, error};

const ROOT: [&str; 7] = [
    "spec",
    "encoding",
    "version",
    DECLARATION_KEYS.block,
    "dependencies",
    "groups",
    "graphs",
];

pub fn read(bytes: &[u8], work: &mut Work) -> Done<Document> {
    let text = text_break(bytes)?;
    let members = whole(text, |json| json.deserialize_map(Members))?;
    let member = |name: &str| {
        members
            .iter()
            .find(|(key, _)| key == name)
            .map(|&(_, raw)| raw)
    };
    let value = |name: &str| -> Done<serde_json::Value> {
        member(name).map_or(Ok(serde_json::Value::Null), |raw| {
            shaped(raw, |json| serde::Deserialize::deserialize(json))
        })
    };
    for (name, expected) in [("spec", "micro-sbom"), ("encoding", "macrograph")] {
        if value(name)?.as_str() != Some(expected) {
            return error(format!("The macrograph's {name} is not {expected}"));
        }
    }
    if value("version")?.as_u64() != Some(1) {
        return error("The macrograph's version is not 1");
    }
    let mut skipped: Vec<Skipped> = members
        .iter()
        .filter(|(key, _)| !ROOT.contains(&key.as_str()))
        .map(|(key, _)| Skipped {
            at: key.as_str().into(),
        })
        .collect();
    let mut builder = Builder::new(work);
    let declarations = member(DECLARATION_KEYS.block)
        .map(|_| value(DECLARATION_KEYS.block))
        .transpose()?;
    let declared = declare(
        &mut builder,
        declarations.as_ref(),
        &DECLARATION_KEYS,
        &mut skipped,
    )?;
    let names: Vec<_> = declared
        .predicates
        .iter()
        .map(|(name, predicate)| (name.as_str(), *predicate))
        .collect();
    let keys = keys(builder.predicates(), &names)
        .into_iter()
        .filter_map(|(key, predicate)| Some((key, predicate?)))
        .collect();
    let mut reader = Reader {
        nests: builder.predicates().iter().map(Nest::of).collect(),
        sorts: builder
            .predicates()
            .iter()
            .map(|predicate| Rc::from(&*predicate.columns))
            .collect(),
        builder,
        keys,
        dependencies: Named::default(),
        groups: Named::default(),
        workspaces: Named::default(),
        graph: None,
        named: HashMap::default(),
        row: Vec::new(),
        numbered: Vec::new(),
        seen: skipped.iter().map(|skipped| skipped.at.clone()).collect(),
        skipped,
        member: None,
        failed: None,
        at: String::new(),
    };
    for (name, nest) in [("dependencies", Nest::Dependency), ("groups", Nest::Group)] {
        if let Some(raw) = member(name) {
            reader.at.push_str(name);
            let count = reader.parse(raw, |reader, json| {
                json.deserialize_seq(Places { reader, nest })
            })?;
            reader.at.clear();
            match nest {
                Nest::Dependency => reader.dependencies.count = count,
                _ => reader.groups.count = count,
            }
        }
    }
    let Some(graphs) = member("graphs") else {
        return error("A macrograph has graphs");
    };
    reader.at.push_str("graphs");
    reader.parse(graphs, |reader, json| {
        json.deserialize_seq(Graphs { reader })
    })?;
    for (named, sort) in [
        (&reader.dependencies, "dependency"),
        (&reader.groups, "group"),
    ] {
        named
            .within(sort)
            .or_else(|problem| error(format!("The macrograph: {problem}")))?;
    }
    let Reader {
        builder, skipped, ..
    } = reader;
    let mut document = builder.finish(work)?;
    document.skipped = skipped;
    Ok(document)
}

fn shaped<'t, T>(
    raw: &'t RawValue,
    read: impl FnOnce(
        &mut serde_json::Deserializer<serde_json::de::StrRead<'t>>,
    ) -> serde_json::Result<T>,
) -> Done<T> {
    let mut json = serde_json::Deserializer::from_str(raw.get());
    read(&mut json).or_else(|problem| error(problem.to_string()))
}

fn node_number(at: u32, group: bool) -> Option<u32> {
    at.checked_mul(2)?.checked_add(u32::from(group))
}

#[derive(Default)]
struct Named {
    count: u32,
    most: Option<u64>,
}

impl Named {
    fn name(&mut self, at: u64) {
        self.most = self.most.max(Some(at));
    }

    fn within(&self, sort: &str) -> Result<(), String> {
        match self.most {
            Some(most) if most >= u64::from(self.count) => {
                Err(format!("a term names {sort} {most} of {}", self.count))
            }
            _ => Ok(()),
        }
    }
}

struct Reader {
    builder: Builder,
    nests: Vec<Nest>,
    sorts: Vec<Rc<[Sort]>>,
    keys: HashMap<String, PredicateId>,
    dependencies: Named,
    groups: Named,
    workspaces: Named,
    graph: Option<u32>,
    /// By position, a workspace's number once a fact names it, so one no fact names is none.
    named: HashMap<u32, u32>,
    row: Vec<u32>,
    numbered: Vec<u32>,
    skipped: Vec<Skipped>,
    seen: HashSet<Box<str>>,
    /// The member word's span in `at`, left out of skipped paths so each costs only its keys.
    member: Option<(usize, usize)>,
    /// What refused, which serde's error cannot carry.
    failed: Option<Fail>,
    at: String,
}

impl Reader {
    fn parse<'t, T>(
        &mut self,
        raw: &'t RawValue,
        read: impl FnOnce(
            &mut Reader,
            &mut serde_json::Deserializer<serde_json::de::StrRead<'t>>,
        ) -> serde_json::Result<T>,
    ) -> Done<T> {
        let mut json = serde_json::Deserializer::from_str(raw.get());
        read(self, &mut json).map_err(|problem| {
            self.failed
                .take()
                .unwrap_or_else(|| Fail::Error(format!("{}: {problem}", self.at)))
        })
    }

    fn refuse<E: de::Error>(&mut self, fail: Fail) -> E {
        self.failed = Some(match fail {
            Fail::Error(detail) => Fail::Error(format!("{}: {detail}", self.at)),
            fail => fail,
        });
        E::custom("refused")
    }

    fn shape<E: de::Error>(&mut self, detail: &str) -> E {
        self.refuse(Fail::Error(detail.to_string()))
    }

    fn skip(&mut self) {
        let at: Box<str> = match self.member {
            Some((start, end)) => format!("{}.*{}", &self.at[..start], &self.at[end..]).into(),
            None => self.at.as_str().into(),
        };
        if self.seen.insert(at.clone()) {
            self.skipped.push(Skipped { at });
        }
    }

    fn step(&mut self, step: impl fmt::Display) -> usize {
        let len = self.at.len();
        let _ = write!(self.at, ".{step}");
        len
    }

    fn state(&mut self, predicate: PredicateId) -> Done<()> {
        self.numbered.clear();
        for (column, &number) in self.row.iter().enumerate() {
            let number = match self.sorts[predicate as usize][column] {
                Sort::Workspace => {
                    let next = self.named.len() as u32;
                    *self.named.entry(number).or_insert(next)
                }
                _ => number,
            };
            self.numbered.push(number);
        }
        self.builder.raw(self.graph, predicate, &self.numbered)
    }
}

/// Members kept as text, so `declarations` is read before the facts whatever the order.
struct Members;

impl<'de> Visitor<'de> for Members {
    type Value = Vec<(String, &'de RawValue)>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut members = Vec::new();
        while let Some(member) = map.next_entry::<String, &'de RawValue>()? {
            members.push(member);
        }
        Ok(members)
    }
}

struct Places<'r> {
    reader: &'r mut Reader,
    nest: Nest,
}

impl<'de> DeserializeSeed<'de> for Places<'_> {
    type Value = u32;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<u32, D::Error> {
        json.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Places<'_> {
    type Value = u32;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("an array of objects of facts")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<u32, A::Error> {
        let mut at: u32 = 0;
        loop {
            let len = self.reader.step(at);
            let facts = Facts {
                reader: self.reader,
                nest: self.nest,
                prefix: [at, 0],
            };
            if seq.next_element_seed(facts)?.is_none() {
                break;
            }
            self.reader.at.truncate(len);
            at += 1;
            let past = match self.nest {
                Nest::Workspace => at == u32::MAX,
                _ => node_number(at, true).is_none(),
            };
            if past {
                return Err(self.reader.shape("lists more places than numbers name"));
            }
        }
        Ok(at)
    }
}

struct Graphs<'r> {
    reader: &'r mut Reader,
}

impl<'de> Visitor<'de> for Graphs<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("an array")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let mut at: u32 = 0;
        loop {
            let len = self.reader.step(at);
            let graph = Graph {
                reader: &mut *self.reader,
            };
            if seq.next_element_seed(graph)?.is_none() {
                break;
            }
            self.reader.at.truncate(len);
            at = at
                .checked_add(1)
                .ok_or_else(|| self.reader.shape("lists past 2^32 graphs"))?;
        }
        Ok(())
    }
}

struct Graph<'r> {
    reader: &'r mut Reader,
}

impl<'de> DeserializeSeed<'de> for Graph<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<(), D::Error> {
        let reader = self.reader;
        reader.graph = Some(reader.builder.graph().at());
        reader.workspaces = Named::default();
        reader.named.clear();
        json.deserialize_map(Facts {
            reader: &mut *reader,
            nest: Nest::Graph,
            prefix: [0, 0],
        })?;
        reader
            .workspaces
            .within("workspace")
            .map_err(|problem| reader.shape(&problem))
    }
}

struct Facts<'r> {
    reader: &'r mut Reader,
    nest: Nest,
    prefix: [u32; 2],
}

impl<'de> DeserializeSeed<'de> for Facts<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<(), D::Error> {
        json.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Facts<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("an object of facts")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let reader = self.reader;
        while let Some(key) = map.next_key_seed(Key)? {
            let len = reader.step(&key);
            match (self.nest, &*key) {
                (Nest::Graph, WORKSPACES) => {
                    reader.workspaces.count = map.next_value_seed(Places {
                        reader: &mut *reader,
                        nest: Nest::Workspace,
                    })?;
                }
                (Nest::Workspace, MEMBERS) => map.next_value_seed(MembersOf {
                    reader: &mut *reader,
                    workspace: self.prefix[0],
                })?,
                _ => match reader.keys.get(&*key).copied() {
                    None => {
                        reader.skip();
                        map.next_value::<IgnoredAny>()?;
                    }
                    Some(predicate) if !self.nest.holds(reader.nests[predicate as usize]) => {
                        return Err(reader.shape("is not stated here"));
                    }
                    Some(predicate) => {
                        let place = match self.nest {
                            Nest::Graph => 0,
                            Nest::Member => 2,
                            _ => 1,
                        };
                        let sorts = reader.sorts[predicate as usize].clone();
                        reader.row.clear();
                        reader.row.extend_from_slice(&self.prefix[..place]);
                        if let (Some(Sort::Node), Some(first)) =
                            (sorts.first(), reader.row.first_mut())
                        {
                            match node_number(*first, self.nest == Nest::Group) {
                                Some(number) => *first = number,
                                None => return Err(reader.shape("names a node past 2^31")),
                            }
                        }
                        map.next_value_seed(Entries {
                            reader: &mut *reader,
                            predicate,
                            sorts: &sorts,
                        })?;
                    }
                },
            }
            reader.at.truncate(len);
        }
        Ok(())
    }
}

struct Key;

impl<'de> DeserializeSeed<'de> for Key {
    type Value = std::borrow::Cow<'de, str>;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<Self::Value, D::Error> {
        json.deserialize_str(self)
    }
}

impl<'de> Visitor<'de> for Key {
    type Value = std::borrow::Cow<'de, str>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a string")
    }

    fn visit_borrowed_str<E: de::Error>(self, text: &'de str) -> Result<Self::Value, E> {
        Ok(text.into())
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Self::Value, E> {
        Ok(text.to_string().into())
    }
}

struct MembersOf<'r> {
    reader: &'r mut Reader,
    workspace: u32,
}

impl<'de> DeserializeSeed<'de> for MembersOf<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<(), D::Error> {
        json.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for MembersOf<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("an object of members")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let reader = self.reader;
        while let Some(key) = map.next_key_seed(Key)? {
            let len = reader.step(&key);
            let word = match reader.builder.word(&key) {
                Ok(word) => word.id(),
                Err(fail) => return Err(reader.refuse(fail)),
            };
            reader.member = Some((len, reader.at.len()));
            map.next_value_seed(Facts {
                reader: &mut *reader,
                nest: Nest::Member,
                prefix: [self.workspace, word],
            })?;
            reader.member = None;
            reader.at.truncate(len);
        }
        Ok(())
    }
}

struct Entries<'a> {
    reader: &'a mut Reader,
    predicate: PredicateId,
    sorts: &'a [Sort],
}

impl<'de> DeserializeSeed<'de> for Entries<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<(), D::Error> {
        json.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Entries<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("true or an array of facts")
    }

    fn visit_bool<E: de::Error>(self, flag: bool) -> Result<(), E> {
        if self.reader.row.len() != self.sorts.len() {
            return Err(self.reader.shape("takes an array of facts"));
        }
        if !flag {
            return Err(self.reader.shape("takes true"));
        }
        self.reader
            .state(self.predicate)
            .map_err(|fail| self.reader.refuse(fail))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let place = self.reader.row.len();
        let rest = &self.sorts[place..];
        if rest.is_empty() {
            return Err(self.reader.shape("takes true"));
        }
        let mut any = false;
        loop {
            self.reader.row.truncate(place);
            let read = if let [sort] = rest {
                seq.next_element_seed(Term {
                    reader: self.reader,
                    sort,
                })?
            } else {
                seq.next_element_seed(Row {
                    reader: self.reader,
                    sorts: rest,
                })?
            };
            if read.is_none() {
                break;
            }
            any = true;
            if let Err(fail) = self.reader.state(self.predicate) {
                return Err(self.reader.refuse(fail));
            }
        }
        if !any {
            return Err(self.reader.shape("lists no fact"));
        }
        Ok(())
    }
}

struct Row<'a> {
    reader: &'a mut Reader,
    sorts: &'a [Sort],
}

impl<'de> DeserializeSeed<'de> for Row<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<(), D::Error> {
        json.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Row<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(formatter, "an array of {} terms", self.sorts.len())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        for sort in self.sorts {
            let term = Term {
                reader: self.reader,
                sort,
            };
            if seq.next_element_seed(term)?.is_none() {
                return Err(self.reader.shape("has a fact short of terms"));
            }
        }
        if seq.next_element::<IgnoredAny>()?.is_some() {
            return Err(self.reader.shape("has a fact of too many terms"));
        }
        Ok(())
    }
}

struct Term<'a> {
    reader: &'a mut Reader,
    sort: &'a Sort,
}

impl<'de> DeserializeSeed<'de> for Term<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<(), D::Error> {
        let reader = self.reader;
        let number = match self.sort {
            Sort::Word => json.deserialize_str(Word {
                reader: &mut *reader,
            })?,
            Sort::Dependency | Sort::Group | Sort::Workspace => {
                let at: u64 = serde::Deserialize::deserialize(json)?;
                let (named, node) = match self.sort {
                    Sort::Dependency => (&mut reader.dependencies, Some(false)),
                    Sort::Group => (&mut reader.groups, Some(true)),
                    _ => (&mut reader.workspaces, None),
                };
                named.name(at);
                match (u32::try_from(at), node) {
                    (Ok(at), Some(group)) if node_number(at, group).is_some() => at,
                    (Ok(at), None) => at,
                    (_, Some(_)) => return Err(reader.shape("names a node past 2^31")),
                    (_, None) => return Err(reader.shape("names a workspace past 2^32")),
                }
            }
            Sort::Node => json.deserialize_map(Tagged {
                reader: &mut *reader,
            })?,
            Sort::Value(_) => {
                let value: serde_json::Value = serde::Deserialize::deserialize(json)?;
                reader.builder.values_mut().json(&value)
            }
        };
        reader.row.push(number);
        Ok(())
    }
}

struct Word<'a> {
    reader: &'a mut Reader,
}

impl<'de> Visitor<'de> for Word<'_> {
    type Value = u32;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a word")
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<u32, E> {
        match self.reader.builder.word(text) {
            Ok(word) => Ok(word.id()),
            Err(fail) => Err(self.reader.refuse(fail)),
        }
    }
}

struct Tagged<'a> {
    reader: &'a mut Reader,
}

impl<'de> Visitor<'de> for Tagged<'_> {
    type Value = u32;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a dependency or a group")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<u32, A::Error> {
        let Some(sort) = map.next_key_seed(Key)? else {
            return Err(self.reader.shape("names no node"));
        };
        let at: u64 = map.next_value()?;
        let (named, group) = match &*sort {
            "dependency" => (&mut self.reader.dependencies, false),
            "group" => (&mut self.reader.groups, true),
            _ => return Err(self.reader.shape(&format!("names a node of sort {sort}"))),
        };
        named.name(at);
        if map.next_key::<IgnoredAny>()?.is_some() {
            return Err(self.reader.shape("names two nodes in one term"));
        }
        u32::try_from(at)
            .ok()
            .and_then(|at| node_number(at, group))
            .ok_or_else(|| self.reader.shape("names a node past 2^31"))
    }
}
