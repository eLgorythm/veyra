# GOTO Latency Evaluation — M72

Measurement only. No optimization, no fix, no architecture decision.
Question: of the goto times seen in the M71 probe (1.4–46 s, debug
binary, live sites), how much comes from (a) debug vs release binary,
(b) live network, (c) engine phases, (d) driver overhead?

## §1 — Method: three separations, each mandatory

**(A) Every number paired release/debug on the same fixture in the
same session.** Debug is a comparison column only. Timing gates are
release-profile gates (standing rule since M70).

**(B) All primary measurements on a local 127.0.0.1 server (no
external network).** Live Wikipedia is ONE reference column, one run,
labeled "live, tidak stabil".

**(C) Per-phase split along `navigate_network_impl`** (`crates/
veyra-engine-api/src/lib.rs`): document fetch, parse, JS-runtime
setup, style compute, subresource batch 1, preload join, subresource
batch 2 / images, JS eval, plus a derived residual (`other`) and a
derived decode (`images_total − batch2`).

Reuse, not new tools: `veyra bench` (median of 7) and the
`latency-bench.mjs` local-fixture pattern. Fixtures are generated,
never copied live HTML:

- `wiki` — `wiki_markup(1150)`: 18,409 nodes, **9,205 styled
  elements** (≈ live Wikipedia's 9,172, M69), 8 inline CSS rules,
  no subresources, no scripts.
- `heavy-sub` — 1 external sheet + 1 external script + 20 `<img>`
  (1×1 PNG), documents `no-store`, subresources `max-age=60`.
- `heavy-js` — one inline script: a 500,000-iteration loop plus a
  DOM write.

Caveats that apply to every number below: median of 7, same session
only (M47 warning: 1 busy core costs 2.3× on the same timer — medians
do not transfer across sessions); per-phase medians do not sum
exactly to the total median, because each row is the median of its
own samples; `other` is the per-sample residual (wall total minus
recorded phases), medianed. Layout and paint do NOT run during
navigate (code-read, verified again in M72: no `layout()`/`paint()`
call in the navigate path) — they are measured as first-on-demand
rows (`layout-1st`, `composite-1st`) instead.

## §2 — Instrumentation (what was built)

Engine (`crates/veyra-engine-api/src/lib.rs:664`):

- `NavigationTimings` — ten `Duration` fields (`total`,
  `document_fetch`, `parse`, `setup_js`, `style`,
  `subresource_batch1`, `preload_join`, `subresource_batch2`,
  `images_total`, `js`). `images_total` INCLUDES the batch-2 fetch,
  so phase sums must not add `subresource_batch2` twice;
  `images_total − subresource_batch2` is decode + cache +
  image-state records (derived).
- `NavPhase` + Engine fields `last_navigation_timings` /
  `nav_timing_accum` + getter `navigation_timings()` (lib.rs:3053)
  and `nav_timing_begin` / `nav_timing_record` /
  `nav_timing_finish`. Timers arm only inside
  `navigate_network_impl` (success return only — a failed
  navigation leaves the previous reading, documented in code);
  `nav_timing_record` is a no-op when unarmed, so the non-HTTP
  branch (`data:` / `about:`) and history traversals record
  nothing. Zero behavior change: `Instant` reads only.
- The `setup_js` phase (`setup_js_for`: new `BoaRuntime` +
  old-runtime release + M47 `force_collect`) was added AFTER the
  first debug run, when the warm `other` bucket came in at ~294 ms
  — an unexplained bucket that size would defeat the milestone,
  so the phase list grew by one (10 phases, not 9). It is the
  single most consequential addition: see §4.

Bench (`crates/veyra-cli/src/bench.rs:1440`, `run_goto_bench`,
gated on network+js+resources): local TCP server (thread per
connection, keep-alive, TCP_NODELAY, 5 s read timeout), cold
(fresh engine per run) for wiki / heavy-sub / heavy-js, warm
(one engine, caches warm) for heavy-sub only; 3 warmup + 7 timed
each; `layout-1st` / `composite-1st` on 7 fresh engines each
after a cold wiki navigate (composite reuses cached layout, so
paint + composite only).

Driver (`crates/veyra-devtools/tests/client/goto-timing.mjs`,
215 lines): one binary via argv[2] (default release), run twice;
local node HTTP fixture server (same 3 fixtures); per fixture a
fresh browser context per sample (cold HTTP cache), 7 samples:
`page.goto(url, {waitUntil:'domcontentloaded'})` → DCL, then
`page.waitForLoadState('load')` → load (cumulative); overhead
rows `startupMs` (spawn → first `/json/version` 200) and
`evaluateMs` (`page.evaluate('1+1')` round-trip floor). `--live`:
one single goto to `https://en.wikipedia.org/wiki/Internet`,
second JSON line, reference only.

Test (`crates/veyra-engine-api/tests/goto_timings.rs`, 111
lines, 4 tests, cfg-gated on network+js+resources): None before
first navigation; simple page records fetch/parse/style/setup;
resource page records batch1/style/batch2/images/js > 0 and
sum(phases) ≤ total; `data:` load publishes nothing. 4 passed.

## §3 — Results

### §3.1 Engine-side bench (median of 7, ms)

DEBUG binary:

| fixture | total | fetch | parse | setup | style | subres1 | join | subres2 | images | js | other | decode |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| wiki cold | 1118.08 | 1.51 | 99.00 | 10.91 | **953.69** | 0.03 | 0.00 | 0.03 | 10.85 | 15.46 | 22.00 | 10.81 |
| heavy-sub cold | 93.00 | 1.15 | 0.24 | 10.58 | 3.35 | 0.22 | 0.01 | 0.88 | **74.86** | 1.35 | 1.46 | 73.99 |
| heavy-sub warm | 375.74 | 0.96 | 0.26 | **291.09** | 3.46 | 0.34 | 0.01 | 0.91 | 74.91 | 1.37 | 1.93 | 74.01 |
| heavy-js cold | 2168.99 | 1.14 | 0.12 | 11.57 | 1.39 | 0.02 | 0.00 | 0.01 | 0.05 | **2155.58** | 0.30 | 0.04 |

Spread (total, min–max): wiki 1105.50–1189.98; heavy-sub cold
92.24–98.38; warm 368.13–376.36; heavy-js 2154.96–2183.59.
On-demand: `layout-1st` 409.72 (394.08–490.64),
`composite-1st` 5021.87 (4996.21–5380.62).

RELEASE binary:

| fixture | total | fetch | parse | setup | style | subres1 | join | subres2 | images | js | other | decode |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| wiki cold | 143.69 | 1.51 | 17.72 | 1.34 | **115.59** | 0.00 | 0.00 | 0.00 | 0.34 | 2.63 | 4.28 | 0.33 |
| heavy-sub cold | 7.05 | 0.46 | 0.06 | 1.20 | 0.60 | 0.66 | 0.25 | 0.26 | **3.35** | 0.18 | 0.33 | 3.09 |
| heavy-sub warm | 52.55 | 0.45 | 0.06 | **47.50** | 0.64 | 0.08 | 0.00 | 0.24 | 2.51 | 0.27 | 0.58 | 2.24 |
| heavy-js cold | 87.49 | 0.95 | 0.04 | 1.87 | 0.42 | 0.00 | 0.00 | 0.00 | 0.00 | **83.90** | 0.06 | 0.00 |

Spread (total, min–max): wiki 139.26–152.75; heavy-sub cold
5.77–12.89 (subres1 one slow sample: min 0.05, max 6.71);
warm 49.08–57.62; heavy-js 86.28–93.89.
On-demand: `layout-1st` 125.13 (94.00–165.95),
`composite-1st` 260.23 (231.88–333.61).

Debug/release ratios: wiki 7.8×, heavy-sub cold 13.2×,
heavy-sub warm 7.1×, heavy-js 24.8×, layout-1st 3.3×,
composite-1st 19.3×. Debug is not a performance profile — never
quote a debug goto number as a user-facing number.

### §3.2 Driver-side (median of 7, ms)

| binary | fixture | goto→DCL | goto→load | engine total (bench) | driver − engine |
|---|---|---|---|---|---|
| release | wiki | 144.02 | 145.36 | 143.69 | +0.33 |
| release | heavy-sub | 44.79 | 45.47 | 7.05 | **+37.74** |
| release | heavy-js | 87.43 | 88.42 | 87.49 | −0.06 |
| debug | wiki | 1118.84 | 1119.89 | 1118.08 | +0.76 |
| debug | heavy-sub | 46.48 | 47.07 | 93.00 | −46.52 |
| debug | heavy-js | 2070.16 | 2071.17 | 2168.99 | −98.83 |

Overhead rows: `startupMs` release median 19.92 (samples
16.30–52.58, first spawn 45.15), debug 28.50 (first spawn
344.38 — cold page-in); `evaluateMs` release 2.11 (first sample
179.30 — first-evaluate JS setup), debug 2.98 (first 537.78).
First-sample effects are real; the median is the right summary.

DCL→load tail (load − DCL): release wiki 1.34, heavy-sub 0.68,
heavy-js 0.99; debug wiki 1.05, heavy-sub 0.59, heavy-js 1.01.
The tail is ~1 ms locally — `load` fires ~1 ms after DCL,
because the CDP DCL event reaches the driver only after
`navigate` returns (see §4.5).

Live reference (release, ONE run, unstable — not a gate number):
`https://en.wikipedia.org/wiki/Internet` goto→DCL 3588.01,
goto→load 3616.69, title "Internet - Wikipedia", tail 28.68 ms.
Live DCL is 24.9× the local wiki fixture (3588 / 144).

## §4 — Separated-cause table and interpretation

### §4.1 The table (release profile — the one that matters)

| Cause | Size (release, median) | Share of its goto | Verdict |
|---|---|---|---|
| Style compute, wiki-scale (9,205 styled) | 115.59 ms | 80.4% of wiki goto | **#1 cause on big pages** |
| JS-runtime teardown on repeat navigation (`setup`, warm − cold) | 46.30 ms | 90.4% of warm heavy-sub goto | **#1 cause on repeat goto** |
| JS execution, Boa no-JIT (500k loop) | 83.90 ms | 95.9% of heavy-js goto | #2 on JS-heavy pages; 24.8× worse in debug |
| First composite, wiki-scale | 260.23 ms | — (not in goto; in screenshot/layout) | #1 cost AFTER goto |
| First layout, wiki-scale | 125.13 ms | — (not in goto) | #2 cost after goto |
| PNG decode (20× 1×1) | 3.09 ms | 43.8% of cold heavy-sub goto | small in release; 74 ms in debug (debug-only pathology) |
| Document fetch (loopback) | 1.51 ms | ~1% | negligible locally |
| Parse, wiki-scale | 17.72 ms | 12.3% | secondary |
| Preload join | 0.00 ms | 0% | not a local bottleneck |
| Driver overhead (CDP round-trip floor) | ~2 ms (`evaluateMs`) | ~1% | negligible |
| Server startup (one-off) | 19.92 ms | — | one-off, not per-goto |

### §4.2 (a) Debug vs release

The profile is the single largest multiplier: 7.8× on wiki-scale,
13.2× on image-heavy cold, 24.8× on JS-heavy, 19.3× on first
composite. The M71 probe's 17–46 s gotos were debug-binary +
live variance; the same class of page is 144 ms locally in
release. Any goto number quoted from a debug binary is wrong by
roughly an order of magnitude — the M70 rule (timing gates are
release-profile gates) is confirmed, not just asserted.

### §4.3 (b) Live network vs engine

Local wiki fixture in release: 143.69 ms engine-side. Live
Wikipedia in release: 3,588 ms DCL — 24.9×. The engine's
local phases sum to ~144 ms; the remaining ~3.4 s is network
(TLS handshake, round-trips, real subresources) plus real-page
work (real CSS/JS, real subresource count). The local fixture
isolates the engine; it does not predict live goto. One live
run only — the live column is a reference, not a benchmark.

### §4.4 (c) Engine phases — the two findings that matter

**Finding 1 — style dominates big pages.** On the wiki fixture,
style is 953.69 ms of 1,118.08 ms in debug (85.3%) and 115.59 ms
of 143.69 ms in release (80.4%). Parse is second (99.00 /
17.72 ms). Everything else is noise at this scale. M70 halved
compute on a 2,005-element doc (46.6 → 23.9 ms release); at
9,205 styled elements the release cost is still 115.59 ms —
style scales with styled-element count, and it is the first
thing to profile for any wiki-scale goto work.

**Finding 2 — repeat navigation pays a runtime teardown that
dwarfs the page.** `setup` on a cold engine is 10.58 ms (debug)
 / 1.20 ms (release) — creating a fresh `BoaRuntime`. On a warm
engine (same engine, second+ navigation) it is 291.09 ms
(debug) / 47.50 ms (release). The difference — 280.51 ms debug,
46.30 ms release — is the old runtime's release
(`release_document()` + M47 `force_collect()` inside
`setup_js_for`, `lib.rs:1052`), paid synchronously on EVERY
same-tab re-navigation. Consequence: warm heavy-sub goto is
4.0× cold in debug (375.74 vs 93.00) and 7.5× cold in release
(52.55 vs 7.05), on a page with almost no content. For the
Playwright use case — scripts doing many gotos on one tab —
this teardown, not the page, is the dominant goto cost.

### §4.5 Driver overhead and the two cross-check gaps

Wiki and heavy-js agree between driver and bench to <1 ms in
release (+0.33 / −0.06) and <1 ms / −4.6% in debug — the driver
measurement is sound, and goto→DCL tracks the navigate wall
total, not the DCL instant: DCL fires BEFORE subresources and
scripts inside `load_html_impl`, but the CDP DCL event reaches
the driver only after `navigate` returns, so goto→DCL ≈ engine
total + CDP floor (~2 ms).

**Gap 1 — heavy-sub, release: driver +37.74 ms over engine.**
The engine's own subresource timings (subres1 0.66 +
subres2 0.26 + images 3.35 ≈ 4.3 ms) do not contain it, and the
CDP round-trip floor is ~2 ms, so ~38 ms sits in the transport
/ fixture-server layer, scales with subresource count (22 here;
0 on wiki/heavy-js, where the gap is ~0), and is
profile-independent (see Gap 2). Leading hypothesis: Nagle /
delayed-ACK (the Linux 40 ms timer) on the node fixture server
— plain `http.createServer`, no `setNoDelay(true)` — against
many small responses. Alternative hypothesis: CDP network-event
fan-out (22 subresources × ~3 events each). Both fit all three
data points; the discriminator is one experiment: serve the
driver fixtures from the Rust bench server (which sets
TCP_NODELAY). If the gap persists, it is CDP events; if it
vanishes, it is the node server. Unresolved in M72 — recorded,
not decided.

