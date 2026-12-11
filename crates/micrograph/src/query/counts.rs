use std::fmt;

use num_bigint::BigUint;

use crate::util::bytes::HeapBytes;
use crate::work::Work;

pub use crate::util::js::MAX_SAFE_INTEGER;

/// A path count as `GraphCount` holds it: a double while exact, a big
/// integer from the first sum that would leave the doubles' exact range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Count {
    Small(u64),
    Big(BigUint),
}

impl HeapBytes for Count {
    fn heap_bytes(&self) -> usize {
        match self {
            Count::Small(_) => 0,
            Count::Big(big) => big.bits().div_ceil(64) as usize * size_of::<u64>(),
        }
    }
}

impl Default for Count {
    fn default() -> Self {
        Count::Small(0)
    }
}

impl Count {
    pub fn zero() -> Count {
        Count::Small(0)
    }

    pub fn add(&self, other: &Count) -> Count {
        if let (Count::Small(a), Count::Small(b)) = (self, other) {
            let sum = a + b;
            if sum <= MAX_SAFE_INTEGER {
                return Count::Small(sum);
            }
        }
        Count::Big(self.big() + other.big())
    }

    pub fn big(&self) -> BigUint {
        match self {
            Count::Small(value) => BigUint::from(*value),
            Count::Big(value) => value.clone(),
        }
    }

    /// Machine words, as B1 charges a count added.
    pub fn words(&self) -> usize {
        match self {
            Count::Small(_) => 1,
            Count::Big(big) => big.bits().div_ceil(64).max(1) as usize,
        }
    }

    pub fn is_zero(&self) -> bool {
        match self {
            Count::Small(value) => *value == 0,
            Count::Big(value) => value.bits() == 0,
        }
    }
}

impl fmt::Display for Count {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Count::Small(value) => write!(formatter, "{value}"),
            Count::Big(value) => write!(formatter, "{value}"),
        }
    }
}

// Decimal formatting is superlinear in the digits; huge counts are shown by
// bit length.
pub fn sized(count: &BigUint) -> String {
    if count.bits() <= 64 {
        count.to_string()
    } else {
        format!("about 2^{}", count.bits() - 1)
    }
}

pub fn affords(work: &Work, steps: &BigUint) -> bool {
    let left = work.left();
    left == f64::INFINITY || *steps <= BigUint::from(left.floor() as u128)
}

#[cfg(test)]
mod tests {
    use super::{Count, MAX_SAFE_INTEGER};

    #[test]
    fn adds_as_doubles_while_exact() {
        assert_eq!(Count::Small(2).add(&Count::Small(3)), Count::Small(5));
        let edge = Count::Small(MAX_SAFE_INTEGER).add(&Count::Small(0));
        assert_eq!(edge, Count::Small(MAX_SAFE_INTEGER));
        let past = Count::Small(MAX_SAFE_INTEGER).add(&Count::Small(1));
        assert!(matches!(past, Count::Big(_)));
        assert_eq!(past.to_string(), "9007199254740992");
        assert!(matches!(past.add(&Count::zero()), Count::Big(_)));
    }
}
