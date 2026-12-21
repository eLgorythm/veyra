# Veyra Milestone 13 — Inline Allocation Pass: Evaluation

Status: DONE (2026-11-07). `cargo test` 447/447, build 0 warnings.
Plan: `docs/M13_PLAN.md`. Bench analysis: `docs/PERFORMANCE_EVALUATION.md` §9.

## §1. What changed (representation only, zero logic change)

Two proven inline hotspots from the post-M12 sub-sensor table
(segmentation ~38% of inline, alignment ~23–24%) were attacked
by removing per-atom / per-fragment heap allocations. No
line-breaking decision, no alignment math, no cascade rule was
touched. The M11 style/geometry hash tests are the guardrail —
and they caught a real bug during this milestone (see §4).

### Part A — `Rc<str>` text chain

- `LayoutNode.text: Option<String>` → `Option<Rc<str>>`
  (`tree.rs:103`). Tree build (`build.rs:255`) still makes one
  copy per text node, but it now lands in an `Rc`
  (`Rc::from(t.as_str())`) so the inline atoms can share it.
  DOM `NodeKind::Text(String)` is UNCHANGED (deliberate scope
  boundary — that ripple reaches the parser and JS
  `textContent`).
- `collect_atoms` (`inline.rs`): `node.text.clone()` is now an
  `Rc` clone (refcount bump, no copy).
- Words are slices, not Strings. `Atom` keeps the source run
  as `text: Rc<str>` plus a byte range (`text_start: u32`,
  `text_end: u32`); `Atom::text(&self) -> &str` slices it.
  The tokenizers track byte offsets with `char_indices`, so
  words and spaces are ranges within the run. Space atoms
  slice the actual whitespace char (a tab slices `"\t"`, not
  `c.to_string()`); `pre`-mode tab width (`space_w * 4.0`) is
  unchanged.
- Break / Atomic atoms (no source run) share ONE empty `Rc`
  via `empty_text()` — a `thread_local!`, not a `static
  OnceLock` (deviation 1: `Rc<str>` is `!Send + !Sync`, so a
  `static OnceLock<Rc<str>>` does not compile, E0277).
  Layout is single-threaded, so one allocation per thread.
- `font_family()` (`lengths.rs:167`): return type `String` →
  `Rc<str>` (built once per call, shared across atoms via
  `Rc` clones). Call sites updated: `inline.rs` (br / atomic
  / tokenize) and paint `display.rs:1174`. Paint's two
  `TextRun` constructions take `family.to_string()` — one
  `String` alloc per fragment remains there, exactly as
  before (paint-side redesign is out of scope per the plan).
- `InlineFragment.text: String` → `Rc<str>` + the same byte
  range (`tree.rs:49`), with `InlineFragment::text(&self) ->
  &str`. Fragment construction shares the atom's `Rc` (no
  clone). Paint slices via the accessor at `display.rs:1170`
  (`is_empty()`) and `:1177` (`shape_text`).

### Part B — flat frag Vec

- `frag_map: HashMap<Vec<usize>, LayoutRect>` → `frags:
  Vec<(Vec<usize>, LayoutRect)>` (`inline.rs`). Insert via
  `frag_insert` (tail fast-path for consecutive same-path
  fragments + linear-scan fallback; union semantics
  unchanged) and lookup via `frag_lookup` (binary search).
- The Vec is sorted because fragments are created in document
  order, which is lexicographic path order (pre-order DFS).
  Enforced by a `debug_assert!` (strictly increasing paths)
  at the end of fragment placement — runs on every layout in
  debug/test builds, zero cost in release.
- `assign_rects` now takes `&[(Vec<usize>, LayoutRect)]`.

## §2. Verification

- Full `cargo test --offline`: **447/447, 0 failed** (443
  baseline + 4 new: `atoms_share_one_rc`,
  `fragment_text_slices`, `frag_vec_sorted_and_equivalent`,
  `empty_text_atoms_share_one_rc`).
- Per crate: veyra-cli 0 · veyra-compositor 24 ·
  veyra-core 10 · veyra-css 27 · veyra-dom 13 ·
  veyra-engine-api 87 · veyra-html 22 · veyra-js 57 ·
  veyra-layout **98** (94 + 4 new) · veyra-net 29 ·
  veyra-paint 35 · veyra-resource 16 · veyra-style 29.
