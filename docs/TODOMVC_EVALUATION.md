# M89 Evaluation — TodoMVC diagnosis (React 19.2.5 non-mount)

Diagnosis milestone (M71/M72 precedent). The question: why does the
React TodoMVC example at `https://todomvc.com/examples/react/dist`
not mount in Veyra — `.todoapp` exists with 0 children, no `<h1>`,
no page errors, no console errors (M71).

## §1. Design decisions (from the plan §2, as built)

### §1.1 Which §2.3 branch was taken

**H4 proven; H2 proven; H1/H3/H5 eliminated. No engine fix in
M89.** The §2.3 branches taken:

- **H4 proven** (a missing Web API, not a Boa gap — see §1.2):
  report the minimal failing construct and name the follow-up.
  Do NOT fix Boa internals — and nothing here IS a Boa internal
  to fix. The follow-up is a new milestone: implement
  `Element.style` (a `CSSStyleDeclaration`-like object). The
  bundle's throw is a correct TypeError given the missing API;
  Boa's `in` semantics are right.
- **H2 proven** (timer throws recorded in-engine, invisible to
  both drivers): DO NOT build the exception-event surface in
  M89. Named follow-up with the exact seam:
  `Engine::script_errors()` → BiDi `log.entryAdded` (type
  `"exception"`) and CDP `Runtime.exceptionThrown`. The H2
  diagnostic stays diagnostic-only.
- **H1 eliminated** (not a probe-timing artifact): the app does
  not mount even with `waitUntil: 'load'` / `readyState ===
  'complete'` + a 60 s poll. DCL-before-scripts STAYS (deliberate
  M44 deviation, lib.rs:4418). No corrected live probe joins the
  glob — the app does not mount, so there is no green mount probe
  to keep (§2.4).
- **H3 eliminated** (external defer works end-to-end): no fix
  needed. The H3 engine test is permanent (it is the test §0.3
  said did not exist).
- **H5 eliminated** (weak, as expected): `location.href` read +
  `popstate` listener + `pushState`/`replaceState` round-trip
  work without throwing.

### §1.2 The cause, in one paragraph

`document.createElement("div").style` is `undefined` in Veyra —
there is NO `Element.style` accessor (the only `"style"` in
`bindings.rs` is the `<style>` element's own attribute list at
:1972, and the `CSSStyleDeclaration`-like object at :3677 belongs
to `getComputedStyle`, not to elements). React 19.2's event
system, at module top level, runs
`mr = document.createElement("div").style` (guarded by `Ut`,
which is true in Veyra since window/document/createElement all
exist), then calls `hr("animationend")`, whose body does
`t in mr` — `TypeError: right-hand side of 'in' should be an
object, got undefined`. The throw happens during `run_scripts`
(bundle evaluation), is recorded ONLY in
`Engine::script_errors()`, and never reaches either driver (H2).
The entry never reaches `createRoot(...).render(...)`, so no
render timer is ever scheduled (0 timers fired in the engine
probe), no children are ever created, and nothing is ever
reported. That explains every M71 observation exactly: empty
mount, zero page errors, zero console errors.

### §1.3 What the diagnostic scripts do

`diag-todomvc-cdp.mjs` (raw WebSocket, `cdp-scroll.mjs` pattern)
and `diag-todomvc-bidi.mjs` (Puppeteer over BiDi) run
H1–H5 in order and print ONE JSON verdict line per hypothesis
(`{ hypothesis, verdict, evidence }`); exit 0 when the run
completes — the verdict is data, not a gate failure. Listeners
are attached BEFORE any goto. H1 goes to the live example
(todomvc.com is an allowed probe target, M71 precedent);
H2/H3/H5 use a local 127.0.0.1 fixture server; H4 (driver-level)
serves the real `app.bundle.js` — fetched once from the live
site — from the fixture server. Both scripts carry a one-shot
navigate retry on the local H2/H3 steps (see §5.4) and an H2
marker: the timer writes `'fired'` to `#t` BEFORE throwing, so
the verdict can distinguish "fired and threw silently" from
"never fired" (see §5.2).

The H4 verdict at driver level can only ever be
`"inconclusive"`: a bundle-eval throw is recorded in
`script_errors()` only, which no driver reads (H2) — so the
driver sees no mount and no error. The decisive H4 evidence
comes from the engine-level probe (temporary test
`tests/todomvc_h4_probe.rs`, deleted after the run — see §4.1),
which loads the same 236,914 bytes through the local engine
with `script_errors()` visibility.

