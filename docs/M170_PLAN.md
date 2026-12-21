# M170 — Request/Response constructors + statics, Response.blob()/arrayBuffer() (chain item 14)

Chain item 14 of 25. El picked item 14 on 2026-12-06 20:50 WIB over document.write Tier 2.
Parent audit 2026-12-06 ~20:52 WIB. Live Fetch Standard text crawled 2026-12-06
(`~/workspace/m170-logs/fetch.bs`, 10,595 lines, `raw.githubusercontent.com/whatwg/fetch/main/fetch.bs`).

## §1 Goal and scope

IN:
- `Request` constructor global + prototype: `method`, `url`, `headers` ([SameObject]),
  `destination`, `referrer`, `referrerPolicy`, `mode`, `credentials`, `cache`, `redirect`,
  `integrity`, `keepalive`, `isReloadNavigation`, `isHistoryNavigation`, `signal`, `duplex`
  getters; `clone()`; Body mixin (`text()`, `json()`, `blob()`, `arrayBuffer()`, `bodyUsed`).
- `Response` constructor global + prototype: constructor `(body, init)`; statics
  `error()`, `redirect(url, status)`, `json(data, init)`; existing proto gains `blob()` and
  `arrayBuffer()` (text/json/clone/bodyUsed already exist from M152/M167).
- `fetch(Request)` — `fetch()` accepts a Request object as input, with `init` overriding
  per Fetch §4.1; `fetch(url, init)` behavior unchanged.
- Guard wiring (M166 D3, sharpened by M168): the `Request` / `RequestNoCors` / `Response`
  arms of `check_mutation` stop returning blanket `Allow` — forbidden request-headers
  (Request guard) and forbidden response-header names (Response guard) are silently
  ignored per the live validate steps (§2.4); request-no-cors gets the
  no-CORS-safelisted check in append.
- BodyInit extraction reuses `shared_body::extract_request_body` (already spec-shaped).

OUT (follow-ups, do not build):
- `Body.formData()`, `Body.bytes()`, `Body.textStream()` (Chrome 151) — follow-up.
- ReadableStream bodies + `duplex: "full"` — Veyra has no ReadableStream; stream arms
  of the Request constructor are unreachable, documented in §5.
- Honoring `redirect: "error"` / `"manual"` in the fetch loop (stored on the Request,
  not honored — the loop always follows; §5).
- Honoring cache modes (`no-store` etc.) — stored, not honored (M62 deviation (e) /
  M165 F2); `integrity` verification; `keepalive` enforcement.
- Request/Response in worker realms (item 16 owns worker surface; verify whether the
  globals land there via the shared install path and document it — do not silently
  install into workers).

## §2 Live Fetch Standard text (parent's own read)

### §2.1 Request (fetch.bs L8603–L8664 IDL; constructor steps L8852–~L9210)
- `constructor(RequestInfo input, optional RequestInit init = {})`; `RequestInfo` =
  `Request` or `USVString`. RequestInit members: method, headers, body, referrer,
  referrerPolicy, mode, credentials, cache, redirect, integrity, keepalive, signal,
  duplex, priority, window (null only).
- String input: parse with base URL — failure → TypeError; URL includes credentials →
  TypeError; fallbackMode = `"cors"`. Request input: copy the request, inherit its signal.
- `init.window` present and non-null → TypeError.
- mode: `"navigate"` → TypeError; fallbackMode applies when init.mode absent.
- `cache: "only-if-cached"` + mode ≠ `"same-origin"` → TypeError.
- method: not-a-method or forbidden method → TypeError, then normalize (uppercase).
  Forbidden method (L586): CONNECT, TRACE, TRACK. CORS-safelisted method (L582):
  GET, HEAD, POST.
- mode `"no-cors"` + non-safelisted method → TypeError; headers guard becomes
  `"request-no-cors"`.
- Headers: if init non-empty, copy + re-fill (sanitized through the guard); if
  init.headers exists, fill from it.
- GET/HEAD + body (init body or input body) → TypeError.
- Init body: extract (BodyInit extract, §2.3) with keepalive; default Content-Type
  appended when absent. Stream body (source null) without `init.duplex` → TypeError;
  stream body + mode neither same-origin nor cors → TypeError; set
  use-CORS-preflight flag.
- `signal`: init.signal if present, else input's signal; this.signal is a *dependent*
  abort signal built from it.
