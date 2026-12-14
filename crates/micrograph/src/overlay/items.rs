use std::rc::Rc;
use std::sync::Arc;

use crate::util::seeded::{HashMap, HashSet};

use crate::overlay::chunks::{
    Counted, NOTHING, RecordReader, SCALAR, beside, chunk_spot, hex, holding, json_counted,
    pointer_token,
};
use crate::overlay::error::{Read, refused};
use crate::overlay::forms::{FormRecord, Reading, is_position, read_form};
use crate::overlay::json::{Ascending, Elements, Id, Pool, json_string};
use crate::overlay::registry::Declaration;
use crate::overlay::types::{Type, ValueType, object_type, property_at};
use crate::util::interner::Symbol;
use crate::util::js::{self, compare_code_units};
use crate::util::stack::deeper;

/// The type of a spot's own records' values (§8 Items): an item number, a list of them, or the value.
pub fn written_type(type_: &Type) -> Type {
    match &**type_.resolved() {
        ValueType::Object { .. } | ValueType::Named { shared: true, .. } | ValueType::Union(_) => {
            Arc::new(ValueType::Natural)
        }
        ValueType::List { .. } | ValueType::Map { .. } => Arc::new(ValueType::List {
            items: Arc::new(ValueType::Natural),
            min_items: 0.0,
        }),
        ValueType::Hex { .. } => Arc::new(ValueType::String),
        _ => type_.resolved().clone(),
    }
}

/// Whether a value of `type_` is written other than as read.
pub fn written_apart(type_: &Type) -> bool {
    matches!(
        &**type_.resolved(),
        ValueType::Object { .. }
            | ValueType::Named { shared: true, .. }
            | ValueType::List { .. }
            | ValueType::Map { .. }
            | ValueType::Hex { .. }
            | ValueType::Union(_)
    )
}

/// An item space: an object's, a list's elements', or a shared type's.
#[derive(Clone, Debug)]
pub struct Space {
    pub id: Rc<str>,
    pub type_: Type,
    pub shared: bool,
}

pub fn shared_space(name: &str, type_: &Type) -> Space {
    Space {
        id: name.into(),
        type_: type_.clone(),
        shared: true,
    }
}

pub(crate) fn held_space(spot: &str, type_: &Type) -> Space {
    match &**type_.resolved() {
        ValueType::Named {
            name,
            shared: true,
            value,
        } => shared_space(name, value),
        _ => Space {
            id: spot.into(),
            type_: type_.resolved().clone(),
            shared: false,
        },
    }
}

// A map is the list of its entries, in key order.
fn entry_type(values: &Type) -> Type {
    let properties = vec![
        ("key".to_string(), Arc::new(ValueType::String)),
        ("value".to_string(), values.clone()),
    ];
    let required = vec!["key".to_string(), "value".to_string()];
    Arc::new(object_type(properties, required).expect("an entry has its key and value"))
}

pub(crate) fn element_space(spot: &str, list: &ValueType) -> Space {
    let below = chunk_spot(spot, "");
    match list {
        ValueType::List { items, .. } => held_space(&below, items),
        ValueType::Map { values, .. } => Space {
            id: below.into(),
            type_: entry_type(values),
            shared: false,
        },
        _ => unreachable!("only lists and maps have elements"),
    }
}

/// A spot of an item space's records: its type, and the space whose items it covers.
#[derive(Clone, Debug)]
pub struct ItemSpot {
    pub type_: Type,
    pub space: Space,
}