## §2. What was built

New files:

- `crates/veyra-devtools/tests/client/diag-todomvc-cdp.mjs`
  (diagnostic only, NOT in the regression glob — see §2.4).
- `crates/veyra-bidi/tests/client/diag-todomvc-bidi.mjs`
  (diagnostic only, NOT in the regression glob).
- `crates/veyra-engine-api/tests/todomvc.rs` (2 tests, permanent):
  `external_defer_script_executes_after_inline_in_order` (H3)
  and `timer_callback_throw_is_recorded_by_script_errors` (H2
  seam).
- `docs/TODOMVC_EVALUATION.md` (this file).

Changed files:

- `crates/veyra-engine-api/tests/server.rs`: two M89 TestServer
  routes, `/defer.js` + `/page-defer.html` (fixture only).
- Temporary, deleted after the run (NOT shipped):
  `crates/veyra-engine-api/tests/todomvc_h4_probe.rs` — the H4
  engine probe (2 tests: bundle-through-engine + minimal
  construct). Its output is quoted in §4.1 and §5.5; the file
  itself is gone so it cannot affect the battery.

No engine code changed. No new crates. No pin changes. No
M71 probe-script edits.

## §3. Gates

Gate 1 (diagnostic, both drivers, standalone, exit 0):

- CDP `diag-todomvc-cdp.mjs` — run 1 (before the H2-marker and
  H4-gate fixes): H1 eliminated, H2 proven (markerless — see
  §5.2), H3 inconclusive (transient navigate failure, §5.4), H5
  eliminated, H4 not-run. Run 2 (final scripts): **H1
  eliminated, H2 proven (marker `'fired'`), H3 eliminated
  (retries 1), H5 eliminated, H4 inconclusive** (driver-level
  ceiling, §1.3).
- BiDi `diag-todomvc-bidi.mjs` — run 1: H1 eliminated,
  H2 proven (markerless), H3 inconclusive (same transient
  navigate failure, no retry yet), H5 eliminated, H4 not-run.
  Run 2 (final scripts): **H1 eliminated, H2 proven (marker
  `'fired'`), H3 eliminated (retries 1), H5 inconclusive
  (navigate timeout, §5.4), H4 inconclusive** (navigate failure
  after the H5 timeout, §5.4).

No Gate 1b (H3 was not broken, nothing to fix) and no Gate 1c
(H1 eliminated — the app does not mount, so no green mount
probe exists to keep). Per §2.4 the diagnostic scripts stay
diagnostic-only and do NOT join the regression glob.

## §4. Unit + integration tests

- `cargo test -p veyra-engine-api --test todomvc` — **2/2**
  (H3 end-to-end: text `"inline,defer"`, no script errors, no
  resource errors, `/defer.js` in `loaded_resources()`; H2
  seam: `tick_js` fires the timer, exactly 1 script error
  containing `"timer-boom"`, engine still works).

### §4.1 H4 engine probe (temporary, deleted after the run)

`M89_BUNDLE_PATH=~/workspace/m89-logs/app.bundle.js
RUST_MIN_STACK=67108864 cargo test -p veyra-engine-api --test
todomvc_h4_probe` — **2/2**, output (abridged):

- `typeof document.createElement('div').style` →
  `String("undefined")`.
- `"animation" in document.createElement('div').style` →
  `Err(JsError { message: "TypeError: right-hand side of 'in'
  should be an object, got undefined" })` — the exact bundle
  error, reproduced in one line.
- Bundle through the engine: `script_errors` after load =
  `["TypeError: right-hand side of 'in' should be an object,
  got \`undefined\` (script:0:2:236793)\n    at hr
  (script:0:2:29533)\n    at <main> (script:0:2:29912)\n
  at a (script:0:2:190258)\n    at <main>
  (script:0:2:177931)\n    at a (script:0:2:190258)\n
  at <main> (script:0:2:191167)\n    at <main>
  (script:0:2:236789)\n    at <main> (script:0:2:236793)"]`,
  children 0; six `tick_js` rounds: `fired=0` every round,
  same single error, children 0; final children 0, h1 0.

Note: the first probe run aborted with a test-thread stack
overflow (Boa recurses deeply over the 237 KB minified bundle);
`RUST_MIN_STACK=67108864` fixed it. That is a test-harness
stack limit, not an engine finding — the debug server binary
evaluated the same bundle fine in the driver runs (it threw
the same TypeError, recorded in-engine).