- `--no-default-features` (engine-api, js, layout):
  **160/160** (155 at M12 + 1 sub-sensor test + 4 new).
- Real-text paint (`--features real-text`): **40/40**.
- `cargo build` (default features): **0 warnings**.
- M11 style/geometry hash tests green, byte-identical
  (style `0x6a9085a8656cf962`, geometry hashes in
  `layout.rs`) — after the §4 fix, not before it.
- Fuzz (release): `layout-fuzz` **2,000/2,000, 0 panics**;
  regression `js-fuzz` 0/300, `resource-fuzz` 0/200,
  `image-fuzz` 0/200, `net-fuzz` 0/100, `composite-fuzz`
  0/100.
- Pixel smoke (M12 responsive composite, same page,
  PNGs decoded independently): **5/5 pixels OK** (flex row
  800px → column 400px; the same 5 pixel positions M12
  verified). Output PNG sizes this run: 12,554 / 7,692
  bytes.
- No new dependencies. No bench fixture changes. No
  existing test expectation changed.

## §3. Bench results (before → after, median of 7, release, frozen fixtures)

Both runs performed by the implementer in one session
(before: `cargo test` 443/443 baseline; after: 447/447).

| Bench | Before | After | Δ |
|---|---|---|---|
| style-compute | 17.34 ms | 17.45 ms | +0.6% (noise — layout-only change) |
| layout-1000 | 5.08 ms | 4.73 ms | −6.9% |
| layout-10000 | 61.84 ms | 59.20 ms | −4.3% |
| layout-block | 44.94 ms | 37.62 ms | −16.3% |
| resize-media (per resize) | 5.10 ms | 4.63 ms | −9.2% |
| resize-plain (per resize) | 2.26 ms | 1.95 ms | −13.7% |

The `--profile` run is a second independent measurement of
the same fixtures (also median of 7): layout-10000 median
65.02 → 56.48 ms (−13.1%), layout-block 41.33 → 34.23 ms
(−17.1%). The two runs disagree on the layout-10000
magnitude (−4.3% vs −13.1%) — that fixture is documented
to vary ±30–65% between runs on an identical binary (M12
report), so the honest reading is "faster, direction
consistent across four measurements", not a precise
percentage. layout-block agrees on magnitude in both runs
(−16.3% / −17.1%).

Per-phase table after M13 (layout-10000, ms/run; inline
total = remainder + 4 sub-phases):

| Sub-phase | Before | After | Δ | Share of inline (before → after) |
|---|---|---|---|---|
| inline_segmentation | 13.41 | **10.36** | −22.7% | 38.0% → 35.5% |
| inline_measurement | 5.75 | 5.45 | −5.2% (noise) | 16.3% → 18.7% |
| inline_line_breaking | 1.03 | 0.95 | −7.8% (noise) | 2.9% → 3.3% |
| inline_alignment | 8.27 | **6.33** | −23.5% | 23.4% → 21.7% |
| inline remainder | 6.82 | 6.11 | −10.4% | 19.3% → 20.9% |
| **inline total** | **35.28** | **29.20** | **−17.2%** | |

layout-block: inline total 21.76 → 18.66 ms/run (−14.2%);
segmentation 8.20 → 6.49 (−20.9%), alignment 5.13 → 4.23
(−17.5%), measurement 3.56 → 3.46 (−2.8%, noise),
line-breaking 0.65 → 0.61 (−6.2%, noise), remainder
4.22 → 3.87 (−8.3%).

Both targets moved, by about a fifth to a quarter in
absolute time. Measurement and line-breaking are flat, as
expected — neither was touched. (Measurement's share of
inline *rose* because the inline total shrank, not because
measurement got slower: 5.75 → 5.45 ms.) The inline
remainder also dropped ~10% — plausibly the `family`
`Rc` clones and the cheaper `collect_atoms` prologue, but
that is an inference, not a measurement; the remainder is
still unattributed.

## §4. The hash incident: `rect.union(rect)` is not the identity in f32

During verification the M11 geometry hash test FAILED
(layout-1000: got `0xdfc30c0fd139e071`, expected
`0x4ce347036db9a169`). Per the hard rule the hash was NOT
updated — the change was bisected instead.

