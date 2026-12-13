use std::fmt;
use std::hash::{BuildHasher, Hash, Hasher};
use std::iter::{Chain, Copied, Zip};
use std::{option, slice};

use foldhash::fast::RandomState;
use hashbrown::HashTable;
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};

use crate::util::bytes::HeapBytes;
use crate::util::interner::{Interner, Symbol};
use crate::util::js::{compare_code_units, number};
use crate::work::{Done, error};

pub mod layered;

/// Values of one pool by their id there, as copied into another.
pub type ValueCopies = crate::util::seeded::HashMap<Id, Id>;

/// A JSON value's id in one pool: equal ids are equal values, as their
/// canonical JSON (§6) is; a value holding an absent one, which no type
/// accepts, is apart from every JSON value.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Id(u32);

crate::util::bytes::flat!(Id);

impl Id {
    pub fn index(self) -> usize {
        self.0 as usize
    }

    pub(crate) fn at(index: u32) -> Id {
        Id(index)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Node {
    Null,
    False,
    True,
    // -0 is kept as 0, which canonical JSON writes it as.
    Number(u64),
    Text(Symbol),
    Array(u32, u32),
    // A list of one, holding its element where others hold their start.
    One(u32),
    // An object's start and its shape, which fixes how many members it holds.
    Object(u32, u32),
    // A map entry's missing value (§8 Spots, Item spaces as records): no type accepts it.
    Absent,
}

const TAG: u32 = 61;
const PAYLOAD: u64 = (1 << TAG) - 1;
const COUNT: u32 = 29;
const FIXED: u64 = 0;
// A number whose low three bits are zero, every integer below 2^50 among them.
const SHORT_NUMBER: u64 = 1;
const NUMBER: u64 = 2;
const TEXT: u64 = 3;
const ARRAY: u64 = 4;
const OBJECT: u64 = 5;
const LONG_ARRAY: u64 = 6;
const LONG_OBJECT: u64 = 7;

// Another number, and a list too long for COUNT bits, do not fit the 8 bytes
// a node has, so they are held beside.
#[derive(Default)]
struct Nodes {
    packed: Vec<u64>,
    numbers: Vec<u64>,
    spans: Vec<(u32, u32)>,
}

#[derive(Clone, Copy, Default)]
struct NodesMark {
    packed: usize,
    numbers: usize,
    spans: usize,
}

fn beside<T>(list: &mut Vec<T>, at: &mut usize, value: T) -> u64 {
    let index = *at;
    match list.get_mut(index) {
        Some(slot) => *slot = value,
        None => list.push(value),
    }
    *at += 1;
    index as u64
}

impl Nodes {
    fn len(&self) -> usize {
        self.packed.len()
    }

    fn is_empty(&self) -> bool {
        self.packed.is_empty()
    }

    fn get(&self, at: usize) -> Node {
        let word = self.packed[at];
        let (tag, payload) = (word >> TAG, word & PAYLOAD);
        let (start, count) = match tag {
            ARRAY | OBJECT => (
                (payload >> COUNT) as u32,
                (payload & ((1 << COUNT) - 1)) as u32,
            ),
            LONG_ARRAY | LONG_OBJECT => self.spans[payload as usize],
            _ => (0, 0),
        };
        match tag {
            FIXED => match payload {
                0 => Node::Null,
                1 => Node::False,
                2 => Node::True,
                _ => Node::Absent,
            },
            SHORT_NUMBER => Node::Number(payload << 3),
            NUMBER => Node::Number(self.numbers[payload as usize]),
            TEXT => Node::Text(Symbol::from_first_seen(payload as u32)),
            ARRAY if count == 1 => Node::One(start),
            ARRAY | LONG_ARRAY => Node::Array(start, count),
            _ => Node::Object(start, count),
        }
    }

    // `at` is where what the node holds beside goes.
    fn pack(&mut self, node: Node, at: &mut NodesMark) -> u64 {
        let mut span = |tag: u64, long: u64, start: u32, count: u32| match count < 1 << COUNT {
            true => tag << TAG | (start as u64) << COUNT | count as u64,
            false => long << TAG | beside(&mut self.spans, &mut at.spans, (start, count)),
        };
        match node {
            Node::Null => FIXED << TAG,
            Node::False => FIXED << TAG | 1,
            Node::True => FIXED << TAG | 2,
            Node::Absent => FIXED << TAG | 3,
            Node::Number(bits) if bits & 7 == 0 => SHORT_NUMBER << TAG | bits >> 3,
            Node::Number(bits) => NUMBER << TAG | beside(&mut self.numbers, &mut at.numbers, bits),
            Node::Text(symbol) => TEXT << TAG | symbol.first_seen() as u64,
            Node::Array(start, count) => span(ARRAY, LONG_ARRAY, start, count),
            Node::One(element) => span(ARRAY, LONG_ARRAY, element, 1),
            Node::Object(start, shape) => span(OBJECT, LONG_OBJECT, start, shape),
        }
    }

    fn push(&mut self, node: Node) {
        let word = self.pack(node, &mut self.mark());
        self.packed.push(word);
    }

    fn mark(&self) -> NodesMark {
        NodesMark {
            packed: self.packed.len(),
            numbers: self.numbers.len(),
            spans: self.spans.len(),
        }
    }

    fn truncate(&mut self, mark: NodesMark) {
        self.packed.truncate(mark.packed);
        self.numbers.truncate(mark.numbers);
        self.spans.truncate(mark.spans);
    }

    // What nodes hold beside is in node order, so keeping some only moves it down.
    fn retain(&mut self, kept: &[bool], mut renumber: impl FnMut(usize, usize, Node) -> Node) {
        let mut end = NodesMark::default();
        for (at, _) in kept.iter().enumerate().filter(|(_, kept)| **kept) {
            let node = renumber(at, end.packed, self.get(at));
            self.packed[end.packed] = self.pack(node, &mut end);
            end.packed += 1;
        }
        self.truncate(end);
        self.shrink_to_fit();
    }

    fn shrink_to_fit(&mut self) {
        self.packed.shrink_to_fit();
        self.numbers.shrink_to_fit();
        self.spans.shrink_to_fit();
    }
}

impl HeapBytes for Nodes {
    fn heap_bytes(&self) -> usize {
        self.packed.heap_bytes() + self.numbers.heap_bytes() + self.spans.heap_bytes()
    }
}

/// A value as the pool holds it; an object's members sorted by name in code-unit order.
#[derive(Clone, Copy)]
pub enum View<'a> {
    Null,
    Bool(bool),
    Number(f64),
    Text(&'a str),
    Array(Elements<'a>),
    Object(Members<'a>),
    Absent,
}

/// An array's elements; a list of one is held in its node.
#[derive(Clone, Copy, Debug)]
pub enum Elements<'a> {
    Many(&'a [Id]),
    One(Id),
}

impl<'a> Elements<'a> {
    pub fn len(self) -> usize {
        match self {
            Elements::Many(elements) => elements.len(),
            Elements::One(_) => 1,
        }
    }

    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    pub fn get(self, at: usize) -> Option<Id> {
        match self {
            Elements::Many(elements) => elements.get(at).copied(),
            Elements::One(element) => (at == 0).then_some(element),
        }
    }

    pub fn iter(self) -> ElementIds<'a> {
        let (one, many): (Option<Id>, &[Id]) = match self {
            Elements::Many(elements) => (None, elements),
            Elements::One(element) => (Some(element), &[]),
        };
        one.into_iter().chain(many.iter().copied())
    }

    pub fn to_vec(self) -> Vec<Id> {
        self.iter().collect()
    }
}

impl<'a> IntoIterator for Elements<'a> {
    type Item = Id;
    type IntoIter = ElementIds<'a>;

    fn into_iter(self) -> ElementIds<'a> {
        self.iter()
    }
}

impl PartialEq for Elements<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl Hash for Elements<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.len().hash(state);
        for element in self.iter() {
            element.hash(state);
        }
    }
}

