# M151 Evaluation — CORS Tier 3: `fetch()` mode `no-cors` (opaque) + XHR cross-origin over real CORS

## §0. Summary

M151 closes CORS Tier 3, the last item of the chain El ordered on
2026-11-29 ("Selesaikan dulu semua sebelum masuk cors 3 dong":
M149 pin bump → M150 raw-WS simplification → M151).

Two behaviors shipped, both in `crates/veyra-js`:

1. **`fetch()` mode `no-cors` → opaque filtered response.**
   Construction `TypeError` for non-safelisted methods and for
   `redirect: "manual"`; the `request-no-cors` guard sanitizes
   headers; same-origin no-cors resolves `basic` with body and
   headers intact (the trap); cross-origin no-cors resolves
   `opaque` (type `"opaque"`, status 0, `ok` false, `url` `""`,
   empty headers, null body) with no CORS check on the response.
2. **XHR cross-origin over real CORS.** Mode `"cors"`; preflight
   iff unsafe method/headers (shared cache with `fetch()`); `Origin`
   sent on the tainted hop; credentials `Include` iff
   `withCredentials`; `getResponseHeader` / `getAllResponseHeaders`
   read CORS-filtered headers; failure shape identical to today's
   rejection (`error` + `loadend`, status 0).

**Design decision (plan §0, decided from live code): extraction,
not hook widening.** The preflight orchestration (cache lookup →
build headers → hook with `Omit` → validate → cache) is extracted
into ONE shared helper `maybe_preflight` in `cors.rs`, used by both
`bindings.rs` and `xhr_bindings.rs`. `FetchHook` is NOT widened:
it has exactly ONE real constructor (the engine closure in
`lib.rs:1572`); the `runtime.rs` test constructors are
`ModuleFetchHook`, a different type. Consequence, recorded here
and in §5: the M144 §5.3 follow-up ("plumb the real fetch
`init.mode` through the hook") stays OPEN — the extraction does
not fix it, because the hook still does not know the mode. Its
substance is itself UNVERIFIED against live spec text (the client
computes sticky `tainted` identically for all modes in
`client.rs:1009–1130`; whether a no-cors credentialed
redirect-back hop over-blocks cookies is an open question, not a
confirmed bug). The M144 §5.3 citation is not locatable verbatim
in `docs/M144_PLAN.md` §5 (which says "None new at plan time").

**Builder verdict: PASS.** Gate 1 green on all four scripts
(26/26 BiDi, 25/25 CDP, XHR 18/18 steps both drivers); negative
control discriminates exactly as the plan predicts; battery and
all Gate 4 suites are at or above the M150 anchors (delta +6
unit tests, +18 cross-check — the six new lib tests counted in
three phases; zero regressions).

Binaries: debug
`e2160e19c6ddbc8f67deece45fe57e7423ab55fcf59f251c7ba4e83d0f0dc0b6`,
release
`cce2fa20bc552669666635b1f50916fa3bd05e97f17777c55d0f90f093a59975`
(both moved from the M150 `fe6300f4…` / `7f22f346…`, as expected
for an engine change). Pins unchanged: playwright-core 1.65.0,
puppeteer-core 25.19.0, Boa 0.22.0. Logs:
`~/workspace/m151-logs/`.

## §1. What shipped

### §1.1 `crates/veyra-js/src/cors.rs`

- `contains_cors_unsafe_request_header_byte`: added the 13
  punctuation bytes from live Fetch §2.2.2 (see §2.1). The M138
  helper (control bytes + DEL only) was genuinely incomplete.
- `is_cors_safelisted_header`: added the 128-byte per-value cap
  (live §2.2.2 step 1, not in the research note — see §2.4);
  `Content-Type` now checks the unsafe byte first, then the
  essence; `Accept` → unsafe-byte check;
  `Accept-Language` / `Content-Language` → the new
  `is_cors_safelisted_language_value` byte-set helper (see §2.3);
  `Range` unchanged.
- New: `is_no_cors_safelisted_header_name` (the four names),
  `is_no_cors_safelisted_header` (the (name, VALUE) pair check),
  `strip_non_no_cors_safelisted_headers` (the guard).
- New: `maybe_preflight(hook, cache, origin, url, method,
  headers, credentials_include, force_preflight) -> Result<(),
  String>` — the shared orchestration; error strings identical
  to the old inline fetch code (`"CORS preflight failed: …"`).
- Module doc updated (Tier 1 + Tier 3; XHR no longer
  same-origin-only).
- Unit tests: extended `safelisted_headers_names_and_values`
  (punctuation, language byte-set, Content-Type unsafe byte);
  reworked `preflight_needed_for_unsafe_headers_and_1024_rule`
  (a single 1024-byte value now preflights via the 128 cap; the
  total rule is now tested with 9×120-byte `Content-Language`
  values = 1080 > 1024 vs 8×120 = 960); new tests
  `unsafe_request_header_bytes_include_punctuation`,
  `safelisted_value_128_byte_cap`,
  `no_cors_guard_drops_non_safelisted`,
  `maybe_preflight_shares_cache_and_validation` (safelisted GET
  never touches the hook; PUT preflights once then cache-hits;
  a denied preflight is NOT cached; `force_preflight=true`
  preflights even a safelisted GET).
- Blast radius checked: `is_cors_safelisted_header` /
  `request_headers_need_preflight` / `cors_unsafe_header_names`
  callers are ONLY the fetch path + cors.rs internals + tests;
  `filter_response_headers` only `bindings.rs`;
  `client.rs::is_cors_safelisted_header_name` is a DIFFERENT
  name-only function (M145 strip) — unaffected.

### §1.2 `crates/veyra-js/src/bindings.rs` (fetch)

- Mode parse now accepts `"no-cors"` (`navigate` still rejects
  `"not supported yet"`; unknown still `"not supported"`).
- `init.redirect` read (minimal, default `"follow"`); ignored
  outside no-cors, including unknown values.
- No-cors construction checks, after the GET/HEAD body check:
  non-safelisted method → `TypeError: "fetch() mode 'no-cors'
  only allows CORS-safelisted methods"`; redirect ≠ `"follow"`
  → `TypeError: "fetch() mode 'no-cors' requires redirect mode
  'follow'"`.
- Guard call after `apply_default_content_type` (the default
  `text/plain` survives; a caller `Content-Type:
  application/json` is dropped, the body is still sent).
- Preflight block replaced by the `maybe_preflight` call (same
  borrow pattern, `force_preflight=false`).
- New `#[derive(Debug, Clone, Copy)] enum ResponseTainting {
  Basic, Cors(bool), Opaque }`; `make_response` takes it instead
  of `Option<bool>`; the Opaque arm: type `"opaque"`, headers
  `[]`, status 0, url `""`, empty body (`reason_phrase(0)` is
  `""`, `ok` false via 0 ∉ 200..300). `cors_info`: cross-origin
  + no-cors → `Opaque`; cross-origin + cors → `Cors(include)`;
  else `Basic` (same-origin no-cors is `Basic`).

### §1.3 `crates/veyra-js/src/xhr_bindings.rs` (XHR)

- `send()`: the same-origin arm is unchanged (hook call as
  before); the cross-origin arm is new — `strip_forbidden_headers`
  first (the `fetch()` rule; `setRequestHeader` does NOT reject
  forbidden names — a pre-existing gap, same-origin sends still
  unfiltered, see §5.4), then `maybe_preflight` (shared cache),
  then the hook, then `cors_check` on the final response, then
  the result's headers replaced with `filter_response_headers(...)`
  so `xhr_transition` step 2 stores filtered headers with zero
  delivery-code changes. Failure anywhere → `Err`, which
  `deliver_xhr_outcome` turns into `error` + `loadend`, status 0
  (verified in source: `deliver_xhr_outcome` Ok → steps 2/3/4 +
  `load` + `loadend`; Err → `xhr_transition_error` + `error` +
  `loadend`). No document URL → fail closed with the old
  `"cross-origin request not supported"`. `Origin` is NOT pushed
  in the binding — the client adds it on the tainted hop (M142,
  `client.rs` ~1139–1170: sticky `tainted`, leaves an existing
  `Origin` alone, so no double-send).
- **RefCell lesson (found by the test run):** a `match`
  scrutinee's temporaries live for the whole match — the hook
  MUST be cloned into an owned binding before the `match`, or
  the cross-origin arm's `state.borrow()` for the cache panics
  (`xhr_bindings.rs:741`). Fixed that way, with an explanatory
  comment.
- Module doc updated (cross-origin path strips forbidden
  headers; `withCredentials` maps to `Include`).

### §1.4 `crates/veyra-js/src/runtime.rs` (engine tests)

- Updated `fetch_mode_and_credentials_rejections`: no-cors
  same-origin now resolves `basic:200:{"a":1}`; `navigate` /
  bogus mode / bogus credentials still reject; the hook is
  called exactly once.
- New `fetch_no_cors_cross_origin_opaque` (uses
  `cors_canned_hook`): `/allow` →
  `opaque:0:false::::SyntaxError:null` (type:status:ok:url:
  statusText:text:json-error:content-type — FOUR colons between
  `false` and `SyntaxError`, three empty fields); `/deny` (no
  ACAO) → also `opaque:0`; PUT no-cors → TypeError; redirect
  `manual` no-cors → TypeError; exactly 2 hook calls, both GET,
  zero OPTIONS.
- New `xhr_cross_origin_cors` (uses `cors_canned_hook`):
  (a) GET `/allow` → `load:200:ok:null:1:http://other.com/allow`;
  (b) GET `/deny` → `error:0:`; (c) PUT `/put` →
  `load:200:put-ok`; (d) `withCredentials` GET `/cred` →
  `load:200:ok`, GET `/cred-wild` → `error:0`; one OPTIONS
  total, six hook calls.
- **Test bug fixed:** `const x` redeclared across multiple
  `eval()` calls in one realm → Boa `SyntaxError: invalid scope
  analysis: duplicate lexical declaration` (the known M133
  lesson) — changed my test's five `const x` to `var x`. (Line
  6459's `const x` in `xhr_passes_include_when_with_credentials`
  is a single eval — left alone.)
