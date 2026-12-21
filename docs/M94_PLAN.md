# M94 — Small-fixes bundle: second-load retention, tab-A external-sheet loss, corrupt PNG fixture, old-formula line

## §0 — Scope and the deferred design decision

Four items, all carried from the open-items list (M80 plan item 14,
renumbered after the Nagle shift; the fourth is M93 §7.6's named
candidate). Items 1–2 touch engine code; items 3–4 are a fixture and
a harness line. No behaviour change is smuggled in under any of
them — each item's behaviour surface is stated in its own section.

**Deferred decisions (measurement decides, not this plan):**
- Item 1 (retention): fix ONLY if the measurement finds a holder —
  something stored twice or a live reference to dead data. If the
  composition is bounded cache content and/or allocator retention,
  the outcome is MEASURED NO-WIN with the numbers (M76/M77/M90
  precedent) and the +18 MiB bar stands as a cache-fill bar.
- Item 2 (tab A): the fix shape is (b) selective retain (see §3);
  (a) per-tab memo is the fallback if (b)'s reference scan proves
  awkward in code; (c) no-wipe is NOT authorized — it changes
  staleness behaviour for every navigation and needs El's decision
  (M47's warning, repeated here deliberately).

**Explicitly NOT in M94:** M79 (parked), Bab IV thesis measurements
(excluded), the M92 §6 items (insert bucket ~2.4 ms needs a
different map shape; `Cow`-returning `resolve_var` — separate
milestones), the old-formula line is item 4 here, not a separate
milestone.

## §1 — Audit findings (parent, verified in code 2026-11-19)

### Tab A — mechanism confirmed, still present

- `crates/veyra-engine-api/src/lib.rs:4594-4595`, in
  `load_subresources`, runs on EVERY navigation:
  `self.fetched_sheets.remove(&active_ctx);`
  `self.script_sources.remove(&active_ctx);`
  The memo is keyed by CONTEXT (`fetched_sheets:
  HashMap<String, CappedMap<String, Stylesheet>>`, :353) — there is
  no tab dimension. The comment at :4586-4593 even records the M42
  reasoning ("navigating tab A no longer wipes tab B's external
  sheets") — but that is about OTHER contexts. Two tabs in the SAME
  context share `active_ctx`, so tab B's navigation wipes tab A's
  sheets.
- Consumption, `computed_styles` (:2828): for each external `<link>`
  sheet it does `fetched_sheets.get(&ctx).and_then(|m| m.get(&url))`
  and, if absent, silently SKIPS the sheet — no re-fetch. Switching
  back to tab A recomputes styles with the sheet missing. This is
  exactly the M47 §6 finding (`MEMORY_PROGRAM_EVALUATION.md:1198`,
  parent-confirmed §7 caveat 3: "real and stays open").
- `script_sources` has the identical wipe line. Whether the script
  loss matters depends on its read sites — check them; scripts are
  consumed at load time, so the loss may be harmless for scripts
  even though the wipe is the same shape. Fix both memos with the
  same change (the wipe is two adjacent lines) and gate on sheets.
- Test home exists: `crates/veyra-engine-api/tests/multitab.rs`
  has a `two_tabs()` helper (:50).

### Retention — five holders eliminated by code read

Gate 2 anchor (M92 parent, `audit-rss-server.mjs`, release
server): blank 18,452 KiB → wiki-1 76,144 → wiki-1 after-5s-idle
76,740 → wiki-2 93,376 → wiki-2 idle 93,376 (flat) → example.com
93,764. Retention = **+16,636 KiB** (wiki-1-idle → wiki-2-load).
History: M47 Phase 4 +23.6 MB → +15.7 MB; M70 +17.1 MiB; M74
+16.9 MiB; M92 +16.2 MiB. Example.com after wiki-2 adds only
+388 KiB — the retention scales with page size.

Eliminated (read, not assumed):
- Old DOM root / old styles: freed on navigation. Phase 4 proved
  it by probe (root 2 → 1 after the post-drop `force_collect`),
  and `tests/m47_phase4.rs::old_root_released_after_navigation`
  still guards it (root/style/html probe-only after navigation).
- NetworkLog: `clear()` at the start of every navigation
  (`network.rs:499-502`) + per-document body cap
  `NETWORK_STORE_CAP_BYTES` = 32 MiB (:48).
- ImageCache (`veyra-resource/src/cache.rs`): keyed by
  (context, URL); `insert` REPLACES the same key and adjusts the
  byte count — no duplicates on load 2. Has `bytes()` (:112) and
  `len()` (:122) accessors. Cap 32 MiB, oldest-first eviction
  before batch 2.
- `fetched_sheets` / `script_sources`: wiped per navigation (see
  above) — they retain nothing across navigations at all.
- `loaded_resources` / `module_resources`: cleared per navigation
  (:4596-4597).

Still open (the measurement must close these):
- HTTP cache (`veyra-net/src/cache.rs`, `bytes()` :83, `len()` :75)
  — per-context, caps from config (`cache_max_entries` /
  `cache_max_bytes`, `client.rs:679-683`; record the configured
  values in the eval). Load 2 serves 304s from it — does the cache
  grow on load 2 (new entries? 304 handling?), or stay flat?
- History HTML (last-20 entries, `history.rs:51`) — load 1's
  ~1.1 MB HTML is retained after load 2. ~1.1 MB, not 16.6 — a
  contributor, not the answer.
- Sharing cache (M78 LRU 32) / style stored accounting (M70:
  4,762,223 B) / JS heap of the new runtime / compositor raster —
  all live-sized, same size class as load 1's; the measurement
  must show whether any of them STEPS UP on load 2.
- Allocator retention: VmRSS counts freed-but-not-returned pages.
  Load 2's transient allocations (parse + style + layout + paint
  of a second Wikipedia) can extend the heap, and glibc does not
  return the pages. The wiki-2-idle flatness (93,376 → 93,376)
  is consistent with this. Discriminator: trim after wiki-2 idle
  and re-read VmRSS (see §2 step 3b).
- The `[m47-audit]` per-structure instrumentation is GONE from the
  tree (zero matches in `crates/`) — the builder re-adds temporary
  instrumentation for this milestone and removes it before the
  gates (M47 precedent: `[m47-3]` diagnostic, deleted after use).

### PNG fixture — CRC proof already in hand

`crates/veyra-devtools/tests/client/cdp-preload.mjs:57`,
`fixturePng` (68 bytes decoded): signature OK, IHDR CRC OK
(1×1, 8-bit, colortype 4 grayscale+alpha), **IDAT CRC MISMATCH**
(stored `efa2a75b`, computed `abdf76ae`), IEND CRC OK. Corrupt,
confirmed — M54's note was right; first CRC-level proof
(`m94-logs-v/groundwork-png-fixture.md`). Candidate replacement,
verified CRC-OK (70-byte standard 1×1 transparent RGBA):
`iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==`.
Note the colortype change 4 → 6; both are valid 1×1 transparent
PNGs. `goto-timing.mjs` ALREADY uses this exact base64 — the
replacement aligns the two fixtures.

## §2 — Item 1: second-load retention (measure first, fix second)

Step 1 — Reproduce the baseline. Copy `audit-rss-server.mjs`
from `m92-logs-v/` into `m94-logs-v/` (it is the M74 script,
copied verbatim down the chain — do NOT rewrite it) and run it
against the release server. Expected: wiki-1-idle ≈ 76,740 KiB,
wiki-2 ≈ 93,376 KiB, retention ≈ +16,636 KiB. If the baseline
does not reproduce within session noise, stop and report — do not
proceed to step 2 on a different number.

Step 2 — Composition table. Add a TEMPORARY `[m94-audit]` print
in the engine, sampled at wiki-1-after-5s-idle and at
wiki-2-after-load: sheet bytes (`cached_sheet_bytes()`),
script bytes (`cached_script_bytes()`), HTTP cache bytes +
entries (per context), image cache bytes + entries
(`ImageCache::bytes()` / `len()`), history HTML bytes,
sharing-cache entries, style stored bytes, NetworkLog stored
bytes. Add temporary accessors only where none exists; remove
all of it before the gates (grep-verify zero `[m94-audit]`
markers, M47 precedent).

Step 3 — Discriminators, in this order:
  (a) 25-nav plateau re-check on the current tree (M47's plateau
      was pre-M70/M78). If RSS flattens after load 2–3, the
      retention is one-time fill, not a leak — the fix, if any,
      is about the SIZE of the fill, not a holder.
  (b) Allocator test: after wiki-2 idle, trigger a trim
      (`malloc_trim` via a temporary test hook, or
      `MALLOC_TRIM_THRESHOLD_` on the server process) and
      re-read VmRSS. If RSS drops toward wiki-1, the retention
      is allocator-held freed pages.
  (c) Cache-content test: HTTP-cache bytes + image-cache bytes
      at the two sample points. If the delta ≈ cache growth,
      record the configured caps and whether the growth is
      bounded by them (image cap 32 MiB already binds; HTTP
      caps come from config — record them).

Decision rule (§0): fix ONLY a found holder/duplicate. If the
composition is bounded cache + allocator retention, report
MEASURED NO-WIN with the composition table, the plateau, and
the trim result — and the +18 MiB bar stands (restated as a
cache-fill bar, not a leak bar). Do NOT "fix" it by flushing
caches on navigation: that would trade the retention for
re-fetch latency on every navigation and is a behaviour change
disguised as a fix.

## §3 — Item 2: tab-A external-sheet loss

Fix (b) selective retain (recommended): in `load_subresources`,
BEFORE the wipe, compute the set of sheet/script URLs referenced
by the OTHER live tabs' documents in the same context (the engine
holds `browser.tabs`, each with a `document`; parse the
`<link rel=stylesheet>` / `<script src>` URLs the same way
`collect_resources` does), then remove only memo entries whose
URL is in NEITHER that set NOR the navigating tab's new
document. Effect: tab B's navigation drops B's own old sheets
(B re-fetches its new document's sheets right after) and keeps
A's. No duplication, no cap re-scoping, staleness unchanged for
the navigating tab (its old sheets are dropped exactly as today).
Edge cases to record in the eval: two tabs showing the same sheet
URL share one entry (retained for the other tab — correct); a
closed tab's sheets can linger until the next navigation in that
context or cap eviction (bounded by the 64-entry / 32 MiB caps —
acceptable, note it); `dispose_browser_context` still removes the
whole context map (:926).

Fallback (a) per-tab memo: key the memos by (context, tab, URL)
instead. Same bug fixed, but the same sheet is stored once per
tab — duplication across tabs in one context — and the
per-context caps must be re-scoped (one map keyed by (tab, URL)
with the cap still per-context is the least-bad shape). Use (a)
only if (b)'s reference scan proves awkward in code; say so in
the eval if you switch.

NOT authorized (c) no-wipe: relying on caps + HTTP revalidation
for staleness changes behaviour for every navigation (a changed
sheet is served stale until cap eviction). That needs El's
decision, not the builder's.

Gate: new engine test in `tests/multitab.rs` (use the existing
`two_tabs()` helper): tab A loads a page with an external sheet
(TestServer serves the CSS; assert the sheet's rule applies via
`computed_styles`), tab B (SAME context) loads a different page,
switch back to A, assert A's sheet rule STILL applies. Before
the fix this test must FAIL (reproduce the loss first — the
failing test is the proof the mechanism is what §1 says).
Also assert the navigating tab's own sheets are NOT stale-kept:
tab B's old sheet rule must NOT apply to B's new page.

## §4 — Item 3: PNG fixture; item 4: old-formula line

Item 3: replace the base64 at `cdp-preload.mjs:57` with the §1
candidate. After the edit, re-run the CRC check on the bytes in
the file (the same python check as the groundwork note) — the
replacement must verify CRC-OK in place, not just in the note.
Gate: the preload gate (`cdp-preload.mjs` is in the regression
glob) + full regressions 91/91.

Item 4: delete the SUPERSEDED old-overhead print in `bench.rs`
(the dual-report was kept for exactly one milestone — M93 was
it). `verify-formula.py` must still VERIFY-OK on the new-only
output — if the script parses the old line, update the script
in the same change and say so. Re-run the style-profile bench
once (release, median of 7) and confirm the new numbers are
identical to M93's parent clean run (wall 22.54, sum 21.65 /
96.0%, new overhead 4.23 ms, reads 82,869). Zero behaviour
change — harness-only.

