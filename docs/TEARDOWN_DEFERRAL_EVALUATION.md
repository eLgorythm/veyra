# Teardown Deferral Evaluation — M90

Measurement only. Scope: M72 §6 recommendation 2 — defer or soften
the per-navigation JS-runtime teardown (`setup_js_for` Phase 2:
`release_document` + drop + `force_collect`, M47). Question: does
deferring the Boa heap collection out of the navigation path make warm
gotos faster in the real server, and at what memory cost?

**Verdict: MEASURED NO-WIN (teardown).** The deferral wins big in
the bench and nothing measurable in the real server, because the
bench's ~49 ms collect is a bench-process artifact: in the server the
collect is ~1–2 ms. The tree was reverted to the §2.1 baseline in
full. The investigation also found the real cause of the ~40 ms
tight-loop goto: the Nagle/delayed-ACK interaction on the CDP
WebSocket (§5) — a one-line fix, verified, NOT shipped (out of
M90's scope; parent's call).

## §1 — Method

Re-baseline first (§2.1 of the plan), then measure variants in order:
(a) defer `force_collect()` to the actor idle loop (actor.rs:2410,
M32), (b) collect on memory pressure/count, (c) a cheaper release if
`boa_gc` exposes one. Safety invariants (§1.2): the dead realm's
document wrapper must still be freed; live-Wikipedia RSS anchors
must not regress (~75.6–76.0 MiB steady state, second-load retention
not worse than +17 MiB); no JS-visible behaviour change; no new
crates; no Boa change. `drop_tab_js` (lib.rs:835) out of scope.

Every number is a median of 7 unless stated otherwise, same session
only (M47 warning: medians do not transfer across sessions). Bench
numbers come from `veyra bench` (release); driver numbers from
`crates/veyra-devtools/tests/client/goto-timing.mjs` (release, cold)
and the diagnostic `diag-warm-goto.mjs` (same page/tab re-gotos,
tight vs 50 ms-idle). Temporary env-gated instrumentation
(`VEYRA_PROFILE_SETUP_JS=1`, `VEYRA_COLLECT_EVERY=N`) was used for
the splits and reverted before the milestone closed; the bench's
`setup_js` phase is `BoaRuntime::new` + old-runtime release + drop +
`force_collect`.

## §2 — Re-baseline (§2.1) and the 3-way split

### §2.1 — bench baseline (release, median of 7)

| fixture | cold total | cold setup | warm total | warm setup |
|---|---|---|---|---|
| wiki-scale | 36.77 ms | 1.68 ms | — | — |
| heavy-sub | 7.17 ms | 1.36 ms | **56.02 ms** | **51.82 ms** |

Warm−cold teardown = **50.46 ms**; warm setup = **92.5%** of warm
total. (M72 eval: 52.55 / 47.50; the plan's §0.1 discrepancy stands —
M72 eval says 46.30 ms / 90.4%, the project summary says 43.28 ms /
90.8% — neither trusted; the gate is relative to this re-measured
baseline.)

Driver baseline (`goto-timing.mjs`, release, cold, median of 7):
wiki goto→DCL 44.00 ms, heavy-sub 46.81, heavy-js 89.05, startup
19.7, evaluate 1.67. Cold numbers are the no-regression control
(fresh context per sample = no teardown at all).

### §2.2 — 3-way split of warm `setup_js` (temporary instrumentation)

Warm setup = **new runtime ~1.6 ms / release+drop ~0.02 ms /
`force_collect` ~48.7 ms** (median; range 47.71–50.14). Sum ≈ setup
median 50.73 ms — closes. **Collect is ~96% of warm setup IN THE
BENCH.** A second cluster in the same run (~26 ms collects) came from
another bench section reusing an engine — collect cost varies with
heap content. That variation is the first hint the number is not a
property of one navigation.

## §3 — Variants

### §3.1 — Variant (c): cheaper release — DEAD

`boa_gc` 0.22.0 (registry source read): `force_collect()` is the
ONLY public collection entry point (`Collector::collect` is
private). No incremental / minor / major / generational API, no
realm-scoped teardown, no public config (the `GcConfig` threshold
1 MB / 70% carries a "TODO: Add a configure later").
`Collector::collect` = `trace_non_roots` (walks all strongs) +
`mark_heap` + finalize unreachables + sweep. **No cheaper release
exists; per plan, recorded and stopped.**

### §3.2 — Variant (a): defer to the actor idle loop — MEASURED

