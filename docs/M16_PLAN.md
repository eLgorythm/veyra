# Veyra Milestone 16 — Word Cache (Real-Text Measurer Caching, Step 2)

Status: DONE (El: "Gas M16 — Word Cache" 2026-11-07 21:07 WIB;
desain kunci disetujui El 2026-11-07 21:11 WIB; selesai &
terverifikasi 2026-11-07).
Baseline: 450/450 tests (M15), real-text workspace 463/463,
no-default 163/163, build 0 warnings.
Goal: kill the 93.5% — stop re-shaping the same word thousands
of times. M15 decided: face cache first, measure, THEN Word
Cache. The measurement is in: shape is now 93.5% of the
measurer counters (1,027.72 of 1,099.34 ms in layout-10000),
measurement still 71.3% of the layout pass. `leaf_path` Path
Arena stays demoted; margin work is not next.

## Why this, and what the numbers say

M15 (verified by two independent bench runs, face_count
1,875): real-text layout-10000 median ~235–241 ms/run;
face-parse 0 in the timed run; shape 98,000 calls @ ~10.5 µs
= ~147 ms/run; resolve ~8 ms/run; metrics ~2 ms/run.
Arithmetic expectation (NOT a promised target — check it
against the run): at ~95% hit rate, shape falls to ~7 ms/run
+ ~1–2 ms/run of cache lookups, measurement to ~30 ms/run,
layout-10000 to ~95–100 ms/run. If the run lands far from
that, find out why before claiming success — the likely
suspects are a lower-than-expected hit rate or lookup
overhead dominating (see §Audit 4).

## Audit findings (verified 2026-11-07 — do not re-derive, verify)

1. ALL layout shaping flows through `measure_text` per
   word: `tokenize_text` (`crates/veyra-layout/src/inline.rs`,
   `:721` space `" "`, `:772/:796/:847/:865` words) and
   `lengths.rs:226` (full text, preferred widths) +
   `:362` (`longest_word_width`, per word). `char_widths`
   has ZERO call sites in layout — leave it uncached.
2. Fixture vocabulary (frozen fixtures, `bench.rs`):
   - `layout-10000` = `article_markup(700)`: the same
     paragraph repeated 700×. Distinct words ≈ 710
     (700 heading numbers + ~10 words: Some/bold/and/
     linked/text/with/entities/one/two) of 14,000 shape
     calls per run → expected hit rate ~95% after warmup.
   - `layout-inline` = `gen_inline_words(5000)`: 5,000
     DISTINCT words (`word0`..`word4999`), each measured
     7× (timed runs) + warmup → expected hit rate ~86%.
   - The cap must exceed 5,000 or the inline fixture
     thrashes — hence CAP 16,384 (see Part A).
3. Current measurer (`text.rs`, post-M15): `CachedFont {
   face: rustybuzz::Face<'static> }`, registry `faces:
   HashMap<fontdb::ID, Option<Rc<CachedFont>>>`;
   `resolve()` returns `Rc<CachedFont>` cloned out of the
   map; `shape_width(&CachedFont, text, size)` shapes.
   `MeasurerStats` (resolve/face-parse/shape/metrics
   calls+nanos, `Cell<u64>`) is the M14 counter pattern
   to extend.
4. Lookup-cost note: every cache lookup hashes the word
   (std `HashMap`, SipHash). ~14,000 lookups/run ×
   ~100 ns ≈ 1.4 ms/run — acceptable, and the bench
   will show whether it is. Do NOT switch hasher in M16
   (no FxHash import into layout, no new dep) — if
   lookup overhead ever dominates, that is a measured
   follow-up, not a guess made now.
5. Correctness foundation (the whole design rests on
   this): the current code ALREADY shapes each word in
   isolation — every `measure_text` call receives exactly
   one word (or the full text at `lengths.rs:226`, or
   `" "`). Caching the isolated result is therefore a
   PURE memoization: no cross-word ligature/kerning
   concern exists, because no call ever shapes across a
   word boundary.

## Part A — the word cache (design approved by El)

- A1. Key (approved 2026-11-07): `(word: Rc<str>,
  font_size_bits: u32, face_id: fontdb::ID)` → `f32`
  (final width, NOT unit width).
  - `word` is OWNED `Rc<str>` (M13 idiom): the slice
    passed to `measure_text` is borrowed from an atom
    run and cannot be stored. One alloc per DISTINCT
    word, amortized over its hits.
  - `face_id` is the RESOLVED `fontdb::ID`, not
    (family, weight): `"sans-serif"` 400 and
    `"DejaVu Sans"` 400 resolve to the same face and
    must share ONE entry (same dedupe philosophy as
    M15). `resolve()` still runs before every lookup
    (~0.23 µs vs ~10.5 µs shape — 2%, not worth
    skipping; skipping it would cost duplicate entries
    across family aliases).
  - `font_size_bits = font_size.to_bits()`: f32 is not
    directly hashable; sizes from `resolve_font_size`
    are finite and positive, so bit equality is exact.
  - Size STAYS in the key (deliberate): shaping is
    exactly linear in size, so a unit-width key
    `(word, face_id)` would also be bit-identical —
    but it adds a proof obligation for benefit the
    bench cannot measure. Revisit only if entry counts
    later show size duplication dominating.
- A2. Storage: inside `RealFontMeasurer`, next to the
  face registry — a small `WordCache` struct (not a bare
  `HashMap`): `RefCell<HashMap<WordKey, f32>>` + hit/miss
  counters, with `get` / `insert` / `clear` methods.
  Same `RefCell` pattern as the face registry. No new
  dependencies, no `unsafe`.
