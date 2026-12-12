use std::fmt;
use std::sync::Arc;

use crate::util::seeded::{HashMap, HashSet};
use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use crate::graph::records::Records;
use crate::overlay::chunks::{BEFORE_ALL, ITEM_FLOOR, ITEMS_PER_VALUE, RecordReader, chunk_spot};
use crate::overlay::error::{OverlayError, Read, Refusal, refused};
use crate::overlay::forms::{
    Column, FormRecord, Member, Reading, column_width, is_position, read_form,
};
use crate::overlay::items::{
    ItemReader, ItemSpot, SpaceRecord, item_spot, written_apart, written_type,
};
use crate::overlay::json::{Ascending, Id, Pool};
use crate::overlay::owners::Owners;
use crate::overlay::records::{Kept, OverlayRecords, member, overlay_records, read_written};
use crate::overlay::registry::{Declaration, Registry};
use crate::overlay::subject_graph::Graph;
use crate::overlay::trees::{TreeMeter, Trees};
use crate::overlay::types::{Type, ValueType};
use crate::spec::Spec;
use crate::util::bytes::HeapBytes;
use crate::util::js::number;
use crate::work::{Done, error};

pub use crate::overlay::records::Members;

/// The JSON values a document's text holds, each array and object one.
pub fn json_values(text: &str) -> Done<f64> {
    struct Count<'a>(&'a mut f64);

    impl<'de> serde::de::DeserializeSeed<'de> for Count<'_> {
        type Value = ();

        fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
            deserializer.deserialize_any(self)
        }
    }

    impl<'de> Visitor<'de> for Count<'_> {
        type Value = ();

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("JSON")
        }

        fn visit_bool<E>(self, _: bool) -> Result<(), E> {
            *self.0 += 1.0;
            Ok(())
        }

        fn visit_i64<E>(self, _: i64) -> Result<(), E> {
            *self.0 += 1.0;
            Ok(())
        }

        fn visit_u64<E>(self, _: u64) -> Result<(), E> {
            *self.0 += 1.0;
            Ok(())
        }

        fn visit_f64<E>(self, _: f64) -> Result<(), E> {
            *self.0 += 1.0;
            Ok(())
        }

        fn visit_str<E>(self, _: &str) -> Result<(), E> {
            *self.0 += 1.0;
            Ok(())
        }

        fn visit_unit<E>(self) -> Result<(), E> {
            *self.0 += 1.0;
            Ok(())
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
            *self.0 += 1.0;
            while seq.next_element_seed(Count(self.0))?.is_some() {}
            Ok(())
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
            *self.0 += 1.0;
            while map.next_key::<IgnoredAny>()?.is_some() {
                map.next_value_seed(Count(self.0))?;
            }
            Ok(())
        }
    }

    let mut count = 0.0;
    let mut deserializer = serde_json::Deserializer::from_str(text);
    serde::de::DeserializeSeed::deserialize(Count(&mut count), &mut deserializer)
        .or_else(|problem| error(format!("The document is no JSON: {problem}")))?;
    Ok(count)
}

/// `graphItemBudget`: the items a document's values as read may hold by default (§8).
pub fn item_budget(text: &str) -> Done<f64> {
    Ok(ITEM_FLOOR.max(ITEMS_PER_VALUE * json_values(text)?))
}

/// A record with its lists out of their chunks, its values as written, each of `type_`.
pub fn read_members(
    reader: &mut RecordReader<'_>,
    name: &str,
    type_: &Type,
    record: &[(String, Id)],
) -> Read<FormRecord> {
    let read = |reader: &mut RecordReader<'_>, of: &str| -> Read<Member> {
        let Some(written) = member(record, of) else {
            return Ok(Member::Absent);
        };
        let pool = reader.pool_ref();
        let listed =
            pool.as_array(written).is_some() || pool.as_number(written).is_some_and(is_position);
        if !listed {
            return Ok(Member::Other);
        }
        let spot = chunk_spot(name, of);
        Ok(Member::List(if of == "values" || of == "entries" {
            reader.values(&spot, written, BEFORE_ALL, name, type_)?
        } else {
            reader.list(&spot, written, BEFORE_ALL)?
        }))
    };
    let at = read(reader, "at")?;
    let lengths = read(reader, "lengths")?;
    let values = read(reader, "values")?;
    let entries = read(reader, "entries")?;
    let column = match member(record, "column") {
        None => Column::Absent,
        Some(written) => {
            let pool = reader.pool_ref();
            let text = pool.as_text(written).map(str::to_string);
            let rooted = pool.as_number(written).is_some_and(is_position);
            match &values {
                Member::List(listed) if text.is_some() || rooted => Column::Text(reader.column(
                    &chunk_spot(name, "column"),
                    written,
                    BEFORE_ALL,
                    column_width(listed.len(), member(record, "at").is_some()),
                )?),
                _ => text.map_or(Column::Other, Column::Text),
            }
        }
    };
    Ok(FormRecord {
        at,
        lengths,
        values,
        entries,
        column,
    })
}

