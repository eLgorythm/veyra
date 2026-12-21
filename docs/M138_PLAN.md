# M138 — PLAN: CORS Tier 1 for `fetch()` (Origin + CORS check + preflight + header filtering)

## §0. Summary

First milestone of the CORS arc (El 2026-11-24 13:13, picked
"Gas CORS Tier 1" after M137 closed the six-DEFERRED chain).
M137 proved cross-origin MODULES load with NO CORS checks; the
riset harian 2026-11-24 mapped real CORS as an arc, not a small
step, and recommended Tier 1 = `fetch()` simple-request + CORS
check + preflight + response-header filtering. That is this
milestone — `fetch()` ONLY. XHR stays same-origin-only (Tier 3),
module-loader CORS stays unbuilt (Tier 2), `no-cors`/opaque
stays unbuilt (Tier 3).

Expected outcome: jscompat **76/0/0 both paths** (the (F)
cross-origin check is replaced by TWO checks — allow succeeds,
deny rejects — so 75 + 1 = 76, total items 76); regressions
166 → 168 (2 new gates via the globs); matrix row 128 (CORS)
NOT_IMPLEMENTED → PARTIAL (fetch only); results-doc (F) rows
reworked. `fetch()` cross-origin to a real API/CDN stops
throwing `TypeError: cross-origin fetch not supported` — the
single biggest blocker for real web pages (M71 probe) that CORS
Tier 1 removes.

## §1. Problem and evidence (audit done before any plan)

- `crates/veyra-js/src/bindings.rs:4920+` (`fetch_binding`):
  init reads ONLY `method`/`headers`/`body`/`signal` — no
  `mode`, no `credentials`. Method restricted to GET/POST
  (`"fetch() only supports GET and POST"`). Cross-origin
  rejects with `TypeError: cross-origin fetch not
  supported` (same-origin = scheme + host + effective
  port vs the document URL; no document URL → fail
  closed). The hook runs synchronously; without a signal
  the promise settles before `fetch()` returns.
- `crates/veyra-js/src/runtime.rs:195-196`: `FetchHook =
  Rc<dyn Fn(&str, &str, &[(String, String)],
  Option<&[u8]>) -> Result<FetchResult, String>>` —
  request headers pass THROUGH the hook, so `Origin` can
  be added in the binding; `FetchResult` carries status /
  headers / body / `final_url`, so the CORS check and the
  header filter have everything they need. Engine hook
  (`engine-api/lib.rs:1613`, via `fetch_raw_with_headers`
  `:5252-5258`) returns RAW response headers.
- `Origin` is NEVER sent: grep `Origin` in
  `veyra-net/src/client.rs` is empty. Without it no server
  can decide `Allow-Origin` and preflight is meaningless.
- `make_response` (`bindings.rs:4693+`): `ok`/`status`/
  `statusText`/`url` are `define_data`'d; `ResponseData`
  holds only the body; headers are projected via
  `make_headers(result.headers)`. `Response.type` does
  NOT exist — `type` at `bindings.rs:5784` is
  `MutationRecord.type`. `type` is added the same way as
  the other fields (a `define_data` in `make_response`).
- `crates/veyra-js/src/xhr_bindings.rs:675-693`: XHR
  rejects cross-origin (`"cross-origin request not
  supported"`) — UNTOUCHED in Tier 1 (Tier 3).
- jscompat (F) (`jscompat-bidi.mjs:318-321`): `'(F) fetch
  same-origin'` (must keep passing) and `'(F) fetch
  cross-origin rejects (same-origin-only policy)'` — the
  second MUST be reworked (see §3.4): it pins the OLD
  policy. Fixture `browser-apis.html` writes the `fetch`
  / `fetchx` markers; the M137 `xorigin` second server
  already exists in both jscompat scripts and serves the
  same fixture dir — reuse it, with CORS headers added
  for the new fixture paths.
- Runtime fetch tests (`runtime.rs:5279-5496`, 7 tests):
  `fetch_cross_origin_rejects_with_type_error` (`:5351`)
  and `fetch_other_methods_reject_and_hook_error_rejects`
  (`:5378`) pin the OLD behavior and need HONEST rework
  (§3.3, M137 §3.2 precedent — rework, never weaken).
