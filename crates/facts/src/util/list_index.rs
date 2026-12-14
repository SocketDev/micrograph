use std::hash::BuildHasher;

use foldhash::fast::RandomState;
use hashbrown::HashTable;

use crate::util::bytes::HeapBytes;

/// Lists of numbers by id, each distinct list interned once.
#[derive(Default)]
pub struct ListIndex {
    pool: Vec<i32>,
    bounds: Vec<(u32, u32)>,
    seed: RandomState,
    ids: HashTable<u32>,
}

fn slice<'a>(pool: &'a [i32], bounds: &[(u32, u32)], id: u32) -> &'a [i32] {
    let (start, end) = bounds[id as usize];
    &pool[start as usize..end as usize]
}

impl ListIndex {
    pub fn len(&self) -> usize {
        self.bounds.len()
    }

    pub fn at(&self, id: u32) -> &[i32] {
        slice(&self.pool, &self.bounds, id)
    }

    pub fn intern(&mut self, list: &[i32]) -> u32 {
        let hash = self.seed.hash_one(list);
        let ListIndex {
            pool, bounds, ids, ..
        } = self;
        if let Some(&found) = ids.find(hash, |&id| slice(pool, bounds, id) == list) {
            return found;
        }
        let added = self.add(list);
        let ListIndex {
            pool,
            bounds,
            seed,
            ids,
        } = self;
        ids.insert_unique(hash, added, |&id| seed.hash_one(slice(pool, bounds, id)));
        added
    }

    /// Numbered apart from any alike list: `intern` never finds it.
    pub fn add(&mut self, list: &[i32]) -> u32 {
        let bounds = self.write(list);
        self.bounds.push(bounds);
        (self.bounds.len() - 1) as u32
    }

    /// Only for an id from `add`, which no lookup finds.
    pub fn replace(&mut self, id: u32, list: &[i32]) {
        self.bounds[id as usize] = self.write(list);
    }

    fn write(&mut self, list: &[i32]) -> (u32, u32) {
        let start = self.pool.len() as u32;
        self.pool.extend_from_slice(list);
        (start, self.pool.len() as u32)
    }
}

impl HeapBytes for ListIndex {
    fn heap_bytes(&self) -> usize {
        self.pool.heap_bytes() + self.bounds.heap_bytes() + self.ids.allocation_size()
    }
}

#[cfg(test)]
mod tests {
    use super::ListIndex;

    #[test]
    fn interns_alike_lists_once_and_added_ones_apart() {
        let mut lists = ListIndex::default();
        let a = lists.intern(&[1, 2]);
        assert_eq!(lists.intern(&[1, 2]), a);
        let added = lists.add(&[1, 2]);
        assert_ne!(added, a);
        lists.replace(added, &[3]);
        assert_eq!(lists.at(added), &[3]);
        assert_eq!(lists.intern(&[3]), 2);
        assert_eq!(lists.intern(&[]), 3);
        assert_eq!(lists.len(), 4);
    }
}
