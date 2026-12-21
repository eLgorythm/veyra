# Veyra Milestone 14 — Real-Text Profiling + Phase-Three Sensors: Evaluation

Status: DONE (2026-11-07). Full `cargo test` 450/450;
no-default-features 163/163; real-text workspace 459/459;
real-text paint 40/40; layout-fuzz 2,000 iterations,
0 panics (see §7). Plan: `docs/M14_PLAN.md`. Bench
analysis: `docs/PERFORMANCE_EVALUATION.md` §10, tables in
`docs/BENCHMARKS.md`.

## §1. What changed (sensors + bench mode only, zero logic change)

No line-breaking decision, no alignment math, no cascade
rule, and no Fallback-mode output was touched. The M11
style/geometry hash tests are the guardrail — green,
byte-identical.

### Part A — real-text bench mode

- `veyra-cli/Cargo.toml`: new feature `real-text =
  ["veyra-layout/real-text"]`. `veyra-layout` already had
  the feature (`real-text = ["dep:fontdb",
  "dep:rustybuzz", "dep:ttf-parser"]`); the CLI is a plain
  path dependency, so the feature propagates.
- `main.rs`: `veyra bench [--profile] [--real-text]`.
  With `--real-text` and no `real-text` feature compiled
  in, the flag fails loudly (stderr message + exit 1)
  instead of silently measuring the fallback. Verified:
  default binary + `--real-text` → exit 1 with the
  rebuild message (`/tmp/m14_failloud.log`).
- `bench.rs`: `run_bench(profile, real_text)` →
  `run_layout_bench(profile, real_text)` constructs ONE
  `RealFontMeasurer` per bench process, prints
  `face_count()` (1,875 faces in this sandbox), aborts
  (exit 1) if 0, and passes it to every `bench_layout`
  call. `bench_layout` takes the measurer as a parameter
  (the old hardcoded `FallbackMeasurer` is gone from the
  layout benches). Paint / composite / resize benches
  keep their own `FallbackMeasurer` (verified: their
  numbers in the real-text run match the Fallback run
  within noise — e.g. paint-10000 24.96 vs 24.89 ms,
  resize-media 4.78 vs 4.80 ms/resize).

### Part A — measurer counters

`RealFontMeasurer` gains `MeasurerStats` (defined at top
level in `text.rs`, exported from `veyra-layout`'s
`lib.rs`): resolve / face-parse / shape / metrics calls +
nanos, `total_nanos()` / `total_millis()` /
`add_assign()`. Plain `Cell<u64>` fields — NOT
`PhaseTimer`s: layout calls `measure_text` ~46k times per
layout-10000 run, and a timer per call would add ~92k
timer invocations. The `TextMeasurer` trait exposes them
(`measurer_stats()` / `reset_measurer_stats()`, zero
default for other measurers); the bench resets them after
warmup per fixture and prints per-fixture + cumulative
tables. Instrumented: `resolve()` wraps the body
(renamed to `resolve_inner`, timing the whole call
including cache hits); `shape_width()` records face-parse
even on parse failure and shape on both the `upem <= 0`
early return and the success path; `face_metrics()`
wraps the body (renamed to `face_metrics_inner`);
`char_widths()` records its own parse/shape calls the
same way (no callers in layout today — the counters stay
truthful if it is ever called).

### Part B — four new phases

`probe_stats.rs`: `MarginResolve`, `MarginWalk`,
`InlineSetup`, `InlineAtomic` (appended after
`InlineAlignment`, existing indices 0–10 preserved);
`PHASE_COUNT` 11 → 15; `ALL_PHASES`,
`LayoutPhaseStats` fields + `get()` + `phase_stats()`
arms, `Phase::name()`. `layout.rs`:
`collapsed_top_margin` / `collapsed_bottom_margin`
create a `MarginResolve` timer after the `Margin` timer
(dropped explicitly before the walk section; early
returns drop it on the way out) and a `MarginWalk` timer
around find + recursive call + `max`. `inline.rs`:
`InlineSetup` wraps the setup region (dropped before
segmentation) and the tail (second entry per call, by
design); `InlineAtomic` wraps the atomic layout loop.
`--profile` picks the new phases up automatically.

## §2. The generic-family finding (deviation 1 — enabling fix)

While wiring the real-text bench, the first test
(`real_text_shapes`) failed: `measure_text("WWW",
"sans-serif")` returned the fallback width (24.0, same as
"iii"), and `face_parse_calls` stayed 0. A scratch probe
showed why:

- `face_count() = 1875` (fonts exist).
- "DejaVu Sans": WWW 47.46, iii 13.34 (real shaping).
- "sans-serif": WWW 24, iii 24 (fallback). Same for
  "serif" and "monospace". "Liberation Sans" shapes.

Root cause (read in the fontdb 0.21 source, not guessed):
`Database::query` resolves a generic `Family::SansSerif`
via `family_name()`, which returns the database's
configured `family_sans_serif` string — and fontdb's
built-in defaults are Windows names (sans-serif → Arial,
serif → Times New Roman, monospace → Courier New,
cursive → Comic Sans MS, fantasy → Impact). None exist
on Linux, so the query matches nothing and `resolve()`
returns `None`. `RealFontMeasurer::new()` never called
`set_*_family`, so generic families could NEVER resolve —
and "sans-serif" is the DEFAULT family
(`font_family()` returns it when no `font-family` is
set), i.e. every bench fixture and every page without an
explicit family silently fell back to estimates even in
real-text mode.

Fix (in `RealFontMeasurer::new()`, `text.rs`): after
`load_system_fonts()`, map each generic family to the
first candidate actually present in the database
(`pick_generic_family`, checking `FaceInfo.families`):
sans-serif → DejaVu Sans / Liberation Sans / Noto Sans /
Arial; serif → DejaVu Serif / Liberation Serif / Noto
Serif / Times New Roman; monospace → DejaVu Sans Mono /
Liberation Mono / Noto Sans Mono / Courier New.
Cursive/fantasy keep the fontdb defaults (no reliable
Linux candidates; they simply never match here, as
before). This is a BEHAVIOUR change to the measurer for
generic families (previously always-fallback → now
shapes), but it is a bug fix to the documented intent
(real shaping), it does not touch Fallback mode, and
without it the milestone's core question could not be
answered at all — the bench would have measured the
fallback and labelled it real-text. New test
`generic_families_resolve` pins it. Deviation recorded
here and in `PERFORMANCE_EVALUATION.md` §10.1.

