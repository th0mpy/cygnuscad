//! A quick hash for tables of names.
//!
//! The standard one withstands keys made to collide, which costs time on every
//! lookup. Names come from the user's own design, so that is not needed here.

use std::hash::{BuildHasherDefault, Hasher};

pub type NameMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<NameHasher>>;
pub type NameSet<K> = std::collections::HashSet<K, BuildHasherDefault<NameHasher>>;

#[derive(Default)]
pub struct NameHasher(u64);

impl NameHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        // Both halves of the product, so that every bit counts.
        let product = u128::from(self.0 ^ word ^ 0x9e37_79b9_7f4a_7c15) * 0xd6e8_feb8_6659_fd93;
        self.0 = product as u64 ^ (product >> 64) as u64;
    }
}

impl Hasher for NameHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut words = bytes.chunks_exact(8);
        for w in &mut words {
            self.add(u64::from_le_bytes(w.try_into().expect("a chunk has 8 bytes")));
        }
        let rest = words.remainder();
        if !rest.is_empty() {
            let mut last = [0; 8];
            last[..rest.len()].copy_from_slice(rest);
            last[7] = rest.len() as u8;
            self.add(u64::from_le_bytes(last));
        }
    }

    #[inline]
    fn write_u8(&mut self, n: u8) {
        self.add(u64::from(n));
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::Hash;

    #[test]
    fn tells_names_apart() {
        let hash = |s: &str| {
            let mut h = NameHasher::default();
            s.hash(&mut h);
            h.finish()
        };
        let names: Vec<String> = (0..4000).map(|i| format!("_name_{i}")).collect();
        let all: std::collections::HashSet<u64> = names.iter().map(|n| hash(n)).collect();
        assert_eq!(all.len(), names.len());
        let slots: std::collections::HashSet<u64> = all.iter().map(|h| h % 4096).collect();
        assert!(slots.len() > 2400, "{} of 4096 slots are used", slots.len());
        assert_ne!(hash("a"), hash("a\0"));
    }
}
