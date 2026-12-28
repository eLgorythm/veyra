# M260 Plan — flush hemat (layout/style invalidation tier murah)

Trigger: Guin JIT profiling found layout-thrash fixture 28.8s; audit
~/workspace/proactivity/audit-layout-thrash-2026-12-28.md verified in
code at M259. El gassed 2026-12-28 13:52 WIB.

Scope (no new architecture):
1. Split style vs layout generation counters; bump_style_generation
   (value/selection/validity) raises style only.
2. setAttribute/removeAttribute with unchanged value raises nothing.
3. Layout flush reuses cached style map when generation matches —
   one restyle per generation.
4. Style hook checks cache (generation+viewport) before fingerprint;
   fingerprint only on generation change.
Preserve M232 generation gate: consecutive reads without mutation O(1).

Out: invalidation maps, incremental subtree layout, per-attribute
selector-risky splits.

Gate twins playwright-m260-flush.mjs / puppeteer-m260-flush-bidi.mjs:
thrash write-read correctness + flush-count observable, getComputedStyle
then offsetWidth single restyle, same-value setAttribute no flush,
input.value write no layout flush, negctl M259 (74de2b19) fails.
Measure thrash fixture before/after same workload.
Battery/gates/regressions/TND/fuzz/M11, known-fast pin 50 unmoved.
