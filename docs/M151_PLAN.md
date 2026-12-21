# M151 — CORS Tier 3: `fetch()` mode `no-cors` → opaque + XHR cross-origin over real CORS — PLAN

Parent audit, 2026-11-29 ~20:4x WIB. El: "Selesaikan dulu semua
sebelum masuk cors 3 dong" — chain M149 → M150 → M151; M149 and
M150 are DONE & verified, this is step 3, the LAST item of the
chain. M79 stays parked, Bab IV stays excluded. When this
milestone is DONE and verified, the choice opens again.

## §0 — Audit findings (verified against live code, not assumed)

- **Spec foundation (read, do not re-derive):**
  `~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/research-2026-11-26-cors-tier3-xhr-opaque.md`
  — the 2026-11-26 daily research, written from live Fetch +
  XHR Standard text. Its §5 gate list is the starting point
  for §2 below; its §2/§3 are the spec authority. If live
  spec text contradicts the note anywhere, the LIVE text
  wins and the correction is owned in the eval.
- **Current state (parent-verified just now):**
  - `fetch()` mode parse (`bindings.rs:5088–5100`):
    `cors`/`same-origin` accepted; `"no-cors" | "navigate"`
    reject `"fetch() mode '…' is not supported yet"`;
    unknown rejects. `make_response` has TWO arms via
    `cors_credentials_include: Option<bool>` — `Some` →
    type `'cors'` + filtered headers, `None` → type
    `'basic'` (comment at the top: "no `'opaque'` in Tier 1
    — `no-cors` rejects"). The CORS check runs on the FINAL
    response for cross-origin mode `'cors'` only, 304/407
    exempt (`bindings.rs:5304–5321`). Preflight lives in
    `bindings.rs:5218–5254` (M138): needs_preflight =
    !safelisted method OR `request_headers_need_preflight`;
    preflight goes through the SAME hook, cached in the
    shared `PreflightCache` (`runtime.rs:1106`).
  - XHR (`xhr_bindings.rs`): the same-origin gate
    (`~:690`) rejects ALL cross-origin with
    `"cross-origin request not supported"`; the hook is
    called with `Include` iff `withCredentials` (M140
    already wired the credential mode — the hook enforces
    it per hop). `getResponseHeader`/`getAllResponseHeaders`
    (`:789/:821`) read stored headers as-is.
    `response_url` is stored from `result.final_url` (:371).
    `xhr.upload` is NOT implemented (reads `undefined`,
    `:1156–1163`) — so the XHR use-CORS-preflight flag
    (upload listener) can NEVER be set in Veyra today.
  - `FetchHook` (`runtime.rs:199–207`) has NO mode/tainting
    parameter — 5 params, the 5th is `CredentialsMode`.
    The research note's design question stands.
- **Design decision (parent's recommendation, builder
  decides from live code and records it in eval §2):**
  PREFERRED — do NOT widen the hook. Extract the
  preflight orchestration (cache lookup → build headers →
  hook with `Omit` → validate → cache) into ONE shared
  helper in `cors.rs`, used by BOTH `bindings.rs`
  (`fetch()`) and `xhr_bindings.rs` (XHR); XHR runs its
  own preflight + `cors_check` in `xhr_bindings.rs` using
  the same helpers and the same shared cache. Rationale:
  the hook is installed in `engine-api` and widening its
  type touches every constructor + test hook; the
  fetch-side preflight already lives in `bindings.rs`, so
  the same shape works for XHR without a signature change.
  ALTERNATIVE — widen `FetchHook` with a mode parameter,
  only if the builder finds the extraction does not fit
  (count the call sites first; if it touches more than a
  handful, prefer the extraction). Whichever shape is
  chosen, the CORS decision lives in ONE place per caller
  and the preflight logic is NOT duplicated. If the
  widening is chosen, the M144 §5.3 follow-up ("plumb the
  real fetch `init.mode` through the hook — fixes the
  no-cors credentialed-redirect over-block") closes as a
  side effect; record it either way.
- **Scope corrections from the research note:**
  - `redirect: "manual"` / `opaqueredirect` is OUT — EXCEPT
    one minimal rule: main-fetch §4.1 step 12 rule 5 says
    mode `no-cors` + redirect mode ≠ `"follow"` → network
    error. `fetch()` does not read `init.redirect` today,
    so implement the MINIMAL read for this one rule
    (parse the enum; no-cors + manual → network error;
    every other mode ignores it exactly as today),
    documented as partial. If it does not fit cleanly,
    record the check as unbuilt with the reason — do not
    fake it.
  - CORP is OUT (HTTP-fetch §4.4 step 5; Veyra has no CORP).
  - Fetch §4.1 step 21 (range + opaque) is OUT — nearly
    unreachable from `fetch()` (`Range` is not
    no-CORS-safelisted).
  - `Request` constructor is OUT — the §5.4 construction
    rules (TypeError for a non-safelisted method, guard
    header sanitizing) land in the `fetch()` init parsing,
    not in a `Request` object (none exists).
  - Stream bodies + mode no-cors is OUT (no stream bodies
    in Veyra).
- **Pins stay:** playwright-core 1.65.0, puppeteer-core
  25.19.0 (just bumped in M149), Boa 0.22.0. No pin bumps
  in this milestone. Confirm versions at build time.

## §1 — Scope: what ships

### Item 1 — `fetch()` mode `no-cors` → opaque filtered response

- Accept `mode: "no-cors"` in the init parse (keep the
  `"navigate"` rejection as-is — navigate stays
  unimplemented).
- Construction rules (Fetch §5.4 steps 32–33, applied in
  the init parse): method NOT CORS-safelisted (GET/HEAD/
  POST) → **TypeError** (not a network error); headers
  sanitized through the `request-no-cors` guard —
  non-safelisted names dropped silently (reuse the
  safelist in `cors.rs`; add the name+value checks from
  the research §2.6 — `Content-Type` MIME essence must be
  `application/x-www-form-urlencoded`, `multipart/form-data`
  or `text/plain`; the 1024-byte cap rule belongs to the
  shared safelist helper, not to no-cors alone).
- Main-fetch step 12: same-origin + `no-cors` → tainting
  `"basic"` (body + headers INTACT — the trap most likely
  to be built wrong); cross-origin + `no-cors` → tainting
  `"opaque"`, redirect mode must be `"follow"` (the §0
  minimal rule), NO CORS check on the response (an opaque
  response is filtered regardless of ACAO — the check is
  skipped, not passed).
- `make_response` gains the third arm: type `"opaque"`,
  status `0`, `ok` false, `statusText ""`, headers `[]`,
  body null, `url ""`, `redirected` false. `text()` →
  `""`, `arrayBuffer()`/`blob()` empty, `json()` throws
  SyntaxError, `clone()` identical. (The `Response`
  object itself needs no change — only what
  `make_response` fills in.)
- The M144 §5.3 no-cors credentialed-redirect over-block:
  evaluate it against the implementation; if the chosen
  design fixes it, record it closed; if not, it stays a
  named follow-up with the reason.

### Item 2 — XHR cross-origin over real CORS

- `send()` builds a mode-`"cors"` request (XHR Standard
  §3.5.6 step 6): the same-origin gate is replaced by a
  CORS flow — preflight iff the method is unsafe OR a
  request header needs it (the upload-listener flag can
  never be set: `upload` is unimplemented — record that
  the spec rule is unreachable, not violated), credentials
  `Include` iff `withCredentials` (already wired — M140),
  otherwise `SameOrigin`.
- On a CORS failure the page sees EXACTLY today's shape
  (`error` + `loadend`, status 0) — only the success path
  changes: a cross-origin request that PASSES the check
  now succeeds.
- `getResponseHeader`/`getAllResponseHeaders` read the
  CORS-FILTERED headers (safelisted + `Access-Control-
  Expose-Headers` exposed) — store the filtered headers
  after a passing check, not the raw wire headers.
  (`getAllResponseHeaders` order stays hook order, not
  sorted — the pre-existing deviation, already recorded.)
- `responseURL` = final URL on a CORS success (already
  stored from `final_url` — verify it survives the new
  flow; do not change it if it does).
- The `withCredentials` + ACAO `*` rule (M138) applies
  unchanged: network error.

### Shared

- No engine change beyond what §1 needs (the work is in
  `veyra-js`: `bindings.rs`, `xhr_bindings.rs`,
  `cors.rs`, possibly the hook type if alternative (a) is
  chosen). The binary is rebuilt by the parent as usual;
  record its sha.
- Logs: builder `~/workspace/m151-logs/` (copy ALL FOUR
  suite drivers from `~/workspace/m150-logs-v/`, update
  `L=` in EVERY one to `$HOME/workspace/m151-logs`, diff
  all before the first run). Parent verifies in
  `~/workspace/m151-logs-v/`. Eval:
  `docs/CORS_TIER3_EVALUATION.md` (§§0–6 builder, §7
  parent).

## §2 — Gates

**Gate 1 — the new checks, inside the four existing gate
scripts (already in the regression globs — suite count
stays 179; a new script needs a recorded reason).**

Extend `puppeteer-cors-fetch-bidi.mjs` + `playwright-
cors-fetch.mjs` (no-cors) and `puppeteer-xhr-bidi.mjs` +
`cdp-xhr.mjs` (XHR). Both drivers for every check unless
a check is genuinely driver-specific (record it).

no-cors (each on BOTH drivers):
1. cross-origin 200 → resolve, `type "opaque"`, status 0,
   `ok` false, `url ""`, headers empty, `text() ""`,
   `json()` throws.
2. same-origin no-cors → `type "basic"`, body intact.
3. no-cors + PUT → TypeError at construction.
4. no-cors + `X-Custom` header → dropped silently
   (echo server proves the request arrives without it).
5. no-cors + `Content-Type: application/json` → dropped;
   `text/plain` → passes.
6. no-cors + `redirect: "manual"` → network error
   (§0 minimal rule).
7. no-cors cross-origin redirect → still opaque, status 0.
8. no-cors + `credentials: "include"` + cross-origin 200
   → opaque, status 0 (credentials do not change the
   opaque shape).

XHR (each on BOTH drivers):
9. cross-origin + ACAO `*` → `load`, status 200,
   `responseText` intact.
10. cross-origin, no ACAO → `error` + `loadend`,
    status 0 (same shape as today).
11. cross-origin + ACAO specific origin +
    `withCredentials` → cookie sent, `load` 200.
12. cross-origin + ACAO `*` + `withCredentials` →
    network error.
13. cross-origin → `getResponseHeader("X-Custom")` null
    unless exposed via `Access-Control-Expose-Headers`;
    `getAllResponseHeaders` shows only safelisted +
    exposed.
14. cross-origin + unsafe method (PUT) → preflight;
    preflight failure → `error`; preflight success →
    `load`.
15. `responseURL` = final URL on a CORS success.
16. Same-origin XHR unchanged (the existing XHR gates
    cover it — re-run them, record the counts).

**Gate 2 — negative control (M150 binary `fe6300f4…`,
pre-Tier 3).** The new checks on the M150 binary FAIL
with the exact pre-Tier 3 shapes: no-cors checks fail at
the mode rejection (`"fetch() mode 'no-cors' is not
supported yet"`); XHR cross-origin checks fail at
`"cross-origin request not supported"`. Record the exact
failing sets. A new check that passes on the M150 binary
proves nothing.

**Gate 3 — battery.** Standard `run-battery.sh`.
Anchors (M150 PARENT tallies — do NOT use any other
numbers): default 1722/0, realtext 1742/0, nodefault
1722/0 effective (as-run 1721/1 — the known
`m12_probe_layouts_stay_out_of_phases` flake, isolated
1/1), stub 66/0, TND 73/47 (failed-name SET identical
to M147), fuzz 2000/2000, M11 style + geometry ok,
cross-check 5325/47. Expected delta: engine-test counts
move ONLY if the implementation adds unit tests (record
the delta explicitly — a CORS milestone is expected to
add lib tests in `veyra-js --lib` `cors`/`runtime`/
`executor` and `veyra-net --lib` if the hook changes).

**Gate 4 — regressions/raw/gate3/probes/jscompat.**
Standard drivers. Anchors (M150 parent): regressions
179/179 as-run, raw 16/16, Gate 3 23/23, probes modern
11/11 both, old probe 3/3 as-run, jscompat 78/0/0 both +
cross-path 6/6.

## §3 — Non-goals (do NOT build)

- `redirect: "manual"` / `opaqueredirect` beyond the §0
  minimal no-cors rule; CORP; `Request` constructor;
  stream bodies; Fetch §4.1 step 21 (range + opaque);
  XHR upload listeners (`upload` is unimplemented —
  the preflight flag stays unreachable); `navigate` mode;
  same-origin `Origin` for fetch/XHR (M138 §5.3 — a
  separate follow-up, not Tier 3); any pin bump; any
  change to the M148 gate's raw phases or any `cdp-*.mjs`
  script (M150's rule stands).

## §4 — Risks / notes for the builder

- The same-origin no-cors trap (check 2) is the most
  likely wrong build: step 12 rule 1 fires BEFORE the
  mode switch — `fetch('/sama', {mode:'no-cors'})` is
  `type: "basic"`, not opaque. If the implementation
  returns opaque for same-origin, the gate catches it —
  do not "fix" the gate.
- The XHR failure shape must NOT change: a CORS failure
  looks exactly like today's rejection. Only the success
  path is new. A gate that asserts a NEW failure shape
  is wrong.
- The opaque response must be nearly indistinguishable
  from a network error EXCEPT for `type: "opaque"` — do
  not leak status, headers, or body through any
  `Response` accessor (`clone()` included).
- The preflight cache is shared state (`runtime.rs:1106`)
  — the XHR preflight MUST use it (a second preflight
  for the same key must hit the cache; assert it in the
  gate if cheap, else record it as verified by code
  read).
- Gate scripts do NOT rebuild the binary — `cargo build
  --offline` (debug + release) before gates. After any
  battery (cargo test), restore the preserved binary
  (cp + cmp + sha256) before the suites; do NOT rely on
  any "battery left it in place" observation (M149's
  parent run disproved it once already). Before any
  binary swap, `pgrep -x veyra` and kill stragglers by
  PID (M150 lesson — orphan server → `ETXTBSY`).
- Suites run SEQUENTIALLY; never start a second full
  cargo run beside a live one.