## §3. The real-text numbers

`veyra bench --profile --real-text`, release, median of 7,
frozen fixtures, 1,875 faces. Shares only — absolute ms
are a different workload from Fallback (layout-10000:
863.23 ms real-text vs 64.73 ms Fallback).

### §3.1 Measurement dominates everything

| Fixture | Median | Measurement | Share of phases | Share of inline |
|---|---|---|---|---|
| layout-10000 | 863.23 ms | 783.30 ms/run | 91.4% | 95.3% |
| layout-block | 561.55 ms | 511.34 ms/run | 91.4% | ~95% |
| layout-inline | 316.04 ms | 331.52 ms/run | 97.8% | ~98% |

Inline total (layout-10000, inclusive): 7.81 (exclusive)
+ 17.33 (segmentation) + 783.30 (measurement) + 1.66
(line-breaking) + 10.03 (alignment) + 1.49 (setup) +
0.36 (atomic) = 821.98 ms/run. Every other phase is
noise next to measurement.

### §3.2 Inside measurement: face-parse is the cost

layout-10000, 7 runs:

| Counter | Calls | Total | Share | Per call |
|---|---|---|---|---|
| resolve | 254,800 | 58.30 ms | 1.2% | 0.23 µs |
| face-parse | 98,000 | 3,560.08 ms | 72.6% | 36.3 µs |
| shape | 98,000 | 1,110.80 ms | 22.6% | 11.3 µs |
| metrics | 156,800 | 177.40 ms | 3.6% | 1.13 µs |

Cumulative over all layout fixtures: face-parse 238,721
calls, 8,894.92 ms (71.8%, 37.3 µs/call); shape 238,721
calls, 2,863.19 ms (23.1%, 12.0 µs/call); resolve
653,212 calls, 160.10 ms (1.3%, 0.245 µs/call); metrics
414,491 calls, 467.11 ms (3.8%, 1.13 µs/call). The
counters cover ~90% of the measurement phase (the rest
is phase-timer overhead + interstitial code) — the
`measurer_counters_add_up` test pins that the four
counters sum to within [0.5×, 1.5×] of a measurement
sequence's wall time.

Mechanism: `shape_width` calls
`rustybuzz::Face::from_slice` on the cached font BYTES
on every word. rustybuzz's parse builds eager shaping
structures (~36 µs for DejaVu Sans), while
`ttf_parser::Face::parse` in `face_metrics` costs ~1 µs
(lazy parse). `resolve()` is nearly free (0.23 µs — the
per-(family, weight) font cache works). Per word:
~48 µs total, three quarters of it the face re-parse.
Per layout-10000 run: 14,000 `measure_text` calls
(resolve + face-parse + shape) and 22,400
baseline/line-height calls (resolve + metrics).

### §3.3 The negative result that is not there

The plan said: if measurement does NOT dominate, report
it as a negative result and send M15 to margin/remainder
work instead of Word Cache. The opposite happened:
measurement dominates by an order of magnitude (91.4%
of the pass). The negative-result branch was not taken;
§6 states the forced decision.

## §4. Margin / remainder sub-sensors (Fallback, release)

layout-10000, run #3 (see §5 for why #3, not #1):
margin resolve+walk = 7.30 of 10.14 ms/run
margin-attributed (72.0%); exclusive margin remainder
2.84 ms/run (28.0%). layout-block agrees (71.7%).
Inline: setup+atomic = 1.57 of 31.78 ms/run inline
total (4.9%); exclusive remainder 6.15 ms/run (19.3%);
layout-block 21.2%.

- **Margin: the split works.** The 28% exclusive
  remainder is interstitial code + the two nested timers'
  own overhead (~311 ns per collapsed call).
- **Inline remainder: the split does NOT explain it —
  and that is the finding.** The remainder is the
  nested-`PhaseTimer` overhead itself (6 timer
  creations/drops per `layout_inline` call, ~2.2 µs/call
  in release), landing in the enclosing Inline phase by
  construction. The "~20% remainder" from M12/M13 was
  mostly a measurement artifact, not unmeasured layout
  work. Unit tests assert the deterministic call-count
  structure (setup == 2× inline, atomic ==
  segmentation == line-breaking == alignment == inline,
  resolve calls == margin calls); the ms numbers are
  bench evidence in `PERFORMANCE_EVALUATION.md` §10.4,
  because wall-time assertions flaked under parallel
  test load (see §8, deviation 5).

## §5. B4 — zero-logic-change proof

Fallback bench before (unedited code) vs after (same
edited binary, three consecutive runs): layout-10000
59.69 → 64.39 / 64.73 ms (+7.9% / +8.4%); old phases
reproduce within ±2% (segmentation 10.75 → 10.71/10.97,
measurement 5.64 → 5.56/5.54, alignment 6.44 →
6.43/6.57). The untouched parser control moved +19% /
+18% in one of those runs, so the layout moves sit
inside the VM-noise band. Run #1 (71.43 ms,
segmentation/measurement ~2×) did not reproduce and is
a slow-VM outlier. The sensors add their own execution
cost (~5 ms/run on layout-10000, visible in the phase
sum 58.09 → 64.05/63.45) — measurement cost, not layout
cost. Full table in `PERFORMANCE_EVALUATION.md` §10.5.

## §6. The forced decision (M15)

1. **Face cache inside `RealFontMeasurer`, first.**
   72.6% of measurer time, ~59% of the layout-10000
   median. Open problem for M15: `rustybuzz::Face<'a>`
   borrows the font bytes — the cache needs an owning
   representation, not a naive `HashMap`.
