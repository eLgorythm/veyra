# JavaScript Standard Compatibility — Results

Testing #3 (last of the three testings). Plan: `docs/JAVASCRIPT_COMPAT_PLAN.md`.
Spec (El 2026-11-22): `~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/javascript-compat-spec-2026-11-22.md`.
Re-run 3 (2026-11-29): plan `docs/JAVASCRIPT_COMPAT_PLAN_RERUN.md` —
the previous baseline (78/0/0 per path, 6/6 cross-path).
Re-run 4 (2026-11-30): plan `docs/JAVASCRIPT_COMPAT_PLAN_RERUN2.md` —
the previous baseline (80/0/0 per path, 6/6 cross-path).
Re-run 5 (2026-11-30): plan `docs/JAVASCRIPT_COMPAT_PLAN_RERUN3.md` —
the previous baseline (80/0/0 per path, 6/6 cross-path).
Re-run 6 (2026-12-02): plan `docs/JAVASCRIPT_COMPAT_PLAN_RERUN4.md` —
the headline + §J below are the RE-RUN 6 results; run-5 numbers are
kept visible as the previous baseline wherever a row changed.

- **Date:** 2026-12-02 (~23:42–23:46 WIB).
- **Builds:** debug + release, `cargo build --offline`, exit 0 (`jscompat5-logs-v/build-debug.log`, `build-release.log`; incremental, ~7.5 s / ~1.9 s). All test runs used the **debug** binary. Binary shas reproduce the M160 parent's (`3f9070e2…` / `5332bcac…`, sixth consecutive reproduction of a milestone binary).
- **Method:** audit-first (probe of the live runtime + source grep), then fixture-driven checks. Every check reads a DOM marker back from inside Veyra's runtime — never the automation client's Node runtime. No mocks, no engine changes. Local fixtures only (`tests/jscompat-fixtures/`, served from a loopback HTTP server); no live-network dependency, no idle gaps, no `SendRequest` retries were needed on any run. G2 was re-probed at 0 ms FIRST (`jscompat-diag-both8.mjs` at `BOTH7_SLEEP_MS=0`, twice, exit 0 both); the cross-path check runs at 0 ms after goto (300 ms workaround removed in run 3, M127). No new checks added this run (M154–M160 items are NOT jscompat rows — covered by gates in testing #1, phase 1 §14.6, and the matrix; see §I reconciliation). Per-check PASS lines go to stderr (`.err` files); the summary JSON goes to stdout (`.log` files).
- **Scripts:**
  - `crates/veyra-bidi/tests/client/jscompat-bidi.mjs` — Puppeteer-core 25.19.0 (M149 pin) over BiDi against `veyra bidi`.
  - `crates/veyra-devtools/tests/client/jscompat-cdp.mjs` — Playwright-core 1.65.0 over CDP against `veyra devtools` (mirror of the BiDi script; navigates via Playwright's own page, per the M122 hang watch item).
  - `crates/veyra-bidi/tests/client/jscompat-both.mjs` — cross-path proof on one `veyra both` process (raw CDP reads BiDi-driven DOM and vice versa). 300 ms G2 workaround REMOVED in run 3 (M127).
  - Diagnostics (run 2): `jscompat-probe.mjs`, `jscompat-diag.mjs`, `jscompat-diag2.mjs`, `jscompat-diag3.mjs`, `jscompat-diag-bidi-focus.mjs`, `jscompat-diag-cdp-kbd.mjs`, `jscompat-diag-cdp-kbd2.mjs`, `jscompat-diag-both2.mjs` … `jscompat-diag-both8.mjs`.
  - Diagnostics (re-run 3): `jscompat-diag-both8.mjs` re-run at
    `BOTH7_SLEEP_MS=0` (twice — logs `jscompat2-diag-g2-0ms.log`,
    `jscompat2-diag-g2-0ms-rerun.log`) + `jscompat-diag3.mjs` re-run
    for notes N1/N2 (log `jscompat2-diag3.log`).
  - Diagnostics (re-run 4): `jscompat-diag-both8.mjs` re-run at
    `BOTH7_SLEEP_MS=0` (twice — logs `jscompat3-diag-g2-0ms.log`,
    `jscompat3-diag-g2-0ms-rerun.log`) + `jscompat-diag3.mjs` re-run
    for notes N1/N2 (log `jscompat3-diag3.log`).
  - Diagnostics (re-run 5): `jscompat-diag-both8.mjs` re-run at
    `BOTH7_SLEEP_MS=0` (twice — logs `jscompat4-diag-g2-0ms.log`,
    `jscompat4-diag-g2-0ms-rerun.log`) + `jscompat-diag3.mjs` re-run
    for notes N1/N2 (log `jscompat4-diag3.log`).
  - Diagnostics (re-run 6): `jscompat-diag-both8.mjs` re-run at
    `BOTH7_SLEEP_MS=0` (twice — logs `jscompat5-diag-g2-0ms.log`,
    `jscompat5-diag-g2-0ms-rerun.log`) + `jscompat-diag3.mjs` re-run
    for notes N1/N2 (log `jscompat5-diag3.log`).
- **Logs:** `~/workspace/jscompat5-logs-v/` (12 files: the 8 plan files
  plus the 4 `.err` files holding the per-check PASS lines).

## Headline

| Path | Passed | Failed | Deferred | Run 5 (2026-11-30) |
|---|---|---|---|---|
| Puppeteer BiDi (`jscompat-bidi.log`) | 80 | 0 | 0 | 80 / 0 / 0 |
| Playwright CDP (`jscompat-cdp.log`) | 80 | 0 | 0 | 80 / 0 / 0 |
| Cross-path `veyra both` (`jscompat-both.log`) | 6 | 0 | 0 | 6 / 0 / 0 |

**The two paths agree exactly.** All 4 run-2 failures (F1–F4) and the
G2 race are CLOSED; all 8 run-2 deferred items now pass. No
path-specific JS-compat gap was found. Overall verdict: **GREEN** —
every check passes identically on both automation paths; the only
remaining items are the documented behavior notes N1–N3 (see §J).

**Count reconciliation (80 → 78 rows, run 3):** the scripts evolved with the
M129–M140 gates, so the row count shifted, not the coverage. The
(C) "absent (DEFERRED evidence)" PASS row + 4 deferred entries
collapsed into 1 combined PASS check (`classList`/`outerHTML`/
`XMLSerializer`/`firstElementChild` in one probe, −4 rows); the (F)
"navigator: maxTouchPoints only" PASS row merged into the
userAgent+platform PASS check (−1); the (F) fetch cross-origin row
split into two CORS checks (+1); 2 new checks added (userAgentData,
outerHTML setter, M139; +2). 80 − 4 − 1 + 1 + 2 = 78. Every run-2 row
maps to a run-3 row — nothing was silently dropped (full name diff
in the parent's verification, § "Parent verification (re-run 3)").

**Count reconciliation (78 → 80 checks, run 4):** 2 new (F) checks
added, both for M151 CORS Tier 3 — fetch `no-cors` cross-origin
resolves opaque, and fetch `no-cors` same-origin resolves basic
with body + headers intact (+2). No other row changed, merged, or
split. 78 + 2 = 80. Per-section check counts (both logs, identical):
A 11, B 10, C 4, D 11, E 12, F 24, G 8 = 80. The §I table has 91
rows vs 80 checks — the same 11-row gap as run 3, fully accounted
for (6 cross-path G rows live in `jscompat-both.log`, the 4 C rows
share 1 combined check, the 3 navigator F rows share 2 checks).

**Count reconciliation (80 → 80 checks, run 5):** no change. No new
rows, no merges, no splits — the M152 items (`Response.redirected`,
`Response.clone()`, XHR `setRequestHeader` forbidden rejection) and
the M153 Accessibility tree are covered by the cors-fetch gate
(32/32 BiDi + 31/31 CDP) and the CDP ax gate (44/44) in testings
#1/#2, not by this suite. 80 = 80. Per-section check counts (both
`.err` files, identical): A 11, B 10, C 4, D 11, E 12, F 24, G 8 =
80. The §I table still has 91 rows vs 80 checks — the same 11-row
gap as run 4.

**Count reconciliation (80 → 80 checks, run 6):** no change. No new
rows, no merges, no splits — the M154–M160 items (table/label IDL,
table mutation methods, live collections, meter/progress/output
value IDL, `location.pathname` sync after `pushState`, BiDi
`userContext` on payloads) are covered by gates in testing #1
(phase 1 §14.6) and the matrix, not by this suite. 80 = 80.
Per-section check counts (both `.err` files, identical): A 11,
B 10, C 4, D 11, E 12, F 24, G 8 = 80. The §I table still has 91
rows vs 80 checks — the same 11-row gap as run 5.

Legend: ✓ = PASS, ✗ = FAIL (engine finding), ○ = DEFERRED (not implemented, never a failure).

## §I — Feature table

### A. Basic JS (script execution)

| Feature | Implementation | Puppeteer BiDi | Playwright CDP | Status |
|---|---|---|---|---|
| Inline script runs | yes | ✓ | ✓ | PASS |
| External script + document order | yes | ✓ | ✓ | PASS |
| Global scope shared across scripts | yes | ✓ | ✓ | PASS |
| Function declaration hoisting | yes | ✓ | ✓ | PASS |
| Script after a throwing script still runs | yes | ✓ | ✓ | PASS |
| `window.onerror` records the thrown error | yes | ✓ | ✓ | PASS (M128; run 2: **FAIL F1** — CLOSED, see Findings) |
| `pageerror` surfaces the script error (automation level) | yes | ✓ | ✓ | PASS (BiDi: message empty; CDP: message preserved — testing #2) |
| var/let/const + redeclaration | yes | ✓ | ✓ | PASS |
| Functions, arrows, defaults, rest | yes | ✓ | ✓ | PASS |
| Strict mode (undeclared assignment throws ReferenceError) | yes | ✓ | ✓ | PASS |
| `var` on window, let/const not on window | yes | ✓ | ✓ | PASS |

### B. ECMAScript coverage

| Feature | Implementation | Puppeteer BiDi | Playwright CDP | Status |
|---|---|---|---|---|
| Arrays | yes | ✓ | ✓ | PASS |
| Objects, destructuring, spread, template literals | yes | ✓ | ✓ | PASS |
| Classes, Map/Set, Symbol, optional chaining, nullish coalescing | yes | ✓ | ✓ | PASS |
| ES modules: static import (named exports) | yes | ✓ | ✓ | PASS |
| ES modules: dynamic `import()` (default export) | yes | ✓ | ✓ | PASS |
| `import.meta.url` | yes | ✓ | ✓ | PASS |
| Top-level await in a module | yes | ✓ | ✓ | PASS |
| `import.meta.resolve` | yes | ✓ | ✓ | PASS (M135; run 2: DEFERRED) |
| Import maps | yes | ✓ | ✓ | PASS (M136; run 2: DEFERRED) |
| Cross-origin modules | yes (CORS-enforced since M142; ACAO-allowed load here — deny-without-ACAO is the M143 gate) | ✓ | ✓ | PASS (M137; run 2: DEFERRED) |

### C. DOM integration

| Feature | Implementation | Puppeteer BiDi | Playwright CDP | Status |
|---|---|---|---|---|
| document/body/title/getElementById/querySelector(All) | yes | ✓ | ✓ | PASS |
| createElement/appendChild/setAttribute/getAttribute | yes | ✓ | ✓ | PASS |
| innerHTML write + textContent + removeChild | yes | ✓ | ✓ | PASS |
| `classList` | yes | ✓ | ✓ | PASS (M132; run 2: DEFERRED) |
| `outerHTML` | yes | ✓ | ✓ | PASS (M129; run 2: DEFERRED) |
| `outerHTML` setter replaces the node | yes | ✓ | ✓ | PASS (M139; new in run 3) |
| `XMLSerializer` | yes | ✓ | ✓ | PASS (M129; run 2: DEFERRED) |
| `firstElementChild` | yes | ✓ | ✓ | PASS (M133; run 2: DEFERRED) |

### D. Events

| Feature | Implementation | Puppeteer BiDi | Playwright CDP | Status |
|---|---|---|---|---|
| DOMContentLoaded fires before load | yes | ✓ | ✓ | PASS |
| Click via automation dispatches to addEventListener | yes | ✓ | ✓ | PASS |
| JS `.click()` dispatches to addEventListener | yes | ✓ | ✓ | PASS |
| removeEventListener | yes | ✓ | ✓ | PASS |
| Bubbling | yes | ✓ | ✓ | PASS |
| stopPropagation | yes | ✓ | ✓ | PASS |
| Input event carries the new value | yes | ✓ | ✓ | PASS |
| Mouse click moves focus to the clicked input | yes | ✓ | ✓ | PASS (M126; run 2: **FAIL F2** — CLOSED, see Findings) |
| Keyboard event (keydown, `e.key`) | yes | ✓ | ✓ | PASS (click focuses first on both paths now — M126; the CDP script's JS-focus step is redundant, comment fixed) |
| CustomEvent with detail | yes | ✓ | ✓ | PASS |
| MouseEvent constructor + dispatchEvent | yes | ✓ | ✓ | PASS |

### E. Async

| Feature | Implementation | Puppeteer BiDi | Playwright CDP | Status |
|---|---|---|---|---|
| Microtask runs before macrotask (event-loop order) | yes | ✓ | ✓ | PASS |
| setTimeout fires at ~real time (M114) | yes | ✓ | ✓ | PASS |
| setInterval fires repeatedly, clearInterval stops it | yes | ✓ | ✓ | PASS |
| Promise resolution value + rejection caught | yes | ✓ | ✓ | PASS |
| async/await result | yes | ✓ | ✓ | PASS |
| requestAnimationFrame fires | yes | ✓ | ✓ | PASS |
| Promise chain order | yes | ✓ | ✓ | PASS |
| Promise.all preserves order | yes | ✓ | ✓ | PASS |
| Promise.race | yes | ✓ | ✓ | PASS |
| Promise rejection | yes | ✓ | ✓ | PASS |
| async/await sequencing with a timer | yes | ✓ | ✓ | PASS |
| Promise.finally runs | yes | ✓ | ✓ | PASS |

### F. Browser APIs

| Feature | Implementation | Puppeteer BiDi | Playwright CDP | Status |
|---|---|---|---|---|
| console methods callable | yes | ✓ | ✓ | PASS |
| URL parsing (host/port/path/search/hash/proto) + URLSearchParams | yes | ✓ | ✓ | PASS |
| `URL.href` includes the fragment (WHATWG) | yes | ✓ | ✓ | PASS (M124; run 2: **FAIL F3** — CLOSED, see Findings) |
| fetch same-origin | yes | ✓ | ✓ | PASS |
| fetch cross-origin with CORS allow succeeds | yes | ✓ | ✓ | PASS (M138; run 2: single same-origin-only row, split) |
| fetch cross-origin without CORS allow rejects | yes | ✓ | ✓ | PASS (M138; run 2: single same-origin-only row, split) |
| fetch no-cors cross-origin resolves opaque | yes | ✓ | ✓ | PASS (M151; new in run 4) |
| fetch no-cors same-origin resolves basic with body + headers | yes | ✓ | ✓ | PASS (M151; new in run 4) |
| XHR async | yes | ✓ | ✓ | PASS |
| XHR sync throws (async-only) | yes | ✓ | ✓ | PASS |
| localStorage/sessionStorage set/get/remove | yes | ✓ | ✓ | PASS |
| MutationObserver delivers childList records | yes | ✓ | ✓ | PASS |
| WebSocket echo (Tier 1) | yes | ✓ | ✓ | PASS |
| navigator (`maxTouchPoints` + `userAgent` + `platform` + `userAgentData`) | yes | ✓ | ✓ | PASS (M134/M139; run 2: partial surface, userAgent DEFERRED) |
| navigator.userAgent/platform | yes | ✓ | ✓ | PASS (M134; run 2: DEFERRED) |
| navigator.userAgentData (brands/mobile/platform) | yes | ✓ | ✓ | PASS (M139; new in run 3) |
| history.pushState changes the tab URL | yes | ✓ | ✓ | PASS |
| location.pathname reflects the pushed URL | yes | ✓ | ✓ | PASS (same-evaluate read now reflects the push — M160, note N1) |
| history.back returns the tab URL | yes | ✓ | ✓ | PASS |
| popstate fires on history.back | yes | ✓ | ✓ | PASS |
| history.forward returns to the pushed URL | yes | ✓ | ✓ | PASS |
| `location.href` assignment navigates | yes | ✓ | ✓ | PASS (M125; run 2: **FAIL F4** — CLOSED, see Findings) |
| localStorage persists across same-origin navigations | yes | ✓ | ✓ | PASS |
| sessionStorage persists in the same tab | yes | ✓ | ✓ | PASS |

### G. Automation evaluation

| Feature | Implementation | Puppeteer BiDi | Playwright CDP | Status |
|---|---|---|---|---|
| evaluate returns primitives | yes | ✓ | ✓ | PASS |
| evaluate returns objects/arrays by value | yes | ✓ | ✓ | PASS |
| evaluate returns undefined | yes | ✓ | ✓ | PASS |
| evaluate returns null | yes | ✓ | ✓ | PASS |
| evaluate inspects + mutates the DOM | yes | ✓ | ✓ | PASS |
| evaluateHandle returns a live element handle | yes | ✓ | ✓ | PASS |
| evaluate exception propagates to the client | yes | ✓ | ✓ | PASS (BiDi: `Uncaught`, no message; CDP: message preserved) |
| ReferenceError propagates | yes | ✓ | ✓ | PASS (same asymmetry) |
| Cross-path: BiDi DOM mutation visible via raw CDP | yes | ✓ | ✓ | PASS (`jscompat-both.log` 6/6) |
| Cross-path: BiDi localStorage write visible via raw CDP | yes | ✓ | ✓ | PASS |
| Cross-path: BiDi title write visible via raw CDP | yes | ✓ | ✓ | PASS |
| Cross-path: same DOM query agrees across protocols | yes | ✓ | ✓ | PASS (li count 1 = 1; fixture removes one of two static `<li>`s) |
| Cross-path: CDP-driven async result visible via raw BiDi | yes | ✓ | ✓ | PASS |
| Cross-path: CDP-driven timer result visible via raw BiDi | yes | ✓ | ✓ | PASS |
| awaitPromise evaluate immediately after `goto` | yes | ✓ | ✓ | PASS (M127; run 2: **FAIL G2** — CLOSED, see Findings) — 0 ms after goto, both probes + cross-path 6/6 |

## Findings

### F1 (A) — `window.onerror` is never invoked for script errors — CLOSED (M128)

- **Run 2 repro:** `basic-script.html` throws `boom-1` at load. `window.onerror` (set before the throw) and an `error` event listener on `window` both stay empty (`diag2.log`); the `onerror` slot itself works when called directly.
- **Automation level works:** `pageerror` fires on both paths (BiDi: message empty by design; CDP: message preserved, `boom-1`).
- **Run 2 log:** `jscompat-logs-v/diag2.log`, `jscompat-bidi.log`, `jscompat-cdp.log`.
- **Run 3 — CLOSED:** `[jscompat-bidi] PASS (A) window.onerror records the thrown error` and the same on CDP (`jscompat2-logs-v/jscompat-bidi.log`, `jscompat-cdp.log`). M128 wired the handler invocation; the check reads the recorded error back from inside the runtime.
- **Run 4 — still CLOSED:** the same PASS lines in both logs (`jscompat3-logs-v/jscompat-bidi.log`, `jscompat-cdp.log`).

### F2 (D) — Mouse click does not move focus to the clicked element — CLOSED (M126)

- **Run 2 repro:** `page.click('#inp')` → `document.activeElement.id` is `''` (body) on **both** paths; JS `el.click()` also does not focus (`diag-bidi-focus.log`). `element.focus()` works and `activeElement` tracks it.
- **Run 2 consequence:** CDP `keyboard.type` after a click types nowhere (no keydown, no value, no input event — `diag-cdp-kbd.log`). Once focused via JS, CDP typing works fully: keydown `key:q`, value `q`, input event (`diag-cdp-kbd2.log`). Key events themselves are fine; only click-to-focus is missing. Engine-level, both paths.
- **Run 2 log:** `jscompat-logs-v/diag-cdp-kbd.log`, `diag-cdp-kbd2.log`, `diag-bidi-focus.log`.
- **Run 3 — CLOSED:** `[jscompat-bidi] PASS (D) mouse click moves focus to the clicked input` and the same on CDP; the keyboard check that follows now types after a click on both paths (the CDP script's JS-focus step is redundant since M126 — comment fixed in the script, the step itself kept).
- **Run 4 — still CLOSED:** the same PASS lines in both logs (`jscompat3-logs-v/jscompat-bidi.log`, `jscompat-cdp.log`).

### F3 (F) — `URL.href` drops the fragment (WHATWG violation) — CLOSED (M124)

- **Run 2 repro:** `new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').href` returns `https://example.com:8080/p/a/th?q=1&r=2` (no `#frag`), while `.hash` correctly returns `#frag`. All other URL components parse correctly.
- **Run 2 log:** `jscompat-logs-v/jscompat-bidi.log`, `jscompat-cdp.log`.
- **Run 3 — CLOSED:** `[jscompat-bidi] PASS (F) URL.href includes the fragment (WHATWG)` and the same on CDP (`jscompat2-logs-v/jscompat-bidi.log`, `jscompat-cdp.log`). M124 fixed the `href` getter (`to_display()` now keeps the fragment).
- **Run 4 — still CLOSED:** the same PASS lines in both logs (`jscompat3-logs-v/jscompat-bidi.log`, `jscompat-cdp.log`).

### F4 (F) — `location.href` has no setter; assignment does not navigate — CLOSED (M125)

- **Run 2 repro:** descriptor is `get:function, set:undefined`; `location.href = '<page2 URL>'` leaves the tab on page1. `history.pushState` / `back()` / `forward()` all work.
- **Run 2 log:** `jscompat-logs-v/jscompat-bidi.log`, `jscompat-cdp.log`.
- **Run 3 — CLOSED:** `[jscompat-bidi] PASS (F) location.href assignment navigates` and the same on CDP (`jscompat2-logs-v/jscompat-bidi.log`, `jscompat-cdp.log`). M125 added the setter; assignment now navigates to page2.
- **Run 4 — still CLOSED:** the same PASS lines in both logs (`jscompat3-logs-v/jscompat-bidi.log`, `jscompat-cdp.log`).

### G2 (G) — awaitPromise evaluate immediately after `goto` throws "Execution context was destroyed" — CLOSED (M127)

- **Run 2 repro:** on `veyra both` (and the same shape applies to `veyra devtools` — the race is in the CDP navigate path), a Playwright `page.evaluate` returning a Promise, issued immediately after `page.goto` resolves, throws `page.evaluate: Execution context was destroyed, most likely because of a navigation`. **No navigation actually happens** (`diag-both5.log`: no `framenavigated` / `load` / `close` event on the page). The same evaluate 300 ms after goto succeeds; a synchronous evaluate immediately after goto succeeds (`diag-both8.log`: sleep 0 → throw, sleep 300 → `sync,promise,queue,timeout`, sleep 1000 → same).
- **Run 2 mechanism (leading explanation, from source):** the navigate path deliberately sends `executionContextCreated` only AFTER the navigate response (`crates/veyra-devtools/src/server.rs:1751-1761`: "`executionContextCreated` never precede the navigate response (Gate 2 asserts this)"). An evaluate sent in the gap carries the stale (pre-navigation) context id, and `Runtime.evaluate` rejects a mismatched `contextId` with `-32602 "no execution context with id N"` (`server.rs:3504-3510`), which Playwright surfaces as "Execution context was destroyed". The sync/async asymmetry in the gap (sync succeeds, awaitPromise throws) is observed, not yet explained — parent side to dig further.
- **Run 2 history of this diagnosis (owned corrections):** first blamed on a BiDi tab close (`diag-both4.log`, `diag-both5.log`), then on BiDi-client presence — both wrong. The `diag-both7.log` matrix (cdp-only / puppeteer / rawbidi / both) fails in **all four modes**, and `diag-both8.log` isolates the variable to **time since goto** (0 ms fails, 300 ms passes). The `diag-both6.log` raw-evaluate anomaly was a test artifact (raw client attached to the default about:blank tab, id 1, instead of the new CDP page) — not an engine finding.
- **Run 2 workaround used by `jscompat-both.mjs`:** 300 ms settle after goto before the awaitPromise evaluate; cross-path then passes 6/6.
- **Run 2 log:** `jscompat-logs-v/diag-both4.log`, `diag-both5.log`, `diag-both7.log`, `diag-both8.log`.
- **Run 3 — CLOSED:** the 0 ms case was re-probed FIRST with `jscompat-diag-both8.mjs` at `BOTH7_SLEEP_MS=0`, twice — both exit 0, `polling_order: "sync,promise,queue,timeout"` (`jscompat2-logs-v/jscompat2-diag-g2-0ms.log`, `jscompat2-diag-g2-0ms-rerun.log`). The 300 ms workaround was REMOVED from `jscompat-both.mjs` (note in the script, M127) and the cross-path run now evaluates at 0 ms after goto: 6/6 PASS (`jscompat2-logs-v/jscompat-both.log`). M127 closed the race.
- **Run 4 — still CLOSED:** the 0 ms case re-probed twice again — both exit 0, `polling_order: "sync,promise,queue,timeout"` (`jscompat3-logs-v/jscompat3-diag-g2-0ms.log`, `jscompat3-diag-g2-0ms-rerun.log`); cross-path 6/6 at 0 ms (`jscompat3-logs-v/jscompat-both.log`).
- **Run 6 — still CLOSED:** the 0 ms case re-probed twice again — both exit 0, `polling_order: "sync,promise,queue,timeout"` (`jscompat5-logs-v/jscompat5-diag-g2-0ms.log`, `jscompat5-diag-g2-0ms-rerun.log`); cross-path 6/6 at 0 ms (`jscompat5-logs-v/jscompat-both.log`). (Run 5 re-probed the same way, `jscompat4-logs-v/`, and did not add a bullet here.)

## Notes (observed behavior, not findings)

- **N1 — `location.pathname` now syncs within the same evaluate (M160 — CLOSED as a note, re-confirmed in run 6).** `pushState` then read `location.pathname` in the SAME evaluate → `/pushed3` now (was `/` in runs 3–5); read it in the next command → `/pushed3`, tab URL agrees (`jscompat5-diag3.log`: `{"same_evaluate_pathname":"/pushed3","later_command_pathname":"/pushed3","tab_url":".../pushed3"}` — identical to run 5 except the same-evaluate value and the loopback port, 35143 vs 40691). M160 (`runtime.rs` `history_index` cell + `fold_history_action`, `bindings.rs` synchronous fold in `push_or_replace_state`) closed the per-command snapshot nuance; the §I pathname row now reads in the same evaluate correctly.
- **N2 — History traversal restores a fresh JS realm (re-confirmed in run 6).** After `back()`, `window.__evalMarker` set via evaluate is gone (`<wiped>`), while the fixture-registered `popstate` listener still fires (`popstate:/`) and the URL returns to `/` (`jscompat5-diag3.log` — identical to run 5 except the loopback port, 35143 vs 40691). Veyra restores by reloading the document (no bfcache); JS state does not survive traversal. Behavioral limit, not a spec FAIL.
- **N3 — BiDi exception details carry no message (re-confirmed in run 6, via testing #2).** BiDi `pageerror` / evaluate exceptions arrive as bare `Uncaught` with no message; CDP preserves the message (testing #2 §14.7, `autocompat5-exception-asymmetry.log`: BiDi `columnNumber: 6`, no message; CDP `columnNumber: 6`, `description: "Error: hello-msg …"`). M131 fixed line/column only. The main-run exception checks therefore use the loose form on BiDi and the strict message form on CDP. Documented debuggability limitation, not a failed check.
- **N4 — `page.content()` root cause (testing #2) now resolved:** `outerHTML` is bound and `XMLSerializer` is implemented (M129) — the run-2 note is moot; `page.content()` works on both paths (testing #2 §11.4, 22/22 both).

## DEFERRED list (unimplemented, never FAIL)

**DEFERRED: 0 — none.** All eight run-2 deferred items now pass (classList M132, outerHTML M129, XMLSerializer M129, firstElementChild M133, import.meta.resolve M135, import maps M136, cross-origin modules M137, navigator.userAgent/platform M134 — see §I). No new deferred items in run 6.
## §J — Verdicts per area

| Area | Verdict | Basis |
|---|---|---|
| Basic JS | **GREEN** | Script execution, order, hoisting, scope, strict mode all pass; `window.onerror` now records the thrown error (F1 CLOSED, M128). |
| ECMAScript coverage | **GREEN** | Every ES feature passes (arrays/objects/classes/Map/Set/Symbol/destructuring/spread/template literals/optional chaining/nullish/modules incl. top-level await, `import.meta.resolve`, import maps, cross-origin modules). 0 deferred. |
| JS execution | **GREEN** | Script order, hoisting, strict mode, timers at real time, module loading all pass with correct values. |
| DOM integration | **GREEN** | Core DOM (query, create, mutate, remove) all passes; classList, outerHTML (+setter), XMLSerializer, firstElementChild all present; click-to-focus works (F2 CLOSED, M126). |
| Async | **GREEN** | Microtask/macrotask order, timers, Promise (all/race/finally/rejection), async/await sequencing, rAF — all pass with correct ORDER and VALUES, not just object creation. |
| Browser API | **GREEN** | fetch/XHR/storage/MutationObserver/WebSocket/history all pass; `URL.href` keeps the fragment (F3 CLOSED, M124); `location.href` setter navigates (F4 CLOSED, M125); navigator exposes userAgent/platform/userAgentData (M134/M139); CORS fetch checks pass (M138); fetch `no-cors` resolves opaque cross-origin and basic same-origin with body + headers (M151, new in run 4). |
| Automation evaluation | **GREEN** | All evaluate mechanics pass on both paths and cross-path 6/6 proves both clients execute in the same engine; the awaitPromise race right after navigation is closed (G2 CLOSED, M127 — 0 ms after goto). The BiDi no-message asymmetry (N3) remains as a documented debuggability limitation; no check requires a BiDi message. |

**Overall: GREEN.** The JavaScript runtime is conformant across the tested surface, identically on both automation paths: 80/0/0 per path, 6/6 cross-path, 0 deferred. The work for run 2's YELLOW is done — F1–F4 + G2 closed, all 8 deferred features implemented. What remains is documented behavior, not failures: N1 (same-evaluate pathname now syncs — M160 closed the old per-command snapshot nuance), N2 (no bfcache — history traversal restores a fresh realm), N3 (BiDi exception details carry no message by design).

## Parent verification (testing side, 2026-11-22 ~21:00 WIB)

Independent re-checks by the parent agent; the verdicts stand.

- **Files/logs/fixtures/scripts:** doc 17,529 B; log dir 19 files;
  fixtures 9 HTML + 4 support files (`basic-external.js`,
  `data.json`, `mod-a.mjs`, `mod-b.mjs`); 3 main scripts + 14
  diagnostic scripts (builder's report-back said 11 — the actual
  count on disk is 14; the doc's list is right). No `.rs` under
  `crates/` modified after the run started (20:05 WIB); no
  leftover `veyra`/`cargo`/`rustc` processes.
- **Headline counts read from the logs:** BiDi and CDP both
  `passed: 68` with IDENTICAL failed lists (F1–F4) and identical
  deferred lists (8 items); cross-path `6/6`. The two paths agree
  exactly, as claimed.
- **F1:** no `window.onerror` invocation path in `crates/veyra-js/src/`
  — the only `onerror` hits are the worker-scope
  `call_worker_onerror` and a comment. Consistent with `diag2.log`.
- **F2:** `diag-bidi-focus.log` shows `activeElement` `""` after
  both the BiDi click and the JS `.click()`; `diag-cdp-kbd2.log`
  shows `key:q`, input value `q`, `input:q` after JS focus —
  keyboard works once focused, click-to-focus is the gap.
- **F3:** the log line shows href returning
  `https://example.com:8080/p/a/th?q=1&r=2` (no `#frag`); the URL
  `href` getter (`bindings.rs`, `build_url_proto`) returns
  `to_display()`, which drops the fragment — the leading
  mechanism, for the Veyra parent to confirm at the fix.
- **F4:** `location.href` is getter-only
  (`bindings.rs:5103`: "Getter only: assigning `location.href`
  is a navigation and …"; `define_accessor` with `None` setter).
- **G2:** the navigate path's comment is verbatim in source
  (`server.rs:1751-1761`: "`executionContextCreated` never
  precede the navigate response (Gate 2 asserts this)"); the
  `-32602` rejection arm exists (`"no execution context with id
  {context_id}"` at `server.rs:3490` — nit: the doc cites
  `:3504-3510`, the arm itself is at `:3490`, same function).
  `diag-both7.log` shows the 4-mode matrix failing in all modes;
  `diag-both8.log` shows sleep 300 ms → correct polling order
  `sync,promise,queue,timeout`. The sync/async asymmetry in the
  gap is observed, not explained — as the doc says.
- **DEFERRED spot-checks:** `classList` absent from
  `veyra-js`/`veyra-dom`/`engine-api`; `firstElementChild`
  absent from `veyra-js/src/`; `navigator` exposes
  `maxTouchPoints` only (`build_navigator`, comment: "Nothing
  else is exposed … never fake them").
- **§I table:** covers all 16 spec rows plus more; every cell
  cites a log (spot-checked against the headline summaries).
- **Verdict: testing #3 VERIFIED. Overall YELLOW stands.**
  Findings F1–F4 + G2 are real, with repros and source locations;
  none is a test artifact. Findings go to the Veyra parent.

## Parent verification (testing side, re-run 3 — 2026-11-29 ~12:35 WIB)

Independent re-checks by the parent agent; the verdicts stand.

- **Files/logs:** doc 24,681 B; log dir 8 files (build-debug/release,
  jscompat-bidi/cdp/both, jscompat2-diag-g2-0ms + rerun,
  jscompat2-diag3). The run-2 parent-verification section above is
  intact (its numbers are run 2's, not this run's). No `.rs` under
  `crates/` modified during the run (parent check, 12:30 cutoff);
  no leftover `veyra`/`cargo` processes.
- **Headline counts read from the logs:** BiDi and CDP both
  `{"ok":true,"passed":78,"failed":[],"deferred":[]}`; cross-path
  `{"ok":true,"passed":6,"failed":[]}`. The two paths agree exactly.
- **Per-section check counts (bidi log):** A 11, B 10, C 4, D 11,
  E 12, F 22, G 8 = 78. Table rows: A 11, B 10, C 8, D 11, E 12,
  F 22, G 15 = 89. The 11-row gap is fully accounted for: the 6
  cross-path G rows live in `jscompat-both.log` (6/6), not the
  per-path logs; the 4 C rows (classList, outerHTML, XMLSerializer,
  firstElementChild) share ONE combined check ("outerHTML +
  XMLSerializer + classList + firstElementChild present (M133)");
  the 3 navigator F rows share 2 checks ("navigator" +
  "navigator.userAgentData low-entropy values"). The doc's
  reconciliation text (80 → 78) describes the CHECK count
  evolution, and its arithmetic holds (−4 combined C check, −1
  navigator merge, +1 fetch split, +2 new M139 checks).
- **F1–F4 CLOSED — confirmed from the logs:** the exact PASS
  lines exist in BOTH logs — `(A) window.onerror records the
  thrown error`, `(D) mouse click moves focus to the clicked
  input`, `(F) URL.href includes the fragment (WHATWG)`,
  `(F) location.href assignment navigates`.
- **G2 CLOSED — confirmed from the probes:** both
  `jscompat2-diag-g2-0ms` logs show `{"sleepMs":0,
  "polling_order":"sync,promise,queue,timeout"}` — the 0 ms case
  passes twice. The 300 ms workaround is gone from
  `jscompat-both.mjs` (only the removal note at line 136 and an
  unrelated `sleep(3000)` close-timeout remain); the script's
  awaitPromise evaluate now runs at 0 ms inside a 6/6
  cross-path run. Note: "awaitPromise" appears in NEITHER
  run-2's nor run-3's main per-path logs — in both runs the G2
  evidence is the diag probes, not a numbered main-script
  check (run 2's summary failed list never contained it either);
  no coverage was silently dropped.
- **DEFERRED 0 — confirmed:** all eight run-2 deferred items
  are PASS rows in §I and have matching checks in the logs
  (the four C items via the combined check; import.meta.resolve,
  import maps, cross-origin modules in B; navigator items in F).
- **N1/N2 re-confirmed:** `jscompat2-diag3.log` values are
  identical to run 2's `diag3.log` (same-evaluate `/` vs later
  `/pushed3`; after back: evalMarker `<wiped>`,
  popMarker `popstate:/`) — only the loopback port differs.
  N3 re-confirmed via testing #2's asymmetry log this morning
  (BiDi no message, CDP message, columnNumber 6 both).
- **Matrix cite correction (parent, from the builder's flag):**
  the matrix ES-modules row still cited the cross-origin-modules
  gates as 15/15, while testing #1 §11.1 claimed that row was
  fixed to 19/19 / 18/18 — the fix had actually landed on the
  CORS row only. Parent verified from the testcap3 logs
  (BiDi 19/19, CDP 18/18) and fixed the ES-modules row in
  `TEST_CAPABILITY_MATRIX.md` in place; the §11.1 claim is
  corrected in `TEST_RESULTS.md` §11.1.
- **Verdict: testing #3 re-run VERIFIED. Overall GREEN stands.**
  78/0/0 per path, 6/6 cross-path, 0 deferred. F1–F4 + G2
  closed with their own repros; no new findings. The run-2
  YELLOW is fully closed.

## Parent verification (testing side, re-run 4 — 2026-11-30 ~09:00 WIB)

Independent re-checks by the parent agent; the verdicts stand.

- **Files/logs:** doc 30,649 B; log dir 8 files (build-debug/release,
  jscompat-bidi/cdp/both, jscompat3-diag-g2-0ms + rerun,
  jscompat3-diag3). The run-2 and run-3 parent-verification sections
  above are intact (their numbers are those runs', not this run's).
  Changed files in this run are exactly the two path scripts +
  the fixture (`jscompat-bidi.mjs`, `jscompat-cdp.mjs`,
  `tests/jscompat-fixtures/browser-apis.html`, all 2026-11-30
  01:58 UTC) — no `.rs` under `crates/` modified, no leftover
  `veyra`/`cargo` processes. The one recorded non-zero exec in the
  builder's run left no unaddressed failure (a grep-count exit on
  an empty match); all deliverables and logs are complete.
- **Headline counts read from the logs:** BiDi and CDP both
  `{"ok":true,"passed":80,"failed":[],"deferred":[]}`; cross-path
  `{"ok":true,"passed":6,"failed":[]}`. The two paths agree exactly.
- **Per-section check counts (bidi log):** A 11, B 10, C 4, D 11,
  E 12, F 24, G 8 = 80. Table rows: 91 (89 + the 2 new (F) rows).
  The 11-row gap is the same structure as run 3 (6 cross-path G
  rows live in `jscompat-both.log`, the 4 C rows share 1 combined
  check, the 3 navigator F rows share 2 checks). The doc's
  reconciliation (78 → 80) is exactly the two new no-cors checks —
  no other row changed, merged, or split.
- **The two new no-cors checks — verified from script + logs:**
  the script (bidi:347, documented "M151 (re-run 4)") asserts
  exact marker values — cross-origin
  `'nocors-x:opaque:0:false::null:'` (type opaque, status 0,
  ok false, url '', content-type null, body '') and same-origin
  `'nocors-same:basic:200:true:application/json:{"hello":"world","n":42}'`.
  Both PASS lines exist in BOTH logs:
  `(F) fetch no-cors cross-origin resolves opaque` and
  `(F) fetch no-cors same-origin resolves basic with body +
  headers`. The M151 no-cors behavior is now covered by this
  suite as well as by the phase-1 cors-fetch gates (26/26 + 25/25).
- **F1–F4 CLOSED — confirmed from the logs:** the exact PASS
  lines exist in BOTH logs — `(A) window.onerror records the
  thrown error`, `(D) mouse click moves focus to the clicked
  input`, `(F) URL.href includes the fragment (WHATWG)`,
  `(F) location.href assignment navigates`.
- **G2 CLOSED — confirmed from the probes:** both
  `jscompat3-diag-g2-0ms` logs show `{"sleepMs":0,
  "polling_order":"sync,promise,queue,timeout"}` — the 0 ms case
  passes twice. The 300 ms workaround stays removed (only the
  removal note in `jscompat-both.mjs`); the cross-path run
  evaluates at 0 ms after goto: 6/6.
- **DEFERRED 0 — confirmed:** no deferred rows in §I; the two
  new rows are PASS on both paths.
- **N1/N2 re-confirmed:** `jscompat3-diag3.log` values are
  identical to run 3's (same-evaluate `/` vs later `/pushed3`;
  after back: evalMarker `<wiped>`, popMarker `popstate:/`) —
  only the loopback port differs (37345 vs 37865). N3
  re-confirmed via phase 2's fresh probe this morning (BiDi no
  message, CDP message, columnNumber 6 both).
- **Verdict: testing #3 re-run VERIFIED. Overall GREEN stands —
  now 80/0/0 per path, 6/6 cross-path, 0 deferred.** F1–F4 + G2
  stay closed with their own evidence; no new findings. The
  M151 CORS Tier 3 behavior is covered in this suite (2 new
  checks) and in the phase-1 gates.

## Parent verification (testing side, re-run 5 — 2026-11-30 ~18:30 WIB)

Independent re-checks by the parent agent; the verdicts stand,
with no correction needed this phase.

- **Files/logs:** doc 35,456 B; log dir
  `~/workspace/jscompat4-logs-v/` 12 files (8 plan files +
  4 `.err` files). The run-2/run-3/run-4 sections are
  untouched (parent sections at lines 329 and 394 intact).
  No script or fixture changed (no file under either test
  client dir or `tests/jscompat-fixtures/` newer than the run
  start, 11:24 UTC); no `.rs` modified; no leftover `veyra` /
  `cargo` / `rustc` processes. The one recorded non-zero exec
  in the builder's run is the `grep -c` for the forbidden
  figures returning 0 matches — the good outcome.
- **Headlines read from the logs:** both path logs carry
  `{"ok":true,"passed":80,"failed":[],"deferred":[]}`; the
  cross-path log carries `{"ok":true,"passed":6,"failed":[]}`.
  BiDi 80/0/0, CDP 80/0/0, both 6/6. DEFERRED 0.
- **Per-section counts read from the `.err` files (both
  identical):** A 11, B 10, C 4, D 11, E 12, F 24, G 8 = 80.
  The summary JSON lives in the `.log` files; the per-check
  PASS lines live in the `.err` files — the doc's Method note
  records this split, same family as phase 2's `page.content()`
  correction (run-4 verification loosely said the PASS lines
  were "in the logs").
- **F1–F4 + G2 CLOSED — confirmed from the logs:** all four
  PASS lines present once in EACH `.err` file — `(A)
  window.onerror records the thrown error`, `(D) mouse click
  moves focus to the clicked input`, `(F) URL.href includes the
  fragment (WHATWG)`, `(F) location.href assignment navigates`
  — plus both no-cors checks PASS on both paths. G2 re-probed
  at 0 ms TWICE, both logs
  `{"sleepMs":0,"polling_order":"sync,promise,queue,timeout"}`,
  cross-path 6/6 at 0 ms. The 300 ms workaround stays removed
  from `jscompat-both.mjs` (line 136 carries the removal
  comment; the only other 300 is a `sleep(3000)` close race).
  The three `sleep(300)` lines in the per-path scripts are
  legitimate settles inside other checks (onerror, click,
  pushState), not the G2 workaround.
- **N1/N2 re-confirmed via diag3:** same-evaluate `/` vs
  later `/pushed3`; after back, evalMarker `<wiped>`,
  popMarker `popstate:/` — identical to run 4 except the
  loopback port (40691 vs 37345). N3 via phase 2's fresh probe
  (`autocompat4-exception-asymmetry.log`: BiDi no message, CDP
  message, columnNumber 6 both).
- **Count reconciliation 80 = 80:** §I table 91 PASS rows vs
  80 checks — the same 11-row gap as run 4 (6 cross-path rows
  in `jscompat-both.log`, 4 C rows sharing 1 combined check,
  3 navigator rows sharing 2 checks). No new rows, no merges,
  no splits. The M152 items and the M153 Accessibility tree
  are correctly NOT jscompat rows — they are covered by the
  cors-fetch gate (32/32 + 31/31) and the CDP ax gate (44/44)
  in testings #1/#2.
- **Forbidden figures:** neither `103/52` nor `92 methods`
  appears anywhere in this phase's doc (grep count 0) — the
  parent's TND and CDP-count corrections from phases 1 and 2
  are respected here.
- **Build shas:** the parent sha256-summed the current
  binaries itself: debug `4262c2ddc3e98943…`, release
  `4945a928b9b750b8…` — the M153 parent's shas again (fourth
  consecutive reproduction; the M153 builder's shas stay
  unreproduced).
- **Verdict: testing #3 re-run VERIFIED. Overall GREEN stands —
  BiDi 80/0/0, CDP 80/0/0, both 6/6, DEFERRED 0.** F1–F4 +
  G2 stay closed with their own evidence; no new findings, no
  regressions. **Re-run 5 (all three testings) is now complete
  and verified: matrix 181 / VERIFIED 50, automation BiDi
  22/22 + CDP 22/22 (CDP 91 methods / 16 domains, BiDi 39
  arms), JS 80/0/0 both paths + 6/6 — zero engine findings,
  zero regressions across the whole re-run.**

## Parent verification (testing side, re-run 6 — 2026-12-02 ~23:55 WIB)

Parent-verified from the raw logs in `~/workspace/jscompat5-logs-v/`
(12 files), independently of the builder's report-back.

- **Both paths IDENTICAL, GREEN, read from the logs myself:**
  `{"ok":true,"passed":80,"failed":[],"deferred":[]}` in both
  `jscompat-bidi.log` and `jscompat-cdp.log`; cross-path
  `{"ok":true,"passed":6,"failed":[]}` in `jscompat-both.log`.
  Per-section PASS lines counted from both `.err` files: A 11,
  B 10, C 4, D 11, E 12, F 24, G 8 = 80 per path, identical.
  80 PASS lines and 0 FAIL lines in each `.err`; 0 FAIL in
  either `.log`. DEFERRED 0. The §I table has 91 data rows, all
  "yes" (90 plain + 1 with a note) — counted from the doc
  itself — against the 80 checks, the same 11-row gap as runs
  3–5.
- **F1–F4 stay closed, each with its own PASS line:** all four
  titles occur 1× in EACH `.err` file and 0× in each `.log`,
  both paths — `(A) window.onerror records the thrown error`,
  `(D) mouse click moves focus to the clicked input`, `(F)
  URL.href includes the fragment (WHATWG)`, `(F) location.href
  assignment navigates`. Both no-cors checks PASS in both
  `.err` files, backed by the exact marker assertions in the
  scripts (`nocors-x:opaque` 1× in each per-path script, grep
  confirmed).
- **G2 diag at 0 ms, twice:** both `jscompat5-diag-g2-0ms*.log`
  end with `{"sleepMs":0,"polling_order":
  "sync,promise,queue,timeout"}` (plus the `after_goto:
  "unset"` line in each). The 300 ms workaround is still gone
  from `jscompat-both.mjs` (mtime Nov 29 05:29; only `sleep(3000)`
  remains, the close race at line 227; the 136 line is the
  comment documenting the fix). The three `sleep(300)` in each
  per-path script are the legitimate settles in other checks,
  as in runs 3–5.
- **diag3 N1 — the expected M160 change, confirmed from the
  log:** `jscompat5-diag3.log` reads
  `{"same_evaluate_pathname":"/pushed3","later_command_pathname":
  "/pushed3","tab_url":"http://127.0.0.1:35143/pushed3"}` —
  same-evaluate is `/pushed3` now (was `/` in runs 3–5), which
  is the M160 fix working, not a regression. N2 unchanged:
  after back, `evalMarker: "<wiped>"`, `pathname: "/"`,
  `popMarker: "popstate:/"`. N3 via phase 2's fresh probe
  (`autocompat5-exception-asymmetry.log`, §14.9 of the
  automation doc).
- **Scripts / binary / tree:** the per-path scripts are
  untouched since run 5 (mtime Nov 30 01:58; the marker
  assertions still in place). `sha256sum` of the built binaries
  matches the M160 preserved binaries exactly (debug
  `3f9070e2714330db`, release `5332bcacd3c22e62`). `find crates
  -name "*.rs" -newermt "2026-12-02 16:44 UTC"` returns
  nothing — no engine source changed during the run. Build
  logs exit 0 (debug 7.47 s, release 1.86 s). No leftover
  processes. Deliverable size matches the builder's report
  (40,829 bytes). The single `103/52` in the doc is the
  historical "Forbidden figures" sentence at line 526 in the
  run-5 parent section — run-6 content is clean. The doc's N1
  note (line 273) correctly records the M160 values, and the
  run-6 reconciliation reads "80 = 80".
- **Verdict: testing #3 re-run 6 VERIFIED. Overall GREEN stands
  — BiDi 80/0/0, CDP 80/0/0, cross-path 6/6.** F1–F4 + G2 stay
  closed with their own evidence; the N1 note is closed by
  M160 and the diag3 values prove it; no new findings, no
  regressions, DEFERRED 0. All three phases of re-run 6 are
  now green against the M160 baseline.
