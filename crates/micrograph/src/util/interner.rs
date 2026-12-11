use std::num::NonZeroU32;
use std::sync::Arc;

use rustc_hash::FxHashMap;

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
    ids: FxHashMap<Arc<str>, Symbol>,
    texts: Vec<Arc<str>>,
}

impl Default for Interner {
    fn default() -> Self {
        let empty: Arc<str> = Arc::from("");
        Interner {
            ids: FxHashMap::from_iter([(empty.clone(), Symbol::EMPTY)]),
            texts: vec![empty],
        }
    }
}

impl Interner {
    pub fn intern(&mut self, text: &str) -> Done<Symbol> {
        if let Some(&known) = self.ids.get(text) {
            return Ok(known);
        }
        let Some(id) = u32::try_from(self.texts.len() + 1)
            .ok()
            .and_then(NonZeroU32::new)
        else {
            return error("The document has more distinct strings than ids");
        };
        let text: Arc<str> = Arc::from(text);
        let symbol = Symbol(id);
        self.ids.insert(text.clone(), symbol);
        self.texts.push(text);
        Ok(symbol)
    }

    /// The id of a string interned before; none for one never seen.
    pub fn get(&self, text: &str) -> Option<Symbol> {
        self.ids.get(text).copied()
    }

    pub fn resolve(&self, symbol: Symbol) -> &str {
        &self.texts[symbol.0.get() as usize - 1]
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
}
