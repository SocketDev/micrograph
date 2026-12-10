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
        let negative = self.others.partition_point(|&value| value < 0);
        list.clear();
        list.extend_from_slice(&self.others[..negative]);
        for (at, word) in self.bits.iter_mut().enumerate() {
            let mut left = std::mem::take(word);
            while left != 0 {
                list.push((at * 64 + left.trailing_zeros() as usize) as i32);
                left &= left - 1;
            }
        }
        list.extend_from_slice(&self.others[negative..]);
    }
}

#[cfg(test)]
mod tests {
    use super::NodeOrder;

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
