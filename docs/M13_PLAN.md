# Veyra Milestone 13 — Inline Allocation Pass (Rc<str> + Flat Frag Vec)

Status: **DONE (2026-11-07).** `cargo test` 447/447 (443 + 4 new),
build 0 warnings, layout-fuzz 2,000 iterations 0 panics (release),
pixel smoke 5/5. Bench: layout-block 44.94 → 37.62 ms (−16.3%),
inline total layout-10000 35.28 → 29.20 ms/run (−17.2%).
Evidence: `docs/INLINE_ALLOC_EVALUATION.md`,
`docs/PERFORMANCE_EVALUATION.md` §9, `docs/BENCHMARKS.md`.
Baseline: 443/443 tests (M12 442 + 1 sub-sensor test), build 0 warnings.
Goal: kill the two proven inline hotspots from the post-M12 sub-sensor
report — segmentation ~38% of inline, alignment ~23–24% — by removing
per-atom / per-fragment heap allocations. **Zero logic change** to
line-breaking decisions, alignment math, or the cascade. The 443 tests
(especially the M11 style/geometry hash tests) are the guardrail: output
must be byte-identical.

## Why this, why now

M1–M10 deliberately used owned `String`s and a `HashMap` — calculated
technical debt to get correctness first (WPT 77.8%, Test262 99.8%).
That debt is now due: the sub-sensor table (layout-10000, median 7)
shows segmentation 12.8–14.6 ms/run and alignment 7.7–9.3 ms/run.
Line breaking (3%) and measurement (~16%, mostly timer overhead —
`FixedMeasurer::measure_text` is one multiply) are NOT targets.

## Audit findings (verified 2026-11-07 — do not re-derive, verify)

Text chain today (every step clones):

1. DOM: `NodeKind::Text(String)` — owned per text node.
2. Tree build (`crates/veyra-layout/src/build.rs:246-253`):
   `t.clone()` → `leaf.text = Some(text)`.
3. `LayoutNode.text: Option<String>` (`tree.rs:86`).
4. `collect_atoms` (`inline.rs:502`): `node.text.clone()` → local
   `String` → `tokenize_text(&text, …)` borrows it.
5. `tokenize_text` / `tokenize_collapsed`: per word
   `String::new()` + `word.push(c)` (one heap alloc per word);
   per space `c.to_string()` (one heap alloc per space);
   `mk` closure takes `text: String` → `Atom.text: String`
   (`inline.rs:69`); `family: family.clone()` per atom
   (`font_family()` in `lengths.rs:163` itself builds a fresh
   `String` from the style on every call).
6. Fragments: `InlineFragment { text: a.text.clone(), … }`
   (`inline.rs:336`) — another String clone per Word fragment;
   `InlineFragment.text: String` (`tree.rs:44`).
7. Paint (`display.rs:1170-1177`): `frag.text.is_empty()`,
   `shape_text(&frag.text, …)`; `font_family(frag_style)` at
   `:1174` builds a fresh String per fragment (paint-side;
   OUT OF SCOPE unless trivial — record as follow-up).

`frag_map` chain:

- `frag_map: HashMap<Vec<usize>, LayoutRect>` (`inline.rs:255`),
  one map per `layout_inline` call; insert via
  `frag_map.entry(a.leaf_path.clone())` (`:342` — a `Vec<usize>`
  heap alloc per fragment, plus hashing); consumed by
  `assign_rects(node, path, &frag_map, …)` (`:396`, `:413`,
  `:417` `frag_map.get(&path)`).

Corrections to the original proposal (agreed with El before Gas):

- `String::new()` per atom is FREE (no heap alloc). The expensive
  ones are per-word Strings, `c.to_string()` per space, and
  `family.clone()` per atom. Target those.
- Pure `&'a str` into the tree does NOT compile: atoms live in
  `Collector` while the tree is mutated (`mem::replace` on
  children + recursive `layout_node` on atomic targets). The
  vehicle is `Rc<str>`, not `&'a str`.
