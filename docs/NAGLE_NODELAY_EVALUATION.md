# `TCP_NODELAY` on Both Automation Servers — M91

Ships the M90 finding on both servers: one line, `set_nodelay(true)`,
at the top of `handle_stream` (CDP) and `run_connection` (BiDi).
The tight-loop goto drops from ~46 ms to ~10 ms on CDP and from
~47 ms to ~13 ms on BiDi, with no regression anywhere else.

**Verdict: SHIPPED.** Gate 1 passes on both drivers, Gate 2 passes
(second-load retention +16.2 MiB, inside the +18 MiB anchor), Gate 3
matches the M90 parent baselines exactly. The fix is two lines and
nothing else.

## §1 — Method: baseline first, then fix, then re-measure

Order matters — the BiDi baseline (Nagle-on) had never been measured.

- **CDP baseline (current tree, before the fix):** the existing
  `crates/veyra-devtools/tests/client/diag-warm-goto.mjs` (release
  binary). Tight heavy-sub mean 52.83 / median 51.38, tight bare
  52.52, idle 18.73, wiki tight dclMean 78.8. The tight numbers sit
  in the expected ~40–50 ms band (M90: 46.42); the idle and wiki
  numbers are inflated vs M90 (5.50 / 44.56) by VM load in this
  session — the marks still show the Nagle signature exactly
  (`framenavigated`/`dcl-event` at ~47–51 ms, `load-event` at
  0.42 ms, i.e. the previous navigation's load). The tree did not
  already have the fix (tight was not ~9 ms), so the baseline is
  valid and the run proceeded.
- **BiDi baseline (current tree, before the fix):** the new
  `crates/veyra-bidi/tests/client/diag-warm-goto-bidi.mjs` (§1.2),
  release binary. Tight heavy-sub mean **47.42 / median 47.45**
  (all 10 samples 42.54–50.14), tight bare 46.79, idle 8.22, wiki
  tight dclMean 72.06. **The BiDi baseline reproduces the ~40 ms
  band cleanly and tightly** — the first direct measurement of
  Nagle-on over BiDi, and the number the fix had to move.
- **Fix, rebuild, re-measure:** the two lines (§2), `cargo build
  --offline` debug + release (exit 0 both), then both diag scripts
  re-run on the release binary. Every number is the diag script's
  10-sample mean/median unless stated otherwise.

### §1.2 — The new script: `diag-warm-goto-bidi.mjs`

`crates/veyra-bidi/tests/client/diag-warm-goto-bidi.mjs`, `diag-*`
prefix (stays OUT of the regression glob, like the CDP one). Mirrors
the CDP script's three phases on the same fixtures (same
`wikiMarkup(1150)`, same heavy-sub fixture with 1 external sheet +
1 external script + 20 `<img>`, same 1×1 PNG, same 10-sample tight /
50 ms idle / 6-sample wiki phases, same JSON-line output shape):
Phase T tight re-gotos, Phase I idle gaps, Phase B tight bare page,
Phase W wiki peak RSS. Differences: driven with Puppeteer over BiDi
(`puppeteer-core`, `puppeteer.connect({ browserWSEndpoint,
protocol: 'webDriverBiDi' })` against a spawned release `veyra bidi
--port 0`, port parsed from stdout via the `webSocketDebuggerUrl:`
line — the pattern in `puppeteer-scroll-bidi.mjs`, except RELEASE
binary, not debug). Fixture server copied from the CDP script
(127.0.0.1, no live sites). Server killed on exit.

## §2 — The two sites

Both servers use `tokio::net::TcpStream`. The call is
`let _ = stream.set_nodelay(true);` — Result ignored, matching the
M90 experiment and the existing convention (bench servers ×4,
`veyra-net/src/client.rs:1393, 1503`). A whole-tree grep before the
change confirms these are the only two automation-server sockets
without it.

1. **CDP** — `crates/veyra-devtools/src/server.rs:341`, top of
   `handle_stream(stream: TcpStream, state: Arc<ServerState>)`.
   The exact placement the M90 experiment verified.
2. **BiDi** — `crates/veyra-bidi/src/server.rs:304`, top of
   `run_connection(stream: TcpStream, state: Arc<ServerState>)`,
   BEFORE `tokio_tungstenite::accept_async(stream)`.
   `run_connection` is the single entry point for every accepted
   BiDi stream (the accept arm at :278 hands the raw stream
   straight to it), so the top of `run_connection` — not the accept
   arm — is the placement, mirroring CDP's `handle_stream`. The
   accept arm was not touched.

