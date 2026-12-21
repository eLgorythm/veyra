# M81 — `XMLHttpRequest`: Evaluation

## §1 — What was built

M71 probe gap #3: `XMLHttpRequest` (async only, Tier 1), in
`veyra-js` — a new module `crates/veyra-js/src/xhr_bindings.rs`
(~1,100 lines), a two-field addition to `EventState`, four
`pub(crate)` visibility bumps in `bindings.rs`, and the
absence-test + doc-comment updates. No engine change: XHR reuses
the `fetch()` host hook (`FetchHook`), so there is no second HTTP
client, no second cache/cookie/redirect path.

### 1.1 Where the state lives, and why

Per instance, in `XhrData { state: Rc<RefCell<XhrState>> }`
(`xhr_bindings.rs`): readyState, method, resolved URL, request
headers, username/password (stored, ignored), status,
statusText, response headers/body/URL, responseType, timeout,
withCredentials, the listener map, the `on*` handler map, the
`generation` counter, and the `send_flag`. Plain Rust data only —
listener callbacks live in `__veyra_refs` under `__cb_<ref>` (the
window-listener pattern, M24), and the XHR object itself under
`__xhr_<id>` (the `__mo_<id>` pattern), so the empty `Trace`
impl is sound and the delivery job can find the object by id.

Why native data and not `HostState`: XHR state is per-instance
and unbounded in count (a page can hold many XHRs); `HostState`
holds per-runtime singletons (fetch hook, listeners for the
window). The `MutationObserver` precedent is the same shape
(`ObserverData { id }` + state in the observer registry); XHR
keeps its state on the instance instead of a registry because
nothing else needs to look an XHR up by id except its own
delivery job, which holds the `Rc` directly.

### 1.2 The async-observability mechanism (§1.3 of the plan)

`send()` runs the hook inline — blocking, exactly like
`fetch()` — and captures the outcome (`Ok(FetchResult)` or
`Err(String)`). The state transitions (2 → 3 → 4) and the events
are enqueued as ONE `GenericJob` (`schedule_xhr_delivery`) and
fire on `drain_jobs`. Immediately after `send()` returns,
`readyState` is still 1 (OPENED). A driver `evaluate`
afterwards sees 4, because the engine drains jobs between
evaluates.

The delivery job (`deliver_xhr_outcome`) runs the steps
sequentially — 2 (headers/status visible), 3 (body visible), 4
+ `load` + `loadend` on success; 4 + `error` + `loadend` on
failure — and re-checks a per-instance `generation` counter
before each step. `open()` and a cancelling `abort()` bump the
generation, so a job whose object was reset or cancelled stops
silently. Each step applies its transition under one short
`borrow_mut`, drops the borrow, then dispatches — so a listener
that calls `open()` / `abort()` / `send()` re-entrantly never
hits a `RefCell already borrowed` panic (the job observes the
generation change on its next check and stops).

Proven, not asserted: the /slow gate endpoint delays the
response 300 ms; `send()` blocks ~307–311 ms in the inline hook
and STILL returns with `readyState` 1 (both drivers). If the
transitions fired synchronously inside `send()`, the state
would already be 4.

### 1.3 Events: a real EventTarget on a non-node

XHR instances are `EventTarget`s with their own listener map
(`addEventListener` / `removeEventListener` / `dispatchEvent`,
dedupe by listener + type + capture, `once` supported, snapshot
before invoking, throwing listeners recorded as script errors
without stopping the rest — the window/node dispatch pattern).
`on*` handlers are entries in the same map (the
`window.onpopstate` pattern), so they fire in registration
order with `addEventListener` listeners; re-assigning replaces,
setting `null` / a non-function clears.

Events are real `Event` objects (`wrap_event`). `event.target`
/ `event.currentTarget` are the XHR: `EventState` gained two
fields, `target_xhr_id` / `current_target_xhr_id` (`bindings.rs`),
because XHR is neither a node nor the window and cannot live in
`target` / `current_target` (`Option<NodeRef>`). The accessors
look the object up in `__veyra_refs` (`__xhr_<id>`).
`currentTarget` is cleared when the dispatch ends; `target`
stays set (spec). Proven by the unit test
(`e.target === x` in the `load` handler).