/// A scoped record as read: its lists out of their chunks, its values as read.
pub fn read_record(
    reader: &mut RecordReader<'_>,
    items: &mut ItemReader,
    name: &str,
    type_: &Type,
    record: &[(String, Id)],
) -> Read<FormRecord> {
    let mut read = read_members(reader, name, &written_type(type_), record)?;
    if !written_apart(type_) {
        return Ok(read);
    }
    for listed in [&mut read.values, &mut read.entries] {
        if let Member::List(values) = listed {
            for value in values.iter_mut() {
                let each = items.read(reader, name, type_, *value)?;
                reader.charge_items(name, each.counted)?;
                *value = each.value;
            }
        }
    }
    Ok(read)
}

/// The item spot a scoped record names, refused where its owner has no such
/// spot (O1); none for an overlay's own records and an unknown owner's.
pub fn space_spot(owners: &Owners, spot: &str) -> Read<Option<ItemSpot>> {
    let owner = spot.split('/').next().unwrap_or(spot);
    let Some(spec) = owners.spec(owner) else {
        return Ok(None);
    };
    if matches!(owners.spec(spot), Some(Declaration::Overlay { .. })) {
        return Ok(None);
    }
    match item_spot(owner, spec, spot) {
        Some(known) => Ok(Some(known)),
        None => refused("O1", spot, format!("names no spot of {owner}")),
    }
}

/// Reads the records of a document's item spaces in their forms (§8 Items).
pub fn prepare_items(
    owners: &Owners,
    scoped: &[(String, Vec<Members>)],
    reader: &mut RecordReader<'_>,
    items: &mut ItemReader,
) -> Read<()> {
    for (spot, records) in scoped {
        let Some(known) = space_spot(owners, spot)? else {
            continue;
        };
        let first = records.first();
        let record = SpaceRecord {
            spot,
            records: records.len(),
            scope: first.and_then(|first| member(first, "scope")),
            subjects: first.and_then(|first| member(first, "subjects")),
            has_values: first.is_some_and(|first| member(first, "values").is_some()),
        };
        items.prepare(reader, record, known, |reader, type_| {
            read_members(reader, spot, type_, first.map_or(&[], Vec::as_slice))
        })?;
    }
    Ok(())
}

/// The registry's overlays among a document's records, and every other it declares or builds in.
pub fn registered<'a>(
    owners: &Owners,
    scoped: &'a [(String, Vec<Members>)],
) -> Vec<Registered<'a>> {
    scoped
        .iter()
        .filter_map(|(name, records)| match owners.spec(name) {
            Some(Declaration::Overlay {
                subject,
                repeatable,
                value,
                ..
            }) => Some(Registered {
                name,
                subject: subject.clone(),
                repeatable: *repeatable,
                value: value.clone(),
                records,
            }),
            _ => None,
        })
        .collect()
}

/// An overlay among a document's records, as its owner declares it.
pub struct Registered<'a> {
    pub name: &'a str,
    pub subject: String,
    pub repeatable: bool,
    pub value: Type,
    pub records: &'a [Members],
}

impl Registered<'_> {
    /// A subject's value: a repeatable overlay's is the list of its values.
    pub fn subject_type(&self) -> Type {
        match self.repeatable {
            true => Arc::new(ValueType::List(self.value.clone())),
            false => self.value.clone(),
        }
    }
}

/// A record's scope, by positions and as written, over `subjects` subjects in its form.
pub struct ReadScope {
    pub scope: Vec<i32>,
    pub written: String,
    pub subjects: f64,
    pub reading: Reading,
}

/// `graphScopePositions`: each step an index in the block of its level's
/// kind (§8), none where a step is past its block.
pub fn scope_positions(
    spec: &Spec,
    graph: &Graph,
    subject: &str,
    scope: &[f64],
) -> Option<Vec<i32>> {
    let levels = &spec.subject(subject)?.levels;
    scope
        .iter()
        .enumerate()
        .map(|(depth, &index)| {
            let level = levels.get(depth)?;
            graph.block(level.kind()).get(index as usize).copied()
        })
        .collect()
}