**Gap 2 — heavy-sub, debug: driver 46.48 ms vs bench 93.00 ms.**
The driver median is FASTER than the bench cold number because
the bench pays cold PNG decode (73.99 ms) on every fresh engine
while the driver's median sample reuses decoded images from
sample 1 — same engine, fresh context. Inference: the decoded-
image cache is NOT per-context (bytes re-fetch per fresh
context, pixels do not re-decode). Correcting for it, the
driver's debug transport gap is ≈ 46.48 − (93.00 − 73.99) ≈
+27.5 ms — same order as the release +37.74 ms, consistent
with a profile-independent transport component.

**Gap 3 (minor) — heavy-js, debug: driver −98.83 ms (−4.6%).**
Largest cross-harness discrepancy; no mechanism established.
Likely session drift (bench debug ran ~15 min before driver
debug; the M47 caveat covers this order of drift). Not a
finding to act on; both numbers are reported.

Preload join is 0.00 ms everywhere locally: the preload thread
finishes inside the parse+style window. Join only bites when
preload work exceeds parse+style — i.e. live pages with slow
subresources, which the local bench cannot show. The live
DCL→load tail (28.68 ms vs ~1 ms local) hints at that tail,
but one live run cannot separate it.

### §4.6 What M72 did NOT find

- No evidence driver overhead matters (evaluate floor ~2 ms,
  DCL→load tail ~1 ms local, startup ~20 ms one-off).
