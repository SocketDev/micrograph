use sha2::{Digest as _, Sha256};

use crate::macrograph::layout::{Shape, Tree};
use crate::overlay::error::Read;
use crate::overlay::json::write_string;
use crate::util::js::compare_code_units;

const FLUSH: usize = 1 << 16;

/// The SHA-256 of canonical JSON (§6) written to it, a piece at a time.
pub struct Digest {
    hasher: Sha256,
    pending: String,
}

impl Default for Digest {
    fn default() -> Self {
        Digest {
            hasher: Sha256::new(),
            pending: String::with_capacity(FLUSH),
        }
    }
}

impl Digest {
    /// Where to write; what is written goes to the hasher as it grows.
    pub fn out(&mut self) -> &mut String {
        if self.pending.len() >= FLUSH {
            self.hasher.update(self.pending.as_bytes());
            self.pending.clear();
        }
        &mut self.pending
    }

    pub fn finish(mut self) -> [u8; 32] {
        self.hasher.update(self.pending.as_bytes());
        self.hasher.finalize().into()
    }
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
