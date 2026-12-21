# M94 — Small-fixes bundle evaluation (builder, §§1–6; §7 parent)

Scope (plan `docs/M94_PLAN.md` §0): four carried open items.
Items 1–2 touch engine code; items 3–4 are a fixture and a
harness line. No behaviour change is smuggled under any of
them, except item 2, which IS a behaviour fix (tab A keeps its
external sheets after tab B navigates — the observable
behaviour the bug broke).

## §0 — Deferred decisions, resolved by measurement

- Item 1 (retention): MEASURED NO-WIN. The composition table
  (§1.2) shows every measured component flat across load 2
  except history HTML (+1,144,090 B, capped at 20 entries by
  design); the trim test (§1.3b) cuts retention 16.6–17.6 MiB
  → 5,444 KiB; the 25-nav plateau (§1.3a) is flat from nav 21
  (122,416 → 122,440 KiB over the last five navigations). No
  holder, no duplicate — the retention is bounded cache fill
  (history HTML, by design) plus allocator-held freed pages.
  The +18 MiB bar stands, restated as a cache-fill bar, not a
  leak bar. No cache flushing was done (that would trade the
  retention for re-fetch latency on every navigation).
- Item 2 (tab A): fix (b) selective retain shipped, as the plan
  recommended. Fallback (a) per-tab memo was NOT needed — the
  reference scan is 25 lines in `load_subresources` and reuses
  `collect_resources`. (c) no-wipe was NOT used (unauthorized).

## §1 — Item 1: second-load retention (measure first)

### §1.1 — Baseline reproduced

`audit-rss-server.mjs` copied verbatim from `m92-logs-v/`
(md5 `5ce241de…`, same as the M74 script) into
`m94-logs-v/`, run against the release server
(`m94-logs-v/baseline-retention.log`):

| point | M94 baseline | M92 parent anchor |
|---|---|---|
| blank | 18,328 KiB | 18,452 KiB |
| wiki-1 after-load | 75,832 KiB | — |
| wiki-1 after-5s-idle | 76,504 KiB | 76,740 KiB |
| wiki-2 after-load | 93,072 KiB | 93,376 KiB |
| wiki-2 after-5s-idle | 93,072 KiB (flat) | 93,376 KiB (flat) |
| example after-load | 93,460 KiB | 93,764 KiB |
| **retention (wiki-1-idle → wiki-2)** | **+16,568 KiB** | **+16,636 KiB** |

Reproduced within session noise. Proceeded to step 2.

### §1.2 — Composition table

Temporary `[m94-audit]` instrumentation (a print at the end
of `load_subresources`, one line per navigation; temporary
accessors `NetworkLog::stored_bytes` and
`StyleEngine::sharing_cache_len`; all removed before the
gates — grep-verified zero markers, see §6). Run via the
variant script `m94-logs-v/audit-rss-m94.mjs` (the verbatim
script plus the `[m94-audit]` filter),
`m94-logs-v/composition-1.log`. All bytes unless noted:

| component | wiki-1 | wiki-2 | delta |
|---|---|---|---|
| sheets (memo) | 220,130 B / 2 | 220,130 B / 2 | 0 |
| scripts (memo) | 71,107 B / 1 | 71,107 B / 1 | 0 |
| HTTP cache | 2,650,589 B / 53 | 2,650,589 B / 53 | 0 |
| image cache | 11,836,764 B / 42 | 11,836,764 B / 42 | 0 |
| history HTML | 1,144,090 B / 2 entries | 2,288,180 B / 3 entries | **+1,144,090 B** |
| NetworkLog stored | 1,506,499 B | 1,506,499 B | 0 |
| sharing cache | 32 entries | 32 entries | 0 |
| style stored | 7,967 B (total 4,762,207 B) | 7,967 B (total 4,762,207 B) | 0 |
| styled elements | 9,177 | 9,177 | 0 |
| VmRSS (this run) | 76,572 KiB | 94,204 KiB | +17,632 KiB |