Mechanism (measurement build, since reverted): engine field
`pending_js_collects: u32`; `setup_js_for` Phase 2 increments it on
old-runtime release and collects only when it reaches
`COLLECT_EVERY_NAVIGATIONS = 2` (shipped default; 1 = pre-M90
behaviour); `Engine::flush_pending_collect()` runs `force_collect()`
when pending > 0 and is called from the actor idle branch
(`actor.rs` Timeout arm, `TICK_INTERVAL` = 10 ms, the same branch
that pumps timers per M32). BiDi shares the same
`EngineActor::start`, so one idle flush covers both drivers.
`drop_tab_js` unchanged.

Bench (release):

| threshold | warm total median | warm setup median | collect (N realms pending) | mean collect/nav |
|---|---|---|---|---|
| N=1 (baseline) | 56.02 ms | 51.82 ms | ~49 ms | ~49 ms |
| N=2 | **18.55 ms** | **3.56 ms** (min 1.86, max 55.47) | ~49–65 ms (median ~53) | ~26.5 ms |
| N=4 | **5.94 ms** | — | 53.11, 53.13 ms | ~13.3 ms |

Scaling law: **collect cost is ~flat (~49–53 ms) regardless of 1,
2, or 4 dead realms** — dominated by tracing the live heap, not
finalizing dead realms. Amortization is nearly ideal in the bench.
BUT the bench median is phase-fragile (alternating defer/collect);
the MEAN is the honest number for repeated gotos.

Driver (real server, `diag-warm-goto.mjs`, same page/tab re-gotos):

| build | tight heavy-sub mean / median | idle heavy-sub mean | wiki tight dclMean | wiki RSS before → peak → after settle |
|---|---|---|---|---|
| N=1 | 45.99 / 46.11 ms | 6.38 ms | 44.68 ms | 30,568 → 39,264 → 39,264 KiB |
| N=2 | 46.42 / 46.83 ms | 5.50 ms | 44.56 ms | 31,376 → 42,364 → 42,364 KiB |

**No meaningful change vs N=1.** `tightBare` (bare page, no
subresources) is 43.42 / 43.16 ms — also slow in a tight loop,
ruling out subresource network events as the cause. In the driver
process the split log shows collect ≈ 1.0–1.9 ms and setup_js ≈
2.7–3.3 ms; engine NavigationTimings total ≈ 4.5–5.5 ms per
heavy-sub navigation. Playwright event marks: tight
`framenavigated` ≈ 46–48 ms, `dcl-event` ≈ 46–48 ms, goto resolves
≈ 46–48 ms; but `load-event` at **0.4 ms** (stale — the previous
navigation's load). Idle: framenavigated ≈ 4 ms, dcl ≈ 4 ms, goto
≈ 5–6 ms. **The delay is in event delivery server-side, not in
Playwright's goto bookkeeping and not in the engine.**

### §3.3 — Fresh-process probe: the bench number is an artifact

Temporary test `m90_warm_probe.rs` (deleted after the run): two
tests, each on its own thread (own thread-local Boa heap),
navigating `/page-defer.html` via TestServer.

- **Test A (warm only, fresh process): collects 1.35–1.62 ms**,
  setup_js 1.4–4.6 ms, total 2.5–6.8 ms.
- **Test B (create+drop 10 engines first, then warm loop):
  collects 4.3–6.8 ms**, stable across 5 collects — does NOT drop
  to ~1.4 ms after the first collect, i.e. the dropped realms'
  nodes keep being traced (exact rooting mechanism not chased; only
  affects processes that create/drop many engines on one thread,
  i.e. the bench — the server creates one engine).

**Conclusion: the bench's ~49 ms collect is a bench-process
artifact** (accumulated dead heap from ~21+ dropped engines in cold
sections + other bench sections on the same thread). M72's headline
"teardown 46.30 ms, 90.4% of warm goto" was measured with the same
bench and does not reproduce in a fresh process or in the server. In
the real server, warm-goto teardown (collect) is ~1–2 ms.

### §3.4 — Variant (b): collect on memory pressure/count — NOT BUILT

Variant (a) already measures the count-based deferral (threshold N)
and shows no win in the server; a pressure-based trigger would
collect even less often and cannot beat (a)'s zero server-side win.
Not built, per the plan's ordering (only move on if (a) shows a win
or is unsafe — it showed neither a win nor unsafety, just no effect).

## §4 — Gate 2: memory (N=2 build, live Wikipedia audit)

`audit-rss-server.mjs` (copied from M74, unmodified) loads live
Wikipedia twice with 5 s idle sleeps, logs VmRSS/VmHWM; script
verdict AUDIT-OK.