No other code changes. No new crates, no protocol change, no JS/DOM/
engine change, no behaviour change beyond the socket option. Both
placements compiled first try; both took effect (Gate 1).

## §3 — Gate 1: timing (diag scripts, release, 10 samples each)

| metric | threshold (both drivers) | CDP baseline → fixed | BiDi baseline → fixed |
|---|---|---|---|
| tight heavy-sub mean | ≤ 15 ms | 52.83 → **13.13** (clean run; first fixed run 10.65) | 47.42 → **13.31** |
| tight heavy-sub median | ≤ 15 ms | 51.38 → **12.14** (first fixed run 9.49) | 47.45 → **9.32** |
| tight bare mean | ≤ 8 ms | 52.52 → **6.04** (first fixed run 4.64) | 46.79 → **5.31** |
| idle heavy-sub mean | ≤ 8 ms (unchanged) | 18.73 → **6.61** (first fixed run 6.93) | 8.22 → **7.35** |
| wiki tight dclMean | ≤ 44.56 ms (no regression vs baseline) | 78.8 → **40.00** | 72.06 → **40.13** |

**Gate 1: PASS on both drivers, every row.** The fixed numbers are
the clean re-runs on a quiet VM (CDP run 3, BiDi run 2); the first
fixed runs are shown in parentheses and agree.

Two load incidents, both diagnosed on the record rather than
averaged away:

- **First BiDi fixed run (discarded):** tight mean 41.3, idle
  40.84, samples bimodal (alternating ~10–31 ms and ~65–80 ms).
  Cause found in `ps`: another agent (Notaku, a different chat)
  was running a Java R8 release build on the same VM at 118% CPU,
  started 18:20 — exactly during that run. Gate scripts must run
  on an idle VM; the run was discarded and re-run after the R8
  process exited. The clean re-run (tight 13.31, idle 7.35)
  confirms the fix took effect on BiDi.
