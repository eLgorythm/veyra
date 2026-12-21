//! Text measurement abstraction.
//!
//! Layout never measures glyphs itself: it asks a `TextMeasurer`.
//! That is what makes the layout deterministic in tests
//! (`FixedMeasurer`) and honest in production: `FallbackMeasurer` is
//! a Unicode-aware *estimator* (documented as such), and
//! `RealFontMeasurer` (feature `real-text`) shapes real fonts with
//! rustybuzz. There is no character-count layout pretending to be
//! glyph measurement.

/// Text measurement. Implementations must never panic; empty text
/// measures 0.
pub trait TextMeasurer {
    /// Width of `text` at `font_size` px.
    fn measure_text(&self, text: &str, font_size: f32, font_family: &str, font_weight: u16) -> f32;
    /// Per-character advances, in the same order as `text.chars()`.
    /// Used for line breaking. The default impl measures per char;
    /// override when a whole-text measurement is cheaper.
    fn char_widths(&self, text: &str, font_size: f32, font_family: &str, font_weight: u16) -> Vec<f32> {
        text.chars()
            .map(|c| {
                let mut s = String::new();
                s.push(c);
                self.measure_text(&s, font_size, font_family, font_weight)
            })
            .collect()
    }
    /// Line height for a font size (used when computed line-height is
    /// `normal`).
    fn line_height(&self, font_size: f32) -> f32 {
        font_size * 1.2
    }
    /// Distance from the top of the line box to the alphabetic baseline.
    fn baseline_offset(&self, font_size: f32) -> f32 {
        font_size * 0.8
    }
    /// Line height for a concrete family/weight. Default: same as
    /// `line_height` (family-independent measurers override nothing).
    fn line_height_for(&self, font_size: f32, _font_family: &str, _font_weight: u16) -> f32 {
        self.line_height(font_size)
    }
    /// Baseline offset for a concrete family/weight.
    fn baseline_offset_for(&self, font_size: f32, _font_family: &str, _font_weight: u16) -> f32 {
        self.baseline_offset(font_size)
    }
    /// Snapshot of the M14 internal counters (real-text
    /// profiling). Default: all zeros — only
    /// `RealFontMeasurer` records counters.
    fn measurer_stats(&self) -> MeasurerStats {
        MeasurerStats::default()
    }
    /// Zero the M14 internal counters. Default: no-op.
    fn reset_measurer_stats(&self) {}
}

/// Cumulative internal counters for `RealFontMeasurer` (M14).
/// Plain `u64` fields — the measurer holds them in a `Cell`
/// (layout is single-threaded), NOT `PhaseTimer`s: layout calls
/// `measure_text` ~46k times per layout-10000 run, and a timer
/// per call would add ~92k timer invocations. The split is the
/// point of M14: it distinguishes "font query" (resolve),
/// "face parse" (`Face::from_slice`), "shaping"
/// (`rustybuzz::shape`), and "metrics" (`face_metrics`),
/// because the fix differs per culprit (Word Cache vs face
/// cache vs metrics cache). Defined at top level (not behind
/// `real-text`) so the `TextMeasurer` trait can expose it with
/// a zero default.
///
/// M16 adds the word-cache counters (`word_cache_hits` /
/// `word_cache_misses` / `word_cache_clears`): counts only, no
/// nanos — a lookup is ~100 ns; the proof is the hit rate,
/// and the shape counter shows the shaping actually saved.
/// `total_nanos()` still covers only the four timed counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MeasurerStats {
    /// `resolve()` calls (font query, cache hit or miss) and
    /// their total time.
    pub resolve_calls: u64,
    pub resolve_nanos: u64,
    /// `rustybuzz::Face::from_slice` calls (M14: inside
    /// `shape_width` / `char_widths`, once per word; M15: once
    /// per distinct font file, at resolve time — the face
    /// cache) and their total time.
    pub face_parse_calls: u64,
    pub face_parse_nanos: u64,
    /// `rustybuzz::shape` calls (buffer + shaping + advance
    /// sum) and their total time.
    pub shape_calls: u64,
    pub shape_nanos: u64,
    /// `face_metrics()` calls (ttf-parser metrics, serving
    /// `line_height_for` / `baseline_offset_for`) and their
    /// total time.
    pub metrics_calls: u64,
    pub metrics_nanos: u64,
    /// M16 word-cache lookups in `measure_text` that hit /
    /// missed, and whole-map clears (cap reached). The hit
    /// rate is the PROOF the cache works — a fast median with
    /// a low hit rate is not a pass.
    pub word_cache_hits: u64,
    pub word_cache_misses: u64,
    pub word_cache_clears: u64,
    /// M17 Fase 1 resolve sub-counters: the
    /// `to_ascii_lowercase()` key-build and the single
    /// `cache.borrow().get` lookup inside `resolve_inner`,
    /// timed separately from the wrapping `resolve_nanos`
    /// (which also covers instrumentation + `Rc` clone +
    /// borrow). The residual (`resolve_nanos` − key −
    /// lookup) is MEASURED, not assumed — if it dominates,
    /// the counters themselves are a large part of the
    /// cost, and that is a finding. If the M17 gate fails
    /// these go away again (F4): they cost ~2% on
    /// real-text layout and must not stay behind for a
    /// decision not to fix.
    pub resolve_key_calls: u64,
    pub resolve_key_nanos: u64,
    pub resolve_lookup_calls: u64,
    pub resolve_lookup_nanos: u64,
}

impl MeasurerStats {
    /// Total measured time across all four counters, in ns.
    pub fn total_nanos(&self) -> u64 {
        self.resolve_nanos + self.face_parse_nanos + self.shape_nanos + self.metrics_nanos
    }

    /// Total measured time across all four counters, in ms.
    pub fn total_millis(&self) -> f64 {
        self.total_nanos() as f64 / 1_000_000.0
    }

    /// Add another run's counters into this total (bench
    /// cumulative across fixtures).
    pub fn add_assign(&mut self, other: &Self) {
        self.resolve_calls += other.resolve_calls;
        self.resolve_nanos += other.resolve_nanos;
        self.face_parse_calls += other.face_parse_calls;
        self.face_parse_nanos += other.face_parse_nanos;
        self.shape_calls += other.shape_calls;
        self.shape_nanos += other.shape_nanos;
        self.metrics_calls += other.metrics_calls;
        self.metrics_nanos += other.metrics_nanos;
        self.word_cache_hits += other.word_cache_hits;
        self.word_cache_misses += other.word_cache_misses;
        self.word_cache_clears += other.word_cache_clears;
        self.resolve_key_calls += other.resolve_key_calls;
        self.resolve_key_nanos += other.resolve_key_nanos;
        self.resolve_lookup_calls += other.resolve_lookup_calls;
        self.resolve_lookup_nanos += other.resolve_lookup_nanos;
    }
}

/// Deterministic measurer for tests: every char advances
/// `advance_em * font_size`.
#[derive(Debug, Clone, Copy)]
pub struct FixedMeasurer(pub f32);

impl TextMeasurer for FixedMeasurer {
    fn measure_text(&self, text: &str, font_size: f32, _font_family: &str, _font_weight: u16) -> f32 {
        text.chars().count() as f32 * self.0 * font_size
    }
    fn char_widths(&self, text: &str, font_size: f32, _font_family: &str, _font_weight: u16) -> Vec<f32> {
        vec![self.0 * font_size; text.chars().count()]
    }
}

fn is_combining(cp: u32) -> bool {
    matches!(cp,
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF
        | 0x20D0..=0x20FF | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F)
}

fn is_wide(cp: u32) -> bool {
    matches!(cp,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF
        | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x1FA70..=0x1FAFF
        | 0x20000..=0x2FFFD | 0x30000..=0x3FFFD)
}

/// Unicode-aware width estimator. **NOT real glyph measurement:**
/// wide (East Asian Wide/Fullwidth) and emoji chars count 1.0em,
/// combining marks 0, everything else 0.5em. It keeps line breaking
/// structurally correct (breaks happen at the right places, widths
/// are in the right order of magnitude) but the numbers are estimates.
/// Use `RealFontMeasurer` (feature `real-text`) for real advances.
#[derive(Debug, Clone, Copy, Default)]
pub struct FallbackMeasurer;