pub type ElementIds<'a> = Chain<option::IntoIter<Id>, Copied<slice::Iter<'a, Id>>>;

/// An object's members, sorted by name in code-unit order: as a pool holds
/// them, its shape's names beside their values, or as pairs to be held.
#[derive(Clone, Copy, Debug)]
pub struct Members<'a>(Form<'a>);

#[derive(Clone, Copy, Debug)]
enum Form<'a> {
    Columns { names: &'a [Symbol], ids: &'a [Id] },
    Pairs(&'a [(Symbol, Id)]),
}

impl<'a> Members<'a> {
    fn pairs(pairs: &'a [(Symbol, Id)]) -> Members<'a> {
        Members(Form::Pairs(pairs))
    }

    pub fn len(self) -> usize {
        match self.0 {
            Form::Columns { ids, .. } => ids.len(),
            Form::Pairs(pairs) => pairs.len(),
        }
    }

    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    pub fn get(self, at: usize) -> Option<(Symbol, Id)> {
        match self.0 {
            Form::Columns { names, ids } => Some((*names.get(at)?, *ids.get(at)?)),
            Form::Pairs(pairs) => pairs.get(at).copied(),
        }
    }

    pub fn iter(self) -> MemberIds<'a> {
        match self.0 {
            Form::Columns { names, ids } => MemberIds::Columns(names.iter().zip(ids)),
            Form::Pairs(pairs) => MemberIds::Pairs(pairs.iter()),
        }
    }

    pub fn named(self, name: Symbol) -> Option<Id> {
        match self.0 {
            Form::Columns { names, ids } => names
                .iter()
                .position(|&each| each == name)
                .map(|at| ids[at]),
            Form::Pairs(pairs) => pairs
                .iter()
                .find(|&&(each, _)| each == name)
                .map(|&(_, member)| member),
        }
    }
}

impl<'a> IntoIterator for Members<'a> {
    type Item = (Symbol, Id);
    type IntoIter = MemberIds<'a>;

    fn into_iter(self) -> MemberIds<'a> {
        self.iter()
    }
}

impl PartialEq for Members<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl Hash for Members<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.len().hash(state);
        for member in self.iter() {
            member.hash(state);
        }
    }
}

pub enum MemberIds<'a> {
    Columns(Zip<slice::Iter<'a, Symbol>, slice::Iter<'a, Id>>),
    Pairs(slice::Iter<'a, (Symbol, Id)>),
}

impl Iterator for MemberIds<'_> {
    type Item = (Symbol, Id);

    fn next(&mut self) -> Option<(Symbol, Id)> {
        match self {
            MemberIds::Columns(columns) => columns.next().map(|(&name, &id)| (name, id)),
            MemberIds::Pairs(pairs) => pairs.next().copied(),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            MemberIds::Columns(columns) => columns.size_hint(),
            MemberIds::Pairs(pairs) => pairs.size_hint(),
        }
    }
}

// A pool's growth per byte of text it parses, lists at capacity, with half
// again for the old block while one grows.
pub const PARSED_BYTES: usize = 32;

/// The ids `Pool::retain` gives the values it kept, by their old ids.
pub struct Retained {
    kept: Vec<bool>,
    ids: Vec<u32>,
}

impl Retained {
    pub fn id(&self, old: Id) -> Option<Id> {
        self.kept[old.index()].then(|| Id(self.ids[old.index()]))
    }
}

/// How much of a pool `Pool::truncate` keeps.
#[derive(Clone, Copy)]
pub struct PoolMark {
    nodes: NodesMark,
    elements: usize,
    members: usize,
    shapes: usize,
    strings: usize,
}

// Each distinct list of an object's names, seeded as the pool's values are.
#[derive(Default)]
struct Shapes {
    names: Vec<Symbol>,
    spans: Vec<(u32, u32)>,
    seed: RandomState,
    table: HashTable<u32>,
    asked: Vec<Symbol>,
}

impl Shapes {
    fn get(&self, shape: u32) -> &[Symbol] {
        let (start, len) = self.spans[shape as usize];
        &self.names[start as usize..(start + len) as usize]
    }

    fn len(&self) -> usize {
        self.spans.len()
    }

    fn intern(&mut self, names: impl IntoIterator<Item = Symbol>) -> Done<u32> {
        self.asked.clear();
        self.asked.extend(names);
        let hash = self.seed.hash_one(self.asked.as_slice());
        if let Some(&known) = self
            .table
            .find(hash, |&known| self.get(known) == self.asked)
        {
            return Ok(known);
        }
        let shape = offset(self.spans.len())?;
        let start = offset(self.names.len())?;
        offset(self.names.len() + self.asked.len())?;
        self.names.extend_from_slice(&self.asked);
        self.spans.push((start, self.asked.len() as u32));
        let Shapes {
            names,
            spans,
            seed,
            table,
            ..
        } = self;
        let rehash = |&known: &u32| {
            let (start, len) = spans[known as usize];
            seed.hash_one(&names[start as usize..(start + len) as usize])
        };
        table.insert_unique(hash, shape, rehash);
        Ok(shape)
    }