- Attribute defaults (domintro L8700–L8850): method GET, url = input URL,
  destination `""`, referrer `"about:client"` when defaulting, referrerPolicy `""`,
  mode `"cors"` (string input) / inherited, credentials `"same-origin"` (string input) /
  inherited, cache `"default"`, redirect `"follow"`, integrity `""`, keepalive false,
  isReloadNavigation / isHistoryNavigation false, duplex `"half"` only when set.

### §2.2 Response (fetch.bs L9323–L9344 IDL; initialize-a-response L9428–L9499)
- `constructor(optional BodyInit? body = null, optional ResponseInit init = {})`.
- initialize-a-response: status not in 200–599 → RangeError; statusText non-empty and
  not a reason-phrase token → TypeError; body + null-body-status → TypeError.
  Null body status (L1472): 101, 103, 204, 205, 304. Headers filled with guard
  `"response"`; body type appended as Content-Type when absent.
- Constructor steps (L9491–L9499): fresh response; headers = new Headers, guard
  `"response"`; body extracted if non-null; initialize-a-response.
- `Response.error()` (L9499+): new network-error response, guard `"immutable"`,
  type `"error"`, status 0.
- `Response.redirect(url, status = 302)` (L9500–L9530): parse URL — failure →
  TypeError; status not a redirect status (301, 302, 303, 307, 308) → RangeError;
  response created with guard `"immutable"`, status set, `Location` header appended
  (serialized URL, isomorphic-encoded).
- `Response.json(data, init)` (L9532–L9550): serialize data to JSON bytes
  (JSON.stringify — circular → TypeError from the serializer); extract; create with
  guard `"response"`; initialize-a-response with body type `"application/json"`.
- Getters: `type` (response type), `url` (empty when null, else serialized without
  fragment), `redirected` (URL list size > 1), `status`, `ok` (200–299), `statusText`,
  `headers` ([SameObject]).

### §2.3 BodyInit extract (fetch.bs L8190–L8290; typedef L8188–L8190)
- `BodyInit = ReadableStream | Blob | BufferSource | FormData | URLSearchParams | USVString`.
- Extract: Blob → source = blob, type = blob.type when non-empty; byte sequence →
  source = bytes; BufferSource → copy of bytes, no type; FormData → multipart encode,
  type `multipart/form-data; boundary=…`; URLSearchParams → urlencoded serializer,
  type `application/x-www-form-urlencoded;charset=UTF-8`; scalar string → UTF-8,
  type `text/plain;charset=UTF-8`; ReadableStream → stream, source null.
- `safely extract` (L8192): same, plus the keepalive size check (Veyra: no size cap —
  document as approximation).

### §2.4 Headers validate / append (fetch.bs L7984–L8005 validate; L8008–L8042 append)
- validate: bad name/value → TypeError; guard `"immutable"` → TypeError;
  guard `"request"` + (name, value) is a forbidden request-header → return **false**
  (silent no-op, NOT a throw); guard `"response"` + name is a forbidden
  response-header name → return **false**.
- Forbidden response-header name (L1277–L1282): byte-case-insensitive `Set-Cookie`,
  `Set-Cookie2`.
- Forbidden request-header: the M168 predicate `is_forbidden_request_header(name, value)`
  in `cors.rs` (name-only list + conditional X-HTTP-Method* rule) — item 14 calls this
  single predicate, never a duplicate in `headers.rs`.
- Append with guard `"request-no-cors"`: (name, combined-value) must be a
  no-CORS-safelisted request-header, else silently skipped; then remove privileged
  no-CORS request-headers.

## §3 Audit findings (parent, code as of 2026-12-06)

1. **No `Request` constructor exists.** `bindings.rs:7288` says so in a comment
   ("no `Request` constructor"). No `Request` global, no `__request_proto` in refs.
   `fetch()` input today (`fetch_binding`, `bindings.rs:7154`): a string, or a `URL`
   object (uses `href`); any other object is `to_string()`'d — a `Request` object
   would stringify to `"[object Object]"` and be fetched as a URL. That is the
   pre-M170 behavior the gate must pin as changed.
