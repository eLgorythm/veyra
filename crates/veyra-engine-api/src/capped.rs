//! A small insertion-ordered, capped map: oldest-first eviction
//! when either the entry cap or the byte cap is exceeded.
//!
//! (M47 Phase 3 — the same oldest-first shape as `MemoryCache`
//! in veyra-net, but generic over the value type, with the byte
//! size supplied by the caller at insert: the stored value — a
//! parsed `Stylesheet` — does not know its source size.)
//!
//! Caps for the engine's per-context sheet/script memos, derived
//! from the resource loader's own caps, so they can never evict
//! the current document's entries: the loader refuses a 65th
//! resource and refuses any load whose fetched bytes total over
//! 32 MiB (see `ResourceLoader`). A single loadable document's
//! sheets (or scripts) are therefore at most 64 entries / 32 MiB
//! of source — the caps only bind for accumulation across
//! documents and contexts, i.e. they are a backstop, not a
//! behavior change.

/// Maximum cached stylesheets (or scripts) per browser context.
/// One loadable document has at most 64 subresources total,
/// sheets and scripts included.
pub const MAX_CACHED_ENTRIES_PER_CONTEXT: usize = 64;

/// Maximum cached stylesheet (or script) source bytes per
/// browser context. One loadable document's fetched bytes total
/// at most 32 MiB.
pub const MAX_CACHED_BYTES_PER_CONTEXT: usize = 32 * 1024 * 1024;

/// Insertion-ordered map with oldest-first eviction. `bytes` is
/// the caller-measured size of the value (for a stylesheet, its
/// source CSS length; for a script, its source JS length) —
/// a lower bound on the parsed value's real size, documented at
/// each call site.
pub struct CappedMap<K, V> {
    entries: Vec<(K, V, usize)>,
    max_entries: usize,
    max_bytes: usize,
    bytes: usize,
}