    fn truncate(&mut self, len: usize) {
        for shape in (len..self.spans.len()).rev() {
            let hash = self.seed.hash_one(self.get(shape as u32));
            if let Ok(entry) = self
                .table
                .find_entry(hash, |&known| known as usize == shape)
            {
                entry.remove();
            }
        }
        if let Some(&(start, _)) = self.spans.get(len) {
            self.names.truncate(start as usize);
            self.spans.truncate(len);
        }
    }
}

impl HeapBytes for Shapes {
    fn heap_bytes(&self) -> usize {
        self.names.heap_bytes()
            + self.spans.heap_bytes()
            + self.table.allocation_size()
            + self.asked.heap_bytes()
    }
}

/// Each distinct JSON value once, its lists and objects as ids of their
/// members, so a value many subjects hold is held once.
pub struct Pool {
    nodes: Nodes,
    elements: Vec<Id>,
    // An object's member values; its names are its shape's.
    members: Vec<Id>,
    shapes: Shapes,
    strings: Interner,
    // A seed per pool keeps a document from choosing colliding values.
    seed: RandomState,
    table: HashTable<Id>,
    // The table holds every node, or none until the next add or find.
    indexed: bool,
    absent: Option<Id>,
    // Fresh on creation and on every truncation, so one edition of one size holds one set of values.
    edition: u64,
}

fn edition() -> u64 {
    static EDITIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    EDITIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Default for Pool {
    fn default() -> Self {
        Pool {
            nodes: Nodes::default(),
            elements: Vec::new(),
            members: Vec::new(),
            shapes: Shapes::default(),
            strings: Interner::default(),
            seed: RandomState::default(),
            table: HashTable::new(),
            indexed: true,
            absent: None,
            edition: edition(),
        }
    }
}

impl HeapBytes for Pool {
    fn heap_bytes(&self) -> usize {
        self.nodes.heap_bytes()
            + self.elements.heap_bytes()
            + self.members.heap_bytes()
            + self.shapes.heap_bytes()
            + self.strings.heap_bytes()
            + self.table.allocation_size()
    }
}

/// Values read and added to as a pool holds them: one space of ids and of
/// symbols, equal values under one id, an object's members sorted by name
/// in code-unit order, and canonical JSON (§6).
pub trait Values {
    fn view(&self, id: Id) -> View<'_>;
    fn is_absent(&self, id: Id) -> bool;
    fn name(&self, symbol: Symbol) -> &str;
    fn known_symbol(&self, name: &str) -> Option<Symbol>;
    fn symbol(&mut self, name: &str) -> Done<Symbol>;
    fn number(&mut self, value: f64) -> Done<Id>;
    fn text(&mut self, value: &str) -> Done<Id>;
    fn array(&mut self, elements: &[Id]) -> Done<Id>;
    fn object(&mut self, members: Vec<(Symbol, Id)>) -> Done<Id>;

    fn canonical(&self, id: Id) -> String {
        let mut out = String::new();
        self.write(id, &mut out);
        out
    }

    fn write(&self, id: Id, out: &mut String) {
        match self.view(id) {
            View::Null | View::Absent => out.push_str("null"),
            View::Bool(flag) => out.push_str(if flag { "true" } else { "false" }),
            View::Number(value) => out.push_str(&number(value)),
            View::Text(text) => write_string(text, out),
            View::Array(elements) => {
                out.push('[');
                for (at, element) in elements.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    self.write(element, out);
                }
                out.push(']');
            }
            View::Object(members) => {
                out.push('{');
                let present = members
                    .iter()
                    .filter(|&(_, member)| !self.is_absent(member));
                for (at, (name, member)) in present.enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    write_string(self.name(name), out);
                    out.push(':');
                    self.write(member, out);
                }
                out.push('}');
            }
        }
    }

    fn member(&self, id: Id, name: Symbol) -> Option<Id> {
        match self.view(id) {
            View::Object(members) => members.named(name),
            _ => None,
        }
    }
}

impl Values for Pool {
    fn view(&self, id: Id) -> View<'_> {
        Pool::view(self, id)
    }

    fn is_absent(&self, id: Id) -> bool {
        Pool::is_absent(self, id)
    }

    fn name(&self, symbol: Symbol) -> &str {
        Pool::name(self, symbol)
    }

    fn known_symbol(&self, name: &str) -> Option<Symbol> {
        Pool::known_symbol(self, name)
    }

    fn symbol(&mut self, name: &str) -> Done<Symbol> {
        Pool::symbol(self, name)
    }

    fn number(&mut self, value: f64) -> Done<Id> {
        Pool::number(self, value)
    }

    fn text(&mut self, value: &str) -> Done<Id> {
        Pool::text(self, value)
    }

    fn array(&mut self, elements: &[Id]) -> Done<Id> {
        Pool::array(self, elements)
    }

    fn object(&mut self, members: Vec<(Symbol, Id)>) -> Done<Id> {
        Pool::object(self, members)
    }
}