- No evidence fetch or parse matter at wiki scale (fetch
  1.51 ms, parse 17.72 ms release).
- No evidence the preload join matters locally (0.00 ms).
- No evidence of a layout/paint cost inside goto — there is
  none; layout-1st (125.13 ms release) and composite-1st
  (260.23 ms release) are post-goto costs, paid on first
  screenshot / layout query.
- `other` (residual: DCL firing, record-keeping,
  `resolve_input`) is 22.00 ms debug / 4.28 ms release on wiki
  cold — small once `setup_js` is split out.

## §5 — Zero-drift (Gate 3, parent-verified)

Instrumentation only — behavior unchanged. Battery (driver
`~/workspace/m72-logs/run-battery.sh`, 915 s): default **1209/0**
(M71 1205 + 4 new `goto_timings` tests; per-crate: engine-api
255, paint 38, bidi 85, devtools 106, style 47 — all others
identical to M71); real-text **1229 effective** (1228 in-run +
1 known flake `text::tests::measurer_counters_add_up`, isolated
re-run passed, log `rerun-measurer.log`); no-default **1209/0**;
stub **45/0**; true-no-default **70/47 with the failure set
byte-identical to M71** (47/47, diff empty); M11 style +
geometry **1/1 each, hashes unmoved**; fuzz **2000/2000, 0
panics** (slowest 10,751 µs). Regressions **73/73 effective**
(72 in-run + `playwright-wikipedia.mjs`, the known 10 s
environmental flake, proven with a release 30 s copy:
`{"ok":true,"ms":11113}`, copy deleted); the runner count stays
73, confirming `goto-timing.mjs` is NOT globbed into the suite.
Raw **9/9**. Gate 3 **23/23**. Logs:
`~/workspace/m72-logs/battery-{default,realtext,nodefault,stub,true-nodefault}.log`,
`battery-m11-{style,geometry}.log`, `fuzz.log`,
`regressions.log`, `raw.log`, `gate3.log`,
`rerun-wikipedia.log`.

