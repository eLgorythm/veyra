//! Decoded-image cache: (browser context, absolute URL) → decoded
//! image.
//!
//! Per-`Engine` (shared across navigations until cleared by
//! `Engine::clear_data`). A second document referencing the same
//! image URL reuses the decoded pixels without fetching or decoding
//! again. Images are reference-counted (`Rc`) because the same
//! pixels are referenced from both the cache and the display list.
//!
//! M42: the key is `(context, url)` — an image URL fetched in
//! context A and the same URL fetched in context B are different
//! entries, because the two fetches can carry different cookies
//! and return different bytes. The paint/layout engines take the
//! ACTIVE context's slice via `entries_for` / `sizes_for`.
//!
//! M47 Phase 3: decoded bytes are capped — see
//! `IMAGE_CACHE_MAX_BYTES` and `evict_except`. The whole-map
//! `entries()` / `sizes()` accessors were deleted (zero call
//! sites; the per-context `_for` variants are the sanctioned
//! view).

use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use crate::image::DecodedImage;

/// Byte cap for decoded pixels (M47 Phase 3). Measured:
/// Wikipedia decodes 42 images / 11,836,764 bytes (~11.3 MiB)
/// — 35% of this cap. The value matches the resource loader's
/// 32 MiB per-document total, so a single document's images can
/// never be evicted by the cap alone; it bounds accumulation
/// across navigations (distinct image URLs). Eviction is
/// oldest-first (the `MemoryCache` FIFO shape in veyra-net) and
/// runs before batch 2 of a navigation — see `evict_except`.
pub const IMAGE_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Default)]
pub struct ImageCache {
    entries: HashMap<(String, String), Rc<DecodedImage>>,
    /// Insertion order, oldest first (for oldest-first eviction).
    order: VecDeque<(String, String)>,
    /// Sum of `rgba.len()` over `entries`.
    bytes: usize,
}

impl ImageCache {
    pub fn new() -> Self {
        ImageCache::default()
    }

    pub fn get(&self, context: &str, url: &str) -> Option<Rc<DecodedImage>> {
        self.entries
            .get(&(context.to_string(), url.to_string()))
            .cloned()
    }

    /// Insert or replace the image for `(context, url)`.
    /// Insertion is unconditional — eviction is explicit, via
    /// `evict_except` before batch 2 of a navigation, so the
    /// current document's own images are never evicted by an
    /// insert.
    pub fn insert(&mut self, context: String, url: String, img: Rc<DecodedImage>) {
        let key = (context, url);
        if let Some(old) = self.entries.get(&key) {
            self.bytes -= old.rgba.len();
            self.order.retain(|k| *k != key);
        }
        self.bytes += img.rgba.len();
        self.entries.insert(key.clone(), img);
        self.order.push_back(key);
    }

    /// Intrinsic size (width, height) when the URL is cached in
    /// the given context.
    pub fn intrinsic_size(&self, context: &str, url: &str) -> Option<(u32, u32)> {
        self.entries
            .get(&(context.to_string(), url.to_string()))
            .map(|img| (img.width, img.height))
    }

    /// Evict oldest-first until `bytes <= max_bytes`, never
    /// evicting a `protected` entry. The engine calls this
    /// before batch 2 of a navigation with the current
    /// document's image URLs protected: evicting them would
    /// blank images on the page being loaded. When every entry
    /// is protected (or the cache holds one image larger than
    /// the cap) the cache may exceed the cap until the next
    /// navigation evicts it — display correctness wins over
    /// the cap, and the loader already caps each fetched
    /// resource at 5 MiB encoded.
    pub fn evict_except(
        &mut self,
        protected: &HashSet<(String, String)>,
        max_bytes: usize,
    ) {
        let mut i = 0;
        while self.bytes > max_bytes && i < self.order.len() {
            if protected.contains(&self.order[i]) {
                i += 1;
                continue;
            }
            let key = self.order.remove(i).expect("i < len");
            if let Some(img) = self.entries.remove(&key) {
                self.bytes -= img.rgba.len();
            }
            // Do not advance `i`: the next entry shifted into
            // this position.
        }
    }

