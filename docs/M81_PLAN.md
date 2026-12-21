# M81 — `XMLHttpRequest`

## §0 — Why this milestone, and its number

> **KOREKSI 2026-11-13 (parent, verified directly against the
> WHATWG XHR Standard, xhr.spec.whatwg.org, read the same day;
> full note:
> `~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/research-2026-11-13-xhr-puppeteer-25.17.md`).
> The first draft of this plan was wrong in three places; the
> corrected text below REPLACES it — follow the corrections, not
> the original wording:**
> 1. `abort()` (§3.5.7): before `send()` = NO-OP (stays OPENED,
>    no event); after DONE = back to UNSENT (0), response becomes
>    a network error, WITHOUT `readystatechange`; after `send()`
>    before drain = DONE + readystatechange + `abort` + `loadend`.
> 2. `loadend` is MANDATORY in Tier 1 (pairs with `load` /
>    `error` / `abort`), not optional.
> 3. `open()`: methods CONNECT / TRACE / TRACK throw
>    `SecurityError`; sync XHR throws `InvalidAccessError` in
>    Veyra unconditionally — a deliberate deviation, stated
>    exactly (the spec throws only when `timeout != 0` or
>    `responseType != ""`). Bonus: the `withCredentials` setter
>    throws `InvalidStateError` when the state is not UNSENT /
>    OPENED or `send()` was already invoked.
> Gate 1 asserts the spec behavior (see the corrected assertion
> 10). Do NOT upgrade puppeteer-core to 25.17.0 during M81 —
> stay on 25.16.0; upgrade after M81 is green.

M80 (`document.readyState` + `a.href`) is built; parent verification
is in progress (battery running). This plan is written ahead so the
M81 builder can start the moment M80's §7 lands — no dead time
between milestones in the finish-everything queue.

El 2026-11-13 ~05:00: "Oke selesaikan dulu semua nya jangan lanjut
79 dulu". El 2026-11-13 05:01: "Tapi bab 4 skripsi jangan dulu".
So: M79 (Playwright-protocol) stays parked, Bab IV is excluded, and
the queue runs in the parent's order:

- M80 readyState + a.href — built, verifying
- **M81 — `XMLHttpRequest`** (this milestone)
- M82 WebSocket → M83 fetch-companion APIs → M84 crypto →
  M85 Canvas 2d → M86 SVG createElementNS → M87 calc()/CSS.supports
  → M88 scrolling → M89 TodoMVC diagnosis → M90 teardown →
  M91 fill redesign → M92 harness → M93 small fixes

M71 probe rank: XHR is gap #3 (Lightpanda host-implemented it, WPT
xhr 79.1% — read as reference only, AGPL, never copy). It is also
the gap most likely to unblock real pages: TodoMVC's `app.bundle.js`
and most framework code paths touch XHR or fetch; Veyra has fetch
but no XHR, and plenty of scripts still use XHR directly.

> **KOREKSI 2026-11-13 (riset harian, parent terverifikasi langsung
> terhadap xhr.spec.whatwg.org §3.5.1/§3.5.7): plan §2.1/§2.3 salah
> di tiga titik — koreksi ini MENGGANTIKAN teks plan lama, dan sudah
> dikirim ke builder sebagai follow-up.**
> 1. `abort()` sebelum `send()` = NO-OP (tetap OPENED, tanpa event).
>    `abort()` setelah DONE = kembali ke UNSENT (0), tanpa
>    readystatechange. `abort()` setelah send sebelum drain = DONE +
>    readystatechange + `abort` (+ `loadend`).
> 2. `loadend` WAJIB di Tier 1 (selalu berpasangan dengan
>    `load`/`error`/`abort`), bukan opsional.
> 3. `open()`: CONNECT/TRACE/TRACK → `SecurityError`. Sync XHR hanya
>    throw `InvalidAccessError` bila `timeout != 0` ATAU
>    `responseType != ""` — Veyra yang selalu throw adalah deviasi
>    disengaja, catat persis begitu. `withCredentials` setter throw
>    `InvalidStateError` bila state bukan UNSENT/OPENED atau `send()`
>    sudah dipanggil (murah, tambahkan).
> Puppeteer 25.17.0 (10 Nov 2026) rilis — driver-side saja, tanpa
> perintah BiDi baru; gate tetap pin 25.16.0 selama M81, upgrade
> setelah M81 hijau (lalu run ulang gate cache/keyboard/cookies/
> intercept). Detail: `hidden_files/research-2026-11-13-xhr-puppeteer-25.17.md`.

## §1 — Audit findings (parent, 2026-11-13)

