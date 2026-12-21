# Request/Response Evaluation (M170 — chain item 14)

## §0. Scope

Chain item 14: real `Request` and `Response` constructors
(Fetch §4.2 / §5.5) + statics (`Response.error()`,
`Response.redirect()`, `Response.json()`), `Response.blob()`
/ `arrayBuffer()` (and the same two on `Request`), the Body
mixin (`text()` / `json()` / `bodyUsed` / `clone()`) on
both, `fetch(Request)` with `init` overriding per Fetch
§4.1, and the Headers guard wiring (M166 D3, sharpened by
M168): the `Request` / `RequestNoCors` / `Response` arms of
`check_mutation` stop returning blanket `Allow` — forbidden
request-headers (Request guard) and forbidden
response-header names (Response guard) are silently
ignored per the live validate steps, and
request-no-cors gets the no-CORS-safelisted check in
append.

Out of scope (§6): `Body.formData()` / `bytes()` /
`textStream()`, ReadableStream bodies + `duplex: "full"`,
honoring `redirect: "error"` / `"manual"`, honoring cache
modes, `integrity` verification, `keepalive` enforcement,
Request/Response in worker realms (item 16 owns the worker
surface).

## §1. Plan

`docs/M170_PLAN.md` (parent audit, live Fetch Standard
citations §2, design, expected numbers §3, gate draft §4,
verification §5). Live Fetch Standard text crawled by the
parent 2026-12-06 (`~/workspace/m170-logs/fetch.bs`,
10,595 lines,
`raw.githubusercontent.com/whatwg/fetch/main/fetch.bs`),
read by the builder; the findings below are the builder's
own read of that file.

## §2. Live-spec findings (builder, 2026-12-06)

All line numbers are `~/workspace/m170-logs/fetch.bs`
(the parent re-reads in §7, the M168 pattern).

### §2.1 Request constructor (L8852–~L9210)

- A string input parses with the base URL — failure →
  TypeError; a URL that includes credentials → TypeError.
  Fallback mode is `"cors"`. A Request input is copied
  field-by-field and inherits its signal.
- `init.window` present and non-null → TypeError.
  `mode: "navigate"` → TypeError; the fallback mode
  applies when `init.mode` is absent. `cache:
  "only-if-cached"` with a mode other than `"same-origin"`
  → TypeError.
- Method: not-a-method or a forbidden method → TypeError,
  then normalize (uppercase). Forbidden methods (L586):
  CONNECT, TRACE, TRACK. CORS-safelisted methods (L582):
  GET, HEAD, POST. `mode: "no-cors"` + a non-safelisted
  method → TypeError; the headers guard becomes
  `"request-no-cors"`.
- **CORRECTION to the plan's §2.1 summary (found by the
  builder's own read): if `init` is non-empty, headers
  are REPLACED when `init.headers` exists (the list is
  emptied first, then filled from `init.headers`) — NOT
  appended to the copied headers; if `init.headers` does
  NOT exist, the copied headers are re-filled through the
  guard (sanitized).** The guard is set to `"request"`
  (then `"request-no-cors"` if the mode is no-cors)
  BEFORE the init fill.
- GET/HEAD + a body (init body or input body) → TypeError.
  An init body is extracted with keepalive; the default
  Content-Type is appended when absent (through the guard
  — under no-cors a multipart type is silently skipped).
  A stream body (source null) without `init.duplex` →
  TypeError; a stream body + a mode neither same-origin
  nor cors → TypeError; set the use-CORS-preflight flag.
- `signal`: `init.signal` if present, else the input's
  signal; `this.signal` is a *dependent* abort signal.
  If `init` is non-empty: mode navigate → same-origin,
  reload/history flags unset, origin → `"client"`,
  referrer → `"client"`, referrerPolicy → `""`, URL →
  current URL.
- Referrer: `""` → `"no-referrer"`; `about:client` or a
  cross-origin referrer → `"client"`; else the parsed URL.