enum Candidate<'a> {
    Scalar(Node),
    Array(Elements<'a>),
    Object(Members<'a>),
}

impl Pool {
    pub fn view(&self, id: Id) -> View<'_> {
        match self.nodes.get(id.index()) {
            Node::Null => View::Null,
            Node::False => View::Bool(false),
            Node::True => View::Bool(true),
            Node::Number(bits) => View::Number(f64::from_bits(bits)),
            Node::Text(symbol) => View::Text(self.strings.resolve(symbol)),
            node @ (Node::Array(..) | Node::One(_) | Node::Object(..)) => {
                match Pool::held(node, &self.elements, &self.members, &self.shapes) {
                    Candidate::Array(elements) => View::Array(elements),
                    Candidate::Object(members) => View::Object(members),
                    Candidate::Scalar(_) => unreachable!("a list or object"),
                }
            }
            Node::Absent => View::Absent,
        }
    }

    pub fn is_absent(&self, id: Id) -> bool {
        self.absent == Some(id)
    }

    /// How many of an object's `members` are present.
    pub fn present_count(&self, members: Members) -> usize {
        match self.absent {
            None => members.len(),
            Some(_) => self.present(members).count(),
        }
    }

    /// An object's present member `at`.
    pub fn present_at(&self, members: Members, at: usize) -> Option<(Symbol, Id)> {
        match self.absent {
            None => members.get(at),
            Some(_) => self.present(members).nth(at),
        }
    }

    fn present<'a>(&self, members: Members<'a>) -> impl Iterator<Item = (Symbol, Id)> + 'a {
        let absent = self.absent;
        members
            .iter()
            .filter(move |&(_, member)| Some(member) != absent)
    }

    pub fn absent(&mut self) -> Done<Id> {
        let absent = self.intern(Candidate::Scalar(Node::Absent))?;
        self.absent = Some(absent);
        Ok(absent)
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// The value numbered `index`, if the pool holds one.
    pub fn id(&self, index: u32) -> Option<Id> {
        let id = Id(index);
        (id.index() < self.nodes.len() && !self.is_absent(id)).then_some(id)
    }

    pub fn name(&self, symbol: Symbol) -> &str {
        self.strings.resolve(symbol)
    }

    pub fn symbol(&mut self, name: &str) -> Done<Symbol> {
        self.strings.intern(name)
    }

    pub fn known_symbol(&self, name: &str) -> Option<Symbol> {
        self.strings.get(name)
    }

    fn hash_of(&self, candidate: &Candidate) -> u64 {
        Pool::hash_with(&self.seed, candidate)
    }

    fn same(&self, known: Id, candidate: &Candidate) -> bool {
        match (
            Pool::shape(
                &self.nodes,
                &self.elements,
                &self.members,
                &self.shapes,
                known,
            ),
            candidate,
        ) {
            (Candidate::Scalar(node), Candidate::Scalar(other)) => node == *other,
            (Candidate::Array(elements), Candidate::Array(other)) => elements == *other,
            (Candidate::Object(members), Candidate::Object(other)) => members == *other,
            _ => false,
        }
    }

    /// Drops what finds a value's id, rebuilt when a value is next added or found.
    pub fn drop_index(&mut self) {
        self.table = HashTable::new();
        self.indexed = false;
    }

    fn index(&mut self) {
        if self.indexed {
            return;
        }
        let Pool {
            table,
            nodes,
            elements,
            members,
            shapes,
            seed,
            ..
        } = self;
        let hash = |&known: &Id| {
            Pool::hash_with(seed, &Pool::shape(nodes, elements, members, shapes, known))
        };
        table.reserve(nodes.len(), hash);
        for at in 0..nodes.len() {
            let id = Id(at as u32);
            table.insert_unique(hash(&id), id, hash);
        }
        self.indexed = true;
    }

    fn intern(&mut self, candidate: Candidate) -> Done<Id> {
        self.index();
        let hash = self.hash_of(&candidate);
        if let Some(&known) = self.table.find(hash, |&known| self.same(known, &candidate)) {
            return Ok(known);
        }
        let Ok(id) = u32::try_from(self.nodes.len()) else {
            return error("The overlays hold more distinct values than ids");
        };
        let node = match candidate {
            Candidate::Scalar(node) => node,
            Candidate::Array(Elements::One(element) | Elements::Many(&[element])) => {
                Node::One(element.0)
            }
            Candidate::Array(elements) => {
                let start = offset(self.elements.len())?;
                self.elements.extend(elements.iter());
                Node::Array(start, elements.len() as u32)
            }
            Candidate::Object(members) => {
                let shape = self.shapes.intern(members.iter().map(|(name, _)| name))?;
                let start = offset(self.members.len())?;
                self.members
                    .extend(members.iter().map(|(_, member)| member));
                Node::Object(start, shape)
            }
        };
        self.nodes.push(node);
        let id = Id(id);
        let Pool {
            table,
            nodes,
            elements,
            members,
            shapes,
            seed,
            ..
        } = self;
        let rehash = |&known: &Id| {
            let shape = Pool::shape(nodes, elements, members, shapes, known);
            Pool::hash_with(seed, &shape)
        };
        table.insert_unique(hash, id, rehash);
        Ok(id)
    }

    fn shape<'a>(
        nodes: &Nodes,
        elements: &'a [Id],
        members: &'a [Id],
        shapes: &'a Shapes,
        known: Id,
    ) -> Candidate<'a> {
        Pool::held(nodes.get(known.index()), elements, members, shapes)
    }

    fn held<'a>(
        node: Node,
        elements: &'a [Id],
        members: &'a [Id],
        shapes: &'a Shapes,
    ) -> Candidate<'a> {
        match node {
            Node::One(element) => Candidate::Array(Elements::One(Id(element))),
            Node::Array(start, count) => Candidate::Array(Elements::Many(
                &elements[start as usize..(start + count) as usize],
            )),
            Node::Object(start, shape) => {
                let names = shapes.get(shape);
                Candidate::Object(Members(Form::Columns {
                    names,
                    ids: &members[start as usize..start as usize + names.len()],
                }))
            }
            node => Candidate::Scalar(node),
        }
    }

    fn hash_with(seed: &RandomState, candidate: &Candidate) -> u64 {
        let mut hasher = seed.build_hasher();
        match candidate {
            Candidate::Scalar(node) => node.hash(&mut hasher),
            Candidate::Array(elements) => {
                0xa0u8.hash(&mut hasher);
                elements.hash(&mut hasher);
            }
            Candidate::Object(members) => {
                0x0bu8.hash(&mut hasher);
                members.hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    pub fn null(&mut self) -> Done<Id> {
        self.intern(Candidate::Scalar(Node::Null))
    }

    pub fn boolean(&mut self, value: bool) -> Done<Id> {
        self.intern(Candidate::Scalar(if value {
            Node::True
        } else {
            Node::False
        }))
    }

    pub fn number(&mut self, value: f64) -> Done<Id> {
        self.intern(Candidate::Scalar(number_node(value)?))
    }

    pub fn text(&mut self, value: &str) -> Done<Id> {
        let symbol = self.strings.intern(value)?;
        self.intern(Candidate::Scalar(Node::Text(symbol)))
    }

    pub fn array(&mut self, elements: &[Id]) -> Done<Id> {
        self.intern(Candidate::Array(Elements::Many(elements)))
    }

    /// Members with distinct names, in any order.
    pub fn object(&mut self, mut members: Vec<(Symbol, Id)>) -> Done<Id> {
        let strings = &self.strings;
        members
            .sort_by(|(x, _), (y, _)| compare_code_units(strings.resolve(*x), strings.resolve(*y)));
        self.intern(Candidate::Object(Members::pairs(&members)))
    }

    /// The id of a value held, without holding it.
    pub fn find(&mut self, value: &serde_json::Value) -> Option<Id> {
        self.index();
        self.found(value)
    }

    // Needs the index.
    fn found_candidate(&self, candidate: &Candidate) -> Option<Id> {
        self.table
            .find(self.hash_of(candidate), |&known| {
                self.same(known, candidate)
            })
            .copied()
    }

    fn found(&self, value: &serde_json::Value) -> Option<Id> {
        use serde_json::Value;
        let candidate_id = |candidate: Candidate| self.found_candidate(&candidate);
        match value {
            Value::Null => candidate_id(Candidate::Scalar(Node::Null)),
            Value::Bool(flag) => candidate_id(Candidate::Scalar(if *flag {
                Node::True
            } else {
                Node::False
            })),
            Value::Number(written) => {
                let value = written.as_f64()?;
                let value = if value == 0.0 { 0.0 } else { value };
                candidate_id(Candidate::Scalar(Node::Number(value.to_bits())))
            }
            Value::String(text) => {
                candidate_id(Candidate::Scalar(Node::Text(self.strings.get(text)?)))
            }
            Value::Array(elements) => {
                let ids = elements
                    .iter()
                    .map(|element| self.found(element))
                    .collect::<Option<Vec<_>>>()?;
                candidate_id(Candidate::Array(Elements::Many(&ids)))
            }
            Value::Object(members) => {
                let mut ids = members
                    .iter()
                    .map(|(name, member)| Some((self.strings.get(name)?, self.found(member)?)))
                    .collect::<Option<Vec<_>>>()?;
                ids.sort_by(|(x, _), (y, _)| {
                    compare_code_units(self.strings.resolve(*x), self.strings.resolve(*y))
                });
                candidate_id(Candidate::Object(Members::pairs(&ids)))
            }
        }
    }

    pub fn add(&mut self, value: &serde_json::Value) -> Done<Id> {
        use serde_json::Value;
        match value {
            Value::Null => self.null(),
            Value::Bool(flag) => self.boolean(*flag),
            Value::Number(written) => match written.as_f64() {
                Some(value) => self.number(value),
                None => error("A number beyond binary64's range is not I-JSON"),
            },
            Value::String(text) => self.text(text),
            Value::Array(elements) => {
                let ids = elements
                    .iter()
                    .map(|element| self.add(element))
                    .collect::<Done<Vec<_>>>()?;
                self.array(&ids)
            }
            Value::Object(members) => {
                let mut ids = Vec::with_capacity(members.len());
                for (name, member) in members {
                    let name = self.strings.intern(name)?;
                    ids.push((name, self.add(member)?));
                }
                self.object(ids)
            }
        }
    }

    /// A value of another pool, held here.
    pub fn copy(&mut self, from: &Pool, id: Id) -> Done<Id> {
        match from.view(id) {
            View::Null => self.null(),
            View::Absent => self.absent(),
            View::Bool(flag) => self.boolean(flag),
            View::Number(value) => self.number(value),
            View::Text(text) => self.text(text),
            View::Array(elements) => {
                let ids = elements
                    .iter()
                    .map(|element| self.copy(from, element))
                    .collect::<Done<Vec<_>>>()?;
                self.array(&ids)
            }
            View::Object(members) => {
                let mut ids = Vec::with_capacity(members.len());
                for (name, member) in members.iter() {
                    let name = self.strings.intern(from.name(name))?;
                    ids.push((name, self.copy(from, member)?));
                }
                self.object(ids)
            }
        }
    }

    pub fn json(&self, id: Id) -> serde_json::Value {
        use serde_json::Value;
        match self.view(id) {
            View::Null | View::Absent => Value::Null,
            View::Bool(flag) => Value::Bool(flag),
            View::Number(value) => {
                if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
                    Value::Number((value as i64).into())
                } else {
                    Value::Number(
                        serde_json::Number::from_f64(value).expect("a pool holds finite numbers"),
                    )
                }
            }
            View::Text(text) => Value::String(text.to_string()),
            View::Array(elements) => {
                Value::Array(elements.iter().map(|element| self.json(element)).collect())
            }
            View::Object(members) => Value::Object(
                self.present(members)
                    .map(|(name, member)| (self.name(name).to_string(), self.json(member)))
                    .collect(),
            ),
        }
    }

    /// Its canonical JSON (§6).
    pub fn canonical(&self, id: Id) -> String {
        Values::canonical(self, id)
    }

    pub fn write(&self, id: Id, out: &mut String) {
        Values::write(self, id, out)
    }

    /// How deep a value nests (§3's depth, a scalar at 0).
    pub fn depth(&self, id: Id) -> usize {
        match self.view(id) {
            View::Array(elements) => {
                1 + elements
                    .iter()
                    .map(|each| self.depth(each))
                    .max()
                    .unwrap_or(0)
            }
            View::Object(members) => {
                1 + members
                    .iter()
                    .map(|(_, each)| self.depth(each))
                    .max()
                    .unwrap_or(0)
            }
            _ => 0,
        }
    }

    /// What a value counts as read (§8 Size as read): one, plus its members'.
    pub fn counted(&self, id: Id) -> u64 {
        match self.view(id) {
            View::Array(elements) => {
                1 + elements.iter().map(|each| self.counted(each)).sum::<u64>()
            }
            View::Object(members) => {
                1 + members
                    .iter()
                    .map(|(_, each)| self.counted(each))
                    .sum::<u64>()
            }
            _ => 1,
        }
    }

    pub fn member(&self, id: Id, name: Symbol) -> Option<Id> {
        Values::member(self, id, name)
    }

    pub fn as_text(&self, id: Id) -> Option<&str> {
        match self.view(id) {
            View::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_number(&self, id: Id) -> Option<f64> {
        match self.view(id) {
            View::Number(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_array(&self, id: Id) -> Option<Elements<'_>> {
        match self.nodes.get(id.index()) {
            Node::One(element) => Some(Elements::One(Id(element))),
            Node::Array(start, count) => Some(Elements::Many(
                &self.elements[start as usize..(start + count) as usize],
            )),
            _ => None,
        }
    }

    pub fn as_position(&self, id: Id) -> Option<u64> {
        self.as_number(id).and_then(position)
    }

    pub fn mark(&self) -> PoolMark {
        PoolMark {
            nodes: self.nodes.mark(),
            elements: self.elements.len(),
            members: self.members.len(),
            shapes: self.shapes.len(),
            strings: self.strings.count(),
        }
    }

    /// Drops every value interned since `mark`; their ids are free again.
    pub fn truncate(&mut self, mark: PoolMark) {
        let Pool {
            table,
            nodes,
            elements,
            members,
            shapes,
            seed,
            indexed,
            ..
        } = self;
        if *indexed {
            for id in (mark.nodes.packed..nodes.len()).map(|at| Id(at as u32)) {
                let shape = Pool::shape(nodes, elements, members, shapes, id);
                let hash = Pool::hash_with(seed, &shape);
                if let Ok(entry) = table.find_entry(hash, |&known| known == id) {
                    entry.remove();
                }
            }
        }
        nodes.truncate(mark.nodes);
        elements.truncate(mark.elements);
        members.truncate(mark.members);
        shapes.truncate(mark.shapes);
        self.strings.truncate(mark.strings);
        self.edition = edition();
        if self
            .absent
            .is_some_and(|absent| absent.index() >= mark.nodes.packed)
        {
            self.absent = None;
        }
    }

    pub fn shrink_to_fit(&mut self) {
        self.nodes.shrink_to_fit();
        self.elements.shrink_to_fit();
        self.members.shrink_to_fit();
        self.strings.shrink_to_fit();
    }

    /// Keeps the values `roots` hold and drops the rest, in place, its index
    /// with them.
    pub fn retain(&mut self, roots: impl IntoIterator<Item = Id>) -> Retained {
        self.drop_index();
        let mut kept = vec![false; self.nodes.len()];
        for root in roots {
            kept[root.index()] = true;
        }
        let mut names = vec![false; self.strings.count() + 1];
        // A value holds only values interned before it.
        for at in (0..self.nodes.len()).rev() {
            if !kept[at] {
                continue;
            }
            match self.nodes.get(at) {
                Node::Text(symbol) => names[symbol.first_seen() as usize] = true,
                Node::One(element) => kept[element as usize] = true,
                Node::Array(start, count) => {
                    for element in &self.elements[start as usize..(start + count) as usize] {
                        kept[element.index()] = true;
                    }
                }
                Node::Object(start, shape) => {
                    let shape = self.shapes.get(shape);
                    for name in shape {
                        names[name.first_seen() as usize] = true;
                    }
                    for member in &self.members[start as usize..start as usize + shape.len()] {
                        kept[member.index()] = true;
                    }
                }
                _ => {}
            }
        }
        let names = self.strings.retain(&names);
        let name = |symbol: Symbol| {
            names[symbol.first_seen() as usize].expect("a kept value's names are kept")
        };
        let mut ids = vec![0; self.nodes.len()];
        let (mut elements, mut members) = (0, 0);
        let old_shapes = std::mem::take(&mut self.shapes);
        let mut shaped: Vec<Option<u32>> = vec![None; old_shapes.len()];
        let (all_elements, all_members, shapes) =
            (&mut self.elements, &mut self.members, &mut self.shapes);
        self.nodes.retain(&kept, |at, new, node| {
            ids[at] = new as u32;
            match node {
                Node::Text(symbol) => Node::Text(name(symbol)),
                Node::One(element) => Node::One(ids[element as usize]),
                Node::Array(start, count) => {
                    let from = start as usize;
                    for k in 0..count as usize {
                        all_elements[elements + k] = Id(ids[all_elements[from + k].index()]);
                    }
                    elements += count as usize;
                    Node::Array((elements - count as usize) as u32, count)
                }
                Node::Object(start, shape) => {
                    let names = old_shapes.get(shape);
                    let from = start as usize;
                    for k in 0..names.len() {
                        all_members[members + k] = Id(ids[all_members[from + k].index()]);
                    }
                    members += names.len();
                    let kept_shape = *shaped[shape as usize].get_or_insert_with(|| {
                        let renamed: Vec<Symbol> = names.iter().map(|&each| name(each)).collect();
                        shapes
                            .intern(renamed)
                            .expect("as many shapes as were held fit")
                    });
                    Node::Object((members - names.len()) as u32, kept_shape)
                }
                node => node,
            }
        });
        self.elements.truncate(elements);
        self.members.truncate(members);
        self.elements.shrink_to_fit();
        self.members.shrink_to_fit();
        self.absent = self
            .absent
            .filter(|absent| kept[absent.index()])
            .map(|absent| Id(ids[absent.index()]));
        Retained { kept, ids }
    }

    /// The value `text` holds, or why it is no JSON.
    pub fn parse(&mut self, text: &str) -> Done<Result<Id, String>> {
        let mut deserializer = serde_json::Deserializer::from_str(text);
        let mut failed = None;
        let read = ValueSeed {
            pool: self,
            failed: &mut failed,
            keep: None,
        }
        .deserialize(&mut deserializer)
        .and_then(|id| deserializer.end().map(|()| id));
        if let Some(fail) = failed {
            return Err(fail);
        }
        Ok(read.map_err(|problem| problem.to_string()))
    }

    /// With `keep`, an object holds those of its own members alone.
    pub(crate) fn seed<'p>(
        &'p mut self,
        failed: &'p mut Option<crate::work::Fail>,
        keep: Option<&'p [&'p str]>,
    ) -> ValueSeed<'p> {
        ValueSeed {
            pool: self,
            failed,
            keep,
        }
    }
}

fn number_node(value: f64) -> Done<Node> {
    if !value.is_finite() {
        return error("A number beyond binary64's range is not I-JSON");
    }
    Ok(Node::Number(
        if value == 0.0 { 0.0 } else { value }.to_bits(),
    ))
}

fn offset(len: usize) -> Done<u32> {
    u32::try_from(len).or_else(|_| error("The overlays hold more values than offsets reach"))
}

/// A non-negative integer of any size, one past `u64::MAX` as `u64::MAX`,
/// which no record has.
pub fn position(value: f64) -> Option<u64> {
    (value >= 0.0 && value.is_finite() && value.fract() == 0.0).then_some(value as u64)
}

/// A string as `JSON.stringify` writes it.
pub fn write_string(text: &str, out: &mut String) {
    out.reserve(text.len() + 2);
    out.push('"');
    let bytes = text.as_bytes();
    let mut clean = 0;
    while let Some(skip) = bytes[clean..]
        .iter()
        .position(|&byte| byte < 0x20 || byte == b'"' || byte == b'\\')
    {
        let at = clean + skip;
        out.push_str(&text[clean..at]);
        clean = at + 1;
        match bytes[at] {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x08 => out.push_str("\\b"),
            0x0c => out.push_str("\\f"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            byte => out.push_str(&format!("\\u{byte:04x}")),
        }
    }
    out.push_str(&text[clean..]);
    out.push('"');
}

/// Whether canonical texts come in strictly ascending code-unit order, as
/// sorted values without repeats do.
#[derive(Default)]
pub struct Ascending(Option<String>);

impl Ascending {
    pub fn next(&mut self, pool: &Pool, value: Id) -> bool {
        let text = pool.canonical(value);
        let ascends = self
            .0
            .as_deref()
            .is_none_or(|last| compare_code_units(last, &text).is_lt());
        self.0 = Some(text);
        ascends
    }
}

pub fn json_string(text: &str) -> String {
    let mut out = String::new();
    write_string(text, &mut out);
    out
}

/// Reads one JSON value into a pool; a pool refusal is kept in `failed`.
pub(crate) struct ValueSeed<'p> {
    pool: &'p mut Pool,
    failed: &'p mut Option<crate::work::Fail>,
    keep: Option<&'p [&'p str]>,
}

impl ValueSeed<'_> {
    fn kept<E: serde::de::Error>(&mut self, done: Done<Id>) -> Result<Id, E> {
        done.map_err(|fail| {
            *self.failed = Some(fail);
            E::custom("the pool refused a value")
        })
    }
}