2. **No `Response` constructor global exists either** — but the Response *object*
   shape does: `ResponseData` (`bindings.rs:398`, body `Option<Vec<u8>>` + `used:
   Cell<bool>` from M167), `build_response_object` (:6842) defines data properties
   `ok`, `status`, `statusText`, `url`, `type`, `redirected`, `headers` (the last via
   `make_headers` with `HeadersGuard::Immutable`), and `build_response_proto` (:6708)
   holds `text()` / `json()` / `clone()` / `bodyUsed` (get-only accessor). The proto
   is stored in refs as `__response_proto` (:11234, installed :10878). The constructor
   is the missing piece, plus `blob()` / `arrayBuffer()` on the proto.
3. **`build_response_object` already takes (body, status, url, type, redirected,
   headers)** — the constructor and the statics can build through it, with
   `statusText` derived from `reason_phrase(status)` (already the case). Note:
   `Response.error()` needs status 0 and type `"error"`; `redirect()` needs status
   + `Location` header + guard immutable on its headers object.
4. **Body extraction is shared and spec-shaped**: `shared_body::extract_request_body`
   (`shared_body.rs:36`) handles string / URLSearchParams / FormData / Blob /
   ArrayBuffer / views with the spec's default Content-Types, and rejects anything
   else with TypeError (the M65 rule). It is used by both `fetch()` and XHR. The
   Request constructor, the Response constructor, and `fetch(Request)` all reuse it.
   **Known deviation, do NOT silently change**: shared_body's URLSearchParams type is
   `application/x-www-form-urlencoded` (no `;charset=UTF-8`), while the live text
   says `application/x-www-form-urlencoded;charset=UTF-8` (§2.3). Changing it changes
   shipped `fetch()` wire bytes. Keep as-is this milestone; record the deviation in
   §5 and file it as a follow-up.
5. **Guard arms are stubs**: `HeadersGuard` (`headers.rs:86`) has Request /
   RequestNoCors / Response arms; `check_mutation` (:151) returns `Allow` for all
   three — the comment at :146 says "no code path constructs those guards yet
   (item 14)". `make_headers_object` (`headers.rs:400`) and `read_init_headers`
   (`bindings.rs:7115`) are the fill paths. The validate semantics of §2.4 need a
   three-way outcome (Allow / SilentIgnore / Throw) — `check_mutation` currently
   only distinguishes Allow vs Throw (Immutable). Extend it; do not bypass it.
6. **`is_forbidden_request_header(name, value)` exists** (`cors.rs:275`, M168) with
   unit tests (:1088–:1183, js-gated). `strip_forbidden_headers` (:299) already uses
   it. Item 14 wires the *same* predicate into the Request-guard validate path.