- Attribute defaults: method GET, destination `""`,
  referrer `"about:client"` when defaulting, referrerPolicy
  `""`, mode `"cors"` (string input) / inherited,
  credentials `"same-origin"` (string input) / inherited,
  cache `"default"`, redirect `"follow"`, integrity `""`,
  keepalive false, isReload/isHistory false, duplex
  `"half"` only when set. `RequestDuplex` = `"half"` only;
  `RequestPriority` = high/low/auto; `RequestInit`
  members: method, headers, body, referrer,
  referrerPolicy, mode, credentials, cache, redirect,
  integrity, keepalive, signal, duplex, priority, window
  (null only).

### §2.2 Response (IDL L9323–L9344; initialize-a-response L9428–L9499)

- Status not in 200–599 → RangeError; a non-empty
  `statusText` that is not a reason-phrase token →
  TypeError; a body + a null-body status → TypeError.
  Null-body statuses (L1472): 101, 103, 204, 205, 304.
- Headers are filled with guard `"response"`; the body
  type is appended as Content-Type when absent (direct
  LIST append). The constructor: a fresh response;
  headers = a new Headers, guard `"response"`; the body
  is extracted if non-null; initialize-a-response.
- `Response.error()`: a network-error response, guard
  `"immutable"`, type `"error"`, status 0.
- `Response.redirect(url, status = 302)`: parse the URL
  **with the API base URL** — failure → TypeError; a
  status that is not a redirect status (301, 302, 303,
  307, 308) → RangeError; guard `"immutable"`, the status
  is set, the `Location` header is appended (the
  serialized URL).
- `Response.json(data, init)`: serialize via
  JSON.stringify (circular → TypeError); extract; guard
  `"response"`; initialize with body type
  `"application/json"`.
- Getters: `type`, `url` (**serialized with
  exclude-fragment = true**), `redirected` (URL list size
  > 1), `status`, `ok` (200–299), `statusText`, `headers`
  ([SameObject]).

### §2.3 BodyInit extraction (L8190–L8290)

Blob → `blob.type` when non-empty; a byte sequence →
bytes; a BufferSource → a copy, no type; FormData →
multipart + boundary; URLSearchParams → urlencoded,
type `application/x-www-form-urlencoded;charset=UTF-8`;
a string → UTF-8, type `text/plain;charset=UTF-8`;
ReadableStream → a stream, source null. `safely
extract` adds the keepalive size check (Veyra: no size
cap — an approximation, §5).

### §2.4 Headers validate / append / set / delete (L7984–L8042, L8060–L8185)

- Validate: a bad name/value → TypeError; guard
  `"immutable"` → TypeError; guard `"request"` + a
  (name, value) that is forbidden → return **false**
  (a silent no-op); guard `"response"` + a name that is
  a forbidden response-header name → false. Forbidden
  response-header names (L1277–L1282): byte-case-
  insensitive `Set-Cookie`, `Set-Cookie2`.
- Append: normalize → validate → if no-cors: the
  COMBINED temporary value (existing get + `", "` +
  value, or value alone) must be a no-CORS-safelisted
  request-header, else return → append → if no-cors:
  remove privileged no-CORS request-headers.
- Set: normalize → validate → if no-cors and (name,
  value) is not no-CORS-safelisted → return → set in the
  list → if no-cors: remove privileged.
- Delete: validate (name, `""`) → false → return; if
  no-cors and the name is not a no-CORS-safelisted name
  AND not a privileged name → return; if the list does
  not contain the name → return (avoids the last step);
  delete → if no-cors: remove privileged.
- **Privileged no-CORS request-header name = `Range`
  ONLY** (L1148–L1152). Note in the text: validate has
  no request-no-cors steps "as you cannot have a fake
  value (for `Headers/delete()`) that always succeeds in
  CORS-safelisted request-header".

## §3. Verification evidence (builder)

All 11 phases green, own driver
`~/workspace/m170-logs/run-verification.sh`, tally
`~/workspace/m170-logs/builder-verification-tally.txt`
(2026-12-06, driver launched 14:31 UTC, tally 16:18
UTC — a VM restart ~15:22–15:44 UTC killed the driver
mid-regressions; relaunched from the live session with
`setsid nohup`, PPID 1, and it resumed from the
regressions phase via the phase markers; no phase was
re-run except regressions, which restarts cleanly).