- server-start (blank tab): VmRSS 18,836 KiB.
- wikipedia-1 after-load: 80,868 KiB; after 5 s idle: 81,468 KiB.
- wikipedia-2 after-load: 106,644 KiB; after 5 s idle: 106,644 KiB.
- example after-load: 106,904 KiB; after 3 s idle: 106,928 KiB.

Second-load retention **+25,176 KiB (~24.6 MiB)** vs the +17 MiB
M74 anchor — ~8 MiB worse, consistent with holding one extra dead
wiki tree during the second load. The idle flush did run (the
mechanism works); VmRSS never decreases within a process (allocator
arenas retain freed pages, M70 note), so the peak is what the user
pays. The mechanism costs peak memory AND wins nothing on timing in
the server: even the trade-off form of the branch rule ("wins on
timing but fails memory → do not ship") does not arise, because it
does not win on timing either.

## §5 — The real ~40 ms: Nagle / delayed-ACK on the CDP WebSocket

The driver evidence pointed server-side, not engine-side, so the
server path was timed with temporary instrumentation (since
reverted):

- Raw CDP (`raw-cdp-timing.mjs`, temporary, raw WebSocket,
  timestamps response / `Page.domContentEventFired` /
  `Page.loadEventFired`): with 50 ms sleeps after each goto →
  response ≈ 5 ms, DCL ≈ 4 ms, load ≈ 5.5 ms. In a TRUE tight loop
  (1 ms gaps) → response ≈ **45 ms**, DCL ≈ 45 ms, load ≈ 45 ms.
  Idle gotos right after a tight burst: 11–33 ms (backlog draining).
  One goto showed load = 0.36 ms — the PREVIOUS goto's load event
  arriving into the next goto.
- `[m90-actor] navigate tab=1 took 4.7–7.0 ms` (first/cold: 33.6 ms).
- `[m90-live] reply after ~5 ms, live_forwarded=2, deferred=0` per
  navigate — `await_with_live_events` returns at ~5 ms.

**The server produces the response at ~5 ms; the client receives it
at ~45 ms.** The ~40 ms is in the WS/TCP path. This is the M72 §6.5
open experiment ("discriminate the ~38–40 ms heavy-sub transport
gap: Nagle/delayed-ACK vs CDP event fan-out"), now discriminated:
the devtools server never sets `TCP_NODELAY` on accepted sockets,
while the bench servers and the HyperClient
(`veyra-net/src/client.rs:1393, 1503`) do.

Verification experiment (temporary one-line change, since reverted):
`let _ = stream.set_nodelay(true);` at the top of `handle_stream`
(`crates/veyra-devtools/src/server.rs:340`).

| metric (diag-warm-goto.mjs) | N=2, Nagle on | N=2, TCP_NODELAY | Δ |
|---|---|---|---|
| tight heavy-sub mean / median | 46.42 / 46.83 ms | **9.06 / 9.34 ms** | −80% |
| tight bare mean | 43.42 ms | **4.89 ms** | −89% |
| idle heavy-sub mean | 5.50 ms | 5.83 ms | unchanged (as expected) |
| wiki tight dclMean | 44.56 ms | 37.87 ms | −15% (wiki is parse/style-dominated) |

The mechanism is confirmed: small CDP frames wait for the peer's
delayed ACK (~40 ms on Linux) before the next small frame goes out.
Disabling Nagle removes it. This fix is NOT shipped in M90 — it is
outside the milestone's stated scope (a teardown variant), and the
branch rule (§2.3) says revert when no variant wins. Re-applying it
is one line in `handle_stream`; the parent decides whether it ships
as M90's actual outcome or as a fast follow-up. Note the residual:
tight heavy-sub is 9.06 ms, not ~5 ms — ~4 ms of per-goto
Playwright/driver bookkeeping remains (tight bare is 4.89 ms).

## §6 — Verification on the reverted tree (Gate 3)

The tree was reverted to the §2.1 baseline in full: lib.rs (the
`pending_js_collects` field + init, `COLLECT_EVERY_NAVIGATIONS`,
`flush_pending_collect`, the `[m90-split]` / `[m90-phases]` prints),
actor.rs (idle flush, `[m90-actor]` timing), server.rs (the Nagle
line, `[m90-live]` timing); `m90_warm_probe.rs` deleted.
Grep-verified: zero `m90` / `M90` / `pending_js_collects` /
`COLLECT_EVERY` / `flush_pending_collect` / `VEYRA_COLLECT_EVERY` /
`VEYRA_PROFILE_SETUP_JS` / `set_nodelay` markers remain in the three
files. `force_collect` appears only at the pre-M90 sites
(`drop_tab_js` and the restored unconditional call in `setup_js_for`
Phase 2). Debug + release builds exit 0. The only repo additions
are this eval doc and the diagnostic-only
`crates/veyra-devtools/tests/client/diag-warm-goto.mjs` (`diag-*`
prefix keeps it out of the regression glob).

Battery (reverted tree, `~/workspace/m90-logs/`, `--no-fail-fast`):

| phase | result | M89 baseline |
|---|---|---|
| default | **1394 passed / 0 failed** (exit 0) | 1394 |
| real-text | **1414 / 0** (exit 0) | 1414 (parent run 1413/1 on known flake `microbenchmark_split_sane`; this run has zero failures) |
| no-default | **1394 / 0** (exit 0) | 1394 |
| stub (`veyra-js`) | **52 / 0** (exit 0) | 52 |
| true no-default | **71 / 47** (exit 101, expected); failure set IDENTICAL to M89 | 71/47 |
| fuzz | **2000/2000, 0 panics** (seed 42) | 2000/2000 |
| M11 style / geometry | **✓✓** (`m11_style_hashes_unchanged`, `m11_geometry_hashes_unchanged`) | ✓✓ |
| cross-check sum | 1394+1414+1394+52+71 = **4325/47** | 4325/47 |

Regressions / raw / Gate 3 / probes on the reverted tree (all
`~/workspace/m90-logs/`, release binary, idle VM):

- **Regressions: 91/91** (`REGRESSIONS: pass=91 fail=0`).
- **Raw: 9/9** (`RAW: pass=9 fail=0`).
- **Gate 3: 23/23** (`GATE3: pass=23 fail=0`).
- **Probes: 11/11 CDP + 11/11 BiDi** (modern probe, all
  `firstFailure: null`, zero non-null); classic probe 3/3
  (`example`, `hackernews`, `wikipedia`, all `firstFailure: null`).

Every gate matches the M89 parent baselines exactly. The revert
changed nothing measurable.

## §7 — Parent verification (2026-11-18 ~14:07 WIB)

Parent-verified on the reverted tree, own runs, `~/workspace/m90-logs-v/`
(drivers copied from m89-logs-v, `L=` updated in ALL FOUR, diff = only
the `L=` line). Debug + release builds exit 0 (built ~13:41 WIB, before
the battery).

### §7.1 — Adjudication: the no-win is accepted, and M72's headline is retired

The builder's verdict stands, and the parent's independent numbers
agree with it exactly (§7.2). Three adjudications, in order of
importance:

1. **The deferral is a measured no-win.** It wins big in the bench
   (warm total 56.02 → 18.55 ms at N=2, → 5.94 ms at N=4) and
   nothing in the real server (tight heavy-sub 45.99 → 46.42 ms,
   idle 6.38 → 5.50 ms). The bench win is real inside the bench;
   it is not a win on the shipped path. Revert accepted in full.
2. **M72's headline teardown number does not reproduce, and the
   record is corrected here.** M72's eval table says 46.30 ms /
   90.4%; the project summary says 43.28 ms / 90.8%; the M72 eval
   table ALSO carries 52.55 / 47.50 (warm total / setup). Three
   figures, none of them trusted — and M90's re-baseline (warm
   total 56.02, setup 51.82) matches none of them either. The
   §0.1 discrepancy is resolved the only honest way: the gate was
   relative to the re-measured baseline, and the re-measurement
   shows the ~49 ms collect inside the bench is a bench-process
   artifact (accumulated dead heap from ~21+ dropped engines on
   one thread). The fresh-process probe (collect 1.35–1.62 ms on a
   fresh heap, 4.3–6.8 ms after 10 dropped engines) is the
   decisive evidence. **In the server, per-navigation teardown
   (collect) is ~1–2 ms, not ~46 ms.** Any future citation of
   M72's teardown number must carry this correction.
3. **Variant (b) not being built is correct.** (a) already measures
   the count-based deferral and shows zero server win; a
   pressure-based trigger collects even less often and cannot
   beat zero. (c) being dead is proven from the registry source,
   not assumed: `boa_gc` 0.22.0 exposes only `force_collect()`.

### §7.2 — Parent battery and gates (reverted tree)

| phase | parent | builder (Gate 3) | M89 baseline |
|---|---|---|---|
| default | **1394 / 0** | 1394 / 0 | 1394 |
| real-text | **1414 / 0** | 1414 / 0 | 1414 (parent 1413/1 on the known `microbenchmark_split_sane` flake; this run is clean) |
| no-default | **1394 / 0** | 1394 / 0 | 1394 |
| stub (`veyra-js`) | **52 / 0** | 52 / 0 | 52 |
| true no-default | **71 / 47** (exit 101, expected) | 71 / 47 | 71/47 |
| fuzz | **2000/2000, 0 panics**, slowest 12,773 µs | 2000/2000 | 2000/2000 |
| M11 style / geometry | **✓✓** | ✓✓ | ✓✓ |
| cross-check | 1394+1414+1394+52+71 = **4325/47** | 4325/47 | 4325/47 |

True-no-default failure set: diff against M89's parent run is
**empty** — byte-identical 47. Regressions **91/91** (`REGRESSIONS:
pass=91 fail=0`), raw **9/9** (`RAW: pass=9 fail=0`), Gate 3
**23/23** (`GATE3: pass=23 fail=0`), probes **11/11 CDP + 11/11
BiDi** (all `firstFailure: null`; classic probe 3/3). Every gate
matches the builder's Gate 3 numbers and the M89 baselines exactly.
The revert changed nothing measurable.

Revert grep-verified by the parent, independently of the builder:
zero `pending_js_collects` / `COLLECT_EVERY` / `flush_pending_collect`
/ `m90-` markers anywhere in `crates/`; `force_collect` only at the
two pre-M90 sites (lib.rs:835 `drop_tab_js`, lib.rs:1161
`setup_js_for` Phase 2). The only repo additions are the eval doc
and the diagnostic-only `diag-warm-goto.mjs` (`diag-*` prefix, out
of the regression glob).

**Incident during parent verification:** VM restart #16 (~14:02 WIB)
killed the first raw-suite attempt mid-run (1/9 scripts logged).
Per the standing rule the partial run was discarded and raw was
re-run from scratch: **9/9**. Gate 3 then ran clean, 23/23.

### §7.3 — The Nagle finding: parent-verified, and BiDi has the same gap

The parent verified the Nagle/delayed-ACK discrimination from the
builder's raw diag logs directly (not from the summary): with 50 ms
sleeps the CDP response arrives at ~5 ms; in a true tight loop it
arrives at ~45 ms; with the temporary `set_nodelay(true)` the tight
samples drop to 4.49–14.53 ms with no 40 ms floor. The server
produces the response at ~5 ms and the client receives it at ~45 ms
— the delay is in the WS/TCP path, not the engine and not CDP event
fan-out. This closes M72 §6.5's open experiment.

**Parent addition, not in the builder's framing:** the one-line fix
as framed covers CDP only. The BiDi accept path has the same gap —
`crates/veyra-bidi/src/server.rs:278`, `listener.accept()` hands the
raw stream straight to `run_connection(stream, s)` with no
`set_nodelay`. The parent grepped the whole tree: `set_nodelay`
appears only in the four bench servers (`bench.rs:363, 1298, 1548,
1792`) and the HyperClient (`veyra-net/src/client.rs:1393, 1503`).
**Both automation servers lack it; the CDP server is otherwise the
only socket in the tree without it.** Any follow-up must add the line
to BOTH servers and re-measure BOTH drivers (CDP tight heavy-sub
46.42 → 9.06 ms measured; BiDi unmeasured so far).

The fix was reverted per §2.3 (out of M90's teardown scope) and is
**NOT shipped in M90**. It is a named follow-up needing El's call.
The parent's recommendation, to be presented to El rather than
decided unilaterally: its own tiny milestone covering both servers
+ re-gating both drivers, or fold it into M91. The measured effect
(−80% tight-loop goto on CDP, −89% on the bare page) makes it the
largest single goto win available anywhere in the current queue —
but it is a transport fix, not a teardown fix, so it does not belong
inside M90's verdict.

### §7.4 — Gate 2 memory, post-revert

The N=2 build's second-load retention (+25,176 KiB, ~24.6 MiB vs the
+17 MiB M74 anchor) is moot post-revert — the mechanism that held
the extra dead tree is gone. The +17 MiB anchor itself stands
unchanged and remains M93's item. No memory regression is shipped
by M90, because M90 ships no code change at all.

### §7.5 — Outcome

**M90: MEASURED NO-WIN, DONE.** The teardown-deferral branch is
closed: the bench number that motivated it was an artifact, the
server cost it would have removed is ~1–2 ms, and the deferral
mechanism costs peak memory while winning nothing. The milestone's
actual deliverable is the Nagle discrimination (§5, §7.3) — the
~40 ms tight-loop goto finally has a cause and a one-line fix, on
both servers, awaiting El's Gas. No COMPATIBILITY clause (no
behaviour change — the M76/M77 precedent: no-win milestones get no
feature claim; the eval + ROADMAP carry it).
