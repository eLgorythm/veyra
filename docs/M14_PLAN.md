# Veyra Milestone 14 — Real-Text Profiling + Phase-Three Sensors

Status: DONE (2026-11-07). `cargo test` 450/450 (447 baseline
+ 3 new); no-default-features 163/163; real-text workspace
459/459; real-text paint 40/40; builds 0 warnings;
`veyra bench --profile` + `--profile --real-text` (median 7,
release) exit 0, face_count 1,875; layout-fuzz 2,000
iterations, 0 panics (release, Fallback). Headline: real-text
measurement is 91.4% of the layout pass (95.3% of inline);
face-parse (`rustybuzz::Face::from_slice` re-parse, 36.3
µs/word) is 72.6% of measurer time. M15 = measurer caching
(face cache first); the `leaf_path` Path Arena is DEMOTED.
Evidence: `docs/REALTEXT_EVALUATION.md`,
`docs/PERFORMANCE_EVALUATION.md` §10, `docs/BENCHMARKS.md`,
`docs/ENGINE_DECISIONS.md` §23, `docs/ROADMAP.md`,
`docs/ARCHITECTURE.md`. Deviations from this plan are listed
in `REALTEXT_EVALUATION.md` §8.
Baseline: 447/447 tests (M13), build 0 warnings.
Goal: answer the one question that gates the next milestone — how
brutal is real font shaping (rustybuzz) on the 46,200 measurement
calls per layout-10000 run? — AND complete the phase map with
sub-sensors for margin (11.6–18% of the pass) and the inline
remainder (~21% of inline). Measurements first, execution later:
the leaf_path arena (M15) is decided AFTER these numbers land.

## Why this, in this order

M13 proved segmentation/alignment fixes work (−17% inline). But
every bench so far used `FallbackMeasurer` (per-char 0.5em/1.0em
estimates). `RealFontMeasurer::measure_text` has NO per-word
cache: it caches only the resolved font per (family, weight),
and every call runs `Face::from_slice` + `UnicodeBuffer` +
`rustybuzz::shape` from scratch. If measurement explodes to
~80% of inline under real text, Word Cache (or a face/shape
cache inside the measurer) outranks everything else. If it stays
small, the margin/remainder work is the next target. Guessing
is forbidden — measure it.

## Audit findings (verified 2026-11-07 — do not re-derive, verify)

1. Bench hardcodes the fallback. `bench.rs:553` (`bench_layout`)
   and `:689` (paint/composite bench) both do
   `let measurer = FallbackMeasurer;`. Passing
   `--features real-text` to the CLI changes NOTHING in the
   bench — there is no `real-text` feature on `veyra-cli` at
   all. A harness change is required (Part A).
2. Feature wiring exists below the CLI: `veyra-layout`
   `real-text = ["dep:fontdb", "dep:rustybuzz",
   "dep:ttf-parser"]` (`crates/veyra-layout/Cargo.toml:21`);
   `veyra-paint` `real-text` re-exports it. `veyra-cli`
   depends on `veyra-layout` as a plain path dep (no
   `default-features = false`), so a CLI feature
   `real-text = ["veyra-layout/real-text"]` propagates.
3. `RealFontMeasurer` (`crates/veyra-layout/src/text.rs:129`):
   `new()` loads system fonts (`db.load_system_fonts()`;
   sandbox has DejaVu/Liberation/Noto — verify `face_count()`
   > 0 in the run); `resolve()` caches the LOADED FONT per
   `(family, weight)`; `shape_width()` does
   `Face::from_slice` + `rustybuzz::shape` per call;
   `face_metrics()` (ttf-parser) serves `line_height` /
   `baseline_offset_for`. No per-word width cache anywhere.
4. `FallbackMeasurer::measure_text` (`text.rs:100`):
   `chars().map(char_em).sum() * font_size` — cheap estimates.
5. Margin phase today is ONE timer: `collapsed_top_margin`
   (`layout.rs:679`) and `collapsed_bottom_margin` (`:706`)
   each create a `Phase::Margin` timer at the top. Per call
   the work is: `resolve_font_size` + `margin_*_of` +
   `resolve_edges` (value resolution), then `find` first/last
   block child + recursive call + `max` (traversal).