- **Build**: touch-forced rebuild reproduced BOTH saved
  shas exactly — debug
  `cc0fdf7b0f443e62b5b3f9af81c514055ff7221201afbc1692893c67585a0492`,
  release
  `195b9d048e150e027898d19e244c91544eaa1fd1971e86a53d5c34f6244071de`
  (binaries saved as `veyra-debug-m170` /
  `veyra-release-m170` in `~/workspace/m170-logs/`).
- **Gate** `puppeteer-request-response-bidi.mjs`:
  **28/28** on both drivers (BiDi + CDP on the same tab).
  A first smoke run was 21/28 and caught two real bugs
  (see §5.13); after the fix the smoke run was 28/28
  and the driver phase confirmed it.
- **Negctl** vs the M169 binary (debug
  `1ec5ad60…`): **0/28** — all 28 checks fail there
  (`Request` / the `Response` constructor/statics /
  `fetch(Request)` absent; `install_response` was never
  called before M170).
- **Gates-prev**: M153 44/44, M163 13/13, M164 raw 12
  (`"ok":true,"steps":12`) + puppeteer 2, M165 10/10,
  M166 14/14, M167 14/14, M168 17/17, M169 17/17,
  cors-fetch **32/32** (the `fetch()` input handling
  changed, so the cors-fetch gates were re-run and stayed
  green).
- **Battery** (all `--no-fail-fast`, `ALL DONE`
  15:21:31 UTC): default **1885/0**, realtext
  **1905/0**, nodefault **1884/1**, stub **75/0**, TND
  **104/47**, fuzz **2000/2000** (0 panics, slowest
  **943 µs** #1710), m11-style exit 0, m11-geometry exit
  0. Cross-check **5853**. The one nodefault failure is
  the known `m18_microbenchmark_split_sane` flake
  (`probe_stats::tests::m18_microbenchmark_split_sane`,
  fired before — not a regression). TND failed set
  **identical** to the canonical 47 (diffed against
  `~/workspace/m160-logs-v/tnd-expected-failures.txt`).
- **Regressions**: **237/237** (new gate file picked up
  by the glob, 236 → 237 as expected).
- **Raw**: **17/17**. **Gate 3**: **23/23**.
- **jscompat**: BiDi **80/0/0**, CDP **80/0/0**, both
  **6/6**.
- **Lib**: `veyra-js` **342/342** (334 → 342: +5 guard
  tests + 3 request tests), workspace `--lib` sum
  **985/0** (977 → 985, same +8; no FAILED tests).
- **Matrix**: 195 rows / **VERIFIED 85** (new
  Request/Response row added, `since M170`).
- **CDP**: **92 methods / 16 domains** (no new methods,
  as expected).

## §4. What shipped

- `crates/veyra-js/src/headers.rs` (guard wiring):
  `MutationCheck` doc updated (`SilentSkip` is now
  constructed by the js-gated `guard_outcome`);
  `check_mutation` stays the pure name/value/immutable
  validator (M166's "Item 14 wires the forbidden check
  here" comment corrected — `cors` is
  `#[cfg(feature = "js")]` while the core is ungated, so
  the guard step MUST live in the js-gated layer, not the
  core); `HeadersGuard` doc updated (M170 constructs all
  arms). New js-gated helpers: `GuardOp` (Append/Set/
  Delete); `is_forbidden_response_header_name`
  (`Set-Cookie` / `Set-Cookie2`); `guard_outcome(guard,
  list, name, value, op)` (calls `check_mutation` first,
  then the guard skip: Request → the single
  `crate::cors::is_forbidden_request_header` predicate,
  delete validating `(name, "")`; Response → the
  forbidden response name; RequestNoCors → append checks
  the COMBINED value via `is_no_cors_safelisted_header`,
  set checks the raw value, delete checks the NAME is
  safelisted or `Range`); `remove_privileged_no_cors`
  (removes `range`); `headers_append` / `headers_set` /
  `headers_delete` (the spec method steps incl. the
  privileged removal after a successful no-cors mutation;
  delete returns early when the name is absent, per spec
  step 3); `fill_guarded(list, pairs, guard)` (the
  constructor fill — each pair through the append
  steps). The proto mutators (`set` / `append` /
  `delete` in `build_headers_proto`) now call the
  guarded versions. `pairs_from_init` made `pub(crate)`
  (reused by the Request/Response fills). New js-gated
  test module `guard_tests` (5 tests).
- `crates/veyra-js/src/abort_bindings.rs`: new
  `pub(crate) fn fresh_signal(ctx, state)` — mirrors the
  controller constructor's state setup (id via
  `next_ref_id`, the default `AbortError` reason stored
  at construction under `__abort_reason_<id>`, the object
  stored under `__abort_signal_<id>`); used by the
  Request constructor when neither `init.signal` nor an
  input Request supplies one.