## §6 — Ordered fix recommendations (recommendations only)

Ordered by measured size on the release profile. None of these
is executed in M72.

1. **Profile style compute on wiki-scale pages** (115.59 ms
   release, 80.4% of goto). Next step is measurement, not a
   rewrite: per-rule / per-element cost inside `compute_map`
   after M70's sharing. Biggest single lever for big-page goto.
2. **Defer or soften the per-navigation JS-runtime teardown**
   (46.30 ms release, 90.4% of warm goto). Investigate whether
   the M47 `force_collect()` after old-runtime release can move
   off the navigation path (idle collection, memory-pressure
   collection, or a cheaper release) — the teardown is paid on
   every same-tab re-navigation and dominates scripts that do
   many gotos. Biggest lever for the Playwright use case.
3. **Decide Boa vs V8 on measurements, not on this milestone.**
   The 500k-loop fixture costs 83.90 ms release / 2155.58 ms
   debug in Boa (no JIT). Before any switch, run the same
   fixtures under V8 (or a Boa-vs-V8 harness) and compare — a
   research task, not a milestone, and NOT decided here.
4. **Profile first composite separately** (260.23 ms release /
   5021.87 ms debug, wiki-scale). It is not in goto, but it is
   the first thing a screenshot gate pays after goto. Debug
   composite is 19.3× release — never quote debug composite.