    /// Decoded bytes currently held (sum of `rgba.len()`).
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }

    /// M203 (A200-M4): drop every entry of one browser
    /// context (context dispose) — its decoded images were
    /// fetched under that context's cookies and must not
    /// outlive it.
    pub fn drop_context(&mut self, context: &str) {
        self.entries.retain(|(ctx, _), img| {
            if ctx == context {
                self.bytes -= img.rgba.len();
                false
            } else {
                true
            }
        });
        self.order.retain(|(ctx, _)| ctx != context);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The given context's (URL, image) pairs — the slice the
    /// paint engine of the active tab takes (M42).
    pub fn entries_for(&self, context: &str) -> HashMap<String, Rc<DecodedImage>> {
        self.entries
            .iter()
            .filter(|((ctx, _), _)| ctx == context)
            .map(|((_, url), img)| (url.clone(), img.clone()))
            .collect()
    }

    /// The given context's (URL, size) pairs (M42).
    pub fn sizes_for(&self, context: &str) -> HashMap<String, (u32, u32)> {
        self.entries
            .iter()
            .filter(|((ctx, _), _)| ctx == context)
            .map(|((_, url), img)| (url.clone(), (img.width, img.height)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_roundtrip_and_clear() {
        let mut cache = ImageCache::new();
        assert!(cache.is_empty());
        let img = Rc::new(DecodedImage {
            width: 4,
            height: 3,
            rgba: vec![0; 4 * 3 * 4],
        });
        cache.insert("default".to_string(), "https://example.com/a.png".to_string(), img);
        assert_eq!(cache.len(), 1);
        assert_eq!(
            cache.intrinsic_size("default", "https://example.com/a.png"),
            Some((4, 3))
        );
        assert!(cache.get("default", "https://example.com/b.png").is_none());
        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn cache_is_partitioned_by_context() {
        let mut cache = ImageCache::new();
        let img_a = Rc::new(DecodedImage {
            width: 4,
            height: 3,
            rgba: vec![0; 4 * 3 * 4],
        });
        let img_b = Rc::new(DecodedImage {
            width: 8,
            height: 6,
            rgba: vec![0; 8 * 6 * 4],
        });
        cache.insert("ctx-1".to_string(), "https://example.com/a.png".to_string(), img_a);
        cache.insert("ctx-2".to_string(), "https://example.com/a.png".to_string(), img_b);
        // Same URL, different bytes per context.
        assert_eq!(cache.intrinsic_size("ctx-1", "https://example.com/a.png"), Some((4, 3)));
        assert_eq!(cache.intrinsic_size("ctx-2", "https://example.com/a.png"), Some((8, 6)));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.entries_for("ctx-1").len(), 1);
        assert_eq!(cache.sizes_for("ctx-2").len(), 1);
    }

    /// M203 A200-M4: dispose drops only that context.
    #[test]
    fn m203_drop_context() {
        let mut cache = ImageCache::new();
        cache.insert("ctx-1".to_string(), "https://example.com/a.png".to_string(), small_img(4, 3));
        cache.insert("ctx-2".to_string(), "https://example.com/a.png".to_string(), small_img(8, 6));
        let before = cache.bytes();
        cache.drop_context("ctx-1");
        assert_eq!(cache.len(), 1);
        assert!(cache.get("ctx-1", "https://example.com/a.png").is_none());
        assert!(cache.get("ctx-2", "https://example.com/a.png").is_some());
        assert_eq!(cache.bytes(), before - 4 * 3 * 4);
        cache.drop_context("ctx-1"); // idempotent
        assert_eq!(cache.len(), 1);
    }

    fn small_img(w: u32, h: u32) -> Rc<DecodedImage> {
        Rc::new(DecodedImage {
            width: w,
            height: h,
            rgba: vec![0; (w * h * 4) as usize],
        })
    }

    /// M47 Phase 3: eviction is oldest-first, and a re-insert
    /// of the same key keeps byte accounting exact (no double
    /// count, no phantom entry in the eviction order).
    #[test]
    fn evict_except_oldest_first_and_replace_keeps_bytes_exact() {
        let mut cache = ImageCache::new();
        // 5x2 RGBA = 40 bytes each.
        cache.insert("default".to_string(), "https://example.com/a.png".to_string(), small_img(5, 2));
        cache.insert("default".to_string(), "https://example.com/b.png".to_string(), small_img(5, 2));
        cache.insert("default".to_string(), "https://example.com/c.png".to_string(), small_img(5, 2));
        assert_eq!(cache.bytes(), 120);
        cache.evict_except(&HashSet::new(), 100);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.bytes(), 80);
        assert!(cache.get("default", "https://example.com/a.png").is_none());
        assert!(cache.get("default", "https://example.com/b.png").is_some());
        assert!(cache.get("default", "https://example.com/c.png").is_some());

        // Replace b with a bigger image: bytes track the new size,
        // the order keeps one entry for b (eviction must not drop
        // b twice or leave a stale order entry).
        cache.insert("default".to_string(), "https://example.com/b.png".to_string(), small_img(5, 4));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.bytes(), 120);
        cache.evict_except(&HashSet::new(), 100);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.bytes(), 80);
        // c is oldest now (b was re-inserted last); c goes.
        assert!(cache.get("default", "https://example.com/c.png").is_none());
        assert!(cache.get("default", "https://example.com/b.png").is_some());

        cache.clear();
        assert_eq!(cache.bytes(), 0);
        assert!(cache.is_empty());
    }

    /// M47 Phase 3: protected entries are never evicted, even
    /// when they are the oldest — and an all-protected cache may
    /// exceed the cap until the next navigation (display
    /// correctness wins).
    #[test]
    fn evict_except_never_evicts_protected() {
        let mut cache = ImageCache::new();
        cache.insert("default".to_string(), "https://example.com/a.png".to_string(), small_img(5, 2));
        cache.insert("default".to_string(), "https://example.com/b.png".to_string(), small_img(5, 2));
        cache.insert("default".to_string(), "https://example.com/c.png".to_string(), small_img(5, 2));
        let mut protected = HashSet::new();
        protected.insert((
            "default".to_string(),
            "https://example.com/a.png".to_string(),
        ));
        cache.evict_except(&protected, 100);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.bytes(), 80);
        assert!(cache.get("default", "https://example.com/a.png").is_some());
        assert!(cache.get("default", "https://example.com/b.png").is_none());
        assert!(cache.get("default", "https://example.com/c.png").is_some());

        // Everything protected: nothing evicted, cap exceeded.
        let mut all = HashSet::new();
        all.insert(("default".to_string(), "https://example.com/a.png".to_string()));
        all.insert(("default".to_string(), "https://example.com/c.png".to_string()));
        cache.insert("default".to_string(), "https://example.com/d.png".to_string(), small_img(5, 4));
        all.insert(("default".to_string(), "https://example.com/d.png".to_string()));
        assert_eq!(cache.bytes(), 160);
        cache.evict_except(&all, 100);
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.bytes(), 160);
    }
}