6. Inline remainder today (~21% of inline, 6.14 ms/run on
   layout-10000) is everything in `layout_inline` NOT covered
   by the 4 sub-phases: setup (font size/weight resolution,
   `text_align` String, `Collector::new`) + the atomic layout
   loop (`layout_node` per Atomic/AtomicBlock atom — nested
   phase timers inside it are already subtracted) + the tail
   (`node.baseline`, height, `node.lines` assignment).

## Part A — real-text bench mode

A1. `veyra-cli/Cargo.toml`: add feature
    `real-text = ["veyra-layout/real-text"]`.
A2. `main.rs:478`: `veyra bench [--profile] [--real-text]` —
    parse the flag, pass it to `run_bench(profile, real_text)`.
    Without the feature compiled in, `--real-text` must print
    a clear error ("rebuild with `--features real-text`") and
    exit non-zero — NEVER silently run the Fallback bench and
    label it real-text.
A3. `bench.rs`: `bench_layout` takes the measurer as a
    parameter. In real-text mode construct `RealFontMeasurer`
    ONCE per bench process (not per fixture — font loading is
    expensive) and pass `&measurer` to every `layout_document`
    call. Layout benches only — the paint/composite bench at
    `:689` stays on `FallbackMeasurer` (layout profiling is
    the question; record this).
A4. Fail loudly on missing fonts: if `face_count() == 0`,
    abort the real-text run with an error. Print
    `face_count()` at the start of every real-text run.
A5. RealFontMeasurer gains lightweight internal counters
    (plain `Cell<u64>` fields — layout is single-threaded;
    NOT `PhaseTimer`s, to avoid 92k extra timer invocations
    on top of the 46,200 measurement timers): resolve calls /
    nanos, face-parse calls / nanos (`Face::from_slice`
    inside `shape_width`), shape calls / nanos
    (`rustybuzz::shape` + buffer), metrics calls / nanos
    (`face_metrics`, serving `line_height` /
    `baseline_offset_for`). Expose via a `pub fn` returning
    a small stats struct. The bench prints the counters after
    the run in real-text mode. This split is REQUIRED — the
    profiling must distinguish "font query", "face parse",
    "shaping", and "metrics", because the fix differs per
    culprit (Word Cache vs face cache vs metrics cache).
A6. Geometry WILL change under real advances (different
    widths → different line breaks). That is expected and
    fine. The M11 hash tests are NOT run in this mode and
    their hashes do NOT change. Real-text numbers are NEVER
    compared to Fallback numbers as before/after — compare
    SHARES inside the real-text run only.

## Part B — phase-three sensors (bundled into the same run)

B1. Margin split — two new phases in `probe_stats.rs`
    (append after `InlineAlignment`, keep existing indices):
    - `MarginResolve`: wrap `resolve_font_size` +
      `margin_top_of` / `margin_bottom_of` + `resolve_edges`
      in each `collapsed_*` call.
    - `MarginWalk`: wrap the `find` first/last block child +
      recursive call (+ `max`). The recursive call's own
      `Margin` timer nests inside it (subtracted by the
      stack, as today).
B2. Inline remainder split — two new phases:
    - `InlineSetup`: wrap the setup region at the top of
      `layout_inline` (font size/weight, `text_align`,
      `Collector::new`) AND the tail (`node.baseline`,
      height, `node.lines`). Two timer entries per
      `layout_inline` call is expected and honest.
    - `InlineAtomic`: wrap the atomic layout loop
      (`layout_node` per Atomic/AtomicBlock atom).
    Sanity check: after B2, the `Inline` exclusive remainder
    should drop to ~0 (only the gaps between timers remain).
    If it does not, the remainder has a third component —
    find it and report it, do not hide it.
B3. `PHASE_COUNT` 11 → 15, `ALL_PHASES`, `LayoutPhaseStats`
    fields + `get()` + `phase_stats()` arms, `Phase::name()`.
    The `--profile` table picks the new phases up
    automatically (it iterates `ALL_PHASES`).