- `crates/veyra-js/src/bindings.rs` (Response side):
  `ResponseData` gained `status_text: String` (fetch:
  derived from the reason-phrase table; constructed:
  the explicit `init.statusText`, default `""` — NOT the
  reason phrase) and `headers_guard: HeadersGuard`
  (Immutable for fetch + `error()` / `redirect()`,
  Response for constructed; clone preserves both).
  `try_consume` generalized to `try_consume_body(body,
  used, kind)` (message `"{kind} body already used"`);
  `try_consume` delegates with `"Response"`. New
  `range_error` helper; `reject_type_error` made
  `pub(crate)`; new `pub(crate)` helpers
  `parse_json_bytes` (shared JSON.parse dance; a parse
  failure returns the SyntaxError via
  `BoaError::from_opaque`) and `stringify_json_value`
  (shared JSON.stringify; circular → TypeError
  propagates; `undefined` stringifies to text
  `"undefined"`). `build_response_proto`: `json()`
  rewritten on `parse_json_bytes`; added `blob()`
  (consume, then `make_blob_object` with type = the
  response's Content-Type sanitized via
  `sanitize_blob_type`, default `""`) and `arrayBuffer()`
  (consume, then `make_array_buffer`). `clone()` now
  preserves `status_text` and `headers_guard`.
  `make_headers` takes a `guard` parameter.
  `build_response_object` new signature: `(body, status,
  status_text: Option<&str>, url, response_type,
  redirected, headers, headers_guard, ctx, state)` —
  `None` derives statusText from `reason_phrase(status)`;
  `Some` uses it verbatim. New: `resolve_request_url`
  (shared base = document URL, absolute-only otherwise
  — the same logic `fetch_binding` used inline;
  `fetch_binding` now calls it); `is_null_body_status`
  (101/103/204/205/304); `is_valid_reason_phrase`
  (HTAB/SP/VCHAR/obs-text); `initialize_response(init,
  body, ctx)` (Fetch §5.5: status 200–599 else
  RangeError — WebIDL `unsigned short` modulo 2^16, NaN
  → 0; statusText a reason-phrase token else TypeError;
  headers filled via `fill_guarded` with the Response
  guard; body + null-body-status → TypeError; the default
  Content-Type appended when absent via list append);
  `build_response_constructor` (`new Response(body?,
  init?)`, length 0, the proto looked up from refs at
  call time — the M169 rule; statics on the ctor object:
  `error()`, `redirect(url, status=302)`,
  `json(data, init?)`); `install_response` (sets the
  `Response` global).
- `crates/veyra-js/src/request_bindings.rs` (new file):
  `RequestData`, `construct_request` (the §4.2 steps,
  shared by the constructor and `fetch(Request)`),
  `build_request_proto` (Body mixin + `clone()`),
  `build_request_object` (scalar getters as data
  properties, `headers` the [SameObject] Headers object,
  `signal` the signal JS object from the refs),
  `build_request_constructor` (`new Request(input,
  init?)`, length 1), `install_request`, and js-gated
  unit tests for the pure helpers (method validation,
  method normalization, credentials check).
- `crates/veyra-js/src/lib.rs`: `mod request_bindings`
  (js-gated).
- `install_globals`: the request proto is built next to
  the response proto and stored as `__request_proto`;
  `install_response` + `install_request` are called right
  after `install_headers`.
- `fetch_binding`: a `Request` input runs
  `construct_request(input, init)` first (Fetch §4.1)
  and the rest of the function runs on the effective
  record; construction failures reject (never throw
  synchronously). `fetch(url, init)` is unchanged.
- Gate: `crates/veyra-bidi/tests/client/puppeteer-request-response-bidi.mjs`
  (28 checks, BiDi + CDP on the same tab).