### 1.1 XHR is deliberately absent today

- `crates/veyra-js/src/lib.rs:10`: the doc comment lists
  `XMLHttpRequest` among the deliberately absent names.
- `crates/veyra-js/src/runtime.rs:3501`: the absence test asserts
  `typeof XMLHttpRequest === "undefined"` and that calling it throws
  `ReferenceError`. **M81 must update this test** (remove
  `"XMLHttpRequest"` from the list; `WebSocket` stays until M82).
- M71 API checklist: `XMLHttpRequest` → ReferenceError on both
  drivers.

### 1.2 `fetch()` is the reuse model — and its honesty rule is the design

- `fetch()` is **synchronous under the hood, async to JS**
  (bindings.rs header comment, §"fetch() honesty"): the host hook
  runs inline, blocking the engine, and returns a genuine `Promise`
  (`Promise.resolve` / `Promise.reject`), so `.then` / `await`
  reactions run on `drain_jobs` like any other microtask. There are
  no concurrent in-flight fetches in M8.
- The host hook is `FetchHook`
  (`crates/veyra-js/src/runtime.rs:173-186`):
  `(url, method, headers, body) -> Result<FetchResult, String>`,
  where `FetchResult` = `{ status, headers, body, final_url }`.
  The engine installs a hook backed by its `ResourceLoader` — the
  same client, cache, cookies, redirect and TLS rules as navigation.
  Without a hook, `fetch()` rejects. M65 added POST string bodies.
- The binding is `fetch_binding` (bindings.rs:7048 wires the
  `fetch` global to it; the hook is read at :4098).
- **XHR reuses this hook.** No second HTTP client, no second
  cache/cookie/redirect path. XHR is a different JS API over the
  same host fetch.

### 1.3 The async-observability rule (the crux — read this)

If `send()` ran the hook inline AND fired the state transitions
synchronously inside `send()`, then immediately after `send()`
returns, `readyState` would already be 4. That is observably
wrong: every XHR script in existence reads `readyState === 1`
right after `send()`, and polls or waits for 4.

So M81 follows fetch's honesty model exactly:

- `send()` runs the hook inline (blocking, like fetch) and captures
  the outcome (success `FetchResult` or error string).
- The state transitions (2 → 3 → 4) and the events
  (`readystatechange`, `load` / `error`) are **enqueued onto the
  Boa job queue** and fire on `drain_jobs` — never synchronously
  inside `send()`. Immediately after `send()` returns, `readyState`
  is still 1 (OPENED). A driver `evaluate` afterwards sees 4,
  because the engine drains jobs between evaluates (proven by the
  fetch gates: `.then` reactions run across evaluates).
- The builder follows the existing callback-invocation patterns
  for host-triggered JS calls: timers (M32, `setTimeout` callbacks
  stored in `HostState` and invoked on tick) and MutationObserver
  (M23). Listeners registered via `onreadystatechange` properties
  AND `addEventListener` must both fire (M24 EventTarget machinery
  — the builder wires XHR instances into it the way `window` /
  `document` are wired, or states why a dedicated path is needed).

### 1.4 What exists to build on