5. **Discriminate the ~30–38 ms heavy-sub transport gap**
   (one experiment): serve driver fixtures from the Rust bench
   server. Nagle/delayed-ACK vs CDP event fan-out — the result
   decides whether the fix (if any) is fixture hygiene or
   actor event batching. Measurement hygiene, not an engine fix.
6. **No action on PNG decode** (3.09 ms release). The 74 ms
   debug decode is a debug-only pathology; the only rule is
   never benchmark decode in debug.
7. **No action on fetch/parse/preload-join/driver overhead**
   locally.** If El wants the live gap separated further, the
   next measurement is a local TLS server (isolate handshake +
   round-trips from real-page work), not more local fixtures.

## §7 — Parent verification (2026-11-12)

Independently re-measured. All headline numbers confirm the
builder's within a few percent; the two places they differ are
cross-session variance, not discrepancy (see below).

### Builds

`cargo build --offline`, debug exit 0, release exit 0 (fast,
incremental). Logs: `~/workspace/m72-logs-v/build-{debug,release}.log`.

### Bench re-run (release, `bench-release.log`)

Wiki-scale fixture, cold, median of 7: total **140.32 ms**
(builder 143.69, −2.4%). fetch 1.51, parse 17.97, setup 1.34,
**style 112.59 ms = 80.2%** (builder 115.59 / 80.4%), subres1 /
join / subres2 0.00, images 0.36, js 2.56, other 4.12, decode
0.35. Phase sum 136.33 + other ≈ total — internally consistent.