2. **Word Cache (layout-level), second.** Shape is
   22.6% and fixtures repeat words thousands of times.
   Build the face cache first, measure, then decide
   whether the word cache is still worth it.
3. **`leaf_path` Path Arena: DEMOTED.** It attacks
   Fallback-mode allocation (~0.25 ms/run), three orders
   of magnitude below real-text measurement (783 ms/run).
4. **Margin work: NOT next.** ~10 ms/run Fallback,
   ~1% of the real-text pass.

M15 = real-text measurer caching. The Path Arena waits
until measurement is no longer dominant.

## §7. Verification

- Full `cargo test --offline`: **450/450, 0 failed**
  (447 baseline + 3 new: `m14_subphases_nest_exclusively`,
  `margin_subphases_partition`,
  `inline_remainder_near_zero`). Per-crate lib:
  veyra-layout 101, veyra-js 56, veyra-style 29,
  veyra-css 27, veyra-compositor 24, veyra-html 22,
  veyra-resource 16, veyra-net 15, veyra-dom 13,
  veyra-core 10, veyra-paint 8, veyra-engine-api 1,
  veyra-cli 0.
- `cargo test --offline --features real-text` (whole
  workspace): **459/459, 0 failed** (450 + 4 gated
  layout tests + 1 paint lib + 4 raster).
- `--no-default-features` (veyra-engine-api, veyra-js,
  veyra-layout): **163/163, 0 failed** (160 baseline + 3
  new). Note: this configuration emits pre-existing
  dead-code warnings in veyra-js / veyra-engine-api
  (feature-off code paths) — untouched by M14, not a
  regression; the 0-warning requirement covers
  `cargo build` (below).
- Real-text paint (`--features real-text -p veyra-paint`):
  **40/40** (lib 9 + display_list 17 + raster 14).
- `cargo build --offline`: 0 warnings.
  `cargo build --offline --features real-text -p veyra-cli`:
  0 warnings. `cargo build --offline --release` and
  `--release --features real-text`: 0 warnings.
- `veyra bench --real-text` on a binary built WITHOUT
  the feature: exit 1 + rebuild message (fail-loud
  verified).
- `veyra bench --profile` (Fallback) + `veyra bench
  --profile --real-text` (median of 7, release, frozen
  fixtures): both exit 0; face_count printed (1,875).
- `veyra layout-fuzz --iterations 2000` (release,
  Fallback mode): **0 panics** (seed
  0x4c41594f20261106, slowest iteration 6,974 µs, #1509).
- M11 style/geometry hash tests green, byte-identical
  (Fallback output unchanged — the B4 proof in §5).

## §8. Deviations from the plan

1. **Generic-family fix (§2).** `RealFontMeasurer::new()`
   maps generic families to installed fonts. Required
   enabling fix, not in the plan — without it the bench
   would have measured the fallback. New test
   `generic_families_resolve`.
2. **`Face::from_slice` → `Face::parse`.** Pre-existing
   deprecation warning in `face_metrics`, fixed so the
   real-text build stays at 0 warnings.
3. **M12 probe test fixed.** `m12_probe_layouts_stay_out
   _of_phases` asserted a premise false since the M12
   Fase C probe skip (fixture runs 0 probes); it passed
   in full-suite runs only via cross-test contamination
   of the process-wide probe counters. Fixture changed
   to auto-height items so probes genuinely run; test
   now passes standalone. No production code touched.
4. **Unit-test design changed (counts, not wall time).**
   The plan's `margin_subphases_partition` (resolve+walk
   ≈ margin total) and `inline_remainder_near_zero`
   (< 5% remainder) were specified against the EXCLUSIVE
   phase figures, which exclude the nested sub-phases —
   and against wall time, which flakes under parallel
   test load (margin exclusive hit 56.19 ms in one run;
   inline share swung 6.2% ↔ 20.0% in debug). Both
   tests now assert deterministic call-count structure
   (see §4); the ms partitions are bench evidence in
   `PERFORMANCE_EVALUATION.md` §10.4. The plan's B2
   sanity check ("remainder ~0") is answered by §4's
   finding instead: the remainder is timer overhead.
