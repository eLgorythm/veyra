# M138 — EVALUATION: CORS Tier 1 for `fetch()` (Origin + CORS check + preflight + header filtering)

## §0. Summary

First milestone of the CORS arc (El 2026-11-24 13:13, picked
"Gas CORS Tier 1" after M137 closed the six-DEFERRED chain).
M137 proved cross-origin MODULES load with NO CORS checks; the
riset harian 2026-11-24 mapped real CORS as an arc, and
recommended Tier 1 = `fetch()` simple-request + CORS check +
preflight + response-header filtering. That is this
milestone — `fetch()` ONLY. XHR stays same-origin-only (Tier 3),
module-loader CORS stays unbuilt (Tier 2), `no-cors`/opaque
stays unbuilt (Tier 3).

- Gates: **8/8 BiDi, 8/8 CDP** (fixed tree, corrected
  gate — §4.2).
- Negative control: **0/8 both** (unmodified tree — §4.1).
- Engine tests: **21 new + 2 reworked** (§3.2) — 11
  `cors.rs` unit tests + 10 new runtime fetch tests.
- jscompat: **76/0/0 both** (75 → 76, deferred 0).
- Matrix row 128 (CORS) NOT_IMPLEMENTED → PARTIAL (fetch only);
  results-doc (F) rows reworked (row 114 replaced by two rows).

## §1. Problem and evidence

### §1.1 The audit (done before any engine change)

- `fetch_binding` (`crates/veyra-js/src/bindings.rs:4920-5110`):
  init reads ONLY `method`/`headers`/`body`/`signal` — no
  `mode`, no `credentials`. Method restricted to GET/POST
  (`"fetch() only supports GET and POST"`). Cross-origin
  rejects with `TypeError: cross-origin fetch not
  supported` (same-origin = scheme + host + effective port
  vs the document URL; no document URL → fail closed).
  The hook runs synchronously; without a signal the
  promise settles before `fetch()` returns; with a signal
  the hook still runs inline and settlement goes through a
  delivery job. TWO hook call sites, TWO `make_response`
  call sites — both inside `fetch_binding`.
- `make_response` (`bindings.rs:4693+`): `ok`/`status`/
  `statusText`/`url` are `define_data`'d; `ResponseData`
  holds only the body; headers are projected via
  `make_headers(result.headers)`. `Response.type` does NOT
  exist. `make_response` has EXACTLY two callers, both in
  `fetch_binding` — so its signature can change safely.
- `FetchHook` (`runtime.rs:195-196`): `(url, method,
  headers, body) -> Result<FetchResult, String>` — request
  headers pass THROUGH the hook, so `Origin` can be added
  in the binding; `FetchResult` carries status / headers /
  body / `final_url`, so the CORS check and the header
  filter have everything they need. NO hook signature
  change is needed, and none is made.
- Engine hook (`engine-api/lib.rs:1613`, via
  `fetch_raw_with_headers` `:5252-5258`): GET goes through
  `fetch_raw_with_headers`, other methods through
  `fetch_raw_with_method`; in the real client
  (`HyperClient`, `veyra-net/src/client.rs:1111+`) ALL
  paths funnel into `fetch_with_cache` → ONE send loop
  (`client.rs:~900-1010`): request built with method +
  body + `user-agent` + `accept: */*` + caller headers,
  then cookies attached domain-matched via
  `CookieJar::header_for(&current)` (`cookies.rs:274` —
  domain/path/expiry/`secure` matching, NO same-origin
  restriction) for EVERY request, including cross-origin,
  re-attached per redirect hop; redirects followed (max 5)
  with the SAME method + body resends, no 303→GET
  conversion, no `Authorization` strip (both recorded
  follow-ups, §5). Consequence for §2.2.7:
  **`credentials: 'include'` works end to end with ZERO
  plumbing** — the jar + client already attach
  cross-origin cookies. The flip side, recorded as a
  deviation (§5.4): `credentials: 'omit'` (and
  cross-origin `same-origin`) do NOT suppress cookies —
  the client attaches unconditionally and the hook
  signature carries no credentials channel; changing it
  is forbidden by the plan (§2.3). The CORS check itself
  (Allow-Credentials rule) IS enforced in the binding.