- `veyra-js --lib`: **241/241 passed** (was 235; +6 new tests).
  Full crate run (`cargo test -p veyra-js --no-fail-fast`): all
  targets green, zero failures.

### §1.5 `crates/veyra-js/tests/xhr.rs` — stale test corrected (§5.1)

`xhr_cross_origin_fires_error` asserted `seen.is_empty()` —
"the hook never ran for a cross-origin URL" — the pre-M151
behavior. With real CORS the hook now runs once for the
cross-origin URL (and its network error surfaces as the error
event). The test now asserts the hook ran exactly once for
`http://other.example/x`. Targeted re-run passes; the default
battery phase was re-run after the fix (§6).

### §1.6 Gate scripts (four existing scripts, no new script)

- `puppeteer-cors-fetch-bidi.mjs` (18 → **26 checks**),
  `playwright-cors-fetch.mjs` (17 → **25 checks**): X fixture
  routes `/nocors-echo` (records `echoHeaders(req, body)` into
  `lastNocors`), `/__observed-nocors` (serves the recording with
  ACAO `*` — the opaque response body is unreadable, so the
  observation MUST come back this way), `/r302-nocors` (302 →
  `/allow.json` on the X origin); page probes `nc1`–`nc8` (plan
  checks 1–8); driver checks 19–26 BiDi / 18–25 CDP.
