use std::sync::Arc;

use crate::util::bytes::arc_bytes;
use crate::work::{Done, Ticket, Work};

/// Positions in an end list: every one, or some, as bits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ends {
    Every,
    Some(Positions),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Positions {
    words: Arc<Words>,
    count: u32,
    len: u32,
}

#[derive(Debug)]
struct Words {
    bits: Box<[u64]>,
    _ticket: Ticket,
}

impl PartialEq for Words {
    fn eq(&self, other: &Words) -> bool {
        self.bits == other.bits
    }
}

impl Eq for Words {}

const WORD: usize = 64;

pub fn words_for(len: usize) -> usize {
    len.div_ceil(WORD)
}

impl Positions {
    fn made(len: u32, work: &mut Work, fill: impl FnOnce(&mut [u64])) -> Done<Option<Ends>> {
        let words = words_for(len as usize);
        let ticket = work.take(arc_bytes::<Words>() + words * size_of::<u64>())?;
        let mut bits = vec![0u64; words].into_boxed_slice();
        fill(&mut bits);
        let count: u32 = bits.iter().map(|word| word.count_ones()).sum();
        Ok(match count {
            0 => None,
            _ if count == len => Some(Ends::Every),
            _ => Some(Ends::Some(Positions {
                words: Arc::new(Words {
                    bits,
                    _ticket: ticket,
                }),
                count,
                len,
            })),
        })
    }

    /// Positions below `len`; none is `None`, all is `Every`.
    pub fn of(
        positions: impl IntoIterator<Item = u32>,
        len: u32,
        work: &mut Work,
    ) -> Done<Option<Ends>> {
        Positions::made(len, work, |words| {
            for at in positions {
                if at < len {
                    let at = at as usize;
                    words[at / WORD] |= 1 << (at % WORD);
                }
            }
        })
    }

    fn zip(&self, other: &Positions, bits: &mut [u64], op: impl Fn(u64, u64) -> u64) {
        for ((bit, &x), &y) in bits.iter_mut().zip(&self.words.bits).zip(&other.words.bits) {
            *bit = op(x, y);
        }
    }

    fn complement(&self, bits: &mut [u64]) {
        let tail = self.len as usize % WORD;
        let last = self.words.bits.len().saturating_sub(1);
        for (at, (bit, word)) in bits.iter_mut().zip(self.words.bits.iter()).enumerate() {
            *bit = match (at == last, tail) {
                (true, 1..) => !word & ((1 << tail) - 1),
                _ => !word,
            };
        }
    }
}

impl Ends {
    pub fn count(&self, len: u32) -> u32 {
        match self {
            Ends::Every => len,
            Ends::Some(positions) => positions.count,
        }
    }

    pub fn words(&self) -> usize {
        match self {
            Ends::Every => 0,
            Ends::Some(positions) => positions.words.bits.len(),
        }
    }

    /// Whether both are the same ends without reading them.
    pub fn shares(&self, other: &Ends) -> bool {
        match (self, other) {
            (Ends::Every, Ends::Every) => true,
            (Ends::Some(x), Ends::Some(y)) => Arc::ptr_eq(&x.words, &y.words),
            _ => false,
        }
    }

    pub fn contains(&self, at: u32) -> bool {
        match self {
            Ends::Every => true,
            Ends::Some(positions) => {
                let at = at as usize;
                positions
                    .words
                    .bits
                    .get(at / WORD)
                    .is_some_and(|word| word & (1 << (at % WORD)) != 0)
            }
        }
    }

    pub fn union(&self, other: &Ends, work: &mut Work) -> Done<Ends> {
        Ok(match (self, other) {
            (Ends::Every, _) | (_, Ends::Every) => Ends::Every,
            _ if self.shares(other) => self.clone(),
            (Ends::Some(x), Ends::Some(y)) => {
                Positions::made(x.len, work, |bits| x.zip(y, bits, |x, y| x | y))?
                    .unwrap_or(Ends::Every)
            }
        })
    }

    pub fn intersect(&self, other: &Ends, work: &mut Work) -> Done<Option<Ends>> {
        match (self, other) {
            (Ends::Every, ends) | (ends, Ends::Every) => Ok(Some(ends.clone())),
            _ if self.shares(other) => Ok(Some(self.clone())),
            (Ends::Some(x), Ends::Some(y)) => {
                Positions::made(x.len, work, |bits| x.zip(y, bits, |x, y| x & y))
            }
        }
    }