impl FallbackMeasurer {
    fn char_em(c: char) -> f32 {
        let cp = c as u32;
        if is_combining(cp) {
            0.0
        } else if is_wide(cp) {
            1.0
        } else {
            0.5
        }
    }
}

impl TextMeasurer for FallbackMeasurer {
    fn measure_text(&self, text: &str, font_size: f32, _font_family: &str, _font_weight: u16) -> f32 {
        text.chars().map(Self::char_em).sum::<f32>() * font_size
    }
    fn char_widths(&self, text: &str, font_size: f32, _font_family: &str, _font_weight: u16) -> Vec<f32> {
        text.chars().map(|c| Self::char_em(c) * font_size).collect()
    }
}

// ---------- Real font measurement (feature `real-text`) ----------

#[cfg(feature = "real-text")]
mod real {
    use super::{FallbackMeasurer, MeasurerStats, TextMeasurer};
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::rc::Rc;
    use std::time::Instant;

    /// A parsed font face, owned by the measurer for the
    /// process lifetime (M15 face cache). `rustybuzz::Face<'a>`
    /// borrows its bytes and there is NO owning constructor
    /// ("data will be referenced, not owned") — so the bytes
    /// are leaked once per distinct font file with
    /// `Box::leak` (safe Rust, zero `unsafe`, zero new
    /// dependencies) and the face is built eagerly at resolve
    /// time. The cost is memory that is never freed, bounded
    /// by the leak accounting on `RealFontMeasurer` (see
    /// `leaked_font_bytes()`): leaked bytes ≤ the sum of the
    /// distinct font files resolved during the process
    /// lifetime. Known, accepted M15 limit: if webfonts ever
    /// land, this design leaks per distinct downloaded font
    /// and will need an evicting cache.
    ///
    /// The face is never cloned per call: `rustybuzz::Face`
    /// is `Clone`, but clone is a DEEP copy of the parsed
    /// GSUB/GPOS tables — the cache stores one face per font
    /// file and shaping borrows `&face`.
    struct CachedFont {
        face: rustybuzz::Face<'static>,
        /// The `fontdb::ID` this face was built from (M16):
        /// the word-cache key needs the resolved face
        /// identity, and carrying it here means `resolve()`
        /// callers get it for free — no second lookup.
        id: fontdb::ID,
    }

    /// Maximum word-cache entries (M16). When full, the whole
    /// map is cleared (documented behavior — no correctness
    /// impact, only re-population). No LRU: over-engineering
    /// for M16. Worst-case memory at cap ≈ 16k × (~100 B/entry
    /// incl. `Rc<str>` words) ≈ 1.6 MB. The cap must exceed
    /// the largest fixture vocabulary (layout-inline: 5,000
    /// distinct words) or the bench thrashes.
    const WORD_CACHE_CAP: usize = 16_384;

    /// M206 (A200-M30): maximum (family, weight) resolve
    /// cache entries. The key is page-controlled CSS
    /// `font-family` text, so distinct bogus families used
    /// to grow the map without bound (each `None` cached
    /// forever). When full the whole map is cleared (the
    /// `WORD_CACHE_CAP` precedent — re-resolve is the only
    /// cost, results are identical).
    const FONT_RESOLVE_CACHE_CAP: usize = 512;

    /// M206 (A200-M30): families longer than this are
    /// resolved but never cached (resolve map or memo) —
    /// a multi-MB `font-family` string must not be retained
    /// as a cache key. Real family lists are far shorter.
    const MAX_FONT_FAMILY_KEY_BYTES: usize = 512;

    /// M206 (A200-M30): maximum distinct faces parsed into
    /// the face registry, and maximum total leaked font
    /// bytes. Faces come from the fixed system fontdb, so
    /// this was bounded by the installed fonts — but a
    /// system with thousands of fonts (or future webfonts)
    /// would leak/parse without limit. Past either cap a
    /// new face resolves to `None` and measurement falls
    /// back to the estimator (honest, never a crash);
    /// already-cached faces keep working.
    const MAX_CACHED_FACES: usize = 256;
    const MAX_LEAKED_FONT_BYTES: usize = 64 * 1024 * 1024;

    /// M206 (A200-M30): word-cache keys longer than this
    /// are shaped directly, never cached — the entry cap
    /// alone did not bound retained key bytes (one entry
    /// could pin a multi-MB text run).
    const MAX_WORD_CACHE_KEY_BYTES: usize = 1024;

    /// Cache key (M16, approved by El): the shaped width is a
    /// pure function of (word, font size, resolved face) — the
    /// current code already shapes each word in isolation, so
    /// this is a pure memoization. `word` is OWNED `Rc<str>`
    /// (M13 idiom): the slice passed to `measure_text` is
    /// borrowed from an atom run and cannot be stored.
    /// `size_bits = font_size.to_bits()`: f32 is not directly
    /// hashable; sizes from `resolve_font_size` are finite and
    /// positive, so bit equality is exact. Size STAYS in the
    /// key (deliberate): shaping is exactly linear in size, so
    /// a unit-width key would also be bit-identical — but it
    /// adds a proof obligation for benefit the bench cannot
    /// measure. `face_id` is the RESOLVED `fontdb::ID`, not
    /// (family, weight): "sans-serif" 400 and "DejaVu Sans"
    /// 400 resolve to the same face and share ONE entry.
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    struct WordKey {
        word: Rc<str>,
        size_bits: u32,
        face_id: fontdb::ID,
    }

    /// Word cache (M16): shaped widths per `WordKey`, inside
    /// `RealFontMeasurer` next to the M15 face registry. Same
    /// `RefCell` pattern. Counters live here (plain fields —
    /// the struct is only touched through the `RefCell`
    /// borrow) and are merged into `MeasurerStats` by
    /// `measurer_stats()`. `reset_counters` zeroes the
    /// counters WITHOUT clearing the map: the bench resets
    /// counters after warmup per fixture and the map must
    /// persist so the timed runs show the steady-state hit
    /// rate.
    struct WordCache {
        map: HashMap<WordKey, f32>,
        hits: u64,
        misses: u64,
        clears: u64,
    }

    impl WordCache {
        fn new() -> Self {
            WordCache {
                map: HashMap::new(),
                hits: 0,
                misses: 0,
                clears: 0,
            }
        }

        fn get(&mut self, key: &WordKey) -> Option<f32> {
            match self.map.get(key) {
                Some(&w) => {
                    self.hits += 1;
                    Some(w)
                }
                None => {
                    self.misses += 1;
                    None
                }
            }
        }

        fn insert(&mut self, key: WordKey, width: f32) {
            if self.map.len() >= WORD_CACHE_CAP {
                self.clear();
            }
            self.map.insert(key, width);
        }

        fn clear(&mut self) {
            self.map.clear();
            self.clears += 1;
        }

        fn reset_counters(&mut self) {
            self.hits = 0;
            self.misses = 0;
            self.clears = 0;
        }
    }