/// The spot `spot` of an overlay's or shared type's item spaces (§8 Items),
/// found by walking the type along the spot's steps.
pub fn item_spot(owner: &str, spec: &Declaration, spot: &str) -> Option<ItemSpot> {
    let rest = spot.strip_prefix(owner)?;
    let mut steps: Vec<&str> = match rest {
        "" => Vec::new(),
        _ => rest.strip_prefix('/')?.split('/').rev().collect(),
    };
    let (mut at, mut type_, mut over) = match spec {
        Declaration::Shared { value } => {
            let space = shared_space(owner, value);
            if steps.is_empty() {
                return space_spot(space);
            }
            (
                owner.to_string(),
                space.type_.resolved().clone(),
                Some(space),
            )
        }
        Declaration::Overlay { .. } => (owner.to_string(), spec.subject_type(), None),
    };
    while let Some(step) = steps.pop() {
        let resolved = type_.resolved().clone();
        let each = format!("{at}/{step}");
        match &*resolved {
            ValueType::Union(alternatives) => {
                let (_, alternative) = alternatives
                    .iter()
                    .find(|(name, _)| pointer_token(name) == step)?;
                // Only a single-valued overlay's own union has no space around it.
                let space = over.unwrap_or_else(|| held_space(&at, &resolved));
                if steps.is_empty() {
                    return (!alternative.is_union()).then(|| ItemSpot {
                        type_: alternative.clone(),
                        space,
                    });
                }
                type_ = alternative.clone();
                over = Some(space);
            }
            ValueType::Object { properties, .. } => {
                let space = match over {
                    Some(over) if *over.id == *at => over,
                    _ => Space {
                        id: at.as_str().into(),
                        type_: resolved.clone(),
                        shared: false,
                    },
                };
                let (_, below) = &properties[property_at(properties, &member_of(step)?)?];
                if steps.is_empty() {
                    return (!below.is_union()).then(|| ItemSpot {
                        type_: below.clone(),
                        space,
                    });
                }
                type_ = below.clone();
                over = Some(space);
            }
            list @ (ValueType::List { .. } | ValueType::Map { .. }) if step.is_empty() => {
                let space = element_space(&at, list);
                if space.shared {
                    return None;
                }
                if steps.is_empty() {
                    return space_spot(space);
                }
                type_ = space.type_.resolved().clone();
                over = Some(space);
            }
            _ => return None,
        }
        at = each;
    }
    None
}

// A step's member name, its JSON Pointer escapes undone; none for a `~` that
// escapes nothing.
fn member_of(step: &str) -> Option<String> {
    let mut name = String::with_capacity(step.len());
    let mut chars = step.chars();
    while let Some(char) = chars.next() {
        name.push(match char {
            '~' => match chars.next()? {
                '0' => '~',
                '1' => '/',
                _ => return None,
            },
            other => other,
        });
    }
    Some(name)
}

// A space's own spot, where its items are neither objects nor unions.
fn space_spot(space: Space) -> Option<ItemSpot> {
    let own = !matches!(
        &**space.type_.resolved(),
        ValueType::Object { .. } | ValueType::Union(_)
    );
    own.then(|| ItemSpot {
        type_: space.type_.clone(),
        space,
    })
}

/// A value as read, and its items.
#[derive(Clone, Copy, Debug)]
pub struct ReadValue {
    pub value: Id,
    pub counted: Counted,
}

fn scalar(value: Id) -> ReadValue {
    ReadValue {
        value,
        counted: SCALAR,
    }
}

pub(crate) const BASE64: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

const BASE64_DIGITS: [u8; 256] = {
    let alphabet = BASE64;
    let mut digits = [u8::MAX; 256];
    let mut at = 0;
    while at < alphabet.len() {
        digits[alphabet[at] as usize] = at as u8;
        at += 1;
    }
    digits
};

/// The bytes of padded base64 (RFC 4648, section 4) in its one spelling.
pub(crate) fn canonical_base64(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return None;
    }
    let padding = bytes.iter().rev().take_while(|&&byte| byte == b'=').count();
    if padding > 2 {
        return None;
    }
    let mut decoded = Vec::with_capacity(bytes.len() / 4 * 3);
    let mut bits = 0u32;
    let mut held = 0;
    for &byte in &bytes[..bytes.len() - padding] {
        let digit = BASE64_DIGITS[usize::from(byte)];
        if digit == u8::MAX {
            return None;
        }
        bits = (bits << 6) | u32::from(digit);
        held += 6;
        if held >= 8 {
            held -= 8;
            decoded.push((bits >> held) as u8);
            bits &= (1 << held) - 1;
        }
    }
    (bits == 0 && !decoded.is_empty()).then_some(decoded)
}

fn base64_hex(spot: &str, pool: &Pool, written: Id) -> Read<String> {
    let Some(text) = pool.as_text(written) else {
        return refused("O3", spot, "holds no base64 where its type has hex");
    };
    let Some(bytes) = canonical_base64(text) else {
        return refused(
            "O3",
            spot,
            format!("holds {}, no base64 of one byte or more", json_string(text)),
        );
    };
    Ok(hex(&bytes))
}

