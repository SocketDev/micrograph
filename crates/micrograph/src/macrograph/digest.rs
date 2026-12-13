use sha2::{Digest as _, Sha256};

use crate::macrograph::layout::{Shape, Tree};
use crate::overlay::error::Read;
use crate::overlay::json::write_string;
use crate::util::js::compare_code_units;
use crate::work::error;

const FLUSH: usize = 1 << 16;

/// The lists whose elements a macrograph's digest hashes as objects of
/// their own, so a reader hashes each as it ends, whatever order its
/// members come in.
const HASHED_LISTS: [&str; 4] = ["producers", "workspaces", "members", "dependencyGroups"];

// The first byte of what each kind of hash hashes, so no two kinds hash alike.
const TEXT: u8 = 0;
const OBJECT: u8 = 1;
const LIST: u8 = 2;

pub type Hash = [u8; 32];

/// The SHA-256 of text written to it, a piece at a time.
pub struct Digest {
    hasher: Sha256,
    pending: String,
}

impl Default for Digest {
    fn default() -> Self {
        Digest {
            hasher: Sha256::new(),
            pending: String::new(),
        }
    }
}

impl Digest {
    /// Of a member's canonical JSON (§6).
    pub fn text() -> Self {
        let mut digest = Digest::default();
        digest.hasher.update([TEXT]);
        digest
    }

    /// Where to write; what is written goes to the hasher as it grows.
    pub fn out(&mut self) -> &mut String {
        if self.pending.len() >= FLUSH {
            self.hasher.update(self.pending.as_bytes());
            self.pending.clear();
        }
        &mut self.pending
    }

    pub fn finish(mut self) -> Hash {
        self.hasher.update(self.pending.as_bytes());
        self.hasher.finalize().into()
    }
}

/// The hash of a list of hashed objects, each added as it ends.
pub struct ListHash(Sha256);

impl Default for ListHash {
    fn default() -> Self {
        let mut hasher = Sha256::new();
        hasher.update([LIST]);
        ListHash(hasher)
    }
}

impl ListHash {
    pub fn add(&mut self, element: &Hash) {
        self.0.update(element);
    }

    pub fn finish(self) -> Hash {
        self.0.finalize().into()
    }
}

pub fn text_hash(text: &str) -> Hash {
    let mut hasher = Sha256::new();
    hasher.update([TEXT]);
    hasher.update(text.as_bytes());
    hasher.finalize().into()
}

/// The hash of an object whose members are hashed apart: each member's
/// name as canonical JSON, then its hash, in code-unit order of the names.
pub fn object_hash<N: AsRef<str>>(members: &mut [(N, Hash)]) -> Hash {
    members.sort_by(|(x, _), (y, _)| compare_code_units(x.as_ref(), y.as_ref()));
    let mut hasher = Sha256::new();
    hasher.update([OBJECT]);
    let mut name = String::new();
    for (member, hash) in members.iter() {
        name.clear();
        write_string(member.as_ref(), &mut name);
        hasher.update(name.as_bytes());
        hasher.update(hash);
    }
    hasher.finalize().into()
}

/// What §3a's canonical check compares: the digest, `HASHED_LISTS` hashed element by element.
pub fn macrograph_digest<T: Tree>(tree: &mut T, root: &T::Part) -> Read<Hash> {
    let Shape::Object(len) = tree.shape(root, false)? else {
        return Ok(error("A macrograph is an object")?);
    };
    let mut members = Vec::with_capacity(len);
    for at in 0..len {
        let (name, member) = tree.member(root, false, at)?;
        let Some(name) = name else {
            return Ok(error("An object's member has no name")?);
        };
        let name = tree.name(&name).to_string();
        let hash = if HASHED_LISTS.contains(&name.as_str()) {
            let Shape::List(len) = tree.shape(&member, false)? else {
                return Ok(error(format!("{name} is no list"))?);
            };
            let mut list = ListHash::default();
            for element in 0..len {
                let (_, element) = tree.member(&member, false, element)?;
                list.add(&macrograph_digest(tree, &element)?);
            }
            list.finish()
        } else {
            let mut digest = Digest::text();
            canonical(tree, &member, &mut digest)?;
            digest.finish()
        };
        members.push((name, hash));
    }
    Ok(object_hash(&mut members))
}

/// Writes `part` as canonical JSON (§6): no space, each object's members in
/// code-unit order of their names.
pub fn canonical<T: Tree>(tree: &mut T, part: &T::Part, digest: &mut Digest) -> Read<()> {
    if tree.canonical(part, digest.out()) {
        return Ok(());
    }
    match tree.shape(part, false)? {
        Shape::Scalar => tree.scalar(part, digest.out()),
        Shape::List(len) => {
            digest.out().push('[');
            for at in 0..len {
                if at > 0 {
                    digest.out().push(',');
                }
                let (_, member) = tree.member(part, false, at)?;
                canonical(tree, &member, digest)?;
            }
            digest.out().push(']');
        }
        Shape::Object(len) => {
            let mut members = Vec::with_capacity(len);
            for at in 0..len {
                let (name, member) = tree.member(part, false, at)?;
                let name = name.expect("an object's members have names");
                members.push((name, member));
            }
            members.sort_by(|(x, _), (y, _)| compare_code_units(tree.name(x), tree.name(y)));
            digest.out().push('{');
            for (at, (name, member)) in members.iter().enumerate() {
                if at > 0 {
                    digest.out().push(',');
                }
                write_string(tree.name(name), digest.out());
                digest.out().push(':');
                canonical(tree, member, digest)?;
            }
            digest.out().push('}');
        }
    }
    Ok(())
}