    /// First candidate family present in the database, if any.
    /// `FaceInfo.families` lists (name, language) pairs; the
    /// first is the English US name.
    fn pick_generic_family<'a>(db: &fontdb::Database, candidates: &[&'a str]) -> Option<&'a str> {
        candidates.iter().copied().find(|name| {
            db.faces()
                .any(|face| face.families.iter().any(|f| f.0 == *name))
        })
    }

    /// Real measurement: `fontdb` system-font discovery, `rustybuzz`
    /// shaping for whole-text advances, `ttf-parser` for font metrics
    /// (ascender/descender/line gap). Falls back to
    /// `FallbackMeasurer` whenever a face cannot be resolved — never
    /// panics, never returns 0 for non-empty text that has glyphs.
    pub struct RealFontMeasurer {
        db: fontdb::Database,
        cache: RefCell<HashMap<(String, u16), Option<Rc<CachedFont>>>>,
        /// Face registry, keyed by font identity (M15): two
        /// (family, weight) keys resolving to the same file
        /// ("sans-serif" 400 and "DejaVu Sans" 400) share ONE
        /// leak and ONE parsed Face. `fontdb::ID` is `Copy +
        /// Hash` (fontdb 0.21 — the plan's "FaceId" name does
        /// not exist in 0.21; `ID` is the query result type).
        /// A `None` entry means the file failed to parse —
        /// recorded so a corrupt file is leaked at most once.
        faces: RefCell<HashMap<fontdb::ID, Option<Rc<CachedFont>>>>,
        /// M15 leak accounting: total font bytes leaked by the
        /// face cache (see `leaked_font_bytes()`).
        leaked_bytes: Cell<usize>,
        /// M16 word cache: shaped widths per `WordKey` (see
        /// `WordCache`). Populated on `measure_text` misses,
        /// never cleared except by the cap (see `WORD_CACHE_CAP`).
        word_cache: RefCell<WordCache>,
        /// M17 Fase 2: 1-entry memo of the last resolved
        /// (family, weight) → face. Checked at the top of
        /// `resolve_inner`, BEFORE the key-build, so a hit
        /// skips both the lowercase alloc and the map
        /// lookup. Layout resolves the same (family,
        /// weight) dozens of times in a row (one text run,
        /// one line box), so the hot path is a memo hit.
        /// It cannot go stale: the face registry never
        /// changes after construction (the fontdb is fixed
        /// at `new()`), so (family, weight) → face is a
        /// pure function for the measurer's lifetime.
        /// Only `Some` results are memoized; a `None`
        /// resolve leaves the previous entry in place
        /// (harmless — the family check fails first).
        last_resolve: RefCell<Option<(Rc<str>, u16, Rc<CachedFont>)>>,
        fallback: FallbackMeasurer,
        /// M14 internal counters (see `MeasurerStats`).
        stats: Cell<MeasurerStats>,
    }

    impl RealFontMeasurer {
        pub fn new() -> Self {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            // Generic families (M14): fontdb's built-in defaults
            // are Windows names (Arial, Times New Roman, Courier
            // New, ...) that do not exist on Linux, so a query
            // for `Family::SansSerif` never matches here — and
            // `resolve("sans-serif")` returns `None`. That is the
            // DEFAULT family (`font_family()` returns
            // "sans-serif" when no `font-family` is set), so
            // without this every page without an explicit family
            // silently fell back to estimates even in real-text
            // mode. Map each generic family to the first
            // candidate actually present in the database.
            // Cursive/fantasy have no reliable Linux candidates;
            // their defaults stay (they simply never match here,
            // as before).
            if let Some(fam) = pick_generic_family(
                &db,
                &["DejaVu Sans", "Liberation Sans", "Noto Sans", "Arial"],
            ) {
                db.set_sans_serif_family(fam);
            }
            if let Some(fam) = pick_generic_family(
                &db,
                &["DejaVu Serif", "Liberation Serif", "Noto Serif", "Times New Roman"],
            ) {
                db.set_serif_family(fam);
            }
            if let Some(fam) = pick_generic_family(
                &db,
                &["DejaVu Sans Mono", "Liberation Mono", "Noto Sans Mono", "Courier New"],
            ) {
                db.set_monospace_family(fam);
            }
            RealFontMeasurer {
                db,
                cache: RefCell::new(HashMap::new()),
                faces: RefCell::new(HashMap::new()),
                leaked_bytes: Cell::new(0),
                word_cache: RefCell::new(WordCache::new()),
                last_resolve: RefCell::new(None),
                fallback: FallbackMeasurer,
                stats: Cell::new(MeasurerStats::default()),
            }
        }

        fn record(&self, f: impl FnOnce(&mut MeasurerStats)) {
            let mut s = self.stats.get();
            f(&mut s);
            self.stats.set(s);
        }

        /// Number of faces the database knows about (0 when no system
        /// fonts were found — the measurer then always falls back).
        pub fn face_count(&self) -> usize {
            self.db.faces().count()
        }

        /// Total font bytes leaked by the M15 face cache: the sum
        /// of the distinct font files parsed once and kept for
        /// the process lifetime. Bound: ≤ the sum of the
        /// distinct font files resolved (each file is leaked at
        /// most once — the `faces` registry records parse
        /// failures too, so a corrupt file is never leaked
        /// twice). In the bench this is 1–2 fonts, a few
        /// hundred KB. If webfonts ever land, this leaks per
        /// distinct downloaded font — an evicting cache would
        /// be needed then (known M15 limit, not a hidden one).
        pub fn leaked_font_bytes(&self) -> usize {
            self.leaked_bytes.get()
        }

        /// M206 (A200-M30): resolve-cache entries currently
        /// held (≤ `FONT_RESOLVE_CACHE_CAP`).
        pub fn resolve_cache_len(&self) -> usize {
            self.cache.borrow().len()
        }

        /// M206 (A200-M30): faces currently in the registry
        /// (≤ `MAX_CACHED_FACES`).
        pub fn cached_face_count(&self) -> usize {
            self.faces.borrow().len()
        }

        fn parse_families<'a>(font_family: &'a str) -> Vec<fontdb::Family<'a>> {
            font_family
                .split(',')
                .map(|s| s.trim().trim_matches(|c| c == '"' || c == '\''))
                .filter(|s| !s.is_empty())
                .map(|name| match name.to_ascii_lowercase().as_str() {
                    "serif" => fontdb::Family::Serif,
                    "sans-serif" => fontdb::Family::SansSerif,
                    "monospace" => fontdb::Family::Monospace,
                    "cursive" => fontdb::Family::Cursive,
                    "fantasy" => fontdb::Family::Fantasy,
                    _ => fontdb::Family::Name(name),
                })
                .collect()
        }

        fn resolve(&self, font_family: &str, font_weight: u16) -> Option<Rc<CachedFont>> {
            let started = Instant::now();
            let out = self.resolve_inner(font_family, font_weight);
            self.record(|s| {
                s.resolve_calls += 1;
                s.resolve_nanos += started.elapsed().as_nanos() as u64;
            });
            out
        }

        /// Parse a font file ONCE into the face cache (M15).
        /// The bytes are copied out of fontdb and leaked
        /// (`Box::leak`) so the parsed `Face<'static>` can
        /// outlive the call; the leak is accounted in
        /// `leaked_bytes` at leak time (even if the parse
        /// then fails — the bytes ARE leaked). The
        /// face-parse counter is recorded here: one entry per
        /// distinct font file, not one per word.
        fn build_cached_face(&self, id: fontdb::ID, data: &[u8], index: u32) -> Option<Rc<CachedFont>> {
            // M206 A200-M30: leaked-bytes budget — refuse
            // BEFORE leaking (recorded as a `None` face by
            // the caller, like a parse failure).
            if self.leaked_bytes.get() + data.len() > MAX_LEAKED_FONT_BYTES {
                return None;
            }
            let owned: Box<[u8]> = data.to_vec().into_boxed_slice();
            let leaked: &'static [u8] = Box::leak(owned);
            self.leaked_bytes.set(self.leaked_bytes.get() + leaked.len());
            let parse_started = Instant::now();
            let face = rustybuzz::Face::from_slice(leaked, index);
            self.record(|s| {
                s.face_parse_calls += 1;
                s.face_parse_nanos += parse_started.elapsed().as_nanos() as u64;
            });
            face.map(|face| Rc::new(CachedFont { face, id }))
        }

        /// M17 Fase 2 memo lookup: returns the memoized face
        /// when the incoming (family, weight) matches the
        /// last resolved one. The pointer fast path is ONLY
        /// a shortcut: the same family string from two
        /// allocations must still hit, so a contents
        /// comparison is the fallback — pointer equality
        /// alone would be wrong. The pointers are compared
        /// with equal lengths, and both slices are alive
        /// (the stored one is held by the memo's `Rc`, the
        /// incoming one is borrowed from the caller), so
        /// equal pointer + equal length implies equal bytes.
        fn memo_get(&self, font_family: &str, font_weight: u16) -> Option<Rc<CachedFont>> {
            let memo = self.last_resolve.borrow();
            let (fam, weight, font) = memo.as_ref()?;
            if *weight != font_weight {
                return None;
            }
            let fam_str: &str = fam.as_ref();
            if fam_str.len() == font_family.len() && fam_str.as_ptr() == font_family.as_ptr() {
                return Some(font.clone());
            }
            if fam_str == font_family {
                return Some(font.clone());
            }
            None
        }

        fn memo_put(&self, font_family: &str, font_weight: u16, font: Rc<CachedFont>) {
            // M206 A200-M30: never retain a huge family key.
            if font_family.len() > MAX_FONT_FAMILY_KEY_BYTES {
                return;
            }
            *self.last_resolve.borrow_mut() = Some((Rc::from(font_family), font_weight, font));
        }

        fn resolve_inner(&self, font_family: &str, font_weight: u16) -> Option<Rc<CachedFont>> {
            // M17 Fase 2 (candidate 2 — last-resolve memo,
            // chosen FROM the Fase 1 split: lookup 63ns >
            // key-build 49ns, and the memo removes BOTH on
            // the dominant path; candidate 1 alone would
            // leave the bigger chunk in place). Checked
            // BEFORE the key-build, so a hit skips the
            // lowercase alloc and the map lookup entirely.
            if let Some(hit) = self.memo_get(font_family, font_weight) {
                return Some(hit);
            }
            // M17 Fase 1: sub-counters around the key-build
            // and the single hit-path lookup (Audit 2: the
            // hit path does exactly ONE lookup — the second
            // lookup (`faces` map) and `parse_families` run
            // only on the miss path). The two extra `Instant`s
            // add ~200 ns/call to `resolve_nanos` on this VM
            // (measured — the plan's ~50 ns estimate was
            // wrong; one `Instant` pair costs ~120-140ns
            // here, and F1 adds two of them). The split is
            // reported as shares of that inflated total,
            // with the inflation stated.
            let key_started = Instant::now();
            let key = (font_family.to_ascii_lowercase(), font_weight);
            self.record(|s| {
                s.resolve_key_calls += 1;
                s.resolve_key_nanos += key_started.elapsed().as_nanos() as u64;
            });
            let lookup_started = Instant::now();
            let hit = self.cache.borrow().get(&key).cloned();
            self.record(|s| {
                s.resolve_lookup_calls += 1;
                s.resolve_lookup_nanos += lookup_started.elapsed().as_nanos() as u64;
            });
            if let Some(hit) = hit {
                // M17 Fase 2: the map-hit path MUST update the
                // memo too — otherwise the memo would only
                // ever hold families resolved via a cold miss,
                // and every later map-hit resolve of a family
                // resolved once before warmup would memo-miss
                // forever. (Found by the micro-benchmark:
                // (v) measured the map-hit path, not the memo
                // path, until this line landed.)
                if let Some(font) = &hit {
                    self.memo_put(font_family, font_weight, font.clone());
                }
                return hit;
            }
            let families = Self::parse_families(font_family);
            let families = if families.is_empty() {
                vec![fontdb::Family::SansSerif]
            } else {
                families
            };
            let query = fontdb::Query {
                families: &families,
                weight: fontdb::Weight(font_weight),
                ..Default::default()
            };
            // Failure-path change (M15 A3, output-identical):
            // if `Face::from_slice` returns `None` (corrupt
            // file), `resolve()` returns `None` and the caller
            // falls back to the estimator — exactly as before,
            // only decided once at resolve instead of once per
            // word. No `face_parse` counter entries for corrupt
            // fonts afterwards (the `None` is cached in both
            // maps).
            let loaded = self.db.query(&query).and_then(|id| {
                if let Some(entry) = self.faces.borrow().get(&id) {
                    return entry.clone();
                }
                // M206 A200-M30: face-registry budget. The
                // refusal is NOT recorded in `faces` (the
                // resolve cache below records the `None`
                // per family); a later resolve after a
                // cache clear simply refuses again.
                if self.faces.borrow().len() >= MAX_CACHED_FACES {
                    return None;
                }
                let built: Option<Rc<CachedFont>> = self
                    .db
                    .with_face_data(id, |data, index| self.build_cached_face(id, data, index))
                    .flatten();
                self.faces.borrow_mut().insert(id, built.clone());
                built
            });
            // M206 A200-M30: resolve-cache budget — clear
            // when full (word-cache precedent), never retain
            // a huge family key.
            if key.0.len() <= MAX_FONT_FAMILY_KEY_BYTES {
                let mut cache = self.cache.borrow_mut();
                if cache.len() >= FONT_RESOLVE_CACHE_CAP {
                    cache.clear();
                }
                cache.insert(key, loaded.clone());
            }
            // M17 Fase 2: memoize only `Some` results. A
            // `None` resolve leaves the previous entry in
            // place (harmless — the family check fails
            // first, so a stale entry can never match a
            // different family).
            if let Some(font) = &loaded {
                self.memo_put(font_family, font_weight, font.clone());
            }
            loaded
        }

        /// M15: shapes with the CACHED face (`&font.face`) —
        /// no `Face::from_slice` per call anymore. The face was
        /// parsed once at resolve time; same bytes → same Face
        /// → same shape, so widths are bit-identical to the
        /// per-call-parse path.
        fn shape_width(&self, font: &CachedFont, text: &str, font_size: f32) -> Option<f32> {
            let face = &font.face;
            let shape_started = Instant::now();
            let mut buf = rustybuzz::UnicodeBuffer::new();
            buf.push_str(text);
            let out = rustybuzz::shape(face, &[], buf);
            let upem = face.units_per_em() as f32;
            if upem <= 0.0 {
                self.record(|s| {
                    s.shape_calls += 1;
                    s.shape_nanos += shape_started.elapsed().as_nanos() as u64;
                });
                return None;
            }
            let total: i32 = out.glyph_positions().iter().map(|p| p.x_advance).sum();
            self.record(|s| {
                s.shape_calls += 1;
                s.shape_nanos += shape_started.elapsed().as_nanos() as u64;
            });
            Some(total as f32 / upem * font_size)
        }

        fn face_metrics(&self, font: &CachedFont) -> Option<(f32, f32)> {
            let started = Instant::now();
            let out = self.face_metrics_inner(font);
            self.record(|s| {
                s.metrics_calls += 1;
                s.metrics_nanos += started.elapsed().as_nanos() as u64;
            });
            out
        }

        /// M15 Part B: metrics off the cached rustybuzz Face
        /// via `Deref` to `ttf_parser::Face` — same bytes, same
        /// tables as the fresh-parse path, so the values are
        /// identical (proven by
        /// `metrics_parity_via_cached_face`). No
        /// `ttf_parser::Face::parse` per call anymore.
        fn face_metrics_inner(&self, font: &CachedFont) -> Option<(f32, f32)> {
            // (line_height_em, baseline_em) from ttf-parser metrics.
            let face = &font.face;
            let upem = face.units_per_em() as f32;
            if upem <= 0.0 {
                return None;
            }
            let line_gap = face.line_gap() as f32;
            let height_em = (face.ascender() as f32 - face.descender() as f32 + line_gap) / upem;
            let baseline_em = face.ascender() as f32 / upem;
            Some((height_em, baseline_em))
        }
    }

    impl Default for RealFontMeasurer {
        fn default() -> Self {
            Self::new()
        }
    }

    impl TextMeasurer for RealFontMeasurer {
        /// M14: the bench reads the counters through
        /// `&dyn TextMeasurer`. M16: the word-cache counters
        /// live in the `WordCache` struct and are merged here.
        fn measurer_stats(&self) -> MeasurerStats {
            let mut s = self.stats.get();
            let c = self.word_cache.borrow();
            s.word_cache_hits = c.hits;
            s.word_cache_misses = c.misses;
            s.word_cache_clears = c.clears;
            s
        }

        fn reset_measurer_stats(&self) {
            self.stats.set(MeasurerStats::default());
            // Counters only — the MAP persists: the bench
            // resets after warmup per fixture and the timed
            // runs must show the steady-state hit rate.
            self.word_cache.borrow_mut().reset_counters();
        }

        fn measure_text(&self, text: &str, font_size: f32, font_family: &str, font_weight: u16) -> f32 {
            if text.is_empty() {
                return 0.0;
            }
            match self.resolve(font_family, font_weight) {
                Some(font) => {
                    // M206 A200-M30: oversized text is shaped
                    // directly, never retained as a cache key.
                    if text.len() > MAX_WORD_CACHE_KEY_BYTES {
                        return match self.shape_width(&font, text, font_size) {
                            Some(w) => w,
                            None => self
                                .fallback
                                .measure_text(text, font_size, font_family, font_weight),
                        };
                    }
                    // M16: word-cache check AFTER resolve (the
                    // key needs the resolved face id). One
                    // `Rc<str>` alloc per call builds the key —
                    // tens of ns, amortized by the ~10 µs shape
                    // it saves on a hit.
                    let key = WordKey {
                        word: Rc::from(text),
                        size_bits: font_size.to_bits(),
                        face_id: font.id,
                    };
                    if let Some(w) = self.word_cache.borrow_mut().get(&key) {
                        return w;
                    }
                    match self.shape_width(&font, text, font_size) {
                        // Cache ONLY the real (shaped) path:
                        // when `shape_width` returns `None` the
                        // estimator runs uncached (it costs ~ns;
                        // caching it would pollute the map with
                        // fallback entries).
                        Some(w) => {
                            self.word_cache.borrow_mut().insert(key, w);
                            w
                        }
                        None => self
                            .fallback
                            .measure_text(text, font_size, font_family, font_weight),
                    }
                }
                None => self.fallback.measure_text(text, font_size, font_family, font_weight),
            }
        }

        fn char_widths(&self, text: &str, font_size: f32, font_family: &str, font_weight: u16) -> Vec<f32> {
            let chars: Vec<char> = text.chars().collect();
            let mut widths = vec![0.0f32; chars.len()];
            let Some(font) = self.resolve(font_family, font_weight) else {
                return self.fallback.char_widths(text, font_size, font_family, font_weight);
            };
            // M15: shape with the cached face — no parse per call.
            let face = &font.face;
            let upem = face.units_per_em() as f32;
            if upem <= 0.0 {
                return self.fallback.char_widths(text, font_size, font_family, font_weight);
            }
            let shape_started = Instant::now();
            let mut buf = rustybuzz::UnicodeBuffer::new();
            buf.push_str(text);
            let out = rustybuzz::shape(face, &[], buf);
            self.record(|s| {
                s.shape_calls += 1;
                s.shape_nanos += shape_started.elapsed().as_nanos() as u64;
            });
            // Map byte offsets → char indices.
            let mut byte_to_char: HashMap<usize, usize> = HashMap::new();
            let mut byte_idx = 0usize;
            for (i, c) in chars.iter().enumerate() {
                byte_to_char.insert(byte_idx, i);
                byte_idx += c.len_utf8();
            }
            for (info, pos) in out.glyph_infos().iter().zip(out.glyph_positions().iter()) {
                // A glyph belongs to the char its cluster points at; a
                // ligature's advance lands on its first char, the rest
                // stay 0 (documented approximation for line breaking).
                if let Some(&ci) = byte_to_char.get(&(info.cluster as usize)) {
                    widths[ci] += pos.x_advance as f32 / upem * font_size;
                }
            }
            widths
        }

        fn line_height(&self, font_size: f32) -> f32 {
            // Without a face in context we cannot know the metrics;
            // use the CSS default. Callers that need face metrics use
            // `line_height_for`.
            let _ = font_size;
            font_size * 1.2
        }

        fn line_height_for(&self, font_size: f32, font_family: &str, font_weight: u16) -> f32 {
            self.line_height_for_impl(font_size, font_family, font_weight)
        }

        fn baseline_offset_for(&self, font_size: f32, font_family: &str, font_weight: u16) -> f32 {
            self.baseline_offset_for_impl(font_size, font_family, font_weight)
        }
    }

    impl RealFontMeasurer {
        fn line_height_for_impl(&self, font_size: f32, font_family: &str, font_weight: u16) -> f32 {
            match self.resolve(font_family, font_weight) {
                Some(font) => self
                    .face_metrics(&font)
                    .map(|(h, _)| h * font_size)
                    .unwrap_or(font_size * 1.2),
                None => font_size * 1.2,
            }
        }
        fn baseline_offset_for_impl(&self, font_size: f32, font_family: &str, font_weight: u16) -> f32 {
            match self.resolve(font_family, font_weight) {
                Some(font) => self
                    .face_metrics(&font)
                    .map(|(_, b)| b * font_size)
                    .unwrap_or(font_size * 0.8),
                None => font_size * 0.8,
            }
        }
    }

    /// M17 Fase 2 scratch micro-benchmark, kept as a test
    /// (not deleted — Part C test 2 requires it to exist;
    /// it is test-only code, zero production impact; see
    /// `REALTEXT_EVALUATION.md` §12 deviations).
    /// It times each component of a cache-hit `resolve()`
    /// in a tight loop: (i) `to_ascii_lowercase` alone,
    /// (ii) `HashMap` get with a PREBUILT key alone,
    /// (iii) full `resolve()` on a MAP hit, (iv) an
    /// `Instant::now()` + `elapsed()` pair alone, (v) full
    /// `resolve()` on a MEMO hit. This attributes the cost
    /// WITHOUT the F1 sub-timers and cross-checks them.
    /// (iii) alternates two families ("sans-serif" /
    /// "DejaVu Sans") so every call is a MEMO miss but a
    /// MAP hit — after the Fase 2 memo landed, repeating
    /// one family would measure the memo path instead
    /// (that is what (v) measures). It lives here (not in
    /// the outer `mod tests`) because `resolve()` is
    /// private to `mod real`.
    #[cfg(test)]
    mod resolve_microbench {
        use super::RealFontMeasurer;
        use std::collections::HashMap;
        use std::hint::black_box;
        use std::time::Instant;

        const ITERS: u64 = 200_000;

        fn per_call_nanos(total: std::time::Duration) -> f64 {
            total.as_nanos() as f64 / ITERS as f64
        }

        #[test]
        fn microbenchmark_split_sane() {
            let m = RealFontMeasurer::new();
            if m.face_count() == 0 {
                return;
            }
            // (iv) An `Instant::now()` + `elapsed()` pair
            // alone — the cost of one timing probe.
            let started = Instant::now();
            for _ in 0..ITERS {
                let s = Instant::now();
                black_box(s.elapsed());
            }
            let instant_ns = per_call_nanos(started.elapsed());
            // (i) `to_ascii_lowercase("sans-serif")` alone
            // (allocates a fresh `String` per call, as the
            // production key-build does).
            let started = Instant::now();
            for _ in 0..ITERS {
                let lowered = black_box("sans-serif").to_ascii_lowercase();
                black_box(lowered);
            }
            let lowercase_ns = per_call_nanos(started.elapsed());
            // (ii) `HashMap` get with a PREBUILT key alone
            // (hash + probe, no allocation — the key is built
            // once outside the loop).
            let mut map: HashMap<(String, u16), u8> = HashMap::new();
            map.insert(("sans-serif".to_string(), 400), 1);
            let key = ("sans-serif".to_string(), 400);
            let started = Instant::now();
            for _ in 0..ITERS {
                black_box(map.get(&key));
            }
            let lookup_ns = per_call_nanos(started.elapsed());
            // (iii) Full `resolve()` on a MAP hit: alternate
            // two families so every call is a memo miss (the
            // memo holds the OTHER family) but a map hit.
            // After the Fase 2 memo landed, repeating one
            // family would measure the memo path instead
            // (that is what (v) measures). Warmed up first
            // so the map is populated.
            for _ in 0..10 {
                let _ = m.resolve("sans-serif", 400);
                let _ = m.resolve("DejaVu Sans", 400);
            }
            let started = Instant::now();
            for i in 0..ITERS {
                let fam = if i % 2 == 0 { "sans-serif" } else { "DejaVu Sans" };
                black_box(m.resolve(black_box(fam), 400));
            }
            let resolve_ns = per_call_nanos(started.elapsed());
            // (v) Full `resolve()` on a MEMO hit: repeat one
            // family, so every call after the first hits the
            // 1-entry memo and skips the key-build and the
            // map lookup entirely. This is the Fase 2
            // headline: memo-hit cost vs map-hit cost.
            let _ = m.resolve("sans-serif", 400);
            let started = Instant::now();
            for _ in 0..ITERS {
                black_box(m.resolve("sans-serif", 400));
            }
            let memo_ns = per_call_nanos(started.elapsed());
            println!(
                "M17 micro-benchmark (ns/call, {ITERS} iters): lowercase {lowercase_ns:.1}, lookup {lookup_ns:.1}, instant-pair {instant_ns:.1}, map-hit resolve {resolve_ns:.1}, memo-hit resolve {memo_ns:.1}; components sum {:.1} vs map-hit {resolve_ns:.1}",
                lowercase_ns + lookup_ns + instant_ns,
            );
            assert!(lowercase_ns > 0.0, "lowercase timed");
            assert!(lookup_ns > 0.0, "lookup timed");
            assert!(instant_ns > 0.0, "instant-pair timed");
            assert!(resolve_ns > 0.0, "resolve timed");
            assert!(memo_ns > 0.0, "memo-hit timed");
            // DEVIATION from the plan's [0.5, 1.5] window on
            // the RAW components sum (see REALTEXT §12): the
            // raw sum (233ns release) is BELOW half of full
            // resolve (552ns) — NOT because the attribution
            // is wrong, but because full resolve contains the
            // two F1 sub-timer `Instant` pairs (~2x
            // instant-pair ≈ 245ns) that the components
            // exclude. The plan's ~50ns/call inflation
            // estimate was wrong (~200ns per extra pair on
            // this VM); the honest cross-check accounts for
            // the probe pairs explicitly: components + 2
            // probe pairs ≈ full resolve.
            let sum = lowercase_ns + lookup_ns + instant_ns;
            let accounted = sum + 2.0 * instant_ns;
            println!(
                "M17 micro-benchmark cross-check: components + 2 probe pairs = {accounted:.1}ns vs full resolve {resolve_ns:.1}ns",
            );
            assert!(
                accounted >= resolve_ns * 0.5,
                "components + probe pairs {accounted:.1}ns < half of full resolve {resolve_ns:.1}ns — attribution misses most of the cost"
            );
            assert!(
                accounted <= resolve_ns * 1.5,
                "components + probe pairs {accounted:.1}ns > 1.5x map-hit resolve {resolve_ns:.1}ns — components double-count"
            );
            // The memo must be much cheaper than the map
            // path it replaces (0.7 is a wide margin — the
            // measured ratio is ~0.15 debug / ~0.3 release;
            // both loops run back-to-back in one process, so
            // the ratio is stable under load).
            assert!(
                memo_ns < resolve_ns * 0.7,
                "memo-hit resolve {memo_ns:.1}ns not clearly cheaper than map-hit {resolve_ns:.1}ns — the memo is not working"
            );
        }
    }
}

