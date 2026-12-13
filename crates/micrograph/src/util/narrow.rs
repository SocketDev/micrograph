use crate::util::bytes::{HeapBytes, exact};

/// Indices below 2^32 in one, two or four bytes each, widened as an index needs.
#[derive(Clone)]
pub enum Narrow {
    U8(Vec<u8>),
    U16(Vec<u16>),
    U32(Vec<u32>),
}

macro_rules! each_width {
    ($narrow:expr, $values:ident => $body:expr) => {
        match $narrow {
            Narrow::U8($values) => $body,
            Narrow::U16($values) => $body,
            Narrow::U32($values) => $body,
        }
    };
}

impl Default for Narrow {
    fn default() -> Self {
        Narrow::U8(Vec::new())
    }
}

impl Narrow {
    /// Room for `count` indices up to `most`, none held.
    pub fn with_capacity(count: usize, most: usize) -> Narrow {
        if most <= usize::from(u8::MAX) {
            Narrow::U8(Vec::with_capacity(count))
        } else if most <= usize::from(u16::MAX) {
            Narrow::U16(Vec::with_capacity(count))
        } else {
            Narrow::U32(Vec::with_capacity(count))
        }
    }

    /// `count` indices of 0, as wide as indices up to `most` need.
    pub fn zeroed(count: usize, most: usize) -> Narrow {
        let mut narrow = Narrow::with_capacity(count, most);
        narrow.resize(count);
        narrow
    }

    /// The largest index it holds without widening.
    pub fn most(&self) -> usize {
        match self {
            Narrow::U8(_) => usize::from(u8::MAX),
            Narrow::U16(_) => usize::from(u16::MAX),
            Narrow::U32(_) => u32::MAX as usize,
        }
    }

    pub fn len(&self) -> usize {
        each_width!(self, values => values.len())
    }

    pub fn get(&self, at: usize) -> usize {
        each_width!(self, values => values[at] as usize)
    }

    fn widen(&mut self, index: usize) {
        debug_assert!(u32::try_from(index).is_ok());
        if index <= self.most() {
            return;
        }
        let mut wider = Narrow::with_capacity(self.len(), index);
        for at in 0..self.len() {
            wider.push(self.get(at));
        }
        *self = wider;
    }

    // Each index is at most `most`, which `widen` made room for.
    #[allow(clippy::cast_possible_truncation)]
    pub fn set(&mut self, at: usize, index: usize) {
        self.widen(index);
        match self {
            Narrow::U8(values) => values[at] = index as u8,
            Narrow::U16(values) => values[at] = index as u16,
            Narrow::U32(values) => values[at] = index as u32,
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    pub fn push(&mut self, index: usize) {
        self.widen(index);
        match self {
            Narrow::U8(values) => values.push(index as u8),
            Narrow::U16(values) => values.push(index as u16),
            Narrow::U32(values) => values.push(index as u32),
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    pub fn insert(&mut self, at: usize, index: usize) {
        self.widen(index);
        match self {
            Narrow::U8(values) => values.insert(at, index as u8),
            Narrow::U16(values) => values.insert(at, index as u16),
            Narrow::U32(values) => values.insert(at, index as u32),
        }
    }

    pub fn reserve_exact(&mut self, more: usize) {
        each_width!(self, values => values.reserve_exact(more));
    }

    /// Drops indices past `len`, or adds indices of 0 up to it.
    pub fn resize(&mut self, len: usize) {
        each_width!(self, values => values.resize(len, 0));
    }

    pub fn shrink_to_fit(&mut self) {
        each_width!(self, values => values.shrink_to_fit());
    }

    pub fn exact(&mut self) {
        each_width!(self, values => exact(values));
    }
}

impl HeapBytes for Narrow {
    fn heap_bytes(&self) -> usize {
        each_width!(self, values => values.heap_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widens_only_for_an_index_it_cannot_hold() {
        let mut narrow = Narrow::default();
        narrow.push(200);
        assert!(matches!(narrow, Narrow::U8(_)));
        narrow.insert(0, 70_000);
        narrow.set(1, 300);
        assert!(matches!(narrow, Narrow::U32(_)));
        assert_eq!((narrow.get(0), narrow.get(1)), (70_000, 300));
        assert!(matches!(Narrow::zeroed(3, 256), Narrow::U16(values) if values == [0; 3]));
    }
}
