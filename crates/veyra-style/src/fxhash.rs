//! FxHash: a fast, non-cryptographic hasher (the rustc-hash
//! algorithm), hand-rolled so no new dependency is needed.
//!
//! Used ONLY for the per-element computed-style value maps
//! (`ComputedStyle::values`), whose keys are engine-internal
//! `PropertyId` enums — never for anything security-sensitive
//! or attacker-controlled. The M11 evaluation (§6.7) deferred
//! this until a profile showed map lookups as a hotspot; the
//! M12 Fase C profile did (the 72-property loop is ~80% of a
//! style recompute, and its inserts + parent lookups hash every
//! `PropertyId` with std SipHash).
//!
//! `HashMap` iteration order is not observable here:
//! `dump_style_map` (the M11 style-hash test) sorts properties
//! by name before hashing, so switching hashers cannot move a
//! hash.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// The FxHash multiplier (rustc-hash `SEED`).
const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;

/// FxHash hasher: `rotate_left(5) ^ word`, times the seed.
/// Zero-initialized (unlike std's randomly-seeded SipHash —
/// deterministic across runs, which is fine for an internal map).
#[derive(Default)]
pub struct FxHasher {
    hash: u64,
}

impl FxHasher {
    #[inline]
    fn add_to_hash(&mut self, word: u64) {
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(SEED);
    }
}

impl Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        // Chunked like rustc-hash: u64 words, then a u32 / u16 /
        // u8 tail. (`PropertyId` hashes go through `write_u32`,
        // not this path — this covers `str` / byte-slice keys.)
        let mut rest = bytes;
        while rest.len() >= 8 {
            self.add_to_hash(u64::from_le_bytes(rest[..8].try_into().unwrap()));
            rest = &rest[8..];
        }
        if rest.len() >= 4 {
            self.add_to_hash(u32::from_le_bytes(rest[..4].try_into().unwrap()) as u64);
            rest = &rest[4..];
        }
        if rest.len() >= 2 {
            self.add_to_hash(u16::from_le_bytes(rest[..2].try_into().unwrap()) as u64);
            rest = &rest[2..];
        }
        if let Some(&byte) = rest.first() {
            self.add_to_hash(byte as u64);
        }
    }

    #[inline]
    fn write_u8(&mut self, n: u8) {
        self.add_to_hash(n as u64);
    }

    #[inline]
    fn write_u16(&mut self, n: u16) {
        self.add_to_hash(n as u64);
    }

    #[inline]
    fn write_u32(&mut self, n: u32) {
        self.add_to_hash(n as u64);
    }

    #[inline]
    fn write_u64(&mut self, n: u64) {
        self.add_to_hash(n);
    }

    #[inline]
    fn write_usize(&mut self, n: usize) {
        self.add_to_hash(n as u64);
    }

    #[inline]
    fn write_isize(&mut self, n: isize) {
        self.add_to_hash(n as u64);
    }
}

/// A `HashMap` with the Fx hasher.
pub type FxHashMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

/// A pre-sized Fx map (the `with_capacity` equivalent for a
/// custom hasher — `HashMap::with_capacity` always uses the
/// default hasher).
pub fn fx_map_with_capacity<K, V>(capacity: usize) -> FxHashMap<K, V> {
    HashMap::with_capacity_and_hasher(capacity, BuildHasherDefault::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fx_hasher_is_deterministic_and_mixes() {
        let mut a = FxHasher::default();
        a.write_u32(42);
        let mut b = FxHasher::default();
        b.write_u32(42);
        assert_eq!(a.finish(), b.finish());
        let mut c = FxHasher::default();
        c.write_u32(43);
        assert_ne!(a.finish(), c.finish());
        // `write` chunks agree with the word-sized writes.
        let mut d = FxHasher::default();
        d.write(&42u32.to_le_bytes());
        assert_eq!(a.finish(), d.finish());
        let mut e = FxHasher::default();
        e.write(b"hello");
        let mut f = FxHasher::default();
        f.write(b"hello");
        assert_eq!(e.finish(), f.finish());
        let mut g = FxHasher::default();
        g.write(b"hellp");
        assert_ne!(e.finish(), g.finish());
    }

    #[test]
    fn fx_map_behaves_like_a_map() {
        let mut m: FxHashMap<u32, &str> = fx_map_with_capacity(4);
        m.insert(1, "one");
        m.insert(2, "two");
        assert_eq!(m.get(&1), Some(&"one"));
        assert_eq!(m.get(&3), None);
        assert_eq!(m.len(), 2);
    }
}
