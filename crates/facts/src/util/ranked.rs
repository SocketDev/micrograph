use crate::util::bytes::HeapBytes;
use crate::util::lists::has_bit;

const RUN: usize = 8;

/// Bits that count the set ones before any of them at once.
pub struct Ranked {
    // How many words of bits, the bits, then the ones before each run of
    // eight words and after the last, two to a word.
    words: Box<[u64]>,
}

impl Ranked {
    pub fn new(bits: impl Iterator<Item = bool>) -> Ranked {
        let mut words = vec![0u64];
        for (len, set) in bits.enumerate() {
            if len % 64 == 0 {
                words.push(0);
            }
            if let Some(word) = words.last_mut() {
                *word |= u64::from(set) << (len % 64);
            }
        }
        let count = words.len() - 1;
        words[0] = count as u64;
        let mut before = Vec::with_capacity(count.div_ceil(RUN) + 1);
        let mut ones = 0u32;
        for run in words[1..].chunks(RUN) {
            before.push(ones);
            ones += run.iter().map(|word| word.count_ones()).sum::<u32>();
        }
        before.push(ones);
        for pair in before.chunks(2) {
            let high = pair.get(1).copied().unwrap_or(0);
            words.push(u64::from(pair[0]) | u64::from(high) << 32);
        }
        Ranked {
            words: words.into(),
        }
    }

    fn bits(&self) -> &[u64] {
        &self.words[1..=self.words[0] as usize]
    }

    fn runs(&self) -> usize {
        (self.words[0] as usize).div_ceil(RUN)
    }

    fn before(&self, run: usize) -> usize {
        let word = self.words[1 + self.words[0] as usize + run / 2];
        (word >> (32 * (run % 2))) as u32 as usize
    }

    pub fn ones(&self) -> usize {
        self.before(self.runs())
    }

    pub fn is_set(&self, at: usize) -> bool {
        has_bit(self.bits(), at)
    }

    pub fn rank(&self, at: usize) -> usize {
        let (bits, word) = (self.bits(), at / 64);
        let run = word / RUN;
        let mut ones = self.before(run);
        for &each in &bits[run * RUN..word] {
            ones += each.count_ones() as usize;
        }
        if !at.is_multiple_of(64) {
            ones += (bits[word] & ((1u64 << (at % 64)) - 1)).count_ones() as usize;
        }
        ones
    }

    /// Where the one with `rank` ones before it is.
    pub fn select(&self, rank: usize) -> Option<usize> {
        if rank >= self.ones() {
            return None;
        }
        let (mut low, mut high) = (0, self.runs());
        while high - low > 1 {
            let middle = (low + high) / 2;
            match self.before(middle) <= rank {
                true => low = middle,
                false => high = middle,
            }
        }
        let mut left = rank - self.before(low);
        for (word, &bits) in self.bits().iter().enumerate().skip(low * RUN) {
            let ones = bits.count_ones() as usize;
            if left < ones {
                return Some(word * 64 + nth_one(bits, left));
            }
            left -= ones;
        }
        None
    }

    /// Where the one with rank `to` is, from the one at `at` with `rank`:
    /// counted forward within its run of words, else selected.
    pub fn forward(&self, at: usize, rank: usize, to: usize) -> Option<usize> {
        if to == rank {
            return Some(at);
        }
        let run = at / 64 / RUN;
        match run < self.runs() && to < self.before(run + 1) {
            true => self.after(at, to - rank - 1),
            false => self.select(to),
        }
    }

    /// Where the one with `skip` ones between it and `at` is, past `at`.
    pub fn after(&self, at: usize, skip: usize) -> Option<usize> {
        let mut left = skip;
        let all = self.bits();
        let mut word = (at + 1) / 64;
        let mut bits = *all.get(word)? & (u64::MAX << ((at + 1) % 64));
        loop {
            let ones = bits.count_ones() as usize;
            if left < ones {
                return Some(word * 64 + nth_one(bits, left));
            }
            left -= ones;
            word += 1;
            bits = *all.get(word)?;
        }
    }
}

fn nth_one(mut bits: u64, mut n: usize) -> usize {
    if n == 0 {
        return bits.trailing_zeros() as usize;
    }
    let mut base = 0;
    loop {
        let ones = (bits & 0xff).count_ones() as usize;
        if n < ones {
            break;
        }
        n -= ones;
        bits >>= 8;
        base += 8;
    }
    for _ in 0..n {
        bits &= bits - 1;
    }
    base + bits.trailing_zeros() as usize
}

impl HeapBytes for Ranked {
    fn heap_bytes(&self) -> usize {
        self.words.heap_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::Ranked;
    use crate::testing::Random;

    #[test]
    fn ranks_and_selects_its_ones() {
        let mut random = Random(0x2545_f491_4f6c_dd1d);
        for len in [0, 1, 63, 64, 65, 511, 512, 513, 2000] {
            for density in [1, 2, 8] {
                let bits: Vec<bool> = (0..len).map(|_| random.below(density) == 0).collect();
                let ranked = Ranked::new(bits.iter().copied());
                let ones: Vec<usize> = (0..len).filter(|&at| bits[at]).collect();
                assert_eq!(ranked.ones(), ones.len());
                assert!((0..len).all(|at| ranked.is_set(at) == bits[at]));
                for at in 0..=len {
                    assert_eq!(
                        ranked.rank(at),
                        ones.iter().filter(|&&one| one < at).count()
                    );
                }
                for (rank, &one) in ones.iter().enumerate() {
                    assert_eq!(ranked.select(rank), Some(one));
                    for skip in [0, 1, 7, 70] {
                        assert_eq!(ranked.after(one, skip), ones.get(rank + 1 + skip).copied());
                        let to = rank + skip;
                        assert_eq!(ranked.forward(one, rank, to), ones.get(to).copied());
                    }
                }
                assert_eq!(ranked.select(ones.len()), None);
            }
        }
    }
}
