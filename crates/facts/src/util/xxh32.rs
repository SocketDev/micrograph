const PRIME1: u32 = 0x9e37_79b1;
const PRIME2: u32 = 0x85eb_ca77;
const PRIME3: u32 = 0xc2b2_ae3d;
const PRIME4: u32 = 0x27d4_eb2f;
const PRIME5: u32 = 0x1656_67b1;

fn round(acc: u32, lane: u32) -> u32 {
    acc.wrapping_add(lane.wrapping_mul(PRIME2))
        .rotate_left(13)
        .wrapping_mul(PRIME1)
}

fn lane(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// XXH32 with seed 0, as the xxHash specification (0.2.0) gives it.
pub fn xxh32(bytes: &[u8]) -> u32 {
    let length = bytes.len();
    let mut at = 0;
    let mut acc = if length >= 16 {
        let mut v1 = PRIME1.wrapping_add(PRIME2);
        let mut v2 = PRIME2;
        let mut v3 = 0u32;
        let mut v4 = 0u32.wrapping_sub(PRIME1);
        while at + 16 <= length {
            v1 = round(v1, lane(bytes, at));
            v2 = round(v2, lane(bytes, at + 4));
            v3 = round(v3, lane(bytes, at + 8));
            v4 = round(v4, lane(bytes, at + 12));
            at += 16;
        }
        v1.rotate_left(1)
            .wrapping_add(v2.rotate_left(7))
            .wrapping_add(v3.rotate_left(12))
            .wrapping_add(v4.rotate_left(18))
    } else {
        PRIME5
    };
    acc = acc.wrapping_add(length as u32);
    while at + 4 <= length {
        acc = acc
            .wrapping_add(lane(bytes, at).wrapping_mul(PRIME3))
            .rotate_left(17)
            .wrapping_mul(PRIME4);
        at += 4;
    }
    while at < length {
        acc = acc
            .wrapping_add(u32::from(bytes[at]).wrapping_mul(PRIME5))
            .rotate_left(11)
            .wrapping_mul(PRIME1);
        at += 1;
    }
    acc ^= acc >> 15;
    acc = acc.wrapping_mul(PRIME2);
    acc ^= acc >> 13;
    acc = acc.wrapping_mul(PRIME3);
    acc ^= acc >> 16;
    acc
}

#[cfg(test)]
mod tests {
    use super::xxh32;

    // xxHash's sanity buffer (cli/xsum_sanity_check.c, XSUM_fillTestBuffer).
    fn sanity_buffer(length: usize) -> Vec<u8> {
        let mut generator: u64 = 2_654_435_761;
        (0..length)
            .map(|_| {
                let byte = (generator >> 56) as u8;
                generator = generator.wrapping_mul(11_400_714_785_074_694_797);
                byte
            })
            .collect()
    }

    #[test]
    fn digests_the_sanity_buffer_as_xxhash_does() {
        for (length, digest) in [
            (0, 0x02cc_5d05),
            (1, 0xcf65_b03e),
            (14, 0x1208_e7e2),
            (222, 0x5bd1_1dbd),
        ] {
            assert_eq!(xxh32(&sanity_buffer(length)), digest);
        }
    }
}