- Fetch Standard (living standard, read 2026-11-24 by the
  daily research): §2.2.1/§2.2.2 safelist, §4.4 main
  fetch, §4.5 redirect, §4.6 credentials, §4.8 preflight,
  §4.9 preflight cache, §4.10 CORS check. WPT
  `fetch/api/cors/` exists (verified via GitHub API
  2026-11-24) — a conformance target for later tiers, not
  this milestone's gate.

## §2. Design

### §2.1 New module: `crates/veyra-js/src/cors.rs`

All CORS logic lives in ONE new module, pure functions plus
one cache type — no CORS logic scattered in `bindings.rs`:

- **Safelist predicates** (§2.2.1/§2.2.2): `is_cors_safelisted_method`
  (GET/HEAD/POST); `is_cors_safelisted_header(name, value)` —
  names `Accept`, `Accept-Language`, `Content-Language`,
  `Content-Type` (with the value rules: `Content-Type`
  essence MUST parse to `application/x-www-form-
  urlencoded`, `multipart/form-data`, or `text/plain` —
  reuse the MIME essence parser the MIME gate already uses,
  do NOT write a second parser; other safelisted values
  must not contain a CORS-unsafe request-header byte;
  `Range` safelisted ONLY as `bytes=start-end`, never the
  suffix form `bytes=-500`); total safelisted header VALUES
  > 1024 bytes → everything unsafe.
- **Forbidden-header strip**: `Origin`, `Cookie`,
  `Referer`, `Host`, `Connection`, `Content-Length`,
  `Set-Cookie`, `Sec-*`, `Proxy-*` (full list per spec
  §2.2.2 — the builder reads the spec list, does not
  guess). JS-set headers with forbidden names are REMOVED
  silently (spec behavior — the header is dropped, not an
  error), applied in `read_init_headers` / before the hook
  call. This replaces nothing — today any header passes
  through.
- **`cors_check(origin, credentials_mode, response_headers)
  -> bool`** (§4.10, the 5-step core): `Access-Control-
  Allow-Origin` must be present (`null` ≠ the string
  `"null"`); if credentials mode is NOT `include` and the
  value is `*` → pass; if the serialized origin ≠ the
  header value → fail; if credentials mode is not
  `include` → pass; if `include`, `Access-Control-Allow-
  Credentials: true` is REQUIRED, else fail. Case-
  insensitive header-name matching; header VALUES are
  compared exactly (after trimming OWS). A pure function —
  unit-tested directly, no hook needed.
- **Preflight builder + validator** (§4.8): build the
  OPTIONS request (`Accept: */*`, `Access-Control-Request-
  Method: <method>`, `Access-Control-Request-Headers:
  <comma-joined, NO space after comma>`); validate the
  preflight response — status must be ok (200–299);
  extract `Access-Control-Allow-Methods` /
  `Access-Control-Allow-Headers`; the method must be
  listed (or safelisted); every unsafe header must be
  listed; wildcard `*` for methods AND headers is
  REJECTED when credentials mode is `include`. Then the
  CORS check runs against the ORIGINAL request (so its
  credentials mode is correct).
- **Preflight cache** (§4.9): `HashMap` keyed by
  (network-partition key = the context id, serialized
  origin, URL, credentials flag, method, header names) →
  max-age expiry. Default 5 s when `Access-Control-Max-Age`
  is absent/unparseable; an entry may be dropped early.
  The cache lives in `SharedDocState` (per-document, per
  the M111 split) — NOT in a global, NOT in the loader.
  A cache hit SKIPS the preflight OPTIONS call entirely.