## §5 — Gates

### Gate 1 — per-item (builder measures, parent adjudicates)
- Item 1: baseline reproduced (§2 step 1) + composition table
  (§2 step 2) + all three discriminators (§2 step 3) + verdict
  (fix with the holder named, or MEASURED NO-WIN with the
  plateau + trim evidence). If a fix ships: the retention number
  after the fix, same script, same session, and the 25-nav
  plateau re-checked.
- Item 2: the new `multitab.rs` test FAILS before the fix and
  PASSES after; the navigating tab's own sheets are not
  stale-kept (assert in the same test); preload gate green.
- Item 3: CRC-OK in place + regressions 91/91.
- Item 4: `verify-formula.py` VERIFY-OK on new-only output +
  bench new numbers identical to M93 parent clean.

### Gate 2 — zero drift (parent re-runs the battery)
Anchors (M93 parent): default 1394/0, real-text 1414/0,
no-default 1394/0, stub 52/0, TND 71/47 (failure-set diff vs
M93 must be EMPTY — extract ONLY lines matching
`^test.* \.\.\. FAILED`), fuzz 2000/2000, M11 ✓✓, cross-check
4325/47. The retention script re-runs here too (its number is
Gate 1 for item 1, but the script lives in the Gate 2 run);
record the new wiki-1/wiki-2 figures in §7.