Heavy-sub cold 7.10 ms (builder 7.05), warm **47.66 ms, setup
43.28 = 90.8%** (builder 52.55 / 47.50 = 90.4%). Heavy-js cold
84.41 ms, js 81.14 (builder 87.49 / 83.90).

On-demand release: layout-1st **85.48 ms** (builder 125.13),
composite-1st **218.12 ms** (builder 260.23). The layout-1st
gap is cross-session variance: the headline goto totals match
within 2.4% and the phase split is identical, so this is not a
discrepancy in the measurement — but it does mean layout-1st
numbers should not be quoted to three significant figures.

### Bench re-run (debug, `bench-debug.log`, full run 542 s)

Wiki cold total **1118.37 ms** (builder 1118.08), style 951.34
(builder 953.69) → **debug/release ratio 7.97×** (builder
7.8×). Heavy-js debug total 2077.72 ms, js 2064.15 → ratio vs
release 84.41 = **24.6×** (builder 24.8×). Heavy-sub cold debug
95.22 (builder 93.00), warm 375.43, setup 293.47 (builder
280.51). On-demand debug: layout-1st 397.55, composite-1st
5212.83 → ratio 23.9× (builder 19.3×; same order). PNG decode
debug pathology confirmed: heavy-sub cold decode 75.38 ms
debug vs 3.07 release.

### Driver re-run (release, `driver-release.log`, 11 s)

Wiki goto→DCL median **143.07 ms** (bench engine total 140.32
→ driver−engine **+2.75 ms**; builder +0.33 — CDP floor ~2 ms,
sound). goto→load 144.23 (DCL→load tail ~1.2 ms). Heavy-js
goto→DCL 89.49 (bench 84.41 → +5.08). startupMs median 15.06
(builder 19.92), evaluateMs 1.7 (builder 2.11).

**Transport gap REPRODUCED:** heavy-sub goto→DCL 46.62 ms vs
bench COLD 7.10 (driver uses a fresh context per sample) →
**+39.5 ms** (builder +37.74). Same fixture, same direction,
same magnitude, different session — the gap is real, not a
one-off. The discriminator experiment (serve driver fixtures
from the Rust bench server) is still NOT run; it stays open
as §6 item 5.