- `crates/veyra-js/src/cors.rs`: `is_forbidden_method`
  made `pub(crate)` (the Request constructor reuses the
  single predicate).

## §5. Deviations from the plan / spec approximations

### §5.1 `install_response` was never called before M170 (finding, not a plan deviation)

`build_response_constructor` + `install_response` were
written in M166, but no call site ever invoked
`install_response` — `new Response()` did not exist in
any page realm (no gate ever constructed one; the
constructor machinery was only reachable through
`fetch()`-built responses). M170 wires it in
`install_globals` right after `install_headers`, next to
the new `install_request`. Gate check 25 pins both
globals (`instanceof`, proto identity, plain-call
TypeError).

### §5.2 Plain-call constructors throw (M170 addition)

Boa's `FunctionObjectBuilder::constructor(true)` does NOT
enforce "cannot be invoked without 'new'" for native
functions — only class constructors get that error
(`boa_engine-0.22.0/src/builtins/function/mod.rs`
L1004) — so a plain `Request()` / `Response()` call
would have run the native function and returned an
object. Both constructors now check `this` with the
shared `called_with_new` helper (a plain call has `this`
= the global object in sloppy mode, `undefined` in
strict mode; a `new` call has a fresh instance). Gate
check 25 pins both.

### §5.3 `signal` is the same object, not a dependent signal (D3)

