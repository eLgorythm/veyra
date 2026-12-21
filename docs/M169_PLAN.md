# M169 PLAN — XHR upload listeners (chain item 13)

El gas item 13 dulu (2026-12-06 14:20 WIB) sebelum document.write Tier 2.
Eval doc: `docs/XHR_UPLOAD_EVALUATION.md` (§7 parent writes; builder
fills §§3+6 itself before reporting done — M167 lesson).

## §0. Scope

`XMLHttpRequest.upload` becomes a real `XMLHttpRequestUpload` object
with `addEventListener` / `on*` handlers and `ProgressEvent`
upload events (`loadstart` → `progress` → `load`/`error` →
`loadend`), plus wiring the already-plumbed CORS `force_preflight`
flag so an XHR with an upload listener preflights cross-origin
requests. One milestone, one builder, one gate file.

## §1. Audit findings (parent, code-verified 2026-12-06)

- **A1 — `upload` is honest absence today.** `xhr.upload` reads
  `undefined` (`crates/veyra-js/src/xhr_bindings.rs:1240-1247`,
  Tier 1 placeholder); no `XMLHttpRequestUpload` exists anywhere
  in the repo. `xhr.upload.addEventListener` throws `TypeError`
  today. M81 eval §6 lists "`upload` + progress events" as open.
- **A2 — No `ProgressEvent` anywhere.** Grep across `crates/` =
  0 hits. Download `progress` also never fires
  (`xhr_transition` :342 dispatches only `readystatechange`;
  `deliver_xhr_outcome` :416 only `load`/`loadend` or
  `error`/`loadend`) — download progress stays a FOLLOW-UP, not
  this milestone. M169 adds `ProgressEvent` for the upload path
  only.
- **A3 — `send()` is blocking, so upload events are scheduled,
  not wire-timed.** The hook runs INLINE inside `send()`
  (:628-810) and the outcome is delivered later via a
  `GenericJob` (`schedule_xhr_delivery` :456). The body is
  already sent when `send()` returns. The upload sequence
  therefore fires in the delivery job, in order, BEFORE the
  response transitions. Body length is known at send time
  (`Vec<u8>` from `extract_request_body`); GET/HEAD bodies are
  dropped (:660).
