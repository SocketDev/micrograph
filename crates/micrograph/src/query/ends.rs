use std::sync::Arc;

/// Positions in an end list: every one, or some, as bits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ends {
    Every,
    Some(Positions),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Positions {
    words: Arc<[u64]>,
    count: u32,
    len: u32,
}

const WORD: usize = 64;

pub fn words_for(len: usize) -> usize {
    len.div_ceil(WORD)
}

impl Positions {
    fn made(words: Arc<[u64]>, len: u32) -> Option<Ends> {
        let count: u32 = words.iter().map(|word| word.count_ones()).sum();
        match count {
            0 => None,
            _ if count == len => Some(Ends::Every),
            _ => Some(Ends::Some(Positions { words, count, len })),
        }
    }

    /// Positions below `len`; none is `None`, all is `Every`.
    pub fn of(positions: impl IntoIterator<Item = u32>, len: u32) -> Option<Ends> {
        let mut words = vec![0u64; words_for(len as usize)];
        for at in positions {
            if at < len {
                let at = at as usize;
                words[at / WORD] |= 1 << (at % WORD);
            }
        }
        Positions::made(words.into(), len)
    }

    fn zip(&self, other: &Positions, op: impl Fn(u64, u64) -> u64) -> Arc<[u64]> {
        self.words
            .iter()
            .zip(other.words.iter())
            .map(|(&x, &y)| op(x, y))
            .collect()
    }

    fn complement(&self) -> Arc<[u64]> {
        let tail = self.len as usize % WORD;
        let last = self.words.len().saturating_sub(1);
        self.words
            .iter()
            .enumerate()
            .map(|(at, word)| match (at == last, tail) {
                (true, 1..) => !word & ((1 << tail) - 1),
                _ => !word,
            })
            .collect()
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
            Ends::Some(positions) => positions.words.len(),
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
                    .get(at / WORD)
                    .is_some_and(|word| word & (1 << (at % WORD)) != 0)
            }
        }
    }

    pub fn union(&self, other: &Ends) -> Ends {
        match (self, other) {
            (Ends::Every, _) | (_, Ends::Every) => Ends::Every,
            _ if self.shares(other) => self.clone(),
            (Ends::Some(x), Ends::Some(y)) => {
                Positions::made(x.zip(y, |x, y| x | y), x.len).unwrap_or(Ends::Every)
            }
        }
    }

    pub fn intersect(&self, other: &Ends) -> Option<Ends> {
        match (self, other) {
            (Ends::Every, ends) | (ends, Ends::Every) => Some(ends.clone()),
            _ if self.shares(other) => Some(self.clone()),
            (Ends::Some(x), Ends::Some(y)) => Positions::made(x.zip(y, |x, y| x & y), x.len),
        }
    }

    pub fn except(&self, other: &Ends) -> Option<Ends> {
        match (self, other) {
            (_, Ends::Every) => None,
            _ if self.shares(other) => None,
            (Ends::Every, Ends::Some(y)) => Positions::made(y.complement(), y.len),
            (Ends::Some(x), Ends::Some(y)) => Positions::made(x.zip(y, |x, y| x & !y), x.len),
        }
    }

    /// The positions of a list of `len`, ascending.
    pub fn each(&self, len: u32) -> Each<'_> {
        match self {
            Ends::Every => Each::Every(0..len),
            Ends::Some(positions) => Each::Bits {
                words: &positions.words,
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

    fn listed(ends: &Option<Ends>, len: u32) -> Vec<u32> {
        ends.as_ref()
            .map_or_else(Vec::new, |ends| ends.each(len).collect())
    }

    #[test]
    fn agrees_with_sets_of_positions() {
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
            let (Some(ex), Some(ey)) = (Positions::of(x.clone(), len), Positions::of(y, len))
            else {
                continue;
            };
            assert_eq!(listed(&Some(ex.union(&ey)), len), want(&sx | &sy));
            assert_eq!(listed(&ex.intersect(&ey), len), want(&sx & &sy));
            assert_eq!(listed(&ex.except(&ey), len), want(&sx - &sy));
            for ends in [ex.union(&ey), ex.clone()] {
                assert_eq!(ends == Ends::Every, ends.count(len) == len);
            }
            assert!(ex.union(&ex.clone()).shares(&ex));
            assert_eq!(ex.intersect(&ex.clone()), Some(ex.clone()));
            assert_eq!(ex.except(&ex.clone()), None);
            assert_eq!(ex.count(len) as usize, x.len());
            assert!(x.iter().all(|&at| ex.contains(at)));
        }
    }

    #[test]
    fn keeps_every_and_none_normal() {
        assert_eq!(Positions::of([], 5), None);
        assert_eq!(Positions::of(0..5, 5), Some(Ends::Every));
        let some = Positions::of([1, 3], 5).expect("some");
        assert_eq!(Ends::Every.except(&some), Positions::of([0, 2, 4], 5));
        assert_eq!(some.except(&Ends::Every), None);
        let first = Positions::of([0], 64).expect("first");
        assert_eq!(Ends::Every.except(&first), Positions::of(1..64, 64));
        assert_eq!(listed(&Some(Ends::Every), 3), vec![0, 1, 2]);
        assert_eq!(Positions::of([1, 7], 5), Positions::of([1], 5));
    }
}