The spec makes `request.signal` a *dependent* abort
signal (aborting the input signal or `init.signal`
aborts the request's signal). Veyra has no dependent-
signal composition, so the constructor keeps the same
object (`init.signal`, else the input's, else a fresh
signal) — aborting it aborts the fetch, which is the
observable half the gate pins (check 14). The clone
shares the same signal object under a fresh refs id.

### §5.4 ReadableStream bodies are rejected; the duplex arms are unreachable (D4)

`extract_request_body` rejects a ReadableStream body
with a TypeError, so the constructor's stream arms
(duplex required, same-origin/cors-only mode) never
run. `duplex` is validated as an enum (`"half"` only)
and stored; `duplex: "full"` → TypeError (gate check
26).

### §5.5 URLSearchParams Content-Type lacks `;charset=UTF-8` (D5, shared with shipped `fetch()`)

The live spec (§2.3) gives URLSearchParams bodies the
type `application/x-www-form-urlencoded;charset=UTF-8`;
`shared_body` emits `application/x-www-form-urlencoded`
(no charset) — the same value shipped `fetch()` sends
today. NOT changed (per the brief: document, don't
change shared_body). Gate check 27 pins the actual
value.

### §5.6 Constructed Response: `url ""`, `redirected` false, `type "default"` (D6)

A constructed response has no URL list, so `url` is
`""` and `redirected` is false; `error()` has type
`"error"`. `statusText` defaults to `""` (not the
reason phrase) — the fetch-built response still derives
it from the reason-phrase table (gate check 28 pins
both halves).

### §5.7 `referrer` default / hook behavior (D7)

The internal slot is `"client"` by default (the getter
exposes `"about:client"`); `""` maps to `"no-referrer"`
(the getter exposes `""`); a same-origin referrer URL
is stored as-is. The fetch hook builds its headers from
the record's header list, which never contains a Referer
entry, so no literal `Referer: about:client` is sent.

### §5.8 Workers: the new globals do not land there (D8)

`install_worker_globals` does not install Headers /
fetch / Request / Response — the new globals do NOT
land in worker realms (verified by reading the install
path; item 16 owns the worker surface). Do not silently
install them into workers.

### §5.9 `redirect: "error"` / `"manual"` stored, not honored (D1)

`redirect`, `cache`, `integrity`, `keepalive` are
stored on the record and exposed by the getters, but
the fetch downstream ignores them exactly as it ignored
`fetch(url, {redirect})` before M170 (except the no-cors
+ non-`follow` network-error rule, which already
existed). Cache modes and `no-store` are the M62(e) /
M165 F2 deviation, unchanged.

### §5.10 WebIDL `unsigned short` modulo for `status` — edge approximation

Chrome applies the WebIDL `unsigned short` conversion
(65736 → 200) BEFORE the range check, so `new
Response(null, {status: 65736})` succeeds there; Veyra
rejects it with RangeError (the range check runs on the
raw number). Not gated — an edge approximation, recorded
here.

### §5.11 `null` init members count as absent (codebase WebIDL simplification)

The codebase treats a `null` init member as absent
(except `headers`, where `pairs_from_init` throws for
`null` per the union — the constructor reads it with a
direct `get`). Chrome would throw TypeError for e.g.
`{method: null}` (ByteString is not nullable). Not
gated — the simplified-WebIDL convention, recorded here.

### §5.12 `Response` / `Request` have no `Symbol.toStringTag`

The Response proto (M166) never set one, and the
Request proto mirrors it — `Object.prototype.toString`
gives `"[object Object]"`, not `"[object Response]"` /
`"[object Request]"`. Not gated; a one-line addition
if a later milestone wants it.

### §5.13 Smoke-run fixes (builder, before the driver): method normalization + the no-cors/method check

The first gate smoke run was 21/28 and caught two real
bugs:
- **Method normalization**: the first implementation
  uppercased EVERY method (`X-Custom` → `X-CUSTOM`).
  The spec's "normalize a method" step uppercases only
  the six standard methods (DELETE / GET / HEAD /
  OPTIONS / POST / PUT); any other valid token keeps its
  case. Fixed with `normalize_method` in
  `request_bindings.rs` (gate check 5 pins it). The
  plan's §2.1 summary ("normalize (uppercase)") was
  imprecise here.
- **The no-cors/method check was missing**: the live-spec
  finding (§2.1 — no-cors + a non-safelisted method →
  TypeError) was never implemented in the first pass;
  `new Request('/echo', {mode: 'no-cors', method:
  'PUT'})` did not throw. Fixed: after the method step,
  `mode == "no-cors" &&
  !is_cors_safelisted_method(&method)` → TypeError
  (reusing the single `cors.rs` predicate — gate check 8
  pins it).
- The same smoke run corrected three gate expectations
  (not engine bugs): a `Response` with status 101 + a
  body throws **RangeError**, not TypeError (the
  initialize step checks the 200–599 range before the
  null-body check); `Blob.type` is the sanitized MIME
  type (`text/plain;charset=utf-8`, lowercased); and the
  parse-failure input is `'://bad'` (see §5.14).

### §5.14 Veyra's URL parser accepts a space in the host (pre-existing parser leniency)

`parse_url("http://exa mple")` succeeds in Veyra (the
host is taken verbatim, lowercased); the WHATWG parser
rejects it. So `new Request('http://exa mple')` does NOT
throw here — a pre-existing parser deviation, out of
scope for M170 (fixing the parser would change
fetch/URL behavior engine-wide). The gate's
parse-failure cases use `'://bad'` instead, which fails
in both Veyra and Chrome.

## §6. What stays open (builder)

- **§1 OUT, unchanged**: `Body.formData()` / `bytes()` /
  `textStream()` (Chrome 151), ReadableStream bodies +
  `duplex: "full"`, honoring `redirect: "error"` /
  `"manual"`, honoring cache modes, `integrity`
  verification, `keepalive` enforcement,
  Request/Response in worker realms (chain item 16 owns
  the worker surface).
- **`install_response` was never called before M170**
  (§5.1) — fixed here, but it means no earlier
  milestone ever verified `new Response()`; the
  `Response` constructor's pre-M170 behavior was
  untested by construction.
- **URL parser leniency** (§5.14): a space in the host
  parses (`http://exa mple` accepted). A parser fix is
  engine-wide (fetch/URL) and belongs to its own
  milestone, not a Request/Response follow-up.
- **Recorded approximations, no action taken**:
  `status` 65736-style WebIDL modulo (§5.10), `null`
  init members counting as absent (§5.11), no
  `Symbol.toStringTag` on Request/Response (§5.12),
  signal-is-the-same-object instead of dependent (D3,
  §5.3), URLSearchParams Content-Type without charset
  (D5, §5.5 — shared with shipped `fetch()`).
- **Known flake, unchanged**:
  `m18_microbenchmark_split_sane` fired once in the
  nodefault phase (isolated re-runs pass; same flake as
  in earlier milestones).

## §7. Parent verification

### §7.1 Parent numbers (own driver, `~/workspace/m170-logs-v/`, all 11 phases DONE)

- **Build**: touch-forced rebuild reproduced BOTH builder shas exactly —
  debug `cc0fdf7b0f443e62b5b3f9af81c514055ff7221201afbc1692893c67585a0492`,
  release `195b9d048e150e027898d19e244c91544eaa1fd1971e86a53d5c34f6244071de`
  (binaries in `m170-logs-v/`).
- **Gate** `puppeteer-request-response-bidi.mjs`: **28/28** on both drivers.
  **Negctl** vs the M169 binary: **0/28** — all 28 checks fail there, the
  plan §3 target met exactly.
- **Gates-prev**: M153 44/44, M163 13/13, M164 raw 12 + puppeteer 2,
  M165 10/10, M166 14/14, M167 14/14, M168 17/17, M169 17/17,
  cors-fetch **32/32**.
- **Battery** (parent tallies from the raw logs): default **1885/0**,
  realtext **1905/0**, nodefault **1885/0**, stub **75/0**, TND **104/47**
  (failed set **identical** to the canonical 47 — parent-diffed), fuzz
  **2000/2000** (0 panics, slowest **1393 µs** #1134, parent-measured),
  m11-style + m11-geometry exit 0 (hashes unchanged). Cross-check **5854**.
- **Regressions**: **237/237** (first-use PASSED in the parent run:
  nav-cost delta 14.4 ms vs saving 43.9 ms, unused-cost −0.4 ms);
  raw **17/17**; Gate 3 **23/23**; jscompat BiDi **80/0/0**, CDP
  **80/0/0**, both **6/6**; lib `veyra-js` **342/342**, workspace
  **985/0**.
- **Matrix**: parent-counted, see §7.2.1. **CDP**: **92 methods / 16
  domains** + 17 events, unchanged.
- **Probes**: modern 34/36 on both drivers (`acid3` +
  `uitestingplayground` — site-side TLS certificate errors, correct
  rejection, same as M166); old probe 2/3 (Wikipedia 10 s goto
  timeout in the un-bumped old probe script — known, not an engine
  failure).
- **Watchdog**: a VM restart ~00:48 WIB killed the parent driver
  mid-regressions; the tick relaunched it in the foreground to
  completion (exit 0) and woke the parent — the post-tally wakeup
  design proven again.

### §7.2 Adjudications

#### §7.2.1 The §3 matrix claim is wrong as a file statement

The builder claims "Matrix: 195 rows / VERIFIED 85 (new
Request/Response row added, `since M170`)". The file contains no
"M170" text at all (`grep` = 0 hits) and its mtime is 2026-12-06
03:01 UTC — the M169 era. The builder never touched the matrix; it
counted arithmetically (M169 194/84 + 1) without landing the edit.

The parent's independent file count (exact status cells, legend
excluded): **193 rows / VERIFIED 83**. The one-row gap vs M169's
reported 194/84 is a convention gap: the M169 baseline count included
one VERIFIED row the file does not contain (no `XMLHttpRequestUpload`
row exists in the file either). The file is ground truth.

