pub fn sort_cost(len: usize) -> f64 {
    let len = len as f64;
    (len * len.max(2.0).log2()).ceil()
}

// `others` must be sorted; the bits are cleared as they are listed.
fn sweep(bits: &mut [u64], others: &[i32], out: &mut Vec<i32>) {
    let negative = others.partition_point(|&value| value < 0);
    out.extend_from_slice(&others[..negative]);
    for (at, word) in bits.iter_mut().enumerate() {
        let mut left = std::mem::take(word);
        while left != 0 {
            out.push((at * 64 + left.trailing_zeros() as usize) as i32);
            left &= left - 1;
        }
    }
    out.extend_from_slice(&others[negative..]);
}

/// Merges a node's repeats; values outside the graph keep theirs.
pub struct NodeOrder {
    size: usize,
    bits: Vec<u64>,
    others: Vec<i32>,
}

impl NodeOrder {
    pub fn new(size: usize) -> Self {
        NodeOrder {
            size,
            bits: Vec::new(),
            others: Vec::new(),
        }
    }

    pub fn sort(&mut self, list: &mut Vec<i32>) {
        let words = self.size.div_ceil(64);
        if list.len() < words {
            list.sort_unstable();
            let size = self.size;
            list.dedup_by(|value, last| {
                value == last && usize::try_from(*value).is_ok_and(|node| node < size)
            });
            return;
        }
        if self.bits.is_empty() {
            self.bits = vec![0; words];
        }
        self.others.clear();
        for &value in list.iter() {
            match usize::try_from(value).ok().filter(|&node| node < self.size) {
                Some(node) => self.bits[node / 64] |= 1 << (node % 64),
                None => self.others.push(value),
            }
        }
        self.others.sort_unstable();
        list.clear();
        sweep(&mut self.bits, &self.others, list);
    }
}

/// Distinct values listed ascending; the caller charges each add.
pub struct NodeSet {
    size: usize,
    list: Vec<i32>,
    bits: Vec<u64>,
}

impl NodeSet {
    pub fn new(size: usize) -> Self {
        NodeSet {
            size,
            list: Vec::new(),
            bits: Vec::new(),
        }
    }

    fn node(&self, value: i32) -> Option<usize> {
        usize::try_from(value).ok().filter(|&node| node < self.size)
    }

    pub fn add(&mut self, value: i32) {
        match self.node(value) {
            Some(node) if !self.bits.is_empty() => self.bits[node / 64] |= 1 << (node % 64),
            _ => self.list.push(value),
        }
        let words = self.size.div_ceil(64);
        if self.bits.is_empty() && words > 0 && self.list.len() >= words {
            self.bits = vec![0; words];
            let list = std::mem::take(&mut self.list);
            for value in list {
                match self.node(value) {
                    Some(node) => self.bits[node / 64] |= 1 << (node % 64),
                    None => self.list.push(value),
                }
            }
        }
    }

    pub fn cost(&self) -> f64 {
        sort_cost(self.list.len()) + self.bits.len() as f64
    }

    pub fn sorted(mut self) -> Vec<i32> {
        self.list.sort_unstable();
        self.list.dedup();
        if self.bits.is_empty() {
            return self.list;
        }
        let count: u32 = self.bits.iter().map(|word| word.count_ones()).sum();
        let mut sorted = Vec::with_capacity(count as usize + self.list.len());
        sweep(&mut self.bits, &self.list, &mut sorted);
        sorted
    }
}

#[cfg(test)]
mod tests {
    use super::{NodeOrder, NodeSet, sort_cost};

    #[test]
    fn charges_whole_steps_to_sort() {
        assert!((0..1000).all(|len| sort_cost(len).fract() == 0.0));
        assert_eq!(sort_cost(3), 5.0);
    }

    #[test]
    fn lists_what_it_holds_once_ascending() {
        let values = [70, 3, 0, 69, 64, 63, 5, 3, -2, 100, 71, -2, 1000, -7, 70];
        for size in [0, 1, 64, 71, 200, 5000] {
            for take in 0..=values.len() {
                let mut set = NodeSet::new(size);
                values[..take].iter().for_each(|&value| set.add(value));
                let mut expected = values[..take].to_vec();
                expected.sort_unstable();
                expected.dedup();
                assert_eq!(set.sorted(), expected, "size {size}, {take} values");
            }
        }
    }

    fn expected(list: &[i32], size: usize) -> Vec<i32> {
        let mut sorted = list.to_vec();
        sorted.sort_unstable();
        sorted.dedup_by(|value, last| value == last && (0..size as i32).contains(value));
        sorted
    }

    #[test]
    fn orders_nodes_once_and_others_as_they_repeat() {
        let nodes = [70, 3, 0, 69, 64, 63, 5, 3];
        let outside = [-2, 100, 71, -2, 100, 1000, -7];
        let mut order = NodeOrder::new(71);
        for take in [1, 8] {
            let list: Vec<i32> = nodes[..take].iter().chain(&outside).copied().collect();
            let mut sorted = list.clone();
            order.sort(&mut sorted);
            assert_eq!(sorted, expected(&list, 71));
            let mut again = vec![64, 5];
            order.sort(&mut again);
            assert_eq!(again, [5, 64]);
        }
        let short = [900, 5, -1, 5, -1];
        let mut sorted = short.to_vec();
        NodeOrder::new(1000).sort(&mut sorted);
        assert_eq!(sorted, expected(&short, 1000));
    }
}