Bisection: temporarily restoring the `HashMap` (keeping the
whole `Rc<str>` chain) made the hash pass, isolating the
bug to the frag Vec. A one-article tree dump diffed between
the two states showed exactly two leaves differing, both
by 1 ulp in height: text `"one"` and `"two"` read
19.199997 with the HashMap, 19.2 with the Vec.

Root cause: the old code ran `*entry =
entry.union(rect)` on EVERY insert, including the first
(`entry().or_insert(rect)` inserts `rect`, then unions it
with itself). `LayoutRect::union` recomputes height as
`(y + h) - y`, and in f32 that round-trips inexactly at
some y values: at y=88.0 and y=107.2 (f32), `(y + 19.2) -
y = 19.199997`, not 19.2 (verified numerically). The Vec
version pushed the raw rect on first insert — no
self-union — so those leaves kept the exact 19.2 and the
hash moved by that ulp.

Fix: `frag_insert` pushes `rect.union(rect)` on first
insert, replicating the old insert sequence exactly
(`r1∪r1`, then `∪r2`, …). The hash test passes again,
byte-identical. The comment on `frag_insert` documents
this explicitly — do not "simplify" it away. Lesson: a
representation-only change can still move output through
float rounding; the hash guardrail exists for exactly
this, and it worked.

## §5. Deviations from the plan

1. **`empty_text()` uses `thread_local!`, not `OnceLock`.**
   A `static OnceLock<Rc<str>>` does not compile: `Rc<str>`
   is `!Send + !Sync` (E0277). One empty-`Rc` allocation
   per thread instead of per process; layout is
   single-threaded, so the cost is identical in practice.
2. **`Atom::text()` carries `#[allow(dead_code)]`.** The
   layout pass itself never needs the slice — widths are
   measured at tokenize time from the run, fragments share
   the `Rc` + range — so the accessor has no production
   caller. It is the slicing API for tests and future
   consumers, symmetric with `InlineFragment::text()`
   (which paint does use). A debug-only use was considered
   and rejected as contrived.
3. **First-insert self-union in `frag_insert`** (see §4).
   Not in the plan; required for bit-identical output.
4. **Paint `TextRun` constructions take
   `family.to_string()`** (`display.rs:1214, 1228`). The
   `font_family` return-type change forced this; one
   `String` alloc per fragment remains, exactly as before.
   Paint-side redesign stays out of scope per the plan.
5. **Test 3 also covers the float quirk**: the
   HashMap-vs-Vec comparison uses y=88.0 rects so the
   self-union rounding is exercised, and the end-to-end
   part asserts hand-computed nested-inline geometry
   (`<b>` 40.0 px wide, `<i>` 8.0 px at x=16.0). Test 4's
   Atomic atom is built via `collect_atoms` on a bare
   inline-block node rather than through a full layout —
   simpler, and it targets the constructor directly.
6. **`mk_break` closure**: Break atoms in `tokenize_text`
   use a dedicated closure — `mk` always attaches the run
   `Rc`, while Break atoms need the shared empty `Rc`.
7. **`tokenize_collapsed` does not take the run `Rc`** —
   `mk` closes over it. It takes `text_base: u32` (the
   segment's byte offset within the run) instead.
8. **Doc comment on the `thread_local!` is `//`, not
   `///`** — rustdoc does not generate documentation for
   macro invocations (`unused_doc_comments` warning).

## §6. What was NOT done (follow-ups, recorded not built)

- DOM `NodeKind::Text` → `Rc<str>` (parser + JS bindings
  ripple). One copy per text node at tree build remains.
- `Cow<'a, str>` when `text-transform` lands (nothing
  mutates text today).
- Paint-side `font_family` per fragment (one alloc per
  fragment in `display.rs:1174` — adjacent, not this
  milestone).
- Interning `font_family` per style (one `Rc` alloc per
  `tokenize_text` / `collect_atoms` call remains; only the
  per-atom clones were killed).
- `leaf_path.clone()` per atom (one `Vec<usize>` alloc per
  atom, in `mk` and in `frag_insert`) — the next obvious
  allocation target in the inline pass.
- Inline remainder (~20%: atomic layout loop + setup) and
  margin collapsing (~18%) — still the next targets after
  M13.