- `URL` resolution + `resolve_url_input` (bindings.rs:3730, reused
  by M80's `a.href`) — XHR resolves its URL the same way, against
  the document URL.
- Same-origin rule: fetch is same-origin only (M8). XHR inherits
  it — a cross-origin URL is a network error (see §2.3), never a
  CORS preflight (no CORS is implemented or claimed).
- `VeyraUrl` parsing / `InvalidScheme` etc. — the same errors
  fetch surfaces as `TypeError` rejections surface in XHR as
  network errors (see §2.3), not as synchronous throws, except
  where the spec says `open()` itself throws (see §2.1).

## §2 — Design (builder implements; parent verifies)

### 2.1 Surface (Tier 1 — async only)

Constructor `XMLHttpRequest` (a real constructor: `new
XMLHttpRequest()`, `instanceof` works, prototype name
`XMLHttpRequestPrototype` per Boa convention — state the actual
name in the eval doc).

- `open(method, url, async = true, username?, password?)`:
  - `method` — any token; non-token characters → `SyntaxError`.
    Normalised to upper-case for the standard methods (spec).
    **KOREKSI:** `CONNECT` / `TRACE` / `TRACK` → `SecurityError`
    (spec §3.5.1 step 3; the normalization upper-cases them, so a
    lowercase spelling throws too).
  - `url` — resolved against the document URL; unresolvable →
    `SyntaxError` (thrown synchronously from `open`, per spec).
  - `async = false` (sync XHR) → throws `InvalidAccessError`
    unconditionally in Tier 1. **KOREKSI — deliberate deviation,
    stated exactly:** the spec throws only when `timeout != 0` or
    `responseType != ""` (§3.5.1 step 9); with timeout 0 and
    responseType "" a sync XHR in a Window is allowed by the spec
    (deprecated, not recommended, but not a throw). Veyra has no
    separate blocking path for sync XHR, so it throws instead of
    pretending. Do NOT write "the spec deprecates sync XHR" as
    the reason for the throw. Sync is a follow-up, not Tier 1.
  - `username` / `password` — accepted and stored; the hook has no
    auth parameter today, so they are IGNORED for the request and
    the eval doc says so (Basic-auth-via-URL is a follow-up; do NOT
    silently embed them in the URL).
  - Calling `open()` again resets the object to UNSENT→OPENED
    (spec: aborts any in-flight request, clears response).
  - `readyState` → 1 (OPENED) + `readystatechange` event, fired
    synchronously from `open()` (spec: the OPENED transition fires
    synchronously; only the send-time transitions are deferred —
    see §1.3).
- `setRequestHeader(name, value)`: only between `open()` and
  `send()`; otherwise `InvalidStateError`. No forbidden-header
  filtering in Tier 1 — documented deviation (follow-up). Multiple
  values for one name are appended with `", "` (spec).
- `send(body?)`:
  - `body` string → request body (M65 POST shape). `null` /
    `undefined` → no body. Any other type (`FormData` does not
    exist until M83, `Blob`/`Document`/`ArrayBuffer` do not exist)
    → `TypeError` thrown synchronously (honest: the type cannot be
    sent yet; M83 unlocks `FormData`).
  - GET / HEAD with a body: the body is dropped (spec: null).
  - `send()` before `open()` → `InvalidStateError`.
  - Runs the hook inline, captures the outcome, enqueues the
    transitions (see §1.3). Returns immediately with `readyState`
    still 1.
- `abort()` — **KOREKSI (spec §3.5.7; the first draft had the
  first two arms wrong):**
  - Before `send()` (state OPENED, `send()` not yet invoked):
    NO-OP — the state stays OPENED and no event fires.
  - After completion (DONE): back to UNSENT (0), response becomes
    a network error — silently, with NO `readystatechange` event.
  - After `send()` but before the queued transitions drain: cancels
    the queued outcome — `readyState` 4, `readystatechange` +
    `abort` event + `loadend`, `load` / `error` do NOT fire. (The
    hook already ran inline, so there is nothing in flight to
    cancel — the abort cancels the *delivery*, and the eval doc
    says so.)
- `getResponseHeader(name)`: case-insensitive; before HEADERS
  received → `null`; unknown header → `null`. `Set-Cookie` /
  `Set-Cookie2` → `null` (spec, always).
- `getAllResponseHeaders()`: before HEADERS received → `""`;
  otherwise `"name: value\r\n"` lines (hook order; spec sorts by
  name — documented deviation, follow-up).
- `timeout` (property, default 0): stored, **not enforced** —
  documented deviation. The synchronous host hook cannot be
  interrupted, so a timeout cannot fire mid-request. Tier 1 must
  NOT claim otherwise.
- `withCredentials` (property, default false): stored, no-op —
  same-origin only, so there is nothing to credential. **KOREKSI:**
  the setter throws `InvalidStateError` when the state is not
  UNSENT / OPENED or `send()` was already invoked (spec §3.5.4).
  Documented.
- `responseType`: `""` / `"text"` supported (`response ===
  responseText`). Setting anything else throws `InvalidStateError`
  (documented deviation; `"json"` / `"arraybuffer"` / `"blob"` /
  `"document"` are Tier 2).

### 2.2 State + properties

- `readyState`: 0 UNSENT, 1 OPENED, 2 HEADERS_RECEIVED, 3 LOADING,
  4 DONE. Constants on the constructor AND the instance
  (`XMLHttpRequest.UNSENT`, `xhr.UNSENT` — spec has both).
- `status`: 0 while UNSENT/OPENED; the HTTP status once headers
  are received; 0 on network error.
- `statusText`: `""` while UNSENT/OPENED; the reason phrase once
  headers are received (the hook's `FetchResult` carries no reason
  phrase today — the builder uses the standard phrase table for the
  status code, or `""` if it cannot, and states which in the eval
  doc; it must NOT invent a phrase from the body).
- `responseText`: `""` while UNSENT/OPENED; the body as UTF-8
  lossy once LOADING/DONE (spec: returns `""` before LOADING —
  no throw). Throws `InvalidStateError` only when `responseType`
  is not `""` / `"text"` (unreachable in Tier 1, since setting
  those throws first).
- `response`: same as `responseText` for `""` / `"text"`.
- `onreadystatechange`, `onload`, `onerror`, `onabort`, `ontimeout`,
  `onloadstart`, `onprogress`, `onloadend` — handler properties (the
  `on*` pattern the engine already uses for other host objects;
  `load` / `error` / `abort` / `loadend` fire — `loadend` always
  pairs with one of the other three, KOREKSI §0; `timeout` /
  `progress` never fire in Tier 1 and the eval doc says so).
- `upload`: NOT implemented in Tier 1 (`undefined` — documented;
  accessing `xhr.upload.addEventListener` throws `TypeError`, which
  is honest absence). Progress events are Tier 2 with it.

### 2.3 Outcome mapping (hook result → transitions + events)

- Hook `Ok(FetchResult)` — including 4xx/5xx (the loader returns
  the response; navigation loads 404/5xx as documents per M39, and
  XHR follows the same rule: **a 404 is a `load`, not an `error`**):
  enqueue 2 (HEADERS_RECEIVED) → 3 (LOADING) → 4 (DONE), each with
  `readystatechange`; then `load` + `loadend` (**KOREKSI:**
  `loadend` is MANDATORY in Tier 1 — it always pairs with `load`,
  per spec §3.5.6; not optional). `status` / `statusText` / headers /
  body become visible from state 2 / 3 / 4 respectively.
- Hook `Err(_)` (network failure, TLS failure, cross-origin
  rejection, same-origin violation): enqueue 4 (DONE) +
  `readystatechange`, then `error` + `loadend` (mandatory, §3.7).
  `status` 0, `responseText` `""`. No `load` event. No exception
  thrown from `send()` (spec: network errors are events, not
  throws).
- Redirects: the hook follows them (same as fetch/navigation) and
  `FetchResult.final_url` is the final URL; `responseURL`
  returns it. (`responseURL` is Tier 1 — one getter, same value
  as `Response.url`.)

### 2.4 Non-goals (stay open, NOT smuggled into M81)

- Sync XHR (`open` with `async=false` throws — see §2.1).
- `responseType` beyond `""` / `"text"`; `upload` + progress
  events; `timeout` enforcement; forbidden-header filtering;
  `getAllResponseHeaders` sorting; Basic-auth via `username` /
  `password`; `send()` with `FormData` / `Blob` / `Document` /
  `ArrayBuffer` bodies (M83 unlocks `FormData`).
- CORS (nothing — same-origin only, per M8).
- `overrideMimeType`.

## §3 — Gates

### Gate 1 — the behavior (CDP + BiDi, new scripts)

New driver scripts (builder writes, same dirs as the M80 gate
scripts):

- `crates/veyra-devtools/tests/client/cdp-xhr.mjs` (Playwright /
  CDP) and `crates/veyra-bidi/tests/client/puppeteer-xhr-bidi.mjs`
  (Puppeteer / BiDi). Both serve a local fixture server
  (127.0.0.1, no live sites) with endpoints:
  - `/ok` — 200, `Content-Type: text/plain`, body `hello-xhr`,
    custom response header `X-Test: yes`.
  - `/echo` — echoes the POST body back, 200.
  - `/headers` — echoes the request headers received as JSON.
  - `/404` — 404 with body `not-here`.
  - `/slow` — 200 after a 300 ms server delay (proves `send()`
    returns while the outcome is still queued — see below).
- Assertions (each script):
  1. `typeof XMLHttpRequest === "function"`;
     `new XMLHttpRequest() instanceof XMLHttpRequest`.
  2. `open("GET", "/ok")` → `readyState === 1` immediately.
  3. `send()` returns with `readyState` STILL 1 (the §1.3 rule —
     the test asserts this synchronously in the same script turn).
  4. Poll (driver `evaluate`): `readyState === 4`,
     `status === 200`, `responseText === "hello-xhr"`,
     `response === responseText`, `responseURL` ends with `/ok`.
  5. `getResponseHeader("X-Test") === "yes"` (case-insensitive
     check with a different case), `getAllResponseHeaders()`
     contains `x-test: yes`.
  6. POST: `open("POST", "/echo")` + `setRequestHeader
     ("Content-Type", "text/plain")` + `send("ping")` →
     `responseText === "ping"`; `/headers` confirms the request
     header arrived.
  7. 404: `status === 404`, `responseText === "not-here"`, the
     `load` event fired (not `error`).
  8. Cross-origin (`http://example.com/`): `error` event fires,
     `status === 0`, `responseText === ""`, `readyState === 4`.
  9. `send()` before `open()` throws `InvalidStateError`;
     `open("GET", "/ok", false)` throws `InvalidAccessError`;
     `setRequestHeader` before `open()` throws
     `InvalidStateError`; `responseType = "arraybuffer"` throws
     `InvalidStateError`.
  10. `abort()` spec behavior (KOREKSI — assert the spec, not the
      first draft): after `open()` (before `send()`) `abort()` is a
      NO-OP — `readyState` stays 1 and no event fires; after a
      completed request `abort()` → `readyState === 0` with NO
      `readystatechange` event; after `send()` (before drain)
      `abort()` → `readyState === 4`, `abort` + `loadend` fire,
      `load` does NOT fire. And `loadend` always pairs with
      `load` / `error` / `abort` (assert the flag in the /ok and
      cross-origin flows).
- **Gate 1 passes when:** both scripts exit 0 with all assertions
  green.
- **M71 checklist flip:** re-run the BiDi probe script
  (`puppeteer-modern-probe-bidi.mjs`) verbatim — its API checklist
  must now show `XMLHttpRequest` PRESENT, and the 11/11 load PASS
  from M80 must hold. (The CDP probe re-run is optional for M81 —
  the BiDi one is the checklist carrier; the builder states which
  it ran.)

### Gate 2 — zero drift (vs M80 parent baselines)

- Battery: default **1240**, real-text **1260**, no-default **1240**,
  stub **45**, true-no-default **70/47** with the failure set
  byte-identical to M80, M11 hashes unchanged (style
  `0x6a9085a8656cf962`, flex-grid `0xcb0928bc735737b3`; geometry
  layout-1000 `0x4ce347036db9a169`, layout-10000 `0x4b8561e050956a0d`,
  layout-block `0x8c6fc9f7a14434c7`, layout-flex100
  `0xbe223f555cf2551a`, layout-grid10x10 `0xd91d7e71817466e3`,
  layout-flex-in-grid `0x096f805fbe8b3dbc`), fuzz 2000/2000.
  **Baseline note:** these are the M80 *builder* numbers; the
  parent's M80 §7 is being written in parallel with this plan. If
  the parent's M80 numbers differ, Gate 2 uses the parent's
  numbers — the builder re-checks the M80 eval doc §7 before
  running the battery, and the parent adjudicates any mismatch.
- The two new gate scripts ARE globbed into the regression runner
  (M80 §7 lesson: the runner globs `cdp-*.mjs` /
  `puppeteer-*.mjs` with no exclusions) — the suite baseline is
  **75 + 2 = 77**. Regressions **77/77** (effective — the Wikipedia
  flake procedure applies if it fails), raw **9/9**, Gate 3
  **23/23**.
- New unit tests: at least the state machine (open→1, send→still
  1, queued transitions→4), the error mapping (hook Err → error
  event + status 0), the sync/async throws, the header APIs, and
  the abort paths — the builder states the count in the eval doc;
  the parent runs them.
- The runtime.rs:3501 absence test is updated (XHR removed from
  the ReferenceError list; WebSocket stays) and lib.rs:10's doc
  comment is updated — both changes are in the diff, not hidden.

### Gate 3 — eval doc

`docs/XHR_EVALUATION.md` §§1–6 + §7 (parent): what was built, the
§1.3 async-observability mechanism and why, the outcome mapping,
every documented deviation (§2.1 timeout / forbidden headers /
`statusText` source / `getAllResponseHeaders` order /
`username`+`password` ignored / `upload` absent), the probe
checklist flip, the zero-drift numbers, and the §2.4 non-goals
restated as still-open follow-ups.

## §4 — Build rules (standing, from the milestone workflow)

- Parent audits first (done, §1 above) — the builder builds from
  THIS plan, not from its own audit.
- `cargo build --offline` debug + release BEFORE any gate run;
  gate scripts do not rebuild the binary.
- Battery driver: copy `~/workspace/m80-logs-v/run-battery.sh`,
  update its hardcoded `L=` to the new log dir FIRST.
- All long output goes to log files under `~/workspace/m81-logs/`;
  the report-back to the parent is ONE concise message: what
  changed (files), the gate numbers, and the eval-doc path. No
  widget tokens, no pasted logs.
- Run suites SEQUENTIALLY; never start a second full cargo run
  beside a live one.
- Every `muse.exec` cargo invocation prefixes
  `export PATH="$HOME/.cargo/bin:$PATH"` AND `cd ~/workspace/veyra`
  in the SAME command.
- Keep verification logs OUTSIDE /tmp.