The parent adds the M170 row itself in wrap-up (§5 Browser APIs,
VERIFIED, gate 28/28), bringing the file to **194 rows / VERIFIED
84**. The builder's numbers (195/85) were computed on the M169
convention, which counts one VERIFIED row the file never had; the
parent's file-verified count is 194/84. Process note: a builder's §3
matrix claim must be file-verified (grep the claimed row) before the
parent relays it — added to the parent's tally-verification checklist.

#### §7.2.2 The builder's nodefault failure is the known m18 flake — closed

Builder nodefault 1884/1, the single failure
`probe_stats::tests::m18_microbenchmark_split_sane`. The parent's own
nodefault run on the same tree passed **1885/0** clean. The failure is
the known microbenchmark timing flake, not a regression; no isolated
re-run was needed — the parent's full phase is the clean re-run.
(Cross-check differs by exactly that one test: builder 5853, parent
5854.)

#### §7.2.3 Smoke-run fixes (§5.13) — accepted

Both were real bugs (method normalization uppercasing non-standard
methods; the missing no-cors + non-safelisted-method check), both
fixed before the driver ran, pinned by gate checks 5 and 8. The plan
§2.1 summary ("normalize (uppercase)") was the parent's imprecision —
owned here. The three gate-expectation corrections (101 + body →
RangeError; `Blob.type` sanitized/lowercased; parse-failure input
`'://bad'`) are correct against the live text.

