use std::hash::BuildHasher;

use foldhash::fast::RandomState;
use hashbrown::HashTable;

use crate::util::bytes::{HeapBytes, table_bytes};

/// Sets of ids by number, each distinct set held once, as a sorted list or a
/// bit per id below the highest, whichever is smaller.
#[derive(Default)]
pub struct IdSets {
    sets: Vec<IdSet>,
    hashes: Vec<u64>,
    seed: RandomState,
    table: HashTable<u32>,
}

enum IdSet {
    Sorted(Box<[u32]>),
    Bits(Box<[u64]>),
}

impl IdSet {
    fn of(ids: &[u32]) -> IdSet {
        let words = ids.last().map_or(0, |&top| top as usize / 64 + 1);
        if words * 2 < ids.len() {
            let mut bits = vec![0u64; words];
            for &id in ids {
                bits[id as usize / 64] |= 1 << (id % 64);
            }
            IdSet::Bits(bits.into())
        } else {
            IdSet::Sorted(ids.into())
        }
    }

    fn iter(&self) -> Ids<'_> {
        match self {
            IdSet::Sorted(ids) => Ids::Sorted(ids.iter()),
            IdSet::Bits(bits) => Ids::Bits {
                words: bits,
                word: 0,
                rest: bits.first().copied().unwrap_or(0),
            },
        }
    }
}

pub enum Ids<'a> {
    Sorted(std::slice::Iter<'a, u32>),
    Bits {
        words: &'a [u64],
        word: usize,
        rest: u64,
    },
}

impl Iterator for Ids<'_> {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        match self {
            Ids::Sorted(ids) => ids.next().copied(),
            Ids::Bits { words, word, rest } => {
                while *rest == 0 {
                    *word += 1;
                    *rest = *words.get(*word)?;
                }
                let bit = rest.trailing_zeros();
                *rest &= *rest - 1;
                Some(*word as u32 * 64 + bit)
            }
        }
    }
}

impl HeapBytes for IdSet {
    fn heap_bytes(&self) -> usize {
        match self {
            IdSet::Sorted(ids) => ids.heap_bytes(),
            IdSet::Bits(bits) => bits.heap_bytes(),
        }
    }
}

impl HeapBytes for IdSets {
    fn heap_bytes(&self) -> usize {
        self.sets.heap_bytes()
            + self.hashes.heap_bytes()
            + table_bytes::<u32>(self.table.capacity())
    }
}

impl IdSets {
    /// The set's number; `ids` are distinct, and sorted in place.
    pub fn intern(&mut self, ids: &mut [u32]) -> u32 {
        ids.sort_unstable();
        debug_assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
        let IdSets {
            sets,
            hashes,
            seed,
            table,
        } = self;
        let hash = seed.hash_one(&*ids);
        let found = table.find(hash, |&set| {
            sets[set as usize].iter().eq(ids.iter().copied())
        });
        if let Some(&set) = found {
            return set;
        }
        sets.push(IdSet::of(ids));
        hashes.push(hash);
        let added = (sets.len() - 1) as u32;
        table.insert_unique(hash, added, |&set| hashes[set as usize]);
        added
    }

    /// Ascending.
    pub fn ids(&self, set: u32) -> Ids<'_> {
        self.sets[set as usize].iter()
    }
}

#[cfg(test)]
mod tests {
    use super::IdSets;

    #[test]
    fn holds_each_set_once_whichever_way_it_is_kept() {
        let mut sets = IdSets::default();
        let sparse = sets.intern(&mut [900, 3, 70]);
        let dense: Vec<u32> = (0..200).rev().collect();
        let dense_set = sets.intern(&mut dense.clone());
        assert_eq!(sets.intern(&mut [70, 900, 3]), sparse);
        assert_eq!(sets.intern(&mut dense.clone()), dense_set);
        assert_eq!(sets.ids(sparse).collect::<Vec<_>>(), [3, 70, 900]);
        assert_eq!(
            sets.ids(dense_set).collect::<Vec<_>>(),
            (0..200).collect::<Vec<_>>()
        );
        let mut gapped: Vec<u32> = (1..100).chain(300..400).collect();
        let gapped_set = sets.intern(&mut gapped.clone());
        assert_eq!(sets.ids(gapped_set).collect::<Vec<_>>(), gapped);
        gapped.reverse();
        assert_eq!(sets.intern(&mut gapped), gapped_set);
        assert_ne!(sets.intern(&mut []), sparse);
    }
}
