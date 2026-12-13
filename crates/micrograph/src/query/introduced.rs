use std::sync::Arc;

use crate::query::relation::{Introducing, Relation};
use crate::query::subjects::{Listers, SetBuilder, Space, charge_sort};
use crate::util::bytes::HeapBytes;
use crate::work::{Done, Fail, Held, Ticket, Work};

/// A package and the uses whose direct dependency brings it in, as their ranks in subject
/// order among all the relation's uses.
pub struct Introduced {
    pub package: i32,
    pub uses: Vec<u32>,
}

/// `introducedBy`'s packages and the relation to all their dependencies, each package's uses
/// found as it is written.
pub struct Introductions {
    pub uses: String,
    pub relation: Relation,
    pub listers: Arc<Listers>,
    pub packages: Vec<i32>,
}

impl HeapBytes for Introductions {
    fn heap_bytes(&self) -> usize {
        self.uses.heap_bytes() + self.packages.heap_bytes()
    }
}

/// §6's `introducedBy` value by package, built a package at a time: the next one with a use,
/// held until it is written.
pub struct IntroducedItems {
    introductions: Arc<Introductions>,
    // Every use the relation's root states give, in subject order.
    paths: Held<Vec<i32>>,
    search: Introducing,
    next: usize,
    pending: Option<Introduced>,
    // Met building the next item, reported when it would be written.
    failed: Option<Fail>,
    held: Ticket,
}

impl IntroducedItems {
    pub fn new(
        introductions: Arc<Introductions>,
        space: &mut Space,
        work: &mut Work,
    ) -> Done<IntroducedItems> {
        let relation = &introductions.relation;
        let mut uses = SetBuilder::new(space, &introductions.uses, work)?;
        relation.each_rooted(work, |source, node| uses.end_at_every(source, node))?;
        let paths = uses.done(space, work)?.ordered_paths(space, work)?;
        let mut numbering = work.ticket();
        let mut starts: Vec<((i32, i32), u32)> = Vec::new();
        numbering.room(&mut starts, paths.len())?;
        for (rank, path) in paths.iter().enumerate() {
            let [.., source, node] = path.as_slice() else {
                return crate::work::error("A use has no source and node");
            };
            starts.push(((*source, *node), rank as u32));
        }
        charge_sort(starts.len(), work)?;
        starts.sort_unstable();
        let search = relation.introducing(&starts, work)?;
        drop((starts, numbering));
        let mut items = IntroducedItems {
            introductions,
            paths,
            search,
            next: 0,
            pending: None,
            failed: None,
            held: work.ticket(),
        };
        items.introduce_next(work)?;
        Ok(items)
    }

    pub fn done(&self) -> bool {
        self.pending.is_none() && self.failed.is_none()
    }

    pub fn take(&mut self) -> Done<Introduced> {
        match self.failed.take() {
            Some(fail) => Err(fail),
            None => Ok(self.pending.take().expect("an item until done")),
        }
    }

    pub fn path(&self, rank: u32) -> &[i32] {
        &self.paths[rank as usize]
    }

    pub fn advance(&mut self, work: &mut Work) {
        if let Err(fail) = self.introduce_next(work) {
            self.failed = Some(fail);
        }
    }

    fn introduce_next(&mut self, work: &mut Work) -> Done<()> {
        self.pending = None;
        self.held.resize(0)?;
        let introductions = &*self.introductions;
        while let Some(&package) = introductions.packages.get(self.next) {
            self.next += 1;
            let targets = introductions
                .listers
                .get(&package)
                .map_or(&[][..], Vec::as_slice);
            let uses =
                self.search
                    .starts_to(&introductions.relation, targets, &mut self.held, work)?;
            if uses.is_empty() {
                continue;
            }
            self.pending = Some(Introduced { package, uses });
            return Ok(());
        }
        Ok(())
    }
}