## §5. Deviations, corrections, and bugs found by testing

### §5.1 H1 is eliminated — the M71 probe was not the (whole) story

H1 was the most likely hypothesis (structural: DCL precedes
scripts, §0.1). It is WRONG as the cause: on both drivers, goto
~3.0–3.4 s, `readyState` complete at ~3.1–3.4 s, then 30 polls
over 60 s — `.todoapp` children 0 and `<h1>` 0 in every poll,
with zero page/console errors. The app genuinely does not mount
even when properly waited for. The M71 follow-up's early
sampling was a real methodology flaw (§0.1 stands), but fixing
the wait does not fix the mount. DCL-before-scripts stays.

### §5.2 The first H2 verdict was under-evidenced (script bug, fixed)

The first diag runs proved H2 ("no pageerror arrived") WITHOUT
proving the timer had fired at all — if the timer never fired,
there would also be no pageerror. Fixed by adding the marker:
the timer writes `'fired'` to `#t` before throwing, and the
verdict now requires `marker === 'fired'`. Final runs: marker
`'fired'` on both drivers, zero driver-visible errors — the
surfacing gap is now airtight. The CDP actor DOES pump timers
on its idle loop (`actor.rs:2410`, M32); BiDi shares the same
`EngineActor`, so both drivers tick. The engine-level H2 test
independently proves the recording side.

### §5.3 H4-gate reading (plan clarification, recorded)

The plan's §2.1.6 gates H4 on "H1–H3 eliminated". Read
literally, a proven H2 would block H4 forever — but H2's
verdict is about error SURFACING, not causation: a proven H2
explains the silence, never the non-mount. The scripts
implement the gate as "H1 and H3 eliminated as causes, H2
settled either way" (see the comment in both scripts). This is
a clarification, not a scope change: H4 still ran only after
H1 and H3 were eliminated, and only the engine-level probe
could decide it.

### §5.4 Local-navigate transport flake (observed, not a finding)

The first `/h3` navigate fails with `network error: I/O error:
client error (SendRequest)` on the FIRST attempt in 4/4 diag
runs (both drivers, both script versions); one retry always
fixes it. `/h2` never fails; `/h5` and `/h4` failed once each
on BiDi run 2 (an `/h5` navigate timeout of 30 s, then an `/h4`
SendRequest failure — plausibly the timeout left the connection
in a bad state). Unproven hypothesis: node closes the idle
keep-alive after its 5 s default, and Veyra's client reuses the
dead connection — the H2 step sleeps 10 s between the `/h2`
fetch and the `/h3` fetch, which fits. The scripts now retry
once and record the count. This is diagnostic-script flake, not
a shipped-gate failure (the scripts are not in the glob), and
not an M89 finding — but it is the same shape as a real
keep-alive reuse bug, worth one look if it ever bites a gate.

### §5.5 Research correction (recorded)

The 2026-11-17 research note §5 said "`element.style` ADA
sebagai objek snapshot mirip `CSSStyleDeclaration`
(`bindings.rs:3677`)". That is WRONG: :3677 is
`getComputedStyle`'s snapshot object, not `Element.style`.
There is no `Element.style` accessor anywhere in the tree
(the only `"style"` in `bindings.rs` is the `<style>` element's
own attribute list). The minimal construct in §4.1 proves it
directly (`typeof ... === "undefined"`). The research note's
conclusion ("bukan jalur mount") is therefore inverted:
`Element.style` IS the mount path — React reads it at module
top level before any render.

### §5.6 What the bundle code actually does (read from the bytes)

`app.bundle.js` (236,914 bytes, matches the research figure):
`Ut = !("undefined"==typeof window || void 0===window.document
|| void 0===window.document.createElement)` (true in Veyra);
`mr={}` then `Ut && (mr=document.createElement("div").style,
...)`; `function hr(e){...for(t in n)if(n.hasOwnProperty(t)&&t
in mr)return pr[e]=n[t];...}`; module top level calls
`hr("animationend")` etc. immediately. In a browser `mr` is
the div's `CSSStyleDeclaration` and `t in mr` is a normal
feature check; in Veyra `mr` is `undefined` and the `in`
throws. The entry
`(0,e.createRoot)(document.getElementById("root")).render(...)`
is the last expression of the bundle (col 236789–236793) and is
never reached. The stack in §4.1 is the whole story.

