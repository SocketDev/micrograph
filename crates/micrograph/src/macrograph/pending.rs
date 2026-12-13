use crate::macrograph::digest::{Digest, Hash, ListHash, object_hash, text_hash};
use crate::macrograph::values::object_text;
use crate::overlay::json::write_string;
use crate::util::js::compare_code_units;

/// A value of a macrograph member as canonical JSON, or, where it holds
/// values read before the declarations, what writes it once they are read.
pub enum Flat {
    Text(String),
    // An object of overlays: a name's text, or the number of a late value's.
    Values(Vec<(String, Value)>),
    // Members in code-unit order of their names; `vanishing` drops it when none of its values are written.
    Object(Vec<(&'static str, Flat)>, bool),
}

pub enum Value {
    Text(String),
    Late(usize),
    // A namespace's members, in code-unit order of their names.
    Namespace(Vec<(String, Value)>),
}

impl Value {
    // Its text, the late values' texts `late` gives; empty where it is not written.
    fn text<'v>(&'v self, late: &'v [String]) -> std::borrow::Cow<'v, str> {
        match self {
            Value::Text(text) => text.into(),
            Value::Late(at) => late[*at].as_str().into(),
            Value::Namespace(members) => {
                let mut text = String::new();
                write_present(members, late, &mut text);
                text.into()
            }
        }
    }
}

// Writes the members that are written, as an object; false where none is.
fn write_present(members: &[(String, Value)], late: &[String], out: &mut String) -> bool {
    let present: Vec<(&str, std::borrow::Cow<str>)> = members
        .iter()
        .map(|(name, value)| (name.as_str(), value.text(late)))
        .filter(|(_, text)| !text.is_empty())
        .collect();
    if present.is_empty() {
        return false;
    }
    object_text(present.iter().map(|(name, text)| (*name, &**text)), out);
    true
}

impl Flat {
    /// Overlays or claims: their names' texts and late values; none where it has neither.
    pub fn values(mut known: Vec<(String, String)>, late: Vec<(String, Value)>) -> Option<Flat> {
        if late.is_empty() {
            if known.is_empty() {
                return None;
            }
            known.sort_by(|(x, _), (y, _)| compare_code_units(x, y));
            let mut text = String::new();
            object_text(
                known
                    .iter()
                    .map(|(name, text)| (name.as_str(), text.as_str())),
                &mut text,
            );
            return Some(Flat::Text(text));
        }
        let mut members: Vec<(String, Value)> = known
            .into_iter()
            .map(|(name, text)| (name, Value::Text(text)))
            .chain(late)
            .collect();
        members.sort_by(|(x, _), (y, _)| compare_code_units(x, y));
        Some(Flat::Values(members))
    }

    /// An object of `members`, given in code-unit order of their names.
    pub fn object(members: Vec<(&'static str, Flat)>) -> Flat {
        Flat::Object(members, false).settled()
    }

    /// An entry of a list of values, `named` besides its overlays and
    /// claims; none where it has neither.
    pub fn entry(
        named: (&'static str, Flat),
        [overlays, claims]: [Option<Flat>; 2],
    ) -> Option<Flat> {
        if overlays.is_none() && claims.is_none() {
            return None;
        }
        let known =
            matches!(overlays, Some(Flat::Text(_))) || matches!(claims, Some(Flat::Text(_)));
        let mut members = Vec::with_capacity(3);
        members.extend(claims.map(|claims| ("claims", claims)));
        members.push(named);
        members.extend(overlays.map(|overlays| ("overlays", overlays)));
        members.sort_by(|(x, _), (y, _)| compare_code_units(x, y));
        Some(Flat::Object(members, !known).settled())
    }

    fn settled(self) -> Flat {
        let Flat::Object(members, _) = &self else {
            return self;
        };
        if !members
            .iter()
            .all(|(_, member)| matches!(member, Flat::Text(_)))
        {
            return self;
        }
        let mut text = String::new();
        object_text(
            members.iter().map(|(name, member)| match member {
                Flat::Text(text) => (*name, text.as_str()),
                _ => unreachable!("every member is text"),
            }),
            &mut text,
        );
        Flat::Text(text)
    }

    /// Writes it, the late values' texts `late` gives; false where it is not written.
    pub fn write(&self, late: &[String], out: &mut String) -> bool {
        match self {
            Flat::Text(text) => {
                out.push_str(text);
                true
            }
            Flat::Values(members) => write_present(members, late, out),
            Flat::Object(members, vanishing) => {
                let mut text = String::from("{");
                let (mut first, mut valued) = (true, false);
                for (name, member) in members {
                    let start = text.len();
                    if !first {
                        text.push(',');
                    }
                    write_string(name, &mut text);
                    text.push(':');
                    if member.write(late, &mut text) {
                        first = false;
                        valued |= matches!(*name, "overlays" | "claims");
                    } else {
                        text.truncate(start);
                    }
                }
                if *vanishing && !valued {
                    return false;
                }
                text.push('}');
                out.push_str(&text);
                true
            }
        }
    }
}

/// A list as canonical JSON, those of its elements not written dropped,
/// hashed as it is read until an element holds late values.
#[derive(Default)]
pub struct Entries {
    digest: Option<Digest>,
    tail: Vec<Flat>,
}

impl Entries {
    pub fn add(&mut self, element: Flat) {
        match element {
            Flat::Text(text) if self.tail.is_empty() => self.write(&text),
            element => self.tail.push(element),
        }
    }

    fn write(&mut self, text: &str) {
        let digest = match &mut self.digest {
            Some(digest) => {
                digest.out().push(',');
                digest
            }
            None => {
                let digest = self.digest.insert(Digest::text());
                digest.out().push('[');
                digest
            }
        };
        digest.out().push_str(text);
    }

    pub fn finish(self) -> Option<Slot> {
        if !self.tail.is_empty() {
            return Some(Slot::Entries(self));
        }
        self.close()
    }

    fn close(self) -> Option<Slot> {
        let mut digest = self.digest?;
        digest.out().push(']');
        Some(Slot::Hash(digest.finish()))
    }

    fn settle(mut self, late: &[String]) -> Option<Hash> {
        let mut text = String::new();
        for element in std::mem::take(&mut self.tail) {
            text.clear();
            if element.write(late, &mut text) {
                self.write(&text);
            }
        }
        match self.close()? {
            Slot::Hash(hash) => Some(hash),
            _ => unreachable!("a closed list is hashed"),
        }
    }
}

/// A member of a hashed object: its hash, or what hashes it once late values are read.
pub enum Slot {
    Hash(Hash),
    Flat(Flat),
    Entries(Entries),
    List(Listed),
}

impl Slot {
    pub fn text(flat: Flat) -> Slot {
        match flat {
            Flat::Text(text) => Slot::Hash(text_hash(&text)),
            flat => Slot::Flat(flat),
        }
    }

    fn settle(self, late: &[String]) -> Option<Hash> {
        match self {
            Slot::Hash(hash) => Some(hash),
            Slot::Flat(flat) => {
                let mut text = String::new();
                flat.write(late, &mut text).then(|| text_hash(&text))
            }
            Slot::Entries(entries) => entries.settle(late),
            Slot::List(listed) => Some(listed.settle(late)),
        }
    }
}

/// An object whose members are hashed apart.
#[derive(Default)]
pub struct Hashed(Vec<(&'static str, Slot)>);

impl Hashed {
    pub fn add(&mut self, name: &'static str, slot: Slot) {
        self.0.push((name, slot));
    }

    pub fn text(&mut self, name: &'static str, text: &str) {
        self.add(name, Slot::Hash(text_hash(text)));
    }

    pub fn values(&mut self, [overlays, claims]: [Option<Flat>; 2]) {
        for (name, flat) in [("overlays", overlays), ("claims", claims)] {
            if let Some(flat) = flat {
                self.add(name, Slot::text(flat));
            }
        }
    }

    pub fn finish(self) -> Node {
        if self.0.iter().all(|(_, slot)| matches!(slot, Slot::Hash(_))) {
            let mut members: Vec<(&str, Hash)> = self
                .0
                .into_iter()
                .map(|(name, slot)| match slot {
                    Slot::Hash(hash) => (name, hash),
                    _ => unreachable!("every member is hashed"),
                })
                .collect();
            return Node::Hash(object_hash(&mut members));
        }
        Node::Pending(self)
    }

    fn settle(self, late: &[String]) -> Hash {
        let mut members: Vec<(&str, Hash)> = self
            .0
            .into_iter()
            .filter_map(|(name, slot)| slot.settle(late).map(|hash| (name, hash)))
            .collect();
        object_hash(&mut members)
    }
}

/// A hashed object: its hash, or what hashes it once late values are read.
pub enum Node {
    Hash(Hash),
    Pending(Hashed),
}

impl Node {
    pub fn settle(self, late: &[String]) -> Hash {
        match self {
            Node::Hash(hash) => hash,
            Node::Pending(hashed) => hashed.settle(late),
        }
    }
}

/// A list of hashed objects, hashed as it is read until one holds late values.
#[derive(Default)]
pub struct Listed {
    hash: ListHash,
    tail: Vec<Node>,
}

impl Listed {
    pub fn add(&mut self, node: Node) {
        match node {
            Node::Hash(hash) if self.tail.is_empty() => self.hash.add(&hash),
            node => self.tail.push(node),
        }
    }

    pub fn finish(self) -> Slot {
        if self.tail.is_empty() {
            return Slot::Hash(self.hash.finish());
        }
        Slot::List(self)
    }

    fn settle(mut self, late: &[String]) -> Hash {
        for node in std::mem::take(&mut self.tail) {
            self.hash.add(&node.settle(late));
        }
        self.hash.finish()
    }
}
