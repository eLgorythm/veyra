# M143 EVALUATION — CORS Tier 2 gap: the 16th gate check (worker cross-origin module import deny)

## §0. Summary

M142 closed the M137 deviation with 15 gate checks — but §7.3 recorded one
open gap: worker inclusion was proven by an ENGINE TEST only
(`module_worker_import_uses_default_same_origin_mode`), not by a gate check.
El ordered the Tier 2 gap finished first ("selesaikan gap CORS Tier 2 dulu",
2026-11-25 19:21 WIB). This milestone is the gap: check 16 — worker
cross-origin module import deny — added to BOTH cross-origin-modules gate
scripts (BiDi + CDP twins, identical). GATE-ONLY: no engine change, no new
fixture server, no new tests. Fixed tree: **16/16 both**. Negctl (preserved
M141 binary): **11/16 both, failing exactly {9,10,11,14,16}** — check 16
fails on the old tree with the worker import LOADING (`{"ok":true,
"value":"noacao-ok"}`), exactly as designed.

## §1. Problem and evidence

### §1.1 What the engine test proves — and what it does not

`module_worker_import_uses_default_same_origin_mode` (`veyra-js/src/runtime.rs`,
M142) constructs a REAL worker runtime via `BoaRuntime::new_worker(&shared)`
with the shared `SharedDocState`, installs a recording hook, evaluates a
module importing `./lib.js`, and asserts the hook was called with mode
`SameOrigin` and the import value round-trips. It proves the worker's loader
goes through the shared seam with the default mode. It does NOT prove the
engine-side CORS closure over real HTTP for a worker import: no HTTP server,
no redirect hops, no real `Access-Control-Allow-Origin` headers, no protocol
round-trip. The server-path identity of the hook is established by M120
(workers share the hook through `SharedDocState`) and M141 (worker realms
over BiDi) — but the END-TO-END denial over the wire, in a real worker,
through a real driver, was unproven. That was the gap; this milestone
closes it.

### §1.2 Audit findings (builder, confirmed against the parent's M143 audit)

- Page-level workers are CLASSIC scripts: `create_worker`
  (`crates/veyra-engine-api/src/lib.rs:3260`) fetches the worker script with
  `module_credentials: None` and runs `worker.eval(&source, url)` — the
  `Worker` constructor (`worker_bindings.rs:695`) takes ONLY a URL (length 1);
  a second `{type: 'module'}` argument is IGNORED, there is no module-worker
  constructor. A worker's own module imports go through the module hook,
  which carries the mode (M142 comment at `lib.rs:3290`).
- A classic script's dynamic `import()` has no importing module, so its mode
  is the default `same-origin` (`Referrer::Script`, no map lookup — M142
  `mode_for_referrer`, `loader.rs:232`).
- Observation pattern exists (M120/M141): a worker `postMessage`s JSON back
  to the page; the page stores it in a global; the gate polls the global via
  `evaluate`.

## §2. Design — check 16

ONE new check, added to BOTH gate scripts (the twins stay identical — the
M142 pattern):

- Fixture (main server, same-origin): `/w16.js`, a CLASSIC worker script:
  `self.onmessage = async (e) => { try { const m = await import(e.data); self.postMessage({ok:true, value:m.v}); } catch (err) { self.postMessage({ok:false, name:err.name, message:err.message}); } };`
  The URL to import arrives via `postMessage` so the fixture stays static
  (the M120 worker pattern).