- `puppeteer-xhr-bidi.mjs`, `cdp-xhr.mjs` (steps (1)–(10) +
  `/slow` → **(1)–(18)**): a second origin server with the CORS
  fixture routes (`/allow`, `/deny`, `/put` + `/put-deny`,
  `/cred` + `/cred-wild`, `/cookie-set` + `/cookie-echo`,
  `/filter`, `/echo-headers`, `/redir`) + OPTIONS/method
  counting; new steps (11)–(18) = plan checks 9–16.
  Cross-origin URLs are passed into `page.evaluate` as an
  argument (`page.evaluate((X) => {...}, xOrigin)`) — evaluated
  functions cannot reference outer variables.
- Check (8)'s comment updated in both XHR scripts: the request
  now goes through the hook and fails at DNS for `example.com` —
  the observable shape (error, status 0) is unchanged.

## §2. Protocol facts (live text, read BEFORE code)

All against live Fetch Standard text (crawled 2026-11-29 13:48
UTC). Where the research note
(`research-2026-11-26-cors-tier3-xhr-opaque.md`) conflicts with
live text, live text wins; the corrections are owned here.

### §2.1 CORS-unsafe request-header byte (§2.2.2) — note CONFIRMED

Byte < 0x20 except 0x09 HT, OR 0x22 (`"`), 0x28 (`(`), 0x29
(`)`), 0x3A (`:`), 0x3C (`<`), 0x3E (`>`), 0x3F (`?`), 0x40
(`@`), 0x5B (`[`), 0x5C (`\`), 0x5D (`]`), 0x7B (`{`), 0x7D
(`}`), 0x7F DEL — **13 punctuation bytes**, not 15. The M138
helper (control bytes + DEL only) was genuinely incomplete →
fixed in scope.

### §2.2 Content-Language value byte set — note CONFIRMED

Only 0x30–0x39, 0x41–0x5A, 0x61–0x7A, 0x20 (SP), 0x2A (`*`),
0x2C (`,`), 0x2D (`-`), 0x2E (`.`), 0x3B (`;`), 0x3D (`=`).
Veyra had no value check → fixed.

### §2.3 `Accept-Language` grouping — THE NOTE WAS WRONG, live text wins

In the rendered §2.2.2 algorithm, `accept-language` and
`content-language` fall under ONE case sharing the byte-set
check; `accept` alone gets the unsafe-byte check. The note §2.6
grouped `Accept-Language` with `Accept` (unsafe-byte check).
Implemented per live text: `Accept` → no unsafe byte;
`Accept-Language` + `Content-Language` → byte-set check;
`Content-Type` → no unsafe byte + essence. Practical impact is
tiny (only differs for values containing `/`, `+`, etc.) and
stricter, never a hole. Existing gate values (`en`, `en-US`)
pass both checks.

### §2.4 128-byte per-value cap (live §2.2.2 step 1, NOT in the note)

A value longer than 128 bytes is never safelisted, for any name.
Added (one line, same algorithm); recorded here as a live-text-
driven addition beyond the note.

### §2.5 No-cors + redirect rule — CONFIRMED (§4.1 step 12)

Mode `no-cors` + redirect mode ≠ `"follow"` → network error;
tainting `"opaque"`; scheme-fetch. Same-origin + tainting basic
→ scheme-fetch (rule 1, before the no-cors rule). Preflight rule
CONFIRMED (§4.1 step 12): use-CORS-preflight flag OR
(unsafe-request flag AND (method not safelisted OR CORS-unsafe
header names non-empty)) → preflight; otherwise cors without
preflight. The unsafe-request flag is set by APIs such as
`fetch()` and `XMLHttpRequest`.

### §2.6 Opaque filtered response shape — CONFIRMED (§2.2.6)

Type `"opaque"`, URL list « », status 0, status message empty,
header list « », body null.

### §2.7 Headers `request-no-cors` guard is a (name, VALUE) predicate — CONFIRMED (§5.1 `Headers.set` step 3)

If guard is `request-no-cors` and (name, value) is not a
no-CORS-safelisted request-header, drop it. So `Content-Type:
application/json` IS dropped (name passes, pair fails); `Range`
fails the name check even with a safelisted value.
No-CORS-safelisted names: `Accept`, `Accept-Language`,
`Content-Language`, `Content-Type`. Privileged no-CORS names
(dropped on modification): `Authorization`, `Range`.

## §3. Gate — Gate 1 (new binary `e2160e19…`)

| Script | Result | Log |
|---|---|---|
| `puppeteer-cors-fetch-bidi.mjs` | **26/26** | `gate1-cors-fetch-bidi.log` |
| `playwright-cors-fetch.mjs` | **25/25** | `gate1-cors-fetch-cdp.log` |
| `puppeteer-xhr-bidi.mjs` | **18/18 steps, exit 0** | `gate1-xhr-bidi.log` |
| `cdp-xhr.mjs` | **18/18 steps, exit 0** | `gate1-xhr-cdp.log` |

All four scripts pass `node --check`. The old checks (1–18
BiDi / 1–17 CDP fetch; (1)–(10) + `/slow` XHR) still pass
unchanged; the new checks pin the new behavior on both drivers.

**Gate-script error found and corrected during the run (§5.3):**
check 25 BiDi / 24 CDP first failed on the `GET /allow.json`
count — the gate expected 2, the engine returned 3. The engine
was right: check 1 also fetches `/allow.json`, so the count is
1 (check 1) + 1 (nc1) + 1 (nc7's redirect target) = 3. The
redirect WAS followed (otherwise 2). The assertion was corrected
to 3 (with the corrected comment); both scripts then pass 26/26
and 25/25.

## §4. Negative control — new scripts on the M150 binary (`fe6300f4…`)

Run BEFORE the build, while the M150 binary was still in place.

| Script | Result | Failing set |
|---|---|---|
| `puppeteer-cors-fetch-bidi.mjs` | 18/26 | {19–26} — the 8 new no-cors checks |
| `playwright-cors-fetch.mjs` | 17/25 | {18–25} — the 8 new no-cors checks |
| `puppeteer-xhr-bidi.mjs` | aborts at (11) | {11–18} by construction (see below) |
| `cdp-xhr.mjs` | aborts at (11) | {11–18} by construction (see below) |

- cors-fetch: checks 1–18 (BiDi) / 1–17 (CDP) all PASS on the
  old binary; the new checks fail at the mode rejection
  (`"fetch() mode 'no-cors' is not supported yet"` — visible in
  the probes' `TypeError` messages). Check 21's detail proves no
  PUT was sent (`PUT /allow.json=0`); check 25's detail proves
  no redirect was followed (`GET /allow.json=1`, check 1's only).
- XHR: the scripts abort at the first failure by design (`eq`
  throws), so the run proves check (11) fails with the
  cross-origin error event (`"cross-origin GET /allow no error:
  expected undefined, got true"`); checks (12)–(18) are
  unreached but share the identical entry rejection — the
  cross-origin gate that rejects before the hook — so the
  failing set is {11–18} by construction. The page-side
  observable is the error event; the exact engine string
  (`"cross-origin request not supported"`) is the pre-M151
  binding's `Err`, per the plan §2.