    pub fn except(&self, other: &Ends, work: &mut Work) -> Done<Option<Ends>> {
        match (self, other) {
            (_, Ends::Every) => Ok(None),
            _ if self.shares(other) => Ok(None),
            (Ends::Every, Ends::Some(y)) => Positions::made(y.len, work, |bits| y.complement(bits)),
            (Ends::Some(x), Ends::Some(y)) => {
                Positions::made(x.len, work, |bits| x.zip(y, bits, |x, y| x & !y))
            }
        }
    }

    /// The positions of a list of `len`, ascending.
    pub fn each(&self, len: u32) -> Each<'_> {
        match self {
            Ends::Every => Each::Every(0..len),
            Ends::Some(positions) => Each::Bits {
                words: &positions.words.bits,
                at: 0,
                word: 0,
            },
        }
    }
}

pub enum Each<'a> {
    Every(std::ops::Range<u32>),
    Bits {
        words: &'a [u64],
        at: usize,
        word: u64,
    },
}

impl Iterator for Each<'_> {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        match self {
            Each::Every(range) => range.next(),
            Each::Bits { words, at, word } => loop {
                if *word != 0 {
                    let bit = word.trailing_zeros();
                    *word &= *word - 1;
                    return Some(((*at - 1) * WORD) as u32 + bit);
                }
                *word = *words.get(*at)?;
                *at += 1;
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{Ends, Positions};
    use crate::work::{Work, unmetered};

    fn listed(ends: &Option<Ends>, len: u32) -> Vec<u32> {
        ends.as_ref()
            .map_or_else(Vec::new, |ends| ends.each(len).collect())
    }

    fn of(positions: impl IntoIterator<Item = u32>, len: u32, work: &mut Work) -> Option<Ends> {
        Positions::of(positions, len, work).expect("positions")
    }

    #[test]
    fn agrees_with_sets_of_positions() {
        let work = &mut unmetered();
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = |bound: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % bound
        };
        for _ in 0..3000 {
            let len = 1 + next(200) as u32;
            let (dx, dy) = (1 + next(4), 1 + next(4));
            let x: Vec<u32> = (0..len).filter(|_| next(dx) != 0).collect();
            let y: Vec<u32> = (0..len).filter(|_| next(dy) != 0).collect();
            let as_set = |v: &[u32]| v.iter().copied().collect::<BTreeSet<u32>>();
            let (sx, sy) = (as_set(&x), as_set(&y));
            let want = |s: BTreeSet<u32>| s.into_iter().collect::<Vec<u32>>();
            let (Some(ex), Some(ey)) = (of(x.clone(), len, work), of(y, len, work)) else {
                continue;
            };
            let union = ex.union(&ey, work).expect("union");
            assert_eq!(listed(&Some(union.clone()), len), want(&sx | &sy));
            let both = ex.intersect(&ey, work).expect("intersect");
            assert_eq!(listed(&both, len), want(&sx & &sy));
            let only = ex.except(&ey, work).expect("except");
            assert_eq!(listed(&only, len), want(&sx - &sy));
            for ends in [union, ex.clone()] {
                assert_eq!(ends == Ends::Every, ends.count(len) == len);
            }
            assert!(ex.union(&ex.clone(), work).expect("union").shares(&ex));
            assert_eq!(ex.intersect(&ex.clone(), work).ok(), Some(Some(ex.clone())));
            assert_eq!(ex.except(&ex.clone(), work).ok(), Some(None));
            assert_eq!(ex.count(len) as usize, x.len());
            assert!(x.iter().all(|&at| ex.contains(at)));
        }
    }

    #[test]
    fn keeps_every_and_none_normal() {
        let work = &mut unmetered();
        assert_eq!(of([], 5, work), None);
        assert_eq!(of(0..5, 5, work), Some(Ends::Every));
        let some = of([1, 3], 5, work).expect("some");
        let rest = of([0, 2, 4], 5, work);
        assert_eq!(Ends::Every.except(&some, work).ok(), Some(rest));
        assert_eq!(some.except(&Ends::Every, work).ok(), Some(None));
        let first = of([0], 64, work).expect("first");
        let rest = of(1..64, 64, work);
        assert_eq!(Ends::Every.except(&first, work).ok(), Some(rest));
        assert_eq!(listed(&Some(Ends::Every), 3), vec![0, 1, 2]);
        assert_eq!(of([1, 7], 5, work), of([1], 5, work));
    }

    #[test]
    fn counts_words_while_any_holder_lives() {
        let work = &mut unmetered();
        let some = of([1, 3], 200, work).expect("some");
        let held = work.held;
        assert!(held > 0.0);
        let shared = some.clone();
        drop(some);
        let again = of([2], 200, work).expect("again");
        assert_eq!(work.held, 2.0 * held);
        drop((shared, again));
        of([4], 200, work).expect("after");
        assert_eq!(work.held, 2.0 * held);
    }
}