#[cfg(feature = "real-text")]
pub use real::RealFontMeasurer;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_measurer() {
        let m = FixedMeasurer(0.5);
        assert_eq!(m.measure_text("hello", 16.0, "Arial", 400), 40.0);
        assert_eq!(m.measure_text("", 16.0, "Arial", 400), 0.0);
        assert_eq!(m.char_widths("ab", 10.0, "Arial", 400), vec![5.0, 5.0]);
        assert_eq!(m.line_height(16.0), 19.2);
    }

    #[test]
    fn fallback_measurer_widths() {
        let m = FallbackMeasurer;
        // Latin: 0.5em; CJK/emoji: 1.0em; combining: 0.
        assert_eq!(m.measure_text("Hello", 16.0, "Arial", 400), 40.0);
        assert_eq!(m.measure_text("你", 16.0, "Arial", 400), 16.0);
        assert_eq!(m.measure_text("😀", 16.0, "Arial", 400), 16.0);
        assert_eq!(m.measure_text("e\u{301}", 16.0, "Arial", 400), 8.0);
        assert_eq!(m.measure_text("", 16.0, "Arial", 400), 0.0);
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn real_measurer_shapes_dejavu() {
        // Text-spike numbers (DejaVu Sans, 16px, rustybuzz 0.14):
        // "Hello" 40.55, Arabic 36.99, combining e+U+0301 9.84,
        // emoji 16.68. Tolerances are loose: shaping must be in the
        // right range and must beat the estimator on the combining case.
        let m = RealFontMeasurer::new();
        assert!(m.face_count() > 0, "no system fonts found");
        let hello = m.measure_text("Hello", 16.0, "DejaVu Sans", 400);
        assert!((hello - 40.55).abs() < 1.0, "Hello measured {hello}");
        let combining = m.measure_text("e\u{301}", 16.0, "DejaVu Sans", 400);
        assert!((combining - 9.84).abs() < 1.0, "combining measured {combining}");
        let arabic = m.measure_text("مرحبا", 16.0, "DejaVu Sans", 400);
        assert!((arabic - 36.99).abs() < 2.0, "arabic measured {arabic}");
        // char_widths sums to the shaped width (ligature/combining
        // distribution aside, the total must match).
        let widths = m.char_widths("Hello", 16.0, "DejaVu Sans", 400);
        let sum: f32 = widths.iter().sum();
        assert!((sum - hello).abs() < 0.01, "char widths sum {sum} vs {hello}");
        // Unknown family falls back, never panics, never 0.
        let unknown = m.measure_text("Hello", 16.0, "No Such Font XYZ", 400);
        assert!(unknown > 0.0);
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn generic_families_resolve() {
        // M14 deviation: fontdb's generic-family defaults are
        // Windows names (Arial, Times New Roman, ...) that do not
        // exist on Linux, so `resolve("sans-serif")` used to
        // return `None` and the measurer silently fell back to
        // estimates — for the DEFAULT family, i.e. every page
        // without an explicit `font-family`. `new()` now maps
        // each generic family to the first candidate present in
        // the database, so "sans-serif" must shape.
        let m = RealFontMeasurer::new();
        if m.face_count() == 0 {
            return;
        }
        let www = m.measure_text("WWW", 16.0, "sans-serif", 400);
        let iii = m.measure_text("iii", 16.0, "sans-serif", 400);
        assert!(
            www > iii,
            "sans-serif WWW ({www}) should be wider than iii ({iii}) — generic family must resolve"
        );
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn real_text_shapes() {
        // M14 test 1: real advances differ per word (the fallback
        // gives "WWW" and "iii" the same 0.5em-per-char width), and
        // the M14 counters record resolve + shape + metrics.
        // Skips cleanly (passes vacuously) when no system fonts
        // exist — never fail a fontless environment for missing
        // fonts.
        let m = RealFontMeasurer::new();
        if m.face_count() == 0 {
            return;
        }
        let www = m.measure_text("WWW", 16.0, "sans-serif", 400);
        let iii = m.measure_text("iii", 16.0, "sans-serif", 400);
        assert!(
            www > iii,
            "WWW ({www}) should be wider than iii ({iii}) with real shaping"
        );
        let _ = m.baseline_offset_for(16.0, "sans-serif", 400);
        let s = m.measurer_stats();
        assert!(s.resolve_calls > 0, "resolve counted");
        assert!(s.shape_calls > 0, "shape counted");
        assert!(s.metrics_calls > 0, "metrics counted");
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn measurer_counters_add_up() {
        // M14 test 4: a real-text measurement sequence — resolve +
        // face-parse + shape + metrics counters are all > 0, and
        // their sum is the bulk of the sequence's wall time (the
        // gaps are the empty checks / fallback branches / loop
        // overhead). Skips cleanly when no system fonts exist.
        use std::time::Instant;
        let m = RealFontMeasurer::new();
        if m.face_count() == 0 {
            return;
        }
        m.reset_measurer_stats();
        let started = Instant::now();
        for _ in 0..20 {
            let _ = m.measure_text("Hello world", 16.0, "sans-serif", 400);
            let _ = m.baseline_offset_for(16.0, "sans-serif", 400);
        }
        let wall = started.elapsed().as_nanos() as u64;
        let s = m.measurer_stats();
        assert!(s.resolve_calls > 0, "resolve counted");
        assert!(s.face_parse_calls > 0, "face-parse counted");
        assert!(s.shape_calls > 0, "shape counted");
        assert!(s.metrics_calls > 0, "metrics counted");
        let sum = s.total_nanos();
        assert!(
            sum as f64 >= wall as f64 * 0.5,
            "counters sum {sum}ns vs wall {wall}ns — counters miss most of the work"
        );
        assert!(
            sum <= wall + wall / 2,
            "counters sum {sum}ns exceeds wall {wall}ns — counters double-count"
        );
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn resolve_subcounters_partition() {
        // M17 Fase 1 test 1: a resolve sequence — the
        // key-build and lookup sub-counters partition
        // `resolve_nanos`: each > 0, and their sum never
        // exceeds the wrapping `resolve_nanos` (the
        // sub-intervals are disjoint and lie inside it).
        // Structural assertions ONLY — never wall-time
        // (M14 lesson: wall-time assertions are flaky
        // under parallel load). Skips cleanly when no
        // system fonts exist.
        // M17 Fase 2 note: the key/lookup calls are ≤ the
        // resolve calls, NOT equal — the last-resolve memo
        // skips `resolve_inner` (hence the key-build and
        // the lookup) on memo hits. The original equality
        // held only before the memo landed.
        let m = RealFontMeasurer::new();
        if m.face_count() == 0 {
            return;
        }
        m.reset_measurer_stats();
        for _ in 0..20 {
            let _ = m.measure_text("Hello world", 16.0, "sans-serif", 400);
            let _ = m.baseline_offset_for(16.0, "sans-serif", 400);
        }
        let s = m.measurer_stats();
        assert!(s.resolve_calls > 0, "resolve counted");
        assert!(
            s.resolve_key_calls <= s.resolve_calls,
            "key built at most once per resolve call (memo hits skip it)"
        );
        assert!(
            s.resolve_lookup_calls <= s.resolve_calls,
            "map probed at most once per resolve call (memo hits skip it)"
        );
        assert!(s.resolve_key_nanos > 0, "key-build timed");
        assert!(s.resolve_lookup_nanos > 0, "lookup timed");
        assert!(
            s.resolve_key_nanos + s.resolve_lookup_nanos <= s.resolve_nanos,
            "sub-counters {}ns + {}ns exceed resolve {}ns — timers overlap or double-count",
            s.resolve_key_nanos,
            s.resolve_lookup_nanos,
            s.resolve_nanos,
        );
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn resolve_memo_hits() {
        // M17 Fase 2 test 3: the last-resolve memo — N
        // identical resolves build the key exactly once
        // (the rest hit the memo), widths stay
        // bit-identical, a genuinely different family
        // builds a new key, and the same family string
        // from a FRESH allocation still hits (the contents
        // fallback — pointer equality alone would miss
        // it). Skips cleanly when no system fonts exist.
        let m = RealFontMeasurer::new();
        if m.face_count() == 0 {
            return;
        }
        m.reset_measurer_stats();
        let mut widths = Vec::new();
        for _ in 0..10 {
            widths.push(m.measure_text("Hello world", 16.0, "sans-serif", 400));
        }
        let s = m.measurer_stats();
        assert_eq!(
            s.resolve_key_calls, 1,
            "memo: key built once for 10 identical resolves"
        );
        assert_eq!(
            s.resolve_lookup_calls, 1,
            "memo: map probed once for 10 identical resolves"
        );
        assert!(
            widths.windows(2).all(|w| w[0] == w[1]),
            "memo widths bit-identical"
        );
        // A different family misses the memo and builds a
        // new key (even though it resolves to the same
        // face — the memo key is (family, weight)).
        let _ = m.measure_text("Hello world", 16.0, "DejaVu Sans", 400);
        let s = m.measurer_stats();
        assert_eq!(
            s.resolve_key_calls, 2,
            "different family builds a new key"
        );
        // Same content from a fresh allocation still hits:
        // a new `String` has a different address, so only
        // the contents fallback can match it.
        let fam = String::from("DejaVu Sans");
        for _ in 0..5 {
            let _ = m.measure_text("Hello world", 16.0, &fam, 400);
        }
        let s = m.measurer_stats();
        assert_eq!(
            s.resolve_key_calls, 2,
            "same family from a new allocation still hits the memo (contents fallback)"
        );
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn face_cache_parses_once() {
        // M15 test 1: N `measure_text` calls on the same
        // (family, weight) → `face_parse_calls == 1` (was N).
        // Two different families → 2. The same file via two
        // keys ("sans-serif" 400 vs "DejaVu Sans" 400) → still
        // 2 (dedupe proof, A2). Skips cleanly when no system
        // fonts exist.
        let m = RealFontMeasurer::new();
        if m.face_count() == 0 {
            return;
        }
        m.reset_measurer_stats();
        for _ in 0..10 {
            let _ = m.measure_text("Hello world", 16.0, "DejaVu Sans", 400);
        }
        assert_eq!(
            m.measurer_stats().face_parse_calls,
            1,
            "same (family, weight) 10x must parse the face once"
        );
        for _ in 0..10 {
            let _ = m.measure_text("Hello world", 16.0, "DejaVu Serif", 400);
        }
        assert_eq!(
            m.measurer_stats().face_parse_calls,
            2,
            "a second family must parse a second face"
        );
        // "sans-serif" maps to DejaVu Sans (first generic
        // candidate present in this sandbox — see the M14
        // generic-family fix), so it must share the one face
        // parsed above, not parse a third.
        for _ in 0..10 {
            let _ = m.measure_text("Hello world", 16.0, "sans-serif", 400);
        }
        assert_eq!(
            m.measurer_stats().face_parse_calls,
            2,
            "sans-serif 400 must share DejaVu Sans 400's cached face"
        );
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn cached_widths_identical() {
        // M15 test 2: run 1 parses the face, run 2 hits the
        // cache — same bytes → same Face → same shape, so the
        // widths must be BIT-identical (exact equality, not a
        // tolerance), for both `measure_text` and
        // `char_widths`. Also re-asserts the M3 spike value.
        let m = RealFontMeasurer::new();
        if m.face_count() == 0 {
            return;
        }
        for text in ["Hello", "Hello world", "مرحبا", "e\u{301}", "WWW iii"] {
            let w1 = m.measure_text(text, 16.0, "DejaVu Sans", 400);
            let w2 = m.measure_text(text, 16.0, "DejaVu Sans", 400);
            assert_eq!(w1, w2, "cached width must be bit-identical for {text:?}");
            let c1 = m.char_widths(text, 16.0, "DejaVu Sans", 400);
            let c2 = m.char_widths(text, 16.0, "DejaVu Sans", 400);
            assert_eq!(c1, c2, "cached char widths must be bit-identical for {text:?}");
        }
        let hello = m.measure_text("Hello", 16.0, "DejaVu Sans", 400);
        assert!((hello - 40.55).abs() < 1.0, "Hello measured {hello}");
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn metrics_parity_via_cached_face() {
        // M15 test 3 (Part B): `line_height_for` /
        // `baseline_offset_for` read off the cached rustybuzz
        // Face must be EXACTLY equal to the values from a
        // fresh `ttf_parser::Face::parse` (the pre-B1 code
        // path), computed independently in the test.
        let m = RealFontMeasurer::new();
        if m.face_count() == 0 {
            return;
        }
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let query = fontdb::Query {
            families: &[fontdb::Family::Name("DejaVu Sans")],
            weight: fontdb::Weight(400),
            ..Default::default()
        };
        let Some(id) = db.query(&query) else {
            return;
        };
        let Some((height_em, baseline_em)) = db
            .with_face_data(id, |data, index| {
                let face = ttf_parser::Face::parse(data, index).ok()?;
                let upem = face.units_per_em() as f32;
                if upem <= 0.0 {
                    return None;
                }
                let height =
                    (face.ascender() as f32 - face.descender() as f32 + face.line_gap() as f32) / upem;
                let baseline = face.ascender() as f32 / upem;
                Some((height, baseline))
            })
            .flatten()
        else {
            return;
        };
        let size = 16.0;
        assert_eq!(
            m.line_height_for(size, "DejaVu Sans", 400),
            height_em * size,
            "line height via cached face must match fresh ttf-parser parse"
        );
        assert_eq!(
            m.baseline_offset_for(size, "DejaVu Sans", 400),
            baseline_em * size,
            "baseline via cached face must match fresh ttf-parser parse"
        );
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn leak_accounting() {
        // M15 test 4: after resolving 1 font,
        // `leaked_font_bytes()` > 0 and exactly that font
        // file's size; resolving the same font again (same
        // key, or the "sans-serif" alias key) does not grow
        // it. Skips cleanly when no system fonts exist.
        let m = RealFontMeasurer::new();
        if m.face_count() == 0 {
            return;
        }
        assert_eq!(m.leaked_font_bytes(), 0, "nothing leaked before first resolve");
        let _ = m.measure_text("Hello", 16.0, "DejaVu Sans", 400);
        let leaked = m.leaked_font_bytes();
        assert!(leaked > 0, "one font must be leaked after first resolve");
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let query = fontdb::Query {
            families: &[fontdb::Family::Name("DejaVu Sans")],
            weight: fontdb::Weight(400),
            ..Default::default()
        };
        let Some(id) = db.query(&query) else {
            return;
        };
        let Some(size) = db.with_face_data(id, |data, _| data.len()) else {
            return;
        };
        assert_eq!(leaked, size, "leaked bytes must equal the font file size");
        let _ = m.measure_text("Hello", 16.0, "DejaVu Sans", 400);
        let _ = m.measure_text("Hello", 16.0, "sans-serif", 400);
        assert_eq!(
            m.leaked_font_bytes(),
            leaked,
            "re-resolving the same font must not leak again"
        );
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn word_cache_hits() {
        // M16 test 1: N `measure_text` calls, same
        // word/size/family → `shape_calls == 1`,
        // `word_cache_hits == N-1`, widths bit-identical.
        // Skips cleanly when no system fonts exist.
        let m = RealFontMeasurer::new();
        if m.face_count() == 0 {
            return;
        }
        m.reset_measurer_stats();
        let mut first = 0.0f32;
        for i in 0..10 {
            let w = m.measure_text("Hello", 16.0, "DejaVu Sans", 400);
            if i == 0 {
                first = w;
            } else {
                assert_eq!(w, first, "cached width must be bit-identical");
            }
        }
        let s = m.measurer_stats();
        assert_eq!(s.shape_calls, 1, "same word 10x must shape once");
        assert_eq!(s.word_cache_hits, 9, "9 of 10 calls must hit");
        assert_eq!(s.word_cache_misses, 1, "first call must miss");
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn word_cache_key_dimensions() {
        // M16 test 2: size is in the key (same word, two sizes
        // → 2 shapes); face id is in the key (same word via
        // "sans-serif" vs "DejaVu Sans" → 1 shape — alias
        // dedupe); different words → separate entries. Skips
        // cleanly when no system fonts exist.
        let m = RealFontMeasurer::new();
        if m.face_count() == 0 {
            return;
        }
        m.reset_measurer_stats();
        let _ = m.measure_text("Hello", 16.0, "DejaVu Sans", 400);
        let _ = m.measure_text("Hello", 16.0, "DejaVu Sans", 400);
        assert_eq!(m.measurer_stats().shape_calls, 1, "repeat must hit");
        let _ = m.measure_text("Hello", 20.0, "DejaVu Sans", 400);
        assert_eq!(
            m.measurer_stats().shape_calls,
            2,
            "different size must shape again"
        );
        // "sans-serif" maps to DejaVu Sans (first generic
        // candidate present in this sandbox — see the M14
        // generic-family fix), so it must share the one entry
        // parsed above, not shape a third time.
        let _ = m.measure_text("Hello", 16.0, "sans-serif", 400);
        assert_eq!(
            m.measurer_stats().shape_calls,
            2,
            "sans-serif alias must share DejaVu Sans 400's entry"
        );
        let _ = m.measure_text("World", 16.0, "DejaVu Sans", 400);
        assert_eq!(
            m.measurer_stats().shape_calls,
            3,
            "different word must shape again"
        );
        let s = m.measurer_stats();
        assert_eq!(s.word_cache_hits, 2, "two hits (repeat + alias)");
        assert_eq!(s.word_cache_misses, 3, "three misses (Hello16, Hello20, World)");
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn word_cache_widths_identical() {
        // M16 test 3: widths from the cache equal widths from a
        // FRESH `RealFontMeasurer` (no cache populated) —
        // bit-identical (exact equality, not a tolerance) —
        // plus the M3 spike value. Skips cleanly when no
        // system fonts exist.
        let m = RealFontMeasurer::new();
        if m.face_count() == 0 {
            return;
        }
        let fresh = RealFontMeasurer::new();
        for text in [
            "Hello",
            "Hello world",
            "مرحبا",
            "e\u{301}",
            "WWW iii",
            "Some bold and linked text",
        ] {
            for size in [12.0, 16.0, 20.0] {
                let cached = m.measure_text(text, size, "DejaVu Sans", 400);
                let uncached = fresh.measure_text(text, size, "DejaVu Sans", 400);
                assert_eq!(
                    cached, uncached,
                    "cached width must equal fresh width for {text:?} @ {size}"
                );
            }
        }
        // Second pass over the same measurer hits the cache for
        // every word — widths must still be identical.
        for text in ["Hello", "Hello world", "مرحبا"] {
            let w1 = m.measure_text(text, 16.0, "DejaVu Sans", 400);
            let w2 = fresh.measure_text(text, 16.0, "DejaVu Sans", 400);
            assert_eq!(w1, w2, "cache-hit width must equal fresh width for {text:?}");
        }
        let hello = m.measure_text("Hello", 16.0, "DejaVu Sans", 400);
        assert!((hello - 40.55).abs() < 1.0, "Hello measured {hello}");
    }

    #[test]
    #[cfg(feature = "real-text")]
    fn word_cache_cap_clears() {
        // M16 test 4: fill past the cap (16,384 distinct
        // words) → a clear happened (eviction counter > 0),
        // widths afterwards are still correct, and the cache
        // keeps working (a repeat after the clear hits again).
        // ~17k shapes at ~10 µs ≈ 170 ms — acceptable. Skips
        // cleanly when no system fonts exist.
        let m = RealFontMeasurer::new();
        if m.face_count() == 0 {
            return;
        }
        m.reset_measurer_stats();
        for i in 0..17_000 {
            let word = format!("capword{i}");
            let w = m.measure_text(&word, 16.0, "DejaVu Sans", 400);
            assert!(w > 0.0, "word {i} must measure positive");
        }
        let s = m.measurer_stats();
        assert!(
            s.word_cache_clears > 0,
            "filling past the cap must clear at least once"
        );
        // Widths after the clear are still correct (fresh measurer).
        let fresh = RealFontMeasurer::new();
        assert_eq!(
            m.measure_text("capword0", 16.0, "DejaVu Sans", 400),
            fresh.measure_text("capword0", 16.0, "DejaVu Sans", 400),
            "width after clear must still be correct"
        );
        // ... and the cache keeps working: a repeat hits.
        let before = m.measurer_stats();
        let _ = m.measure_text("capword0", 16.0, "DejaVu Sans", 400);
        assert_eq!(
            m.measurer_stats().word_cache_hits,
            before.word_cache_hits + 1,
            "repeat after clear must hit"
        );
    }

    /// M206 A200-M30: resolve cache caps (bogus page-controlled
    /// families cannot grow it without bound), huge family
    /// keys are never retained, oversized text bypasses the
    /// word cache, and real measurement still works after.
    #[test]
    #[cfg(feature = "real-text")]
    fn m206_font_cache_caps() {
        let m = RealFontMeasurer::new();
        for i in 0..600 {
            let fam = format!("Bogus Family {i}");
            assert!(m.measure_text("hello", 16.0, &fam, 400) > 0.0);
        }
        assert!(
            m.resolve_cache_len() <= 512,
            "resolve cache {} exceeds cap",
            m.resolve_cache_len()
        );
        // Huge family: resolved (fallback) but not retained.
        let before = m.resolve_cache_len();
        let huge = "x".repeat(4096);
        assert!(m.measure_text("hello", 16.0, &huge, 400) > 0.0);
        assert_eq!(m.resolve_cache_len(), before);
        // Face registry + leaked bytes stay within budget.
        let _ = m.measure_text("hello", 16.0, "DejaVu Sans", 400);
        assert!(m.cached_face_count() <= 256);
        assert!(m.leaked_font_bytes() <= 64 * 1024 * 1024);
        // Oversized text: shaped, but word cache untouched.
        if m.face_count() > 0 {
            let stats_before = m.measurer_stats();
            let long = "word ".repeat(400); // 2000 bytes > key cap
            assert!(m.measure_text(&long, 16.0, "DejaVu Sans", 400) > 0.0);
            let stats_after = m.measurer_stats();
            assert_eq!(stats_after.word_cache_misses, stats_before.word_cache_misses);
            assert_eq!(stats_after.word_cache_hits, stats_before.word_cache_hits);
        }
        // Normal measurement unaffected.
        assert!(m.measure_text("hello", 16.0, "sans-serif", 400) > 0.0);
    }
}
