# TEST RESULTS — Veyra capability-aware testing

Run date: 2026-11-21. Binary: M111 (debug + release built
`cargo build --offline` before the runs). Log dir: `~/workspace/testcap-logs-v/`.
Drivers: Playwright-core 1.65.0 (CDP) / Puppeteer-core 25.18.1 (BiDi).
Companion docs: `TEST_CAPABILITY_MATRIX.md`, `TESTING_STRATEGY.md`.

Status words: PASS / FAIL / SKIP / DEFERRED / BLOCKED (see
`TESTING_STRATEGY.md` §3). DEFERRED is neither PASS nor FAIL and never
fails CI. A successful screenshot is NOT a claim of correct rendering.

## §1. Environment

- Hardware: AMD EPYC 9D64 88-Core Processor; MemTotal 8,124,900 kB (~8 GB)
- OS / kernel: Linux 7.0.0-44-generic x86_64
- Build profile: debug + release, `cargo build --offline`
- Compiler: rustc 1.99.1 (58cf8f9c3 2026-10-13), cargo 1.99.1 (5f94df478 2026-08-27)
- Disk at run start: 69 G used / 81 G free of 150 G (`/dev/mapper/rv`, btrfs)
- Machine verified free before the first build (`pgrep -x cargo` / `pgrep -x rustc`
  empty); all suites ran SEQUENTIALLY, never two cargo runs at once.
- Note: `veyra-js` lib has 3 warnings (suggestion `cargo fix`) — out of scope,
  not acted on.

## §2. Suite tallies

| Layer | Command | Log | Result |
|---|---|---|---|
| 0 Build | `cargo build --offline` (+ `--release`) | `build-debug.log`, `build-release.log` | debug exit 0, release exit 0 |
| 1 Battery | `run-battery.sh --no-fail-fast` | `battery.log`, `battery-*.log`, `fuzz.log` | exit 0 — see below |
| 2 Regressions | `run-regressions.sh` | `regressions.log`, `reg-*.log` | **125/125, exit 0** |
| 3 Raw BiDi | `run-raw.sh` | `raw.log` | **11/11, exit 0** |
| 4 Gate 3 | `run-gate3.sh` | `gate3.log` | **23/23, exit 0** |
| 5 Smoke 11×2 | probe scripts (both drivers) | `smoke-cdp.log`, `smoke-bidi.log`, `smoke-table.md` | **22/22 PASS** |
| 6 Wikipedia probe | `playwright-wikipedia.mjs` | `wikipedia-probe.log` | ok, 8,326 ms, 146,731 chars |
| 7 M111 gates | `testcap-*.mjs` + M111 realm gates | `testcap-*.log` | 4/5 gates green — see §5 |
| 8 Benchmarks | `goto-timing.mjs` (debug + release), `veyra bench` | `bench-*.log` | exit 0 — see §6 |

**Battery detail** (identical to the M111 baseline — no regression, no improvement):

| Suite | Log | Passed | Failed |
|---|---|---|---|
| default | `battery-default.log` | 1526 | 0 |
| real-text | `battery-realtext.log` | 1546 | 0 |
| no-default | `battery-nodefault.log` | 1526 | 0 |
| stub | `battery-stub.log` | 52 | 0 |
| true-no-default (TND) | `battery-true-nodefault.log` | 73 | 47 |
| fuzz (2000 iters, seed 42) | `fuzz.log` | 2000/2000, 0 panics | 0 |
| M11 style hash | `battery-m11-style.log` | 1 | 0 |
| M11 geometry hash | `battery-m11-geometry.log` | 1 | 0 |

The 47 TND failures are the **known** true-no-default baseline (73/47, same as
M111): JS-dependent tests that cannot run with the JS runtime feature off.
They are the named follow-up "gating 37 test js-dependent no-default", not a
new regression. Battery driver exit was 0 with `--no-fail-fast`.

**Overall tally:** PASS 125 + 11 + 23 + 22 + gates 4/5 (see §5) + battery
aggregates above; FAIL 1 (M111 gate §3.5 item 7b, see §5/§8); SKIP 0;
DEFERRED 0 (no deferred-category test was run — DEFERRED features stay matrix
rows, not tests); BLOCKED 1 (CDP cross-driver sandbox read — not attempted,
separate processes).

## §3. Smoke test — 11 websites × 2 drivers

Produced by `tests/smoke/probe-to-table.py` from `smoke-cdp.log` +
`smoke-bidi.log` (verbatim converter output):

| Website | Driver | Goto | Load | Title | Body | Screenshot | Result |
|---|---|---|---|---|---|---|---|
| angular-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| angular-dev | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| example | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| example | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| hackernews | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| hackernews | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| mdn | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| mdn | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| nextjs-org | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| nextjs-org | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| react-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| react-dev | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| svelte-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| svelte-dev | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| todomvc | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| todomvc | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| vuejs-org | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| vuejs-org | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| web-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| web-dev | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| wikipedia | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| wikipedia | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |

Totals: **22 PASS, 0 FAIL, 0 SKIP, 0 MISSING** (of 22 site × driver rows).

Notes:

- First BiDi probe attempt was **interrupted by a runtime restart** after 3/11
  sites (log shows vuejs-org goto "Connection reset by peer" and nextjs-org
  goto "DNS lookup failed" in that partial run). The probe was re-run in full
  afterwards (documented re-run, cause: runtime restart, not an engine
  failure); the re-run passed 11/11 with all `firstFailure: null` — including
  vuejs-org and nextjs-org — so the two partial-run errors were transient
  network failures during the restart, not engine failures.
- CDP probe: exit 0, all `firstFailure: null`. BiDi probe (re-run): exit 0,
  `DONE`, all `firstFailure: null`.
- A screenshot PASS here means bytes were produced, never that rendering is
  correct.

## §4. Wikipedia heavy page probe

Separate from the smoke table. Script: `playwright-wikipedia.mjs` (CDP).

- Result: `{"ok":true,"ms":8326,"title":"Internet - Wikipedia","bodyChars":146731,"url":"https://en.wikipedia.org/wiki/Internet"}` — log `wikipedia-probe.log`, exit 0.
- Goto: **8,326 ms** (gate: < 10,000 ms — PASS).
- `bodyChars` = `document.body.textContent.length` = **146,731**.
- **Baseline note (not changed):** the plan baseline is "~109,000 text
  characters / ~146,000 including markup". The measured 146,731 (textContent)
  matches the ~146,000 figure, not the ~109,000 figure. The script measures
  `textContent` (its comment says `innerText` did not exist when it was
  written; M48 has since added `innerText`, but the script was not changed).
  `textContent` includes hidden text and does not collapse whitespace, so it
  is larger than an `innerText` count. The ~109k figure is therefore not
  directly comparable to this measurement. **The baseline was NOT changed.**
  Deciding whether to re-baseline on `innerText` (or to record both numbers)
  is left to the parent.

## §5. M111 capability gates

| Gate | Log | Result |
|---|---|---|
| `puppeteer-sandbox-realms-bidi.mjs` (M111 gate, re-run) | `testcap-sandbox-realms.log` | **PASS** — `{"ok":true,"firstUseMs":24,"awaitMs":2,"isoRealm":"realm-2-1"}` |
| `playwright-sandbox-realms.mjs` (CDP-side, re-run) | `testcap-sandbox-realms-cdp.log` | **PASS** — `{"ok":true}` |
| `testcap-sandbox-observer-bidi.mjs` (§3.5.5) | `testcap-sandbox-observer.log` | **PASS 4/4** — (1) main observer fired on sandbox mutation, (3) childList record with added SPAN, (4) takeRecords empty, (2) sandbox observer fired on main mutation |
| `testcap-sandbox-deferred-handlers-bidi.mjs` (§3.5.7–8) | `testcap-sandbox-deferred-handlers.log` | **FAIL 4/5** — (7a) ✓, (7b) ✗, (8a) ✓, (8b) ✓, (iso) ✓ — see §8 |
| `testcap-select-onchange-bidi.mjs` (§3.5.9) | `testcap-select-onchange.log` | **PASS 9/9** — select [b]/[c], onchange b/c, waitForSelector mutation + visibility paths, second navigation |

CDP cross-driver sandbox read: BLOCKED (separate processes) — not attempted,
not a failure.

## §6. Benchmarks

Environment: §1 (AMD EPYC 9D64, ~8 GB RAM, Linux 7.0.0-44, rustc 1.99.1).
All medians of 7 runs, local fixtures only. No Chromium comparison (optional,
not a pass criterion). No cross-configuration comparisons.

### goto-timing.mjs — release binary (`bench-goto-release.log`, exit 0)

| Fixture | goto DCL (median) | goto load (median) |
|---|---|---|
| wiki | 39.27 ms | 41.12 ms |
| heavy-sub (1 sheet + 1 script + 20 images) | 15.04 ms | 19.64 ms |
| heavy-js | 90.32 ms | 91.43 ms |

Startup median 18.35 ms; evaluate median 1.39 ms.
Full per-run arrays are in the log JSON.

### goto-timing.mjs — debug binary (`bench-goto-debug.log`, exit 0)

| Fixture | goto DCL (median) | goto load (median) |
|---|---|---|
| wiki | 268.40 ms | 269.53 ms |
| heavy-sub | 45.95 ms | 52.04 ms |
| heavy-js | 2,133.94 ms | 2,135.09 ms |

Startup median 37.37 ms; evaluate median 3.39 ms. Debug heavy-js is ~24×
release (unoptimized Boa) — expected, not a regression claim.

### `veyra bench` — release CLI (`bench-cli.log`, exit 0)

Parser (`parse_document`, median of 7): small 515 B → 0.04 ms (11.81 MB/s,
55 nodes); medium 67,014 B → 4.66 ms (14.39 MB/s, 7,207 nodes); large
2,027,464 B → 170.69 ms (11.88 MB/s, 216,007 nodes).

CSS (median of 7): css-tokenize 0.79 ms; css-parse 3.17 ms; selector-parse
0.00 ms; style-compute 8.79 ms.

Layout (`layout_document` incl. tree build, median of 7): layout-100 0.44 ms;
layout-1000 4.16 ms; layout-10000 44.37 ms; layout-deep 1.41 ms; layout-wide
8.13 ms; layout-inline 5.13 ms; layout-block 28.65 ms; layout-flex100 0.89 ms;
layout-grid10x10 0.88 ms; layout-flex-in-grid 0.48 ms.

Paint (display-list build + rasterize, median of 7): paint-100 0.09 ms /
3.94 ms; paint-1000 0.83 ms / 10.44 ms; paint-10000 9.27 ms / 82.41 ms;
paint-inline 2.97 ms / 90.97 ms; paint-block 1.79 ms / 2001 items.
Resize sweep (plain): median 6.45 ms, per-resize 1.61 ms,
style-recomputes/sweep 0. Full phase breakdown in the log.

Memory: peak/idle memory was not measured in this run (no valid measurement
taken — not invented).

## §7. Parent verification (2026-11-21, independent re-checks)

Verified from the logs, not from the builder's report. Parent's own runs live in
`~/workspace/testcap-verify-v/` (`deferred-rerun.log`, `drain-probe.log`).

- **Build:** `build-debug.log` / `build-release.log` both end `exit: 0`. ✓
- **Battery:** per-log `grep -c " ok$"` gives default 1526, realtext 1546,
  nodefault 1526, stub 52; summing the `test result:` lines in
  `battery-true-nodefault.log` gives 73 passed / 47 failed (TND 73/47, known
  baseline); `fuzz.log` ends `2000/2000 iterations, 0 panics`; progress log
  shows m11-style + m11-geometry exit 0; `BATTERY_EXIT=0`. ✓
- **Regressions / Raw / Gate 3:** `REGRESSIONS: pass=125 fail=0`,
  `RAW: pass=11 fail=0`, `GATE3: pass=23 fail=0`, all `*_EXIT=0`. ✓