- **Response-header filter** (§4.10-adjacent, "CORS
  filtered response"): for a cross-origin response, the
  projected `Headers` exposes ONLY the CORS-safelisted
  response headers (`Cache-Control`, `Content-Language`,
  `Content-Length`, `Content-Type`, `Expires`,
  `Last-Modified`, `Pragma`) PLUS names listed in
  `Access-Control-Expose-Headers` (`*` applies only when
  credentials mode is NOT `include`). Same-origin
  responses are unfiltered. The filter is applied in
  `make_response` (the single place headers are projected)
  — NOT by mutating `FetchResult` (the raw headers stay
  available to the engine).

### §2.2 `fetch_binding` changes (the only call-site change)

1. **Parse `init.mode` + `init.credentials`.**
   `mode`: `cors` (default), `same-origin`, `no-cors`,
   `navigate`. `no-cors` and `navigate` REJECT with
   `TypeError: fetch() mode '<mode>' is not supported
   yet` — honest, not faked (opaque responses are Tier 3;
   `navigate` is not a `fetch()` mode in practice). An
   unknown mode string rejects with a TypeError (WebIDL
   enum behavior). `credentials`: `same-origin` (default),
   `include`, `omit`; unknown value rejects with a
   TypeError. `mode: 'same-origin'` keeps the OLD
   behavior exactly: cross-origin rejects with the OLD
   message (`"cross-origin fetch not supported"`) — the
   jscompat (F) same-origin check and the M8/M65 tests
   pin this path.
2. **Method restriction lifted.** Any method is accepted
   (PUT/DELETE/PATCH/HEAD/OPTIONS included). GET/HEAD
   with a body rejects with a TypeError (spec — a body
   with GET/HEAD is forbidden; one line, in the init
   path, recorded in the eval doc).
3. **Send `Origin`.** For a cross-origin request, add
   `Origin: <serialized document origin>` (scheme +
   host + effective port; no trailing slash, no path).
   For a same-origin request, `Origin` is NOT added by
   Tier 1 (spec sends it for same-origin non-GET in some
   cases — recorded as a follow-up, not Tier 1). The
   serialized origin comes from the document URL the
   binding already parses. If the caller set an `Origin`
   header, the forbidden-strip (§2.1) removes it first —
   the engine's value always wins.
4. **Preflight decision.** In `mode: 'cors'`, a cross-
   origin request needs a preflight iff it is NOT a
   CORS-safelisted method, OR it carries a CORS-unsafe
   request-header, OR the `use-CORS-preflight` flag is
   set (Tier 1 never sets that flag — record it). Check
   the preflight cache FIRST; on a hit, skip OPTIONS.
   On a miss, send the OPTIONS preflight through the SAME
   hook (same `FetchHook` — no new hook), validate (§2.1),
   and on success store the cache entry (max-age from the
   response, default 5 s). On preflight failure the
   promise rejects with a TypeError whose message names
   the failure (`"CORS preflight failed: …"` — the exact
   wording is the builder's, but it MUST NOT contain
   "not supported" and MUST distinguish preflight failure
   from the §4.10 check failure below).
5. **CORS check on the real response.** After the hook
   returns (or after a redirect chain — the hook returns
   the FINAL response; the check runs on the final
   response's headers ONLY, Tier 1 does not change
   redirect handling), run `cors_check` for cross-origin
   `mode: 'cors'` requests. On failure the promise
   rejects with a TypeError (`"CORS check failed:
   …"` — again, distinct wording, never "not
   supported"). A 304/407 response is EXEMPT from the
   check (spec §4.4 — record the exemption in a test).
6. **`Response.type`.** `make_response` defines `type`:
   `'basic'` for same-origin, `'cors'` for cross-origin
   CORS responses. (No `'opaque'` in Tier 1 — `no-cors`
   rejects, §2.2.1.) Same-origin `type` is `'basic'`
   even in `mode: 'cors'`.
7. **Credentials `include`.** The CORS check applies the
   `Allow-Credentials` rule (§2.1). Cookie attach: AUDIT
   `fetch_raw_with_headers` first — the per-context cookie
   jar exists (`veyra-net/src/cookies.rs`). If the hook
   path already attaches the context's cookies, `include`
   works end to end and the gate's credentials check
   proves it. If it does NOT attach cross-origin cookies,
   wire it in THIS milestone (the jar + client exist; this
   is plumbing, not a new subsystem) — and if the audit
   shows a real blocker, record the deviation BEFORE the
   fixed-tree run, with the exact behavior `include` then
   has. Do NOT ship `include` as a silent no-op.

### §2.3 What M138 must NOT touch

- **XHR** (`xhr_bindings.rs`) — stays same-origin-only;
  no `withCredentials`, no CORS. Tier 3.
- **Module loader** (`loader.rs`) — M137's no-CORS
  cross-origin loading stays exactly as is. Tier 2.
- **Redirect handling** — the client follows redirects as
  today; Tier 1 does not strip `Authorization` on a
  cross-origin redirect and does not convert methods
  (301/302 POST → GET is still the open follow-up).
  Record both as follow-ups, not Tier 1 work.
- **TAO / CORP / keepalive** — separate checks, out of
  scope (research §3 table).
- **`mode: 'same-origin'` behavior** — byte-identical to
  today, including the old rejection message.
- **The `fetch()` hook signature** — no new hook, no
  signature change; preflight goes through the same
  `FetchHook`.

### §2.4 Non-goals (all held)

`no-cors`/opaque responses; `navigate` mode; XHR CORS;
module-loader CORS + the `crossorigin` attribute;
`Response.type` values beyond `basic`/`cors`; redirect +
credentials interaction; same-origin `Origin` sending;
WPT `fetch/api/cors/` conformance runs (target for later
tiers — the gate is custom, like M137's).

## §3. Implementation

1. **Audit first:** read `fetch_binding` end to end
   (`bindings.rs:4920-5110`), `make_response` +
   `make_headers`, the `FetchHook` install path
   (`engine-api/lib.rs:1613`, `fetch_raw_with_headers`
   `:5252-5258` — cookie attach? redirect behavior?),
   the MIME essence parser (reuse, don't duplicate), and
   the `SharedDocState` fields (where the preflight cache
   goes). State the audit result in the eval doc §1
   (what the hook path does today, where the cache lives).
2. **New module `cors.rs`** (§2.1) with unit tests for
   every pure function (safelist predicates incl. the
   1024-byte rule + `Range` forms + `Content-Type`
   essences, `cors_check` all five steps incl. the
   credentials/wildcard matrix, preflight validation incl.
   non-ok status and `*`-with-`include` rejection,
   header filtering incl. `Expose-Headers` `*`). Count
   new tests explicitly — battery delta must be named,
   not discovered.
3. **Runtime tests** (hook stubbed, like the M137 tests):
   simple cross-origin GET with `Allow-Origin: *`
   resolves + body reads; without `Allow-Origin` rejects
   with the CORS-check message (NOT "not supported");
   `Allow-Origin` matching the serialized origin
   resolves, non-matching rejects; PUT without
   preflight-allow rejects at preflight; PUT with
   `Allow-Methods: PUT` resolves and the hook saw exactly
   ONE OPTIONS + ONE PUT; second identical PUT skips
   OPTIONS (cache hit — assert the hook saw ONE OPTIONS
   total); custom unsafe header without `Allow-Headers`
   rejects; `credentials: 'include'` + `Allow-Origin: *`
   rejects (wildcard does not apply); `include` +
   specific origin + `Allow-Credentials: true` resolves;
   response headers filtered (an `X-Secret` header is
   invisible via `headers.get`, an exposed one is
   visible); `Response.type` is `'cors'` cross-origin /
   `'basic'` same-origin; 304 exempt from the check;
   `mode: 'same-origin'` cross-origin still rejects with
   the OLD message; `no-cors` / `navigate` / unknown mode
   / unknown credentials reject; GET with a body rejects.
   HONEST rework of the two tests that pin the old
   behavior (§1): `fetch_cross_origin_rejects_with_type_
   error` → split into the allow/deny cases above (the
   old rejection survives ONLY under `mode:
   'same-origin'`); `fetch_other_methods_reject_and_hook_
   error_rejects` → PUT/DELETE resolve through the hook,
   the hook-error half stays.
4. **Fixture + jscompat:** reuse the M137 `xorigin`
   second server in both jscompat scripts; add CORS
   headers to its responses for the new fixture paths
   (`Allow-Origin: *` on the allow path, absent on the
   deny path, `Allow-Methods`/`Allow-Headers` on the
   preflight path). `browser-apis.html` gets new markers
   (`fetchx-allow`, `fetchx-deny` — the same
   `.then`/`.catch` shape as the existing `fetchx`).
   Replace the (F) cross-origin check with TWO checks:
   `'(F) fetch cross-origin with CORS allow succeeds'`
   and `'(F) fetch cross-origin without CORS allow
   rejects'`. jscompat 75 → **76** passed, deferred 0.
5. **Docs:** matrix row 128 (CORS) NOT_IMPLEMENTED →
   PARTIAL with the Tier 1 note (fetch only; XHR +
   modules still not gated); results-doc (F) rows
   reworked (row 114 replaced by the two new rows);
   `fetch_binding`'s doc comment updated (it currently
   says cross-origin "all reject"). Headline + §J
   narrative stay the 2026-11-22 snapshot (M132 §7.7
   re-baseline still open).

## §4. Gates

New gate scripts, one per driver (same shape as M132–M137):

- `crates/veyra-bidi/tests/client/puppeteer-cors-fetch-bidi.mjs`
- `crates/veyra-devtools/tests/client/playwright-cors-fetch.mjs`

Each gate runs its own pair of loopback `http` servers
(main origin + second origin, different ports — the M137
gate shape). The second-origin server serves the CORS
fixture paths with the exact headers each check needs
(allow `*`, allow specific origin, deny = no header,
preflight allow/deny variants) and COUNTS OPTIONS requests
(for the cache check). 8 checks each (suggested; the
builder may merge/split with a reason recorded in the
eval doc, but the count must be stated before the run).
Each probe is a separate `fetch()` in try/catch (a failed
fetch rejects the promise — no link-phase trap here):

1. Simple cross-origin GET, `Allow-Origin: *` → resolves,
   body reads back, `Response.type === 'cors'`.
2. Cross-origin GET, NO `Allow-Origin` → rejects with a
   TypeError whose message does NOT contain "not
   supported" (the CORS-check failure, not the old policy
   rejection).
3. Cross-origin GET, `Allow-Origin: <main origin>` →
   resolves; `Allow-Origin: <other origin>` → rejects.
   (Two probes, one check — the check asserts both.)
4. Preflight: PUT with `Allow-Methods: PUT` → resolves;
   the server saw exactly 1 OPTIONS + 1 PUT.
5. Preflight: PUT with `Allow-Methods: GET` only →
   rejects (preflight failure, message distinct from
   check 2's).
6. Preflight + header: POST with `X-Custom: 1` and
   `Allow-Headers: X-Custom` → resolves; without
   `Allow-Headers` → rejects.
7. Credentials: `credentials: 'include'` +
   `Allow-Origin: *` → rejects (wildcard does not apply
   with credentials); `include` + specific origin +
   `Allow-Credentials: true` → resolves.
8. Filtering + cache: cross-origin response carries
   `X-Secret: 1` and `X-Exposed: 1` with
   `Access-Control-Expose-Headers: X-Exposed` →
   `headers.get('X-Secret')` is null, `X-Exposed` reads
   back; then a second identical preflightable PUT →
   resolves with NO second OPTIONS (server OPTIONS count
   stays 1).

Negative control (REQUIRED, run live on the unmodified
tree): the old tree rejects EVERY cross-origin fetch with
`"cross-origin fetch not supported"`. Expected **0/8
both** — every check fails BECAUSE the throw is the old
one: checks 1/3/4/6/7/8 fail on the missing value, checks
2/5 fail on the MESSAGE (each asserts the error does NOT
contain "not supported", and the old message DOES contain
it — the same message-guard trick as M136 §7). If any
check passes on the old tree, the gate is corrected
BEFORE the fixed-tree run and the correction is recorded
(M112 precedent).

## §5. Deviations / follow-ups (open, recorded here)

- **No CORS for XHR or module fetches** — Tier 2 (modules
  + `crossorigin`) and Tier 3 (XHR + `withCredentials`)
  are separate milestones; the gate asserts NO XHR or
  module CORS behavior.
- **`no-cors`/opaque NOT built** — `mode: 'no-cors'`
  rejects honestly; `Response.type` has no `'opaque'`
  in Tier 1.
- **Same-origin `Origin` sending** — not in Tier 1
  (spec sends it for same-origin non-GET in some cases).
- **Redirect + credentials** — `Authorization` is not
  stripped on cross-origin redirect; 301/302 POST → GET
  conversion is still the open follow-up.
- The M132 §7.7 results-doc headline re-baseline is still
  open; NOT this milestone. The M135 §5.4 0-arg
  `resolve()` WebIDL arity message, the M136 §7
  `null`-prefix deviation, and the M137 §5.3 items are
  still open; NOT this milestone (do not bundle them in).

## §6. Verification (parent, after build)

Own runs: builds debug + release; gates 8/8 both + negctl
0/8 both (read in full); engine tests (new count named in
§3, incl. the `cors.rs` unit tests); battery (delta = the
new test count, named); regressions (+2 via the globs —
166 → 168); raw 16/16; Gate 3 23/23; probes 11/11 both;
old probe 3/3 (Wikipedia flake → proof run if it appears);
jscompat **76/0/0 both**. Logs in `~/workspace/m138-logs/`
(builder) and `~/workspace/m138-logs-v/` (parent); drivers
copied from `m137-logs-v/`, `L=` updated in ALL FOUR
drivers FIRST, then diffed. When M138 is DONE and verified,
the parent reports it to El — the CORS arc continues with
Tier 2 (modules) and Tier 3 (XHR) as separate milestones,
only on El's pick.