- MIME essence parser: `HttpResponse::content_type()`
  (`veyra-net/src/client.rs:225-233`) = split on `';'`,
  trim, lowercase. NO free function exists — the plan's
  "reuse, do not duplicate" is honored by extracting a
  `pub fn content_type_essence(&str) -> String` in
  `veyra-net` and refactoring `content_type()` to call
  it; `cors.rs` calls the same function.
- `SharedDocState` (`runtime.rs:978+`): the `import_map`
  field (`:1050`) is the model — the preflight cache goes
  next to it as a plain field, initialized in `Default`
  (both struct-literal constructions use
  `..SharedDocState::default()`, so no other site needs
  the field). The cache instance IS the network-partition
  boundary: one `SharedDocState` per document, a
  navigation rebuilds the runtime, so the spec's
  partition-key component of the cache key is implicit in
  the instance — the binding has no context id to put in
  the key, and no separate partition field is invented.
- jscompat (F) (`jscompat-bidi.mjs:318-321`): `'(F) fetch
  same-origin'` (must keep passing) and `'(F) fetch
  cross-origin rejects (same-origin-only policy)'` — the
  second pins the OLD policy and MUST be reworked (§3.4).
  Fixture `browser-apis.html` writes the `fetch` /
  `fetchx` markers; the M137 `xorigin` second server
  already exists in both jscompat scripts and serves the
  same fixture dir — reused, with CORS headers added for
  the new fixture paths.
- Runtime fetch tests (`runtime.rs:5279-5496`, 7 tests):
  `fetch_cross_origin_rejects_with_type_error` (`:5351`)
  and `fetch_other_methods_reject_and_hook_error_rejects`
  (`:5378`) pin the OLD behavior and need HONEST rework
  (§3.3, M137 §3.2 precedent — rework, never weaken).
  `canned_hook` (`:5184`) returns canned responses for
  `example.com` URLs and `Err("network down")` otherwise
  — CORS runtime tests use a SEPARATE `cors_canned_hook`
  helper; `canned_hook` is untouched.
- `xhr_bindings.rs:675-693`: XHR rejects cross-origin
  (`"cross-origin request not supported"`) — UNTOUCHED
  in Tier 1 (Tier 3).

## §2. Design

### §2.1 What shipped

- **New module `crates/veyra-js/src/cors.rs`** (all CORS
  logic in ONE module, pure functions + one cache type,
  no Boa, no network — `#[cfg(feature = "js")]` in
  `lib.rs`):
  - `is_cors_safelisted_method` (GET/HEAD/POST);
    `is_cors_safelisted_header` — names `Accept`,
    `Accept-Language`, `Content-Language`, `Content-Type`
    (essence via `veyra-net`'s
    `HttpResponse::content_type_essence`, the MIME gate's
    parser — one parser, not two), `Range` (only
    `bytes=start-end`, never suffix/open-ended); other
    safelisted values must not contain a CORS-unsafe
    request-header byte (controls except HTAB 0x09 + DEL
    0x7F); `request_headers_need_preflight` (any unsafe
    header, OR safelisted values totalling > 1024 bytes).
  - `is_forbidden_header_name` + `strip_forbidden_headers`
    — the full spec §2.2.2 list (Origin, Cookie, Referer,
    Host, Connection, Content-Length, Set-Cookie, Sec-*,
    Proxy-*, plus Accept-Charset, Accept-Encoding,
    Access-Control-Request-*, Cookie2, Date, DNT, Expect,
    Keep-Alive, TE, Trailer, Transfer-Encoding, Upgrade,
    Via); JS-set forbidden headers are REMOVED silently.
  - `cors_check(origin, credentials_include,
    response_headers)` — the 5-step §4.10 core, exact
    message strings (`"CORS check failed: …"`).
  - `build_preflight_headers` (OPTIONS: `Accept: */*`,
    `Origin`, `Access-Control-Request-Method`,
    `Access-Control-Request-Headers` comma-joined with NO
    space) + `validate_preflight_response` (status
    200–299; method listed or safelisted; every unsafe
    header listed; `*` rejected when credentials mode is
    `include`; max-age parsed, default 5 s) — returns the
    cacheable max-age, errors as `"CORS preflight
    failed: …"`.
  - `PreflightCache` + `PreflightCacheKey` (§4.9) —
    exact-match keys (origin, URL, credentials flag,
    method, sorted unsafe header names); a stricter-than-
    spec cache (extra preflights, never a hole). The cache
    INSTANCE is the partition boundary (see §1.1).
  - `filter_response_headers` — CORS-safelisted response
    headers + `Access-Control-Expose-Headers` names
    (`*` only when credentials mode is NOT `include`).