### 1.4 The three plan corrections (parent-verified vs WHATWG)

The M81 plan's first draft was wrong in three places; the
parent verified the corrections directly against the WHATWG XHR
Standard (living standard, read 2026-11-13) and the builder
implemented the corrections, not the draft. The plan doc itself
was corrected (§0 + the affected lines), so the record is
straight. The corrections:

1. **`abort()` (spec §3.5.7).** Before `send()` (OPENED, send
   not invoked) = NO-OP — state stays OPENED, no event. After
   DONE = back to UNSENT (0), response becomes a network error,
   silently, with NO `readystatechange`. After `send()` before
   drain = DONE + readystatechange + `abort` + `loadend`, no
   `load` / `error`. (The draft said "back to UNSENT +
   readystatechange" before send and "no-op" after DONE — both
   wrong.)
2. **`loadend` is MANDATORY in Tier 1** (§3.5.6, §3.7): it
   always pairs with `load` / `error` / `abort`. One more
   dispatch in the same delivery batch, not a separate enqueue.
   (The draft said "optional".)
3. **`open()` forbidden methods + sync throw.** `CONNECT` /
   `TRACE` / `TRACK` throw `SecurityError` (§3.5.1 step 3; the
   method normalization upper-cases them, so lowercase
   spellings throw too). Sync XHR (`async=false`) throws
   `InvalidAccessError` unconditionally in Tier 1 — a deliberate
   deviation, stated exactly: the spec throws only when
   `timeout != 0` or `responseType != ""` (§3.5.1 step 9), so
   with timeout 0 and responseType "" a sync XHR is allowed by
   the spec (deprecated, not recommended, but not a throw);
   Veyra has no separate blocking path for sync XHR, so it
   throws instead of pretending. Bonus (same research pass):
   the `withCredentials` setter throws `InvalidStateError`
   when the state is not UNSENT / OPENED or `send()` was
   already invoked (§3.5.4).

### 1.5 Files changed

| File | Change |
|---|---|
| `crates/veyra-js/src/xhr_bindings.rs` | **New** (~1,100 lines): `XhrState` / `XhrData`, constructor + prototype, `open` / `send` / `abort` / `setRequestHeader` / `getResponseHeader` / `getAllResponseHeaders` / `addEventListener` / `removeEventListener` / `dispatchEvent`, accessors, `on*` handlers, delivery job |
| `crates/veyra-js/src/bindings.rs` | `EventState` + `target_xhr_id` / `current_target_xhr_id` + accessor branches; `syntax_error`, `resolve_url_input`, `reason_phrase`, `parse_listener_options` → `pub(crate)`; `install_globals` calls `install_xml_http_request` |
| `crates/veyra-js/src/lib.rs` | `mod xhr_bindings;` (js-gated); doc comment: XHR moves from absent to present |
| `crates/veyra-js/src/runtime.rs` | Absence test: `"XMLHttpRequest"` removed (`WebSocket` stays) |
| `crates/veyra-js/tests/xhr.rs` | **New**: 19 unit tests |
| `crates/veyra-devtools/tests/client/cdp-xhr.mjs` | **New**: Gate 1 (CDP) |
| `crates/veyra-bidi/tests/client/puppeteer-xhr-bidi.mjs` | **New**: Gate 1 (BiDi) |
| `docs/M81_PLAN.md` | §0 correction block + corrected abort / loadend / open / withCredentials lines |
| `docs/XHR_EVALUATION.md` | This file |

## §2 — The gate scripts (Gate 1)

Both scripts serve a local fixture server (127.0.0.1, no live
sites) with `/ok` (200 `hello-xhr`, `X-Test: yes`), `/echo`
(POST body echo), `/headers` (request headers as JSON), `/404`
(404 `not-here`), `/slow` (200 after 300 ms), and `/` (the
fixture page). The 10 assertion groups (plan §3, with the
corrected assertion 10):

1. `typeof XMLHttpRequest === "function"`,
   `new XMLHttpRequest() instanceof XMLHttpRequest`, constants.
