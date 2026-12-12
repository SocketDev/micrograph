use std::hash::BuildHasher;

use foldhash::fast::RandomState;
use hashbrown::HashTable;

/// Lists of numbers by id, each distinct list interned once.
pub struct ListIndex {
    pool: Vec<i32>,
    bounds: Vec<(u32, u32)>,
    seed: RandomState,
    ids: HashTable<u32>,
}

impl Default for ListIndex {
    fn default() -> Self {
        ListIndex {
            pool: Vec::new(),
            bounds: Vec::new(),
            seed: RandomState::default(),
            ids: HashTable::new(),
        }
    }
}

impl ListIndex {
    pub fn len(&self) -> usize {
        self.bounds.len()
    }

    pub fn at(&self, id: u32) -> &[i32] {
        let (start, end) = self.bounds[id as usize];
        &self.pool[start as usize..end as usize]
    }

    pub fn intern(&mut self, list: &[i32]) -> u32 {
        let hash = self.seed.hash_one(list);
        let ListIndex {
            pool, bounds, ids, ..
        } = self;
        let at = |id: u32| {
            let (start, end) = bounds[id as usize];
            &pool[start as usize..end as usize]
        };
        if let Some(&found) = ids.find(hash, |&id| at(id) == list) {
            return found;
        }
        let added = self.add(list);
        let ListIndex {
            pool,
            bounds,
            seed,
            ids,
        } = self;
        ids.insert_unique(hash, added, |&id| {
            let (start, end) = bounds[id as usize];
            seed.hash_one(&pool[start as usize..end as usize])
        });
        added
    }

    /// Numbered apart from any alike list: `intern` never finds it.
    pub fn add(&mut self, list: &[i32]) -> u32 {
        let bounds = self.write(list);
        self.bounds.push(bounds);
        (self.bounds.len() - 1) as u32
    }

    pub fn replace(&mut self, id: u32, list: &[i32]) {
        self.bounds[id as usize] = self.write(list);
    }

    fn write(&mut self, list: &[i32]) -> (u32, u32) {
        let start = self.pool.len() as u32;
        self.pool.extend_from_slice(list);
        (start, self.pool.len() as u32)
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
