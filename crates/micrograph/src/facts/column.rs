use std::ops::Range;

use crate::util::bytes::HeapBytes;

pub(crate) const BLOCK: usize = 64;

/// Numbers in blocks of 64, each held as its least number and the fewest
/// bits that hold every other number's distance above it.
#[derive(Default)]
pub(crate) struct Packed {
    len: usize,
    bases: Box<[u32]>,
    widths: Box<[u8]>,
    /// Where each block's bits start, in words of `bits`.
    starts: Box<[u32]>,
    bits: Box<[u64]>,
}

#[derive(Default)]
pub(crate) struct Packer {
    block: Vec<u32>,
    len: usize,
    bases: Vec<u32>,
    widths: Vec<u8>,
    starts: Vec<u32>,
    bits: Vec<u64>,
}

impl Packer {
    pub fn push(&mut self, number: u32) {
        self.block.push(number);
        if self.block.len() == BLOCK {
            let block = std::mem::take(&mut self.block);
            self.seal(&block);
            self.block = block;
            self.block.clear();
        }
    }

    /// `block` holds `BLOCK` numbers, or is the last.
    pub fn seal(&mut self, block: &[u32]) {
        self.len += block.len();
        let low = block.iter().copied().min().unwrap_or(0);
        let high = block.iter().copied().max().unwrap_or(0);
        let width = (32 - (high - low).leading_zeros()) as usize;
        let start = self.bits.len();
        self.bases.push(low);
        self.widths.push(width as u8);
        self.starts
            .push(u32::try_from(start).expect("a column within 2^32 words"));
        self.bits
            .resize(start + (block.len() * width).div_ceil(64), 0);
        if width > 0 {
            let bits = &mut self.bits[start..];
            for (row, &number) in block.iter().enumerate() {
                let value = u64::from(number - low);
                let bit = row * width;
                bits[bit / 64] |= value << (bit % 64);
                if bit % 64 + width > 64 {
                    bits[bit / 64 + 1] |= value >> (64 - bit % 64);
                }
            }
        }
    }

    pub fn finish(mut self) -> Packed {
        if !self.block.is_empty() {
            let block = std::mem::take(&mut self.block);
            self.seal(&block);
        }
        Packed {
            len: self.len,
            bases: self.bases.into(),
            widths: self.widths.into(),
            starts: self.starts.into(),
            bits: self.bits.into(),
        }
    }
}

#[inline(always)]
fn read(bits: &[u64], bit: usize, width: usize) -> u32 {
    let (word, shift) = (bit / 64, bit % 64);
    let mut value = bits[word] >> shift;
    if shift + width > 64 {
        value |= bits[word + 1] << (64 - shift);
    }
    (value & ((1u64 << width) - 1)) as u32
}

impl Packed {
    pub fn pack(numbers: &[u32]) -> Packed {
        let mut packer = Packer::default();
        numbers.iter().for_each(|&number| packer.push(number));
        packer.finish()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn get(&self, at: usize) -> u32 {
        assert!(at < self.len, "row {at} of {}", self.len);
        let block = at / BLOCK;
        let width = self.widths[block] as usize;
        if width == 0 {
            return self.bases[block];
        }
        let bit = self.starts[block] as usize * 64 + (at % BLOCK) * width;
        self.bases[block] + read(&self.bits, bit, width)
    }

    pub fn each(&self, mut number: impl FnMut(usize, u32)) {
        for (block, &base) in self.bases.iter().enumerate() {
            let width = self.widths[block] as usize;
            let rows = (self.len - block * BLOCK).min(BLOCK);
            let first = block * BLOCK;
            if width == 0 {
                (0..rows).for_each(|row| number(first + row, base));
                continue;
            }
            let bits = &self.bits[self.starts[block] as usize..];
            for row in 0..rows {
                number(first + row, base + read(bits, row * width, width));
            }
        }
    }

    pub fn part(&self, rows: Range<usize>) -> Column<'_> {
        debug_assert!(rows.end <= self.len);
        Column {
            packed: self,
            start: rows.start,
            len: rows.len(),
        }
    }

    pub fn to_vec(&self) -> Vec<u32> {
        (0..self.len).map(|at| self.get(at)).collect()
    }
}

impl HeapBytes for Packer {
    fn heap_bytes(&self) -> usize {
        self.block.heap_bytes()
            + self.bases.heap_bytes()
            + self.widths.heap_bytes()
            + self.starts.heap_bytes()
            + self.bits.heap_bytes()
    }
}

impl HeapBytes for Packed {
    fn heap_bytes(&self) -> usize {
        self.bases.len() * 4 + self.widths.len() + self.starts.len() * 4 + self.bits.len() * 8
    }
}

#[derive(Clone, Copy)]
pub struct Column<'d> {
    packed: &'d Packed,
    start: usize,
    len: usize,
}

impl<'d> Column<'d> {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, at: usize) -> u32 {
        assert!(at < self.len, "row {at} of {}", self.len);
        self.packed.get(self.start + at)
    }

    pub fn iter(&self) -> impl Iterator<Item = u32> + 'd {
        let (packed, start) = (self.packed, self.start);
        (start..start + self.len).map(move |at| packed.get(at))
    }

    /// The first row of `rows` where `before` fails, `rows` ordered so it
    /// holds and then fails.
    pub fn partition_point(&self, rows: Range<usize>, before: impl Fn(u32) -> bool) -> usize {
        let (mut low, mut high) = (rows.start, rows.end);
        while low < high {
            let middle = low + (high - low) / 2;
            if before(self.get(middle)) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    pub fn to_vec(&self) -> Vec<u32> {
        self.iter().collect()
    }
}

impl PartialEq for Column<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.iter().eq(other.iter())
    }
}

impl std::fmt::Debug for Column<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_list().entries(self.iter()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::Packed;
    use crate::testing::Random;
    use crate::util::bytes::HeapBytes;

    #[test]
    fn packed_numbers_read_back() {
        let mut random = Random(7);
        for len in [0, 1, 63, 64, 65, 200, 1000] {
            for spread in [0, 1, 255, 70_000, u32::MAX] {
                let numbers: Vec<u32> = (0..len)
                    .map(|_| 1000u32.wrapping_add(random.below(u64::from(spread) + 1) as u32))
                    .collect();
                let packed = Packed::pack(&numbers);
                assert_eq!(packed.to_vec(), numbers, "{len} {spread}");
                let mut each = Vec::new();
                packed.each(|row, number| {
                    assert_eq!(row, each.len());
                    each.push(number);
                });
                assert_eq!(each, numbers);
                if len > 10 {
                    assert_eq!(packed.part(3..10).to_vec(), numbers[3..10]);
                }
            }
        }
        let sorted: Vec<u32> = (0..500).map(|at| at / 3).collect();
        let packed = Packed::pack(&sorted);
        assert_eq!(
            packed.part(0..500).partition_point(0..500, |x| x < 100),
            300
        );
        assert!(packed.heap_bytes() < 500);
    }
}