### Gate 3 — regressions / raw / Gate 3 / probes (parent runs)
Anchors: regressions 91/91, raw 9/9, Gate 3 23/23, modern
probes 11/11 firstFailure null on both drivers. The single
known environmental flake is `playwright-wikipedia.mjs` (DEBUG
binary, 10 s timeout, live Wikipedia) — if it fails, prove with
the standing procedure (copy inside the client dir, four
`10_000`→`30_000` + `target/debug`→`target/release`,
diff-verify, run, delete the copy).

## §6 — Scope guards and logistics

- Drivers: copy ALL FOUR suite drivers (`run-battery.sh`,
  `run-regressions.sh`, `run-raw.sh`, `run-gate3.sh`) from
  `m93-logs-v/` into `m94-logs-v/` and update the hardcoded `L=`
  in EVERY one FIRST, then diff all four against M93's before
  the first run (M80/M93 lesson — a stale `L=` overwrites the
  previous milestone's logs).
- Run suites SEQUENTIALLY on an idle VM; never start a second
  full cargo run beside a live one. `cargo build --offline`
  (debug + release) before gates — gate scripts do NOT rebuild
  the binary. Check `ps` for foreign heavy processes (other
  chats' builds share this VM) when numbers look bimodal.
- Temporary instrumentation (`[m94-audit]`, temp accessors, temp
  trim hook) is removed before the gates; grep-verify zero
  markers. `bench.rs` keeps its M93 shape except item 4's
  one-line deletion.
- Brevity guard for the builder: all long output to log files
  under `m94-logs/`; the report-back to the parent is one
  concise message (numbers + file paths), never a pasted log.
- Eval doc: `docs/M94_SMALL_FIXES_EVALUATION.md`, §§1–6 builder,
  §7 parent (same shape as M93's: §7.1 code read, §7.2 Gate 1,
  §7.3 Gate 2/3, §7.4 keep decision, §7.5 zero drift, §7.6
  verdict). No COMPATIBILITY clause unless item 1 or 2 changes
  observable behaviour — if item 2's selective retain changes
  what a tab shows after a switch, that IS a behaviour fix and
  gets a "Since M94" clause; the parent decides in §7.4.