- **`veyra-net`**: `HttpResponse::content_type_essence`
  extracted as a `pub` associated fn; `content_type()`
  refactored to call it (behavior identical).
- **`SharedDocState.preflight_cache`** (`runtime.rs`,
  `#[cfg(feature = "js")]` field + `Default` init, next
  to `import_map`).
- **`fetch_binding` rework** (`bindings.rs`): parses
  `init.mode` (`cors` default / `same-origin` /
  `no-cors` / `navigate` — exact WebIDL-enum match;
  `no-cors`/`navigate` reject `"… is not supported
  yet"`, unknown rejects `"… is not supported"`) and
  `init.credentials` (`same-origin` default / `include` /
  `omit`; unknown rejects); GET/POST-only restriction
  LIFTED (any method); GET/HEAD with a body rejects;
  forbidden headers stripped before the default
  content-type is applied; `mode: 'same-origin'`
  cross-origin keeps the OLD rejection byte-identically;
  no document URL → fail closed; `Origin` (serialized
  via new `serialize_origin` helper — scheme + host +
  effective port, port omitted when it is the scheme
  default) sent on cross-origin requests only; preflight
  decision on the final pre-`Origin` headers, cache
  checked first, OPTIONS through the SAME hook,
  validated, max-age cached; CORS check on the final
  response (304/407 exempt); the hook now runs ONCE,
  before the signal match, and the check applies to its
  result in BOTH settlement paths (signal job and
  inline); `make_response` takes
  `cors_credentials_include: Option<bool>` and defines
  `Response.type` (`'cors'` + filtered headers for
  cross-origin `mode: 'cors'`, `'basic'` + unfiltered
  otherwise — no `'opaque'` in Tier 1). Doc comment
  updated (it said cross-origin "all reject").

### §2.2 What M138 must NOT touch (verified untouched)

- **XHR** (`xhr_bindings.rs`) — no edit; still
  same-origin-only (`"cross-origin request not
  supported"`).
- **Module loader** (`loader.rs`) — no edit; M137's
  no-CORS cross-origin loading unchanged.
- **Redirect handling** — no edit; client still follows
  redirects with the same method + body, no
  `Authorization` strip, no 301/302 POST → GET.
- **`FetchHook` signature** — no edit; preflight goes
  through the same hook.
- **`canned_hook`** (runtime tests) — untouched; CORS
  tests use the new `cors_canned_hook` helper.
- **`mode: 'same-origin'` behavior** — byte-identical,
  pinned by the reworked runtime test.
- TAO / CORP / keepalive — untouched.

## §3. Implementation

### §3.1 Files changed

- `crates/veyra-js/src/cors.rs` — NEW (11 unit tests).
- `crates/veyra-js/src/lib.rs` — `#[cfg(feature =
  "js")] mod cors;`.
- `crates/veyra-js/src/runtime.rs` —
  `SharedDocState.preflight_cache` field + `Default`
  init; new `cors_canned_hook` test helper; 2 reworked
  + 10 new runtime fetch tests.
- `crates/veyra-js/src/bindings.rs` — `fetch_binding`
  rework + `make_response` signature (`type` +
  filtering) + `serialize_origin` helper + doc comment.
- `crates/veyra-net/src/client.rs` —
  `HttpResponse::content_type_essence` extracted.
- `crates/veyra-bidi/tests/client/puppeteer-cors-fetch-bidi.mjs`
  — NEW gate (8 checks).
- `crates/veyra-devtools/tests/client/playwright-cors-fetch.mjs`
  — NEW gate (8 checks).
- `tests/jscompat-fixtures/browser-apis.html` — two new
  marker divs (`fetchx-allow`, `fetchx-deny`).
- `tests/jscompat-fixtures/data-deny.json` — NEW fixture
  (deny side of the (F) checks).
- `crates/veyra-bidi/tests/client/jscompat-bidi.mjs` +
  `crates/veyra-devtools/tests/client/jscompat-cdp.mjs`
  — xorigin server adds `Access-Control-Allow-Origin: *`
  for `/data.json` only; (F) cross-origin check replaced
  by the TWO new checks.
