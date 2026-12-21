# Veyra Milestone 15 — Face Cache (Real-Text Measurer Caching)

Status: DONE (2026-11-07).
Baseline: 450/450 tests (M14), real-text workspace 459/459,
no-default 163/163, build 0 warnings.
Goal: kill the 72.6% — stop re-parsing the same font from
scratch on every word. M14 decided: face cache first,
measure, THEN decide Word Cache. `leaf_path` Path Arena
stays demoted; margin work is not next.

## Why this, and what the numbers say

M14 (verified by two independent bench runs, face_count
1,875): real-text layout-10000 median ~863–894 ms/run;
measurement 91.4% of the pass; inside measurement,
face-parse 72.6% (`Face::from_slice`, 98,000 calls,
36.3 µs/call), shape 22.6% (11.3 µs/word), resolve 1.2%,
metrics 3.5%. Arithmetic expectation (NOT a promised
target — check it against the run): removing face-parse
leaves shape ≈ 158 ms/run + resolve ≈ 8 + metrics ≈ 25 +
segmentation ≈ 18 + alignment ≈ 10 → layout-10000
≈ 230–250 ms/run, down from ~863. If the run lands far
from that, find out why before claiming success.

## Audit findings (verified 2026-11-07 — do not re-derive, verify)

1. `RealFontMeasurer` (`crates/veyra-layout/src/text.rs`,
   `mod real`): `LoadedFont { data: Rc<Vec<u8>>, index: u32 }`;
   `cache: RefCell<HashMap<(String, u16),
   Option<Rc<LoadedFont>>>>` — caches only the BYTES per
   (family, weight). Three parse sites re-parse from those
   bytes on EVERY call: `shape_width` (`Face::from_slice`),
   `char_widths` (`Face::from_slice`), `face_metrics_inner`
   (`ttf_parser::Face::parse`, lazy ~1 µs — only 3.5%,
   but the same cache can serve it, Part B).
2. rustybuzz 0.14.1 (`~/.cargo/registry/src/*/rustybuzz-0.14.1/src/hb/face.rs`):
   - `Face` (`hb_font_t<'a>`) is `#[derive(Clone)]`, but
     clone is a DEEP copy of the parsed GSUB/GPOS tables —
     never clone per call; store once, borrow per call.
   - Only constructors: `from_slice(&'a [u8], u32)` and
     `from_face(ttf_parser::Face<'a>)`. **Both borrow —
     there is NO owning constructor.** "Data will be
     referenced, not owned."
   - The ~36 µs lives in `from_face`: `SubstitutionTable::new`
     (GSUB) + `PositioningTable::new` (GPOS) + cmap
     selection. `ttf_parser::Face::parse` alone is lazy
     (~1 µs) — that is why metrics is cheap and shaping
     is not.
   - `Face: Deref<Target = ttf_parser::Face<'a>>`, so a
     cached rustybuzz Face serves metrics too
     (`ascender()` / `descender()` / `line_gap()` /
     `units_per_em()` via deref — same bytes, same tables).
3. `resolve()` returns `Rc<LoadedFont>` cloned OUT of the
   map (borrow released) — the cached-face design keeps
   that shape: `resolve()` returns `Rc<CachedFont>`,
   shaping borrows `&cached.face` with no map borrow
   held. No reentrancy problem: `shape()` never calls
   `resolve()`.
4. Failure path today: `resolve()` returns `Some(LoadedFont)`
   even for a corrupt file; each `shape_width` then returns
   `None` and falls back to the estimator per call.

## Part A — the face cache (the design decision, settled here)

**Chosen design: `Box::leak` the font bytes once per
distinct font file → `Face<'static>`.** It is the ONLY
option that needs **zero `unsafe`** (`Box::leak` is safe
Rust) and zero new dependencies. The cost is memory that
is never freed — bounded, and the bound must be measured
and printed (see A4).

- A1. New type (name at implementer's discretion, e.g.
  `CachedFont`): holds the parsed `rustybuzz::Face<'static>`
  (+ the face index if still needed). `LoadedFont`'s
  `Rc<Vec<u8>>` is REPLACED by this — the leaked slice IS
  the bytes; do not keep both copies.
- A2. Dedupe by font identity, NOT by (family, weight):
  two keys ("sans-serif" 400, "DejaVu Sans" 400) resolve
  to the same file and must share ONE leak and ONE Face.
  Key the leak/face registry by `fontdb::FaceId` (verify
  it is `Copy + Hash` in fontdb 0.21; if not, use the id's
  underlying integer). `resolve_inner` keeps the id from
  `db.query()` (today it is discarded after
  `with_face_data`) and consults the registry before
  leaking. The existing `(String, u16)` cache then maps
  to `Rc<CachedFont>` as today.
- A3. Build the Face EAGERLY at resolve time (first resolve
  of that font pays ~36 µs once, amortized over thousands
  of calls). Lazy construction would need interior
  mutability inside the cached struct for the same leak
  problem — more complex for no gain. Failure-path change
  (documented, output-identical): if `Face::from_slice`
  returns `None` (corrupt file), `resolve()` returns
  `None` and the caller falls back to the estimator —
  exactly as today, only decided once at resolve instead
  of once per word. No `face_parse` counter entries for
  corrupt fonts afterwards.
- A4. Honest leak accounting (REQUIRED, not optional):
  track total leaked bytes (sum of distinct font files
  leaked); expose via a `pub fn` on `RealFontMeasurer`
  (e.g. `leaked_font_bytes()`); the bench prints it in
  real-text mode. In the bench run this should be 1–2
  fonts (a few hundred KB). Document the bound in code
  AND in `REALTEXT_EVALUATION.md`: leaked bytes ≤ sum of
  distinct font files resolved during the process
  lifetime. Note the future risk explicitly: if webfonts
  ever land, this design leaks per distinct downloaded
  font and will need an evicting cache — that is a known,
  accepted limit of M15, not a hidden one.
