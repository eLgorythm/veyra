# M152 — Follow-up CORS 3 bundle: `Response.redirected`, `Response.clone()`, XHR `setRequestHeader` forbidden rejection

## §0. Summary

M151 closed CORS Tier 3 but left three named surface gaps (§5.4) plus the
M144 §5.3 tail item. This milestone closes all four — three with code, one
with a live-spec adjudication (no code) pinned by a gate:

1. **`Response.redirected`** — missing on ALL arms. Add it per Fetch §5.5:
   true iff the response's URL list has more than one entry.
2. **`Response.clone()`** — does not exist. Add it per Fetch §5.5 +
   §2.2.6 ("clone a response"): a copy preserving type, URL list (hence
   `redirected`), status, headers, body.
3. **XHR `setRequestHeader` forbidden names** — currently stores anything
   with a valid token; M151 only strips forbidden headers at `send()` time
   on the cross-origin path. Per XHR §3.5.2 step 5, a forbidden
   request-header is silently NOT stored (return, no throw).
4. **M144 §5.3 tail ("plumb the real fetch `init.mode` through the
   hook") — ADJUDICATED: no spec substance, CLOSED as a non-gap.**
   Live Fetch text (Request constructor steps 16–19, 32, read 2026-11-30)
   shows `no-cors` never forces the credentials mode and the hook already
   receives the only mode-derived input the client needs
   (`credentials_mode`). No code change; one gate check pins the
   adjudication (no-cors + `credentials: "include"` + redirect-back does
   NOT attach cookies — same as `cors` mode, sticky taint, M140).

No pin bumps. No new gate script (suite count stays 179). No engine
change beyond the three items above. Binary preserved at the boundary
(M151 lesson — the next milestone's negctl depends on it).

Chain: El gassed this 2026-11-30 10:16 WIB ("Gas follow-up CORS 3 dulu")
and immediately added "Lanjut accessibility tree" — M153 (accessibility
tree) runs after M152 is DONE and verified, chain-style, no choice
mid-chain.

## §1. Scope

IN:
- (a) `Response.redirected` on every arm (`basic` / `cors` / `opaque`).
- (b) `Response.clone()` on the `__response_proto`.
- (c) XHR `setRequestHeader` step-5 silent rejection of forbidden names.
- (d) One gate check pinning the M144 §5.3 adjudication (no code).
- Gate additions to the existing cors-fetch scripts (BiDi + CDP) and the
  existing XHR scripts (BiDi + CDP); unit tests where natural.

OUT (not this milestone, do not build):
- `new Response()` constructor / `Response.error()` / `Response.redirect()`
  / `Response.json()` statics — Veyra exposes NO `Response` constructor
  today (verified: no `"Response"` global in `bindings.rs`); `clone()` only
  applies to `fetch()` responses.
- Stream bodies, `bodyUsed` / body-disturbed semantics (see §3.2 deviation
  note), `Response.blob()` / `arrayBuffer()` (M83 follow-ups, still open).
- `redirect: "manual"` / `opaqueredirect` generally, CORP, `Request`
  constructor, same-origin `Origin` for fetch/XHR, XHR upload listeners.
- Any change to preflight, the §4.10 CORS check, or the credentials channel
  (M140) beyond the §4 gate pin.

## §2. Spec foundation (live text, read 2026-11-30 03:18 UTC)

All citations are from the live standards as crawled today, NOT from the
2026-11-26 research note and NOT from memory.

### §2.1 `redirected` — Fetch §5.5 (Response class)

> "The `redirected` getter steps are to return true if this's response's
> URL list's size is greater than 1; otherwise false."

Veyra's equivalent of "URL list size > 1" is "at least one redirect hop was
followed": `HttpResponse.redirects: Vec<RedirectHop>` (`client.rs:197-201`,
"M39 — in follow order, empty when no redirect was followed"). A direct
fetch has URL list « initial URL » (size 1) → `false`.

### §2.2 `clone()` — Fetch §5.5 (interface) + §2.2.6 ("clone a response")

Interface: `[NewObject] Response clone();`.

Internal algorithm, "To clone a response *response*":
1. "If *response* is a filtered response, then return a new identical
   filtered response whose internal response is a clone of *response*'s
   internal response."
2. "Let *newResponse* be a copy of *response*, except for its body."
3. "If *response*'s body is non-null, then set *newResponse*'s body to the
   result of cloning *response*'s body."
4. "Return *newResponse*."

Consequences for Veyra: the clone preserves the filtered-response type
(`opaque` stays `opaque`, `cors` stays `cors`) AND the URL list — so
`clone().redirected === original.redirected` and `clone().url ===
original.url`. Bodies in Veyra are in-memory `Vec<u8>` (`ResponseData`,
`bindings.rs:374-376`), so "cloning the body" is a byte copy — no tee,
no stream.

The `clone()` *method* steps for Response (throw `TypeError` "if this is
unusable", i.e. body disturbed/used) are the same shape as
`Request.clone()` (§5.4, verified in the live text). Veyra has NO
body-used tracking — see §3.2.

### §2.3 `setRequestHeader` — XHR §3.5.2 (live text)

Method steps, in order:
1. State not *opened* → throw `InvalidStateError`.
2. `send()` invoked → throw `InvalidStateError`.
3. Normalize *value*.
4. If *name* is not a header name or *value* is not a header value →
   throw `SyntaxError`.
5. **"If (*name*, *value*) is a forbidden request-header, then return."**
   — silent return, NO throw, NOT stored.
6. Combine (*name*, *value*) in the author request headers.

The step-5 predicate is the forbidden request-header NAME (Fetch §2.2.2)
— the (name, value) phrasing is the pair being checked; the value plays
no role in this predicate (unlike the no-cors guard, which IS a
(name, VALUE) predicate — M151). `cors.rs:171-176`
`is_forbidden_header_name` already implements exactly this list, with
unit test `forbidden_names_cover_the_spec_list` (`cors.rs:949-978`).
The builder MUST re-verify that list against the live Fetch §2.2.2 text
(including the `Proxy-*` / `Sec-*` prefix rules) and correct it if it has
drifted — do not trust the M138-era list blindly.

Veyra today (`xhr_bindings.rs:586-608`) implements steps 1–4 and 6, and
skips step 5 — the gap is exactly one missing check, placed AFTER the
`SyntaxError` checks (spec order matters: an invalid token still throws
even if the name would also be forbidden).

### §2.4 M144 §5.3 adjudication — CLOSED as a non-gap (no code)

The item as recorded ("plumb the real fetch `init.mode` through the
hook") is NOT locatable verbatim in `docs/M144_PLAN.md` §5 (verified by
the M151 builder and the parent: the grep for `5.3` / `init.mode` in that
file returns nothing). Its substance — "no-cors credentialed
redirect-back over-blocking" — is now adjudicated against live Fetch
text, Request constructor steps (read 2026-11-30):

- Step 16–18: *mode* comes from `init["mode"]` (else *fallbackMode*);
  "`navigate`" throws; otherwise the request's mode is set. No
  credentials side effect.
- Step 19: "If *init*[`credentials`] exists, then set *request*'s
  credentials mode to it." — the credentials mode comes from init
  ONLY. **No step forces credentials mode to `"same-origin"` for
  `no-cors`.** (An earlier find for such a forcing step returned no
  match; the constructor steps 16–32 as read in full confirm it does
  not exist.)
- Step 32: if mode is "`no-cors`", then (1) the method must be a
  CORS-safelisted method else `TypeError`, and (2) the headers guard
  becomes "`request-no-cors`". That is ALL `no-cors` does in the
  constructor.

And on the Veyra side, the hook already receives the only mode-derived
input the client needs: `FetchHook` (`runtime.rs:179-211`) takes
`(url, method, headers, body, credentials_mode)` — the 5th parameter is
`init.credentials` parsed by `bindings.rs` (M140), and the client
computes taint per hop from the URLs alone, mode-independently
(`client.rs:1009-1130`, sticky taint, M140). Mode handling (preflight,
§4.10 check, opaque filtering) already lives in `bindings.rs` around the
hook call — there is nothing for the hook to do with the mode.

Therefore "plumbing `init.mode` through the hook" would change NOTHING
observable, and the "over-blocking" hypothesis is false: a no-cors +
`include` fetch that goes cross-origin and redirects BACK to the document
origin behaves exactly like the cors-mode case — sticky taint, cookies do
NOT re-attach (M140's live-text finding, which is mode-independent).
**Item CLOSED.** The gate pin in §4.6 is the proof, not a code change.

## §3. Design

### §3.1 `redirected` — plumb one bool, use it in `make_response`

- `FetchResult` (`runtime.rs:179-186`) gains `pub redirected: bool`
  ("at least one redirect hop was followed"). Do NOT plumb the whole
  `Vec<RedirectHop>` — the only observable is the bool.
- Populate it at the ONE real construction site: the engine hook closure
  (`veyra-engine-api/src/lib.rs:1623`, `Ok(FetchResult {...})`) from
  `api.redirects` — the `HttpResponse` ALREADY carries the hops there
  (the closure already clones them into the `NetworkFetchRecord` at
  `:1617`, `redirects: api.redirects.clone()`), so this is
  `redirected: !api.redirects.is_empty()`.
- Update every other `FetchResult` struct literal (a new field breaks
  them — that is the point, it forces the audit): `xhr_bindings.rs:774`
  (XHR path — the hook outcome there; `redirected` comes from the hook's
  own result, verify what that site can see), `cors.rs:844,853` (test
  preflight constructors — `false`, no redirects in a preflight),
  `tests/xhr.rs:45` (test hook — match the fixture's reality).
- `make_response` (`bindings.rs:4810-4890`): add a `redirected` data
  property (same `define_data(..., true, true, true)` shape as `ok` /
  `status` / `url` / `type` / `headers`):
  - `Basic` / `Cors` arms: the plumbed `result.redirected`.
  - `Opaque` arm: **`false` always** — the opaque filtered response's URL
    list is « » per Fetch §2.2.6 (M151 docstring at `bindings.rs:4833`),
    so its size is 0, never > 1, even if hops were followed.
- Known edge, record in the eval, do NOT gate: a cache-hit
  `HttpResponse` is built with empty hops (`client.rs`, cache-hit return
  ~line 1050) → `redirected` is `false` on cache hits even if the
  original fetch redirected. The spec's HTTP-cache URL-list semantics are
  not pinned by any gate today; fixing the cache to retain hops is a
  separate milestone if El ever wants it.

### §3.2 `clone()` — one shared object builder, no new surface

- Add a `clone` method (arity 0) to `__response_proto`
  (`build_response_proto`, `bindings.rs:4745-4780`), next to `text` /
  `json`.
- Refactor, do not duplicate: extract the object-building tail of
  `make_response` (the `define_data` sequence for `ok`, `status`,
  `statusText`, `url`, `type`, `headers` + the new `redirected`) into a
  helper taking plain values
  `(body: Vec<u8>, status: u16, url: String, response_type: &str,
  redirected: bool, headers: Vec<(String, String)>)` and use it from BOTH
  `make_response` and `clone()`. `make_response` keeps its tainting match
  (it decides the values); `clone()` reads the values off `this`.
- What `clone()` reads off `this`: `ResponseData.body` (clone the bytes),
  and the own data properties `status`, `statusText`, `url`, `type`,
  `redirected` — plus the header list. The header list is NOT currently
  stored on the object: the `headers` property is a fresh `Headers`
  object built by `make_headers` per `make_response` call. The builder
  chooses the smaller of: (a) extend `ResponseData` with the header list
  (and the scalar fields, so `clone()` never re-reads JS properties), or
  (b) read the `Headers` object's underlying list. (a) is preferred —
  `ResponseData` is the native home for response state; re-reading JS
  properties from inside a native method is the fragile path.
- The clone's `headers` must be a NEW `Headers` object from the same
  list (spec: `create a Response object` — a fresh object; Veyra's
  `make_headers` already builds fresh per call, so the helper gives this
  for free). Mutating the clone's headers must NOT affect the original's
  (gate it).
- Deviation, record in the eval §5.4 and do NOT "fix" here: Veyra has NO
  body-used / disturbed tracking — `text()` / `json()` read the bytes
  without consuming them, so a body is re-readable forever (pre-existing
  M83 behavior). Consequently `clone()` NEVER throws `TypeError` for a
  used body in Veyra, where the spec's method steps throw when "this is
  unusable". The gate asserts the Veyra behavior (clone after `text()`
  still works, original still readable after `clone()`), and the eval
  records the spec deviation honestly. Do NOT invent a `bodyUsed`
  property or a `body` property in this milestone.

### §3.3 `setRequestHeader` — add spec step 5, keep the send-time strip

- In `xhr_bindings.rs:586-608`, AFTER the `is_valid_token` /
  invalid-value `SyntaxError` checks and BEFORE the store:
  ```rust
  if crate::cors::is_forbidden_header_name(&name) {
      return Ok(BoaValue::undefined());
  }
  ```
  Silent return, no store, no throw — exactly XHR §3.5.2 step 5.
- Case-insensitivity: `is_forbidden_header_name` must match
  case-insensitively (the spec list is ASCII case-insensitive; the
  existing unit test asserts mixed-case names — verify, do not assume).
- Keep the `send()`-time `strip_forbidden_headers` call
  (`xhr_bindings.rs:742`) UNTOUCHED. It is now unreachable for author
  headers (every author header passed through `setRequestHeader`), but it
  is harmless defense-in-depth and removing it is churn with zero
  observable effect. Record this in the eval.
- Observable consequence (also a behavior note for the eval): a
  caller-set `Origin` is now dropped at set time instead of send time —
  same wire observable as before (M151: "a caller-set `Origin` never
  survives"), just earlier.

### §3.4 What does NOT change

- No pin bump, no lockfile touch.
- No change to `maybe_preflight`, `cors_check`, `filter_response_headers`,
  the credentials channel, or the hook signature.
- No change to the `fetch()` mode/credentials parsing in `bindings.rs`.

## §4. Gates (extend the existing scripts — NO new script files)

### §4.1 cors-fetch — `redirected` + `clone()` + §5.3 pin

Extend BOTH `crates/veyra-bidi/tests/client/puppeteer-cors-fetch-bidi.mjs`
(26 checks today) and `crates/veyra-devtools/tests/client/playwright-cors-fetch.mjs`
(25 checks today; the BiDi-only delta is the M146 Digest check — the new
checks go in BOTH scripts identically):

- (R1) Direct same-origin fetch → `redirected === false`, `url` is the
  fetched URL.
- (R2) Fetch through the existing redirect chain (reuse the redirect
  routes the M145 checks use) → `redirected === true`, `url` is the
  final URL.
- (R3) `mode: "no-cors"` cross-origin → `type === "opaque"`,
  `status === 0`, `url === ""`, **`redirected === false`** (URL list
  « » — even when the no-cors fetch itself followed a redirect; reuse an
  existing no-cors redirect route if one exists, else add a minimal one
  to the fixture server).
- (R4) `clone()` on a basic response: clone has identical `status`,
  `statusText`, `url`, `type`, `redirected`, headers
  (`Content-Type` present and equal), and `await clone.text() ===
  await original.text()`; the ORIGINAL is still readable after the
  clone (Veyra re-readable bodies — gate the actual behavior); mutating
  the clone's headers (e.g. `clone.headers.set("X-T", "1")`) does NOT
  change the original's headers.
- (R5) `clone()` on an opaque response: `type === "opaque"`,
  `status === 0`, `url === ""`, `redirected === false`; cloning the
  clone works.
- (R6) §5.3 pin — no-cors + `credentials: "include"` + redirect-back
  does NOT attach cookies: set a cookie on the document origin (reuse
  the fixture server's cookie route — the XHR script's `/cookie-echo`
  pattern or the cors-fetch server's existing cookie handling; the
  builder picks the existing one, no new server), fetch a cross-origin
  URL that 302s BACK to a document-origin echo endpoint, assert the echo
  saw NO `Cookie` header. Same expectation as the cors-mode redirect-back
  check (M140) — the point is that no-cors behaves identically here.

Cache caution (M151 lesson): the fixture `GET`s are cached by the
context HTTP cache. The `redirected` checks must not be masked by cache
hits — use a fresh redirect chain per check (distinct paths or a
cache-busting query the fixture server already supports). If a check
passes vacuously off cache, it proves nothing — the negctl (§6) is the
guard against that.

### §4.2 XHR — `setRequestHeader` forbidden rejection

Extend BOTH `crates/veyra-bidi/tests/client/puppeteer-xhr-bidi.mjs`
(steps 1–18 today) and `crates/veyra-devtools/tests/client/cdp-xhr.mjs`
with the same checks:

- (X1) `setRequestHeader("Cookie", "x=1")` returns `undefined` (no
  throw) AND the header is NOT sent: `open("GET", "/echo-headers")`,
  `setRequestHeader("Cookie", "x=1")`,
  `setRequestHeader("X-Hello", "world")`, `send()` → echo shows
  `X-Hello: world` present, `Cookie` absent. (`/echo-headers` already
  exists in the XHR fixture server — verify the CDP script's server has
  the same route; if not, add it there too.)
- (X2) Case-insensitivity: `setRequestHeader("cookie", "x=1")` is also
  dropped (same echo assertion).
- (X3) Control: `setRequestHeader("Content-Type", "text/plain")` is
  still sent (non-forbidden — guards against an over-broad rejection).
- (X4) `setRequestHeader("Origin", "https://evil.example")` is dropped
  (forbidden name; previously dropped at send time — same wire
  observable, now earlier).

### §4.3 Unit tests (in-repo, `cargo test`)

- `veyra-js --lib`: a test that `make_response` (or the extracted
  helper) sets `redirected` true iff hops exist — via the helper
  directly if the refactor allows it, else through the existing
  `runtime::tests` fetch harness.
- `veyra-js --lib` (`cors` module): the `is_forbidden_header_name`
  list re-verified against live Fetch §2.2.2 text (extend
  `forbidden_names_cover_the_spec_list` if the list drifted).
- XHR `setRequestHeader` silent-return: covered by the gate (X1–X4);
  add a `tests/xhr.rs` case only if the harness reaches the binding
  without a server (the M151 stale-test fix shows the file is live —
  do not break it).

## §5. Risks & non-goals (restated for the builder)

- The `FetchResult` field addition breaks every struct literal — that is
  intended; update them all (the compiler lists them) and do NOT add
  `#[allow]` or a `Default` to dodge it.
- Do NOT "fix" the cache-hit `redirected === false` edge (§3.1) in this
  milestone.
- Do NOT add `bodyUsed`, `body`, a `Response` constructor, or stream
  bodies.
- Do NOT remove the send-time forbidden-strip (§3.3).
- Do NOT touch the M148 gate's raw-WS phases, any `cdp-*.mjs` script
  beyond the XHR additions, or the M146/M147 gates.

## §6. Verification (parent, own runs — NOT the builder's tallies)

Baselines are the M151 anchors as re-baselined by re-run 4
(2026-11-30): battery **1728/1748/1728/66**, TND **73/47**, fuzz
**2000/2000**, M11 ✓✓, cross-check **5343/47**; regressions **179/179**;
raw **16/16**; Gate 3 **23/23**; probes modern **11/11 both**, old
**3/3**; jscompat **80/0/0 both** + cross-path 6/6 (re-run 4 raised it
from 78 — the parent's suites must match 80, not 78); cors-fetch
26/26 BiDi + 25/25 CDP + the new checks; XHR 18/18 both + the new
checks; `veyra-js --lib` 241 + the milestone's new tests.

- **Negctl (mandatory, and this time it is a real re-run):** the M151
  binary IS preserved
  (`~/workspace/m151-logs/veyra-m151-debug` +
  `veyra-m151-release`) — run the NEW gate checks against it and expect
  them to FAIL there (`redirected` is `undefined`; `clone` is not a
  function → `TypeError`; `Cookie` IS sent on the wire). A negctl that
  passes vacuously (e.g. off cache) is a broken negctl — the parent
  checks the failure STRINGS, not just the exit code.
- **Binary discipline:** `cargo build --offline` (debug + release)
  before gates; restore the `cargo build` binary after any battery run
  (`cargo test` rebuilds it differently — M146/M147/M148/M151 lesson);
  `pgrep -x veyra` + kill stragglers by PID before any binary swap;
  preserve the M152 binary at `~/workspace/m152-logs/` at the boundary.
- **Logs:** builder `~/workspace/m152-logs/`, parent
  `~/workspace/m152-logs-v/`; copy ALL drivers, update `L=` in EVERY one
  first, diff before the first run; suites SEQUENTIALLY; poll the logs
  on a timer, never wait for a reminder handoff.
- **Wrap-up (parent):** eval doc `docs/CORS3_FOLLOWUP_EVALUATION.md`
  (§§0–6 builder, §7 parent, verdict), ENGINE_DECISIONS §159,
  ARCHITECTURE §3.155, ROADMAP M152 entry, COMPATIBILITY "Since M152"
  on the Fetch row (and XHR behavior if a row covers it), MEMORY.md
  bullet, goal entry on `goal_c25648c3d6fe`. Report to El in Indonesian
  with measured numbers only; M153 (accessibility tree) starts after the
  M152 DONE report.