## §6. Verification (builder runs, `~/workspace/m89-logs/`,
WIB; M88 parent baselines in brackets)

Builds: `cargo build --offline` debug + release, exit 0 both
(cached rebuilds, 3.24 s / 0.97 s — no engine code changed).

Battery (`run-battery.sh`, 04:16–04:29 UTC, ~13 min): default
**1394/0**, real-text **1414/0**, no-default **1394/0**, stub
**52/0**, true-no-default **71/47** (failure set byte-identical
to M88, diff empty), fuzz **2000/2000** slowest 10,928 µs,
M11 ✓✓. Cross-check: 1394+1414+1394+52+71 = **4325 passed** /
47 failed = M88 4319/47 + 6 (2 new engine tests × 3 phases) —
closes exactly.

Regressions: the first run read **93/93** — the two diag scripts
had joined the glob automatically via their `cdp-` /
`puppeteer-` prefixes. Per §2.4 they must NOT be in the glob
(they exit 0 regardless of verdict, i.e. they assert nothing),
so both were renamed to `diag-todomvc-cdp.mjs` /
`diag-todomvc-bidi.mjs` (no glob prefix) and the suite re-run:
**91/91, fail=0** [M88: 91/91]. Raw: **9/9**. Gate 3:
**23/23**. Probes (regression logs): **11/11 both drivers**,
`firstFailure: null` on all 11 sites each; the M71 checklist
lines are unchanged (`scrollTo`/`scrollIntoView` still
`"function"`; no TodoMVC-mount key exists).

Open items (not in M89 scope):

- **`Element.style` (the H4 follow-up, named):** implement
  `Element.style` as a `CSSStyleDeclaration`-like object
  (read/write of the `style` attribute at minimum — React only
  READS it here, `t in mr` + property reads; a full live
  style object is a bigger milestone). Once it exists, the
  TodoMVC example should mount; re-run the H1 live probe as
  the gate. Until then the app cannot mount, by construction.
- **H2 exception surfacing (named follow-up):**
  `Engine::script_errors()` → BiDi `log.entryAdded` (type
  `"exception"`) + CDP `Runtime.exceptionThrown`. Until it
  exists, every script-eval throw is silent to both drivers —
  the exact silence M71 observed. This is the single most
  valuable observability fix for the next diagnosis.
- **Post-mount `base.js` gap (pre-existing, §0.4):**
  `.dataset` + `insertAdjacentHTML` do not exist; Learn will
  throw after `learn.json` loads, i.e. AFTER mount. A separate
  milestone, only relevant once `Element.style` lands.
- **Local-navigate SendRequest flake (§5.4):** 4/4 first-attempt
  `/h3` failures + one BiDi `/h5` timeout; retry masks it in
  the diag scripts. Worth one look if a shipped gate ever
  shows it.
- Still no `DOMException`; still no `MessageChannel` /
  `setImmediate` (proven not blockers); `hashchange` still
  absent (H5 eliminated anyway).

## §7. Parent verification (own runs, `~/workspace/m89-logs-v/`)

**Builds:** `cargo build --offline` debug + release, exit 0 both
(cached rebuilds — no engine code changed in M89).

**Unit:** `cargo test -p veyra-engine-api --test todomvc` — **2/2**
(matches builder).

**Gate 1 CDP (parent's own run, exit 0):** H1 eliminated (goto
3,167 ms, complete 3,178 ms, 30 polls over 60 s — children 0,
h1 0 in every poll, zero page/console errors), H2 proven (marker
`'fired'`, zero driver-visible errors local + live), H3 eliminated
(text `"inline,defer"`, retries 1), H5 eliminated, H4
inconclusive (driver-level ceiling, §1.3). Verdicts identical to
the builder's final run.

**Gate 1 BiDi (parent's own run, exit 0):** H1 eliminated (goto
2,811 ms, 30 polls all 0), H2 proven (marker `'fired'`), H3
eliminated (retries 1), H5 **inconclusive** (navigate timeout
30 s), H4 **inconclusive** (SendRequest failure after the H5
timeout). This matches the builder's final BiDi run exactly —
including the §5.4 flake cascade. The H5 verdict stands on the
CDP run (eliminated); the BiDi inconclusive is a transport flake,
not evidence about H5.