(The blank-tab sample: all zeros, history 0 B / 1 entry,
sharing 3, styled 3. The example.com sample: sheets 0 B,
scripts 1,963 B, HTTP cache 2,653,129 B / 55 (+2,540 B, +2
entries), image cache unchanged, history 2,288,757 B,
NetworkLog 1,963 B, sharing 10, styled 10 — the small page
replaces the big page's live state while the caches hold.)

Reading: the ONLY measured component that grows on load 2 is
history HTML, +1,144,090 B — exactly one Wikipedia HTML
entry (the plan's §1 estimate, confirmed to the byte).
Everything else is identical to the byte: the HTTP cache
serves 304s without growing (same 53 entries), the image
cache replaces in place, the memos are wiped per navigation
(as designed), NetworkLog holds the current navigation's
bodies (same page, same 1.5 MB), sharing cache is at its
32-entry cap, style stored is byte-identical. The ~16.5 MB
of RSS retention is NOT in any measured component: it is
allocator-held freed pages (proven by §1.3b) plus the
1.1 MB history entry. HTTP cache caps (recorded per the
plan): `cache_max_entries` 100, `cache_max_bytes` 20 MiB
(`client.rs:40-41`); the cache holds 2.5 MB / 53 entries,
far under both caps — the caps do not bind here.

### §1.3 — Discriminators

**(a) 25-nav plateau** (`m94-logs-v/audit-plateau-m94.mjs`,
`m94-logs-v/plateau-1.log`, 25 consecutive Wikipedia
navigations, 3.4 min, exit 0). VmRSS after-load (KiB):
w1 77,384 → w2 95,364 (+17,980) → w3 103,052 (+7,688) →
w4 108,876 (+5,824) → w5 106,340 → w6 112,112 → w7 116,564
→ w8 111,580 → w9 102,580 → w10 108,212 → w11 111,532 →
w12 111,444 → w13 111,456 → w14 112,272 → w15 116,728 →
w16 116,728 → w17 116,732 → w18 117,228 → w19 121,668 →
w20 121,668 → w21 122,416 → w22 122,416 → w23 122,416 →
w24 122,440 → w25 122,440.

NOT a leak: a +16.6 MiB/nav leak would reach ~460 MB by
w25; the run ends at 122 MB and is flat over the last five
navigations (122,416 → 122,440 KiB, +24 KiB total). The
growth decelerates (the +18.0/+7.7/+5.8 MiB steps shrink)
and stops when the history cap binds: history HTML grows
+1.1 MB/nav until 20 entries (~w20, 22.9 MB), then flat —
the w1→w20 climb (+44.3 MB) is ~half history (+21.8 MB)
and ~half one-time heap extension to the steady-state
working set. The noisy middle (w5–w18, 102–117 MB) is the
heap hovering around its working set with occasional
extension steps (w19 +4.4 MB). M47's plateau conclusion
holds on the current tree.

**(b) Allocator trim test** (`m94-logs-v/trim-test.log`):
the verbatim audit script re-run with
`MALLOC_TRIM_THRESHOLD_=1024` on the server process
(aggressive glibc trimming, no code change):

| point | untrimmed | trimmed |
|---|---|---|
| wiki-1 after-5s-idle | 76,504–76,572 KiB | 73,164 KiB |
| wiki-2 after-5s-idle | 93,072–94,204 KiB | 78,608 KiB |
| **retention** | **16,568–17,632 KiB** | **5,444 KiB** |
| example after-load | 93,460–94,468 KiB | 75,888 KiB |

Trimming cuts retention by ~11–12 MiB (two thirds) and the
example.com step drops RSS by 2.7 MB under trimming
(75,888 vs 78,608) — freed pages ARE returned when the
allocator is asked. The wiki-2 VmHWM stays high (89,500
KiB): the transient load peak still happens, but the
settled RSS drops back. The residual 5,444 KiB under
trimming is history HTML (1,144 KiB, by design) plus
incomplete trimming — `malloc_trim` only returns the heap
top; freed pages interleaved with live data (fragmentation,
thread arenas) stay. No explicit `malloc_trim` hook was
added: the env-var variant the plan allows already
discriminates, and the verdict does not hinge on the exact
split of the residual.

**(c) Cache-content test**: answered by §1.2 — HTTP cache
bytes + entries are IDENTICAL at wiki-1 and wiki-2
(2,650,589 B / 53); image cache identical (11,836,764 B /
42). The delta is not cache growth. The HTTP caps
(100 entries / 20 MiB) do not bind (2.5 MB / 53 entries).

### §1.4 — Verdict: MEASURED NO-WIN

No holder, no duplicate. The retention is (i) history HTML
+1.1 MB per Wikipedia navigation, capped at 20 entries
(~22 MB worst case, by M47 Phase 3 design — back/forward
restore needs it), and (ii) allocator-held freed pages from
load 2's transient peak (proven by the trim test: 16.6 →
5.4 MiB under aggressive trimming; proven bounded by the
plateau: flat from nav 21). No fix ships for item 1. The
+18 MiB bar stands, restated as a cache-fill bar.

## §2 — Item 2: tab-A external-sheet loss — fix (b) shipped

### §2.1 — Mechanism (confirmed by the failing test)

`load_subresources` removed the whole per-context memo on
every navigation (`fetched_sheets.remove(&active_ctx)`,
`script_sources.remove(&active_ctx)`). The memos are keyed
by context with no tab dimension, so tab B's navigation in
the SAME context wiped tab A's sheets; switching back to A
recomputed styles with the sheet missing (`computed_styles`
silently skips an absent sheet — no re-fetch on a tab
switch). The new test fails before the fix exactly there:
`#box` width `"auto"` instead of `"20px"`
(`m94-logs/test-item2-before.log`).

### §2.2 — The fix

`crates/veyra-engine-api/src/lib.rs`, `load_subresources`:
the whole-map remove is replaced by a selective retain
(`CappedMap::retain`, new, `capped.rs` + unit test
`capped_map_retain_drops_rejected_and_recounts_bytes`).
Before the wipe point, the keep set is computed as the
stylesheet/script URLs referenced by (a) the OTHER live
tabs' documents in the same context (same `collect_resources`
walk as the navigating tab's own collection, restricted to
`Stylesheet`/`Script` kinds; tabs without a document and
tabs in other contexts are skipped) and (b) the navigating
tab's new document (its `requests`, collected right before
the retain). Entries whose URL is in neither set are
dropped. The wipe moved to after the requests computation
(nothing between the old and new positions consults the
memos — the style phase runs later — so the move is
behaviour-neutral).