- `docs/TEST_CAPABILITY_MATRIX.md` — row 128 → PARTIAL.
- `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md` — row 114
  replaced by two rows.

### §3.2 Engine tests (new + reworked — battery delta TBD)

**21 new test fns + 2 reworked** (battery delta, measured:
+21 in default/realtext/nodefault, +0 in stub — all
js-featured):

- `cors.rs` unit tests — **11 new**: safelisted
  methods; safelisted header names/values (incl.
  `Content-Type` essences + control-byte rule);
  `Range` forms; preflight-needed + 1024-byte rule;
  forbidden names (full spec list) + strip; `cors_check`
  wildcard/credentials matrix (incl. literal `"null"`,
  OWS trimming, case-insensitive names); preflight
  validation (status, methods, headers, `*`-with-
  `include`, max-age parse/default); preflight headers;
  cache hit/miss/expiry + key canonicalization;
  response filtering (safelist + expose, `*` with/without
  `include`); unsafe header names lowercased/deduped.
  All **11/11** pass (`cargo test -p veyra-js --lib cors`).
- Runtime fetch tests (`runtime.rs`) — **10 new + 2
  reworked**, all pass (**18/18** in the `fetch` filter):
  - REWORKED `fetch_cross_origin_rejects_with_type_error`
    → `fetch_cross_origin_cors_allow_resolves_and_deny_rejects`
    (allow `*` + matching origin resolve with `type`
    `'cors'`, same-origin `type` `'basic'`, deny + other-
    origin reject with the CORS-check message, never "not
    supported"; all 5 GETs reach the hook, the 4
    cross-origin ones carry the serialized Origin).
  - NEW `fetch_cross_origin_same_origin_mode_keeps_old_rejection`
    (the old rejection survives ONLY under `mode:
    'same-origin'`, hook never called).
  - REWORKED `fetch_other_methods_reject_and_hook_error_rejects`
    → `fetch_put_resolves_through_hook_and_hook_error_rejects`
    (PUT resolves through the hook; hook-error half
    unchanged).
  - NEW `fetch_cors_preflight_put_resolves_and_denied_put_rejects`
    (OPTIONS carries Origin + ACRM; denied PUT rejects
    at preflight, PUT never reaches the hook).
  - NEW `fetch_cors_preflight_cache_skips_second_options`
    (1 OPTIONS total for 2 identical PUTs).
  - NEW `fetch_cors_preflight_unsafe_header_needs_allow_headers`
    (POST + `X-Custom` resolves with Allow-Headers,
    rejects without).
  - NEW `fetch_cors_credentials_include_wildcard_rejects_and_specific_resolves`.
  - NEW `fetch_cors_response_headers_filtered`
    (`X-Secret` null, `X-Exposed` `'1'`, `Content-Type`
    visible).
  - NEW `fetch_cors_304_exempt_from_check`.
  - NEW `fetch_mode_and_credentials_rejections`
    (`no-cors` / `navigate` / unknown mode / unknown
    credentials, hook never called).
  - NEW `fetch_get_with_body_rejects`.
  - NEW `fetch_cors_forbidden_origin_header_is_stripped`
    (caller `Origin` dropped; same-origin sees none,
    cross-origin sees exactly one — the engine's).
  - One test-authoring miscount fixed during the run:
    the allow/deny test asserted 4 hook calls but the
    page makes 5 GETs (incl. same-origin `/api/data`);
    the assertion was corrected to 5 with the Origin
    expectation split by origin (test-side fix only).

### §3.3 Fixture + jscompat

- M137 `xorigin` second server reused in both jscompat
  scripts; it now adds `Access-Control-Allow-Origin: *`
  ONLY for `/data.json` — every other path serves no
  ACAO header (deny side).
- `browser-apis.html` gains `fetchx-allow` /
  `fetchx-deny` markers; the driver injects the xorigin
  URLs via `page.evaluate` (same pattern as the M137
  `xorigin` module check — the HTML cannot know the
  random xorigin port). The allow marker records
  `status:type:body` (`cross-ok:200:cors:{...}`).
- The (F) cross-origin check is replaced by TWO checks:
  `'(F) fetch cross-origin with CORS allow succeeds'`
  and `'(F) fetch cross-origin without CORS allow
  rejects'`. jscompat 75 → **76** passed, deferred 0
  (measured both drivers — §6).

## §4. Gates

### §4.1 Negative control: 0/8 both (plan's gate as written, no correction)

Run live on the unmodified tree BEFORE any engine change
(`gate-bidi-negctl.log`, `gate-cdp-negctl.log`): BiDi
**0/8**, CDP **0/8**, exit 1 both. All eight checks fail
with `TypeError: "cross-origin fetch not supported"` —
checks 1/3/4/6/7/8 fail on the missing value, checks 2/5
fail on the MESSAGE (each asserts the error does NOT
contain "not supported", and the old message DOES contain
it — the M136 §7 message-guard trick). No gate
correction was needed.

One gate-script bug found by the negctl run itself: the
CDP driver was generated with `['cdp', '--port', '0']`
(`veyra: unknown command 'cdp'`, no summary line). The
correct command is `['devtools', '--port', '0']` with the
`listening on 127.0.0.1:(\d+)` port parse (same as the
M137 CDP gate). Fixed in the script, re-run: CDP 0/8.
A script bug, not an engine issue, and it was caught by
the negctl run doing its job.

### §4.2 Fixed-tree gate: 8/8 both

First fixed-tree run: **7/8 both** — check 4 failed on
BOTH drivers with `OPTIONS /put.json=1 PUT=2`. A GATE bug,
not an engine bug: check 4 asserts `PUT /put.json === 1`
and check 8 asserts `PUT /put.json === 2`, both evaluated
against the FINAL server counters — check 8's second PUT
makes 4's assertion unpassable. The engine was right (the
PUTs, the OPTIONS count, and the cache behavior were all
correct). Correction (M112 precedent): check 8 uses its OWN
fixture path `/put2.json` (same preflight-allow fixture) and
does TWO PUTs to it itself; check 4 keeps `/put.json`. The
negctl 0/8 stands for the corrected gate: on the old tree
every fetch rejects with the old message regardless of
path, so checks 4 and 8 fail identically under either
spelling (no check's pass condition depends on the split).
Re-run on the corrected gate: BiDi **8/8** (exit 0), CDP
**8/8** (exit 0).

## §5. Deviations

### §5.1 No CORS for XHR or module fetches (deliberate, recorded)

Tier 2 (modules + `crossorigin`) and Tier 3 (XHR +
`withCredentials`) are separate milestones; the gate
asserts NO XHR or module CORS behavior.

### §5.2 `no-cors`/opaque NOT built

`mode: 'no-cors'` rejects honestly; `Response.type` has
no `'opaque'` in Tier 1.

### §5.3 Same-origin `Origin` sending

Not in Tier 1 (spec sends it for same-origin non-GET in
some cases).

### §5.4 `credentials: 'omit'` does not suppress cookies (audit-found deviation)

The client attaches domain-matched cookies to EVERY
request (see §1.1), and the `FetchHook` signature carries
no credentials channel — so an `omit` (or cross-origin
`same-origin`) fetch still sends the context's matching
cookies. The CORS check's Allow-Credentials rule IS
enforced; only the cookie-suppression half of `omit` is
missing. Fixing it needs a credentials channel to the
client (hook-signature change or a per-request flag) —
a future milestone, not Tier 1. The gate does NOT assert
cookie absence under `omit`.

### §5.5 Preflight response's `Allow-Origin` is NOT checked (plan-literal)

The plan's preflight validation checks status +
Allow-Methods + Allow-Headers (+ the `*`-with-`include`
rule); the CORS check runs on the MAIN response. The
Fetch Standard §4.8 also checks the preflight
response's `Allow-Origin` — Tier 1 does not. This leaks
nothing: the preflight response's headers are never
exposed to JS, and the main response still goes through
the full §4.10 check. Follow-up for a later tier.

### §5.6 Still open (NOT this milestone)

- The M132 §7.7 results-doc headline re-baseline.
- The M135 §5.4 0-arg `resolve()` WebIDL arity message.
- The M136 §7 `null`-prefix deviation.
- Redirect + credentials: `Authorization` not stripped
  on cross-origin redirect; 301/302 POST → GET
  conversion still open.

## §6. Tallies (builder)

- Builds: debug **52.97 s** exit 0; release **3m 10.67 s**
  exit 0.
- Gates (fixed tree, corrected gate §4.2): BiDi **8/8**,
  CDP **8/8**, exit 0 both. Negative control: **0/8 both**.
- Engine tests: **21 new + 2 reworked** (§3.2) —
  `cors` unit 11/11, runtime `fetch` filter 18/18.
- Battery (all phases exit 0 except true-nodefault's
  expected 101): default **1642/0** (+21 vs M137's 1621),
  realtext **1662/0** (+21), nodefault **1642/0** (+21),
  stub **63/0** (+0 — the new tests are js-featured),
  true-nodefault **73/47** (same 47-name set as M137,
  diff-verified identical), fuzz **2000/2000, 0 panics**
  (slowest 16,376 µs #0), M11 **✓✓** (both hash tests
  pass), cross-check **5082/47**.
- Regressions: **168/168 effective**. As-run 166/168:
  `playwright-wikipedia.mjs` (the known DEBUG-binary
  10 s goto-timeout flake — proof run: release binary,
  30 s timeout, goto 5,367 ms, bodyChars 146,806) and
  `puppeteer-network-post-bidi.mjs`. The network-post
  failure was a REAL M138 behavior change, not a flake:
  the M65 gate pinned the old rule in two places —
  `echoRequests().length === 3` and `out.put ===
  'TypeError:fetch() only supports GET and POST'` — but
  M138 intentionally lifts the GET/POST-only restriction
  (plan §3.3), so the PUT now reaches the wire as the
  4th /echo request. Gate corrected (M112 precedent):
  count 3 → 4, step 5 now asserts PUT resolves +
  `seen[3]` is the PUT + 4 server hits; re-run:
  **ALL STEPS OK**. The corrected gate was NOT in the
  original 166/168 run — the 168 count is 166 as-run +
  the corrected post gate + the Wikipedia proof.
- Raw: **16/16**. Gate 3: **23/23**.
- Probes: BiDi **11/11**, CDP **11/11** (as-run).
- Old probe: **3/3 effective** (2/3 as-run — Wikipedia
  goto timed out at 10 s on the DEBUG binary, the known
  flake; proof run: release binary, 30 s timeout, goto
  10,003 ms — just over the old timeout, confirming
  timing, not a defect — screenshot 23,673 bytes,
  textContent 146,806, innerText 109,530, all
  baseline-matching).
- jscompat: **76/0/0 both** (`{"ok":true,"passed":76,
  "failed":[],"deferred":[]}`).
- VM restart #45 cut the first regressions attempt at
  45/168 logs (run log empty, no process left) — re-run
  from scratch, never tallied partial.

## §7. Parent verification

Parent-verified independently (own builds, gates, engine
tests, battery, regressions, raw, Gate 3, probes, jscompat,
code reads). M138 is DONE.

### §7.1 Tallies (parent, own runs)

- Builds: debug exit 0 (3.76 s incremental — the tree was
  already built by the builder), release exit 0 (1.05 s
  incremental). Warnings: 3, all pre-existing — `let mut
  shared` unused-mut at `bindings.rs:920`, `:941` and
  `observer.rs:215`. None is in an M138-edited region
  (`fetch_binding` is at ~4920+, `make_response` at
  ~4693+; `observer.rs` was not touched at all). Count
  unchanged from M137's reported 3.
- Gates (fixed tree, corrected gate): BiDi **8/8** exit 0,
  CDP **8/8** exit 0 (own runs,
  `~/workspace/m138-logs-v/gate-bidi.log`,
  `gate-cdp.log`). Negative control: builder logs read in
  FULL — **0/8 both**, every failure showing the OLD
  messages (`"cross-origin fetch not supported"` /
  `"fetch() only supports GET and POST"`). The negctl ran
  the plan's gate as written (check 8 still referencing
  the shared `/put.json` counters); the §4.2 correction
  does not change the negctl outcome — see §7.2.
- Engine tests (own runs): `cors` unit **11/11**
  (`cargo test -p veyra-js --lib cors` matched 19 — the
  11 `cors::tests::*` plus 8 runtime CORS tests, all
  passing); `fetch` filter **19/19** (the 18 fetch tests
  — 10 new + 2 reworked + 6 pre-existing — plus the M137
  `module_cross_origin_missing_fails_through_fetch_error`,
  whose name contains "fetch"). The 21 new + 2 reworked
  claimed in §3.2 are all present by name and passing.
- Battery (own run, `~/workspace/m138-logs-v/`):
  default **1642/0**, realtext **1662/0**, nodefault
  **1642/0**, stub **63/0**, true-nodefault **73/47**,
  fuzz **2000/2000, 0 panics** (slowest 14,250 µs #0),
  M11 **✓✓** (both hash suites 1/1), cross-check
  **5082/47**. Delta vs M137 is exactly +21/+21/+21/+0 —
  the 21 new tests, all js-featured. The TND failed-name
  SET is diff-verified IDENTICAL to M137's 47 names.
- Regressions (own run): **168/168 effective**. As-run
  167/168 — `playwright-wikipedia.mjs` failed with the
  known DEBUG-binary 10 s goto-timeout flake; proof run
  (release binary, 30 s cap): exit 0, goto 5,155 ms,
  bodyChars 146,806. The corrected network-post gate
  PASSED in the parent run (see §7.3). VM restart: none
  during the parent run.
- Raw: **16/16**. Gate 3: **23/23**.
- Probes (own runs): BiDi **11/11**, CDP **11/11**
  (firstFailure null on all 11 sites each). Old probe:
  **3/3 effective** (2/3 as-run — Wikipedia goto timed
  out at 10 s on the DEBUG binary, the known flake;
  proof: release binary, 30 s cap, goto 11,166 ms,
  screenshot 23,673 bytes, textContent 146,806,
  innerText 109,530 — all baseline-matching).
- jscompat (own runs): **76/0/0 both**
  (`{"ok":true,"passed":76,"failed":[],"deferred":[]}`).
  Both new (F) checks PASS on both drivers.

### §7.2 Gate correction §4.2 — legitimate (verified in the script)

Read the BiDi gate script end to end. The correction is
real: check 4 asserts `PUT /put.json === 1` and check 8
asserts `PUT /put.json === 2` against the FINAL server
counters — unpassable together, and the engine was right
(the PUTs, the OPTIONS count, and the cache behavior were
all correct on the first 7/8 run). Check 8 now uses its
OWN path `/put2.json`, does TWO PUTs to it itself, and
asserts `OPTIONS /put2.json === 1` + `PUT /put2.json
=== 2`; check 4 keeps `/put.json` with `1 OPTIONS + 1
PUT`. The negctl 0/8 stands for the corrected gate: on
the old tree every fetch rejects before any request
reaches the server, so the counters stay 0 under either
spelling and no check's pass condition depends on the
split. M112 precedent applied correctly.

### §7.3 Network-post gate correction — legitimate (verified in the parent run)

The M65 gate pinned the old rule in two places —
`echoRequests().length === 3` and `out.put ===
'TypeError:fetch() only supports GET and POST'`. M138
intentionally lifts the GET/POST-only restriction (plan
§3.3), so the PUT now reaches the wire as the 4th /echo
request — the old gate CANNOT pass on the new engine,
and keeping it would pin a behavior M138 deliberately
removes. The correction (count 3 → 4, step 5 asserts PUT
resolves + `seen[3]` is the PUT + 4 server hits) is an
honest rework in the M137 §3.2 sense, and it PASSED in
the parent's own regressions run. The 168 count is
167 as-run + the Wikipedia proof — the corrected post
gate is inside the 167, not added on top.

### §7.4 Deviations — adjudicated

- **§5.4 (`omit` does not suppress cookies) — ACCEPTED,
  plan-compliant.** The plan §2.2.7 explicitly allowed
  recording this as a deviation if the audit showed a
  real blocker, and the audit did: the client attaches
  domain-matched cookies unconditionally and the
  `FetchHook` signature carries no credentials channel,
  and the plan §2.3 forbids changing the hook signature.
  The CORS check's Allow-Credentials rule IS enforced,
  and `include` works end to end (gate check 7 proves
  the cookie arrives). The sharp edge, stated plainly:
  default `credentials: 'same-origin'` ALSO still sends
  cookies cross-origin — the client cannot distinguish.
  This is the most important follow-up of the milestone:
  a credentials channel to the client (hook-signature
  change or a per-request flag), so `omit` and
  cross-origin `same-origin` actually suppress cookies.
  It is a privacy deviation, not a data leak through the
  CORS check — the check itself is sound — but it must
  be fixed before Veyra claims real credentials-mode
  semantics.
- **§5.5 (preflight `Allow-Origin` not checked) —
  ACCEPTED as a recorded follow-up, real spec gap.**
  Read `validate_preflight_response` (`cors.rs:272`): it
  checks status + Allow-Methods + Allow-Headers + the
  `*`-with-`include` rule, but never consults
  `Allow-Origin` on the preflight response. Fetch §4.8
  also runs the §4.10 check on the preflight response.
  Impact is bounded: the preflight response's headers
  are never exposed to JS, and the MAIN response still
  goes through the full §4.10 check — a server whose
  preflight lacks Allow-Origin still cannot leak data.
  The only observable difference is one extra main
  request sent to a server whose preflight should have
  failed. Cheap fix for a later tier: run `cors_check`
  on the preflight response too.
- **§5.1–§5.3** (no XHR/module CORS, no `no-cors`/
  opaque, no same-origin `Origin`) — as planned, no
  further comment.

### §7.5 Code reads (parent)

- `cors_check` (`cors.rs:203-232`) is the exact §4.10
  five-step core: ACAO present → `*` ok when not
  include → origin match → credentials require ACAC
  `true`. Case-insensitive names, OWS-trimmed values.
- `fetch_binding` (`bindings.rs:5200-5245`): the hook
  runs ONCE, before the signal match; the CORS check
  applies to its outcome (304/407 exempt) before either
  settlement path consumes it — the signal job and the
  inline path both read the checked outcome. `cors_info`
  (`Some(include)` iff cross-origin + `mode: 'cors'`)
  drives `Response.type` + filtering in `make_response`.
- XHR untouched: `"cross-origin request not
  supported"` still present once in `xhr_bindings.rs`.
  Loader untouched: `same_origin` still present
  (`loader.rs:66`), M137's behavior unchanged.
- `content_type_essence` extracted in `veyra-net` and
  reused by `cors.rs` — one MIME parser, as planned.

### §7.6 Notes

- The eval doc §0 duplicates the matrix/results-doc
  bullet (twice, verbatim) — fixed by the parent during
  wrap-up; content unchanged.
- The CDP modern probe's hackernews entry carries a
  `pageErrors` line ("cannot convert 'null' or
  'undefined' to object") with `firstFailure: null`.
  Pre-existing: the same string appears 10× in the
  M137 parent's CDP probe log and 10× in the builder's
  M138 CDP probe log. No step fails on it; not an M138
  issue, not investigated further here.
- Battery durations (parent): default 3m 53s, realtext
  4m 16s, nodefault 3m 44s; stub + TND + fuzz + M11
  under a minute combined. Total ~12m 15s.

### §7.7 Follow-ups (recorded, NOT this milestone)

- **Credentials channel to the client** (§7.4 — the
  sharpest follow-up): `omit` / cross-origin
  `same-origin` must actually suppress cookies.
- **Preflight `Allow-Origin` check** (§7.4): run
  `cors_check` on the preflight response.
- Same-origin `Origin` sending (§5.3); redirect +
  credentials — `Authorization` strip on cross-origin
  redirect, 301/302 POST → GET conversion (§5.6);
  Tier 2 (module-loader CORS + `crossorigin`) and Tier 3
  (XHR `withCredentials`, opaque/`no-cors`).
- The M132 §7.7 results-doc headline re-baseline is
  still open; NOT this milestone. The M135 §5.4 0-arg
  `resolve()` message, the M136 §7 `null`-prefix
  deviation, and the M131 (0,0) pins are still open.

## §8. Logs

Builder logs: `~/workspace/m138-logs/` — `build-debug.log`,
`build-release.log`, `gate-bidi-negctl.log`,
`gate-cdp-negctl.log`, `gate-bidi.log`, `gate-cdp.log`,
`battery-*.log` + `battery-progress.txt`, `fuzz.log`,
`regressions-run.log` + `reg-*.log`,
`reg-playwright-wikipedia-proof.log`,
`raw-run.log`, `gate3-run.log`, `probe-bidi.log`,
`probe-cdp.log`, `probe-old.log`,
`probe-old-proof.log`, `jscompat-bidi.log`,
`jscompat-cdp.log`. Drivers copied from
`~/workspace/m137-logs-v/` (`run-battery.sh`,
`run-regressions.sh`, `run-raw.sh`, `run-gate3.sh`),
`L=` updated in ALL FOUR first, diffed — only the `L=`
line differs.