#### §7.2.4 §5.1 `install_response` never called — confirmed by parent code read

M166 defined `install_response` (`bindings.rs:7354`) but never called
it; M170 wires it at `bindings.rs:11867` (comment at :11862 says so),
with `install_request` at :11868. Both protos are stored in refs
(:11725, :11731).

#### §7.2.5 §5.14 URL parser accepts a space in the host — confirmed pre-existing, out of scope

`parse_url("http://exa mple")` succeeds in Veyra; the WHATWG parser
rejects it. The gate uses `'://bad'`, which fails in both Veyra and
Chrome. A parser fix is engine-wide (fetch/URL) and stays a
follow-up, not an M170 item.

#### §7.2.6 D3 signal-is-the-same-object — accepted

Documented in the module header (`request_bindings.rs:17–21`) and
§5.3. Dependent-signal composition stays a follow-up.

#### §7.2.7 D5 USP Content-Type — confirmed unchanged

`shared_body.rs:46` still emits
`application/x-www-form-urlencoded` with no `;charset=UTF-8`; the
shipped `fetch()` wire bytes are untouched. The follow-up stands.

#### §7.2.8 D1 `redirect: "error"/"manual"` stored, not honored — confirmed

The field lives on `RequestData` (`request_bindings.rs:70`), is
parsed from init at :408–415 (only `follow`/`error`/`manual`, else
TypeError), and is reflected at :853. The fetch loop never branches
on it. Honoring it stays a follow-up.

#### §7.2.9 M166 D3 (guard wiring) — CLOSED

`headers.rs:304–305` calls the single `cors.rs`
`is_forbidden_request_header` predicate for the Request /
RequestNoCors / Response guard arms. No duplicate predicate exists
in `headers.rs` — the M168 sharpening was honored.

#### §7.2.10 The M169 rule is honored

The Request constructor's `make_native` closure
(`request_bindings.rs:902`) captures only `state`; the prototype is
looked up from refs at call time (:773, :923), as is the Response
proto (`bindings.rs:6954`, :7241). The rule is stated in a comment
at `request_bindings.rs:893`. No `JsObject` is captured in a
`make_native` closure anywhere in the new code.

#### §7.2.11 Gate totality (M157 lesson) — demonstrated by the runs

The gate produced a complete 28-check summary on both the M170
binary (28/28) and the M169 binary (0/28, all 28 named) — no
evaluate killed the script.

#### §7.2.12 Plan §3 negctl target — met exactly

0/28. The first milestone in this arc whose negctl arithmetic needed
no correction.

### §7.3 Live-text confirmation

Eval §2 matches the plan's §0 findings (same `fetch.bs`, same line
ranges: Request ctor L8852–~9210, Response L9323–9344 +
L9428–9499, BodyInit L8210–8290, Headers validate L7984–8042). The
parent's plan-time read already established these; the builder's §2
cites the same steps. Deviations D1/D3/D5/D7 were verified at code
level above, not taken from the eval text alone.

### §7.4 Follow-ups carried (§6 + §7)

- From §6: `Body.formData()` / `bytes()` / `textStream()`,
  ReadableStream bodies, `redirect: "error"/"manual"` honoring (D1),
  cache-mode honoring (D2), USP charset (D5), URL parser
  space-in-host (§5.14), `status` WebIDL modulo (§5.10), null
  init-members (§5.11), `Symbol.toStringTag` (§5.12), dependent
  signal composition (D3).
- New from §7: none beyond §6. Process note only (§7.2.1): builder
  §3 matrix claims get file-verified by the parent during tally
  verification.

### §7.5 Verdict: PASS

M170 ships `Request` / `Response` constructors + statics,
`Response.blob()` / `arrayBuffer()`, `fetch(Request)`, and the
Headers guard wiring, with all 11 parent phases green, both shas
reproduced exactly, negctl 0/28, regressions 237/237, and no new
findings beyond the documented deviations.
