use std::sync::Arc;

use crate::util::bytes::{HeapBytes, arc_slice_bytes};

pub const FRAME: usize = 128;

/// Numbers in frames of 128, each number kept as its offset from its
/// frame's least in the fewest bits all the frame's offsets fit, so any one
/// reads at once.
#[derive(Clone)]
pub struct Framed {
    // How many numbers; each frame's least and the widths of the frames
    // before it, one past the last too, so a frame's width is the step to
    // the next; then the offsets' bits, and a word so any offset reads as
    // two words. None of these but the first for no numbers.
    words: Arc<[u64]>,
}

#[derive(Clone, Copy)]
struct Frame {
    least: i32,
    // Where its offsets' bits start among the words'.
    start: usize,
    width: u32,
}

fn width(span: u32) -> u32 {
    32 - span.leading_zeros()
}

fn header(least: i32, widths: usize) -> u64 {
    u64::from(least as u32) | (widths as u64) << 32
}

// Frame `index` of `words` whose offsets start at word `bits`.
#[inline]
fn frame_at(words: &[u64], bits: usize, index: usize) -> Frame {
    let (word, next) = (words[1 + index], words[2 + index]);
    let before = word >> 32;
    Frame {
        least: word as u32 as i32,
        start: bits * 64 + before as usize * FRAME,
        width: ((next >> 32) - before) as u32,
    }
}

impl Framed {
    pub fn new(values: &[i32]) -> Framed {
        if values.is_empty() {
            return Framed {
                words: Arc::new([0]),
            };
        }
        let count = values.len().div_ceil(FRAME);
        let mut words = Vec::with_capacity(count + 2);
        words.push(values.len() as u64);
        let (mut widths, mut bits) = (0, 0);
        for chunk in values.chunks(FRAME) {
            let least = chunk.iter().copied().min().unwrap_or(0);
            let most = chunk.iter().copied().max().unwrap_or(0);
            let width = width(most.wrapping_sub(least) as u32) as usize;
            words.push(header(least, widths));
            widths += width;
            bits += chunk.len() * width;
        }
        words.push(header(0, widths));
        let start = words.len();
        words.resize(start + bits / 64 + 2, 0);
        for (index, chunk) in values.chunks(FRAME).enumerate() {
            let frame = frame_at(&words, start, index);
            let mut bit = frame.start;
            for &value in chunk {
                let offset = u128::from(value.wrapping_sub(frame.least) as u32) << (bit % 64);
                words[bit / 64] |= offset as u64;
                words[bit / 64 + 1] |= (offset >> 64) as u64;
                bit += frame.width as usize;
            }
        }
        Framed {
            words: words.into(),
        }
    }

    pub fn len(&self) -> usize {
        self.words[0] as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    fn frame(&self, index: usize) -> Frame {
        frame_at(&self.words, self.len().div_ceil(FRAME) + 2, index)
    }

    #[inline]
    fn read(
        &self,
        Frame {
            least,
            start,
            width,
        }: Frame,
        at: usize,
    ) -> i32 {
        let bit = start + at * width as usize;
        let word = bit / 64;
        let pair = u128::from(self.words[word]) | u128::from(self.words[word + 1]) << 64;
        let offset = (pair >> (bit % 64)) as u64 & ((1u64 << width) - 1);
        least.wrapping_add(offset as u32 as i32)
    }

    pub fn get(&self, at: usize) -> Option<i32> {
        (at < self.len()).then(|| self.read(self.frame(at / FRAME), at % FRAME))
    }

    pub fn iter(&self) -> impl Iterator<Item = i32> + '_ {
        let mut frame = Frame {
            least: 0,
            start: 0,
            width: 0,
        };
        (0..self.len()).map(move |at| {
            if at % FRAME == 0 {
                frame = self.frame(at / FRAME);
            }
            self.read(frame, at % FRAME)
        })
    }

    pub fn each(&self, mut visit: impl FnMut(i32)) {
        for index in 0..self.len().div_ceil(FRAME) {
            let frame = self.frame(index);
            for at in 0..FRAME.min(self.len() - index * FRAME) {
                visit(self.read(frame, at));
            }
        }
    }

    /// Where `node` first is; a frame it cannot be in is skipped whole.
    pub fn position(&self, node: i32) -> Option<usize> {
        for index in 0..self.len().div_ceil(FRAME) {
            let frame = self.frame(index);
            let offset = u64::from(node.wrapping_sub(frame.least) as u32);
            if offset >> frame.width != 0 {
                continue;
            }
            let start = index * FRAME;
            for at in 0..FRAME.min(self.len() - start) {
                if self.read(frame, at) == node {
                    return Some(start + at);
                }
            }
        }
        None
    }
}

impl HeapBytes for Framed {
    fn heap_bytes(&self) -> usize {
        arc_slice_bytes(&self.words)
    }
}

#[cfg(test)]
mod tests {
    use super::{FRAME, Framed};
    use crate::testing::Random;

    fn values(random: &mut Random, len: usize, spread: u64) -> Vec<i32> {
        let edges = [i32::MIN, -1, 0, 1, i32::MAX];
        (0..len)
            .map(|index| match random.below(8) {
                0 => edges[index % edges.len()],
                _ => random.below(spread) as i32,
            })
            .collect()
    }

    #[test]
    fn reads_back_what_it_frames() {
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        for len in [0, 1, 2, FRAME - 1, FRAME, FRAME + 1, 5 * FRAME + 3] {
            for spread in [1, 2, 64, 1 << 20] {
                let values = values(&mut random, len, spread);
                let framed = Framed::new(&values);
                assert_eq!(framed.len(), len);
                assert_eq!(framed.iter().collect::<Vec<_>>(), values);
                let mut each = Vec::new();
                framed.each(|value| each.push(value));
                assert_eq!(each, values);
                for (at, &value) in values.iter().enumerate() {
                    assert_eq!(framed.get(at), Some(value));
                    assert_eq!(
                        framed.position(value),
                        values.iter().position(|&each| each == value)
                    );
                }
                assert_eq!(framed.get(len), None);
                assert_eq!(framed.position(1 << 30), None);
            }
        }
    }

    #[test]
    fn keeps_offsets_in_their_widths() {
        let near: Vec<i32> = (1_000_000..1_000_000 + 4 * FRAME as i32).collect();
        let framed = Framed::new(&near);
        assert!(framed.words.len() * 8 <= 4 * FRAME + 6 * 8);
    }
}