fn joined(scope: &[f64]) -> String {
    scope
        .iter()
        .map(|&at| number(at))
        .collect::<Vec<_>>()
        .join(",")
}

/// Each record's scope and form; an overlay error where the records break O1 or O2.
pub fn scopes_of(
    name: &str,
    depth: usize,
    records: &[Members],
    reader: &mut RecordReader<'_>,
    read: &mut dyn FnMut(&mut RecordReader<'_>, &Members) -> Read<FormRecord>,
    positions_of: &dyn Fn(&[f64]) -> Option<Vec<i32>>,
) -> Read<Vec<ReadScope>> {
    let refused =
        |rule, detail: String| Err(Refusal::Overlay(OverlayError::new(rule, name, detail)));
    let mut scopes: Vec<ReadScope> = Vec::new();
    let mut by_positions: HashMap<Vec<i32>, usize> = HashMap::default();
    let mut written_keys: HashSet<String> = HashSet::default();
    for record in records {
        let pool = reader.pool_ref();
        let scope: Option<Vec<f64>> = member(record, "scope")
            .and_then(|scope| pool.as_array(scope))
            .filter(|scope| scope.len() <= depth)
            .and_then(|scope| {
                scope
                    .iter()
                    .map(|&step| pool.as_number(step).filter(|&step| is_position(step)))
                    .collect()
            });
        let Some(indices) = scope else {
            return refused("O1", "has no scope".into());
        };
        let written = joined(&indices);
        if !written_keys.insert(written.clone()) {
            return refused("O1", format!("has two records of scope [{written}]"));
        }
        let Some(positions) = positions_of(&indices) else {
            return refused(
                "O1",
                format!("has scope [{written}], over no subject of its kind"),
            );
        };
        let Some(subjects) = member(record, "subjects")
            .and_then(|subjects| pool.as_number(subjects))
            .filter(|&subjects| is_position(subjects))
        else {
            return refused("O2", "has no subject count".into());
        };
        let form = read(reader, record)?;
        let reading = read_form(name, reader.pool_ref(), &form, subjects, true)?;
        by_positions.insert(positions.clone(), scopes.len());
        scopes.push(ReadScope {
            scope: positions,
            written,
            subjects,
            reading,
        });
    }
    for ReadScope { scope, written, .. } in &scopes {
        if (0..scope.len()).any(|length| by_positions.contains_key(&scope[..length])) {
            return refused(
                "O1",
                format!("has records of scope [{written}] and of a scope over it"),
            );
        }
    }
    Ok(scopes)
}

pub fn scope_count_error(
    name: &str,
    key: &str,
    count: Option<f64>,
    subjects: f64,
) -> Option<OverlayError> {
    match count {
        None | Some(0.0) => Some(OverlayError::new(
            "O1",
            name,
            format!("has scope [{key}], over no subject of its kind"),
        )),
        Some(count) if count != subjects => Some(OverlayError::new(
            "O2",
            name,
            format!(
                "has {} subjects where scope [{key}] has {}",
                number(subjects),
                number(count)
            ),
        )),
        Some(_) => None,
    }
}

/// `graphOverlayValueCheck`: a subject's value as read, each of its values one its spec accepts (O3).
pub struct ValueCheck<'a> {
    name: &'a str,
    repeatable: bool,
    value: &'a Type,
    checked: HashMap<Id, Result<(), OverlayError>>,
}

impl<'a> ValueCheck<'a> {
    pub fn new(overlay: &'a Registered<'a>) -> ValueCheck<'a> {
        ValueCheck {
            name: overlay.name,
            repeatable: overlay.repeatable,
            value: &overlay.value,
            checked: HashMap::default(),
        }
    }

    pub fn check(&mut self, pool: &Pool, raw: Id) -> Result<(), OverlayError> {
        if let Some(known) = self.checked.get(&raw) {
            return known.clone();
        }
        let found = self.checked_now(pool, raw);
        self.checked.insert(raw, found.clone());
        found
    }

    fn checked_now(&self, pool: &Pool, raw: Id) -> Result<(), OverlayError> {
        let refused = |detail: &str| Err(OverlayError::new("O3", self.name, detail));
        let one = [raw];
        let elements: &[Id] = if self.repeatable {
            match pool.as_array(raw) {
                Some(listed) if !listed.is_empty() => listed,
                _ => return refused("holds no list of values"),
            }
        } else {
            &one
        };
        if !elements
            .iter()
            .all(|&element| self.value.accepts(pool, element))
        {
            return refused("holds a value its spec refuses");
        }
        if self.repeatable {
            let mut ascending = Ascending::default();
            if !elements
                .iter()
                .all(|&element| ascending.next(pool, element))
            {
                return refused("holds values out of order or repeated");
            }
        }
        Ok(())
    }
}

