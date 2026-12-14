use std::fmt::{self, Write};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::rc::Rc;

use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::value::RawValue;

use crate::facts::build::Builder;
use crate::facts::codec::{declare, mark_exact_value};
use crate::facts::macrograph::{DECLARATION_KEYS, MEMBERS, Nest, WORKSPACES, keys, sort_name};
use crate::facts::model::{Document, PredicateId, Skipped, Sort, Union};
use crate::util::i_json::{Breaks, Utf8, text_break, text_refused, whole};
use crate::util::seeded::{HashMap, HashSet};
use crate::work::{Done, Fail, Work, error};

/// Reads in two passes, so `declarations` is read before the facts whatever the order.
pub fn read(bytes: &[u8], work: &mut Work) -> Done<Document> {
    let text = text_break(bytes)?;
    let head = whole(text, |json| json.deserialize_map(Head::default()))?;
    body(head, serde_json::Deserializer::from_str(text), work)
}

/// As `read`, holding a piece of the text at a time.
pub fn read_from(mut input: impl Read + Seek, work: &mut Work) -> Done<Document> {
    let start = input.stream_position().or_else(unreadable)?;
    let mut scanned = Scanned {
        input: &mut input,
        len: 0,
        checks: Some((Utf8::default(), Breaks::default())),
    };
    let head = {
        let mut json =
            serde_json::Deserializer::from_reader(BufReader::with_capacity(1 << 16, &mut scanned));
        json.deserialize_map(Head::default())
            .and_then(|head| json.end().map(|()| head))
    };
    io::copy(&mut scanned, &mut io::sink()).or_else(unreadable)?;
    let (len, Some((utf8, breaks))) = (scanned.len, scanned.checks) else {
        unreachable!("the first pass checks the text");
    };
    if !utf8.finish() {
        return Err(text_refused("is not UTF-8"));
    }
    breaks.finish().map_err(text_refused)?;
    let head = head.map_err(|problem| match problem.io_error_kind() {
        Some(_) => Fail::Error(format!("The macrograph cannot be read: {problem}")),
        None => text_refused(format!("is no JSON: {problem}")),
    })?;
    input.seek(SeekFrom::Start(start)).or_else(unreadable)?;
    let mut counted = Scanned {
        input,
        len: 0,
        checks: None,
    };
    let document = body(
        head,
        serde_json::Deserializer::from_reader(BufReader::with_capacity(1 << 16, &mut counted)),
        work,
    );
    io::copy(&mut counted, &mut io::sink()).or_else(unreadable)?;
    if counted.len != len {
        return error("The macrograph changed while it was read");
    }
    document
}

fn unreadable<T>(problem: io::Error) -> Done<T> {
    error(format!("The macrograph cannot be read: {problem}"))
}

struct Scanned<R> {
    input: R,
    len: u64,
    checks: Option<(Utf8, Breaks)>,
}

impl<R: Read> Read for Scanned<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let read = self.input.read(into)?;
        self.len += read as u64;
        if let Some((utf8, breaks)) = &mut self.checks {
            utf8.feed(&into[..read]);
            breaks.feed(&into[..read]);
        }
        Ok(read)
    }
}

fn body<'de, R: serde_json::de::Read<'de>>(
    head: Head,
    mut json: serde_json::Deserializer<R>,
    work: &mut Work,
) -> Done<Document> {
    let text = |value: &Option<serde_json::Value>| {
        value
            .as_ref()
            .and_then(|value| value.as_str().map(str::to_string))
    };
    for (name, value, expected) in [
        ("spec", text(&head.spec), "micro-sbom"),
        ("encoding", text(&head.encoding), "macrograph"),
    ] {
        if value.as_deref() != Some(expected) {
            return error(format!("The macrograph's {name} is not {expected}"));
        }
    }
    if head.version.as_ref().and_then(serde_json::Value::as_u64) != Some(1) {
        return error("The macrograph's version is not 1");
    }
    let mut skipped = head.skipped;
    let mut builder = Builder::new(work);
    let declared = declare(
        &mut builder,
        head.declarations.as_ref(),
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
        folded: Vec::new(),
        failed: None,
        at: String::new(),
    };
    let read = json
        .deserialize_map(Body {
            reader: &mut reader,
        })
        .and_then(|()| json.end());
    if let Err(problem) = read {
        return Err(match (reader.failed.take(), problem.io_error_kind()) {
            (Some(fail), _) => fail,
            (None, Some(_)) => Fail::Error(format!("The macrograph cannot be read: {problem}")),
            (None, None) => Fail::Error(format!("{}: {problem}", reader.at)),
        });
    }
    if !head.graphs {
        return error("A macrograph has graphs");
    }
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

#[derive(Default)]
struct Head {
    spec: Option<serde_json::Value>,
    encoding: Option<serde_json::Value>,
    version: Option<serde_json::Value>,
    declarations: Option<serde_json::Value>,
    graphs: bool,
    skipped: Vec<Skipped>,
}

impl<'de> Visitor<'de> for Head {
    type Value = Head;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut map: A) -> Result<Head, A::Error> {
        while let Some(key) = map.next_key_seed(Key)? {
            let slot = match &*key {
                "spec" => &mut self.spec,
                "encoding" => &mut self.encoding,
                "version" => &mut self.version,
                key if key == DECLARATION_KEYS.block => &mut self.declarations,
                key => {
                    self.graphs |= key == "graphs";
                    if !matches!(key, "dependencies" | "groups" | "graphs") {
                        self.skipped.push(Skipped { at: key.into() });
                    }
                    map.next_value::<IgnoredAny>()?;
                    continue;
                }
            };
            *slot = Some(map.next_value()?);
        }
        Ok(self)
    }
}