- A5. `shape_width` and `char_widths` use the cached face
  (`&cached.face`) — both parse sites removed. `Face::from_slice`
  must appear ZERO times on the shaping path afterwards
  (grep to prove it; the only remaining `from_slice` /
  `Face::parse` calls should be the one construction site
  in `resolve_inner`).
- A6. NO `unsafe` in M15. NO new dependencies. If the
  implementer believes `Box::leak` is unacceptable and
  wants `self_cell`/`ouroboros` or an arena+transmute
  instead, that is a DEVIATION: it must be justified in
  writing, measured against the leak design, and approved
  by the plan's verification step — not silently swapped.

## Part B — metrics through the cached face

- B1. `face_metrics_inner` stops parsing a fresh
  `ttf_parser::Face` per call: read metrics off the
  cached rustybuzz Face via `Deref`
  (`ascender()` / `descender()` / `line_gap()` /
  `units_per_em()`). Same bytes, same tables — values
  must be identical; Part C test 3 proves it.
- B2. If the metrics-via-face change shows ANY value
  difference in the parity test, REVERT B1 alone and keep
  the `ttf_parser::Face::parse` path (it costs only
  ~1 µs/call) — do not let a 3.5% optimization risk a
  correctness regression. The face cache (Part A) is the
  milestone; B is a bonus.

## Part C — verification

- `cargo test --offline`: expect 450 + new tests, 0 failed.
  New tests (minimum, all feature-gated `real-text`
  except where noted):
  1. `face_cache_parses_once`: N `measure_text` calls on
     the same (family, weight) → `face_parse_calls == 1`
     (was N). Two different families → 2. Same file via
     two keys ("sans-serif" 400 vs "DejaVu Sans" 400) →
     still 1 (dedupe proof, A2).
  2. `cached_widths_identical`: `measure_text` +
     `char_widths` on fixed strings, twice (second run
     hits the cache) → bit-identical results; and equal
     to the M3 spike values (`real_measurer_shapes_dejavu`
     already asserts Hello 40.55 ± 1.0 — the new test
     asserts exact equality between run 1 and run 2).
  3. `metrics_parity_via_cached_face`: `line_height_for`
     / `baseline_offset_for` before/after B1 identical
     (compare against values computed from a fresh
     `ttf_parser::Face::parse` in the test, or against
     the pre-B1 code path — implementer picks the
     mechanism, the assertion is exact equality).
  4. `leak_accounting`: after resolving 1 font,
     `leaked_font_bytes()` > 0 and ≤ that font file's
     size; resolving the same font again does not grow it.
- `cargo test --offline --features real-text` (expect
  459 + new), `--no-default-features -p veyra-engine-api
  -p veyra-js -p veyra-layout` (expect 163+),
  `--features real-text -p veyra-paint` (expect 40),
  `cargo build` 0 warnings, `cargo build --features
  real-text -p veyra-cli` 0 warnings.
- Runs (release, median 7, FROZEN fixtures — all performed
  by you, before/after IN ONE SESSION):
  1. `veyra bench --profile --real-text` BEFORE (baseline
     already known: layout-10000 ~863–894 ms/run,
     face-parse 72.6%) and AFTER. Report: face_parse_calls
     (≈ distinct fonts, must collapse), face_parse_nanos
     (must collapse >95%), measurement share, layout-10000
     median, and leaked bytes printed. Compare SHARES,
     never Fallback absolutes.
  2. Fallback `veyra bench --profile` after the change —
     must be ~unchanged (M15 touches only the real-text
     path; a Fallback move is a red flag, explain it).
- `veyra layout-fuzz --iterations 2000` (release,
  Fallback mode as today), 0 panics.
- Docs: `PERFORMANCE_EVALUATION.md` §11 (M15: before/
  after matrix + the Word Cache decision it forces),
  `REALTEXT_EVALUATION.md` §10 (face-cache design, the
  leak bound + webfont caveat, deviations),
  `BENCHMARKS.md` (real-text after-table, labelled),
  `ARCHITECTURE.md` (cache design + leak bound),
  `ROADMAP.md` (M15 done; next = Word Cache decision
  from §11 numbers), `ENGINE_DECISIONS.md` §24,
  `M15_PLAN.md` (this file → DONE).

## Hard rules

- No change to shaping output: cached-face widths must be
  bit-identical to per-call-parse widths (same bytes →
  same Face → same shape). Any width difference is a bug,
  not a rounding tolerance.
- No change to Fallback-mode output, no M11 hash change,
  no bench fixture change, no existing test expectation
  changed (only new tests added). No new dependencies.
- `Box::leak` is the design; `unsafe` is a deviation,
  not a shortcut. The leak bound is printed and
  documented, never hidden.
- Measured numbers only — every bench claim from a run
  you performed, median of 7, with mode + face_count +
  leaked bytes printed.
- If shape (not face-parse) dominates after M15, say so
  with numbers — that is the Word Cache signal for the
  next milestone, exactly as M14 planned.

## Out of scope / follow-ups (record, do not build)

- Word Cache (level layout) — DECIDED by §11 numbers,
  implemented next if shape dominates.
- `leaf_path` Path Arena (still demoted); margin work;
  real-text fuzzing; paint/composite bench in real-text
  mode; DOM `NodeKind::Text` → `Rc<str>`; `Cow`;
  evicting font cache for future webfonts (known M15
  limit, see A4).
