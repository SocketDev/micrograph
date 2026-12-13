use std::hash::BuildHasher;
use std::num::NonZeroU32;

use foldhash::fast::RandomState;
use hashbrown::HashTable;
use hashbrown::hash_table::Entry;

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

    /// The symbol `first_seen` gives `id` for; ids start at 1.
    pub(crate) fn from_first_seen(id: u32) -> Symbol {
        Symbol(NonZeroU32::new(id).expect("ids start at 1"))
    }
}

/// Each distinct string once, under an id that compares and hashes as a number.
#[derive(Clone)]
pub struct Interner {
    text: String,
    /// Symbol `k`'s text is `text[bounds[k - 1]..bounds[k]]`.
    bounds: Vec<u32>,
    // A seed per interner keeps a document from choosing colliding strings.
    seed: RandomState,
    ids: HashTable<Symbol>,
}

impl Default for Interner {
    fn default() -> Self {
        let seed = RandomState::default();
        let empty = seed.hash_one("");
        let mut ids = HashTable::new();
        ids.insert_unique(empty, Symbol::EMPTY, |_| empty);
        Interner {
            text: String::new(),
            bounds: vec![0, 0],
            seed,
            ids,
        }
    }
}

fn text_of<'a>(text: &'a str, bounds: &[u32], symbol: Symbol) -> &'a str {
    let at = symbol.0.get() as usize;
    &text[bounds[at - 1] as usize..bounds[at] as usize]
}

impl HeapBytes for Interner {
    fn heap_bytes(&self) -> usize {
        let Interner {
            text,
            bounds,
            seed: _,
            ids,
        } = self;
        text.heap_bytes() + bounds.heap_bytes() + ids.allocation_size()
    }
}

impl Interner {
    pub fn intern(&mut self, text: &str) -> Done<Symbol> {
        let Interner {
            text: all,
            bounds,
            seed,
            ids,
        } = self;
        let entry = ids.entry(
            seed.hash_one(text),
            |&known| text_of(all, bounds, known) == text,
            |&known| seed.hash_one(text_of(all, bounds, known)),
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
            .find(self.seed.hash_one(text), |&known| {
                self.resolve(known) == text
            })
            .copied()
    }

    /// How many strings it holds, the empty one included.
    pub fn count(&self) -> usize {
        self.bounds.len() - 1
    }

    pub fn truncate(&mut self, count: usize) {
        for id in count + 1..self.bounds.len() {
            let symbol = Symbol(NonZeroU32::new(id as u32).expect("ids start at 1"));
            let hash = self.seed.hash_one(self.resolve(symbol));
            if let Ok(entry) = self.ids.find_entry(hash, |&known| known == symbol) {
                entry.remove();
            }
        }
        self.text.truncate(self.bounds[count] as usize);
        self.bounds.truncate(count + 1);
    }

    /// Keeps the empty string and those whose symbols `kept` holds, in the
    /// order first seen; gives each kept symbol's new one, by its old id.
    pub fn retain(&mut self, kept: &[bool]) -> Vec<Option<Symbol>> {
        self.ids = HashTable::new();
        let mut renumbered = vec![None; self.bounds.len()];
        let mut text = std::mem::take(&mut self.text).into_bytes();
        let (mut end, mut count) = (0, 1);
        for id in 1..self.bounds.len() {
            if id != Symbol::EMPTY.first_seen() as usize && !kept[id] {
                continue;
            }
            let (from, to) = (self.bounds[id - 1] as usize, self.bounds[id] as usize);
            text.copy_within(from..to, end);
            end += to - from;
            self.bounds[count] = end as u32;
            renumbered[id] = Some(Symbol::from_first_seen(count as u32));
            count += 1;
        }
        text.truncate(end);
        text.shrink_to_fit();
        self.bounds.truncate(count);
        self.bounds.shrink_to_fit();
        self.text = String::from_utf8(text).expect("whole strings moved keep UTF-8");
        let Interner {
            text,
            bounds,
            seed,
            ids,
        } = self;
        *ids = HashTable::with_capacity(count - 1);
        for id in 1..count as u32 {
            let symbol = Symbol::from_first_seen(id);
            let hash = |&known: &Symbol| seed.hash_one(text_of(text, bounds, known));
            ids.insert_unique(hash(&symbol), symbol, hash);
        }
        renumbered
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
    fn forgets_the_strings_past_a_length() {
        let mut interner = Interner::default();
        let a = interner.intern("a").expect("interned");
        let count = interner.count();
        interner.intern("b").expect("interned");
        interner.intern("c").expect("interned");
        interner.truncate(count);
        assert_eq!(interner.count(), count);
        assert_eq!(interner.get("a"), Some(a));
        assert_eq!(interner.get("b"), None);
        assert_eq!(interner.get("c"), None);
        let c = interner.intern("c").expect("interned");
        assert_eq!(c.first_seen(), a.first_seen() + 1);
        assert_eq!(interner.resolve(c), "c");
    }

    #[test]
    fn keeps_the_strings_marked_in_the_order_first_seen() {
        let mut interner = Interner::default();
        let symbols: Vec<Symbol> = ["a", "bb", "c", "dd"]
            .iter()
            .map(|text| interner.intern(text).expect("interned"))
            .collect();
        let mut kept = vec![false; interner.count() + 1];
        kept[symbols[1].first_seen() as usize] = true;
        kept[symbols[3].first_seen() as usize] = true;
        let renumbered = interner.retain(&kept);
        assert_eq!(interner.count(), 3);
        assert_eq!(renumbered[symbols[0].first_seen() as usize], None);
        let (bb, dd) = (
            renumbered[symbols[1].first_seen() as usize].expect("kept"),
            renumbered[symbols[3].first_seen() as usize].expect("kept"),
        );
        assert_eq!((interner.resolve(bb), interner.resolve(dd)), ("bb", "dd"));
        assert!(bb.first_seen() < dd.first_seen());
        assert_eq!(interner.get("a"), None);
        assert_eq!(interner.get("dd"), Some(dd));
        assert_eq!(interner.get(""), Some(Symbol::EMPTY));
        assert_eq!(
            interner.intern("a").expect("interned").first_seen(),
            dd.first_seen() + 1
        );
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