## §5. Deviations from the plan

### §5.1 Stale engine test corrected — `xhr_cross_origin_fires_error`

See §1.5. The test encoded the pre-M151 behavior (hook never
runs for cross-origin XHR). It was the ONLY failure in the
first default battery phase (1727 passed / 1 failed). Fixed to
assert the new behavior (hook runs exactly once); targeted
re-run passes (`test xhr_cross_origin_fires_error ... ok`);
the default phase was re-run after the fix: **1728/0, exit 0**
(`battery-default-rerun.log`). No engine change was made to
pass a test — the test was wrong, the engine was right (El's
testing rule: correct the gate/test on the record).

### §5.2 VM restart killed the battery mid-realtext

`uptime` showed `up 12 min` at 14:44; the realtext log's last
write was 14:32:20 and the driver was gone with no exit line.
Recovery per the standing rule: default had finished cleanly
(1727/1, tallied), realtext was re-run from scratch via
`resume-battery.sh` (remaining phases only), and the default
phase was re-run separately after the §5.1 fix. Nothing was
re-run that had finished cleanly except default, whose result
changed with the fix.

### §5.3 Gate count miscount (check 25 BiDi / 24 CDP)

See §3. My assertion counted 2 `GET /allow.json`; the correct
count is 3 (check 1 fetches it too). The engine was right; the
gate was fixed, not the engine.