**Independent H4 proof (parent, not the builder's probe):**
`./target/debug/veyra js-eval "typeof
document.createElement('div').style"` → `String("undefined")`;
`"animation" in document.createElement('div').style` →
`TypeError: right-hand side of 'in' should be an object, got
undefined` — the exact bundle error, reproduced in one line from
the parent's own binary. The root cause does not rest on the
builder's word. The grep behind it is also parent-checked: the
only `"style"` in `bindings.rs` is the `<style>` element's own
attribute list (:1972) and `getComputedStyle`'s snapshot (:3677)
— no `Element.style` accessor exists anywhere in the tree.

**Battery (parent re-run; the first attempt was killed by VM
restart #15 mid-realtext — full re-run from scratch, never a
partial tally):** default **1394/0**, real-text **1413/1**,
no-default **1394/0**, stub **52/0**, true-no-default **71/47**,
fuzz **2000/2000** slowest 11,906 µs, M11 ✓✓. The single
real-text failure is the known flake
`text::real::resolve_microbench::microbenchmark_split_sane`
(it passes in isolation, 1/1, re-run by the parent) — the
builder's run was clean 1414/0. TND failure set byte-identical
to M88 (diff empty). Cross-check: 1394+1413+1394+52+71 = **4324
passed / 48 failed** = M88 4319/47 + 6 (2 new engine tests × 3
phases) with the flake accounting for the −1 passed / +1 failed
— closes exactly.

**Regressions: 91/91, fail=0** (zero `todomvc` mentions in the
run log — the diag scripts are correctly outside the glob).
**Raw: 9/9. Gate 3: 23/23. Probes: 11/11 both drivers**
(22 `"firstFailure":null` lines across the two modern-probe
logs).

### §7.1 Adjudications

1. **The §5.3 H4-gate reading is sound.** H2's verdict is about
   error surfacing, never about causation — a proven H2 explains
   the silence, not the non-mount. The scripts' gate ("H1 and H3
   eliminated as causes, H2 settled either way") is the correct
   reading of the plan, and H4 ran only after H1 and H3 were
   eliminated. Recorded as a clarification, not a scope change.
2. **The §5.4 SendRequest flake reproduced in the parent's own
   runs** — H3 needed 1 retry on BOTH drivers, and the BiDi run
   showed the full cascade (H5 navigate timeout → H4 SendRequest
   failure). The keep-alive hypothesis (node closes the idle
   connection after 5 s; Veyra's client reuses the dead one)
   remains unproven — it fits the timing (the H2 step sleeps
   10 s before the H3 fetch) but no packet-level evidence was
   collected. It is diagnostic-script flake, not a shipped-gate
   failure, and it stays an open item: worth one look if a
   shipped gate ever shows it.
3. **The §5.5 research correction stands and is parent-verified.**
   The 2026-11-17 note's claim ("`element.style` ADA") was
   wrong; the correction inverts its conclusion — `Element.style`
   IS the mount path, read at React's module top level before any
   render. No skill or note still carries the old claim (the
   note itself is a dated research artifact; the correction lives
   here and in the M89 record).
4. **No Gate 1b, no Gate 1c, no COMPATIBILITY feature claim.**
   H3 was not broken (nothing to fix); H1 was eliminated (no
   green mount probe exists to keep). M89 ships zero behaviour
   change — the wrap-up records a one-line diagnosis note, not a
   feature. The two new engine tests are permanent: the H3 test
   is the end-to-end external-defer proof §0.3 said did not
   exist; the H2 test pins the `script_errors()` seam the
   exception-surfacing follow-up will build on.

### §7.2 Open items (carried from §6, unchanged)

- **`Element.style` follow-up (named, the next mount blocker):**
  implement `Element.style` as a `CSSStyleDeclaration`-like
  object (read/write of the `style` attribute at minimum —
  React only READS it here). Once it exists, re-run the H1 live
  probe as the gate; the app should mount. Until then the app
  cannot mount, by construction.
- **H2 exception surfacing (named):**
  `Engine::script_errors()` → BiDi `log.entryAdded` (type
  `"exception"`) + CDP `Runtime.exceptionThrown`. Until it
  exists, every script-eval throw is silent to both drivers.
- **Post-mount `base.js` gap:** `.dataset` +
  `insertAdjacentHTML` missing; Learn throws after `learn.json`
  loads, i.e. AFTER mount. Separate milestone, only relevant
  once `Element.style` lands.
- **SendRequest flake (§5.4):** see §7.1(2).
- Still no `DOMException`; still no `MessageChannel` /
  `setImmediate` (proven not blockers); `hashchange` still
  absent (H5 eliminated anyway).
