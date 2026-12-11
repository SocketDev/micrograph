use std::hash::BuildHasher;
use std::num::NonZeroU32;

use hashbrown::HashTable;
use hashbrown::hash_table::Entry;
use rustc_hash::FxBuildHasher;

use crate::util::bytes::{HeapBytes, exact};
use crate::work::{Done, error};

/// A string's id in one interner.
// No `Ord`: ids follow first sight, and the spec orders strings by their code units.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Symbol(NonZeroU32);

crate::util::bytes::flat!(Symbol);

impl Symbol {
    pub const EMPTY: Symbol = Symbol(NonZeroU32::MIN);

    /// The order the interner first saw strings in.
    pub fn first_seen(self) -> u32 {
        self.0.get()
    }
}

/// Each distinct string once, under an id that compares and hashes as a number.
pub struct Interner {
    text: String,
    /// Symbol `k`'s text is `text[bounds[k - 1]..bounds[k]]`.
    bounds: Vec<u32>,
    ids: HashTable<Symbol>,
}

impl Default for Interner {
    fn default() -> Self {
        let mut ids = HashTable::new();
        ids.insert_unique(hash(""), Symbol::EMPTY, |_| hash(""));
        Interner {
            text: String::new(),
            bounds: vec![0, 0],
            ids,
        }
    }
}

fn hash(text: &str) -> u64 {
    FxBuildHasher.hash_one(text)
}

fn text_of<'a>(text: &'a str, bounds: &[u32], symbol: Symbol) -> &'a str {
    let at = symbol.0.get() as usize;
    &text[bounds[at - 1] as usize..bounds[at] as usize]
}

impl HeapBytes for Interner {
    fn heap_bytes(&self) -> usize {
        let Interner { text, bounds, ids } = self;
        text.heap_bytes() + bounds.heap_bytes() + ids.allocation_size()
    }
}

impl Interner {
    pub fn intern(&mut self, text: &str) -> Done<Symbol> {
        let Interner {
            text: all,
            bounds,
            ids,
        } = self;
        let entry = ids.entry(
            hash(text),
            |&known| text_of(all, bounds, known) == text,
            |&known| hash(text_of(all, bounds, known)),
        );
        let vacant = match entry {
            Entry::Occupied(known) => return Ok(*known.get()),
            Entry::Vacant(vacant) => vacant,
        };
        let Some(id) = u32::try_from(bounds.len()).ok().and_then(NonZeroU32::new) else {
            return error("The document has more distinct strings than ids");
        };
        let Ok(end) = u32::try_from(all.len() + text.len()) else {
            return error("The document's distinct strings are longer than offsets reach");
        };
        all.push_str(text);
        bounds.push(end);
        let symbol = Symbol(id);
        vacant.insert(symbol);
        Ok(symbol)
    }

    /// The id of a string interned before; none for one never seen.
    pub fn get(&self, text: &str) -> Option<Symbol> {
        self.ids
            .find(hash(text), |&known| self.resolve(known) == text)
            .copied()
    }

    pub fn resolve(&self, symbol: Symbol) -> &str {
        text_of(&self.text, &self.bounds, symbol)
    }

    pub fn shrink_to_fit(&mut self) {
        if self.text.capacity() > self.text.len() {
            self.text = self.text.as_str().into();
        }
        exact(&mut self.bounds);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_one_id_per_string_and_its_text_back() {
        let mut interner = Interner::default();
        let a = interner.intern("a").expect("interned");
        assert_eq!(interner.intern("").expect("interned"), Symbol::EMPTY);
        assert_eq!(interner.intern("a").expect("interned"), a);
        assert_ne!(a, Symbol::EMPTY);
        assert_eq!(interner.resolve(a), "a");
        assert_eq!(interner.resolve(Symbol::EMPTY), "");
        assert_eq!(interner.get(""), Some(Symbol::EMPTY));
        assert_eq!(interner.get("b"), None);
    }

    #[test]
    fn numbers_strings_by_first_sight_across_growth() {
        let mut interner = Interner::default();
        let texts: Vec<String> = (0..1000).map(|at| format!("s{at}")).collect();
        let symbols: Vec<Symbol> = texts
            .iter()
            .map(|text| interner.intern(text).expect("interned"))
            .collect();
        interner.shrink_to_fit();
        for (at, (text, &symbol)) in texts.iter().zip(&symbols).enumerate() {
            assert_eq!(symbol.first_seen(), at as u32 + 2);
            assert_eq!(interner.resolve(symbol), text);
            assert_eq!(interner.get(text), Some(symbol));
            assert_eq!(interner.intern(text).expect("interned"), symbol);
        }
    }
}