struct Body<'r> {
    reader: &'r mut Reader,
}

impl<'de> Visitor<'de> for Body<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let reader = self.reader;
        let mut found: [Vec<Skipped>; 3] = Default::default();
        while let Some(key) = map.next_key_seed(Key)? {
            reader.at.clear();
            reader.at.push_str(&key);
            let before = reader.skipped.len();
            let at = match &*key {
                "dependencies" | "groups" => {
                    let nest = match &*key {
                        "dependencies" => Nest::Dependency,
                        _ => Nest::Group,
                    };
                    reader.graph = None;
                    let count = map.next_value_seed(Places {
                        reader: &mut *reader,
                        nest,
                    })?;
                    match nest {
                        Nest::Dependency => reader.dependencies.count = count,
                        _ => reader.groups.count = count,
                    }
                    usize::from(nest == Nest::Group)
                }
                "graphs" => {
                    map.next_value_seed(Graphs {
                        reader: &mut *reader,
                    })?;
                    2
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                    continue;
                }
            };
            found[at] = reader.skipped.split_off(before);
        }
        reader.skipped.extend(found.into_iter().flatten());
        reader.at.clear();
        Ok(())
    }
}

fn node_number(at: u32, group: bool) -> Option<u32> {
    let own = if group {
        &Sort::Group
    } else {
        &Sort::Dependency
    };
    joined(Union::NODE, own, at)
}

fn joined(union: Union, sort: &Sort, number: u32) -> Option<u32> {
    u32::try_from(union.join(sort, u128::from(number))?).ok()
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
    /// Spans in `at` of the places and member words being read, each `*` in
    /// skipped paths, so a key costs one entry wherever it recurs.
    folded: Vec<(usize, usize)>,
    /// What refused, which serde's error cannot carry.
    failed: Option<Fail>,
    at: String,
}

impl Reader {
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
        let mut at = String::with_capacity(self.at.len());
        let mut copied = 0;
        for &(start, end) in &self.folded {
            at.push_str(&self.at[copied..start]);
            at.push_str(".*");
            copied = end;
        }
        at.push_str(&self.at[copied..]);
        let at: Box<str> = at.into();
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
            let mut named = |at: u32| {
                let next = self.named.len() as u32;
                *self.named.entry(at).or_insert(next)
            };
            let number = match &self.sorts[predicate as usize][column] {
                Sort::Workspace => named(number),
                Sort::Union(union) => match union.split(u128::from(number)) {
                    (Sort::Workspace, at) => joined(*union, &Sort::Workspace, named(at as u32))
                        .map_or_else(|| error("A term names a workspace past 2^32"), Ok)?,
                    _ => number,
                },
                _ => number,
            };
            self.numbered.push(number);
        }
        self.builder.raw(self.graph, predicate, &self.numbered)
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
            self.reader.folded.push((len, self.reader.at.len()));
            let facts = Facts {
                reader: self.reader,
                nest: self.nest,
                prefix: [at, 0],
            };
            let read = seq.next_element_seed(facts)?;
            self.reader.folded.pop();
            self.reader.at.truncate(len);
            if read.is_none() {
                break;
            }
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

impl<'de> DeserializeSeed<'de> for Graphs<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<(), D::Error> {
        json.deserialize_seq(self)
    }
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
                        if let (Some(Sort::Union(union)), Some(first)) =
                            (sorts.first(), reader.row.first_mut())
                        {
                            let own = match self.nest {
                                Nest::Group => &Sort::Group,
                                _ => &Sort::Dependency,
                            };
                            match joined(*union, own, *first) {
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
            reader.folded.push((len, reader.at.len()));
            map.next_value_seed(Facts {
                reader: &mut *reader,
                nest: Nest::Member,
                prefix: [self.workspace, word],
            })?;
            reader.folded.pop();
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
                .map(|number| self.reader.row.push(number))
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
            let Some(number) = seq.next_element_seed(term)? else {
                return Err(self.reader.shape("has a fact short of terms"));
            };
            self.reader.row.push(number);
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
    type Value = u32;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<u32, D::Error> {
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
            Sort::Union(union) => json.deserialize_map(Tagged {
                reader: &mut *reader,
                union: *union,
            })?,
            Sort::Value(_) => {
                let raw: Box<RawValue> = serde::Deserialize::deserialize(json)?;
                let value: serde_json::Value =
                    serde_json::from_str(&mark_exact_value(raw.get()))
                        .map_err(|problem| reader.shape(&problem.to_string()))?;
                reader.builder.values_mut().read_json(&value)
            }
        };
        Ok(number)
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
    union: Union,
}

impl<'de> Visitor<'de> for Tagged<'_> {
    type Value = u32;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a term tagged with its sort")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<u32, A::Error> {
        let reader = self.reader;
        let Some(tag) = map.next_key_seed(Key)? else {
            return Err(reader.shape("names no term"));
        };
        let Some(sort) = self.union.sorts().find(|sort| sort_name(sort) == &*tag) else {
            return Err(reader.shape(&format!("names a term of sort {tag}")));
        };
        let number = map.next_value_seed(Term {
            reader: &mut *reader,
            sort,
        })?;
        if map.next_key::<IgnoredAny>()?.is_some() {
            return Err(reader.shape("names two terms in one"));
        }
        joined(self.union, sort, number).ok_or_else(|| reader.shape("names a term past 2^32"))
    }
}