enum ColumnAt {
    Nothing,
    Spot(usize, Rc<Vec<ReadValue>>),
    Union {
        spot: Rc<str>,
        union: Type,
        alternatives: Vec<ColumnAt>,
        first_hex: bool,
    },
}

// An object's items have a column per member; any other item one column.
enum Columns {
    Whole(ColumnAt),
    Members(Vec<(Symbol, ColumnAt)>),
}

struct ReadSpace {
    space: Space,
    count: Option<f64>,
    // By an item number's bits: a document may name any number, and only those it names are kept.
    held: HashSet<u64>,
    refused: HashSet<u64>,
    most: Option<f64>,
    columns: Option<Rc<Columns>>,
}

struct ReadSpot {
    type_: Type,
    space: Space,
    subjects: f64,
    reading: Reading,
    sorted: bool,
    read: Option<Rc<Vec<ReadValue>>>,
}

/// Reads values as written into values as read through the document's item
/// spaces (§8 Items), checking each space's records and items (O1 to O3).
#[derive(Default)]
pub struct ItemReader {
    spaces: Vec<ReadSpace>,
    space_at: HashMap<Rc<str>, usize>,
    spots: Vec<(Rc<str>, ReadSpot)>,
    spot_at: HashMap<Rc<str>, usize>,
    // The space each spot's values are items of, or whose items its lists hold.
    space_of: HashMap<Rc<str>, usize>,
}

/// A scoped record of an item space, its form members read out of their chunks.
pub struct SpaceRecord<'a> {
    pub spot: &'a str,
    pub records: usize,
    pub scope: Option<Id>,
    pub subjects: Option<Id>,
    pub has_values: bool,
}