/// A document's overlay records as read, before any value is read.
pub struct Document {
    pub owners: Owners,
    pub pool: Pool,
    pub records: OverlayRecords,
}

/// Reads the declaration, chunk and overlay blocks of a document's text.
pub fn read_document(
    spec: &Spec,
    text: &str,
    registry: &Registry,
    built_ins: impl Into<Arc<Registry>>,
    kept: Kept,
) -> Read<Result<Document, OverlayError>> {
    let mut owners = match Owners::of(registry, built_ins) {
        Ok(owners) => owners,
        Err(problem) => return Err(Refusal::Fail(crate::work::Fail::Error(problem))),
    };
    let mut pool = Pool::default();
    let written = read_written(spec, text, &mut pool, kept)?;
    Ok(
        overlay_records(spec, &written, &pool, &mut owners).map(|records| Document {
            owners,
            pool,
            records,
        }),
    )
}

/// The host's limits on loading, as `GraphOverlayLoadOptions` gives them.
#[derive(Clone, Copy, Debug)]
pub struct LoadOptions {
    pub item_budget: Option<f64>,
    pub tree_budget: f64,
}

impl Default for LoadOptions {
    fn default() -> Self {
        LoadOptions {
            item_budget: None,
            tree_budget: f64::INFINITY,
        }
    }
}

/// One overlay's records as loaded: each in its form, by the rank of its scope.
pub struct LoadedRecord {
    pub scope: Vec<i32>,
    pub reading: Reading,
}

pub struct LoadedOverlay {
    pub key: String,
    pub kind: String,
    pub repeatable: bool,
    pub records: Vec<LoadedRecord>,
    pub valued: usize,
}

/// A document's overlays as read: each record in its form over the values
/// its subjects use, each distinct value held once.
pub struct Loaded {
    pub owners: Owners,
    pub values: Pool,
    pub overlays: Vec<LoadedOverlay>,
    pub trees: Trees,
}

/// `GraphOverlays.read`: the registry's overlays by their names, every other
/// declared or built-in one by its key; refuses the first record the overlay
/// checks refuse.
pub fn load(
    spec: Arc<Spec>,
    text: &str,
    records: Arc<Records>,
    registry: &Registry,
    built_ins: impl Into<Arc<Registry>>,
    options: LoadOptions,
) -> Read<Loaded> {
    let Document {
        owners,
        mut pool,
        records: overlay,
    } = read_document(&spec, text, registry, built_ins, Kept::Whole)?.map_err(Refusal::Overlay)?;
    let budget = match options.item_budget {
        Some(budget) => budget,
        None => item_budget(text)?,
    };
    let graph = Graph::new(&spec, records);
    let mut trees = Trees::new(spec.clone(), graph, TreeMeter::new(options.tree_budget));
    let read = read_overlays(&spec, &owners, &overlay, &mut pool, &mut trees, budget);
    let read = read.map_err(|refusal| match refusal {
        Refusal::Overlay(error) => Refusal::Overlay(owners.written_error(&error)),
        other => other,
    })?;
    let mut values = Pool::default();
    let mut copied: HashMap<Id, Id> = HashMap::default();
    let placeholder = values.null()?;
    let mut overlays = Vec::with_capacity(read.len());
    for (key, kind, repeatable, mut loaded) in read {
        let mut valued = 0;
        for LoadedRecord { reading, .. } in &mut loaded {
            let mut used = vec![false; reading.listed.len()];
            for &k in &reading.used {
                used[k] = true;
            }
            for (k, value) in reading.listed.iter_mut().enumerate() {
                *value = if used[k] {
                    match copied.get(value) {
                        Some(&known) => known,
                        None => {
                            let into = values.copy(&pool, *value)?;
                            copied.insert(*value, into);
                            into
                        }
                    }
                } else {
                    placeholder
                };
            }
            reading.shrink_to_fit();
            valued += reading.valued;
        }
        overlays.push(LoadedOverlay {
            key,
            kind,
            repeatable,
            records: loaded,
            valued,
        });
    }
    drop(pool);
    values.shrink_to_fit();
    Ok(Loaded {
        owners,
        values,
        overlays,
        trees,
    })
}