### Code reads (confirmed)

- `NavigationTimings`: 10 `Duration` fields at
  `crates/veyra-engine-api/src/lib.rs:664` (struct read
  directly at lib.rs:660–700). Note `images_total` CONTAINS
  batch-2 — the double-count warning is documented in the
  struct comments; the bench's phase-sum check above is
  consistent with it.
- `run_goto_bench` at `crates/veyra-cli/src/bench.rs:1440`
  (read): `wiki_markup(1150)`, heavy-sub with 20 imgs,
  heavy-js 500k loop, local server with TCP_NODELAY,
  documents `no-store`, sheets/scripts/images `max-age=60`
  so warm runs hit cache.
- Timer call sites grepped in lib.rs: `nav_timing_begin` at
  3204, records at 3405 (DocumentFetch), 4206 (Parse), 4212
  (SetupJs), 4228 (Js), 4442 (SubresourceBatch1), 4489
  (Style), 4502 (PreloadJoin), 4506 (ImagesTotal), 4582
  (SubresourceBatch2), `nav_timing_finish` at 3825. Timers
  wrap real phases, accumulate only on the success return,
  no-op when unarmed (Instant reads only) — zero behavior
  change to the navigation path.
- Only 3 `.rs` files newer than the M71 battery driver
  (mtime check): engine-api lib.rs, bench.rs,
  goto_timings.rs. Matches the builder's claim.

### Battery (parent, 437 s, `~/workspace/m72-logs-v/`)

Default **1209/0**, real-text **1229/0**, no-default **1209
effective** (1208/1 — the 1 failure is
`probe_stats::tests::m18_microbenchmark_split_sane`, isolated
re-run PASSED in 2.71 s, log `rerun-m18-split.log`; NEW known
flake, timing-sensitive M18-era microbenchmark split test in
`crates/veyra-layout/src/probe_stats.rs:1102`), stub **45/0**,
true-no-default **70/47, failure set IDENTICAL to M71
(diffed)**, M11 style + geometry ok, fuzz **2000/2000**
(slowest 13,045 µs).

Cross-check: sum over all battery logs = 3763 passed / 48
failed = 3761 phases + 2 M11 tests; 48 = 1 nodefault flake +
47 TND. Consistent. The builder's `measurer_counters_add_up`
flake did NOT fire in the parent real-text run (1229/0) —
further evidence it is a flake, not a regression.

### Regressions / raw / Gate 3 (parent)

First parent run was killed by a runtime restart at 60/73
(during the BiDi phase; 13 bidi scripts unrun, per-script
logs intact). Recovery: full re-run from scratch, same as the
M71 restart recovery — the runner is idempotent. Re-run took
1,118 s, session `proc_ce55787dd79a`.

- Regressions: **72/73** — only `playwright-wikipedia.mjs`
  (`page.goto: Timeout 10000ms exceeded`, DEBUG binary, live
  Wikipedia). Proven environmental with the release 30 s
  copy (diff-verified: only `10_000`→`30_000` ×4 + comment
  and `target/debug`→`target/release`; copy deleted after):
  `{"ok":true,"ms":4903}` — the same page resolves in
  4,903 ms on RELEASE. Log `rerun-wikipedia.log`. Effective
  **73/73**.
- Raw: **9/9**.
- Gate 3: **23/23**.

### Status of the §6 gaps

- Gap 1 (heavy-sub transport, ~30–38 ms): NARROWED — gap
  reproduced across sessions (+39.5 ms parent vs +37.74
  builder). Discriminator experiment still open.
- Gap 2 (decoded-image cache apparently not per-context):
  as builder recorded; no new evidence either way.
- Gap 3 (heavy-js debug driver −4.6%): as builder recorded;
  no mechanism, no action.
- Everything else in §6 stands as written. No fix was
  executed in M72; the fix order is El's decision.