### §5.4 Pre-existing gaps found, NOT in scope

- `Response.redirected` is missing on ALL arms (not just
  opaque) — Veyra's `Response` has no `redirected` property
  anywhere. Gate check 1 does not assert it.
- `Response.clone()` does not exist in Veyra — untestable, not
  in the plan's checks.
- XHR `setRequestHeader` does not reject forbidden header
  names — pre-existing gap; M151 strips them on the
  cross-origin path only, same-origin sends unchanged.

### §5.5 M144 §5.3 follow-up stays OPEN

See §0. The extraction design does not fix it, and its
substance is unverified against live spec text.

### §5.6 No other deviations

No pin bump; no new gate script (suite count stays 179); no
change to the M148 gate's raw phases or any `cdp-*.mjs` script
beyond the XHR additions; `redirect: "manual"` /
`opaqueredirect` beyond the §0 minimal rule, CORP, `Request`
constructor, stream bodies, Fetch §4.1 step 21, XHR upload
listeners, `navigate` mode, same-origin `Origin` for fetch/XHR
all untouched per plan §3.

## §6. Verification tallies (builder)

Binary in place for all Gate 4 suites (verified after the
battery): debug `e2160e19…`, release `cce2fa20…` (restored from
the preserved copy via `cp` + `cmp` + sha256 — the battery's
`cargo test` runs had rebuilt the debug binary to `a108b3f8…`).