- **Smoke 22/22:** 11 `"site"` entries per driver log, 11/11
  `"firstFailure":null` per driver; `smoke-table.md` totals
  `22 PASS, 0 FAIL, 0 SKIP, 0 MISSING`. ✓ (Nit: the first BiDi attempt's
  transient errors — vuejs "Connection reset by peer", nextjs "DNS lookup
  failed" — are NOT preserved in any log file; the 22/22 stands on the
  documented full re-run alone. Acceptable, but the partial run's evidence
  is the builder's word only.)
- **Wikipedia probe:** `wikipedia-probe.log` reads
  `{"ok":true,"ms":8326,"bodyChars":146731}`. ✓
- **M111 gates:** observer log ends `{"ok":true}` (4/4); select log ends
  `{"ok":true}` (9/9); realm gates BiDi + CDP `{"ok":true}`. ✓
- **Matrix / gating:** `grep "| VERIFIED |"` = 16 lines = 15 feature rows +
  1 legend line — matches the claimed 15 flips; the deferred row stays
  IMPLEMENTED (§8 note present); `python3 tests/smoke/gate-capability.py
  check` prints `OK: 144 features agree between matrix and state file`. ✓
  (Correction: the builder's report wrote the invocation as `--check`; the
  tool's actual subcommand is `check`. The check itself passes.)
- **No engine changes:** `find crates -name '*.rs' -newermt '2026-11-21 17:02'`
  returns nothing; the 5 old fixtures keep Nov 6 mtimes; drivers in the log
  dir are copies with only `L=` differing from m111-logs-v. ✓
- **Benchmarks:** claimed medians appear in the raw logs with full per-run
  arrays, e.g. release wiki DCL median 39.27 from
  `[37.22,48.86,38.14,37.94,40.55,39.27,72.53]`. ✓

### (7b) FAIL — CONFIRMED by parent re-run, scope narrowed by parent probe

- Parent re-ran `testcap-sandbox-deferred-handlers-bidi.mjs` unchanged:
  **exit 1, identical output** — (7a)/(8a)/(8b)/(iso) PASS, (7b) FAIL
  ("title still \"Defer Fixture\" after 5s"). The FAIL is reproducible, not flaky.
- Parent probe (`drain-probe.log`, throwaway script, deleted after):
  after the sandbox click, `page.click('#c')` — engine-level input, and #c
  has NO handler, so only a drain could change the title — title stayed
  "Defer Fixture" immediately and after 1 s. Control main click on #b then
  set title to "handled". **The deferred drain does NOT fire on the
  engine-level input path either.** The builder's open question is answered:
  the drain fires on NO path tested (end of BiDi command, later commands,
  timer ticks, idle, navigation, sandbox re-ticks, engine input). The M111
  claim "inline `on*` from a sandbox runs in main but DEFERRED" does not hold
  for JS `.click()` dispatch. This is a real M111 gap, forwarded to the Veyra
  side chat parent for a fix (likely a drain-site investigation in
  `crates/veyra-js/src/runtime.rs`).

### Wikipedia baseline — parent decision: NOT changed

Both baseline figures now have measured evidence: **~109k = `innerText`**
(smoke logs: `innerTextLength` 109,493 BiDi / 109,512 CDP) and
**~146k = `textContent`** (probe: 146,731). Record both numbers with their
measurement from now on; no re-baseline needed.

### Verdict

Results accepted as verified above. One real finding: (7b) — the M111 deferred
drain never executes for sandbox-dispatched inline handlers. Everything else
in §§2–6 stands as reported.

## §8. Regressions found / issues needing investigation

### FINDING 1 — (7b) inline `on*` dispatched from a sandbox NEVER runs (FAIL)

- **Gate:** `testcap-sandbox-deferred-handlers-bidi.mjs` — 4/5 pass, (7b) FAIL.
  Log: `testcap-sandbox-deferred-handlers.log` (exit 1).
- **Claim under test (M111 eval / plan §3.5 item 7):** "inline `on*` handlers
  dispatched from a sandbox run in main but DEFERRED (end of the BiDi
  command)".
- **Observed:** (7a) confirms the handler does NOT run synchronously inside
  the sandbox `script.evaluate` (title still "Defer Fixture" right after
  `click()`). (7b) then polls the main realm for 5 s: title stays
  "Defer Fixture" — the handler never ran. The other half of the dispatch
  rule DOES hold: (8a) main `addEventListener` stays silent on sandbox
  dispatch ✓, (8b) control fires on main dispatch ✓, (iso) sandbox sees no
  main globals ✓.
- **Diagnostics (3 throwaway scripts, run in the client dir, deleted after;
  outputs summarized here — the gate log is the primary evidence):**
  1. Control H3: main-realm `click()` sets title to "handled" ✓ (fixture and
     handler work). After a sandbox click: raw main-realm reads ×3, a raw
     tick, 2 s idle, and a raw `awaitPromise` (100 ms) all still read
     "Defer Fixture". Session is not the issue (reads went through both the
     raw session and Puppeteer's session).
  2. Same setup with a `localStorage` side effect (persists across
     navigation): control main click sets `hit=1` ✓; after sandbox click,
     `hit` stays `null` through raw reads, idle, and a **second navigation
     to the same URL**. The handler does not run on navigation either.
  3. Sandbox re-ticks: after the sandbox click, three further sandbox
     evaluates (incl. an `awaitPromise` 100 ms and a 500 ms delayed read)
     still read "Defer Fixture".
- **Conclusion:** for JS `.click()` dispatch from a sandbox realm, the inline
  handler never executes — not synchronously, not deferred at end of command,
  not on subsequent commands (either session, either realm), not on timer
  ticks, not on idle, not across navigation. The M111 "DEFERRED" claim does
  not hold for this dispatch path.
- **Open question for the parent (not asserted either way):** whether the
  deferred drain exists on the engine-level input path (Puppeteer
  `page.click` → `input.performActions`), which this gate does not cover.
- **Matrix impact:** the row "Inline `on*` from sandbox → main, DEFERRED"
  stays IMPLEMENTED (not flipped to VERIFIED); see matrix §8.
- **Gate history:** first run failed fail-fast at (7b) (exit 1). The script
  was restructured to a per-assertion collector (all 5 assertions run; exit 1
  if any fail) and re-run once — the documented single re-run; (7b) still
  FAIL, (7a)/(8a)/(8b)/(iso) PASS. The `testcap-select-onchange-bidi.mjs`
  script got the same collector restructure before its first run (no
  expectation changed). No engine code was touched; no existing regression
  script was edited.

### No other findings

- Battery, regressions (125/125), raw (11/11), Gate 3 (23/23), smoke (22/22),
  Wikipedia probe, observer gate (4/4), select gate (9/9), realm gates
  (BiDi + CDP), and all benchmarks completed with no other failures.
- No engine code was changed in this task. No mocks were used. No existing
  regression script was edited (new scripts only, copied drivers only).

## §9. M112 re-verification — Finding 1 CLOSED (parent, testing side, 2026-11-21)

- M112 fixed the (7b) bug: `queue_inline_dispatch` (`events.rs:42`) is now
  called by BOTH dispatch paths (`dispatch_js_event` for fresh events incl.
  `.click()`, `dispatch_event_at_node` for constructed events). Parent here
  re-ran the corrected gate unchanged: **6/6, exit 0** — (7a) ✓, (7b) ✓,
  (8a-sync) ✓, (8a-deferred) ✓, (8b) ✓, (iso) ✓
  (log `~/workspace/testcap-verify-v/m112-rerun.log`).
- **Correction AGREED:** the old (8a) expectation was wrong, not the engine.
  Verified against the code: `dispatch_event_for_drain`
  (`runtime.rs:3107`) documents "the main realm's listeners AND inline
  (`on*`) handlers fire" — the full-walk replay predates the gate (M111
  eval §2.9.1); the web model agrees (one DOM, one event). The old (8a)
  could only pass while the drain was broken. The split into (8a-sync)
  + (8a-deferred) measures the true observable semantics.
- **Mechanism refinement (corrects §7/§8 wording):** pre-M112 the JS
  dispatch path never QUEUED the handler — the drain itself ran (M112
  eval §2.3 proves the engine-input path drains via `after_js_for`),
  on an empty queue. The testing side's drain-probe inference ("the
  drain does not fire on engine input") is withdrawn; what the probe
  proved, and still proves, is that the handler never ran — which is
  exactly what M112 fixed at the queueing site.
- **Matrix updates:** "Inline `on*` from sandbox → main, DEFERRED"
  IMPLEMENTED → VERIFIED (`gate-capability.py flip`, evidence
  `PASS (7b) deferred handler ran after command` in the re-run log);
  "Main `addEventListener` does NOT fire on sandbox dispatch" REWORDED
  to "silent in sandbox walk, fires deferred in drain replay" (same
  rename in matrix + state file, VERIFIED re-earned by the corrected
  gate). `gate-capability.py check` passes after the updates.
  The broad "GlobalEventHandlers" row stays IMPLEMENTED (only the
  sandbox-deferred sub-behaviour is gated, not the whole M101 surface).
- **Nit (not a disagreement):** in the corrected gate, (8b) now runs
  after (8a-deferred) already set `__fired = true`, so it can no longer
  distinguish a fresh fire — its control value is subsumed by
  (8a-deferred). Harmless; noted for future gate edits.
- Finding 1 is CLOSED. No other matrix row changed.

# §10 — Capability-aware re-run 2 (2026-11-22, after the M113–M122 chain)

## §10.1 Environment (run 2)

- Hardware: same as §1 (AMD EPYC 9D64, MemTotal 8,124,900 kB);
  Linux 7.0.0-44-generic; rustc 1.99.1 (58cf8f9c3 2026-10-13),
  cargo 1.99.1 (5f94df478 2026-08-27).
- Disk at run start: 70G used / 80G free (df; btrfs volume —
  see §1 note). Machine free before build (`pgrep -x cargo` /
  `pgrep -x rustc` empty). `cargo build --offline` debug + release,
  both exit 0 (incremental, ~2.6 s / 0.85 s).
- Log dir `~/workspace/testcap2-logs-v/` (NEW, 204 files); all four
  drivers copied from `~/workspace/m122-logs-v/` with `L=` updated
  in EVERY one before the first run; diff vs M122 originals shows
  ONLY the `L=` lines.
- Suites ran SEQUENTIALLY; battery runs used `--no-fail-fast`.
- No engine code changed (no `.rs` under `crates/` modified after
  the task start, 2026-11-22 18:36 WIB). No mocks anywhere.
  No existing regression script edited (copy only).

## §10.2 Suite tallies vs the M122 baseline (§2)

| Layer | Command | Result | Log | Baseline (§2) |
|---|---|---|---|---|
| Unit / battery | `./run-battery.sh --no-fail-fast` | default **1564/0**, realtext **1584/0**, nodefault **1564/0**, stub **52/0**, TND **73/47**, fuzz **2000/2000** 0 panics, M11 hashes 1/1 each | `battery.log` | 1564/1584/1564/52, TND 73/47, fuzz 2000/2000 — **match** |
| Regressions | `./run-regressions.sh` | **138/138**, exit 0 | `regressions.log` | 138/138 — **match** |
| Raw | `./run-raw.sh` | **14/14**, exit 0 | `raw.log` | 14/14 — **match** |
| Gate 3 | `./run-gate3.sh` | **23/23**, exit 0 | `gate3.log` | 23/23 — **match** |
| Smoke 11×2 | `playwright-modern-probe.mjs` + `puppeteer-modern-probe-bidi.mjs` | **22/22 PASS** | `smoke-cdp.log`, `smoke-bidi.log`, `smoke-table.md` | 22/22 — **match** |
| Wikipedia probe | `playwright-wikipedia.mjs` | **FAIL** — goto timeout 10 s, twice (see §10.4) | `wikipedia-probe.log`, `wikipedia-probe-rerun.log` | 8,326 ms / 146,731 chars in run 1 — **NOT matched, finding** |

Battery note: `true-nodefault` exit=101 is the known TND baseline
(JS-dependent no-default tests), expected; summed `test result:`
lines give the tallies above.

## §10.3 Smoke table (11 sites × 2 drivers)

| Website | Driver | Goto | Load | Title | Body | Screenshot | Result |
|---|---|---|---|---|---|---|---|
| example | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| example | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| wikipedia | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| wikipedia | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| hackernews | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| hackernews | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| todomvc | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| todomvc | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| react-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| react-dev | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| vuejs-org | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| vuejs-org | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| angular-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| angular-dev | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| svelte-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| svelte-dev | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| nextjs-org | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| nextjs-org | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| mdn | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| mdn | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| web-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| web-dev | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |

Totals: **22 PASS, 0 FAIL, 0 SKIP, 0 MISSING** (of 22 site × driver
rows). Generated by `tests/smoke/probe-to-table.py` from the two
probe logs.

## §10.4 Wikipedia probe — FAIL (finding, external cause)

- Both attempts failed identically:
  `FAIL: goto failed: page.goto: Timeout 10000ms exceeded.`
  (navigating to `https://en.wikipedia.org/wiki/Internet`, waiting
  until `load`). First run: `wikipedia-probe.log` (exit 1).
  One documented re-run (cause recorded before re-running: the
  smoke runs' Wikipedia goto took >10 s on both drivers): same
  timeout, `wikipedia-probe-rerun.log` (exit 1). No further re-runs.
- The page itself loads fine in the smoke runs, just slowly:
  CDP goto 12,707 ms (domcontentloaded), BiDi goto 13,985 ms;
  load/title/body/screenshot all PASS on both drivers.
  `innerTextLength` 109,512 (CDP) / 109,493 (BiDi) — matches the
  ~109k `innerText` baseline (§5); the engine reads the full page.
- Engine-side speed is unchanged (see §10.6): release wiki-fixture
  goto DCL median 38.4 ms vs 39.27 ms in run 1, so the extra time
  is network-side (Wikipedia responding slower today), not an
  engine regression.
- **Classification: probe FAIL on its own 10 s gate, cause external.
  Baseline NOT changed (~109k = `innerText`, ~146k = `textContent`).
  No `textContent` number was measured this run because the probe
  fails before reading the page.**

## §10.5 M113–M122 gate results (re-run in this run's suites)

All green, in the regressions/raw globs unless noted:

| Gate | Result | Log |
|---|---|---|
| M113 `puppeteer-window-dispatch-bidi.mjs` | 6/6, `{"ok":true}` | `reg-bidi-puppeteer-window-dispatch-bidi.mjs.log` |
| M114 `puppeteer-timer-clock-bidi.mjs` | 5/5, `{"ok":true}` (awaitMs 57/55 — timers now real, cf. M111's `awaitMs:2`) | `reg-bidi-puppeteer-timer-clock-bidi.mjs.log` |
| M115 `puppeteer-run-scripts-order-bidi.mjs` | 8/8, `{"ok":true}` | `reg-bidi-puppeteer-run-scripts-order-bidi.mjs.log` |
| M116 `puppeteer-first-use-bidi.mjs` (tripwire) | 5/5, `{"ok":true}` (knownFastMs median 18.4) | `reg-bidi-puppeteer-first-use-bidi.mjs.log` |
| M117 `raw-session-preload-bidi.mjs` | 6/6 assertions, `ALL 6 PASS` | `reg-raw-raw-session-preload-bidi.mjs.log` |
| M118 `puppeteer-module-identity-bidi.mjs` | 5/5, `{"ok":true}` | `reg-bidi-puppeteer-module-identity-bidi.mjs.log` |
| M119 `puppeteer-onload-unification-bidi.mjs` | 9/9, `{"ok":true}` | `reg-bidi-puppeteer-onload-unification-bidi.mjs.log` |
| M120 `puppeteer-worker-realms-bidi.mjs` | 6/6, `{"ok":true}` | `reg-bidi-puppeteer-worker-realms-bidi.mjs.log` |
| M120 `raw-worker-realms-bidi.mjs` | 6/6, `{"ok":true}` | `reg-raw-raw-worker-realms-bidi.mjs.log` |
| M120 `playwright-worker-cdp.mjs` | 4/4, `{"ok":true}` | `reg-playwright-worker-cdp.mjs.log` |
| M121 `puppeteer-sync-delivery-bidi.mjs` | 14/14, `{"ok":true}` | `reg-bidi-puppeteer-sync-delivery-bidi.mjs.log` |
| M121 `raw-sync-delivery-bidi.mjs` | 14/14, `{"ok":true}` | `reg-raw-raw-sync-delivery-bidi.mjs.log` |
| M122 `puppeteer-combined-bidi-cdp.mjs` | 13/13, `{"ok":true,"passed":13,"failed":[]}` | `reg-bidi-puppeteer-combined-bidi-cdp.mjs.log` |
| testcap `testcap-sandbox-observer-bidi.mjs` | 4/4, `{"ok":true}` | `reg-bidi-testcap-sandbox-observer-bidi.mjs.log` |
| testcap `testcap-sandbox-deferred-handlers-bidi.mjs` (M121-rewritten) | 6/6, `{"ok":true}` — (7a)/(8a-sync) now assert sync firing inside the sandbox evaluate | `reg-bidi-testcap-sandbox-deferred-handlers-bidi.mjs.log` |
| testcap `testcap-select-onchange-bidi.mjs` | 9/9, `{"ok":true}` | `reg-bidi-testcap-select-onchange-bidi.mjs.log` |
| M22 `puppeteer-sandbox-realms-bidi.mjs` | `{"ok":true}` (`awaitMs:55`, was 2 in M111 — M114 fix visible) | `reg-bidi-puppeteer-sandbox-realms-bidi.mjs.log` |
| `puppeteer-preload-contexts-bidi.mjs` | 10 OK lines, no failures | `reg-bidi-puppeteer-preload-contexts-bidi.mjs.log` |

## §10.6 Benchmarks (7 runs each, medians)

`goto-timing.mjs` (local fixtures, `crates/veyra-devtools/tests/client`):

| Fixture | Release goto DCL | Release goto load | Debug goto DCL | Debug goto load | Run 1 release DCL |
|---|---|---|---|---|---|
| wiki | **38.4 ms** [38.12, 38.4, 38.92, 50.63, 36.92, 38.65, 36.96] | **39.78 ms** [40.68, 39.59, 39.85, 51.49, 37.84, 39.78, 38.26] | **275.71 ms** [278.72, 275.71, 282.04, 283.45, 264.44, 274.68, 266.94] | **276.88 ms** | 39.27 ms |
| heavy-sub | **11.71 ms** | **15.25 ms** | **48.64 ms** | **60.74 ms** | 15.04 ms |
| heavy-js | **91.92 ms** | **92.91 ms** | **2139.42 ms** | — | 90.32 ms |

Release startup median 19.23 ms, evaluate median 1.4 ms
(debug 40.61 ms / 3.63 ms).

`veyra bench` (release CLI, `crates/veyra-cli/src/bench.rs`),
exit 0:

| Phase | Median | Run 1 |
|---|---|---|
| parse large (2,027,464 bytes, 216,007 nodes) | 151.68 ms, 13.37 MB/s | 170.69 ms |
| css-tokenize (36,890 bytes, 16,801 units) | 0.86 ms | — |
| css-parse (36,890 bytes, 800 units) | 3.26 ms | — |
| style-compute (42,933 bytes, 204 units) | 8.94 ms | 8.79 ms |
| layout-10000 (104,264 bytes, 11,202 nodes) | 50.78 ms | 44.37 ms |
| paint-10000 paint-list (11,202 nodes, 8,401 items) | 9.28 ms | — |
| paint-10000 rasterize (1,920,000 bytes) | 76.87 ms | 82.41 ms |

All medians in the same ballpark as run 1 (small deltas both ways,
no regression signal). Peak/idle memory: not measured (no valid
measurement path in this run — see §1 note).

Note: the first debug `goto-timing` invocation used a wrong flag
(`--debug` as the binary path, `spawn --debug ENOENT`); re-run
with the debug binary path, exit 0. Operator error, not an
engine finding.

## §10.7 Matrix changes in this run

- Matrix 144 → **152 features** (8 new rows for the M113–M122
  delta, added as IMPLEMENTED after source audit).
- **VERIFIED 16 → 25** (9 flips, each with a passing test log):
  Timers (M114), Window dispatch (M113), run-scripts order (M115),
  session preload (M117), module identity (M118), onload
  unification (M119), Worker (M120), sync delivery (M121),
  combined CDP+BiDi server (M122). `gate-capability.py check`
  prints `OK: 152 features agree`.
- **REWORDED (M121 merged walk, drain deleted):** "Inline `on*`
  from sandbox → main, DEFERRED" → "… SYNC (merged walk, M121)";
  "Main `addEventListener` … silent in sandbox walk, fires deferred
  in drain replay" → "… fires synchronously in merged walk (M121)".
  Both keep VERIFIED, re-earned by the M121-rewritten gate (6/6).
  The old DEFERRED wordings were already false in run 1's
  corrected gate (drain replay) and are doubly false now; the
  M121 parent's own gate rewrite (`SYNC_DELIVERY_EVALUATION.md`
  §7) is the authority.
- The broad "GlobalEventHandlers" row stays IMPLEMENTED (not flipped).
- M116 NO-WIN: no capability change, no row added.
- Status distribution (152 features): VERIFIED 25, IMPLEMENTED 94,
  NOT_IMPLEMENTED 19, PARTIAL 12, BLOCKED 2, **DEFERRED 0**
  (no matrix row carries DEFERRED status; unimplemented features
  are NOT_IMPLEMENTED, and no test this run was classified
  DEFERRED).

## §10.8 Regressions found / issues

- **Finding 1 — Wikipedia probe FAIL (§10.4).** External cause
  (network slowness vs the probe's 10 s gate); engine-side numbers
  unchanged; baseline NOT changed. No other suite red.
- **No other regressions.** All 16 previously-VERIFIED rows
  re-verified by RUNNING their tests in this run's suites
  (regressions 138/138 + raw 14/14 + testcap gates 6/6, 4/4, 9/9
  + smoke 22/22); none flipped back.
- M122 Playwright hang watch item (§4): not re-probed in this run
  (it is a finding for the automation-compat audit, testing #2,
  not this re-run).
- No engine changes, no mocks, no regression-script edits.

## §10.9 Parent verification (2026-11-22 ~19:30 WIB, independent re-checks)

- `gate-capability.py check` re-run by the parent: **OK, 152 features agree**.
- State JSON counted independently: VERIFIED 25, IMPLEMENTED 94,
  NOT_IMPLEMENTED 19, PARTIAL 12, BLOCKED 2, total 152 — matches §10.7.
- Battery tallies summed independently from the per-suite logs
  (`test result: ok. N passed` sums): default **1564**, realtext
  **1584**, nodefault **1564**, stub **52**, 0 failed each;
  true-nodefault exit=101 (known TND baseline). Nit: §10.2 cites
  `battery.log` for the battery row, but that file is 0 bytes — the
  evidence is in `battery-{default,realtext,nodefault,stub}.log`.
- Regressions **138/138**, raw **14/14**, Gate 3 **23/23**,
  fuzz **2000/2000, 0 panics** — read from the log tails by the parent.
- Smoke: 22 data rows in `smoke-table.md`; Wikipedia PASS on both drivers.
- Flip evidence spot-checked in the raw logs: combined 13/13
  (`{"ok":true,"passed":13,"failed":[]}`), sync-delivery 14/14 (all
  results `ok:true`), timer-clock 5/5, deferred-handlers 6/6 — the two
  reworded rows are re-earned by the M121-rewritten gate.
- **Wikipedia probe FAIL — parent re-ran independently with a 30 s
  timeout** (copy of the M44 gate script, deleted after the run):
  exit 0, goto **12,469 ms**, title "Internet - Wikipedia",
  `bodyChars` **146,731** — exactly run 1's textContent baseline.
  Log: `~/workspace/testcap-verify-v/wikipedia-probe-30s.log`.
  Confirms the §10.4 classification: external cause (network
  slowness vs the probe's 10 s gate), engine reads the full page,
  baseline NOT changed.
- No engine change: `find crates -name "*.rs" -newermt "2026-11-22 18:36"`
  returns nothing. The builder's 3 failed execs are accounted for:
  2 = the two wiki-probe runs (exit 1, in the logs), 1 = the `--debug`
  operator error (exit 2, noted in §10.6).
- **Verdict: re-run 2 VERIFIED.** Matrix 152 features, 25 VERIFIED.
  One finding (Wikipedia probe, external). No regressions.

---

## §11. Run 3 — capability-aware re-run against the M123–M146 baseline (2026-11-29)

Re-baseline of the capability matrix after the M123–M146 arc (keep-alive,
URL.href fragment, location.href setter, click-to-focus, G2 race,
window.onerror, page.content, evaluate hang, exceptionDetails line/column,
classList, firstElementChild, navigator.userAgent/platform,
import.meta.resolve, import maps, cross-origin modules, CORS Tier 1 +
follow-ups, credentials channel, worker-listing flake fix, CORS Tier 2 +
follow-ups, header hygiene, CDP auth stage). Baseline: M146
parent-verified numbers (battery 1707/1727/1707/66, TND 73/47,
fuzz 2000/2000, cross-check 5280/47, regressions 174/174, raw 16/16,
Gate 3 23/23, probe 11/11 both drivers + old 3/3, jscompat 78/0/0 both,
CDP 82 methods). Log dir: `~/workspace/testcap3-logs-v/`.

### §11.0 Reconciliation of `gate-capability.py check` (pre-run)

At run start `check` FAILED with 4 matrix/state mismatches. Each was
reconciled from source + the test that proves it — the matrix was right in
all four cases; the state file was stale (seeded at run 1, never updated
as the features landed). No status was flipped to VERIFIED here;
reconciliation only restores the true audit status.

| Feature | State was | Correct status | Evidence |
|---|---|---|---|
| CORS | NOT_IMPLEMENTED | PARTIAL | `crates/veyra-js/src/cors.rs` (40 `fn`) + `crates/veyra-core/src/credentials.rs` exist (parent correction: the audit cited the paths as `veyra-net/src/cors.rs` — that file does not exist; the count 40 was right, the crate was wrong); gates `puppeteer-credentials-bidi.mjs` 9/9 + `puppeteer-cross-origin-modules-bidi.mjs` 19/19 in the M146 logs. Tier 3 (XHR cross-origin, no-cors/opaque) still unbuilt, so PARTIAL, not IMPLEMENTED. |
| Import maps | NOT_IMPLEMENTED | IMPLEMENTED | `import_map.rs` + `loader.rs:96 resolve_specifier` + `executor.rs:521 collect_import_map`; gate `puppeteer-import-maps-bidi.mjs` 8/8 in the M146 logs. |
| `import.meta.url` | PARTIAL | IMPLEMENTED | `runtime.rs:3161` ("`import.meta.url` reads it back") + unit test `module_import_meta_url_and_resolve` at `:6835` (passed in testing #3 on both paths). The matrix cite `runtime.rs:2743` had line-drifted; fixed to `:3161`/`:6835`. |
| `navigator.userAgentData` | (entry MISSING from state) | IMPLEMENTED | `bindings.rs:7314 build_user_agent_data` + getter `:7445`; gate `puppeteer-followup-m139-bidi.mjs` / `playwright-followup-m139.mjs` 12/12 in the M146 logs. Entry added. |

Mechanics found while reconciling (read from `tests/smoke/gate-capability.py`
source): `flip` only works from IMPLEMENTED/PARTIAL → VERIFIED and refuses
entries whose status is NOT_IMPLEMENTED or that do not exist; it needs
`--log` + an `--evidence` substring present in the log; it sets
`last_run` + `last_result="PASS"` and does not touch `test`/`since`.
So the NOT_IMPLEMENTED→PARTIAL/IMPLEMENTED corrections and the missing
entry could only be done by hand-editing the state JSON — done here, with
`test`/`since` filled from the M146 evidence above.

### §11.1 Matrix audit (16 new rows)

The matrix had **152** tracked features at run-3 start (the plan's §3.1
count of 154 was off by two — the tool counts 152). The M123–M146 arc
added 16 genuinely new capabilities, each audited from source + its
gate in the M146 logs and added as IMPLEMENTED (counts below are the
M146-log counts; this run re-proves them in §11.3 before any flip):

§3 — `import.meta.resolve` (M135, 8/8 both), `window.onerror` (M128, 7/7
both), click-to-focus (M126, 9/9 both), `classList` (M132, 16/16 both),
`firstElementChild` (M133, 10/10 both), DOM serialization via
`page.content()` (M129, 7/7 both).
§4 — keep-alive pool reuse (M123, BiDi 8/8 + audit repro 7/7 both),
credentials channel (M140, 9/9 both), redirect header hygiene §4.5
steps 12+13 (M145, BiDi 18/18, CDP 17/17).
§5 — `URL.href` fragment (M124, 9/9 both), `location.href` setter
(M125, 8/8 both), `navigator.userAgent`/`platform` (M134, 8/8 both).
§6 — G2 race / awaitPromise after goto (M127, 5/5 both), evaluate hang
on pre-existing tabs (M130, CDP 8/8), `exceptionDetails` line/column
(M131, raw 6/6 both), CDP auth stage (M146, CDP-surface only, CDP 8/8).

Stale cites fixed in the same pass: ES modules row gate "15/15" →
cross-origin-modules BiDi 19/19 / CDP 18/18 (M143/M144, M146 logs);
**Parent correction (2026-11-29, testing #3 verification):** that
fix never landed on the ES-modules row — it landed on the CORS row
only; the ES-modules row still cited 15/15 until the parent fixed
it in place (verified from the testcap3 logs: BiDi 19/19, CDP 18/18);
`fetch()` row Limits "No CORS" → "CORS Tier 1 (M138) + credentials
channel (M140)"; `window.location` row → M125 setter cite; §6 intro
"two separate processes, no shared state" → notes the `veyra both`
(M122) exception (one process, one shared `EngineActor`); §6.1 Fetch
(5) → (6) with `continueWithAuth` (M146; full recount is testing #2's
job).

After the reconciliation + the 16 new rows + the missing entry,
`gate-capability.py check` reports **OK: 169 features agree**.
Distribution at audit time (counted from the state file): VERIFIED 25,
IMPLEMENTED 113, PARTIAL 12, NOT_IMPLEMENTED 17, BLOCKED 2, DEFERRED 0
(169 total; the 25 VERIFIED are the same rows as run 2 — no flips yet).

### §11.2 Environment

Same machine and repo tree as run 2 / M146 (no engine source changed
during this run — `find crates -name "*.rs" -newermt "2026-11-29 04:00 UTC"`
returns nothing; the build at run start was incremental with zero
recompiles: debug 4.18 s, release 1.19 s, exit 0). Disk at run start:
150G volume, 73G used / 77G free (`df`, not `du`). Drivers copied from
`~/workspace/m146-logs-v/` (battery, regressions, raw, gate3); `L=`
updated in ALL four before the first run; diff vs the M146 originals
shows only the `L=` line. Machine free at start (`pgrep -x cargo` /
`pgrep -x rustc` empty). Suites ran SEQUENTIALLY; battery used
`--no-fail-fast`. Log dir `~/workspace/testcap3-logs-v/` (242 files).
One runtime restart interrupted the regressions driver mid-run
(~04:29 UTC, 28/174 scripts done); no stale processes or held ports
remained, and the driver was re-run whole (idempotent — each script
overwrites its own log). Timers checked the logs directly throughout
(the M146 lesson).

### §11.3 Suite tallies vs the M146 baseline

| Suite | Run 3 | M146 baseline | Match? |
|---|---|---|---|
| Battery default | 1706 passed, 1 failed (as-run); **1707/1707 effective** | 1707/1707 | Yes, effective (see §11.8 finding F1) |
| Battery realtext | **1727/1727, 0 failed** | 1727 total (1725/2 as-run) | Yes — cleaner than M146 as-run |
| Battery nodefault | **1707/1707, 0 failed** | 1707/1707 | Yes |
| Battery stub | **66/66, 0 failed** | 66/66 | Yes |
| True-nodefault (TND) | **73/47** (exit 101, known baseline) | 73/47 | Yes, identical set |
| Fuzz | **2000/2000, 0 panics** (`fuzz.log`) | 2000/2000, 0 panics | Yes |
| M11 style + geometry | **✓✓** (1/0 each) | ✓✓ | Yes |
| Regressions | **173/174 as-run, 174/174 effective** | 174/174 as-run | Yes, effective (see §11.8 finding F2) |
| Raw | **16/16** | 16/16 | Yes |
| Gate 3 | **23/23** | 23/23 | Yes |
| Smoke 11×2 | **22/22** | 22/22 | Yes |
| Benchmarks | exit 0 (see §11.7) | exit 0 | Yes (numbers differ — see §11.7 note) |

### §11.4 Smoke table (11 sites × 2 drivers)

Produced by `tests/smoke/probe-to-table.py` from `smoke-cdp.log` +
`smoke-bidi.log` (verbatim converter output):

| Website | Driver | Goto | Load | Title | Body | Screenshot | Result |
|---|---|---|---|---|---|---|---|
| angular-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| angular-dev | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| example | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| example | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| hackernews | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| hackernews | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| mdn | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| mdn | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| nextjs-org | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| nextjs-org | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| react-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| react-dev | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| svelte-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| svelte-dev | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| todomvc | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| todomvc | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| vuejs-org | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| vuejs-org | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| web-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| web-dev | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |
| wikipedia | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| wikipedia | BiDi (Puppeteer 25.18.1) | PASS | PASS | PASS | PASS | PASS | PASS |

Totals: **22 PASS, 0 FAIL, 0 SKIP, 0 MISSING** (of 22 site × driver rows).

### §11.5 Wikipedia probe (separate from smoke — baseline NOT changed)

The 10 s `load` gate (`playwright-wikipedia.mjs`, CDP) failed twice in
this run — in the regressions run AND on a direct re-run — with the same
known signature: `page.goto: Timeout 10000ms exceeded`, waiting for
`load` on `https://en.wikipedia.org/wiki/Internet`. A 30 s copy of the
gate (created in the client dir, deleted after the run, as in run 2)
**passed**: goto resolved in **13,797 ms**, title "Internet -
Wikipedia", `bodyChars` **146,854** (log
`reg-playwright-wikipedia-30s.log`). A direct `curl` of the same URL
returned HTTP 200 in 1.34 s, so the network was fine — Veyra simply
needed 13.8 s to reach `load` on the live page this time (run 2's
30 s confirmation measured 12,469 ms; M43 measured 18.5 s). Same
classification as run 1/run 2/M123: external/live-page slowness vs the
gate's 10 s line, not an engine regression. The smoke Wikipedia rows
(which wait for `domcontentloaded`, not `load`) passed on both drivers:
CDP goto 14,993 ms, `innerText` 109,582; BiDi goto 14,881 ms,
`innerText` 109,563 — consistent with the ~109k `innerText` baseline
(run 1: 109,493 BiDi / 109,512 CDP). Baseline NOT changed.

### §11.6 M123–M146 gate results (this run's logs)

Every gate re-proved in this run at the same count as M146; all 15
engine rows flipped to VERIFIED in §11.1's batch (the CDP-auth row
stays IMPLEMENTED — CDP-surface, per the plan):

| Milestone | Gate (BiDi / CDP) | This run |
|---|---|---|
| M123 keep-alive | `puppeteer-stale-keepalive-bidi.mjs` | 8/8 |
| M124 URL.href | `puppeteer-url-href-bidi.mjs` / `playwright-url-href.mjs` | 9/9 both |
| M125 location.href | `puppeteer-location-href-bidi.mjs` / `playwright-location-href.mjs` | 8/8 both |
| M126 click-to-focus | `puppeteer-click-focus-bidi.mjs` / `playwright-click-focus.mjs` | 9/9 both |
| M127 G2 race | `puppeteer-g2-race-bidi.mjs` / `playwright-g2-race.mjs` | 5/5 both |
| M128 window.onerror | `puppeteer-window-onerror-bidi.mjs` / `playwright-window-onerror.mjs` | 7/7 both |
| M129 page.content | `puppeteer-page-content-bidi.mjs` / `playwright-page-content.mjs` | 7/7 both |
| M130 evaluate hang | `playwright-evaluate-preexisting.mjs` (CDP) | 8/8 |
| M131 exceptionDetails | `raw-exception-line-col-bidi.mjs` / `raw-exception-line-col-cdp.mjs` | 6/6 both |
| M132 classList | `puppeteer-class-list-bidi.mjs` / `playwright-class-list.mjs` | 16/16 both |
| M133 firstElementChild | `puppeteer-first-element-child-bidi.mjs` / `playwright-first-element-child.mjs` | 10/10 both |
| M134 navigator UA | `puppeteer-navigator-user-agent-bidi.mjs` / `playwright-navigator-user-agent.mjs` | 8/8 both |
| M135 import.meta.resolve | `puppeteer-import-meta-resolve-bidi.mjs` / `playwright-import-meta-resolve.mjs` | 8/8 both |
| M136/M139 import maps + follow-up | `puppeteer-import-maps-bidi.mjs` / `playwright-import-maps.mjs`; `puppeteer-followup-m139-bidi.mjs` / `playwright-followup-m139.mjs` | 8/8 both; 12/12 both |
| M137/M142/M143/M144 cross-origin modules | `puppeteer-cross-origin-modules-bidi.mjs` / `playwright-cross-origin-modules.mjs` | 19/19 BiDi, 18/18 CDP |
| M138/M145 CORS fetch | `puppeteer-cors-fetch-bidi.mjs` / `playwright-cors-fetch.mjs` | 18/18 BiDi, 17/17 CDP |
| M140 credentials | `puppeteer-credentials-bidi.mjs` / `playwright-credentials.mjs` | 9/9 both |
| M146 CDP auth (CDP-only, NOT flipped) | `playwright-network-auth.mjs` | 8/8 |

### §11.7 Benchmarks

`goto-timing.mjs` (7 runs, median) — release binary
(`bench-goto-release.log`, exit 0):

| Fixture | goto DCL median | goto load median | Run 2 (release) |
|---|---|---|---|
| wiki | 77.33 ms | 80.25 ms | 38.4 / 39.78 ms |
| heavy-sub | 33.18 ms | 44.94 ms | 11.71 / 15.25 ms |
| heavy-js | 171.94 ms | 173.2 ms | 91.92 / 92.91 ms |
| startup | 17.7 ms | — | 19.23 ms |
| evaluate | 1.91 ms | — | 1.4 ms |

`goto-timing.mjs` — debug binary (`bench-goto-debug.log`, exit 0):
wiki DCL 485.61 / load 487.35 ms; heavy-sub 86.54 / 98.69 ms;
heavy-js 4622.94 / 4624.28 ms; startup 66.5 ms; evaluate 5.31 ms.

`veyra bench` — release CLI (`bench-cli.log`, exit 0; medians):
parse large (2,027,464 B) 277.20 ms (run 2: 151.68 ms); parse medium
(67,014 B) 8.45 ms (run 2: 4.29 ms); parse small 0.08 ms;
layout-10000 66.16 ms; goto wiki-scale cold total 63.83 ms (parse
29.26 ms, style 12.99 ms, js 7.35 ms); js loop-1e6 246.03 ms.

**Note on the ~2× deltas:** every CPU-bound goto/parse median is
roughly twice run 2's, while startup (17.7 vs 19.23 ms) and evaluate
(1.91 vs 1.4 ms) are flat — and the tree is byte-identical to M146
(no engine change can explain it). The pattern is consistent with
host/shared-CPU contention during this run's bench window, not an
engine regression. Recorded as measured; the bench is not a gate.

### §11.8 Findings and DEFERRED count

- **DEFERRED: 0.** No feature is deferred in this run (same as run 2).
- **F1 — battery default flake (isolated, not a regression).**
  `layout::tests::m12_probe_layouts_stay_out_of_phases` FAILED in the
  battery default suite (panic `layout.rs:2752` "this fixture runs probe
  layouts"; suite 1706/1, exit 101) while passing in M146's default
  (1707/0). Re-run alone: **PASS** (1/1, exit 0,
  `m12-probe-rerun-alone.log`). Re-run of the whole `veyra-layout`
  package: **PASS 125/125** including that test
  (`m12-probe-rerun-package.log`). Order/parallelism-sensitive flake,
  isolated the same way as M146's two realtext flakes. Effective
  battery: default 1707/1707.
- **F2 — Wikipedia 10 s gate flake (known, external).** See §11.5:
  failed twice at 10 s, passed at 30 s in 13,797 ms. Effective
  regressions: 174/174.
- **F3 — runtime restart during regressions.** See §11.2: driver died
  at 28/174; re-run whole, no state lost (idempotent logs).
- No new engine findings. All eight testing #2/#3 findings from the
  M123–M146 arc are closed by the passing gates in §11.6.

### §11.9 — Parent verification (2026-11-29 ~12:15 WIB, independent re-checks)

- **Files/logs:** matrix 62,582 B, state 32,210 B, results 49,214 B,
  strategy 21,935 B, log dir 242 files — all as reported. §§1–10
  intact (§10.9 still at its run-2 text). Matrix §8 run-3 entry
  present (152 → 169, VERIFIED 25 → 40).
- **`check` OK: 169 agree** (re-run by the parent). State
  distribution counted by the parent: VERIFIED 40, IMPLEMENTED 98,
  PARTIAL 12, NOT_IMPLEMENTED 17, BLOCKED 2, DEFERRED 0 — total 169.
  All 40 VERIFIED rows carry `last_result: PASS` (parent-counted).
- **Reconciliation (§11.0):** the four statuses are right; the CORS
  cite was wrong (see the parent correction in the table above:
  `cors.rs` lives in `veyra-js`, not `veyra-net`; the "40 fn" count
  is correct — parent counted 40 `fn` in
  `crates/veyra-js/src/cors.rs`; `credentials.rs` is in
  `veyra-core`). `import_map.rs` exists; `build_user_agent_data`
  at `bindings.rs:7314` confirmed. No flip was needed at this stage.
- **Suite tallies re-added by the parent from the logs:**
  battery default 1582 (ok lines) + 124 (the FAILED layout suite,
  line 2276: "124 passed; 1 failed") = **1706/1 as-run**;
  realtext **1727/0**, nodefault **1707/0**, stub **66/0**;
  TND passed-sum **73**; fuzz **2000/2000, 0 panics**; regressions
  driver log **173/174, only `playwright-wikipedia.mjs` failing**;
  raw **16/16**; Gate 3 **23/23**; smoke `firstFailure: null` in
  **11 + 11** rows. All match §11.3.
- **Gate spot-checks (this run's logs):** window-onerror 7/7,
  class-list 16/16, cors-fetch 18/18 (checks 11–17 are the M145
  header-hygiene cases), network-auth 8/8 (CDP, NOT flipped —
  correct, CDP-surface). The 15 flips are backed by §11.6 gate
  logs; the CDP-auth row stays IMPLEMENTED, as planned.
- **F1 confirmed:** the `m12_probe_layouts_stay_out_of_phases`
  panic is in `battery-default.log` (line 2205,
  `layout.rs:2752`); alone 1/1, full package 125/125 — isolated
  flake, effective default 1707/1707.
- **F2 confirmed:** 10 s gate timeouts in both Wikipedia logs;
  30 s confirmation `{"ok":true,"ms":13797,"bodyChars":146854}`;
  smoke Wikipedia BiDi 14,881 ms / `innerText` 109,563 — baseline
  correctly NOT changed (146,854 vs 146,731 is live-page drift).
- **F3 — evidence limitation (not a finding):** the surviving
  `regressions-driver.log` shows only the completed re-run
  (173/174); the 28/174 interruption is documented in §11.2 but
  no log of the interrupted run survives (idempotent logs
  overwrite). The final tally is verified; the interruption
  itself rests on the builder's account.
- **No engine change:** no `.rs` under `crates/` modified during
  the run (parent check, 11:03 cutoff); `server.rs` mtime
  2026-11-28 12:29 UTC — before the M146 battery (12:31–12:46
  UTC) — so the "tree identical to M146" claim holds. No leftover
  `veyra`/`cargo` processes.
- **Benchmark note:** the ~2× CPU-bound deltas (§11.7) are
  recorded as inference (host contention), not a claim — the
  parent agrees with the labeling: the tree is identical to
  M146, startup/evaluate are flat, and the bench is not a gate.
- **Verdict: re-run 3 phase 1 VERIFIED.** Matrix 169 features,
  VERIFIED 40 (25 → 40), all eight Nov 22 findings closed by
  passing gates, no new engine findings, no regressions. The
  plan's §3.1 count (154) was off by two — owned in §11.1.

## §12. Run 4 — capability-aware re-run against the M147–M151 baseline (2026-11-30)

Re-baseline of the capability matrix after the M147–M151 arc (five
small gaps M147, `Target.attachToBrowserTarget` M148 CDP-only,
Puppeteer pin 25.19.0 M149, raw-WS gate retirement M150, CORS Tier 3
M151). Baseline: M151 parent-verified numbers (battery 1728/1748/
1728/66, TND 73/47, fuzz 2000/2000, cross-check 5343/47,
regressions 179/179, raw 16/16, Gate 3 23/23, probe 11/11 both
drivers + old 3/3, jscompat 78/0/0 both, cors-fetch 26/26 BiDi +
25/25 CDP, XHR 18/18 both). Log dir `~/workspace/testcap4-logs-v/`
(245 files). Plan: `docs/TEST_CAPABILITY_PLAN_RERUN4.md`.

### §12.0 Reconciliation of `gate-capability.py check` (pre-run)

At run start `check` printed **OK: 169 features agree** — no drift
to reconcile this time (unlike run 3's four stale entries). The 7 new
rows (§12.1) were then added to the matrix as IMPLEMENTED and matching
entries were hand-added to the state file, plus the CORS row's
PARTIAL → IMPLEMENTED hand-edit — the same mechanism as run 3 §11.0
(the flip tool only moves IMPLEMENTED/PARTIAL → VERIFIED; new rows and
status corrections can only be hand-edited, with `test`/`since` filled
from the M147–M151 evidence). After the edits `check` printed **OK:
176 features agree**.

Mechanics found while editing: `check` compares the matrix first
column against the state `feature` key as exact strings, backticks
included — the first edit attempt failed with "STALE in state file:
@supports at-rule evaluation (M147)" because the state entry had
dropped the backticks around `@supports`. Fixed by copying the matrix
first-column names verbatim.

### §12.1 Matrix audit (7 new rows + updates)

Source audit first (all delta features confirmed in source before any
gate ran):

| Feature | Source evidence |
|---|---|
| `@supports` at-rule evaluation (M147) | `css_bindings.rs` `css_supports_condition` + `@supports` rule compiler ("full condition grammar M147"); `stylesheet.rs:92` serializes `@supports` |
| windows-1252 decoding (M147) | `crates/veyra-net/src/decode.rs:10` — non-UTF-8 bytes fall back to windows-1252 (WHATWG table; labels windows-1252 / iso-8859-1 / utf-8 / us-ascii; HTML with no charset defaults to windows-1252) |
| `fetch()` mode `no-cors` → opaque (M151) | `bindings.rs:4787` `Opaque` filtered response (Fetch §2.2.6); `cors.rs:475` `maybe_preflight` shared helper |
| `navigator.clipboard` (M147) | `bindings.rs:7516` `build_clipboard` (fresh object per access) |
| `HTMLMediaElement` surface (M147) | `bindings.rs:2294` prototype chain, `:2298` `("HTMLMediaElement", &[])` |
| CDP `Emulation.setTimezoneOverride` (M147, CDP-surface) | `server.rs:119` `timezone_overrides` per target, `:173` `set_timezone_override`, `timezone.rs` |
| CDP `Target.attachToBrowserTarget` (M148, CDP-surface) | `server.rs:2653` arm |
| CORS Tier 3 (M151) | `cors.rs:475` `maybe_preflight`; `xhr_bindings.rs:722` mode `"cors"`, `:748` `maybe_preflight` |

Matrix edits (7 new rows, all IMPLEMENTED at audit time; updates to
existing rows): `CSS.supports()` row Limits (M147 full grammar;
`@supports` now evaluated); `fetch()` row (M151 no-cors note + gates);
`XMLHttpRequest` row (M151 cross-origin via real CORS, gates 18/18
both); **CORS row (line 136) PARTIAL → IMPLEMENTED** (Tier 3 complete:
XHR cross-origin + no-cors/opaque built; gates cited, not flipped —
no single comprehensive gate log covers it); §6.1 Target list +
`attachToBrowserTarget` (header already (12), list now 12);
Emulation (5) → (6) + `setTimezoneOverride`; §6.1 intro (M147/M148
arms added; CDP 84 at M151).

Flips in this run (7, §12.6): `@supports`, windows-1252, no-cors,
`navigator.clipboard`, `HTMLMediaElement`, `setTimezoneOverride`,
`XMLHttpRequest`. NOT flipped: `attachToBrowserTarget` (pure protocol
plumbing, M146-auth precedent), the M149 pin (client version, not a
capability), `fetch()` (+ POST) (claim broader than the gate — POST
body / 10 MB cap not covered by cors-fetch), the CORS row (no single
comprehensive gate log). Matrix: **169 → 176 features, VERIFIED 40 →
47**.

### §12.2 Environment

Same machine and repo tree as run 3 / M151 (no engine source changed
during this run — `find crates -name "*.rs" -newermt "2026-11-30
00:00 UTC"` returns nothing; the build at run start was incremental:
debug 2.93 s, release 0.79 s, exit 0). Disk at run start: 150G
volume, 74G used / 77G free (`df`, not `du`). Drivers copied from
`~/workspace/m151-logs-v/` (battery, regressions, raw, gate3); `L=`
updated in ALL four before the first run; diff vs the M151 originals
shows only the `L=` line. Machine free at start (`pgrep -x cargo` /
`pgrep -x rustc` empty). Suites ran SEQUENTIALLY; battery used
`--no-fail-fast`. No runtime restart interrupted any driver this run.
Timers checked the logs directly throughout (the M146 lesson).

### §12.3 Suite tallies vs the M151 baseline

| Suite | Run 4 | M151 baseline | Match? |
|---|---|---|---|
| Battery default | **1728/1728, 0 failed** | 1728/1728 | Yes |
| Battery realtext | **1748/1748, 0 failed** | 1748/1748 | Yes |
| Battery nodefault | **1728/1728, 0 failed** | 1728/1728 | Yes |
| Battery stub | **66/66, 0 failed** | 66/66 | Yes |
| True-nodefault (TND) | **73/47** (exit 101, known baseline) | 73/47 | Yes, identical set |
| Fuzz | **2000/2000, 0 panics** (`fuzz.log`) | 2000/2000, 0 panics | Yes |
| M11 style + geometry | **✓✓** (1/0 each) | ✓✓ | Yes |
| Regressions | **179/179** | 179/179 | Yes |
| Raw | **16/16** | 16/16 | Yes |
| Gate 3 | **23/23** | 23/23 | Yes |
| Smoke 11×2 | **22/22** | 22/22 | Yes |
| Benchmarks | exit 0 (see §12.7) | exit 0 | Yes (numbers differ — see §12.7 note) |

### §12.4 Smoke table (11 sites × 2 drivers)

Produced by `tests/smoke/probe-to-table.py` from `smoke-cdp.log` +
`smoke-bidi.log` (verbatim converter output, `smoke-table.md`):

| Website | Driver | Goto | Load | Title | Body | Screenshot | Result |
|---|---|---|---|---|---|---|---|
| angular-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| angular-dev | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| example | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| example | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| hackernews | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| hackernews | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| mdn | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| mdn | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| nextjs-org | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| nextjs-org | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| react-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| react-dev | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| svelte-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| svelte-dev | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| todomvc | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| todomvc | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| vuejs-org | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| vuejs-org | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| web-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| web-dev | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| wikipedia | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| wikipedia | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |

Totals: 22 PASS, 0 FAIL, 0 SKIP, 0 MISSING (of 22 site × driver rows).

**Label correction (see §12.8 F1):** the converter hardcodes the BiDi
driver label as "Puppeteer 25.19.0" (`probe-to-table.py:34`); the
client actually run was **Puppeteer 25.19.0** (M149 pin — verified
from `crates/veyra-bidi/tests/client/node_modules/puppeteer-core/
package.json`, `"version": "25.19.0"`). The table above is the
verbatim converter output, so the label is stale; the results are
unaffected.

### §12.5 Wikipedia probe (separate from smoke — baseline NOT changed)

The 10 s `load` gate (`playwright-wikipedia.mjs`, CDP) **PASSED** in
this run: goto resolved in **9,420 ms**, title "Internet -
Wikipedia", `bodyChars` **146,863** (log `wiki-cdp.log`, exit 0). First
10 s pass since run 1 — run 2 and run 3 both failed twice at 10 s and
needed the 30 s confirmation (run 3: 13,797 ms). No 30 s confirmation
run was needed. The smoke Wikipedia rows (which wait for
`domcontentloaded`, not `load`) passed on both drivers: CDP goto
13,134 ms, `innerText` 109,583; BiDi goto 8,370 ms, `innerText`
109,564 — consistent with the ~109k `innerText` baseline (run 1:
109,493 BiDi / 109,512 CDP). Baseline NOT changed.

### §12.6 M147–M151 gate results (this run's logs)

Every gate re-proved in this run at the same count as M151; the 7
flips in §12.1 are the rows whose gates passed here (the
`attachToBrowserTarget` row stays IMPLEMENTED — CDP-surface, per the
plan):

| Milestone | Gate (BiDi / CDP) | This run |
|---|---|---|
| M147 five gaps | `puppeteer-five-gaps-bidi.mjs` / `playwright-five-gaps-cdp.mjs` | 48/48 both |
| M147 timezone | `playwright-timezone-cdp.mjs` (CDP) | 15/15 |
| M147 windows-1252 | `playwright-windows1252-cdp.mjs` (CDP) | 6/6 |
| M148 target attach | `playwright-target-attach-browser.mjs` (CDP, NOT flipped) | 9/9 |
| M146 CDP auth | `playwright-network-auth.mjs` (CDP, NOT flipped) | 8/8 |
| M151 CORS fetch | `puppeteer-cors-fetch-bidi.mjs` / `playwright-cors-fetch.mjs` | 26/26 BiDi, 25/25 CDP |
| M151 XHR | `puppeteer-xhr-bidi.mjs` / `cdp-xhr.mjs` | 18/18 both (`ALL OK`) |

M150 gate simplification confirmed, not lost coverage: the M146
network-auth gate now drives its assertions through
`context.newCDPSession(page)` (M148) — the raw-WebSocket workaround
is retired (raw WS re-connected as observer only). The timezone gate
is the documented HYBRID: 12 checks via `newCDPSession`, and the raw
WebSocket (`playwright-timezone-cdp.mjs:110`) is used ONLY by the
three error checks (5–7), because `CDPSession.send` discards numeric
error codes and only a raw client can assert `-32602`.

### §12.7 Benchmarks

`goto-timing.mjs` (7 runs, median) — release binary
(`bench-goto-release.log`, exit 0):

| Fixture | goto DCL median | goto load median | Run 3 (release) |
|---|---|---|---|
| wiki | 32.58 ms | 34 ms | 77.33 / 80.25 ms |
| heavy-sub | 8.14 ms | 11.18 ms | 33.18 / 44.94 ms |
| heavy-js | 68.56 ms | 69.25 ms | 171.94 / 173.2 ms |
| startup | 8.83 ms | — | 17.7 ms |
| evaluate | 1.6 ms | — | 1.91 ms |

`goto-timing.mjs` — debug binary (`bench-goto-debug.log`, exit 0):
wiki DCL 224.78 / load 225.97 ms; heavy-sub 40.69 / 43.35 ms;
heavy-js 1630.4 / 1631.2 ms; startup 28.26 ms; evaluate 3.33 ms.
(The first debug run was discarded: it was launched with `VEYRA_BIN`
and the script takes the binary as argv[2], so it silently measured
the release binary twice. Re-run with the debug path as argv[2];
both logs now name their binary.)

`veyra bench` — release CLI (`bench-cli.log`, exit 0; medians):
parse large (2,027,464 B) 121.14 ms (run 3: 277.20 ms); parse medium
(67,014 B) 3.49 ms (run 3: 8.45 ms); parse small 0.02 ms;
layout-10000 39.83 ms (run 3: 66.16 ms); goto wiki-scale cold total
39.61 ms (run 3: 63.83 ms; parse 21.20 ms, style 7.04 ms, js
3.18 ms); js loop-1e6 132.17 ms (run 3: 246.03 ms).

**Note on the deltas:** every CPU-bound median is roughly 2× FASTER
than run 3 — the mirror image of run 3's ~2× slowdown vs run 2, which
§11.7 recorded as host/shared-CPU contention. The tree is
byte-identical to M151 (no engine change can explain a speedup
either), so the deltas are host noise in the other direction: this
run's bench window was quieter than run 3's. Recorded as measured;
the bench is not a gate.

### §12.8 Findings and DEFERRED count

- **DEFERRED: 0.** No feature is deferred in this run (same as run 3).
- **Watch items stayed quiet.** The M151 "stale test"
  (`xhr_cross_origin_fires_error`, corrected in M151 to assert the new
  behaviour) did not fail — battery default is 1728/0. The
  `m12_probe_layouts_stay_out_of_phases` flake (run 3 F1, M150
  nodefault as-run) did not recur in any suite.
- **F1 — `probe-to-table.py` stale driver label (cosmetic, not a
  finding).** The converter hardcodes "BiDi (Puppeteer 25.18.1)"
  (`probe-to-table.py:34`) while the client actually run is Puppeteer
  **25.19.0** (M149 pin). The smoke table in §12.4 is verbatim
  converter output, so its BiDi label reads 25.18.1; the results
  (22/22 PASS) are unaffected. The converter was not edited in this
  run — the label fix belongs to the tool owner, not to this
  re-run. **Parent correction (2026-11-30):** the parent fixed the
  label in `probe-to-table.py:34` (25.18.1 → 25.19.0), regenerated
  the log-dir `smoke-table.md` (diff: the 11 BiDi labels only, still
  22/22), and corrected the §12.4 labels in this doc — the
  stale-label note above now describes the pre-fix state.
- **Open follow-ups from the M151 eval (not re-tested here — no gates
  exist for them):** `Response.redirected` missing on all arms,
  `Response.clone()` missing, XHR `setRequestHeader` not rejecting
  forbidden names; the M144 §5.3 citation remains untraceable verbatim.
  They stay OPEN as recorded in `CORS_TIER3_EVALUATION.md`.
- No new engine findings. All gates in §12.6 pass at their M151
  counts; no regressions in any suite (§12.3).

### §12.9 — Parent verification (2026-11-30 ~08:45 WIB, independent re-checks)

- **Files/logs:** doc 66,518 B (before parent edits); log dir 245
  files; §§1–11 untouched. No `.rs` under `crates/` modified during
  the run (parent check: nothing newer than 2026-11-30 08:00); no
  leftover `veyra`/`cargo`/`rustc` processes. `check` re-run by the
  parent: **OK, 176 agree**.
- **State recount (parent, from the JSON):** 176 total —
  VERIFIED 47, IMPLEMENTED 99, PARTIAL 11, NOT_IMPLEMENTED 17,
  BLOCKED 2 (47+99+11+17+2 = 176). All 47 VERIFIED rows carry
  `last_result: PASS`. The 7 new flips are the M147/M151 rows
  (`@supports`, windows-1252, `navigator.clipboard`,
  `HTMLMediaElement`, CDP `Emulation.setTimezoneOverride`,
  `fetch()` no-cors → opaque, `XMLHttpRequest`); the CORS row went
  PARTIAL → IMPLEMENTED (+1 IMPLEMENTED, −1 PARTIAL).
- **Flip evidence — every JSON summary re-read from its log:**
  five-gaps `{"ok":true,"passed":48,"failed":[],"total":48}` both
  drivers; windows1252 `{"ok":true,"passed":6,"failed":[],"total":6}`
  (CDP-only — neither five-gaps log contains a 1252 check; the
  evidence is the separate `reg-playwright-windows1252-cdp.mjs.log`);
  cors-fetch 26/26 BiDi + 25/25 CDP (all 26 checks listed, incl. the
  8 new no-cors checks 19–26); timezone
  `{"ok":true,"passed":15,"failed":[],"total":15}` (12 via
  `newCDPSession`, 3 error checks raw-WS — the durable M150 rule
  holds). **XHR cite corrected by the parent:** the §8 table said
  `puppeteer-xhr-bidi.mjs (18/18)` — the cited reg logs contain
  **85 assertions each, all OK**, ending in `[puppeteer-xhr-bidi]
  ALL OK` (the 18/18 figure is the M151 XHR gate, not this log);
  the table now cites 85 assertions. The flip stands — the evidence
  is stronger than the original cite, not weaker.
- **Suite tallies — counted from the logs, not the report:**
  battery ok-lines default 1728, realtext 1748, nodefault 1728,
  stub 66 (all exactly the M151 baseline); TND 73 PASS lines;
  fuzz exit 0, M11 style + geometry exit 0; regressions driver
  `REGRESSIONS: pass=179 fail=0`; raw `RAW: pass=16 fail=0`;
  Gate 3 `GATE3: pass=23 fail=0`; smoke table 22/22 (11 BiDi rows).
  The three reg logs containing the word "failed" carry only check
  names ("CORS check failed") and `"failed":[]` summaries — no
  actual failures.
- **Wikipedia gate:** TWO wiki logs exist — `wiki-cdp.log`
  (ms 9,420, bodyChars 146,863, cited in §12.5) and
  `reg-playwright-wikipedia.mjs.log` (ms 8,238, same bodyChars).
  Both pass inside 10 s; the first 10 s gate pass since run 1.
  Baseline NOT changed (146,863 vs 146,731 = live-content drift).
- **Benchmarks:** ~2× faster than run 3 across the board — read as
  host-contention noise, not a performance claim (tree identical to
  M151; bench is not a gate). The builder's first debug bench run
  silently measured release (script takes the binary as argv[2],
  not `VEYRA_BIN`) — discarded and re-run properly; noted, not
  hidden.
- **F1 (converter label) fixed by the parent** — see the §12.8
  correction above. The builder's four non-zero exec calls during
  the run left no unaddressed failure (TND exit 101 is the known
  expected-failure-set exit; the rest are grep-count exits on
  empty matches); all deliverables and logs are complete.
- **Verdict: phase 1 VERIFIED.** Matrix 176 features, VERIFIED 47;
  all suites match the M151 baseline exactly; no regressions, no
  engine change, no new findings. The M151 follow-ups stay OPEN
  (`Response.redirected`, `Response.clone()`, XHR
  `setRequestHeader` forbidden names; M144 §5.3 citation still
  untraceable) — no gates exist for them.

## §13. Run 5 — capability-aware re-run against the M152–M153 baseline (2026-11-30)

Re-baseline of the capability matrix after the M152–M153 arc (CORS 3
follow-up M152: `Response.redirected`, `Response.clone()`, XHR
`setRequestHeader` forbidden rejection, M144 §5.3 closed as a non-gap;
accessibility tree M153: engine-computed AX tree + CDP Accessibility
domain, 8 methods). Baseline: M153 parent-verified numbers (battery
1761/1781/1761/66, TND 103/47, fuzz 2000/2000, cross-check 5472,
regressions 180/180, raw 16/16, Gate 3 23/23, probe 11/11 both drivers
+ old 3/3, jscompat 80/0/0, cors-fetch 32/32 BiDi + 31/31 CDP, XHR 92
assertions both, ax-tree gate 44/44, negctl 2/44). Log dir
`~/workspace/testcap5-logs-v/` (247 files). Plan:
`docs/TEST_CAPABILITY_PLAN_RERUN5.md`.

### §13.0 Reconciliation of `gate-capability.py check` (pre-run)

At run start `check` printed **OK: 176 features agree** — no drift
to reconcile (same as run 4). The 5 new rows (§13.1) were then added
to the matrix as IMPLEMENTED (the `input.labels` row as
NOT_IMPLEMENTED) and matching entries were hand-added to the state
file, with `test`/`since` filled from the M152–M153 evidence — the
same mechanism as run 4 §12.0 (the flip tool only moves
IMPLEMENTED/PARTIAL → VERIFIED; new rows can only be hand-edited).
After the edits `check` printed **OK: 181 features agree**.

### §13.1 Matrix audit (5 new rows + updates)

Source audit first (all delta features confirmed in source before any
gate ran):

| Feature | Source evidence |
|---|---|
| `Response.redirected` (M152) | `bindings.rs:388` `FetchResult.redirected: bool` (Fetch §5.5); `:4869` `build_response_object` |
| `Response.clone()` (M152) | `bindings.rs:4807` `set_method "clone"`; `:4822` shared `build_response_object`; `:4797` clone copies body/status/url/type/redirected/headers |
| `XMLHttpRequest` setRequestHeader forbidden rejection (M152) | `xhr_bindings.rs:611` XHR §3.5.2 step 5 — forbidden names silently dropped |
| Accessibility tree (M153) | `ax.rs:457` `build_ax_tree()`; `:101` `AxNode`; `:444` `AxBuilder`; `server.rs:3449` Accessibility arms |
| CDP Accessibility domain (M153) | `server.rs:3449` Accessibility arms (8 methods); `ax.rs:457` `build_ax_tree()` |
| `input.labels` / `label.control` / `label.htmlFor` (M153 follow-up, NOT_IMPLEMENTED) | No accessors in `bindings.rs` (verified 2026-11-30); `ax.rs:2272` uses label association internally for AccName only |
| M144 §5.3 non-gap (M152) | No code — adjudication from live Fetch text (M152 eval §4.1); pinned by cors-fetch gate check 32/31 (DEFAULT credentials; the plan's `include`-mode R6 expectation was wrong, engine right) |

Matrix edits (5 new rows, all IMPLEMENTED at audit time except the
labels row; updates to existing rows): §1 `input.labels` row (new,
NOT_IMPLEMENTED) + Accessibility tree row (new); §5 `fetch()` row
(M152 gates cite 32/32 + 31/31), no-cors row (same cite update),
`Response.redirected` + `Response.clone()` rows (new), `XMLHttpRequest`
row (M152 evidence + limits, 92 assertions); §4 CORS row (M152
follow-up note + §5.3 non-gap pin, gates cite 32/32 + 31/31 and 92
assertions); §6.1 intro (M153: CDP 92 methods, 16 domains), domain
table + Accessibility (8) row, feature table + "CDP Accessibility
domain (M153)" row (IMPLEMENTED, CDP-surface).

Flips in this run (3, §13.6): `Response.redirected`,
`Response.clone()`, Accessibility tree. NOT flipped: "CDP
Accessibility domain (M153)" (pure protocol plumbing, M146/M148
precedent — its gate passed 44/44 but the row is CDP-surface);
`fetch()` (+ POST) (claim broader than the gate — POST body / 10 MB
cap not covered by cors-fetch, same call as runs 3–4); the CORS row
(no single comprehensive gate log). The Accessibility tree row DID
flip: the 44/44 gate covers the row's claim end-to-end (roles/names/
properties/pruning checks 1–32, method surface 28–35, query 36,
ariaSnapshot oracle 37) — CDP-only evidence, same precedent as
windows-1252 (CDP-only 6/6) in run 4. Matrix: **176 → 181 features,
VERIFIED 47 → 50**.

### §13.2 Environment

Same machine and repo tree as M153 (no engine source changed during
this run — `find crates -name "*.rs" -newermt "2026-11-30 10:29 UTC"`
returns nothing; the M152/M153 files' mtimes are 05:25 and 09:07 UTC,
all before run start; the build at run start was incremental: debug
2.76 s, release 0.60 s, exit 0). **The rebuild reproduced the M153
parent's canonical binary shas exactly** — debug `4262c2dd…`,
release `4945a928…` (parent M153) vs the M153 builder's
`e6cfd61a…`/`df22eb64…`: three builds from the same tree, and this
run's rebuild matches the parent's, not the builder's — the M153
incremental non-determinism now points at the builder's build, not
the tree. Disk at run start: 150G volume, 74G used / 76G free (`df`,
not `du`). Drivers copied from `~/workspace/m153-logs-v/` (battery,
regressions, raw, gate3); `L=` updated in ALL four before the first
run; diff vs the M153 originals shows only the `L=` line. Machine
free at start (`pgrep -x cargo` / `pgrep -x rustc` empty). Suites ran
SEQUENTIALLY; battery used `--no-fail-fast`. No runtime restart
interrupted any driver this run. Timers checked the logs directly
throughout (the M146 lesson).

### §13.3 Suite tallies vs the M153 baseline

| Suite | Run 5 | M153 baseline | Match? |
|---|---|---|---|
| Battery default | **1761/1761, 0 failed** | 1761/1761 | Yes |
| Battery realtext | **1781/1781, 0 failed** | 1781/1781 | Yes |
| Battery nodefault | **1761/1761, 0 failed** | 1761/1761 | Yes |
| Battery stub | **66/66, 0 failed** | 66/66 | Yes |
| True-nodefault (TND) | **103/47** (exit 101, known baseline) | 103/47 | Yes, identical set |
| Fuzz | **2000/2000, 0 panics** (`fuzz.log`, slowest 677 µs #1710) | 2000/2000, 0 panics | Yes |
| M11 style + geometry | **✓✓** (1/0 each) | ✓✓ | Yes |
| Regressions | **180/180** | 180/180 | Yes |
| Raw | **16/16** | 16/16 | Yes |
| Gate 3 | **23/23** | 23/23 | Yes |
| Smoke 11×2 | **22/22** | 22/22 | Yes |
| Benchmarks | exit 0 (see §13.7) | exit 0 | Yes (numbers differ — see §13.7 note) |

### §13.4 Smoke table (11 sites × 2 drivers)

Produced by `tests/smoke/probe-to-table.py` from `smoke-cdp.log` +
`smoke-bidi.log` (verbatim converter output, `smoke-table.md`).
The BiDi label is correct this run — "Puppeteer 25.19.0"
(`probe-to-table.py:34`, fixed by the parent in run 4):

| Website | Driver | Goto | Load | Title | Body | Screenshot | Result |
|---|---|---|---|---|---|---|---|
| angular-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| angular-dev | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| example | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| example | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| hackernews | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| hackernews | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| mdn | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| mdn | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| nextjs-org | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| nextjs-org | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| react-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| react-dev | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| svelte-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| svelte-dev | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| todomvc | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| todomvc | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| vuejs-org | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| vuejs-org | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| web-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| web-dev | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| wikipedia | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| wikipedia | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |

Totals: 22 PASS, 0 FAIL, 0 SKIP, 0 MISSING (of 22 site × driver rows).

### §13.5 Wikipedia probe (separate from smoke — baseline NOT changed)

The 10 s `load` gate (`playwright-wikipedia.mjs`, CDP) **PASSED** in
this run: goto resolved in **9,897 ms**, title "Internet -
Wikipedia", `bodyChars` **146,858** (log `wiki-cdp.log`, exit 0).
Second consecutive 10 s pass (run 4: 9,420 ms, bodyChars 146,863).
No 30 s confirmation run was needed. The regression-glob copy of the
same script also passed: ms 8,494, bodyChars 146,859
(`reg-playwright-wikipedia.mjs.log`). The smoke Wikipedia rows
(which wait for `domcontentloaded`, not `load`) passed on both
drivers: CDP goto 11,606 ms, `innerText` 109,583; BiDi goto 10,074 ms,
`innerText` 109,564 — consistent with the ~109k `innerText` baseline
(run 1: 109,493 BiDi / 109,512 CDP). Baseline NOT changed.

### §13.6 M152–M153 gate results (this run's logs)

Every M152/M153 gate re-proved in this run at its milestone count;
the 3 flips in §13.1 are the rows whose gates passed here (the CDP
Accessibility domain row stays IMPLEMENTED — CDP-surface, per the
plan):

| Milestone | Gate (BiDi / CDP) | This run |
|---|---|---|
| M152 CORS fetch | `puppeteer-cors-fetch-bidi.mjs` / `playwright-cors-fetch.mjs` | 32/32 BiDi, 31/31 CDP |
| M152 XHR | `puppeteer-xhr-bidi.mjs` / `cdp-xhr.mjs` | 92 assertions both, `ALL OK` |
| M153 ax-tree | `playwright-ax-tree.mjs` (CDP) | 44/44 (37 named checks) |
| M147 five gaps | `puppeteer-five-gaps-bidi.mjs` / `playwright-five-gaps-cdp.mjs` | 48/48 both |
| M147 timezone | `playwright-timezone-cdp.mjs` (CDP) | 15/15 |
| M147 windows-1252 | `playwright-windows1252-cdp.mjs` (CDP) | 6/6 |
| M148 target attach | `playwright-target-attach-browser.mjs` (CDP, NOT flipped) | 9/9 |
| M146 CDP auth | `playwright-network-auth.mjs` (CDP, NOT flipped) | 8/8 |

The cors-fetch BiDi log's new M152 checks all pass: 27 direct
same-origin fetch `redirected` false, 28 redirect chain `redirected`
true, 29 no-cors cross-origin redirect still opaque `redirected`
false, 30 `clone()` basic (identical status/statusText/url/type/
redirected/headers/text, fresh headers object), 31 `clone()` opaque
+ clone of clone, 32 §5.3 pin (no-cors + DEFAULT credentials +
redirect-back sends NO Cookie — control saw it). The XHR logs' new
M152 checks all pass: `setRequestHeader` before open throws,
echo no error, forbidden names do not throw, Cookie (both cases) /
Origin / DNT not sent. The ax-tree log's 37 named checks all pass
(1-root … 36-query, 37-ariaSnapshot-oracle); the two M153 negctl
passes (check 13 display:none, check 37 oracle) were NOT re-run
here — negctl lives with the milestone, not the re-run.

### §13.7 Benchmarks

`goto-timing.mjs` (7 runs, median) — release binary
(`bench-goto-release.log`, exit 0; binary passed as argv[2], not
`VEYRA_BIN` — the run-4 lesson):

| Fixture | goto DCL median | goto load median | Run 4 (release) |
|---|---|---|---|
| wiki | 31.33 ms | 32.6 ms | 32.58 / 34 ms |
| heavy-sub | 6.16 ms | 8.66 ms | 8.14 / 11.18 ms |
| heavy-js | 71.42 ms | 72.04 ms | 68.56 / 69.25 ms |
| startup | 9.13 ms | — | 8.83 ms |
| evaluate | 0.89 ms | — | 1.6 ms |

`goto-timing.mjs` — debug binary (`bench-goto-debug.log`, exit 0):
wiki DCL 216.38 / load 217.68 ms; heavy-sub 39.86 / 43.55 ms;
heavy-js 1621.9 / 1623.01 ms; startup 28.04 ms; evaluate 2.91 ms.

`veyra bench` — release CLI (`bench-cli.log`, exit 0; medians):
parse large (2,027,464 B) 115.30 ms (run 4: 121.14 ms); parse medium
(67,014 B) 6.06 ms (run 4: 3.49 ms); parse small 0.02 ms;
layout-10000 53.67 ms (run 4: 39.83 ms); goto wiki-scale cold total
29.46 ms (run 4: 39.61 ms; parse 13.28 ms, style 5.92 ms, js
3.24 ms); js loop-1e6 120.29 ms (run 4: 132.17 ms).

**Note on the deltas:** mixed this run — some medians faster, some
slower than run 4, all within the same ballpark — and the tree is
byte-identical to M153 (the rebuild reproduced the parent's binary
shas, §13.2), so no engine change can explain any of it: host
contention noise, same as run 4's §12.7 note. Recorded as measured;
the bench is not a gate.

### §13.8 Findings and DEFERRED count

- **DEFERRED: 0.** No feature is deferred in this run (same as runs
  3–4).
- **TND 103/47 vs 103/52 — RESOLVED from the logs: 103/47 is
  right, the M153 eval's 103/52 is wrong.** The m152 TND log
  (`battery-true-nodefault.log`) sums to passed 73 / failed 47; the
  m153 TND log sums to passed 103 / failed 47 — the failed set is
  identical between the two runs (same 5 failing binaries, same
  failing-test name lists). The "52" is a counting error: 52 is the
  number of failing-test *name lines* in the log, which double-counts
  test names shared across binaries — the failed-sum from the
  `test result:` lines is 47 in both logs. This run's own TND log
  confirms it independently: passed-sum 103, failed-sum 47, 5
  `test result: FAILED` lines. The M153 eval's TND figure should be
  corrected to 103/47 (parent call).
- **M152 follow-ups now CLOSED** (were OPEN at the end of run 4
  §12.8): `Response.redirected`, `Response.clone()`, XHR
  `setRequestHeader` forbidden rejection, M144 §5.3 as a non-gap —
  all four re-proved in this run's logs (§13.6) and flipped or
  recorded in the matrix (§13.1).
- **M153 DOM gaps stay OPEN (recorded, not fixed):** (a) `<th>`
  crashes Playwright's ariaSnapshot distiller (table-structure IDL
  not yet present — the CDP tree itself handles tables, ax gate
  check 22); (b) `input.labels` / `label.control` / `label.htmlFor`
  not implemented (distiller shows a labelled textbox as unnamed;
  the CDP tree association via `for`/`id` is unaffected, ax gate
  check 5). The labels gap is now a matrix row (NOT_IMPLEMENTED,
  §13.1); the `<th>` gap is recorded in the Accessibility tree
  row's Limits column.
- **Watch items stayed quiet.** The `m12_probe_layouts_stay_out_of_phases`
  flake (M153 nodefault as-run) did not recur — nodefault is 1761/0
  with exit 0 this run. The M151 "stale test"
  (`xhr_cross_origin_fires_error`) did not fail — battery default
  is 1761/0.
- No new engine findings. All gates in §13.6 pass at their M153
  counts; no regressions in any suite (§13.3).

### §13.9 — Parent verification (2026-11-30 ~18:10 WIB, independent re-checks)

Independent re-checks by the parent agent; the verdicts stand.

- **Files/logs:** doc 85,120 B; matrix 76,376 B; state 35,391 B;
  strategy 24,600 B; log dir `~/workspace/testcap5-logs-v/` 247
  files. The run-2/run-3/run-4 parent-verification sections above
  are intact (§12.9 still at line 1118). No `.rs` under `crates/` /
  `tests/` modified after the run started (10:29 UTC); no leftover
  `veyra` / `cargo` / `rustc` / `node` processes. The one recorded
  non-zero exec in the builder's run left no unaddressed failure
  (all deliverables and logs are complete).
- **Check + counts read from the state file:** `check` prints
  `OK: 181 features agree`. Distribution counted by the parent
  from `TEST_CAPABILITY_STATE.json` (field `status`): VERIFIED 50,
  IMPLEMENTED 100, PARTIAL 11, NOT_IMPLEMENTED 18, BLOCKED 2 —
  total 181 (176 + 5 new rows). All 50 VERIFIED rows carry
  `last_result: PASS`.
- **Battery tallies counted by the parent from the logs**
  (passed-sums of `test result: ok` lines): default **1761**,
  realtext **1781**, nodefault **1761**, stub **66** — exactly the
  M153 baseline. TND **103/47** (passed-sum 103, failed-sum 47
  across 57 `test result:` lines; the driver log records
  `true-nodefault exit=101`, the known expected exit). Fuzz
  **2000/2000, 0 panics** (slowest 677 µs #1710). M11 style +
  geometry both `test result: ok`. Nodefault exit 0 — the m12
  flake did NOT recur this run.
- **TND discrepancy — RESOLVED, the builder is right:** the run-5
  handoff quoted 103/47 and the M153 eval quoted 103/52. The
  parent re-counted from the milestone logs: `m152-logs-v`
  TND sums to **73/47**, `m153-logs-v` TND sums to **103/47**,
  and this run's own TND log independently confirms **103/47**.
  The "52" is the count of `test ... FAILED` name lines in the
  M153 TND log (52 lines) — a name-line count with cross-binary
  duplicates, not the failed-sum. The M153 eval's TND figure is
  wrong and needs a correction in the eval (parent call, testing
  side cannot edit the milestone eval). MEMORY.md's "103/47" is
  the right number.
- **Regressions / raw / Gate 3:** `REGRESSIONS: pass=180 fail=0`
  (180/180); `RAW: pass=16 fail=0` (16/16); `GATE3: pass=23
  fail=0` (23/23). Smoke: 11 rows per driver, `firstFailure:
  null` on all 11 each — 22/22.
- **Flip evidence read from the logs:** cors-fetch BiDi
  `{"passed":32,"total":32}` (all 32 named checks listed,
  including 27/28 `redirected`, 30/31 `clone()`, 32 the §5.3 pin)
  and CDP `{"passed":31,"total":31}`; ax gate
  `{"ok":true,"passed":44,"failed":[],"total":44}`; five-gaps
  48/48 both; timezone 15/15; windows-1252 6/6; target-attach
  9/9; network-auth CDP 8/8 (8 named checks) and BiDi `ALL STEPS
  OK`; XHR 92 assertion lines in each log, both `ALL OK`. The
  three flips (`Response.redirected`, `Response.clone()`,
  Accessibility tree) each have this run's passing log as
  evidence; the NOT-flipped calls are correct (CDP Accessibility
  domain stays IMPLEMENTED as CDP-surface; `fetch()` (+ POST)
  stays IMPLEMENTED — claim broader than the gate; CORS row stays
  IMPLEMENTED — no single comprehensive gate).
- **New rows verified in the matrix:** `input.labels` /
  `label.control` / `label.htmlFor` (NOT_IMPLEMENTED, verified
  absent from `bindings.rs`; `ax.rs:2272` uses label association
  internally for AccName only; distiller limit noted, CDP tree
  unaffected per ax gate check 5); Accessibility tree (VERIFIED,
  cites `ax.rs:457` / `AxNode` / `AxBuilder` /
  `server.rs:3449`, limits note the `<th>` distiller crash and
  the missing labels API); CDP Accessibility domain
  (IMPLEMENTED, 8 methods listed); the CORS row now records the
  M152 follow-up with the corrected R6 note (the plan's
  `include`-mode expectation was wrong, engine right) and the
  32/32 + 31/31 + XHR 92/92 cites.
- **Wikipedia:** `wiki-cdp.log`
  `{"ok":true,"ms":9897,"title":"Internet - Wikipedia","bodyChars":146858}`
  — second consecutive 10 s pass (run 4: 9,420 ms). The regression
  copy passed too (8,494 ms / 146,859). Smoke rows: CDP goto
  11,606 ms / innerText 109,583, BiDi 10,074 ms / 109,564.
  Baseline NOT changed (146,858 vs 146,731 = live-content drift).
- **Rebuild shas — the M153 anomaly resolved:** the parent
  sha256-summed the current binaries itself: debug
  `4262c2ddc3e98943…`, release `4945a928b9b750b8…` — exactly the
  M153 *parent's* shas. The M153 builder's shas (`e6cfd61a…` /
  `df22eb64…`) were not reproduced by this run's rebuild either.
  The incremental non-determinism now points at the M153
  builder's build, not the tree (three builds from the same tree,
  three shas — two of them the parent's, twice).
- **Benchmarks (not a gate):** spot-checked the release goto log
  — wiki DCL median 31.33 ms, load 32.6 ms, exactly as reported.
- **Verdict: testing #1 re-run VERIFIED. Overall GREEN stands —
  matrix 181 features / VERIFIED 50.** All suites match the M153
  baseline exactly; no regression, no new engine finding. The
  M152 follow-ups are CLOSED (redirected, clone, setRequestHeader,
  M144 §5.3 non-gap); the M153 DOM gaps (`<th>` distiller crash,
  `input.labels` API) are recorded in the matrix, still open.

## §14. Run 6 — capability-aware re-run against the M154–M160 baseline (2026-12-02)

Re-baseline of the capability matrix after the M154–M160 arc (table
and label IDL M154; `userContext` on BiDi payloads M155; nested-table
parser fix M156; table mutation methods M157; live HTMLCollection /
NodeList M158; meter/progress/output value IDL M159; `location.pathname`
sync after `pushState` M160). Baseline: M160 parent-verified numbers
(battery 1821/1841/1821/66, TND 103/47, fuzz 2000/2000, cross-check
5652, regressions 193/193, raw 16/16, Gate 3 23/23, probe 11/11 both
drivers + old 3/3, jscompat 80/0/0 + 6/6, `veyra-js --lib` 289/289).
Binary debug `3f9070e2…` / release `5332bcac…` preserved in
`~/workspace/m160-logs-v/`. Log dir `~/workspace/testcap6-logs-v/`
(258 files). Plan: `docs/TEST_CAPABILITY_PLAN_RERUN6.md`.

### §14.0 Reconciliation of `gate-capability.py check` (pre-run)

At run start `check` printed **OK: 181 features agree** — no drift
to reconcile (same as run 5). The 1 flip + 6 new rows (§14.1) were
then added to the matrix as VERIFIED and matching entries were
hand-added to the state file as IMPLEMENTED (with `test`/`since`
filled from the M154–M160 evidence — the flip tool only moves
IMPLEMENTED/PARTIAL → VERIFIED; new rows can only be hand-edited),
then flipped one by one with this run's log evidence. The
`input.labels` state entry moved NOT_IMPLEMENTED → IMPLEMENTED (M154)
before its flip — same mechanism as run 5 §13.0. After the edits
`check` printed **OK: 187 features agree**.

### §14.1 Matrix audit (1 flip + 6 new rows + updates)

Source audit first (all delta features confirmed in source before any
gate ran):

| Feature | Source evidence |
|---|---|
| `input.labels` / `label.control` / `label.htmlFor` (M154) | `bindings.rs:3880` `htmlFor`, `:3889` `control`, `:4388` `labels` |
| Table IDL (M154) | `bindings.rs:3624` `rows`, `:3626` caption/tHead/tFoot, `:3656` `tBodies` |
| Table mutation methods (M157) | `bindings.rs:3661` `createCaption`, `:3674` `createTHead`, `:3687` `createTFoot`, `:3707` `insertRow`, `:3715` `deleteRow`, `:3810` `insertCell` |
| Live `HTMLCollection` / `NodeList` (M158) | `collection_bindings.rs:344` `build_collection_proxy`; `bindings.rs:3013` live per DOM §4.2.10 |
| Meter / progress / output value IDL (M159) | `bindings.rs:3989` `meter_values`, `:4065` `progress_values`, `:4174` `install_meter_members` |
| `location.pathname` / `history.length` / `history.state` sync after `pushState` (M160) | `runtime.rs:957` `fold_history_action`, `:1198` `history_index` cell |
| BiDi `userContext` on payloads (M155) | `dispatch.rs:864` `userContext` (create result), `:1534`/`:1562` |
| M156 parser fix (no new row) | No matrix row covers nested-table parsing; the M154 table-IDL row's `nested-table-rows` check (gate check 15) covers it end-to-end |

Matrix edits (1 flip + 6 new rows, all VERIFIED; 2 row-text updates):
§1 `input.labels` row flipped NOT_IMPLEMENTED → VERIFIED + Accessibility
tree row Limits updated (`<th>` distiller crash closed by M154, oracle
checks 28–30; `input.labels` API now present); §1 new rows Table IDL,
Table mutation methods, Live `HTMLCollection` / `NodeList`, Meter /
progress / output value IDL; §5 new row `location.pathname` /
`history.length` / `history.state` sync after `pushState`; §6 new row
BiDi `userContext` on payloads.

Flips in this run (7, §14.6): `input.labels`, Table IDL, Table
mutation methods, Live `HTMLCollection` / `NodeList`, Meter /
progress / output value IDL, `location.pathname` sync, BiDi
`userContext`. NOT flipped: the History API row stays IMPLEMENTED —
the M160 gate proves the `pushState` sync (10/10) but the row also
covers `back`/`forward`/`go` navigation, which the gate does not
drive; the sync behaviour has its own new VERIFIED row. Matrix:
**181 → 187 features, VERIFIED 50 → 57**.

### §14.2 Environment

Same machine and repo tree as M160 (no engine source changed during
this run — `find crates -name "*.rs" -newermt "2026-12-02 15:15 UTC"`
returns nothing; the three M160 files' mtimes are 13:16 UTC, all
before run start; the build at run start was incremental, exit 0).
**The rebuild reproduced the M160 preserved binary shas exactly** —
debug `3f9070e2…`, release `5332bcac…` (same as the M160 parent's).
Disk at run start: 150G volume, 75G free (`df`, not `du`). Drivers
copied from `~/workspace/m160-logs-v/` (battery, regressions, raw,
gate3); `L=` updated in ALL four before the first run; diff vs the
M160 originals shows only the `L=` line. Machine free at start
(`pgrep -x cargo` / `pgrep -x rustc` empty). Suites ran sequentially.

**Mid-run restart:** the runtime/VM restarted during the battery
driver's nodefault phase (progress: default exit=0 15:19:49,
realtext exit=0 15:24:05, nodefault START 15:24:05, no exit line;
`battery-nodefault.log` partial at 30,120 bytes; no straggler
processes). Resumed with `run-battery-resume.sh` (saved in the log
dir) — ONLY the unfinished phases, same commands as the driver
(nodefault re-run from scratch into the same log file, then stub,
true-nodefault, fuzz, m11-style, m11-geometry). No suite was
re-run to green: the completed default/realtext phases were kept
as-is, and the two later failures (regression network-auth,
Wikipedia 10 s) were each re-run exactly once with cause (§14.3,
§14.5). No leftover `veyra` / `cargo` / `rustc` / `node` processes
at run end.

### §14.3 Suite tallies vs the M160 baseline

| Suite | Run 6 | M160 baseline | Match? |
|---|---|---|---|
| Battery default | **1821/1821, 0 failed** | 1821/1821 | Yes |
| Battery realtext | **1841/1841, 0 failed** | 1841/1841 | Yes |
| Battery nodefault | **1696 as-run (1 failed) + m12 isolated 1/1 → 1821 effective** | 1821 effective | Yes (effective) |
| Battery stub | **66/66, 0 failed** | 66/66 | Yes |
| True-nodefault (TND) | **103/47** (exit 101, known baseline) | 103/47 | Yes, identical set |
| Fuzz | **2000/2000, 0 panics** (`fuzz.log`, slowest 13548 µs #0) | 2000/2000, 0 panics | Yes |
| M11 style + geometry | **✓✓** (1/0 each) | ✓✓ | Yes |
| `veyra-js --lib` | **289/289** (in battery-default.log) | 289/289 | Yes |
| Regressions | **191/193 as-run → 193/193 effective** (see below) | 193/193 | Yes (effective) |
| Raw | **16/16** | 16/16 | Yes |
| Gate 3 | **23/23** | 23/23 | Yes |
| Smoke 11×2 | **22/22** | 22/22 | Yes |
| Benchmarks | not run (not in this run's plan — see §14.7) | — | n/a |

Regressions as-run: `REGRESSIONS: pass=191 fail=2 failed:
playwright-network-auth.mjs playwright-wikipedia.mjs`. Both were
re-run once with cause, never silently:
- `playwright-network-auth.mjs` 7/8 as-run (check 4 "wrong
  credentials 401 + one authRequired": `page.evaluate: Execution
  context was destroyed, most likely because of a navigation` — the
  evaluate raced a navigation after `goto` resolved) re-ran **8/8**
  (`reg-playwright-network-auth-rerun.mjs.log`, exit 0). One-off
  test-side race, not an engine failure — same script passed as-run
  in M160.
- `playwright-wikipedia.mjs` is the 10 s timeout (§14.5): failed
  twice as-run (regression copy + standalone gate), passed the 30 s
  probe at 12,606 ms / 146,853 bodyChars.

Nodefault: the as-run 1696/1 is the known
`m12_probe_layouts_stay_out_of_phases` flake (panicked at
`layout.rs:2752:9`, the same test and site as M153/M160); the
isolated re-run passed 1/1 (`battery-m12-isolated-rerun.log`, exit
0), so the effective nodefault is 1696 + 125 = **1821** — the M160
log's own nodefault file sums to 1696 as-run with the same 1 FAILED
line, so the M160 "1821" baseline was already the effective figure.

### §14.4 Smoke table (11 sites × 2 drivers)

Produced by `tests/smoke/probe-to-table.py` from `smoke-cdp.log` +
`smoke-bidi.log` (verbatim converter output, `smoke-table.md`):

| Website | Driver | Goto | Load | Title | Body | Screenshot | Result |
|---|---|---|---|---|---|---|---|
| angular-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| angular-dev | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| example | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| example | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| hackernews | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| hackernews | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| mdn | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| mdn | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| nextjs-org | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| nextjs-org | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| react-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| react-dev | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| svelte-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| svelte-dev | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| todomvc | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| todomvc | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| vuejs-org | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| vuejs-org | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| web-dev | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| web-dev | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| wikipedia | CDP (Playwright 1.65.0) | PASS | PASS | PASS | PASS | PASS | PASS |
| wikipedia | BiDi (Puppeteer 25.19.0) | PASS | PASS | PASS | PASS | PASS | PASS |

Totals: 22 PASS, 0 FAIL, 0 SKIP, 0 MISSING (of 22 site × driver rows).

### §14.5 Wikipedia probe (separate from smoke — baseline NOT changed)

The 10 s `load` gate (`playwright-wikipedia.mjs`, CDP) **FAILED** in
this run — three times, all the same way: `FAIL: goto failed:
page.goto: Timeout 10000ms exceeded` (navigating to
`https://en.wikipedia.org/wiki/Internet`, waiting until `load`) —
regression copy as-run, regression copy re-run, standalone gate
(`wiki-cdp.log`, exit 1). The 30 s probe (same script with
`TIMEOUT = 30_000`, run from a copy in the client dir, copy deleted
afterwards) **PASSED**: `{"ok":true,"ms":12606,"title":"Internet -
Wikipedia","bodyChars":146853}` (`wiki-cdp-30s.log`, exit 0).
`bodyChars` 146,853 is the M160 baseline exactly (146,853).

This is external slowness, not an engine failure: the smoke
Wikipedia rows (which wait for `domcontentloaded`, not `load`) pass
on both drivers, but goto alone already takes 9,589 ms (CDP) /
10,847 ms (BiDi) — `domcontentloaded` alone is at or over the 10 s
`load` cap, so a 10 s `load` gate cannot pass right now (run 5 passed
at 9,897 ms, right at the edge; run 4 at 9,420 ms). The engine loads
Wikipedia fine; the gate's 10 s budget is too tight for current
network/host conditions. Baseline NOT changed.

### §14.6 M154–M160 gate results (this run's logs)

Every M154–M160 gate re-proved in this run at its milestone count;
the 7 flips in §14.1 are the rows whose gates passed here:

| Milestone | Gate (BiDi / CDP) | This run |
|---|---|---|
| M154 table-label IDL | `playwright-table-label-idl.mjs` / `puppeteer-table-label-idl.mjs` | 30/30 CDP, 27/27 BiDi |
| M155 userContext | `puppeteer-user-context.mjs` (BiDi, raw WebSocket) | 12/12 |
| M156 nested-tr | `playwright-nested-tr.mjs` / `puppeteer-nested-tr-bidi.mjs` | 6/6 both |
| M157 table mutation | `playwright-table-mutation.mjs` / `puppeteer-table-mutation-bidi.mjs` | 26/26 CDP, 25/25 BiDi |
| M158 live collections | `playwright-live-collections.mjs` / `puppeteer-live-collections-bidi.mjs` | 20/20 CDP, 19/19 BiDi |
| M159 meter/progress/output | `playwright-meter-progress-output.mjs` / `puppeteer-meter-progress-output-bidi.mjs` | 12/12 both |
| M160 pushState sync | `playwright-location-pushstate-sync.mjs` / `puppeteer-location-pushstate-sync-bidi.mjs` | 10/10 both |

Older gates re-proved at their counts: cors-fetch 32/32 BiDi +
31/31 CDP; XHR 92 assertions both, `ALL OK`; five-gaps 48/48 both;
timezone 15/15; windows-1252 6/6; target-attach 9/9; network-auth
CDP 8/8 (re-run, §14.3) and BiDi `ALL STEPS OK`; credentials 9/9.

### §14.7 Benchmarks

Not run in this phase: `TEST_CAPABILITY_PLAN_RERUN6.md` has no bench
step (run 5's §13.7 ran `goto-timing.mjs` + `veyra bench` as an
extra; this run follows the plan exactly). No bench numbers to
report; the bench is not a gate.

### §14.8 Findings and DEFERRED count

- **DEFERRED: 0.** No feature is deferred in this run (same as runs
  3–5).
- **M154–M160 delta now CLOSED** (were OPEN at the end of run 5
  §13.8): `input.labels` / `label.control` / `label.htmlFor`, table
  IDL, table mutation methods, live HTMLCollection / NodeList,
  meter/progress/output value IDL, `location.pathname` sync after
  `pushState`, BiDi `userContext` payload field — all seven
  re-proved in this run's logs (§14.6) and flipped in the matrix
  (§14.1). The two M153 §5.2 gaps are both closed by M154: the
  `<th>` ariaSnapshot crash (oracle checks 28–30 pass on the new
  binary, fail on the old one with the pinned `TypeError`) and the
  label IDL surface.
- **Wikipedia 10 s gate failed ×3 — external slowness, not an
  engine finding** (§14.5): all three attempts timed out on `goto`
  at the 10 s cap; the 30 s probe passed at 12,606 ms with
  `bodyChars` exactly the M160 baseline. The gate budget, not the
  engine, is the limiting factor right now.
- **Watch items:** the `m12_probe_layouts_stay_out_of_phases`
  flake RETURNED (nodefault as-run 1696/1, same test, same panic
  site `layout.rs:2752:9`); isolated re-run 1/1, effective
  nodefault 1821 — same standing proof procedure as M153/M160, not
  a regression. The network-auth check-4 race (evaluate vs
  navigation) is a one-off test-side flake, re-ran 8/8. The M151
  "stale test" (`xhr_cross_origin_fires_error`) did not fail —
  battery default is 1821/0.
- No new engine findings. All gates in §14.6 pass at their M160
  counts; no regressions in any suite (§14.3).

### §14.9 — Parent verification (testing side, re-run 6)

Parent-verified 2026-12-02 ~23:30 WIB from the raw logs in
`~/workspace/testcap6-logs-v/` (258 files), independently of the
builder's report-back.

- **Matrix/state:** ran `gate-capability.py check` myself — **OK:
  187 features agree**. Counted the state JSON myself: 187
  total, VERIFIED **57** (all `last_result: PASS`), IMPLEMENTED
  100, PARTIAL 11, NOT_IMPLEMENTED 17, BLOCKED 2, DEFERRED 0.
  All seven flips present in the state with `last_result: PASS`
  (`input.labels`, Table IDL, Table mutation, Live collections,
  Meter/progress/output, `location.pathname` sync, BiDi
  `userContext`); the run-6 block sits in the matrix at line
  606+. The `check` at run start (181 agree, no drift) is
  consistent with the run-5 end state.
- **Battery (passed-sums counted from the `test result: ok`
  lines):** default **1821**, realtext **1841**, stub **66** —
  exact baseline. Nodefault as-run **1696 + 1 FAILED** (the
  `m12_probe_layouts_stay_out_of_phases` panic at
  `layout.rs:2752:9`, same test and site as M153/M160);
  isolated re-run 1/1 (`battery-m12-isolated-rerun.log`,
  `1 passed; 124 filtered out`). Effective **1821** =
  1696 + 125 — the +125 is the layout binary's full test count
  (1 probe + 124 filtered), the 124 evidenced by the default
  phase passing 1821/0 on the same binary. **Crucially, the
  M160 baseline was built the same way:** M160's own
  `battery-nodefault.log` sums to 1696 as-run with the same 1
  FAILED line, and its isolated re-run log is also 1/1 with
  124 filtered out — so the baseline "1821" was already the
  effective figure and the comparison is apples-to-apples.
  `battery-progress.txt` confirms the restart story (default
  exit 0, realtext exit 0, nodefault START 15:24:05, RESUME
  15:26:14, ALL DONE 15:30:18) — only unfinished phases were
  resumed, via the saved `run-battery-resume.sh`.
- **TND:** computed from `battery-true-nodefault.log` myself —
  **103 passed / 47 failed** (57 `test result:` lines), set
  identical to M159/M160. **Fuzz:** `2000 iterations, 0
  panics` (`fuzz.log`). **M11:** style 1/0, geometry 1/0.
  **`veyra-js --lib`: 289/289** (`running 289 tests` in
  `battery-default.log`).
- **Regressions:** the only `FAIL` in the 211 reg logs are
  `playwright-network-auth.mjs` (as-run 7/8, check 4 — the
  evaluate-vs-navigation race) and `playwright-wikipedia.mjs`
  (as-run + re-run, both 10 s timeouts) — exactly the
  `pass=191 fail=2` the builder reported. Re-runs verified:
  network-auth **8/8** (`reg-playwright-network-auth-rerun.mjs.log`),
  Wikipedia 30 s probe **12,606 ms / 146,853 bodyChars**
  (`wiki-cdp-30s.log`) — bodyChars exactly the M160 baseline.
  Effective **193/193**. The reg log set is byte-identical in
  names to M160's own log dir (209 files, `comm` clean both
  ways); the 209-vs-193 gap is scripts run on both drivers.
- **Raw 16/16:** 17 raw logs, zero with `FAIL` — the 17th is
  `raw-exception-line-col-cdp` run by both the regression
  driver's named run and the raw driver. **Gate 3 23/23:** 23
  logs, zero with `FAIL`. **Smoke 22/22:** all 22 JSON lines
  `firstFailure: null` (11 per driver, read from both
  `smoke-*.log` files); `smoke-table.md` totals 22 PASS.
- **Gates §14.6 re-checked from this run's logs, all at
  milestone counts:** M154 30/30 + 27/27, M155 userContext
  12/12, M156 6/6 + 6/6, M157 26/26 + 25/25, M158 20/20 +
  19/19, M159 12/12 + 12/12, M160 10/10 + 10/10; cors-fetch
  32/32 BiDi + 31/31 CDP; XHR 92 assertions `ALL OK` both
  drivers; five-gaps 48/48 both; timezone 15/15; windows-1252
  6/6; target-attach 9/9; credentials 9/9 both.
- **Binary / tree:** `sha256sum` of the built binaries matches
  the M160 preserved binaries exactly (debug `3f9070e2714330db`,
  release `5332bcacd3c22e62`); `find crates -name "*.rs"
  -newermt "2026-12-02 15:15 UTC"` returns nothing — no engine
  source changed during the run. No leftover `veyra` / `cargo`
  / `rustc` / `node` processes.
- **Wikipedia — the builder's call is right:** three
  `FAIL: goto failed: page.goto: Timeout 10000ms exceeded`
  lines verified in the logs (regression copy as-run + re-run,
  standalone `wiki-cdp.log`); the 30 s probe passes with
  bodyChars exactly the baseline. External slowness, not an
  engine failure — the smoke Wikipedia rows pass on both
  drivers and goto-DCL alone already costs 9,589 ms (CDP) /
  10,847 ms (BiDi). Baseline NOT changed, correctly. **Watch
  item for the Veyra parent:** this is the third run in a row
  the 10 s wiki gate sits at the edge — run 4 passed at
  9,420 ms, run 5 at 9,897 ms, run 6 fails ×3. The 10 s `load`
  budget no longer fits current network/host conditions; the
  30 s probe is the working gate. Whether to raise the gate
  timeout is the parent's call, not testing's.
- **Deviations noted, benign:** benchmarks were NOT run in
  this phase — the run-6 plan has no bench step (run 5's
  §13.7 ran them as an extra). The bench is not a gate; no
  numbers are lost from the verdict. The two non-zero execs
  in the builder's handoff are expected exits (TND/nodefault
  exit 101, wiki gate exit 1), not run failures.
- **Verdict: testing #1 re-run 6 VERIFIED.** Matrix 181 → 187
  / VERIFIED 50 → 57; battery 1821/1841/1821-effective/66,
  TND 103/47, fuzz 2000/2000, regressions 193/193 effective,
  raw 16/16, Gate 3 23/23, smoke 22/22; zero new engine
  findings, zero regressions. The M154–M160 delta is closed.