Why the new-document URLs are in the keep set: batch 1
re-fetches the new document's sheets/scripts right below
and OVERWRITES their memo entries on success
(`CappedMap::insert` replaces), so keeping them cannot
serve a stale sheet — and the navigating tab's OLD sheets
(not in the new document, not referenced elsewhere) are
dropped exactly as the old whole-map remove did.
`script_sources` gets the identical treatment (same two
lines, same change); scripts are consumed at load time, so
the script loss was likely harmless, but the wipe shape
was the same and the fix is free. `dispose_browser_context`
still removes the whole context map (`lib.rs:926`,
untouched).

### §2.2b — Amendment: failed re-fetch evicts the stale entry

Caught by the builder battery (not by the item-2 test):
`hook_continue_response_turns_stylesheet_404`
(`intercept.rs:114`, M61) FAILED in the first battery run
(`m94-logs/battery-default.log` — also in realtext): the
hook turns `/style.css` into a 404 on the second
navigation, and the sheet must un-apply, but the old entry
survived — it is in the new document's keep set, and
batch 1's `Err(_)` arm inserted nothing and removed
nothing. Pre-M94 the whole-map remove had wiped it, so the
404 un-applied the sheet. The "keeping them cannot serve
a stale sheet" reasoning above holds only for a
SUCCESSFUL re-fetch; a failed one leaves the previous
bytes in place.