| Suite | M151 | M150 anchor | Delta |
|---|---|---|---|
| Gate 1 cors-fetch BiDi | 26/26 | 18/18 | +8 checks |
| Gate 1 cors-fetch CDP | 25/25 | 17/17 | +8 checks |
| Gate 1 XHR BiDi | 18/18 steps | 10 steps + /slow | +8 steps |
| Gate 1 XHR CDP | 18/18 steps | 10 steps + /slow | +8 steps |
| Negctl cors-fetch BiDi | 18/26, fail {19–26} | — | — |
| Negctl cors-fetch CDP | 17/25, fail {18–25} | — | — |
| Negctl XHR both | abort at (11), fail {11–18} | — | — |
| Battery default | 1728/0 (rerun; as-run 1727/1 stale test) | 1722/0 | +6 |
| Battery realtext | 1748/0 | 1742/0 | +6 |
| Battery nodefault | 1728/0 | 1721/1 as-run (`m12_probe_layouts_stay_out_of_phases`, known flake) | +6, flake gone |
| Battery stub | 66/0 | 66/0 | +0 |
| Battery true-nodefault (TND) | 73/47, failed set identical to M150 | 73/47 | +0 |
| Battery fuzz | 2000/2000, 0 panics | 2000/2000 | +0 |
| Battery M11 style / geometry | ✓✓ (hashes unchanged) | ✓✓ | +0 |
| Battery cross-check | 5343/47 | 5325/47 | +18 (= 6 × 3 phases) |
| Regressions | 179/179 as-run | 179/179 | +0 |
| Raw | 16/16 | 16/16 | +0 |
| Gate 3 | 23/23 | 23/23 | +0 |
| Probes modern BiDi / CDP | 11/11 both | 11/11 both | +0 |
| Probes old | 3/3 | 3/3 | +0 |
| jscompat BiDi / CDP | 78/0/0 both | 78/0/0 both | +0 |
| jscompat cross-path | 6/6 | 6/6 | +0 |
| `veyra-js --lib` | 241/241 | 235/235 | +6 |

Notes:

- The M150 nodefault failure
  (`m12_probe_layouts_stay_out_of_phases`, a known
  order/parallelism-sensitive flake) did NOT recur: nodefault is
  1728/0 clean this time. (The M149
  `segmentation_subcounters_partition` flake did not recur in
  M150 either.)
- The default as-run 1727/1 is preserved in
  `battery-default.log`; the rerun (1728/0) is in
  `battery-default-rerun.log`. The single as-run failure was the
  stale test of §5.1, nothing else.
- TND failed-name set compared as a SET against M150's
  `battery-true-nodefault.log` — identical (`diff` empty).
- All logs under `~/workspace/m151-logs/` (drivers, battery,
  gate1, negctl, regressions, raw, gate3, probes, jscompat,
  `build-sha.txt`, `xhr-test-fix.log`, `resume-battery.sh`).

## §7. Parent verification (independent)

Parent verdict: **PASS**. Every number below is the parent's
own run unless marked "builder log".

### §7.1 Builds