- `Cow<'a, str>` is premature: `text-transform` does not exist
  in Veyra; nothing mutates text today. `Rc<str>` now, `Cow`
  when transform lands.
- The `frag_map` hashing is NOT the biggest cost — the
  `leaf_path.clone()` Vec alloc per insert and the
  `a.text.clone()` per fragment are. The HashMap swap helps,
  but the `Rc<str>` change is what kills the fragment clone.

## Part A — Rc<str> text chain

A1. `LayoutNode.text: Option<String>` → `Option<Rc<str>>`
    (`tree.rs:86`). Tree build (`build.rs:246-253`): the single
    per-text-node copy stays, but lands in an `Rc`:
    `Rc::from(t.as_str())` (or equivalent — one allocation per
    text node, same as today's clone, but now shareable).
    DELIBERATE SCOPE BOUNDARY: DOM `NodeKind::Text(String)` is
    NOT changed (that ripple reaches the parser, JS
    `textContent`, engine-api). One copy per text node at tree
    build is acceptable; record the DOM change as a follow-up.

A2. `collect_atoms` (`inline.rs:502`): `node.text.clone()` becomes
    an `Rc` clone (refcount bump, no copy). `tokenize_text` /
    `tokenize_collapsed` keep taking `&str` (borrowed from the
    local `Rc`).

A3. Words become slices, not Strings. A word is a contiguous
    substring of its source text run, so an atom must NOT own a
    fresh `String` per word. Contract:
    - `Atom` keeps the source run as `text: Rc<str>` plus a byte
      range into it (`text_start: u32`, `text_end: u32`, or a
      `Range<u32>` — implementer's choice, one field pair).
    - Add `Atom::text(&self) -> &str` (`&self.text[self.range]`)
      and route EVERY current `a.text` use through it
      (measurement call sites, fragment creation).
    - Space atoms: the space char IS in the source run — slice
      it, do not `c.to_string()`. (`pre` mode tabs: same, slice
      the tab; the `space_w * 4.0` width rule is unchanged.)
    - Break / Atomic atoms (no source run): use ONE shared empty
      `Rc<str>` (e.g. a `OnceLock<Rc<str>>` or a module-level
      helper — implementer's choice; do NOT allocate an `Rc`
      per atom). `String::new()` was free, so this must stay
      free.
    - The `mk` closure takes the run `Rc<str>` + range instead
      of an owned `String`.

A4. `font_family()` (`lengths.rs:163`): return type `String` →
    `Rc<str>` (build once, share across atoms). Update all call
    sites: `inline.rs:487, 522, 610` and paint `display.rs:1174`
    (`shape_text` takes `&str`; `&Rc<str>` derefs — paint logic
    unchanged).

A5. `InlineFragment.text: String` → `Rc<str>` + the same byte
    range (`tree.rs:44`). Fragment construction (`inline.rs:336`)
    shares the atom's `Rc` (no clone). Paint (`display.rs:1170-
    1177`) slices via the range; `is_empty()` via the accessor.
    Atomic fragments (`inline.rs:376`, `String::new()`) use the
    shared empty `Rc` from A3.

## Part B — flat frag Vec

B1. Replace `frag_map: HashMap<Vec<usize>, LayoutRect>` with a
    flat `Vec<(Vec<usize>, LayoutRect)>` (or a small dedicated
    struct — implementer's choice). Union semantics are
    UNCHANGED: same path inserted twice → union the rects
    (today: `entry.or_insert(rect)` then `*entry =
    entry.union(rect)`).

B2. Lookup in `assign_rects`: binary search on the sorted Vec
    instead of `HashMap::get`. The fragments are created in
    document order and `assign_rects` walks in document order;
    pre-order DFS paths are lexicographically ordered, so the
    Vec SHOULD already be sorted — prove it with a test (a
    nested-inline fixture asserting sorted order). If the
    invariant does not hold, `sort_unstable_by` on the path at
    the end of fragment placement (cheap for these sizes) is
    the safe default. Either way the table must show the Vec
    is sorted before lookup.

B3. `assign_rects` signature: `&HashMap<Vec<usize>, LayoutRect>`
    → the sorted slice type. All call sites updated (`:396`
    plus the recursive call).

## Part C — verification (same discipline as M11/M12)

- `cargo test --offline`: expect 443 + new tests, 0 failed.
  New tests (minimum):
  1. `atoms_share_one_rc`: all Word/Space atoms from one text
     run share ONE allocation — `Rc::ptr_eq` against the run.
  2. `fragment_text_slices`: `Atom::text()` / fragment text
     equals the original word/space strings, including a
     `pre` fixture with tabs and a `pre-line` fixture.
  3. `frag_vec_sorted_and_equivalent`: nested-inline fixture —
     the flat Vec is sorted by path AND every lookup returns
     the same rect the old HashMap returned (build both in
     the test, compare).
  4. Empty-text atoms (Break, Atomic) allocate nothing new
     (shared empty `Rc` — `ptr_eq` across atoms).
- M11 hash tests MUST stay green and byte-identical
  (style `0x6a9085a8656cf962`, geometry hashes in
  `layout.rs`): geometry and style output may not change by
  one pixel. If any hash moves, the change is WRONG — revert
  and re-investigate, do not update the hash.
- `cargo test --no-default-features -p veyra-engine-api -p veyra-js -p veyra-layout`
  (expect 155+), `cargo test --features real-text -p veyra-paint`
  (expect 40), `cargo build` 0 warnings.
- Bench (release, median 7, FROZEN fixtures): `veyra bench`
  + `veyra bench --profile`. Report before/after for
  layout-10000, layout-block, style-compute, layout-1000,
  resize-media / resize-plain. Expectation: segmentation
  and alignment shares drop; the other phases stay within
  VM variance (~±10-15% is noise — the M12 report documents
  layout-10000 varying 48–113 ms on an identical binary).
  Do NOT promise a number in advance.
- `veyra layout-fuzz --iterations 2000` (release), 0 panics.
  Also js/resource/image/net/composite fuzz regressions
  (100 each, 0 panics).
- Pixel smoke: re-run the M12 responsive composite check
  (flex row 800px → column 400px) and decode the PNGs —
  pixels must match the M12 verification exactly.
- Docs: `PERFORMANCE_EVALUATION.md` §9 (M13: before/after
  table + what moved and what did not), `BENCHMARKS.md`,
  `ARCHITECTURE.md` (Rc<str> chain + flat frag Vec),
  `ROADMAP.md` (M13 done + next milestone), `ENGINE_DECISIONS.md`
  §22, `M13_PLAN.md` (this file → DONE), new
  `docs/INLINE_ALLOC_EVALUATION.md` with a deviations section.

## Hard rules

- No change to line-breaking decisions, alignment math, the
  cascade, or any style/layout output. Representation only.
- No bench fixture changes. No existing test expectation
  changed (only new tests added). No new dependencies.
- No DOM change (`NodeKind::Text(String)` stays). No `Cow`
  (no text-transform). No paint-side redesign (only the
  `font_family` return type + fragment slicing at the two
  call sites).
- Fuzz in release. Measured numbers only — every bench claim
  from a run you performed, median of 7, with the run's own
  before/after in the same session.
- If a sub-change shows no measurable win, say so with
  numbers and keep it only if it does not regress anything.
  Do not invent a win.

## Out of scope / follow-ups (record, do not build)

- DOM `NodeKind::Text` → `Rc<str>` (parser + JS bindings ripple).
- `Cow<'a, str>` when `text-transform` lands.
- Paint-side `font_family` per fragment (one alloc per
  fragment in `display.rs:1174` — adjacent, not this milestone).
- Interning `font_family` per style (one alloc per
  `tokenize_text` call remains).
- Inline remainder (~20%: atomic layout loop + setup) and
  margin (~18%) — still the next targets after M13.