Fix (`lib.rs`, batch-1 result loop): on `Err`, evict the
URL from the memo (`CappedMap::remove`, new in `capped.rs`
+ unit test
`capped_map_remove_drops_entry_and_recounts_bytes`;
the pre-existing `retain` unit test was restored — an
edit slip had replaced it, caught by the `--list` check:
capped suite is 6/6 again) — UNLESS another live tab in
this context still references the URL (`other_keep`, the
other-tabs half of the keep set, split out for exactly
this check): that tab's sheet/script must survive this
tab's failed fetch. Same eviction for scripts (a failed
script re-fetch must not run stale). After the amendment:
intercept suite 18/18 (`m94-logs/test-intercept-full.log`),
multitab still 13/13
(`m94-logs/test-multitab-fix.log`), capped 6/6
(`m94-logs/test-capped-fix2.log`). The item-2 test is
unaffected (all its fetches succeed, so the `Err` arm
never fires). No other battery failure was a regression:
`measurer_counters_add_up` (realtext) is a known flake
(see §5).

Edge cases (plan §3, recorded): two tabs showing the same
sheet URL share one entry (retained for the other tab —
correct); a closed tab's sheets can linger until the next
navigation in that context or cap eviction (bounded by the
64-entry / 32 MiB caps — acceptable, noted).

### §2.3 — Gate: test FAILS before, PASSES after

New test
`external_sheet_survives_other_tab_navigation_same_context`
in `crates/veyra-engine-api/tests/multitab.rs` (gated
`#[cfg(all(feature = "network", feature = "resources"))]`,
same gate as `resources.rs`; the `server` module is
declared the same way as the other test files). New route
`/style-b.css` in `tests/server.rs` (`#box{width:40px;
height:40px}`) so tab B's sheet is distinguishable from
tab A's `/style.css` (`#box{width:20px;height:20px}`) in
the memo. (The existing `two_tabs()` helper loads inline
fixtures, so the test builds its own two-tab setup on the
same shape — `new_tab()` + `load_html` with the server URL
as base, as `resources.rs` does.)

- Before the fix (`m94-logs/test-item2-before.log`): FAILED
  — after B navigates, switching back to A gives `#box`
  width `"auto"` (expected `"20px"`).