Forced rebuild from source (`touch cors.rs`, `cargo build
--offline` debug + release, both exit 0) reproduces the
builder's binaries EXACTLY: debug `e2160e19…`, release
`cce2fa20…`. The binary was still `e2160e19…` after every
suite (checked after the battery restore and after jscompat
— the battery's cargo-test rebuild to `a108b3f8…` was
restored from the builder's preserved copy via `cp` + `cmp`
+ sha256 before the suites, as in M149/M150).

### §7.2 Gate 1 — parent's own runs on the rebuilt binary

| Script | Parent | Builder |
|---|---|---|
| `puppeteer-cors-fetch-bidi.mjs` | **26/26, exit 0** | 26/26 |
| `playwright-cors-fetch.mjs` | **25/25, exit 0** | 25/25 |
| `puppeteer-xhr-bidi.mjs` | **18/18 steps, ALL OK** | 18/18 |
| `cdp-xhr.mjs` | **18/18 steps, ALL OK** | 18/18 |

The parent read all four result JSONs / step lines, not just
the exit codes: the no-cors checks 19–26 (BiDi) / 18–25 (CDP)
assert exactly the plan's shapes (opaque type/status/url/
headers/text/json, same-origin basic, PUT TypeError, guard
drop, Content-Type drop/pass, redirect-manual TypeError,
redirect-stays-opaque, credentials-include-opaque), and the
XHR steps (11)–(18) assert the plan's checks 9–16
(ACAO `*` load, no-ACAO error, credentials matrix, header
filtering, preflight PUT, `responseURL` = final URL).

### §7.3 Code reads

- `maybe_preflight` is `pub fn` at `cors.rs:475`, called
  from BOTH `bindings.rs` (fetch) and `xhr_bindings.rs:748`
  (XHR) against the SAME shared cache — the extraction the
  plan preferred, not a hook widening. `FetchHook`'s
  signature is untouched.