2. `open("GET", "/ok")` → `readyState === 1`.
3. `send()` returns with `readyState` STILL 1 (same script turn).
4. Poll: `readyState === 4`, `status === 200`,
   `statusText === "OK"`, `responseText === response ===
   "hello-xhr"`, `responseURL` ends with `/ok`.
5. `getResponseHeader("X-Test") === "yes"` (and case-insensitive),
   `getAllResponseHeaders()` contains `x-test: yes`.
6. POST `/echo` → `"ping"`; `/headers` confirms `X-Hello`
   arrived.
7. 404: `status === 404`, body `not-here`, `load` fired (not
   `error`).
8. Cross-origin `http://example.com/`: `error` fires,
   `status === 0`, `responseText === ""`, `readyState === 4`,
   `loadend` pairs with `error`. The same-origin rejection
   happens before the hook runs — no live request is ever made.
9. Throws: `send()` before `open()` → `InvalidStateError`;
   sync `open()` → `InvalidAccessError`; `setRequestHeader`
   before `open()` → `InvalidStateError`;
   `responseType = "arraybuffer"` → `InvalidStateError`;
   `open("CONNECT", …)` → `SecurityError`;
   `withCredentials` after `send()` → `InvalidStateError`.
   (Errors are `TypeError`s whose message carries the name —
   the codebase has no `DOMException` constructor; the gates
   match on `e.message`, like the `node_dispatch` /
   `window_events` tests.)
10. `abort()` spec behavior: before `send()` = no-op (stays 1,
    no event); after DONE → 0 with no event; after `send()`
    (before drain) → 4, `abort` + `loadend` fire, `load` does
    not. Plus `loadend` pairing asserted in the /ok flow.

**Results (builder, debug binary):** CDP `cdp-xhr.mjs` exit 0,
45 OK lines, `/slow` send() blocked 311 ms;
BiDi `puppeteer-xhr-bidi.mjs` exit 0, 45 OK lines, `/slow`
send() blocked 307 ms. Both re-run after the spec corrections
with the corrected assertions (the first runs, pre-correction,
were also green on the draft assertions — the corrections
changed behavior, not just tests).

## §3 — Unit tests (Gate 2, part 1)

`crates/veyra-js/tests/xhr.rs` — **19 tests, 19 passed**
(`cargo test -p veyra-js --test xhr`, 0.23 s):

- Constructor + constants (ctor + instance), default properties
  (`readyState` 0, `status` 0, `responseType` `""`, `timeout` 0,
  `withCredentials` false, `upload` undefined).
- `open()` → 1 + synchronous `readystatechange`.
- §1.3 rule: `send()` returns with `readyState` 1; after
  `drain_jobs()` → 4 / 200 / `"OK"` / `"hello-xhr"` /
  `responseURL`; events `1,2,3,4`; `load` fires with
  `e.target === x`; `loadend` pairs with `load`.
- 404 = `load`, not `error`; network error = `error` + `loadend`,
  status 0; cross-origin = `error`, hook never ran.
- Throws: send before open, sync open, header before open, bad
  responseType, non-string body, bad method, unresolvable URL,
  second `send()` while queued.
- Forbidden methods (`CONNECT` / `TRACE` / `TRACK` + lowercase)
  → `SecurityError`.
- `withCredentials` setter validation (UNSENT/OPENED ok; after
  send / after DONE → `InvalidStateError`).
- POST echo + headers (incl. `X-A: 1, 2` appending).
- Header APIs (before headers: `null` / `""`; case-insensitive;
  `Set-Cookie` → `null`; `getAllResponseHeaders` contents).
- `addEventListener` + `on*` both fire, in registration order
  (`rs1,rs2,rs3,rs4,listener,handler`); handler re-assignment
  replaces.
- `abort()` all three arms: before send = no-op (stays 1, no
  event); after send = DONE + `abort` + `loadend`, no `load`,
  queued job stops; from a state-2 `readystatechange` listener
  = stops the delivery (status 0, no `load`); after DONE = 0
  silently (no event).
- Re-open resets (status/body cleared, then 404 on the new URL).
- `timeout` / `withCredentials` stored (request still completes).
- `dispatchEvent` + `removeEventListener` on an XHR.

## §4 — Zero drift (Gate 2, part 2)

