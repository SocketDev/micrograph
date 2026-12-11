use rustc_hash::FxHashMap as HashMap;
use std::sync::Arc;

use crate::graph::records::Records;
use crate::graph::spec::{Spec, Walk};
use crate::util::bytes::shared_bytes;
use crate::work::{Cache, Done, Work, error};

/// A document's nodes by position, as `graphSubjectGraph` reads them.
pub struct Graph {
    pub records: Arc<Records>,
    blocks: Vec<Vec<i32>>,
    rewrites: Cache<String, Cache<i32, Arc<HashMap<i32, i32>>>>,
}

impl Graph {
    pub fn new(spec: &Spec, records: Arc<Records>) -> Graph {
        let mut blocks = vec![Vec::new(); spec.kinds.len()];
        for at in 0..records.size as i32 {
            if let Some(block) = usize::try_from(records.kind_of(at))
                .ok()
                .and_then(|kind| blocks.get_mut(kind))
            {
                block.push(at);
            }
        }
        Graph {
            records,
            blocks,
            rewrites: Cache::default(),
        }
    }

    pub fn drop_run(&mut self, run: u64) {
        self.rewrites.drop_run_within(run);
    }

    pub fn size(&self) -> usize {
        self.records.size
    }

    pub fn block(&self, kind: i32) -> &[i32] {
        usize::try_from(kind)
            .ok()
            .and_then(|kind| self.blocks.get(kind))
            .map_or(&[], Vec::as_slice)
    }

    pub fn kind_of(&self, position: i32) -> i32 {
        self.records.kind_of(position)
    }

    pub fn targets(&self, position: i32, slot: usize) -> Done<&[i32]> {
        if !self.records.has(position) {
            return error(format!("The document has no node at {position}"));
        }
        Ok(self.records.list(position, slot))
    }

    /// What a walk source rewrites, each pair's `from` to its `to`, the last
    /// pair for a `from` winning.
    pub fn rewrites(
        &mut self,
        position: i32,
        walk: &Walk,
        work: &mut Work,
    ) -> Done<Arc<HashMap<i32, i32>>> {
        if let Some(found) = self
            .rewrites
            .get(walk.name.as_str())
            .and_then(|memo| memo.get(&position))
        {
            return Ok(found.clone());
        }
        let mut found = HashMap::default();
        if let Some(rewrite) = walk.rewrite {
            let pairs = self.targets(position, rewrite.slot)?;
            work.steps(pairs.len())?;
            for &pair in pairs {
                let from = self
                    .targets(pair, rewrite.from)?
                    .first()
                    .copied()
                    .unwrap_or(-1);
                let to = self
                    .targets(pair, rewrite.to)?
                    .first()
                    .copied()
                    .unwrap_or(-1);
                found.insert(from, to);
            }
        }
        let found = Arc::new(found);
        let bytes = shared_bytes(&found);
        self.rewrites
            .keep_within(work, walk.name.as_str(), position, found.clone(), bytes)?;
        Ok(found)
    }
}