- **A4 — The preflight flag is plumbed but always `false`.**
  `maybe_preflight` takes `force_preflight` (`cors.rs:554-558`:
  "set by XHR when an upload listener exists — `upload` is
  unimplemented in Veyra, so both callers pass `false` today").
  XHR passes `false` at :753; `fetch()` passes `false`
  (`bindings.rs:7375`, correct — fetch has no upload object).
  The `cors.rs` unit test at :1022 already proves the flag
  forces a preflight even for a safelisted GET. Wiring is the
  missing half.
- **A5 — The listener machinery to mirror exists.** XHR has
  `addEventListener` / `removeEventListener` / `dispatchEvent`
  (:931/:991/:1036) walking `XhrState.listeners` (:114) +
  `on_handlers`; `dispatch_xhr_event` (:204) +
  `dispatch_xhr_event_state` (:226) walk the map with `this` =
  the XHR object; `ListenerEntry` (`runtime.rs:628`),
  `call_stored_callback` (`bindings.rs:1132`), `wrap_event`
  (`bindings.rs:1372`). The upload object mirrors this with
  its own listener map.
- **A6 — `abort()` must also cover upload.** `abort()` (:810-870)
  fires xhr `readystatechange` + `abort` + `loadend` and cancels
  the delivery job via the generation bump. Between `send()` and
  the drain the upload sequence has NOT fired yet, so the abort
  arm must fire upload `abort` + `loadend` as well.
- **A7 — State home.** `XhrState` (:87) holds `listeners` /
  `on_handlers` / `generation` / `send_flag` — upload needs its
  own `upload_listeners` + `upload_on_handlers` in the same
  struct (same lifetime, same generation rules).

## §2. Design

- **D1 — `XMLHttpRequestUpload`.** New global + prototype:
  `addEventListener` / `removeEventListener` / `dispatchEvent`
  + `on*` accessors (`onloadstart`, `onprogress`, `onload`,
  `onerror`, `onabort`, `ontimeout`, `onloadend`). `xhr.upload`
  returns the SAME object on every access (lazy, stored in refs
  as `__xhr_upload_<id>`, like `__xhr_<id>`); `instanceof
  XMLHttpRequestUpload` is true. `on*` handlers live in the
  upload listener map (registration order with
  `addEventListener`), the same pattern as XHR's own
  `set_xhr_on_handler`.
- **D2 — `ProgressEvent`.** New global: constructor
  `new ProgressEvent(type, {loaded, total, lengthComputable})`
  + read-only getters `loaded` / `total` /
  `lengthComputable`. Upload events ARE ProgressEvents.
  `initProgressEvent` is out of scope (follow-up).
- **D3 — Upload sequence (delivery job, before the response
  transitions).** Success: `loadstart` → `progress`
  (`loaded === total === body length`, `lengthComputable`
  true) → `load` → `loadend` on the upload object, then the
  normal response transitions + xhr `load`/`loadend`. Error
  outcome (hook `Err`): `loadstart` → `progress` → `error` →
  `loadend` on upload, then xhr `error`/`loadend`. Abort
  between `send()` and the drain: upload `abort` + `loadend`
  (from the abort arm, D6) and xhr `abort` + `loadend`; no
  upload `load`, no xhr `load`.
- **D4 — Null body / GET: read the live text, do not guess.**
  Whether `loadstart`/`progress`/`load`/`loadend` fire for a
  POST with no body (loaded=0, total=0, `lengthComputable`?)
  and for GET/HEAD (no body at all) MUST come from the live
  XHR Standard text (`whatwg/xhr`, §3.5.6 `send()` + the
  upload-event steps) — the builder reads it, cites the
  section, and pins the behavior in the gate. The parent
  re-reads the same text in §7 (the M168 `.bs` pattern).
- **D5 — Preflight wiring.** In the XHR cross-origin arm,
  pass `force_preflight = upload_has_listeners` instead of
  `false`. The exact condition (ANY upload listener vs
  `progress`-only) MUST be verified against live XHR §3.5.6 +
  Fetch §5.1 ("upload listener flag") text — read it, cite it,
  gate it end-to-end (the in-script node server records the
  OPTIONS preflight).
- **D6 — Abort arm.** When the abort arm runs while the upload
  sequence has not fired (send invoked, delivery job still
  queued), fire upload `abort` + `loadend` before the xhr
  events. When the delivery already ran (readyState 4), no
  upload events — they already fired.
- **D7 — `dispatchEvent` on upload** mirrors XHR's (returns
  `false` when the event is cancelable and default-prevented).
- **D8 — `timeout` stays unenforced.** Upload `ontimeout`
  exists as a property but never fires (same as xhr's own
  `ontimeout`). Note it in eval §6.

## §3. Expected numbers (targets for the builder's driver)

- Gate: NEW `crates/veyra-bidi/tests/client/puppeteer-xhr-upload-bidi.mjs`,
  ~16 checks, BOTH drivers (Puppeteer connects over BiDi and CDP).
  Negctl vs the M168 binary: **1/17** — check 14 only (the
  cross-origin GET WITHOUT upload listener control: it touches
  no upload feature, so it passes on M168 too). The other 16
  fail with `ReferenceError`/`TypeError` (`upload` +
  `ProgressEvent` absent). M162 check-14 precedent. (The plan
  first said 0/17 — parent error, owned in eval §7.)
- Regressions **235 → 236** (the new gate file joins the
  `puppeteer-*.mjs` glob). Matrix **193 → 194 rows, VERIFIED
  83 → 84**. CDP unchanged **92/16**.
- Battery / lib: counts rise by EXACTLY the new unit-test count
  (`ProgressEvent` + upload tests, js-gated — stub stays **75**).
  TND stays **104/47**, failed set identical to canonical.
  Fuzz **2000/2000**. jscompat **80/0/0 + 80/0/0 + 6/6**.
  Gates-prev all green (M153 44/44, M163 13/13, M164 raw 12 +
  Puppeteer 2, M165 10/10, M166 14/14, M167 14/14, M168 17/17).