- A3. Flow: `measure_text` resolves (as today) → checks
  the word cache (key needs the face id, so the check
  happens AFTER resolve) → on hit returns the cached
  width; on miss calls `shape_width` and inserts.
  Cache ONLY the real (shaped) path: when `resolve()`
  returns `None` the estimator runs uncached (it costs
  ~ns; caching it buys nothing and would pollute the
  map with fallback entries).
- A4. Bound (REQUIRED): `CAP = 16,384` entries. When
  full, CLEAR the whole map (documented behavior — no
  correctness impact, only re-population). No LRU: it
  is over-engineering for M16. Worst-case memory at
  cap ≈ 16k × (~100 B/entry incl. `Rc<str>` words) ≈
  1.6 MB — state the bound in code and in
  `REALTEXT_EVALUATION.md` §11. Track evictions
  (clears) in a counter and print it in the bench.
- A5. Counters (REQUIRED, same M14 pattern): extend
  `MeasurerStats` with `word_cache_hits` /
  `word_cache_misses` (calls + the existing style) and
  expose them through `measurer_stats()`; the bench
  prints the hit rate per fixture + cumulative. The hit
  rate is the PROOF the cache works — if it comes back
  low, the cache is useless and the milestone has
  failed, whatever the median says.
- A6. `char_widths` stays uncached (no layout call
  sites). Do not split its whole-text shaping into
  per-word pieces to feed the cache — that WOULD change
  shaping semantics (whole-text vs per-word shaping can
  differ) and there is no caller to benefit.

## Part B — verification

- `cargo test --offline`: expect 450 + new tests, 0 failed.
  New tests (minimum, all feature-gated `real-text`):
  1. `word_cache_hits`: N `measure_text` calls, same
     word/size/family → `shape_calls == 1`,
     `word_cache_hits == N-1`, widths bit-identical.
  2. `word_cache_key_dimensions`: same word at two
     sizes → 2 shapes (size is in the key); same word
     via `"sans-serif"` vs `"DejaVu Sans"` → 1 shape
     (alias dedupe via face id); different words →
     separate entries.
  3. `word_cache_widths_identical`: widths from the
     cache equal widths from a FRESH `RealFontMeasurer`
     (no cache populated) — bit-identical, plus the M3
     spike values (`Hello` 40.55 ± 1.0).
  4. `word_cache_cap_clears`: fill past the cap
     (16,384 distinct words; ~160 ms at 10 µs/shape —
     acceptable) → a clear happened (eviction counter
     > 0), widths afterwards are still correct, and the
     cache keeps working.
- `cargo test --offline --features real-text` (expect
  463 + new), `--no-default-features -p veyra-engine-api
  -p veyra-js -p veyra-layout` (expect 163+),
  `--features real-text -p veyra-paint` (expect 40),
  `cargo build` 0 warnings, `cargo build --features
  real-text -p veyra-cli` 0 warnings.
- Runs (release, median 7, FROZEN fixtures — all performed
  by you, before/after IN ONE SESSION):
  1. `veyra bench --profile --real-text` BEFORE (baseline
     already known: layout-10000 ~235–241 ms/run, shape
     ~147 ms/run, 93.5% of measurer) and AFTER. Report:
     hit rate per fixture (layout-10000 expected ~95%,
     layout-inline ~86%), `shape_calls` (must collapse
     to ≈ distinct words), `shape_nanos`, measurement
     share, layout-10000 median, evictions (expected 0
     in the bench — if > 0, the cap is wrong, say so).
     Compare SHARES, never Fallback absolutes.
  2. Fallback `veyra bench --profile` after the change —
     must be ~unchanged (M16 touches only the real-text
     path; a Fallback move is a red flag, explain it).
- `veyra layout-fuzz --iterations 2000` (release,
  Fallback mode as today), 0 panics.
- Docs: `PERFORMANCE_EVALUATION.md` §12 (M16: before/
  after matrix + hit rates + the next decision it
  forces), `REALTEXT_EVALUATION.md` §11 (word-cache
  design, key rationale, cap bound, deviations),
  `BENCHMARKS.md` (real-text after-table, labelled),
  `ARCHITECTURE.md` (cache design + bound),
  `ROADMAP.md` (M16 done; next DECIDED by §12 numbers),
  `ENGINE_DECISIONS.md` §25, `M16_PLAN.md` (this file
  → DONE).

## Hard rules

- No change to shaping output: cached widths must be
  bit-identical to uncached widths (pure memoization).
  Any width difference is a bug, not a rounding
  tolerance.
- No change to Fallback-mode output, no M11 hash change,
  no bench fixture change, no existing test expectation
  changed (only new tests added). No new dependencies.
  No `unsafe`.
- The hit rate is reported per fixture. A fast median
  with a low hit rate is NOT a pass — it means the win
  came from somewhere else and must be explained.
- Measured numbers only — every bench claim from a run
  you performed, median of 7, with mode + face_count +
  hit rate + evictions printed.
- If shape STILL dominates after M16 (low hit rate on
  real pages, or lookup overhead), say so with numbers
  — that decides the next milestone, it does not get
  hidden behind a median.

## Out of scope / follow-ups (record, do not build)

- `char_widths` caching / splitting whole-text shaping
  into per-word pieces (no caller; would change
  semantics).
- Unit-width key `(word, face_id)` (considered, size
  stays in the key for M16).
- LRU / smarter eviction (clear-on-full is the M16
  design; revisit only if evictions ever fire in
  practice).
- FxHash / hasher switch for the word map (measured
  follow-up only).
- `leaf_path` Path Arena (still demoted); margin work;
  real-text fuzzing; paint/composite bench in real-text
  mode; DOM `NodeKind::Text` → `Rc<str>`; `Cow`;
  evicting font cache for future webfonts (M15 limit).
