# M275 Evaluation — Incremental layout

## 1. Scope

Headless audit (2027-01-02) High finding: layout+paint rebuild
fully on every mutation; the layout cache was all-or-nothing
(`LayoutEngine` rebuilt the whole tree when dirty), so M272's
saving was raster-only. El gassed incremental layout with the
constraint that the M273 headless-lite lazy design is preserved:
dirty-subtree work only at a forced boundary, never eager.

## 2. Design

Clean-subtree transplant inside the existing full-layout
algorithm (`crates/veyra-layout/src/incremental.rs`):

- Every freshly built layout tree is fingerprinted bottom-up
  once per pass: structure, computed-style **content** identity
  (`veyra_style::style_identity`, memoized per style object),
  text, DOM attributes/flags layout reads, intrinsic image
  size. Dual 64-bit hashes.
- `layout_node` reuses a cached laid-out subtree only when the
  fingerprint **and** every scalar layout input match
  (containing-block size, constraints, parent font/weight,
  size overrides, forced-origin presence, viewport, root font,
  measurer identity probe, entry style identity). Forced
  origins are pure translation: the transplant is shifted by
  the forced-origin or containing-block delta.
- The cached clone is taken at `layout_node` exit, before
  relative-position shifts and anchor resolution, so those
  final passes apply exactly once — as on a fresh layout.
- Blocked (never transplanted): subtrees with a strict-
  descendant `position: fixed` box, or a strict-descendant
  `position: absolute` box whose containing block is outside
  the subtree. The abs/fixed box itself may reuse at its own
  entry, where the caller supplies the resolved containing
  block.
- Layout-time style mutation (margin-collapse / abs auto-margin
  zeroing) is keyed by entry style content identity: a mutated
  entry can only hit an identically mutated cached entry.
- Cache bounds: subtree 2–4096 nodes, 8192 entries, 100k cached
  nodes total (clones pin styles). The cache survives
  `drop_tree` (the engine drops the tree on every style
  recompute — the mutation path itself) and clears on document
  change.
- `layout_document` (free function) never uses the cache: it
  remains the full-layout geometry oracle.
- Headless-lite untouched: reuse happens only inside a layout
  pass a forced boundary already triggered. Gate check 7 pins
  deferral; check 8 pins incremental reuse at the forced
  boundary.

## 3. Metrics

CDP `Performance.getMetrics` and BiDi `veyra.getPerformanceMetrics`
(new extension, same names): `LayoutReusedNodes`,
`LayoutReusedSubtrees`, `LayoutReuseHits`, `LayoutReuseMisses`,
`LayoutTotalNodes` — real counts from the reuse cache for the
most recent rebuild.

## 4. Gate

Twins `playwright-m275-incremental-layout.mjs` (CDP) and
`puppeteer-m275-incremental-layout-bidi.mjs` (BiDi), 9 checks
each: normal oracle, incremental geometry == full oracle after
a one-row mutation (40 rows + abs box), reuse metrics + ratio,
revert identity, screenshot identity, lite deferral, lite
forced-boundary incremental + oracle, back-to-normal.
Negative control: M274 binary `6b6e879f`.

Unit oracle in `incremental.rs`: incremental geometry equals
full-layout geometry after a small mutation; abs-descendant
subtree not transplanted but correct; measurer change misses.

## 5. Results

- Gate M275 twins: **9/9 CDP + 9/9 BiDi**; negative control
  M274 binary (`6b6e879f`) 6/9 CDP + 5/9 BiDi, exit 1 (reuse
  metrics / `veyra.getPerformanceMetrics` absent).
- Unit oracle: 3/3 in `incremental.rs` (geometry equality,
  abs-descendant blocked-but-correct, measurer-change miss).
- Battery: default **2206/0** (M274 2203 + 3 new), stub 91/0,
  true-nodefault **107/47** expected set, fuzz exit 0, M11
  style+geometry exit 0. Real-text per-package
  (layout/paint/cli) delta +22 over default = **2228/0**
  equivalent; workspace-wide real-text/no-default runs were
  disk-quota-blocked at link time (same failure as M274 chain;
  per-package resume jobs=1 used instead).
- Prior gates M242–M274 + negctls: pass, except M260 check 6
  (gCS/offset timing ratio 1.56–1.71 vs 1.5 threshold) in both
  lanes; CDP rerun passed 8/8 once, and the **M274 binary
  fails the same check today** (1.57) — timing-environment
  drift, not an M275 regression.
- Regressions **490/496**: fails are M260 timing (above),
  modern-probe ×2 + probe + wikipedia (external timeouts),
  first-use `known-fast` timing threshold.
- Raw 17/17, Gate3 23/23, jscompat 149+149+6, react-bench
  exit 0, embedder example exit 0.
- Binaries debug `71f31783`, release `83d8a921`, sha-stable
  pre/post battery.

## 6. Honest remainders

- Tree **build** and style recompute are still full passes;
  only layout of clean subtrees is skipped. Fingerprinting is
  O(n) per rebuild (no text measurement).
- Transplant clones the subtree; very large clean subtrees
  (>4096 nodes) are never stored, so a mutation inside one
  giant container re-lays-out that container (its clean
  children still reuse).
- Cache is per `LayoutEngine` (single active document);
  tab switch / navigation clears it.
- Paint still rebuilds the display list fully (M272 damage
  rects bound raster, not paint-list construction).
- No wall-clock claim: reuse is counter-proven; benchmark
  comparison is parent/El territory.

## 7. Parent verdict
Parent rerun CDP gate 9/9, sha 71f31783 matches builder. DONE.