- Binaries saved as `veyra-debug-m169` / `veyra-release-m169`
  in `~/workspace/m169-logs/` (negctl baseline for M170).
  Parent rebuild must reproduce BOTH shas exactly.

## §4. Gate checks (draft ~16, `puppeteer-xhr-upload-bidi.mjs`)

In-script node server: `/blank`, `/echo` (echoes body + headers),
`/echo-headers`, `/slow` (delays response ~300 ms so `abort()`
lands mid-flight), `/deny` (no ACAO). All checks run on both
drivers; every evaluate is total (try/catch — M157 lesson).

1. `xhr.upload` is an object, `instanceof XMLHttpRequestUpload`,
   identity stable across accesses (`xhr.upload === xhr.upload`).
2. `upload.addEventListener('progress', …)` registers;
   `onprogress` property get/set works.
3. POST string body: upload order is exactly
   `[loadstart, progress, load, loadend]` and all four fire
   BEFORE xhr `load`; the `progress` event is a `ProgressEvent`
   with `loaded === total === body length`, `lengthComputable`
   true.
4. Upload `onload` + `onloadend` fire; xhr `load` fires after
   upload `loadend`.
5. Empty-body POST behavior — per live text, pinned (loaded /
   total / `lengthComputable` as the spec says).
6. GET with an upload listener: upload events per live text,
   pinned (no body — expect none, unless the text says
   otherwise).
7. Network error (unreachable host): upload `error` +
   `loadend` fire, xhr `error` + `loadend` fire, upload `load`
   does NOT fire.
8. `abort()` after `send()` (against `/slow`): upload `abort`
   + `loadend` fire, xhr `abort` + `loadend` fire, no upload
   `load`, no xhr `load`.
9. `removeEventListener` removes an upload `progress` listener.
10. `{ once: true }` upload listener fires exactly once.
11. `upload.dispatchEvent(new ProgressEvent('progress',
    {loaded: 3, total: 10}))` — the listener receives
    `loaded === 3`, `total === 10`; `dispatchEvent` returns
    `true`.
12. `new ProgressEvent('progress', {loaded: 1, total: 2,
    lengthComputable: true})` standalone: getters read
    `1` / `2` / `true`; assigning to `loaded` does not change
    it (read-only).
13. Cross-origin safelisted GET + upload `progress` listener
    → the server sees an OPTIONS preflight (flag wired).
14. Cross-origin safelisted GET WITHOUT an upload listener →
    NO preflight (control for 13).
15. `upload` on a fresh XHR (UNSENT) is the same object;
    listeners registered before `open()` still fire.
16. Upload `onerror` handler property fires on network error
    (mirrors check 7 via the property, not `addEventListener`).

## §5. Verification (builder driver, 11 phases)

Copy ALL drivers from `~/workspace/m168-logs/` to
`~/workspace/m169-logs/` (builder dir), update `L=` in EVERY
copy, diff all of them first. Phases: build (touch
`xhr_bindings.rs`, rebuild debug+release, verify shas, save
copies) → gate → negctl (M168 binary, exit 1, `"passed":0`)
→ gates-prev → battery → regressions (expect **236**) → raw
17/17 → Gate 3 23/23 → jscompat → lib (assert veyra-js new
count + workspace sum + matrix **194/84** + CDP **92/16**)
→ tally. Watchdog: ONE goal-owned cron, 15m, owns ALL phases
through the tally (M166 design). TND is a baseline, not a
gate: the failed set must equal the canonical 47 exactly.

## §6. Out of scope / follow-ups

- Download `progress` events (no `loaded`/`total` on the XHR
  object today) — separate gap, not this milestone.
- `ProgressEvent.initProgressEvent`.
- `timeout` enforcement (upload `ontimeout` never fires).
- `upload` in worker realms (chain item 16).
- Sync XHR (still throws `InvalidAccessError`).