impl ItemReader {
    /// Takes a record of the item spot `known`; `read` gives its form members
    /// out of their chunks.
    pub fn prepare(
        &mut self,
        reader: &mut RecordReader<'_>,
        record: SpaceRecord<'_>,
        known: ItemSpot,
        read: impl FnOnce(&mut RecordReader<'_>, &Type) -> Read<FormRecord>,
    ) -> Read<()> {
        let SpaceRecord {
            spot,
            records,
            scope,
            subjects,
            has_values,
        } = record;
        if records == 0 {
            return Ok(());
        }
        let pool = reader.pool_ref();
        let scoped = scope.and_then(|scope| pool.as_array(scope));
        if records > 1 || !scoped.is_some_and(Elements::is_empty) {
            return refused(
                "O1",
                spot,
                "has a record of an item space with a scope but []",
            );
        }
        let Some(subjects) = subjects
            .and_then(|subjects| pool.as_number(subjects))
            .filter(|&subjects| is_position(subjects))
        else {
            return refused("O2", spot, "has no subject count");
        };
        let written = read(reader, &written_type(&known.type_))?;
        let reading = read_form(spot, reader.pool_ref(), &written, subjects, false, false)?;
        let key: Rc<str> = spot.into();
        self.spot_at.insert(key.clone(), self.spots.len());
        self.spots.push((
            key,
            ReadSpot {
                type_: known.type_,
                space: known.space,
                subjects,
                reading,
                sorted: has_values,
                read: None,
            },
        ));
        Ok(())
    }

    /// A value at `spot` as read from its value as written; a union is an overlay's own value.
    pub fn read(
        &mut self,
        reader: &mut RecordReader<'_>,
        spot: &str,
        type_: &Type,
        written: Id,
    ) -> Read<ReadValue> {
        let at = type_.resolved();
        match &**at {
            ValueType::Object { .. }
            | ValueType::Named { shared: true, .. }
            | ValueType::Union(_) => {
                let space = self.space_of(spot, || held_space(spot, at));
                self.item(reader, space, written, spot)
            }
            list @ (ValueType::List { min_items, .. } | ValueType::Map { min_items, .. }) => {
                let Some(numbers) = reader.pool_ref().as_array(written).map(Elements::to_vec)
                else {
                    return refused("O3", spot, "holds no list of item numbers");
                };
                if (numbers.len() as f64) < *min_items {
                    return refused(
                        "O3",
                        spot,
                        format!(
                            "holds a {} of length {}, below its minItems {}",
                            if matches!(list, ValueType::Map { .. }) {
                                "map"
                            } else {
                                "list"
                            },
                            numbers.len(),
                            js::number(*min_items)
                        ),
                    );
                }
                let elements = self.space_of(spot, || element_space(spot, list));
                let mut read = Vec::with_capacity(numbers.len());
                for number in numbers {
                    read.push(self.item(reader, elements, number, spot)?);
                }
                if matches!(list, ValueType::Map { .. }) {
                    return self.map(reader.pool(), spot, &read);
                }
                let values: Vec<Id> = read.iter().map(|each| each.value).collect();
                let counted = read
                    .iter()
                    .fold(NOTHING, |all, each| beside(all, each.counted));
                Ok(ReadValue {
                    value: reader.pool().array(&values)?,
                    counted: holding(counted),
                })
            }
            ValueType::Hex { bytes } => {
                let hex = base64_hex(spot, reader.pool_ref(), written)?;
                if let Some(bytes) = bytes
                    && hex.len() as f64 != 2.0 * bytes
                {
                    return refused(
                        "O3",
                        spot,
                        format!(
                            "holds {}, not of {} bytes",
                            json_string(&hex),
                            js::number(*bytes)
                        ),
                    );
                }
                Ok(scalar(reader.pool().text(&hex)?))
            }
            ValueType::Json => Ok(ReadValue {
                value: written,
                counted: json_counted(reader.pool_ref(), written),
            }),
            _ => Ok(scalar(written)),
        }
    }

    fn map(&mut self, pool: &mut Pool, spot: &str, entries: &[ReadValue]) -> Read<ReadValue> {
        let key_name = pool.symbol("key")?;
        let value_name = pool.symbol("value")?;
        let mut members = Vec::with_capacity(entries.len());
        let mut items: u64 = 1;
        let mut depth = 0;
        let mut last: Option<String> = None;
        for entry in entries {
            let key = pool
                .member(entry.value, key_name)
                .and_then(|key| pool.as_text(key))
                .filter(|key| {
                    last.as_deref()
                        .is_none_or(|last| compare_code_units(last, key).is_lt())
                })
                .map(str::to_string);
            let Some(key) = key else {
                return refused("O3", spot, "holds map entries out of key order or repeated");
            };
            let value = match pool.member(entry.value, value_name) {
                Some(value) => value,
                None => pool.absent()?,
            };
            members.push((pool.symbol(&key)?, value));
            last = Some(key);
            // An entry holds its key and value; the map holds the value.
            items = items.saturating_add(entry.counted.items.saturating_sub(2));
            depth = depth.max(entry.counted.depth.saturating_sub(1));
        }
        Ok(ReadValue {
            value: pool.object(members)?,
            counted: Counted {
                items,
                depth: depth + 1,
            },
        })
    }

    fn space_of(&mut self, spot: &str, space: impl FnOnce() -> Space) -> usize {
        if let Some(&known) = self.space_of.get(spot) {
            return known;
        }
        let at = self.space(space());
        self.space_of.insert(spot.into(), at);
        at
    }

    fn space(&mut self, space: Space) -> usize {
        if let Some(&at) = self.space_at.get(&space.id) {
            return at;
        }
        let at = self.spaces.len();
        self.space_at.insert(space.id.clone(), at);
        self.spaces.push(ReadSpace {
            space,
            count: None,
            held: HashSet::default(),
            refused: HashSet::default(),
            most: None,
            columns: None,
        });
        at
    }

    fn item(
        &mut self,
        reader: &mut RecordReader<'_>,
        space: usize,
        written: Id,
        by: &str,
    ) -> Read<ReadValue> {
        let Some(number) = reader
            .pool_ref()
            .as_number(written)
            .filter(|&number| is_position(number))
        else {
            return refused(
                "O3",
                by,
                format!(
                    "holds {}, no item number of {}",
                    reader.pool_ref().canonical(written),
                    self.spaces[space].space.id
                ),
            );
        };
        deeper(|| self.item_at(reader, space, number, by))
    }

    fn item_at(
        &mut self,
        reader: &mut RecordReader<'_>,
        space: usize,
        number: f64,
        by: &str,
    ) -> Read<ReadValue> {
        let key = number.to_bits();
        let read = &mut self.spaces[space];
        // An item read before assembles alike, so only its first read is charged and checked.
        let first = read.held.insert(key) || read.refused.contains(&key);
        read.most = Some(read.most.map_or(number, |most| most.max(number)));
        let columns = self.columns_of(reader, space)?;
        if let Some(count) = self.spaces[space].count
            && number >= count
        {
            return refused(
                "O3",
                by,
                format!(
                    "holds item {} of {}, which has {}",
                    js::number(number),
                    self.spaces[space].space.id,
                    js::number(count)
                ),
            );
        }
        let read = self.assemble(reader, space, &columns, number);
        let read = match first {
            true => read.and_then(|read| self.admit(reader, space, number, read)),
            false => read,
        };
        read.inspect_err(|_| {
            self.spaces[space].refused.insert(key);
        })
    }

    fn assemble(
        &mut self,
        reader: &mut RecordReader<'_>,
        space: usize,
        columns: &Columns,
        number: f64,
    ) -> Read<ReadValue> {
        let id = self.spaces[space].space.id.clone();
        let read = match columns {
            Columns::Whole(at) => match self.column_value(reader, at, number)? {
                Some(read) => read,
                None => {
                    return refused(
                        "O3",
                        &*id,
                        format!("has no value for item {}", js::number(number)),
                    );
                }
            },
            Columns::Members(columns) => {
                let mut members = Vec::with_capacity(columns.len());
                let mut counted = NOTHING;
                for (member, at) in columns {
                    if let Some(each) = self.column_value(reader, at, number)? {
                        members.push((*member, each.value));
                        counted = beside(counted, each.counted);
                    }
                }
                ReadValue {
                    value: reader.pool().object(members)?,
                    counted: holding(counted),
                }
            }
        };
        Ok(read)
    }

    fn admit(
        &self,
        reader: &mut RecordReader<'_>,
        space: usize,
        number: f64,
        read: ReadValue,
    ) -> Read<ReadValue> {
        let held = &self.spaces[space].space;
        reader.charge_items(&held.id, read.counted)?;
        if held.shared && !held.type_.accepts(reader.pool_ref(), read.value) {
            return refused(
                "O3",
                &*held.id,
                format!("has an item {} its type refuses", js::number(number)),
            );
        }
        Ok(read)
    }

    fn columns_of(&mut self, reader: &mut RecordReader<'_>, space: usize) -> Read<Rc<Columns>> {
        if let Some(columns) = &self.spaces[space].columns {
            return Ok(columns.clone());
        }
        let Space { id, type_, .. } = self.spaces[space].space.clone();
        let type_ = type_.resolved().clone();
        let columns = Rc::new(match &*type_ {
            ValueType::Object { properties, .. } => {
                let mut columns = Vec::with_capacity(properties.len());
                for (member, below) in properties {
                    let at = self.column(reader, space, &chunk_spot(&id, member), below)?;
                    columns.push((reader.pool().symbol(member)?, at));
                }
                Columns::Members(columns)
            }
            _ => Columns::Whole(self.column(reader, space, &id, &type_)?),
        });
        self.spaces[space].columns = Some(columns.clone());
        Ok(columns)
    }

    // Where a space's items have their values at `spot`, of a member's or the
    // item's type; reads the spot's values first, so the space's count is known.
    fn column(
        &mut self,
        reader: &mut RecordReader<'_>,
        space: usize,
        spot: &str,
        type_: &Type,
    ) -> Read<ColumnAt> {
        let at = type_.resolved();
        if let ValueType::Union(alternatives) = &**at {
            let first_hex = alternatives
                .first()
                .is_some_and(|(_, first)| matches!(&**first.resolved(), ValueType::Hex { .. }));
            let mut columns = Vec::with_capacity(alternatives.len());
            for (name, alternative) in alternatives {
                columns.push(deeper(|| {
                    self.column(reader, space, &chunk_spot(spot, name), alternative)
                })?);
            }
            return Ok(ColumnAt::Union {
                spot: spot.into(),
                union: at.clone(),
                alternatives: columns,
                first_hex,
            });
        }
        let Some(&found) = self.spot_at.get(spot) else {
            return Ok(ColumnAt::Nothing);
        };
        let key = self.spots[found].0.clone();
        Ok(match self.spot(reader, space, &key)? {
            Some(listed) => ColumnAt::Spot(found, listed),
            None => ColumnAt::Nothing,
        })
    }

    fn column_value(
        &mut self,
        reader: &mut RecordReader<'_>,
        at: &ColumnAt,
        number: f64,
    ) -> Read<Option<ReadValue>> {
        match at {
            ColumnAt::Nothing => Ok(None),
            ColumnAt::Spot(found, listed) => Ok(self.spots[*found]
                .1
                .reading
                .index_at(number)
                .map(|k| listed[k])),
            ColumnAt::Union {
                spot,
                union,
                alternatives,
                first_hex,
            } => {
                let mut found: Option<ReadValue> = None;
                for (index, alternative) in alternatives.iter().enumerate() {
                    let Some(each) = self.column_value(reader, alternative, number)? else {
                        continue;
                    };
                    if found.is_some() {
                        return refused(
                            "O3",
                            &**spot,
                            format!("has two alternatives for item {}", js::number(number)),
                        );
                    }
                    let wrong = if index == 0 && *first_hex {
                        None
                    } else {
                        match union.alternative_of(reader.pool_ref(), each.value) {
                            Some(first) if first == index => None,
                            Some(_) => Some(" in an alternative not the first that accepts it"),
                            None => Some(", which no alternative accepts"),
                        }
                    };
                    if let Some(wrong) = wrong {
                        return refused(
                            "O3",
                            &**spot,
                            format!("holds item {}{wrong}", js::number(number)),
                        );
                    }
                    found = Some(each);
                }
                Ok(found)
            }
        }
    }

    fn spot(
        &mut self,
        reader: &mut RecordReader<'_>,
        space: usize,
        spot: &Rc<str>,
    ) -> Read<Option<Rc<Vec<ReadValue>>>> {
        let Some(&found) = self.spot_at.get(spot) else {
            return Ok(None);
        };
        let ReadSpot {
            type_,
            subjects,
            reading,
            sorted,
            read,
            ..
        } = &self.spots[found].1;
        if let Some(read) = read {
            return Ok(Some(read.clone()));
        }
        let (type_, subjects, sorted) = (type_.clone(), *subjects, *sorted);
        let listed = reading.listed.clone();
        let held = &mut self.spaces[space];
        match held.count {
            None => held.count = Some(subjects),
            Some(count) if count != subjects => {
                return refused(
                    "O2",
                    &**spot,
                    format!(
                        "has {} subjects where {} has {} items",
                        js::number(subjects),
                        held.space.id,
                        js::number(count)
                    ),
                );
            }
            Some(_) => {}
        }
        let mut read = Vec::with_capacity(listed.len());
        let mut ascending = Ascending::default();
        for written in listed {
            let each = self.read(reader, spot, &type_, written)?;
            if sorted && !ascending.next(reader.pool_ref(), each.value) {
                return refused("O3", &**spot, "has values out of order or repeated");
            }
            read.push(each);
        }
        let read = Rc::new(read);
        self.spots[found].1.read = Some(read.clone());
        Ok(Some(read))
    }

    /// Once the values are read: each space's items are distinct and in order,
    /// and, if every value was read, each item of an overlay's space is held by one.
    pub fn finish(&mut self, reader: &mut RecordReader<'_>, every_value_read: bool) -> Read<()> {
        for at in 0..self.spots.len() {
            let (spot, ReadSpot { space, read, .. }) = &self.spots[at];
            if read.is_none() {
                let (spot, space) = (spot.clone(), space.clone());
                let space = self.space(space);
                self.spot(reader, space, &spot)?;
            }
        }
        let mut at = 0;
        while at < self.spaces.len() {
            let ReadSpace {
                space, count, most, ..
            } = &self.spaces[at];
            let id = space.id.clone();
            let shared = space.shared;
            let count = count.unwrap_or_else(|| most.map_or(0.0, |most| most + 1.0));
            self.spaces[at].count = Some(count);
            let mut ascending = Ascending::default();
            let mut number = 0.0;
            while number < count {
                let key = f64::to_bits(number);
                if !self.spaces[at].held.contains(&key) && every_value_read && !shared {
                    return refused(
                        "O3",
                        &*id,
                        format!("has item {}, which no value holds", js::number(number)),
                    );
                }
                if !self.spaces[at].refused.contains(&key) {
                    let each = self.item_at(reader, at, number, &id)?;
                    if !ascending.next(reader.pool_ref(), each.value) {
                        return refused("O3", &*id, "has items out of order or repeated");
                    }
                }
                number += 1.0;
            }
            at += 1;
        }
        Ok(())
    }
}