impl<K: PartialEq + Clone, V> CappedMap<K, V> {
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        CappedMap {
            entries: Vec::new(),
            max_entries,
            max_bytes,
            bytes: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Caller-measured bytes currently held.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn get(&self, key: &K) -> Option<&V> {
        self.entries
            .iter()
            .find(|(k, _, _)| k == key)
            .map(|(_, v, _)| v)
    }

    /// Insert (replacing any entry with the same key), then
    /// evict oldest-first while over either cap. A single value
    /// larger than the whole byte cap is never stored (same rule
    /// as `MemoryCache::put`); for loader-fed inserts that
    /// cannot happen (5 MiB per resource, 32 MiB per document).
    pub fn insert(&mut self, key: K, value: V, bytes: usize) {
        if bytes > self.max_bytes {
            return;
        }
        if let Some(pos) = self.entries.iter().position(|(k, _, _)| *k == key) {
            let (_, _, old_bytes) = self.entries.remove(pos);
            self.bytes -= old_bytes;
        }
        self.bytes += bytes;
        self.entries.push((key, value, bytes));
        while self.entries.len() > self.max_entries || self.bytes > self.max_bytes {
            if self.entries.is_empty() {
                break;
            }
            let (_, _, old_bytes) = self.entries.remove(0);
            self.bytes -= old_bytes;
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.entries.iter().map(|(k, v, _)| (k, v))
    }

    /// Retain only entries whose key satisfies `pred`, adjusting
    /// the byte accounting. (M94: selective retain of the
    /// per-context sheet/script memos across navigations — the
    /// wipe drops only entries no live tab still references.)
    pub fn retain(&mut self, mut pred: impl FnMut(&K) -> bool) {
        self.entries.retain(|(k, _, _)| pred(k));
        self.bytes = self.entries.iter().map(|(_, _, b)| *b).sum();
    }

    /// Remove the entry for `key`, adjusting the byte
    /// accounting; returns the removed value, if any. (M94: a
    /// failed re-fetch evicts the stale sheet/script entry so
    /// a 404 un-applies the sheet, as the old whole-map
    /// remove did.)
    pub fn remove(&mut self, key: &K) -> Option<V> {
        if let Some(pos) = self.entries.iter().position(|(k, _, _)| k == key) {
            let (_, v, b) = self.entries.remove(pos);
            self.bytes -= b;
            Some(v)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// M47 Phase 3: count eviction is oldest-first.
    #[test]
    fn capped_map_evicts_oldest_by_count() {
        let mut m: CappedMap<String, u32> = CappedMap::new(2, 1024);
        m.insert("a".to_string(), 1, 10);
        m.insert("b".to_string(), 2, 10);
        m.insert("c".to_string(), 3, 10);
        assert_eq!(m.len(), 2);
        assert_eq!(m.bytes(), 20);
        assert!(m.get(&"a".to_string()).is_none());
        assert_eq!(m.get(&"b".to_string()), Some(&2));
        assert_eq!(m.get(&"c".to_string()), Some(&3));
    }

    /// M47 Phase 3: byte eviction is oldest-first, and a
    /// replace keeps one entry with the new byte size.
    #[test]
    fn capped_map_evicts_oldest_by_bytes_and_replace_keeps_one() {
        let mut m: CappedMap<String, u32> = CappedMap::new(64, 100);
        m.insert("a".to_string(), 1, 60);
        m.insert("b".to_string(), 2, 60);
        assert_eq!(m.len(), 1);
        assert_eq!(m.bytes(), 60);
        assert!(m.get(&"a".to_string()).is_none());
        assert_eq!(m.get(&"b".to_string()), Some(&2));

        m.insert("b".to_string(), 3, 30);
        assert_eq!(m.len(), 1);
        assert_eq!(m.bytes(), 30);
        assert_eq!(m.get(&"b".to_string()), Some(&3));
    }

    /// M47 Phase 3: a single value larger than the whole byte
    /// cap is never stored.
    #[test]
    fn capped_map_refuses_oversize_single_value() {
        let mut m: CappedMap<String, u32> = CappedMap::new(64, 100);
        m.insert("a".to_string(), 1, 101);
        assert_eq!(m.len(), 0);
        assert_eq!(m.bytes(), 0);
    }

    /// M47 Phase 3: iteration is in insertion order (the order
    /// `run_scripts` collects script sources in).
    #[test]
    fn capped_map_iter_is_insertion_ordered() {
        let mut m: CappedMap<String, u32> = CappedMap::new(64, 1024);
        m.insert("a".to_string(), 1, 10);
        m.insert("b".to_string(), 2, 10);
        let keys: Vec<&String> = m.iter().map(|(k, _)| k).collect();
        assert_eq!(keys, vec!["a", "b"]);
    }

    /// M94: retain drops only the rejected keys and re-derives
    /// the byte accounting (insertion order preserved).
    #[test]
    fn capped_map_retain_drops_rejected_and_recounts_bytes() {
        let mut m: CappedMap<String, u32> = CappedMap::new(64, 1024);
        m.insert("a".to_string(), 1, 10);
        m.insert("b".to_string(), 2, 20);
        m.insert("c".to_string(), 3, 30);
        m.retain(|k| k != "b");
        assert_eq!(m.len(), 2);
        assert_eq!(m.bytes(), 40);
        assert!(m.get(&"b".to_string()).is_none());
        assert_eq!(m.get(&"a".to_string()), Some(&1));
        assert_eq!(m.get(&"c".to_string()), Some(&3));
    }

    /// M94: remove drops the entry and re-derives the byte
    /// accounting; removing a missing key is a no-op.
    #[test]
    fn capped_map_remove_drops_entry_and_recounts_bytes() {
        let mut m: CappedMap<String, u32> = CappedMap::new(64, 1024);
        m.insert("a".to_string(), 1, 10);
        m.insert("b".to_string(), 2, 20);
        m.insert("c".to_string(), 3, 30);
        assert_eq!(m.remove(&"b".to_string()), Some(2));
        assert_eq!(m.len(), 2);
        assert_eq!(m.bytes(), 40);
        assert!(m.get(&"b".to_string()).is_none());
        assert_eq!(m.remove(&"b".to_string()), None);
        assert_eq!(m.len(), 2);
        assert_eq!(m.bytes(), 40);
    }
}