- Page code: `const w = new Worker('/w16.js'); w.onmessage = (e) => { window.__w16 = e.data; }; w.postMessage(X + '/noacao.js');` then poll
  `window.__w16` (up to 10 s, the gate's usual budget).
- Assertion: `__w16.ok === false`, `__w16.name === 'TypeError'`,
  `__w16.message` contains `CORS check failed` (the M142 hook error text,
  verbatim through the loader's `TypeError` wrap — the same message check 14
  already asserts for the deny side).
- No allow-side worker check (the allow path is already pinned by checks
  1–8); no `use-credentials` worker variant (the worker's dynamic import
  always uses the default `same-origin` mode — that IS the point: the worker
  cannot smuggle a different mode in). No engine change.

## §3. Implementation

### §3.1 Gate change

1. Added `/w16.js` to the MAIN server fixture in both gate scripts, plus a
   `/worker` page serving `page4Html`.
2. Added check 16 to both scripts (same name, same assertion, same poll
   budget). Header comments updated: total 15 → 16, negctl expectation
   11/16 failing {9,10,11,14,16}.
3. The twins were diffed after the edit: the ONLY differences are the
   pre-existing driver-specific parts (header twin note, puppeteer vs
   playwright-core import, `[xorigin-bidi]` vs `[xorigin-cdp]` tag,
   `bidi` vs `devtools` server args, ws-URL vs port connection setup).
   Check 16 is byte-identical in both.
4. Regression count UNCHANGED (the checks live inside the existing gate
   scripts, already in the globs) — verified: the regressions driver
   reports 173 scripts (see §6).

### §3.2 Minimal repro FIRST (plan §3.2 — the deny was proven before the gate was written)

Scratch script `crates/veyra-bidi/tests/client/repro-w16-bidi.mjs`
(kept in the client dir for the parent's re-run; it does NOT match the
`puppeteer-*.mjs` regression glob): same-origin page + classic worker
script; the worker dynamic-imports the x-origin no-ACAO module and reports
back via postMessage. Run on the FIXED tree (binary verified byte-identical
to the parent's M142 fixed binary before the run):

```
{"w16":{"message":"CORS check failed: response has no Access-Control-Allow-Origin header","name":"TypeError","ok":false},"workers":1}
REPRO: DENY observed (fixed-tree behavior)
```

Deny observed on the FIRST run, with the exact M142 hook message verbatim
and the worker realm alive (`workers: 1`). No §3.2(b) engine diagnosis was
needed — the mechanism was already in place from M142, as expected.
Log: `~/workspace/m143-logs/repro-w16-bidi.log` (exit 0).

## §4. Gates

- `puppeteer-cross-origin-modules-bidi.mjs`: 15 → **16 checks**, **16/16**
  on the fixed tree (log `gate-bidi.log`, exit 0).
- `playwright-cross-origin-modules.mjs`: 15 → **16 checks**, **16/16**
  on the fixed tree (log `gate-cdp.log`, exit 0).
- Negctl (preserved M141 binary `~/workspace/m142-logs/negctl-bin/veyra-debug`,
  M142 swap-restore pattern; M143 binary preserved at
  `~/workspace/m143-logs/fixed-bin/veyra-debug`, restored byte-identical
  after — `cmp` clean, twice): **11/16 both**, failing exactly
  {9,10,11,14,16}. Check 16's failure detail on the old tree is exactly as
  designed: `window.__w16={"ok":true,"value":"noacao-ok"}` — the worker
  import LOADED (no CORS at all). Both negctl logs read in full; every other
  check's verdict matches the M142 negctl set. Logs: `negctl-bidi.log`,
  `negctl-cdp.log` (exit 1, expected).
- No other gate script changes. No new fixture server.

## §5. Deviations and follow-ups

- None new. No engine change was needed and none was made. The M144 queue
  (plan §1.3) stays queued: entry both-bad error ordering, `Origin: null`
  post-cross-origin-hop (shared with `fetch()`), Fetch §4.5 steps 9–10
  credentialed-redirect block (shared with `fetch()`), M68 auth retry
  carrying the module credentials mode, inline-module mode-map key
  collision, and a gate pin that the anonymous entry's fetch sends `Origin`.
- The M142 §7.3 follow-up is CLOSED by this milestone: worker inclusion is
  now proven by a gate check end to end over the wire, on both drivers.

## §6. Tallies (builder)

- Builds debug + release exit 0; warnings = exactly the 3 pre-existing
  (`bindings.rs:921`, `:942`, `observer.rs:215`).
- Fixed-tree gates: **16/16 both**. Negctl: **11/16 both**, failing exactly
  {9,10,11,14,16}.
- Battery: default **1687/0**, realtext **1707/0 effective** (1706/1 as-run —
  `timings_recorded_for_simple_page` FAILED with `assertion failed:
  t.images_total < idle` at `goto_timings.rs:68:5`, a <1 ms wall-clock
  assertion on an empty batch-2 call tripped under battery load; isolated
  re-run 1/1 PASS, log `isolated-timings-simple-page.log`; M143 changed
  zero engine code — only two `.mjs` gate scripts — so a real regression
  from this milestone is impossible), nodefault **1687/0**, stub **66/0**,
  true-nodefault **73/47** (exit 101, expected; failure set diffed —
  IDENTICAL to M142, 47/47 same names), fuzz **2000/2000** (slowest 30,741
  µs #0), M11 style ✓ + geometry ✓, cross-check **5220/47**. Delta vs
  M142: **+0/+0/+0/+0** (gate-only, as expected).
- Regressions: **173/173, fail=0** — a clean full pass (Wikipedia passed
  this run). NOTE: the first regressions attempt was killed at 30/173 by a
  service restart (the wait loop got SIGTERM; launcher pid gone, no node,
  no veyra); per the standing rule the partial run was discarded (logs
  deleted) and regressions were re-run from scratch. Count unchanged at
  173, as §3.1 predicted.
- Raw: **16/16**. Gate 3: **23/23**.
- Probes (counted from the builder's own regressions logs, not re-run
  separately): modern probe **11/11 both** (11 × `firstFailure: null` per
  driver, no non-null). Old probe **3/3 as-run** (no Wikipedia flake this
  run — consistent with regressions 173/173).
- jscompat: **78/0/0 both**.

## §7. Parent verification

### §7.1 Independent re-runs (parent, own drivers, 2026-11-25/26)

Verification stalled overnight after the parent's own regressions run
(173/173, finished 2026-11-25 21:23 WIB); the remaining suites were run
the next morning 2026-11-26 ~06:40–06:47 WIB with the parent's own
drivers in `~/workspace/m143-logs-v/`, on the same debug binary already
used for battery + regressions. No source changes — M143 is gate-only
(only two `.mjs` gate scripts changed, zero engine code), so a real
regression from this milestone is impossible by construction; the suites
are the tripwire, not the proof.

- Fixed-tree gates: **16/16 BiDi + 16/16 CDP** (`gate-bidi.log`,
  `gate-cdp.log`).
- Negative control (preserved M141 binary): **11/16 both**, failing
  exactly {9,10,11,14,16}. Check 16 fails on the old tree exactly as
  designed: `window.__w16={"ok":true,"value":"noacao-ok"}` — the worker
  import LOADED (no CORS at all). Every other check's verdict matches
  the M142 negctl set. Logs read in full.
- Battery: **1687/1707/1687/66**, TND 73/47 (failure set diffed —
  IDENTICAL to M142), fuzz **2000/2000**, M11 ✓✓, cross-check
  **5220/47**. The parent's own battery realtext run was clean 1707/0 —
  the builder's as-run 1706/1 (`timings_recorded_for_simple_page`, a
  <1 ms wall-clock assertion) did not recur; the isolated 1/1 re-run
  stands.
- Regressions: **173/173, fail=0** (parent's own driver run).
- Raw: **16/16**. Gate 3: **23/23**. jscompat: **78/0/0 BiDi + 78/0/0
  CDP**. Probes (from the parent regressions run): modern **11/11
  `firstFailure: null`** both drivers; old probe **3/3 null**.
- Delta vs M142: **+0 everywhere**, as expected for a gate-only
  milestone. Every parent tally is identical to the builder's.

### §7.2 Verdict

**M143 DONE & verified.** The M142 §7.3 follow-up is CLOSED: worker
inclusion in a cross-origin module import deny is now proven by a gate
check end to end over the wire, on both drivers. No engine files were
touched by the verification runs (test runs only, logs written to
`~/workspace/m143-logs-v/`); no cargo/rustc process was left running.

## §8. Logs

- Builder logs: `~/workspace/m143-logs/`
  - `build-debug.log`, `build-release.log` (exit 0, 3 pre-existing warnings)
  - `repro-w16-bidi.log` (§3.2 minimal repro, exit 0, deny observed)
  - `gate-bidi.log`, `gate-cdp.log` (fixed tree 16/16 both)
  - `negctl-bidi.log`, `negctl-cdp.log` (M141 binary 11/16 both, failing {9,10,11,14,16})
  - `fixed-bin/veyra-debug` (preserved M143 fixed binary)
  - `run-battery.sh`, `run-regressions.sh`, `run-raw.sh`, `run-gate3.sh`
    (copied from `~/workspace/m142-logs-v/`, `L=` updated in EVERY one,
    diff vs the parent's drivers = ONLY the `L=` line in all four)
  - `battery-*.log`, `fuzz.log` (battery: default 1687/0, realtext 1707/0
    effective, nodefault 1687/0, stub 66/0, TND 73/47, fuzz 2000/2000,
    M11 ✓✓, cross-check 5220/47)
  - `isolated-timings-simple-page.log` (realtext flake isolated re-run 1/1 PASS)
  - `regressions-driver.log` (173/173, fail=0 — second full run; the
    first attempt died at 30/173 in a service restart and was discarded)
  - `reg-*.log` (173 regression logs), `raw-driver.log` (16/16),
    `gate3-driver.log` (23/23), `jscompat-bidi.log`, `jscompat-cdp.log`
    (78/0/0 both)
- Scratch repro script (kept for the parent's re-run, not a gate, not in
  any regression glob):
  `crates/veyra-bidi/tests/client/repro-w16-bidi.mjs`