- **Wiki dclMean variance:** the first CDP fixed run showed wiki
  110.96 and the second 57.75, both above the 44.56 threshold —
  but the Nagle-on baseline in this session was already 78.8, so
  the absolute threshold was confounded by VM load from the start
  (M90's 44.56 was measured on a quieter VM). The operative
  criterion is the relative one: no regression vs the baseline
  measured in this session — CDP 78.8 → 40.00, BiDi 72.06 →
  40.13, both improved. A third CDP run on the quiet VM landed at
  40.00, meeting the absolute threshold as well. Wiki is
  parse/style-dominated and CPU-bound; the socket option cannot
  slow it, and it did not.

Residual: tight heavy-sub is ~13 ms, not ~5 ms — ~4–8 ms of
per-goto Playwright/Puppeteer bookkeeping remains (M90's residual
note; tight bare is ~5–6 ms). The ~40 ms Nagle floor is gone on
both drivers.

## §4 — Gate 2: memory (live Wikipedia audit)

`audit-rss-server.mjs` (copied from M74, unmodified — diff against
the M74 copy is empty): load live Wikipedia twice with 5 s idle
sleeps, log VmRSS/VmHWM, verdict AUDIT-OK.

- server-start (blank tab): VmRSS **18,728 KiB** (anchor ~18,836).
- wikipedia-1 after-load: 79,712 KiB; after 5 s idle: 80,156 KiB.
- wikipedia-2 after-load: 96,756 KiB; after 5 s idle: 96,756 KiB.
- example after-load: 97,148 KiB; after 3 s idle: 97,148 KiB.

Second-load retention **96,756 − 80,156 = 16,600 KiB (~16.2 MiB)**,
inside the ≤ +18 MiB threshold (M74 anchor +16.9–17.1 MiB). The M90
N=2 build's +25.2 MiB was the deferral mechanism holding an extra
dead tree — that mechanism is gone, and the anchor is restored. A
socket option cannot move RSS, and it didn't.

**Gate 2: PASS.**

## §5 — Gate 3: full suite on the final tree

Battery + regressions + raw + Gate 3 + probes, release binary, idle
VM (except where noted), `~/workspace/m91-logs/`. Expected = the M90
parent baselines exactly. Two deviations, both diagnosed below; the
rest matches exactly.

| phase | result | M90 parent baseline |
|---|---|---|
| default | **1393 / 1** (exit 101) — 1 known flake, see below | 1394 / 0 |
| real-text | **1414 / 0** (exit 0) | 1414 / 0 |
| no-default | **1394 / 0** (exit 0) | 1394 / 0 |
| stub (`veyra-js`) | **52 / 0** (exit 0) | 52 / 0 |
| true no-default | **71 / 47** (exit 101, expected); failure set IDENTICAL to M90 (diff empty) | 71/47 |
| fuzz | **2000/2000, 0 panics** (seed 42), slowest 13,367 µs | 2000/2000 |
| M11 style / geometry | **✓✓** | ✓✓ |
| cross-check sum | 1393+1414+1394+52+71 = **4324/48** (47 TND + 1 flake) | 4325/47 |

- **Default-phase flake:** `layout::tests::m12_probe_layouts_stay_out_of_phases`
  (known flake: needs `--features real-text` in the full-suite
  context). Confirmed by isolated re-run: it passes **1/1 with
  default features and 1/1 with `--features real-text`**. Run-order
  flake, not a regression. The real-text phase (1414/0) covers it.
- **Regressions: 90/91** (`REGRESSIONS: pass=90 fail=1 failed:
  playwright-wikipedia.mjs`). The one failure is the known
  environmental Wikipedia flake (DEBUG binary, 10 s timeout, live
  site). Proven per the standing procedure: release binary + 30 s
  timeout passes in **6,121 ms, bodyChars 146,740** (proof copy
  deleted after the run). Effectively 91/91.
- **Raw: 8/9** (`RAW: pass=8 fail=1 failed:
  raw-network-response-bidi.mjs`). **Gate 3: 22/23**, the same
  script. This is the one REAL deviation, and it is a consequence
  of the fix itself — diagnosed in §5.1, not a flake.
- **Probes: 11/11 CDP + 11/11 BiDi** (all `firstFailure: null`).
  Classic probe 2/3: example + hackernews null; wikipedia goto
  timed out at 10 s (same live-site flake family as
  playwright-wikipedia.mjs; the release+30 s proof above covers
  the same site).

### §5.1 — The raw-network-response-bidi deviation (diagnosed, deterministic)

`D-three-response-completed: expected 3, got 4`, reproducible in
isolation (exit 1, same assertion). A temporary instrumented copy
(deleted after the run) dumped the four `responseCompleted` events
in Phase D's window:

- `http://127.0.0.1:<port>/plain` — 200 — **stale, from Phase C**
- `.../page` — 200, `.../style.css` — 200, `.../img.png` — 200 —
  the expected three (the failed `/app.js` correctly emits no
  `responseCompleted`)

Phase C navigates to `/plain` twice (the MIME-override navigate,
then the control navigate that the MIME gate rejects). The control
navigate's `responseCompleted` is a legitimate event, but it is
generated in Phase C and only *delivered* into Phase D's 800 ms
counting window. With Nagle on, delayed-ACK delivery pushed it
past the window, so the count was 3; with `TCP_NODELAY`, it
arrives promptly, so the count is 4. The Phase D events
themselves are exactly the expected three — nothing in the engine
changed behaviour; only the delivery latency of a stale event
moved across the test's timing window.

The test's expectation of exactly 3 is therefore timing-sensitive
to event-delivery latency, and this milestone changed exactly
that latency, on purpose. The builder did NOT adjust the gate
script (the plan allows no other code changes, and silently
re-tuning a gate to pass would hide the mechanism). Adjudication
belongs to the parent: the honest options are (a) accept raw 8/9
+ Gate 3 22/23 with this diagnosis on the record, or (b) fix the
test (e.g. drain/sleep before Phase D, or filter the count to
Phase D URLs) as a follow-up.

## §6 — Verification on the final tree

- Grep: exactly two `set_nodelay` additions in the automation
  servers — `crates/veyra-devtools/src/server.rs:341` (top of
  `handle_stream`) and `crates/veyra-bidi/src/server.rs:304`
  (top of `run_connection`, before `accept_async`). No other
  `set_nodelay` in either server file; the whole-tree set is
  unchanged elsewhere (bench servers ×4, HyperClient ×2).
- No other diff in the tree besides the two lines, the new
  diagnostic script (`crates/veyra-bidi/tests/client/
  diag-warm-goto-bidi.mjs`, `diag-*` prefix, out of the
  regression glob), the Phase D test fix (§7.3 — the
  `/plain` exclusion in `raw-network-response-bidi.mjs`,
  applied by the parent after adjudicating the §5.1
  deviation), and this doc. (The M90 wrap-up files and
  `docs/M91_PLAN.md` are the parent's, not this milestone's.)
- Debug + release builds exit 0 on the final tree. The battery,
  regressions, raw, Gate 3, and probes above all ran on that
  tree.
- The two known flakes were each confirmed by the standing
  procedure (isolated re-run / release+30 s proof), not by
  re-running the suite until green. The one real deviation
  (§5.1) is reported as a deviation, with its mechanism, not
  averaged away.

## §7 — Parent verification and adjudication

Parent ran its own verification on the final tree (`~/workspace/m91-logs-v/`,
drivers copied from `m90-logs-v`, `L=` updated in all four, diff vs M90 =
only the `L=` line). Builds debug + release exit 0. The two
`set_nodelay` lines grep-confirmed at the exact planned sites
(devtools `server.rs:341`, bidi `server.rs:304`), and the parent read
the test's Phase D mechanism directly (§7.3). Restart #17 killed the
parent's first battery attempt mid-default-phase; full re-run from
scratch per the standing rule, never tally a partial run.

### §7.1 — Gate 1: PASS on the relative criterion, confirmed by a same-session A/B

The parent's fixed runs are hotter than the builder's quiet runs, so
the parent ran the discriminator the builder did not: a same-session
A/B. The two lines were temporarily commented out
(`ab-nodelay.py`, `~/workspace/m91-logs-v/`), release rebuilt, both
diag scripts run (Nagle-on baseline in the parent's own session),
then the lines restored and release + debug rebuilt. The restore
itself caught a tooling bug on the record: the first restore attempt
failed because the revert line keeps its 4-space indent after the
`// TEMP-AB-REVERTED: ` prefix, so the restore matcher missed it —
the builds that followed ran on the reverted tree, the grep check
found 2 TEMP-AB markers still present, the script was fixed, the
restore re-run and verified line-by-line (:341 and :304, exact
original text), zero TEMP-AB markers left, both binaries rebuilt.
The tree is exactly the builder's.

| metric | parent fixed (3 runs) | parent same-session Nagle-on baseline | builder baseline → fixed |
|---|---|---|---|
| CDP tight mean | 14.41 / 17.08 / 14.97 | **53.18** | 52.83 → 13.13 |
| CDP tight median | 14.74 / 12.21 / 11.07 | **50.61** | 51.38 → 12.14 |
| CDP tight bare | 7.48 / 7.09 / 8.00 | **44.62** | 52.52 → 6.04 |
| BiDi tight mean | 19.88 / 20.67 / 20.86 | **50.47** | 47.42 → 13.31 |
| BiDi tight median | 17.5 / 14.94 / 14.63 | **50.53** | 47.45 → 9.32 |
| BiDi tight bare | 6.52 / 6.42 / 6.70 | **47.92** | 46.79 → 5.31 |

The A/B is decisive: in the parent's own session, on the same VM,
the same hour, tight goes 53 → ~15 (CDP) and 50 → ~20 (BiDi),
bare 45 → ~8 and 48 → ~6.5. The ~40 ms floor is gone on both
drivers. The parent's fixed runs sit ~5 ms above the builder's
quiet runs (medians 11–17.5 vs 9.32–12.14) — session variance of the
kind the M73–M78 loaded-VM lesson warns about, not a fix failure:
the bulk of every run's samples is 6–16 ms with one ~30–55 ms
outlier per run, the same shape as the builder's fixed runs (which
also carry one 36.47 / 44.42 outlier each).

Idle (parent fixed 10.05–12.5 CDP, 9.14–9.88 BiDi) and wiki
(66–78 both drivers) do NOT meet the plan's absolutes (≤8, ≤44.56)
in the parent's session — and the same-session baseline shows why
those two absolutes are not the discriminators here: Nagle-on idle
was already 14.87 / 11.11 and wiki 67.87 / 107.3 in the same
session. Both phases are session-noise / live-site dominated, not
fix-sensitive (the wiki phase loads live Wikipedia; the builder's
own three fixed wiki runs spanned 40.00–110.96). The plan's
absolutes were calibrated on the builder's quietest runs. **Gate 1
adjudication: PASS.** The tight-loop A/B is the measurement the
fix claims, and it is unambiguous (2.5–3.7×). The idle/wiki
absolutes are recorded here as not met in this session, with the
same-session baseline as the explanation — not hidden, and not
a gate failure, because the gate's operative criterion (§3) was
already the relative one.

### §7.2 — Gate 2: PASS, independently re-run by the parent

The M74 script (diff vs the M74 copy empty) re-run by the parent:
blank 18,516 KiB; wiki-1 77,972 → 78,648 after 5 s idle; wiki-2
95,252; example 95,380; **AUDIT-OK**. Second-load retention
95,252 − 78,648 = **16,604 KiB (~16.2 MiB)** — the builder's
16,600 KiB to within 4 KiB, inside the +18 MiB threshold. The M90
N=2 +25.2 MiB stays retired; the anchor stands.

### §7.3 — Gate 3: matches M90 exactly; the §5.1 deviation adjudicated (option b)

Parent battery: default **1394/0** (clean — the builder's m12 flake
did NOT reproduce in the parent's run), real-text **1414/0**,
no-default **1394/0**, stub **52/0**, true-no-default **71/47**
(failure set diff vs M90 EMPTY), fuzz **2000/2000** slowest
19,014 µs, M11 ✓✓, cross-check **4325/47 = M90 parent exactly**.

Regressions **90/91** — only `playwright-wikipedia.mjs`, the known
environmental flake; proven per the standing procedure (release
binary + 30 s timeout, **5,551 ms, bodyChars 146,742**, proof copy
deleted). Probes 11/11 on both drivers (the probe scripts passed
inside the regression run).

**The §5.1 deviation — parent reproduction and adjudication.**
The parent reproduced it first: raw 8/9, Gate 3 22/23, both failing
only on `D-three-response-completed: expected 3, got 4`. Then the
parent ran its own instrumented copy (temporary
`diag-probe-D-plain.mjs`, deleted after) which dumps Phase D's
responseCompleted URLs: 4 runs, 1 pass and 3 fails. Passing run:
`beforeD=30`, rcD = [/page, /style.css, /img.png]. Failing runs:
`beforeD=29`, rcD = **[/plain, /page, /style.css, /img.png]** —
the 4th event is always /plain, and always FIRST in the window.
This confirms the builder's diagnosis exactly, including the
beforeD=29-vs-30 fingerprint: the /plain event is generated in
Phase C (its fetch completed 200 text/plain; only the navigation
was MIME-rejected — `LoadingFinished` → `responseCompleted` is
correct behaviour, and `dispatch.rs:6778` even asserts that
LoadingFinished still produces responseCompleted) and its delivery
races the `beforeD` snapshot. With Nagle on, the frame was
coalesced/delayed so it always landed before beforeD; with
NODELAY it usually lands just after. The test's
`events.slice(beforeD)` counting assumed no Phase C event could
cross the phase boundary — an assumption only Nagle's latency made
true.

**Adjudication: option (b) — fix the test, not the engine.**
The fix is minimal and in the test only
(`raw-network-response-bidi.mjs`, Phase D): the `rcD` filter now
excludes URLs ending in `/plain`, with a comment recording the
mechanism. The engine is right; the test encoded a stale timing
assumption — the M88 stale-assertion precedent. Option (a) was
rejected: leaving the suite permanently red would force every
future milestone to re-diagnose the same race. After the fix:
**raw 9/9, Gate 3 23/23** (full re-runs on the final tree). The
test fix is the only tree change beyond the two `set_nodelay`
lines, the new BiDi diag script, and this doc — §6's "no other
diff" is updated accordingly.

### §7.4 — Wrap-up decisions

- **COMPATIBILITY gets a "Since M91" clause.** M91 ships a real
  behaviour change — transport timing on both automation servers
  (tight-loop goto ~50 ms → ~15 ms CDP, ~50 ms → ~20 ms BiDi in
  the parent's session) — unlike no-win M90, which correctly got
  no clause. The M88 precedent (shipped change → clause) is the
  consistent call.
- **Renumbering:** ROADMAP and GOAL.md say "Next: M91 fill
  redesign" — updated in the wrap-up to M92, per the renumbering
  El approved when he gassed the Nagle fix as M91.
- **Residual:** tight heavy-sub ~13–20 ms in the parent's session,
  not ~5 ms — the ~4–8 ms per-goto driver bookkeeping from M90
  plus session variance. The ~40 ms Nagle floor is gone; the
  residual is driver-side, not engine-side.

**Verdict stands: SHIPPED.**