- After the fix (`m94-logs/test-item2-after.log`): PASSED —
  A `#box` is `"20px"` after B's navigation; B's own sheet
  applies (`"40px"`); B's navigation to a sheet-less page
  gives `"77px"` (its inline rule — the old external sheet
  is NOT stale-kept); and `cached_sheet_count() == 1`
  (only A's `/style.css` remains — the count also
  discriminates (b) from the unauthorized (c) no-wipe,
  under which it would be 2, and from the bug, 0). The
  `[m94-audit]` lines in the test logs confirm the memo
  contents directly: after B1's load `sheets=105B/2`
  (both sheets retained); after B2's load `sheets=77B/1`
  (only A's `/style.css`).

## §3 — Item 3: corrupt PNG fixture replaced

`crates/veyra-devtools/tests/client/cdp-preload.mjs:57`:
the base64 is replaced with the plan's verified candidate
(70-byte standard 1×1 transparent RGBA PNG — the same
bytes `goto-timing.mjs` already uses, so the two fixtures
are now aligned; colortype 4 → 6, both valid 1×1
transparent PNGs). Re-checked CRC in place on the bytes
in the file (same python check as the groundwork note):
signature OK, IHDR 1×1 8-bit colortype 6 OK, IDAT OK,
IEND OK — ALL OK. Gate: the preload gate
(`cdp-preload.mjs` is in the regression glob) + full
regressions 91/91 (see §6).

## §4 — Item 4: old-formula line deleted

`crates/veyra-cli/src/bench.rs`: the SUPERSEDED
old-overhead print is deleted (the `overhead_old`
computation + its `println!` + the old-formula comment
paragraph). The new-formula comment is kept, reworded to
note the deletion and point at the M93 eval §6 restated
series. `grep SUPERSEDED|overhead_old crates/` → zero
matches.

`verify-formula.py` DID parse the old line, so it is
updated in the same change (plan §4): the M94 copy in
`m94-logs/verify-formula.py` drops the old-formula parse,
recomputation, check, and corrected-wall line; the M93
copy in `m93-logs/` is untouched and still verifies M93-era
logs. The updated script must VERIFY-OK on the new-only
bench output (see §5).

Bench re-run (release, `--features style-profiling`,
median of 7; `m94-logs/bench-profiling.log`) vs the M93
parent clean run:

| quantity | M94 | M93 parent clean |
|---|---|---|
| wall | 21.76 ms | 22.54 ms |
| sum buckets | 20.81 ms (95.6%) | 21.65 ms (96.0%) |
| remainder | 0.95 ms (4.4%) | 0.89 ms (4.0%) |
| calibration | 92 ns/pair | 102 ns/pair |
| new overhead / reads | 3.81 ms / 82,869 | 4.23 ms / 82,869 |
| new corrected wall | 17.95 ms | 18.31 ms |
| B-2017 all_props | 3.58 ms | 3.20 ms (M92 band 2.95–5.63) |

Identical where it must be identical: the read count is
82,869 in both runs (same code, same fixture — the
overhead differs only through the calibration, 92 vs 102
ns/pair, and the corrected wall moves with it, 17.95 vs
18.31 ms — session noise, same as M93 §7.2's ratio-vs-
absolute finding). The updated `verify-formula.py`
(`m94-logs/verify-formula.py`) returns VERIFY-OK on the
new-only output (new overhead recomputed 3.81 ms, printed
3.81 ms; reads recomputed 82,869, printed 82,869), and
exactly ONE `timer overhead` line remains in the log (the
new formula). Zero behaviour change — harness-only.

## §5 — Gate 2 (builder battery)

Run: `run-battery.sh` in `m94-logs/`, 10:12–10:34 UTC
(22.4 min), `BATTERY_EXIT:0`, `battery-run.log`. Log
files `battery-{default,realtext,nodefault,stub,
true-nodefault}.log`, `fuzz.log`,
`battery-m11-{style,geometry}.log`.

| run | M94 | M93 anchor |
|---|---|---|
| default | **1397/0** | 1394/0 |
| real-text | **1417/0** | 1414/0 |
| no-default | **1397/0** | 1394/0 |
| stub (`veyra-js` no-default) | **52/0** | 52/0 |
| true-nodefault (`veyra-engine-api` no-default) | **73/47** | 71/47 |
| fuzz (2000, seed 42) | **2000/2000**, 0 panics, slowest 12,419 µs (#0) | 2000/2000 |
| M11 style | ✓ (1 passed) | ✓ |
| M11 geometry | ✓ (1 passed) | ✓ |
| cross-check (sum of the five runs) | **4336/47** | 4325/47 |

The +3 in default/real-text/no-default is exactly the
three new tests: the item-2 multitab test (+1) and the
two new capped unit tests, retain + remove (+2). The +2
passed in TND is the same two capped lib tests. The TND
failure set is IDENTICAL to M93's: 47 FAILED lines, `diff`
vs `m93-logs-v/battery-true-nodefault.log` EMPTY — all
47 are the known no-default-feature failures (tests
requiring `network`/`resources`/other default features),
no new failure. Zero failures in default/real-text/
no-default/stub.

Note: the FIRST battery attempt was killed by VM restart
#21 (uptime 1 min at 10:08 UTC) mid-no-default; its
default/realtext logs showed the intercept 404 failure
(`hook_continue_response_turns_stylesheet_404`) that drove
the §2.2b amendment plus the known flake
`measurer_counters_add_up` (realtext). Per the standing
rule a partial run is never tallied — the run above is a
full from-scratch re-run on the amended code, and both
flakes are gone from it (intercept 18/18 standalone,
`measurer_counters_add_up` passes in the full run).

## §6 — Gate 3 (builder)

Runs in `m94-logs/`, sequential, on the feature-off
release binary rebuilt after the §2.2b amendment
(`build-release-fix.log`, 10:12 UTC):

| suite | M94 | anchor |
|---|---|---|
| regressions (`run-regressions.sh`) | **91/91**, 0 failed (`regressions-run.log`, 9.2 min) | 91/91 |
| raw (`run-raw.sh`) | **9/9** (`raw-run.log`) | 9/9 |
| Gate 3 (`run-gate3.sh`) | **23/23** (`gate3-run.log`) | 23/23 |
| modern probe, CDP (`playwright-modern-probe`) | **11/11**, firstFailure null all sites | 11/11 |
| modern probe, BiDi (`puppeteer-modern-probe-bidi`) | **11/11**, firstFailure null all sites | 11/11 |

Wikipedia goto (modern probes): CDP 9,293 ms, BiDi
9,243 ms — both `load` + title + screenshot green.

Old probe (`playwright-probe.mjs`, 3 sites only —
example/hackernews/wikipedia): example + hackernews
firstFailure null, but **wikipedia firstFailure =
screenshot timeout 10,000 ms** (goto itself passed,
8,880 ms; title step 6,247 ms, title empty — the debug
binary is slow on the live page). The script still exits
0, so regressions stay 91/91, but the site failure is
recorded, not hidden. Proven environmental by the
standing procedure (`m94-logs/probe-old-wikipedia-proof.log`):
copy in the client dir with the four `10_000`→`30_000`
and `target/debug`→`target/release` (diff-verified: only
those lines), run, delete the copy — **all 3 sites
firstFailure null**, wikipedia screenshot 602 ms on the
release binary. Same flake shape as M92 (proven 9,534 ms
there); not an engine regression, no code change.

Temporary-instrumentation removal (pre-gate): the three
`[m94-audit]` items (`NetworkLog::stored_bytes`,
`StyleEngine::sharing_cache_len`,
`Engine::m94_audit_composition` + its call site) were
removed and grep-verified zero `[m94-audit]` /
`m94_audit` markers in `crates/` before the gates. No
temporary trim hook was added (the env-var variant of
discriminator (b) sufficed).

## §7 — Parent verification (independent adjudication)

### §7.1 Gates: the parent's runs match the builder exactly

Builds: debug + release `cargo build --offline`, exit 0, 0
warnings, feature-off.

Gate 2 (parent battery, 17:50:34–18:01:18 WIB, 10.7 min):
default **1397/0**, real-text **1417/0**, no-default
**1397/0**, stub **52/0**, TND **73/47**, fuzz **2000/2000**
slowest 11,346 µs (#0), M11 ✓✓, cross-check **4336/47**.
Every tally matches the builder's §5 exactly; the only
difference is the fuzz slowest (builder 12,419 µs, parent
11,346 µs — same warmup iteration #0, same count). The TND
failure set was parent-extracted with `^test.* \.\.\. FAILED`
only: 47 lines, diff vs M93 EMPTY.

Gate 3 (parent, 18:02–18:14 WIB, 12.8 min, all drivers exit
0): regressions **91/91**, raw **9/9**, Gate 3 **23/23**.
Modern probes **11/11 firstFailure null on both drivers**.
The old probe is **3/3 null** this time — example goto 799 ms,
hackernews 1,121 ms, wikipedia goto 9,275 ms, body 6,319 ms,
screenshot **9,668 ms (passed)**, textContentLength 146,726
(page drift vs the 146,742 anchor). The builder's old-probe
wikipedia screenshot timed out on the debug binary (§6); the
parent's passed under the same 10 s font-wait timeout. Same
flake shape, live-site environmental, not a regression — and
this run it did not even reproduce.

Zero `[m94-audit]` / `m94_audit` markers in `crates/`
(parent grep-verified after the gates).

### §7.2 Item 1 — retention: MEASURED NO-WIN, closed

The parent spot-checked all three discriminators against the
logs, not the prose: the plateau tail is flat w21–w25
(122,416 → 122,440 KiB, +24 KiB over 5 navs); the
composition log's `[m94-audit]` lines are byte-exact vs the
§1 table; `trim-test.log`'s numbers are exact (retention
5,444 KiB vs 16,568 untrimmed; wiki-1 idle 73,164; wiki-2
78,608; VmHWM 89,500).

The verdict stands as written: retention = history HTML
(+1,144,090 B/nav, capped at 20 entries by the M47 Phase 3
design) + allocator-held freed pages. It is NOT a leak — a
leak would reach ~460 MB by w25; the plateau stops at ~122 MB
when the cap binds around w20. The +18 MiB bar stands,
restated as a cache-fill bar, not a leak bar. No cache
flushing (it would trade retention for re-fetch latency).
No code shipped for item 1.

Record correction: the M70/M74 "+17 MiB second-load
retention" is now *understood*, not just measured — both
components are named and each has a discriminator. The M92
§6 open item (insert bucket ~2.4 ms) is unaffected.

### §7.3 Item 2 — selective retain (b): SHIPPED, parent-verified

The parent read the retain + Err-eviction code in full
(`lib.rs` ~:4636–4680, `capped.rs:99`/`109`): the logic is
correct. keep-set = `other_keep` ∪ new document's requests;
`CappedMap::retain` on both memos; batch-1 `Err` evicts the
URL unless `other_keep` contains it. `dispose_browser_context`
still removes the whole context map (:926, untouched).

The gate test is genuine: FAILED before (`"auto"` vs
`"20px"`, parent-read `test-item2-before.log`) and PASSES
after. The B-to-sheet-less-page step (77px inline, NOT
stale-kept) plus `cached_sheet_count() == 1` discriminate (b)
from the bug (0) and from the unauthorized (c) no-wipe (2).

The 404 amendment (§2.2b) was caught by the builder's first
battery, not by the item-2 test — the intercept suite is the
real regression net for the memo code. After the amendment:
intercept 18/18, multitab 13/13, capped 6/6.

Parent note (pre-existing limitation, NOT a regression):
keep-set URLs are REQUEST urls, consistent with the
`computed_styles` lookup (:2828), which resolves hrefs the
same way. A stylesheet that arrives via a redirect already
had its final URL unreachable by the lookup pre-M94; the
retain keeps the request URL and the lookup resolves the same
way, so behaviour for redirected sheets is unchanged. No
action.

### §7.4 Items 3 + 4 — VERIFY-OK

Item 3: the parent CRC-checked the bytes IN `cdp-preload.mjs`
— 70 bytes, signature OK, IHDR/IDAT/IEND CRC all OK.
Colortype 4 → 6. The fixtures are now aligned with
`goto-timing.mjs`.

Item 4: grep `SUPERSEDED|overhead_old` in `crates/` = 0
(parent-verified). The bench prints exactly ONE `timer
overhead` line. Release bench (style-profiling, median of 7):
wall 21.76, sum 20.81 (95.6%), overhead 3.81 ms / **82,869
reads (identical to M93)**, corrected 17.95, B-2017 all_props
3.58. `verify-formula.py` VERIFY-OK on the parent's log (the
builder's copy was updated in the same change; the parent
copied it to `m94-logs-v/`).

### §7.5 Record corrections (this milestone's wrap-up)

GOAL.md file: still the 2026-11-09 M46 snapshot on disk; the
M47–M93 wrap-up file edits never stuck, and the M93 goal
entry is missing from the goal timeline entirely (verified
via `user_goal.get`, 2026-11-19 ~18:05 WIB: the latest
milestone entry is M92). The durable record is the goal
ENTRY timeline, not the file. This wrap-up does NOT edit
GOAL.md; it records M94 via `create_entry` and repairs the
missing M93 entry backdated to its real completion
(`effective_at` 2026-11-18T23:48:00Z, the M93 report time).
Lesson recorded in `~/AGENTS.md`.

Builder-log placement: the builder put the
retention-measurement scripts/logs in `m94-logs-v/` (the
parent's dir) instead of `m94-logs/` — untidy but harmless;
the parent's own battery/Gate 3 logs live there under
different names. No action.

### §7.6 Verdict: M94 DONE

All four items are closed: (1) measured no-win, (2) fix (b)
shipped, (3) fixture replaced, (4) line deleted. Gates are
green on both the builder's and the parent's independent
runs. Zero temporary markers in `crates/`. Zero engine
changes for items 1/3/4; item 2's change is confined to the
sheet/script memo retain path + two `CappedMap` methods +
tests.

The M80–M94 chain El ordered ("selesaikan dulu semuanya",
2026-11-13) is now COMPLETE: M80–M94 all DONE and
parent-verified; M79 stays parked; Bab IV stays excluded.
What comes next is El's pick — the named follow-ups are
`Element.style` (the TodoMVC mount blocker), exception
surfacing (`script_errors()` → drivers), and the
Puppeteer-core pin upgrade (25.16.0 → 25.18.x) + gate
re-runs. Nothing starts without his word.