5. **Measurer-counter test bound.** `measurer_counters_
   add_up` asserts the four counters sum to within
   [0.5×, 1.5×] of the sequence wall time (plan: "sum ≈
   measurement phase time") — the counters cover ~90%
   of the phase in the bench; the unit bound is looser
   because the debug test sequence is short.
6. **`MeasurerStats::add_assign` + `lib.rs` export.**
   Small additions the plan did not spell out (cumulative
   counters across fixtures; the bench needs the type
   exported).

## §9. What was NOT done

- Word Cache / face cache / metrics cache (M15, §6).
- `leaf_path` Path Arena (demoted, §6).
- Real-text fuzzing; paint/composite bench in real-text
  mode; DOM `NodeKind::Text` → `Rc<str>`; `Cow`;
  paint-side `font_family` per fragment.
- No new dependencies. No bench fixture changes. No
  existing test expectation changed (one pre-existing
  broken test fixed, §8 item 3).

## §10. M15 — Face Cache (design, leak bound, deviations)

M15 removes the 72.6% M14 found (`Face::from_slice`
re-parsing the same font on every word). Full numbers in
`docs/PERFORMANCE_EVALUATION.md` §11; this section records
the design, the leak bound, and the deviations.

### §10.1 The design (chosen: `Box::leak`, zero `unsafe`)

`rustybuzz::Face<'a>` borrows its bytes and has NO owning
constructor — the only constructors are
`from_slice(&'a [u8], u32)` and `from_face(ttf_parser::Face<'a>)`
("data will be referenced, not owned", verified in the
rustybuzz 0.14.1 source). The chosen design leaks the font
bytes once per distinct font file with `Box::leak` (safe
Rust, zero `unsafe`, zero new dependencies) and builds
`Face<'static>` eagerly at resolve time:

- New type `CachedFont { face: rustybuzz::Face<'static> }`
  (`text.rs`) REPLACES `LoadedFont` — the leaked slice IS
  the bytes; no second copy is kept. `resolve()` returns
  `Rc<CachedFont>`; shaping borrows `&cached.face` with no
  map borrow held (same shape as before: `resolve()` clones
  the `Rc` out of the map).
- The face is NEVER cloned per call: `rustybuzz::Face` is
  `Clone`, but clone is a DEEP copy of the parsed GSUB/GPOS
  tables. One face per font file, borrowed per call.
- Dedupe by font identity: the `faces` registry is keyed
  by `fontdb::ID` — two (family, weight) keys resolving to
  the same file ("sans-serif" 400 and "DejaVu Sans" 400)
  share ONE leak and ONE Face. The registry stores
  `Option<Rc<CachedFont>>`: a `None` entry records a
  failed parse so a corrupt file is leaked at most once.
- Eager construction at resolve time: the first resolve of
  a font pays ~36 µs once, amortized over thousands of
  calls. Failure-path change (documented, output-identical):
  if `Face::from_slice` returns `None` (corrupt file),
  `resolve()` returns `None` and the caller falls back to
  the estimator — exactly as before, only decided once at
  resolve instead of once per word. No `face_parse`
  counter entries for corrupt fonts afterwards (the `None`
  is cached in both maps).
- `shape_width` and `char_widths` use `&font.face` —
  both parse sites removed. `Face::from_slice` appears
  exactly once in production code: the construction site
  in `build_cached_face` (grep-proven).

### §10.2 Leak bound + webfont caveat (do not hide the leak)

Leak accounting is mandatory, not optional:
`RealFontMeasurer::leaked_font_bytes()` (pub) returns the
total leaked bytes; the bench prints it in every real-text
run (`veyra bench --real-text`). Bound: **leaked bytes ≤
the sum of the distinct font files resolved during the
process lifetime** — each file is leaked at most once
(the registry records failures too). Measured in the
bench: **1,468,640 bytes** — exactly DejaVu Sans
(759,720) + DejaVu Sans Bold (708,920), byte-exact
(`leak_accounting` test asserts the equality against an
independent fontdb query).

Known, accepted M15 limit: if webfonts ever land, this
design leaks per distinct downloaded font and will need
an evicting cache. That is a documented limit of M15,
not a hidden one. For system fonts the bound is the set
of installed font files actually resolved — small and
fixed for a given workload.

### §10.3 Part B — metrics via the cached face (no revert needed)

`face_metrics_inner` no longer parses a fresh
`ttf_parser::Face` per call: it reads metrics off the
cached rustybuzz Face via `Deref`
(`ascender()` / `descender()` / `line_gap()` /
`units_per_em()`). Same bytes, same tables — values are
bit-identical, proven by
`metrics_parity_via_cached_face` (exact equality against
a fresh `ttf_parser::Face::parse` computed in the test).
The plan's revert clause (B2) was NOT triggered. Bonus:
metrics collapsed 499.70 → 37.65 ms cumulative (−92.5%,
~1.2 → 0.09 µs/call).

### §10.4 Deviations from the plan

1. **`fontdb::FaceId` does not exist in fontdb 0.21.**
   The plan said to verify `FaceId` is `Copy + Hash` and
   fall back to the id's underlying integer if not. The
   actual query result type is `fontdb::ID`
   (`#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq,
   PartialOrd, Debug, Default)] pub struct ID(InnerId)` —
   a slotmap key). Naming only: the design is unchanged
   (dedupe by the query id, which is `Copy + Hash`).
   Recorded in a code comment at the `faces` field.
2. **Face-parse reads 0 in the timed runs.** The plan
   expected "≈ distinct fonts". The bench resets the
   counters after warmup per fixture, and the parse
   happens at first resolve — during warmup. So 0 calls
   in the timed runs is the proof that no parse happens
   during layout; the parse cost (~36 µs × 2 fonts)
   is paid once per process in warmup. See
   `PERFORMANCE_EVALUATION.md` §11.2. The unit test
   `face_cache_parses_once` (no warmup reset) proves the
   counter does record the parse.
3. **Shape got faster too (−15.4% cumulative).** Not in
   the plan (the plan expected shape flat at ~158 ms/run
   on layout-10000; it landed at 147 ms/run, 10.49 vs
   12.63 µs/call). Explanation, measured: with a
   persistent face the parsed GSUB/GPOS tables stay hot
   instead of being rebuilt cold per word. Secondary win
   of the cache, same direction on every fixture.

### §10.5 Verification (summary; numbers in §11.6 of PERFORMANCE_EVALUATION.md)

`cargo test` 450/450 default; real-text workspace
463/463 (459 + 4 new); no-default-features 163/163;
real-text paint 40/40; builds 0 warnings; layout-fuzz
2,000 iterations, 0 panics (release). New tests:
`face_cache_parses_once`, `cached_widths_identical`
(bit-identical run 1 vs run 2, plus the M3 spike value),
`metrics_parity_via_cached_face`,
`leak_accounting`.

### §10.6 What was NOT done

- Word Cache (level layout) — DECIDED by §11 numbers
  (shape is now 93.5% of measurer counters), implemented
  next as M16.
- `leaf_path` Path Arena (still demoted); margin work;
  real-text fuzzing; paint/composite bench in real-text
  mode; DOM `NodeKind::Text` → `Rc<str>`; `Cow`;
  evicting font cache for future webfonts (known M15
  limit, §10.2).
- No new dependencies. No bench fixture changes. No
  existing test expectation changed.

## §11. M16 — Word Cache (design, key rationale, cap bound, deviations)

Status: DONE (2026-11-07). Full `cargo test` 450/450;
real-text workspace 467/467; no-default-features
163/163; real-text paint 40/40; layout-fuzz 2,000
iterations, 0 panics (see §12.5 of
`PERFORMANCE_EVALUATION.md`). Plan:
`docs/M16_PLAN.md`. Bench analysis:
`docs/PERFORMANCE_EVALUATION.md` §12, tables in
`docs/BENCHMARKS.md`.

### §11.1 The design (key approved by El)

- Key: `(word: Rc<str>, font_size_bits: u32,
  face_id: fontdb::ID)` → `f32` (final width, NOT unit
  width). `word` is owned (`Rc<str>`, M13 idiom) because
  the slice passed to `measure_text` is borrowed from an
  atom run and cannot be stored — one alloc per DISTINCT
  word, amortized over its hits. `size_bits =
  font_size.to_bits()` — f32 is not directly hashable.
  `face_id` is the RESOLVED `fontdb::ID` (carried on
  `CachedFont` since M16, so `resolve()` callers get it
  for free), not (family, weight): "sans-serif" 400 and
  "DejaVu Sans" 400 resolve to the same face and share
  ONE entry. `resolve()` still runs before every lookup
  (~0.23 µs vs ~10.5 µs shape — 2%, not worth skipping;
  skipping it would cost duplicate entries across
  family aliases).
- Storage: a small `WordCache` struct (not a bare
  `HashMap`) inside `RealFontMeasurer`, next to the M15
  face registry: `RefCell<HashMap<WordKey, f32>>` + hit /
  miss / clear counters, with `get` / `insert` / `clear`
  methods. Same `RefCell` pattern as the face registry.
  No new dependencies, no `unsafe`.
- Flow: `measure_text` resolves (as before) → checks
  the word cache → on hit returns the cached width; on
  miss calls `shape_width` and inserts. Cache ONLY the
  real (shaped) path: when `resolve()` returns `None`
  the estimator runs uncached; when `shape_width`
  returns `None` the estimator runs uncached and nothing
  is inserted.
- Correctness foundation: the current code ALREADY shapes
  each word in isolation — every `measure_text` call
  receives exactly one word (or the full text at
  `lengths.rs:226`, or `" "`). Caching the isolated
  result is therefore a PURE memoization: no cross-word
  ligature/kerning concern exists, because no call ever
  shapes across a word boundary. Widths are bit-identical
  to the uncached path (proven by
  `word_cache_widths_identical` against a fresh
  measurer).
- `char_widths` stays uncached (no layout call sites).
  Splitting its whole-text shaping into per-word pieces
  would change shaping semantics — not done.

### §11.2 Cap bound (do not hide the eviction)

`WORD_CACHE_CAP = 16,384` entries. When full, the whole
map is cleared (documented behavior — no correctness
impact, only re-population). No LRU: over-engineering
for M16. Worst-case memory at cap ≈ 16k × (~100 B/entry
incl. `Rc<str>` words) ≈ 1.6 MB. The cap must exceed the
largest fixture vocabulary (layout-inline: 5,000 distinct
words) or the bench thrashes. Evictions are tracked
(`word_cache_clears` in `MeasurerStats`) and printed by
the bench: **0 clears in the bench** — the cap is right
for the bench. The cap test proves the clear path works
(17,000 distinct words → clears > 0, widths still
correct, cache keeps working).

### §11.3 Why the hit rate reads 100.0%

Same design as M15's face-parse = 0: the bench resets
counters AFTER warmup per fixture and the map persists,
so warmup shapes every distinct word once and the timed
runs hit 100% on every fixture (238,721 hits / 0 misses
cumulative). The misses are paid in warmup, not zero in
absolute terms. Cold arithmetic from the frozen fixture
vocabularies: layout-10000 ≈710 distinct words of
14,000 lookups per run → a single cold run ≈94.9% (the
plan's ~95%); layout-inline 5,000 distinct words of
35,007 lookups over 7 runs → 7 cold runs ≈85.7% (the
plan's ~86%). The proof the cache works is
**shape_calls = 0 in the timed runs** (was 238,721) plus
the unit tests. Lookup overhead, inferred from the
measurement-phase gap (11.59 ms/run before, 12.50 after):
≈65 ns per lookup — 160× cheaper than the ~10.5 µs shape
it replaces.

### §11.4 Deviations from the plan

None in the design: key, storage, flow, cap, counters,
and tests are exactly as planned. Two notes, not
deviations:

1. The plan's hit-rate expectations (~95% / ~86%) were
   cold-run numbers; the bench's timed window reads
   100.0% because warmup populates the cache (§11.3).
   The expectations were not wrong — they describe a
   different window than the one the bench prints.
2. The plan's arithmetic expectation (~95–100 ms/run for
   layout-10000) was BEATEN: 82.91 ms/run, because the
   residual shape is 0, not ~7 ms/run.

### §11.5 Verification (summary; numbers in §12.5 of PERFORMANCE_EVALUATION.md)

`cargo test` 450/450 default; real-text workspace
467/467 (463 + 4 new); no-default-features 163/163;
real-text paint 40/40; builds 0 warnings; layout-fuzz
2,000 iterations, 0 panics (release). New tests:
`word_cache_hits`, `word_cache_key_dimensions`,
`word_cache_widths_identical` (bit-identical vs a fresh
measurer, plus the M3 spike value), `word_cache_cap_clears`.

### §11.6 What was NOT done

- Resolve fast path — DECIDED by §12 numbers (resolve
  is now 79.2% of the measurer counters), next milestone
  candidate, starting with a measurement proving the
  `to_ascii_lowercase()` alloc is the hotspot.
- `char_widths` caching / splitting (no caller; would
  change semantics); unit-width key (considered, size
  stays in the key); LRU / smarter eviction; FxHash /
  hasher switch (measured follow-up only).
- `leaf_path` Path Arena (still demoted); margin work;
  real-text fuzzing; paint/composite bench in real-text
  mode; DOM `NodeKind::Text` → `Rc<str>`; `Cow`;
  evicting font cache for future webfonts (M15 limit).
- No new dependencies. No bench fixture changes. No
  existing test expectation changed.

## §12. M17 — Resolve Profiling + Last-Resolve Memo (design, method, deviations)

Status: DONE (2026-11-07). Full `cargo test` 450/450;
real-text workspace 470/470 (467 + 3 new);
no-default-features 163/163; real-text paint 40/40;
layout-fuzz 2,000 iterations, 0 panics (see §13.5 of
`PERFORMANCE_EVALUATION.md`). Plan:
`docs/M17_PLAN.md`. Bench analysis:
`docs/PERFORMANCE_EVALUATION.md` §13, tables in
`docs/BENCHMARKS.md`.

### §12.1 The profiling method (Fase 1)

"Profiling dulu" was literal: no fix was built before
the Fase 1 split table existed. Two instruments,
both `Cell<u64>` (M14 pattern — `PhaseTimer`s at
~100 ns would swamp a ~200 ns function):

- `resolve_key_calls` / `resolve_key_nanos` around
  the `to_ascii_lowercase()` key-build in
  `resolve_inner`.
- `resolve_lookup_calls` / `resolve_lookup_nanos`
  around the single hit-path `cache.borrow().get`
  (Audit 2: the hit path does exactly ONE lookup; the
  second lookup — `faces` map — and `parse_families`
  run only on the miss path, so no fix was ever
  designed for a second lookup that does not exist on
  the hot path).
- The residual (`resolve_nanos` − key − lookup) is
  MEASURED, never assumed: outer `Instant` pair +
  `record()` calls + borrow + `Rc` clone + straddling
  probe overhead. It came out at 45.7% — the largest
  share — and that is a finding, not a failure: the
  residual is the instrumentation itself.
- The bench prints the split per fixture
  (`print_measurer_stats` in `crates/veyra-cli/src/bench.rs`):
  `resolve-key` / `resolve-lookup` / `resolve-resid`
  as shares of `resolve_nanos`, residual computed,
  never assumed.

The scratch micro-benchmark (200,000 iterations each,
`black_box` against DCE) times the components WITHOUT
the F1 sub-timers: (i) lowercase alone, (ii) `HashMap`
get with a prebuilt key alone, (iii) full `resolve()`
on a MAP hit, (iv) an `Instant` pair alone, (v) full
`resolve()` on a MEMO hit. It cross-checks the Fase 1
attribution: if the components plus the probe pairs
account for the full resolve, the attribution is
consistent. It lives in an inner `#[cfg(test)] mod
resolve_microbench` INSIDE `mod real` (not the outer
`mod tests`) because it needs private `resolve()`
access.

### §12.2 What the numbers proved (and what they corrected)

- The fixable part (key-build + lookup) is 112 ns/call
  of true work (micro: 49 + 63 ns) — **54.9% of the
  real pre-F1 resolve (204 ns/call), 4.08 ms/run** —
  and 54.2% on the sub-counter reading. Both clear the
  gate (≥ 40%, ≥ 2.5 ms/run). The gate PASSED.
- The plan's ~50 ns/call inflation estimate was WRONG.
  The two extra `Instant` pairs add ~412 ns/call
  (~15 ms/run): resolve went 204 → 616 ns/call with
  the F1 counters compiled in. One `Instant` pair
  costs ~120–140 ns on this VM. Any future
  sub-counter work must budget ~200 ns per extra
  pair, not ~50 ns.
- The lookup (63 ns) is BIGGER than the key-build
  (49 ns). That single fact chose the fix: candidate 2
  (memo, removes both) over candidate 1 (alloc-free
  key, removes only the smaller one and leaves the
  bigger chunk). The split chose; the plan did not.
- The memo-hit cost (142.7 ns release) is 4.3× cheaper
  than the map-hit path (608.8 ns) — and the memo-hit
  number is itself dominated by the outer `Instant`
  pair (~122 ns); the memo check is ~20 ns.

### §12.3 The design (memo)

- 1-entry memo `last_resolve: RefCell<Option<(Rc<str>,
  u16, Rc<CachedFont>)>>` in `RealFontMeasurer`,
  checked at the top of `resolve_inner`, BEFORE the
  key-build. On a hit the key-build, the map lookup,
  AND the two F1 sub-timers are all skipped.
- Pointer fast path ONLY with a contents fallback:
  equal pointer + equal length (both slices alive) ⇒
  same bytes; otherwise a contents comparison. Pointer
  equality alone would be WRONG for the same family
  string from two allocations — the test proves the
  fallback with a FRESH `String` allocation.
- Only `Some` results are memoized. A `None` resolve
  leaves the previous entry (harmless — the family
  check fails first). No staleness possible: the
  fontdb is fixed at construction, the face registry
  never changes.
- `memo_put` runs on BOTH the miss path and the
  map-hit path (deviation §12.4.4): the map-hit early
  return originally bypassed it, so the memo only ever
  held families resolved via a cold miss.
- Output shaping is bit-identical: the same
  (family, weight) resolves to the same face as before
  (proven by `resolve_memo_hits` widths + the M11 hash
  tests, which pass unchanged). No new dependencies, no
  `unsafe`.

### §12.4 Deviations from the plan

1. **Test-2 assertion revised.** The plan's raw [0.5,
   1.5] window on the components sum is mathematically
   unachievable in release with the F1 timers compiled
   into `resolve()`: the raw sum (233–253 ns) is
   0.42–0.48× the map-hit resolve (530–609 ns),
   because the map-hit resolve contains the two F1
   sub-timer `Instant` pairs (~245–280 ns) that the
   components exclude. The honest cross-check is
   components + 2 probe pairs ≈ map-hit resolve
   (0.81–0.87, inside [0.5, 1.5]).
2. **Scratch micro-benchmark KEPT as a test**, not
   deleted as Fase 2 of the plan says — Part C test 2
   requires it to exist. It is test-only code, zero
   production impact.
3. **Micro-benchmark (iii) revised after the memo
   landed.** It now alternates two families
   ("sans-serif" / "DejaVu Sans") so every call is a
   memo miss but a map hit, and adds (v) memo-hit
   measurement. The original single-family (iii)
   silently measured the memo path once the memo
   existed (debug: 342.8 ns) — which is how deviation
   4 was found.
4. **Map-hit-path `memo_put` bug found & fixed.**
   Before the fix the memo was populated only on the
   cold miss path; any family first resolved before
   warmup memo-missed forever. The (v) loop measured
   the map-hit path (2,122.9 ns debug) until the fix
   landed; after it, 326.5 ns debug / 142.7 ns release.
5. **Test 1 evolved in Fase 2.**
   `resolve_subcounters_partition` originally asserted
   `resolve_key_calls == resolve_calls`; with the memo,
   memo hits skip `resolve_inner`, so the assertion is
   now `≤` (plus a memo test). The code the test tests
   changed within the same milestone — documented in
   the test comment, not silently edited.
6. **Gate-denominator reasoning.** The mixed reading
   (true work 112 ns vs inflated total 616 ns = 18%)
   was rejected as incoherent: it counts probe overhead
   in the denominator but not the numerator. The gate
   passes under both coherent readings (§13.2).
7. **Comment correction.** The F1 instrumentation
   comment in `text.rs` now says ~200 ns/call
   inflation, not ~50 ns/call.

### §12.5 Verification (summary; numbers in §13.5 of PERFORMANCE_EVALUATION.md)

`cargo test` 450/450 default; real-text workspace
470/470 (467 + 3 new); no-default-features 163/163;
real-text paint 40/40; builds 0 warnings; layout-fuzz
2,000 iterations, 0 panics (release). New tests:
`resolve_subcounters_partition`, `microbenchmark_split_sane`
(components + 2 probe pairs within [0.5, 1.5] of
map-hit resolve; memo < 0.7 × map-hit),
`resolve_memo_hits` (key built once for 10 identical
resolves; different family builds a new key; same
family from a fresh allocation still hits; widths
bit-identical). Memo-hit rate in the bench: 96.2%
(35,000 of 36,400 calls/run on layout-10000); the
1,400 misses/run are exactly 2 per paragraph — the
fixture's `<b>bold</b>` weight switch (400 ↔ 700).

### §12.6 What was NOT done

- Candidate 1 (alloc-free case-insensitive key):
  subsumed by the memo on the hot path; would kill
  only 49 ns and leave the bigger lookup chunk.
- Entry API: not a fix for the hit path.
- A 2-entry memo for the bold/regular alternation:
  candidate for later (would catch the 2
  misses/paragraph); not built — the win is already
  taken, do not gold-plate a passing milestone.
- Removing the outer `resolve()` `Instant` +
  `record()` pair (the residual's main component):
  that would delete the observability M14 built. It
  is a DECISION for a later milestone, not a silent
  cleanup.
- Path Arena + margin work: stay demoted. No new
  dependencies. No bench fixture changes. No existing
  test expectation changed (except test 1's `==` →
  `≤`, §12.4.5).

## §13. M18 — Tree-Build + Segmentation Split (real-text)

M18 profiles tree-build and segmentation in BOTH modes and
fixes neither — every tree-build suspect failed its gate
(`PERFORMANCE_EVALUATION.md` §14). The real-text split agrees
with Fallback within VM variance: tree-build is
mode-independent (it never touches the measurer), and the
segmentation split agrees too (the sub-counters exclude
`measure_text`/`resolve` by construction — the exclusive-timer
stack separates them).

### §13.1 Real-text split, layout-10000 (7 runs, median 82.66 ms)

| Bucket | ms/run | Share | Sites/run |
|---|---|---|---|
| tree-style-index | 0.93 | 6.4% | 1 |
| tree-text-convert | 2.24 | 15.6% | 5,600 |
| tree-children-clone | 0.92 | 6.4% | 5,602 |
| **tree-resid** | **10.33** | **71.7%** | — |
| seg-tokenize | 6.93 | 50.8% | 5,600 |
| seg-recursion | 7.61 | 55.7% | 4,200 |
| **seg-resid** | **−0.88** | **−6.5%** | — |
| Counts/run: tag-lower 5,602; atom-path 14,000; is-replaced 1,400; placeholder 7,000 | | | |

Fallback for comparison (median 68.99 ms): tree-style-index
0.88 (6.3%), text-convert 2.12 (15.1%), children-clone 0.88
(6.3%), tree-resid 10.12 (72.3%); seg-tokenize 6.54 (48.6%),
seg-recursion 7.63 (56.7%), seg-resid −0.72 (−5.4%). Counts
identical in both modes. Baseline before Fase 1 (this
session): real-text median 76.92 ms, tree-build 11.76 ms/run,
segmentation 10.98 ms/run — the Fase 1 instrumentation
inflates tree-build by ~1.3 ms/run and segmentation by
~1.8 ms/run (§14.1), the same tax in both modes.

### §13.2 Gate outcome (same in both modes)

No tree-build suspect passes in either mode: text
double-copy fixable 0.21 ms/run (1.7%), tag lowercase 0.27
(2.1%), style-index bucket 0.88 (6.3%), children-clone
bucket 0.88 (6.3%) — all below the ≥10% AND ≥1.0 ms/run
gate. The micro-benchmark cross-check passes in release
(children-clone 1.14, style-index 0.83). **Fase 2 did not
run; no fix was built in either mode.** M19 is segmentation,
decided by §14.5: the named allocs are small (atom-path
0.57, is-replaced 0.07, placeholder 0.42 ms/run), so M19
must profile INSIDE tokenize/recursion before fixing.
The M11 hashes are byte-identical (no logic changed).

## §14. M19 — Tree-Build Residual Split (real-text)

M19 profiles the tree-build residual in BOTH modes and
fixes neither — every residual bucket failed its gate
(`PERFORMANCE_EVALUATION.md` §15). The real-text split
agrees with Fallback within ~1% of share on every bucket:
tree-build never touches the measurer, and the sub-counters
exclude `measure_text`/`resolve` by construction — the
exclusive-timer stack separates them. The two modes must
agree, and they do.

### §14.1 Real-text split, layout-10000 (7 runs, median 91.76 ms)

| Bucket | ms/run | Share | Sites/run |
|---|---|---|---|
| tree-style-index | 1.00 | 4.6% | 1 |
| tree-text-convert | 2.47 | 11.4% | 5,600 |
| tree-children-clone | 0.93 | 4.3% | 5,602 |
| **tree-resid** | **17.24** | **79.6%** | — |
| resid-style-lookup-collect | 1.72 | 7.9% | 5,602 |
| resid-style-lookup-build | 0.76 | 3.5% | 5,603 |
| resid-style-resolves | 3.57 | 16.5% | 5,603 |
| resid-node-build | 0.48 | 2.2% | 5,602 |
| resid-wrap | 0.91 | 4.2% | 5,602 |
| **resid-of-resid** | **9.79** | **45.2%** | — |
| Counts/run: resid-borrow 16,804; resid-node-push 5,601 | | | |

Fallback for comparison (median 77.89 ms): tree-build
20.06 ms/run; style-index 1.02 (5.1%), text-convert 2.27
(11.3%), children-clone 0.88 (4.4%), tree-resid 15.89
(79.2%); collect 1.63 (8.1%), build 0.73 (3.7%),
resolves 3.22 (16.0%), node-build 0.46 (2.3%), wrap 0.81
(4.0%), resid-of-resid 9.05 (45.1%). Counts identical in
both modes. Baseline before Fase 1 (this session):
real-text median 86.48 ms, tree-build 15.90 ms/run —
the Fase 1 instrumentation inflates tree-build by ~5.7
ms/run (Fallback +3.5 ms/run; predicted ~5.0 ms/run
from 28,012 new timers × ~177 ns full cycle — both
runs bracket the prediction, the rest is VM variance).

Real-text measurement is unchanged by M19: layout-10000
measurement 17.93 ms/run, word-cache 98,000 hits / 0
misses (100.0% in the timed window), face-parse 0 calls
in timed runs, leaked font bytes 1,468,640 (unchanged
from M15).

### §14.2 Gate outcome (same in both modes)

No residual bucket passes in either mode. The cold/warm
finding (§15.1) holds in real-text too: collect 307
ns/call vs build 136 ns/call for the same `style_for`
operation — the duplicate get is warm and cheap, so
dedup saves only ~0.35 ms/run. Resolves passes the size
gate (16.5%, 3.57 ms/run) but has no fix: all four
values are consumed by `build_element`. Node-build
0.48 ms/run (2.2%) and wrap 0.91 ms/run (4.2%) fail
both thresholds. **Fase 2 did not run; no fix was built
in either mode.** M19's next decision is §15.6: the
segmentation sub-profiling (§14.5 plan, still undone),
counter restructuring, or stop optimizing layout and
build DevTools/shells. The M11 hashes are byte-identical
(no logic changed).

## §15. M20 — Segmentation Sub-Split (real-text)

M20 profiles the segmentation phase from the inside
in BOTH modes and fixes nothing — every sub-bucket
failed its gate on FIXABLE cost
(`PERFORMANCE_EVALUATION.md` §16). The real-text
split agrees with Fallback within ~1% of share on
every bucket: segmentation never touches the
measurer except through the subtracted measurement
timers, and the sub-counters exclude `measure_text`
/ `resolve` by construction — the exclusive-timer
stack separates them. The two modes must agree, and
they do.

### §15.1 Real-text split, layout-10000 (7 runs, median 89.76 ms)

| Bucket | ms/run | Share | Sites/run |
|---|---|---|---|
| **segmentation (phase)** | **14.82** | **100%** | — |
| seg-tokenize (excl. char-scan) | 4.28 | 28.9% | 5,600 |
| seg-recursion | 5.98 | 40.4% | 4,200 |
| seg-char-scan | 3.43 | 23.2% | 5,600 |
| seg-frames | 0.63 | 4.2% | 1,400 |
| **seg-of-seg** | **0.49** | **3.3%** | — |
| Counts/run: seg-prologue 7,000; seg-atomic-push 0; placeholder-replace 7,000; atom-path 14,000; is-replaced 1,400 | | | |

Fallback for comparison (median 86.83 ms):
segmentation 16.29 ms/run; tokenize 4.65 (28.5%),
recursion 6.67 (40.9%), char-scan 3.76 (23.1%),
frames 0.67 (4.1%), seg-of-seg 0.54 (3.3%).
Counts identical in both modes. Baseline before
Fase 1 (this session): real-text median 89.82 ms,
segmentation 14.23 ms/run — the Fase 1
instrumentation inflates segmentation by ~0.59
ms/run (Fallback +2.99; predicted ~1.30 ms/run
from 7,000 new timers × ~185 ns full cycle — the
rest is VM variance; this session runs hotter in
Fallback, flat in real-text).

Real-text measurement is unchanged by M20:
layout-10000 measurement ~17–18 ms/run (the
word-cache still dominates it), word-cache 98,000
hits / 0 misses (100.0% in the timed window),
face-parse 0 calls in timed runs, leaked font bytes
1,468,640 (unchanged from M15). The derived
real-work estimates (§16.3) are mode-independent:
atom-build 0.71, real char scan ~0.09, prologue
0.24, replace 0.85, atomic 0.06, frames-unit 0.06
ms/run.

### §15.2 Gate outcome (same in both modes)

No segmentation sub-bucket passes in either mode.
Char-scan's bucket (23.2%, 3.43 ms/run) passes the
size gate but its fixable cost is the real scan
(~0.09 ms/run — ~39,900 chars/run × 2.3 ns/char);
the 2.98 ms/run derived exclusive is
measurement-timer bookkeeping inside the loop, and
no scan restructure removes word-measure timers.
Atom-build's Path Arena price (0.59 ms/run, 4.0%)
confirms the M18 pricing (0.57) and stays demoted.
Prologue 0.24, frames 0.63, replace-placeholder
0.41, recur-mech real work ~0.3–0.5 — all fail
both thresholds. **Fase 2 did not run; no fix was
built in either mode.** M20 closes the
layout-profiling arc (§16.7): the layout pass is
at its structural floor for this architecture, and
the next milestone is DevTools/shells (Phase 6)
unless El picks otherwise. The M11 hashes are
byte-identical (no logic changed).