impl<'de> DeserializeSeed<'de> for ValueSeed<'_> {
    type Value = Id;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Id, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ValueSeed<'_> {
    type Value = Id;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E: serde::de::Error>(mut self, value: bool) -> Result<Id, E> {
        let done = self.pool.boolean(value);
        self.kept(done)
    }

    fn visit_i64<E: serde::de::Error>(mut self, value: i64) -> Result<Id, E> {
        let done = self.pool.number(value as f64);
        self.kept(done)
    }

    fn visit_u64<E: serde::de::Error>(mut self, value: u64) -> Result<Id, E> {
        let done = self.pool.number(value as f64);
        self.kept(done)
    }

    fn visit_f64<E: serde::de::Error>(mut self, value: f64) -> Result<Id, E> {
        let done = self.pool.number(value);
        self.kept(done)
    }

    fn visit_str<E: serde::de::Error>(mut self, value: &str) -> Result<Id, E> {
        let done = self.pool.text(value);
        self.kept(done)
    }

    fn visit_unit<E: serde::de::Error>(mut self) -> Result<Id, E> {
        let done = self.pool.null();
        self.kept(done)
    }

    fn visit_seq<A: SeqAccess<'de>>(mut self, mut seq: A) -> Result<Id, A::Error> {
        let mut elements = Vec::new();
        while let Some(element) = seq.next_element_seed(ValueSeed {
            pool: self.pool,
            failed: self.failed,
            keep: None,
        })? {
            elements.push(element);
        }
        let done = self.pool.array(&elements);
        self.kept(done)
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut map: A) -> Result<Id, A::Error> {
        let mut members = Vec::new();
        while let Some(name) = map.next_key::<std::borrow::Cow<'de, str>>()? {
            if self.keep.is_some_and(|keep| !keep.contains(&name.as_ref())) {
                map.next_value::<serde::de::IgnoredAny>()?;
                continue;
            }
            let done = self.pool.symbol(&name);
            let name = done.map_err(|fail| {
                *self.failed = Some(fail);
                serde::de::Error::custom("the pool refused a name")
            })?;
            let member = map.next_value_seed(ValueSeed {
                pool: self.pool,
                failed: self.failed,
                keep: None,
            })?;
            members.push((name, member));
        }
        let done = self.pool.object(members);
        self.kept(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_each_node_and_reads_it_back() {
        let numbers = [
            0.0,
            1.0,
            4294967295.0,
            4294967296.0,
            -1.0,
            0.5,
            1e300,
            -1e-300,
        ];
        let long = 1 << COUNT;
        let nodes = [Node::Null, Node::False, Node::True, Node::Absent]
            .into_iter()
            .chain(numbers.map(|number: f64| Node::Number(number.to_bits())))
            .chain([
                Node::Text(Symbol::from_first_seen(u32::MAX)),
                Node::Array(u32::MAX, long - 1),
                Node::One(u32::MAX),
                Node::Object(7, 0),
                Node::Array(3, long),
                Node::Object(u32::MAX, u32::MAX),
            ]);
        let mut packed = Nodes::default();
        let nodes: Vec<Node> = nodes.collect();
        for &node in &nodes {
            packed.push(node);
        }
        let beside = numbers
            .iter()
            .filter(|number| number.to_bits() & 7 != 0)
            .count();
        assert!(beside > 0);
        assert_eq!((packed.numbers.len(), packed.spans.len()), (beside, 2));
        for (at, &node) in nodes.iter().enumerate() {
            assert_eq!(packed.get(at), node);
        }
        let kept: Vec<bool> = (0..nodes.len()).map(|at| at % 2 == 1).collect();
        packed.retain(&kept, |_, _, node| node);
        let odd: Vec<&Node> = nodes.iter().skip(1).step_by(2).collect();
        assert_eq!(packed.len(), odd.len());
        for (at, &&node) in odd.iter().enumerate() {
            assert_eq!(packed.get(at), node);
        }
    }

    #[test]
    fn holds_numbers_by_value_whether_or_not_naturals() {
        let mut pool = Pool::default();
        let text = r#"[0,-0,1,4294967295,4294967296,-1,0.5,1e300]"#;
        let id = pool.parse(text).expect("held").expect("JSON");
        assert_eq!(
            pool.canonical(id),
            r#"[0,0,1,4294967295,4294967296,-1,0.5,1e+300]"#
        );
        assert_eq!(
            pool.number(4294967296.0).expect("held"),
            pool.parse("4294967296").expect("held").expect("JSON")
        );
        let mark = pool.mark();
        let dropped = pool.number(2.5).expect("held");
        pool.truncate(mark);
        assert_eq!(pool.find(&serde_json::json!(2.5)), None);
        assert_eq!(pool.number(2.5).expect("held"), dropped);
        assert_eq!(pool.as_number(dropped), Some(2.5));
    }

    #[test]
    fn holds_lists_of_one_and_objects_of_one_shape_as_any_other() {
        let mut pool = Pool::default();
        let parse = |pool: &mut Pool, text: &str| pool.parse(text).expect("held").expect("JSON");
        let all = parse(
            &mut pool,
            r#"[[{"file":"a","start":1}],[{"start":2,"file":"b"}],[[1]],{},[{"file":"a","start":1}]]"#,
        );
        assert_eq!(
            pool.canonical(all),
            r#"[[{"file":"a","start":1}],[{"file":"b","start":2}],[[1]],{},[{"file":"a","start":1}]]"#
        );
        let listed = pool.as_array(all).expect("a list").to_vec();
        assert_eq!(listed[0], listed[4]);
        assert_eq!(
            pool.find(&serde_json::json!([{"file": "b", "start": 2}])),
            Some(listed[1])
        );
        assert_eq!(pool.as_array(listed[2]).map(Elements::len), Some(1));
        assert_eq!(pool.shapes.len(), 2);
        let mark = pool.mark();
        parse(&mut pool, r#"{"z":[3]}"#);
        pool.truncate(mark);
        assert_eq!(pool.find(&serde_json::json!({"z": [3]})), None);
        assert_eq!(pool.shapes.len(), 2);
        let retained = pool.retain([listed[1]]);
        let kept = retained.id(listed[1]).expect("kept");
        assert_eq!(pool.canonical(kept), r#"[{"file":"b","start":2}]"#);
        assert_eq!(pool.shapes.len(), 1);
        assert_eq!(
            pool.find(&serde_json::json!([{"file": "b", "start": 2}])),
            Some(kept)
        );
    }

    #[test]
    fn keeps_only_the_values_it_is_given_and_what_they_hold() {
        let mut pool = Pool::default();
        let parse = |pool: &mut Pool, text: &str| pool.parse(text).expect("held").expect("JSON");
        let dropped = parse(&mut pool, r#"{"gone":["y",[2]],"a":7}"#);
        let kept = parse(&mut pool, r#"{"a":[1,"x"],"b":{"a":[1,"x"]}}"#);
        let late = parse(&mut pool, r#"["z",1]"#);
        let absent = pool.absent().expect("an absent value");
        let before = (pool.len(), pool.strings.count());
        let retained = pool.retain([late, kept, late]);
        assert_eq!(retained.id(dropped), None);
        assert_eq!(retained.id(absent), None);
        assert!(!pool.is_absent(retained.id(late).expect("kept")));
        assert!(pool.len() < before.0 && pool.strings.count() < before.1);
        let (kept, late) = (
            retained.id(kept).expect("kept"),
            retained.id(late).expect("kept"),
        );
        assert_eq!(pool.canonical(kept), r#"{"a":[1,"x"],"b":{"a":[1,"x"]}}"#);
        assert_eq!(pool.canonical(late), r#"["z",1]"#);
        assert_eq!(
            pool.find(&serde_json::json!({"gone":["y",[2]],"a":7})),
            None
        );
        assert_eq!(pool.find(&serde_json::json!("y")), None);
        assert_eq!(pool.find(&serde_json::json!(["z", 1])), Some(late));
        assert_eq!(parse(&mut pool, r#"{"b":{"a":[1,"x"]},"a":[1,"x"]}"#), kept);
        let again = parse(&mut pool, r#"{"gone":["y",[2]],"a":7}"#);
        assert_eq!(pool.canonical(again), r#"{"a":7,"gone":["y",[2]]}"#);
    }

    #[test]
    fn drops_what_it_interned_since_a_mark() {
        let mut pool = Pool::default();
        let parse = |pool: &mut Pool, text: &str| pool.parse(text).expect("held").expect("JSON");
        let kept = parse(&mut pool, r#"{"a":[1,"x"]}"#);
        let mark = pool.mark();
        let dropped = parse(&mut pool, r#"{"b":["y",[2]]}"#);
        pool.absent().expect("an absent value");
        pool.truncate(mark);
        let value = |text: &str| serde_json::from_str(text).expect("JSON");
        assert_eq!(pool.find(&value(r#"{"a":[1,"x"]}"#)), Some(kept));
        assert_eq!(pool.find(&value(r#"{"b":["y",[2]]}"#)), None);
        assert_eq!(pool.find(&value(r#""y""#)), None);
        assert!(!pool.is_absent(dropped));
        assert_eq!(parse(&mut pool, r#"{"b":["y",[2]]}"#), dropped);
        assert_eq!(parse(&mut pool, r#"{"a":[1,"x"]}"#), kept);
    }

    #[test]
    fn finds_and_holds_values_once_after_dropping_its_index() {
        let mut pool = Pool::default();
        let parse = |pool: &mut Pool, text: &str| pool.parse(text).expect("held").expect("JSON");
        let kept = parse(&mut pool, r#"{"a":[1,"x"]}"#);
        pool.drop_index();
        assert_eq!(pool.find(&serde_json::json!({"a":[1,"x"]})), Some(kept));
        pool.drop_index();
        let mark = pool.mark();
        let dropped = parse(&mut pool, r#"["y"]"#);
        pool.drop_index();
        pool.truncate(mark);
        assert_eq!(pool.find(&serde_json::json!(["y"])), None);
        assert_eq!(parse(&mut pool, r#"{"a":[1,"x"]}"#), kept);
        assert_eq!(parse(&mut pool, r#"["y"]"#), dropped);
    }

    #[test]
    fn holds_equal_values_once_whatever_their_member_order() {
        let mut pool = Pool::default();
        let a = pool
            .parse(r#"{"b":[1,-0,"x"],"a":{"c":null}}"#)
            .expect("held")
            .expect("JSON");
        let b = pool
            .parse(r#"{"a":{"c":null},"b":[1,0,"x"]}"#)
            .expect("held")
            .expect("JSON");
        assert_eq!(a, b);
        assert_eq!(pool.canonical(a), r#"{"a":{"c":null},"b":[1,0,"x"]}"#);
        let other = pool
            .parse(r#"{"a":{"c":null},"b":[1,0,"y"]}"#)
            .expect("held")
            .expect("JSON");
        assert_ne!(a, other);
        assert_eq!(
            pool.find(&serde_json::json!({"b":[1,0,"x"],"a":{"c":null}})),
            Some(a)
        );
        assert_eq!(pool.find(&serde_json::json!({"b":[1,0,"z"]})), None);
    }

    #[test]
    fn escapes_as_json_stringify_does() {
        let mut pool = Pool::default();
        let escaped = pool.text("a\u{1}\"").expect("text");
        assert_eq!(pool.canonical(escaped), r#""a\u0001\"""#);
    }
}