Parent battery, own run 2026-11-13 11:02–11:19 WIB
(`~/workspace/m81-logs-v/`, drivers copied from the builder's
with `L=` updated in all four, diff-verified):

| Phase | Passed | Failed |
|---|---|---|
| default | 1258 | 1 |
| real-text | 1278 | 1 |
| no-default | 1258 | 1 |
| stub | 45 | 0 |
| true-no-default | 70 | 47 (baseline, unchanged) |

M11 hashes unchanged (style + geometry ✓✓). Fuzz 2000/2000,
0 panics, slowest iteration 10,483 µs. Cross-check sum
3909/50 = M80's 3855/47 + 54 passed + 3 failed. The +54 is
exactly 18 per phase: 19 new XHR tests, minus the one stale
test flipping from pass (M80) to fail (M81) — see §7.3.

The three failures are the SAME stale test in all three
phases: `xml_http_request_still_reference_error`
(`crates/veyra-engine-api/tests/resources.rs:184`), which
asserts `new XMLHttpRequest()` throws `ReferenceError`. The
builder updated the veyra-js absence test but missed this
one. Parent removed it (§7.3) and re-ran the file: **9/0
default, 9/0 real-text** — battery effectively clean.

Regressions (parent, started 12:24 WIB, finished 12:33):
**77/77, fail 0** — runner tally `REGRESSIONS: pass=77
fail=0` AND all 77 per-script logs verified (incl. both M71
probe drivers: 11/11 sites `firstFailure: null` each;
checklist `typeof XMLHttpRequest` = `"function"`,
`WebSocket` still "not defined" — M82's job). Raw **9/9**
(`ALL STEPS OK` per file). Gate 3 **23/23** (6 CDP
`{"ok":true}`, 17 BiDi `ALL STEPS OK`). Suite baseline is
now 77 (75 + 2 XHR scripts).

## §5 — BiDi probe re-run (the M71 payoff)

The BiDi probe script (`puppeteer-modern-probe-bidi.mjs`) re-run
verbatim after the build: **11/11 `load` PASS** (M80: 11/11
PASS), `firstFailure: null` on every site, and the API
checklist now shows **`"typeof XMLHttpRequest":"function"`** (M71:
ReferenceError). Probe log:
`~/workspace/m81-logs/probe-bidi.log`. (The CDP probe re-run is
optional for M81 per the plan — the BiDi one is the checklist
carrier; the builder ran BiDi only.)

## §6 — What stays open (non-goals, restated)

- Sync XHR (always throws `InvalidAccessError` — deliberate
  deviation, §1.4.3).
- `responseType` beyond `""` / `"text"`; `upload` + progress
  events; `timeout` enforcement; forbidden-header filtering
  (spec drops forbidden headers silently — Tier 1 does not
  filter at all); `getAllResponseHeaders` sorting;
  Basic-auth via `username` / `password`; `send()` with
  `FormData` / `Blob` / `Document` / `ArrayBuffer` bodies
  (M83 unlocks `FormData`).
- CORS (nothing — same-origin only, per M8).
- `overrideMimeType`.
- The `withCredentials` setter validation is in; the
  `timeout` setter's sync-only `InvalidAccessError` is
  unreachable in Tier 1 (sync always throws first).
- `responseType = "json"` / `"document"` parsing is Tier 2
  (M83 research note §2.5: json returns the parsed value or
  null; document needs HTML/XML parsing with scripting off).
- Do NOT upgrade puppeteer-core to 25.17.0 during M81 — stay on
  25.16.0; upgrade after M81 is green, then re-run the M62
  cache, M38/M67 keyboard/input, M42 cookies, and M60/M61
  intercept gates (research
  `research-2026-11-13-xhr-puppeteer-25.17.md` §1).

## §7 — Parent verification

### 7.1 What the parent did

The builder's own verification was cut short by a runtime
restart (~09:35 WIB) that killed its battery mid-default-phase
and ended the builder agent at its interim report — so the
parent re-ran the whole verification from scratch, in its own
log dir (`~/workspace/m81-logs-v/`), and read the code and the
eval doc instead of trusting the builder's numbers:

- Own builds: debug + release, `cargo build --offline`,
  both exit 0 (incremental — cargo confirmed the tree fresh
  against the builder's 09:29/09:31 binaries).
- Own unit tests: `cargo test -p veyra-js --test xhr` →
  **19/19, 0.27 s** (`unit-xhr.log`).
- Own Gate 1 runs: CDP `cdp-xhr.mjs` → **45/45, exit 0**;
  BiDi `puppeteer-xhr-bidi.mjs` → **45/45, exit 0**
  (`gate1-cdp-xhr.log`, `gate1-bidi-xhr.log`). /slow on both
  drivers: `send()` blocked **307 ms** and returned with
  `readyState` still 1 — the §1.2 rule, reproduced.
- `abort()` implementation read directly
  (`xhr_bindings.rs:694-760`): spec-exact on all three arms
  — UNSENT no-op, OPENED-not-sent no-op, DONE → UNSENT
  silently with response cleared and no event, sent /
  mid-delivery → generation bump, DONE,
  readystatechange + `abort` + `loadend`, no `load`.
- Eval §§1–6 read in full. §1 is thorough and honest; the
  one wording nit (§5's checklist key) is fixed in place.
- Own battery, regressions, raw, Gate 3 — §4.

### 7.2 The two-run Gate 1 history (recorded, not hidden)

Gate 1 ran TWICE in the builder's hands. The first run
(~09:22, 33 assertions) ran the OLD plan's abort behavior,
pre-correction. The corrected re-run (~09:31) has 45
assertions and adds: loadend pairing (load + error paths),
CONNECT throws, withCredentials-after-send throws,
abort-before-send no-op. The parent's own runs (above) are
the corrected 45-assertion scripts, 45/45 on both drivers.
The 33-assertion run is superseded, not counted.

### 7.3 The stale test the builder missed (parent fix)

Battery showed exactly one failure in each of the three
main phases, the same test:
`xml_http_request_still_reference_error`
(`crates/veyra-engine-api/tests/resources.rs:184`). It
asserts `new XMLHttpRequest()` throws `ReferenceError` —
true in M80, false by design in M81. The builder updated
the veyra-js absence test (`runtime.rs:3501`) but missed
this engine-api one. This is a test bug, not an engine bug:
the test's assertion contradicts the milestone's entire
point.

Parent fix: the test is DELETED (the functionality it
used to guard-against is now covered by `xhr.rs` 19 tests
+ both gates). Re-runs of the file after the fix: **9/0
default, 9/0 real-text** (`resources-rerun-default.log`,
`resources-rerun-realtext.log`). The no-default phase runs
the same test binary via workspace feature unification, so
the deletion covers it too — no third re-run needed. The
battery is effectively clean; the §4 table keeps the
as-run 1-failure figures with this explanation rather than
rewriting history.

### 7.4 Adjudications

1. **§5 wording nit (fixed):** §5 said the checklist shows
   `"XMLHttpRequest":"function"`; the actual key is
   `"typeof XMLHttpRequest"`. Corrected in place.
2. **CDP probe not re-run (accepted):** the plan makes the
   CDP probe optional for M81; the BiDi probe is the
   checklist carrier and it is green 11/11 with the XHR
   flip. The parent's regression run also re-ran both probe
   drivers verbatim (11/11 `firstFailure: null` each) — the
   CDP checklist flip is confirmed there too.
3. **Gate 1 thresholds:** the plan's 45 assertions are met
   exactly on both drivers, parent-run. No corrected reading
   needed this time.

### 7.5 Verdict: PASS

M81 ships. `XMLHttpRequest` (async, Tier 1) is real:
constructor, open/send/abort, headers, events, loadend
pairing, and the three spec-corrected behaviors — all proven
by unit tests + both gates + the probe checklist flip, with
zero drift everywhere else (battery, 77 regressions, raw,
Gate 3, fuzz, M11). The two blemishes — a builder-missed
stale test and a one-word doc nit — are fixed on the record
above, not hidden. Next: M82 WebSocket. The puppeteer-core
25.16.0 → 25.17.0 upgrade (§6) happens AFTER M81 is green —
i.e. now — with the M62/M38/M67/M42/M60/M61 gate re-runs
it requires.