type ReadOverlay = (String, String, bool, Vec<LoadedRecord>);

fn read_overlays(
    spec: &Spec,
    owners: &Owners,
    overlay: &OverlayRecords,
    pool: &mut Pool,
    trees: &mut Trees,
    budget: f64,
) -> Read<Vec<ReadOverlay>> {
    let mut reader = RecordReader::new(pool, &overlay.chunks, budget);
    let mut items = ItemReader::default();
    prepare_items(owners, &overlay.scoped, &mut reader, &mut items)?;
    let mut loaded = Vec::new();
    for overlay in registered(owners, &overlay.scoped) {
        let (name, subject) = (overlay.name, &overlay.subject);
        let type_ = overlay.subject_type();
        let depth = trees.depth(subject)?;
        let scopes = scopes_of(
            name,
            depth,
            overlay.records,
            &mut reader,
            &mut |reader, record| read_record(reader, &mut items, name, &type_, record),
            &|scope| scope_positions(spec, &trees.graph, subject, scope),
        )?;
        for ReadScope {
            scope,
            written,
            subjects,
            ..
        } in &scopes
        {
            let count = trees.count(subject, scope)?;
            if let Some(error) = scope_count_error(name, written, count, *subjects) {
                return Err(Refusal::Overlay(error));
            }
        }
        let mut ranked = Vec::with_capacity(scopes.len());
        for read in scopes {
            let ranks = trees.ranks(subject, &read.scope)?;
            ranked.push((ranks, read));
        }
        ranked.sort_by(|(x, _), (y, _)| x.cmp(y));
        let mut check = ValueCheck::new(&overlay);
        let mut records = Vec::with_capacity(ranked.len());
        for (_, ReadScope { scope, reading, .. }) in ranked {
            for &k in &reading.used {
                check
                    .check(reader.pool_ref(), reading.listed[k])
                    .map_err(Refusal::Overlay)?;
            }
            records.push(LoadedRecord { scope, reading });
        }
        loaded.push((
            name.to_string(),
            subject.clone(),
            overlay.repeatable,
            records,
        ));
    }
    items.finish(&mut reader, true)?;
    Ok(loaded)
}

impl Loaded {
    pub fn overlay(&self, key: &str) -> Option<&LoadedOverlay> {
        self.overlays.iter().find(|overlay| overlay.key == key)
    }

    /// Each subject's path and value as read, in walk order.
    pub fn each(&mut self, key: &str, visit: &mut dyn FnMut(&[i32], Id) -> Read<()>) -> Read<()> {
        let Some(at) = self.overlays.iter().position(|overlay| overlay.key == key) else {
            return Ok(());
        };
        let overlay = &self.overlays[at];
        for LoadedRecord { scope, reading } in &overlay.records {
            for position in reading.positions() {
                let Some(k) = reading.index_at(position) else {
                    continue;
                };
                let path = self.trees.path_at(&overlay.kind, scope, position)?;
                visit(&path, reading.listed[k])?;
            }
        }
        Ok(())
    }

    /// A subject's value as read, if it has one.
    pub fn value_at(&mut self, key: &str, path: &[i32]) -> Read<Option<Id>> {
        let Some(at) = self.overlays.iter().position(|overlay| overlay.key == key) else {
            return Ok(None);
        };
        let overlay = &self.overlays[at];
        for LoadedRecord { scope, reading } in &overlay.records {
            if !path.starts_with(scope) {
                continue;
            }
            let Some(position) = self.trees.offset(&overlay.kind, scope, path)? else {
                return Ok(None);
            };
            return Ok(reading.index_at(position).map(|k| reading.listed[k]));
        }
        Ok(None)
    }
}

// Leaves out `trees`, whose caches grow as values are looked up.
impl HeapBytes for Loaded {
    fn heap_bytes(&self) -> usize {
        self.values.heap_bytes()
            + self.overlays.capacity() * size_of::<LoadedOverlay>()
            + self
                .overlays
                .iter()
                .map(|overlay| {
                    overlay.key.heap_bytes()
                        + overlay.kind.heap_bytes()
                        + overlay.records.capacity() * size_of::<LoadedRecord>()
                        + overlay
                            .records
                            .iter()
                            .map(|record| record.scope.heap_bytes() + record.reading.heap_bytes())
                            .sum::<usize>()
                })
                .sum::<usize>()
    }
}

// A host loads off its main thread and hands the result back.
const _: fn() = || {
    fn sent<T: Send>() {}
    sent::<Loaded>();
};