- The 13 punctuation bytes were COUNTED in source
  (`cors.rs` unsafe-byte `matches!`): `"` `(` `)` `:` `<` `>`
  `?` `@` `[` `\` `]` `{` `}` — 13, not 15. The 128-byte
  cap is at `cors.rs:108`; `Accept-Language` and
  `Content-Language` share the byte-set check (`:126–129`),
  `Accept` gets the unsafe-byte check alone — exactly the
  live-text correction the builder owns in §2.3.
- The Opaque arm (`bindings.rs:4833`) is
  `("opaque", Vec::new(), 0, String::new(), Vec::new())` —
  type, empty headers, status 0, empty URL, empty body.
  `ok` is false via `0 ∉ 200..300`.
- The XHR cross-origin arm (`xhr_bindings.rs:720–790`):
  `strip_forbidden_headers` → shared `maybe_preflight` →
  hook → `cors_check` → `filter_response_headers` stored in
  the result, so the getters read the filtered list with
  zero delivery-code changes. No document URL still fails
  closed with the old string. The RefCell clone-before-
  `match` fix is present with its explanatory comment.
- The stale-test correction (§5.1) is legitimate: the test
  still asserts the error event + status 0 (the failure
  shape is preserved) and now asserts the hook runs exactly
  once for the cross-origin URL — the new behavior. No
  engine change was made to pass a test.

### §7.4 Negative control — verified from the builder's logs

The parent could NOT re-run the negctl: no M150 binary was
preserved (no `fixed-bin` in `m150-logs/`; M149/M150 had
zero engine change and the binary was overwritten by the
M151 build; the repo is not git). What the parent DID
verify: the builder's negctl logs exist and their tallies
match the plan's prediction exactly — cors-fetch BiDi
18/26, CDP 17/25, failing exactly the 8 new no-cors checks
each; the XHR logs show the old cross-origin error shape
(check (8) passing on the old binary, abort at (11)).
And the parent verified the failure STRINGS from the
pre-M151 source itself during the plan audit
(`bindings.rs` mode rejection, `xhr_bindings.rs`
same-origin rejection) — the negctl's discriminating
shapes are the pre-Tier 3 code paths, not log artifacts.

### §7.5 Suites — parent's own runs

| Suite | Parent | M150 anchor | Delta |
|---|---|---|---|
| Battery default | **1728/0** | 1722/0 | +6 |
| Battery realtext | **1748/0** | 1742/0 | +6 |
| Battery nodefault | **1728/0** | 1721/1 as-run | +6, flake gone |
| Battery stub | **66/0** | 66/0 | +0 |
| Battery TND | **73/47, failed set IDENTICAL to M150** | 73/47 | +0 |
| Battery fuzz | **2000/2000, 0 panics** (slowest 996 µs #1780) | 2000/2000 | +0 |
| Battery M11 | **✓✓** (`m11_style_hashes_unchanged`, `m11_geometry_hashes_unchanged`) | ✓✓ | +0 |
| Battery cross-check | **5343/47** | 5325/47 | +18 (= 6 × 3) |
| Regressions | **179/179 as-run** | 179/179 | +0 |
| Raw | **16/16** | 16/16 | +0 |
| Gate 3 | **23/23** | 23/23 | +0 |
| Probes modern | **11/11 both** (`firstFailure: null`) | 11/11 | +0 |
| Probes old | **3/3** | 3/3 | +0 |
| jscompat | **78/0/0 both + 6/6** | 78/0/0 | +0 |

- The +6 per phase is the six new `veyra-js --lib` tests
  (241/241, confirmed in the parent's default log) — the
  only engine-test movement, and it is the milestone's own
  tests. Zero regressions anywhere.
- The M150 nodefault flake (`m12_probe_layouts_stay_out_
  of_phases`) did NOT recur; the M149 segmentation flake
  did not recur either.
- Regressions: a VM restart killed the driver mid-run at
  157/179 (0 FAIL markers in the finished logs); the parent
  resumed ONLY the 22 missing scripts in driver order
  (`resume-regressions.sh`, 22/22 pass) and re-scanned all
  179 logs for FAIL markers — none. Wikipedia passed
  as-run in the CDP probe (goto 8,907 ms) and in the old
  probe (8,449 ms); no proof run needed.
- All logs under `~/workspace/m151-logs-v/` (drivers,
  battery, gate1, resume, regressions, raw, gate3, probes,
  jscompat, `tnd-failed-v.txt`).

### §7.6 Findings and corrections (parent)

1. **M144 §5.3 citation — confirmed unlocatable.** The
   builder's §0 note is right: `docs/M144_PLAN.md` §5 says
   "None new at plan time" and no "plumb the real fetch
   `init.mode`" text exists in the plan. The follow-up
   survives in the project record (named follow-ups list)
   but its substance is unverified against live spec text
   AND its citation is broken. It stays OPEN; whoever picks
   it up must re-derive it from live Fetch text first, not
   from the citation.
2. **The M150 binary was not preserved.** M149/M150 needed
   no preserved binary at the time (zero engine change),
   but the M151 negctl could not be re-run by the parent
   because of it. From now on: preserve the binary at
   every milestone boundary, even zero-change ones — the
   negctl of the NEXT milestone depends on it. (Recorded
   here, not blamed on the builder: the M150 wrap-up
   followed the then-standing practice.)
3. **No plan-premise correction was needed this time.**
   The plan's audit held: the four gate scripts, the hook
   shape, the `upload`-unimplemented preflight note, and
   the same-origin no-cors trap were all as audited. The
   builder's three live-text corrections (§2.1/§2.3/§2.4)
   were corrections of the RESEARCH NOTE, not of the plan
   — the plan told the builder to follow live text over
   the note, and it did.
4. The §5.4 gaps (`Response.redirected` missing on all
   arms, `Response.clone()` absent, XHR `setRequestHeader`
   not rejecting forbidden names) are real and pre-existing;
   they join the named follow-ups list. None blocks this
   verdict: none is in the plan's §2 checks, and the
   `redirected` gap is the only one a gate COULD have
   asserted (check 1 does not — correctly, since the
   property does not exist anywhere yet).

### §7.7 Verdict

**PASS.** CORS Tier 3 is done: `no-cors` resolves opaque
(same-origin stays basic), XHR goes cross-origin over real
CORS with the failure shape unchanged, the preflight
orchestration is shared in one helper, and every suite is
at or above the M150 anchors with zero regressions. The
chain M149 → M150 → M151 is now CLOSED — the choice opens
again.