B4. Zero-logic-change proof (same rule as M12 Fase A):
    run the FALLBACK bench before/after the sensor change —
    the table must be ~unchanged within VM variance. Any
    bench moving >10% must be explained; a counter costing
    10% is a broken counter.

## Part C — verification

- `cargo test --offline`: expect 447 + new tests, 0 failed.
  New tests (minimum):
  1. `real_text_shapes` (feature-gated, `text.rs`): with
     system fonts present, `RealFontMeasurer` resolves a face
     (`face_count() > 0`, `resolve` returns `Some`) and
     `measure_text("WWW", …) != measure_text("iii", …)`
     (real advances differ; the fallback gives both the same
     0.5em-per-char width). Skip cleanly when no fonts exist
     — never fail a fontless environment for missing fonts.
  2. `margin_subphases_partition`: a block fixture with
     collapsing margins — `margin_resolve + margin_walk`
     ≈ `margin` total, and each > 0.
  3. `inline_remainder_near_zero`: an inline fixture —
     after B2, `inline` exclusive remainder < 5% of the
     inline total.
  4. `measurer_counters_add_up`: a real-text measurement
     sequence — resolve + face-parse + shape + metrics
     counters are all > 0 and their sum ≈ the measurement
     phase time (within timer overhead).
- `cargo test --no-default-features -p veyra-engine-api -p veyra-js -p veyra-layout`
  (expect 160+), `cargo test --features real-text -p veyra-paint`
  (expect 40), `cargo build` 0 warnings, `cargo build
  --features real-text -p veyra-cli` 0 warnings.
- Runs (release, median 7, FROZEN fixtures — all performed
  by you):
  1. Fallback `veyra bench --profile` (before/after the
     sensor change — must be ~unchanged, B4).
  2. `veyra bench --profile --real-text` (requires
     `--features real-text`): full per-phase table for
     layout-1000/10000/block/inline + the measurer
     counters. Report SHARES (measurement % of inline,
     resolve/shape/metrics split), NOT absolute-ms
     comparisons against the Fallback run.
- `veyra layout-fuzz --iterations 2000` (release, Fallback
  mode as today), 0 panics. (Real-text fuzz is out of scope
  — the fuzz CLI hardcodes Fallback; record it.)
- Docs: `PERFORMANCE_EVALUATION.md` §10 (M14: the real-text
  matrix + margin/remainder sub-sensor table + the decision
  it forces: Word Cache vs face cache vs margin work),
  `BENCHMARKS.md` (real-text table, clearly labelled as a
  different workload), `ARCHITECTURE.md` (bench
  `--real-text` mode + new phases + measurer counters),
  `ROADMAP.md` (M14 done; M15 = leaf_path Path Arena,
  scope decided by the §10 numbers), `ENGINE_DECISIONS.md`
  §23, `M14_PLAN.md` (this file → DONE), new
  `docs/REALTEXT_EVALUATION.md` with a deviations section.

## Hard rules

- No change to line-breaking decisions, alignment math, the
  cascade, or any Fallback-mode output. Sensors and bench
  mode only. The M11 hashes are untouched.
- No bench fixture changes. No existing test expectation
  changed (only new tests added). No new dependencies.
- Never present Fallback numbers as real-text numbers, and
  never compare their absolute milliseconds as before/after.
  Shares only.
- Fuzz in release. Measured numbers only — every bench claim
  from a run you performed, median of 7, with the run's own
  context (mode, face_count) printed.
- If real-text measurement does NOT dominate, say so with
  numbers — a negative result is a result, and it is what
  sends M15 to the margin/remainder instead of Word Cache.

## Out of scope / follow-ups (record, do not build)

- Word Cache, face/shape cache, metrics cache (the DECISION
  comes out of §10; the implementation is the next milestone).
- Leaf_path Path Arena (M15 — scope decided by §10).
- Real-text fuzzing (fuzz CLI hardcodes Fallback).
- Paint/composite bench in real-text mode (layout only).
- DOM `NodeKind::Text` → `Rc<str>`; `Cow`; paint-side
  `font_family` per fragment.
