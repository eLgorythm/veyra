# M272 Evaluation — Paint damage tier 1

## 1. Scope

El gassed 2027-01-01 (Machi paint/compositor research basis):
damage-rect smarter + raster per-rect, chunk-diff display
list, occlusion skip. Gate: pixel-differential identical vs
full raster, re-raster ≤5% of layer on a small mutation,
capture never serves a stale frame. Negctl M271
(`2dc0d761`), full chain, README last-5, roadmap.

## 2. Before

`Compositor::set_content` rebuilt every layer on every
content change, marked the whole subtree raster-dirty and
damaged the full viewport. A one-element colour change
re-rasterized every layer at full size. Damage rects existed
(`DamageTracker`) but were advisory — no raster path read
them, and nothing measured re-rasterized pixels.

## 3. What landed

- **Reconcile** (`veyra-compositor`): fresh layers are
  matched structurally against retained layers (name,
  bounds, opacity, transform, clip, scroll-ness). Compatible
  layers keep their raster; incompatible layers, added or
  removed layers, and a changed document-scroll offset
  (the root raster is windowed by it) fall back to a full
  re-raster of that layer.
- **Chunk-diff**: common prefix/suffix of the item lists are
  trimmed (`DisplayItem: PartialEq`); the paint rects of the
  changed middle (old and new), padded for anti-aliasing
  (text: +0.6·font-size for overhang), coalesced, become the
  layer's damage rects. A changed item without a paint rect
  damages the whole layer. Identical content damages
  nothing and re-rasters zero pixels.
- **Per-rect patch raster**: each damage rect re-renders
  every item intersecting it into a rect-sized pixmap and
  replaces those pixels in the retained raster — the same
  pixels a full raster produces. Damage covering ≥60% of
  the layer takes the full-raster path instead.
- **Occlusion skip**: in the patch path, an item fully
  covered by a later opaque square-cornered background is
  dropped (it cannot contribute a pixel).
- **Accounting**: `FrameOutput.rasterized_pixels`, compositor
  `last/total_raster_pixels`, exposed as CDP
  `Performance.getMetrics` `LastRasterPixels` /
  `TotalRasterPixels` (real counts; zero before first frame).
- Capture (screenshot/print) composites through the same
  damage path — it is never a stale cached frame; the gate
  proves the pixels equal a fresh full raster.

## 4. Gate

Twins, 9 checks each:
`playwright-m272-paint-damage.mjs` (CDP) and
`puppeteer-m272-paint-damage-bidi.mjs` (BiDi). Page: 60
cells + target/label/occluded pair. Checks: first-frame
full raster + metrics (CDP), small mutation re-raster
≤5% (CDP metrics), pixel-differential vs a fresh page with
the final DOM (colour, text, added, removed, heavy
2000-cell page), occluded mutation pixels unchanged,
unchanged frame re-rasters nothing (CDP) / identical
screenshot (BiDi), large mutation falls back to a large
raster (CDP).

Unit tests: `m272_small_mutation_patches_damage_only`
(patch ≤5%, presented pixels byte-identical to a fresh
full raster), `m272_unchanged_content_rerasters_nothing`.

## 5. Honest remainders

- Tier 1 only: no tile cache (tier 2, conditional), no
  damage subtraction for regions covered by later sibling
  *layers* (occlusion is item-level within a layer), no
  partial raster for a layer whose bounds moved (full
  re-raster), structural layer matching only (a layer
  inserted mid-tree shifts siblings to full re-raster).
- Layout and paint (display-list rebuild) still run in
  full on mutation; only raster is partial. Screenshot
  latency on a heavy page is dominated by that rebuild,
  measured during gate calibration — the raster saving is
  proven by pixel accounting, not wall-clock.
- BiDi has no metrics surface, so the ≤5% budget is proven
  on the CDP lane; the BiDi lane proves pixel-differential
  through its own screenshot path. Consequently the BiDi
  negctl passes its differential checks (a full raster is
  also pixel-correct); the CDP negctl fails on the missing
  metrics/budget. Both are recorded as-is in §6.
- Text damage padding is heuristic (0.6·font-size); glyphs
  overflowing further (rare combining marks) could clip.
  The differential gate covers ordinary text mutation.

## 6. Verification chain

Logs in `~/workspace/m272-logs/`, sequential. The chain
died twice (VM restarts) and hit disk-quota linker bus
errors in the realtext/nodefault battery phases; phases
were rerun in full after aggressive deps cleanup
(jobs=1), never counted from partial runs. One real bug
was caught by the battery and fixed before the final
chain: a document-scroll rebuild carried the root's
stale windowed raster (reconcile compared against the
already-moved doc_offset; now compares against the
offset the retained layers were built for) —
`engine_document_scroll_windowed_reraster` covers it.

- Gate M272: CDP **9/9**, BiDi **9/9**. Negctl M271
  (`2dc0d761`): CDP **3/9** (no raster metrics/budget),
  BiDi **9/9** differential (expected — see §5).
- Gates M242–M271: all exit 0 except M260 CDP timing
  check 6 (7/8); identical failure on the M271 negctl
  in the same window (gcsOffset 1615 vs 1669) — load
  flake, not a regression. Negctls exit 1. React bench
  exit 0.
- Battery: default **2196/0**, realtext **2218/0**,
  nodefault **2196/0**, stub **91/0**, TND **104/47**
  exit 101 (expected set), fuzz 2000/0 panics, M11
  style+geometry hashes unmoved.
- Regressions **487/490**: failures are the M260 timing
  flake above plus external probe/wikipedia timeouts;
  non-external effective **487/488**, 488/488 counting
  the negctl-identical M260 flake.
- Raw **17/17**, Gate3 **23/23**, jscompat
  **149+149+6**, first-use known-fast median 27.8ms.
- Binary shas stable pre/post battery: debug
  `cd3780f8`, release `b494ece2`.

## 7. Parent verdict
Parent rerun CDP gate 9/9, sha cd3780f8 matches builder. DONE.