7. **M169 rule applies**: never capture a `JsObject` in a `make_native` closure —
   look prototypes (`__request_proto`, `__response_proto`) up from refs at call
   time. The M169 m47 regression was exactly this mistake (ProgressEvent ctor
   captured the proto; dead realm's root survived `force_collect()`).
8. **AbortSignal exists** (`abort_bindings.rs`; `fetch()` already reads `init.signal`
   into `signal: Option<Rc<RefCell<AbortSignalState>>>`). Whether a *dependent*
   abort signal can be built (spec: Request.signal is a dependent signal) is an
   open audit question — check `abort_bindings.rs` for a follow/compose helper; if
   none exists, `signal` is the same object (init.signal ?? input.signal ?? a fresh
   signal) and the approximation is documented in §5.
9. **Relative-URL base**: the Request constructor parses string input "with baseURL"
   (the settings object's API base URL). Reuse whatever base `fetch()` uses for
   relative URLs today — find it in `fetch_binding` / the fetch hook path and use
   the same one; do not invent a second base.
10. **Response `url` for constructed responses is `""`** (no URL list) and
    `redirected` is false; `type` is `"default"`. `Response.error().type` is
    `"error"`, status 0, `ok` false.

## §4 Design (builder's call on file layout; constraints are normative)

- New native data `RequestData` (parallel to `ResponseData`): url, method, headers
  list, body `Option<Vec<u8>>` + `used: Cell<bool>`, mode, credentials, cache,
  redirect, referrer, referrerPolicy, integrity, keepalive, signal (shared ref or
  None), destination `""`, duplex `Option<"half">`. `headers` exposed as a [SameObject]
  Headers object with guard `"request"` (or `"request-no-cors"` when mode is no-cors
  — set the guard at construction, after the init-fill sanitization step).
- `__request_proto` in `__veyra_refs`, same pattern as `__response_proto` and M169's
  `__progress_event_proto`. `build_request_object` mirrors `build_response_object`:
  data properties for the scalar getters, `headers` as a defined data property
  holding the [SameObject] Headers object.
- Body mixin shared: one `try_consume`-style helper serving both `ResponseData` and
  `RequestData` (M167's `try_consume` at `bindings.rs:6454` is Response-specific —
  generalize it or add the Request twin; do not duplicate the consume-first-then-
  TypeError logic by hand in a second place). `text()` / `json()` / `blob()` /
  `arrayBuffer()` + `bodyUsed` on both protos. `blob()` returns a Blob object via
  `blob_bindings.rs` (check the constructor helper there); `arrayBuffer()` returns an
  ArrayBuffer via the existing `make_array_buffer` helper.
- `Request.clone()`: fresh RequestData copying url/method/headers/body-bytes (clone of
  a used body → TypeError, Fetch §5.5 clone step 1); the clone's `used` is fresh
  false; headers list copied (not shared).
- `Response` constructor global: `new Response(body, init)` per §2.2; `Response.error`
  / `.redirect` / `.json` as statics on the constructor object. `redirect()` URL
  parsing reuses the URL parser (same as Request input parsing); `json()` reuses
  Boa's `JSON.stringify` via the context (circular input → TypeError propagates).
- `fetch(Request)`: `fetch_binding` first checks `downcast_ref::<RequestData>()`;
  when input is a Request, the request record is (url, method, headers, body,
  signal, mode, credentials, redirect) from the object, then `init` overrides
  field-by-field exactly as `fetch()` does today for a string URL (method,
  headers *replace*, body, signal, mode, credentials, redirect). GET/HEAD + body
  → TypeError. The downstream hook call is unchanged — same (method, headers, body,
  signal, mode, credentials, redirect) tuple it receives today.
- Guard wiring: `check_mutation` gains the validate semantics — Request guard +
  `is_forbidden_request_header(name, value)` → silent ignore; Response guard +
  name in {`Set-Cookie`, `Set-Cookie2`} (byte-case-insensitive) → silent ignore;
  RequestNoCors guard → the no-CORS-safelisted check on append (combined value).
  `set()` is validate + delete + append; `delete()` validates the guard too
  (immutable → TypeError; forbidden names → silent no-op per the same validate).
- File layout: prefer a new `request_bindings.rs` for the Request constructor +
  proto + `RequestData` (bindings.rs is already ~12k lines; M169 kept XHR-upload in
  `xhr_bindings.rs`); the Response constructor + statics sit next to
  `build_response_object` in `bindings.rs` (or move with the builder's judgment —
  record the choice in the eval). No JS values stored in statics; no prototype
  captured in closures (M169 rule, §3.7).
- `new Request()` / `new Response()` with no arguments: Request requires input
  (missing → TypeError from WebIDL); Response body defaults null, init {}.

## §5 Deviations and approximations to document in the eval

- D1. `redirect: "error"` / `"manual"` stored on the Request and passed to the hook
  tuple, but the fetch loop always follows redirects (M151: redirect is read only
  for the no-cors rule). Follow-up: wire redirect mode into the `client.rs`
  redirect loop (same family as the M168 §5.3 redirect-target revalidation
  follow-up).
- D2. Cache modes stored, never honored (M62 deviation (e) / M165 F2). `integrity`
  stored, never verified. `keepalive` stored, never enforced (no size cap in
  safely-extract either).
- D3. `Request.signal` is the same signal object (init.signal ?? input.signal ??
  fresh), not a spec dependent signal — unless `abort_bindings.rs` already has a
  compose helper, in which case use it. Aborting the Request's signal must still
  abort `fetch(request)`.
- D4. ReadableStream bodies rejected with TypeError ("unsupported body type" via
  shared_body); the constructor's stream arms (duplex-required, mode check,
  preflight flag) are unreachable. `duplex` reflects init only.
- D5. URLSearchParams default Content-Type lacks `;charset=UTF-8` (§3.4) — shared
  with shipped `fetch()`; follow-up, not changed here.
- D6. `Response.url` for constructed responses is `""`; `redirected` false;
  `type` `"default"` (error: `"error"`). `Response.redirect()` responses are
  guard-immutable; `Response.error()` likewise.
- D7. `referrer` attribute returns `"about:client"` by default; the internal
  referrer slot is `"client"` — the fetch hook must not send a literal
  `Referer: about:client` header (it doesn't today; verify).
- D8. Worker realms: document whether the new globals land there (see §1 OUT).

## §6 Eval doc, gate, and verification

- Eval doc: `docs/REQUEST_RESPONSE_EVALUATION.md`, §§1–7. **The builder fills §§3
  and 6 itself from its own logs before reporting done** (M168 rule; the M169
  fix-round agent did not and the parent had to fill §3 — do not repeat).
- Gate: new `puppeteer-request-response-bidi.mjs` in
  `crates/veyra-bidi/tests/client/`, run on BOTH drivers (BiDi + CDP/Playwright).
  Checks (builder sets the final count; aim ~24–30, every evaluate total):
  Request ctor string/Request input, URL parse failure, credentials → TypeError,
  window non-null → TypeError, navigate mode → TypeError, only-if-cached +
  non-same-origin → TypeError, forbidden method CONNECT/TRACE/TRACK → TypeError,
  method normalization (get → GET), GET + body → TypeError, defaults
  (method/url/mode/credentials/cache/redirect/referrer/destination/integrity/
  keepalive/flags), headers fill + [SameObject] identity, Request guard silent-ignore
  of `Cookie` (+ conditional X-HTTP-Method* via the M168 predicate), Response-guard
  silent-ignore of `Set-Cookie`, no-cors mode + non-safelisted method → TypeError,
  clone independence + used-body clone → TypeError, bodyUsed + double-consume →
  TypeError, text/json/blob/arrayBuffer round-trips, `fetch(new Request(...))`
  end-to-end (GET + POST with body + custom header), fetch init overrides Request,
  Response ctor status range (199/600 → RangeError), statusText token check,
  null-body-status + body → TypeError (204), statics error/redirect/json (incl.
  redirect bad status → RangeError, bad URL → TypeError, json circular → TypeError),
  `instanceof` + proto identity for both globals.
- Negctl: run the gate against the **M169 binaries** (debug
  `1ec5ad601397f5262fa1d717492ae5c7ab579e2f0b7847e078eeba958f0eb0f9`, release
  `4e3726ab17c40165a047d8377edf8344b5c50c17afb56de7dbc17894a34d51ed`, saved in
  `~/workspace/m169-logs-v/`). Target **0/N** — every check touches the new
  constructors, so all must fail on the old binary. Any check passing on M169 is a
  vacuous check: rewrite it.
- Battery / regressions / raw / Gate 3 / jscompat / lib / matrix / CDP: same 11-phase
  parent-verification shape as M166–M169. New regression script = the gate file
  (236 → 237 expected). Unit tests for the new Rust code are js-gated (stub stays
  75, TND stays 104/47 — same shape as the M168 `cors.rs` tests). Matrix:
  Request/Response constructor rows flip to VERIFIED (parent counts independently).
  CDP: no new methods expected (92/16).
- Gates-prev: re-run the M166 (14/14), M167 (14/14), M168 (17/17), M169 (17/17)
  gates — `fetch()` input handling changed, so the cors-fetch gates must stay green.

## §7 Verification drivers and logs

- Builder log dir: `~/workspace/m170-logs/` (fetch.bs evidence already saved there).
  Parent log dir: `~/workspace/m170-logs-v/` (parent copies all drivers + the
  builder's saved binaries there before its own verification, per the M166–M169
  pattern — `L=` updated in EVERY copied driver, diffed against M169's).
- Builder writes its own `run-verification.sh` + per-suite drivers in `m170-logs/`
  (copy M169's and update `L=`; the parent does the same for `-v`). The builder
  watchdog (`m170-builder-watchdog`, 15m, goal-owned) guards the builder driver;
  the parent watchdog (`m170-parent-watchdog`) guards the parent driver — both use
  the M166 post-tally design (stay alive until the `done-report-sent` /
  `builder-tally-verified` marker exists; foreground runs only, never background
  launches from a tick; never kill node/veyra mid-suite; never compare ps UTC
  start times against the WIB clock).
- Binaries: save `veyra-debug-m170` + `veyra-release-m170` in the builder log dir
  at the boundary; the parent's touch-forced rebuild must reproduce BOTH shas
  exactly before gates (M166–M169: debug rebuilds ARE byte-stable here).
