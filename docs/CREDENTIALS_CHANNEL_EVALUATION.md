# CREDENTIALS CHANNEL EVALUATION — M140: credentials channel to the client

## §0. Summary

El picked the credentials channel (2026-11-25 ~08:56 WIB,
widget tap) after M139 DONE — the sharpest M138 follow-up
(M138 §7.4): `credentials: 'omit'` does NOT suppress cookies,
and the default `same-origin` mode ALSO still sends cookies
cross-origin, because the client attaches domain-matched
cookies to EVERY request and the `FetchHook` signature carries
no credentials channel. M138 forbade changing the hook
signature; M140 lifts that ban and builds the channel.

One milestone. Gate = 9 checks, both drivers. The
worker-listing flake investigation runs AFTER M140 (El:
"Lalu investigasi flake").

**§2.4 ANSWER: FLIPPED.** The live Fetch Standard says the
comparison base is effectively the ORIGINAL REQUEST URL's
origin — not the document origin. Once a `cors`-mode fetch
has gone cross-origin, its response tainting stays "`cors`"
for the whole redirect chain, and `same-origin` credentials
are NEVER re-attached, even on a hop back to the document's
origin. Gate check 9's expectation is flipped (no cookie),
the negctl expectation becomes **3/9**, and the test
`fetch_credentials_redirect_restores_on_same_origin_hop` is
renamed to `fetch_credentials_redirect_stays_dropped` with
its assertion flipped. Full quotes in §2.

## §1. Problem and evidence

### §1.1 The single enforcement point ignores credentials

`ClientState::fetch_async` (`crates/veyra-net/src/client.rs:848`)
attaches cookies unconditionally on EVERY redirect hop
(`:933`, inside the loop):

```rust
if let Some(cookie) =
    self.with_cookies(context, |j| j.header_for(&current))
{
    req.headers_mut().insert("cookie", ...);
}
```

`CookieJar::header_for` (`crates/veyra-net/src/cookies.rs:274`)
matches the cookie's domain against the URL — it has NO
same-origin restriction and NO mode input. The same loop
re-attaches per redirect hop, so a cross-origin hop gets the
target's cookies too. This is the ONLY cookie-attach site in
the client (verified by grep): navigation, subresources,
`fetch()`, and XHR all funnel through `fetch_async`.

### §1.2 The hook carries no credentials information

`FetchHook` (`crates/veyra-js/src/runtime.rs:195`):

```rust
pub type FetchHook = Rc<dyn Fn(&str, &str, &[(String, String)], Option<&[u8]>) -> Result<FetchResult, String>>;
```

`(url, method, headers, body)` — no credentials. `fetch_binding`
parses `credentials` (`crates/veyra-js/src/bindings.rs:5065`,
`:5097-5105`, default `"same-origin"`) and uses it ONLY for the
CORS check (`credentials_include`, `:5217`) and the preflight
cache key — never passes it to the hook. The preflight OPTIONS
call (`:5238`) and the main call (`:5288`) both go through the
same mode-blind hook, so the preflight ALSO carries cookies
today (the spec excludes credentials from preflights — §2.3).

### §1.3 What is true today (M138 §7.4 audit, re-verified)

- The engine hook (`crates/veyra-engine-api/src/lib.rs:1534`)
  calls `loader.fetch_api(ctx, url, headers, method, body)`
  (`crates/veyra-resource/src/loader.rs:388`), which calls
  `client.fetch_raw_with_method(...)` — no credentials anywhere
  in the chain.
- `credentials: 'include'` works end to end with zero plumbing
  (M138 gate check 7 proves the cookie arrives) — BECAUSE the
  jar was already attaching cross-origin cookies. The mode is
  enforced nowhere; `include` works by accident of the
  unconditional attach.
- `fetch()` never does auth retries (`fetch_api` calls the client
  directly; the 401 retry lives in `ResourceLoader::fetch`,
  `loader.rs:863+`, the navigation/subresource path) — so M140
  has no auth-retry interaction on the fetch path.
- The module loader path (`ModuleFetchHook`,
  `crates/veyra-js/src/loader.rs:60`, engine hook at
  `lib.rs:1625`) goes through `loader.fetch` (`ResourceRequest`,
  no credentials field) — also unconditional today. Out of
  scope for M140 (Tier 2, §5).

## §2. Design

### §2.1 The channel: one enum, one struct, one decision site

New types in `veyra-net` (the enforcer owns them; `veyra-js`
maps its parsed string to them, `veyra-resource` threads them):

```rust
/// In `crates/veyra-net/src/client.rs` (next to the client).
pub enum CredentialsMode { Omit, SameOrigin, Include }

/// The credentials decision for one fetch: the mode plus the
/// request's origin (the document URL string; the client parses
/// it once per `fetch_async` call). `None` = today's
/// unconditional behavior (navigation / subresources).
pub struct FetchCredentials { pub mode: CredentialsMode, pub origin: String }
```

Threading (each step is a pure pass-through, no logic):

1. `FetchHook` gains a 5th param: `credentials: CredentialsMode`
   (`runtime.rs:195`). All call sites updated (§3).
2. Engine hook (`lib.rs:1534`) passes it to `fetch_api`, deriving
   the origin from the already-captured `fetch_doc_url`
   (`lib.rs:1532`).
3. `ResourceLoader::fetch_api` (`loader.rs:388`) gains
   `credentials: Option<FetchCredentials>`.
4. `HttpClient::fetch_raw_with_method` + `_no_cache` (trait,
   `client.rs:396` / `:419`, real impl `:1164`) gain the same
   param. The trait DEFAULT impl ignores it (test doubles keep
   working — the default delegates to `fetch_raw_with_headers`,
   which has no mode). The navigation auth retry
   (`lib.rs:5109/5111`) passes `None` (behavior preserved).
5. `fetch_with_cache` (`client.rs:803`) → `fetch_async` (`:848`)
   take `credentials: Option<FetchCredentials>`; every other
   trait method (`fetch`, `fetch_raw`, `fetch_raw_with_headers`,
   …) keeps calling `fetch_with_cache` with `None` — navigation
   and subresources are byte-identical.

### §2.2 The per-hop rule — AS BUILT (see §2.4 for the flip)

In `fetch_async`, at the cookie-attach site (`:933`), the
unconditional attach is replaced by one pure helper,
unit-testable with no runtime:

```rust
fn cookies_allowed(mode: &CredentialsMode, hop_url: &VeyraUrl, request_origin: &VeyraUrl, tainted: bool) -> bool
```

- `Omit` → never attach.
- `Include` → always attach.
- `SameOrigin` → attach iff the hop URL is same-origin with the
  request origin (scheme + host + effective port, `VeyraUrl`
  fields — mirror `same_origin` in `loader.rs:66`; `VeyraUrl`
  lives in `veyra-core/src/url.rs:21`, `effective_port()` at
  `:75`) AND no earlier hop was cross-origin with the request
  origin (`tainted` is false).
- `None` (no credentials passed) → attach, today's behavior.

The decision is per HOP, inside the redirect loop, with a
STICKY taint: `fetch_async` tracks `let mut tainted = false`
across the loop and sets it the moment a hop URL is not
same-origin with the request origin. A redirect to a
cross-origin URL drops the cookies AND taints the fetch, so a
redirect back to a same-origin URL does NOT re-attach them
(§2.4 — the live spec's answer, not the plan's guess).

The 4th `tainted` parameter is the one design change forced by
the §2.4 flip: the plan's 3-arg `cookies_allowed(mode, hop_url,
request_origin)` cannot express the sticky rule, because the
spec's rule is a property of the fetch's history (response
tainting), not of the current hop alone. The five named helper
tests (§3) still call the helper with `tainted = false`; the
sticky behavior is covered by the renamed fetch test
`fetch_credentials_redirect_stays_dropped` through the real
`fetch_async` loop. No test added, no test removed — the count
stays exactly 16.

### §2.3 Call-site modes

- `fetch_binding` main call (`bindings.rs:5288`): pass the parsed
  mode — `"omit"` → `Omit`, `"include"` → `Include`, anything
  else (`"same-origin"`, the default) → `SameOrigin`. The
  `credentials` string is already in scope there.
- `fetch_binding` preflight call (`bindings.rs:5238`): pass
  `Omit`, ALWAYS. The Fetch Standard excludes credentials from
  the CORS-preflight fetch; the preflight must not carry cookies
  even when the main request is `include`. (Gate check 8.)
- XHR (`crates/veyra-js/src/xhr_bindings.rs:695`): pass `Include`
  iff `xhr_state.borrow().with_credentials` is true, else
  `SameOrigin`. The flag is stored at `:107`, set at `:1134`,
  and read in the send closure. Rationale: XHR is
  same-origin-only, so the two modes are indistinguishable on
  the first hop — but they DIFFER on a cross-origin redirect
  hop (`withCredentials=true` must keep sending, `false` must
  drop), so the flag must travel. No new XHR behavior on the
  first hop; the redirect case is new and spec-correct.
- Test helpers: `canned_hook` (`runtime.rs:5327`) and
  `cors_canned_hook` (`:5366`) gain the 5th param; the recorded
  tuple gains the mode, and the existing tests assert it.

### §2.4 The one open question — SETTLED BY LIVE SPEC BEFORE BUILDING (FLIPPED)

The plan's PRIMARY rule was: hop URL same-origin with the
DOCUMENT origin → attach under `SameOrigin`; a cross-origin
`fetch()` under default mode redirecting BACK to the document's
origin DOES carry cookies on the redirected hop (gate check 9
expects the cookie present).

**The live Fetch Standard says the opposite.** Read 2026-11-25
~09:05 WIB from `fetch.spec.whatwg.org` (crawled 2026-11-25
02:02 UTC). The deciding steps, quoted verbatim:

§2.2.5 (request struct), response tainting's initial value:

> "A request has an associated *response tainting*, which is
> "`basic`", "`cors`", or "`opaque`". Unless stated otherwise,
> it is "`basic`"."

Main fetch (§4.1), step 12 — the first matching statement,
whose condition is the tainting test:

> "*request*'s current URL's origin is same origin with
> *request*'s origin, and *request*'s response tainting is
> "`basic`""

and the Otherwise branch of the same step:

> "Set *request*'s response tainting to "`cors`"."

HTTP-redirect fetch (§4.5), step 10 — the note is directly on
point:

> "If *request*'s response tainting is "`cors`" and
> *locationURL* includes credentials, then return a network
> error. This catches a cross-origin resource redirecting to
> a same-origin URL."

HTTP fetch (§4.6), step 3 — the credentials decision:

> "Let *includeCredentials* be true if one of — *request*'s
> credentials mode is "`include`" — *request*'s credentials
> mode is "`same-origin`" and *request*'s response tainting
> is "`basic`" — is true; otherwise false."

and step 21 attaches credentials only when that flag is true
("If *includeCredentials* is true, then: … for *httpRequest*",
followed by the `Authorization` sub-steps).

The chain for check 9 (document on main, first hop to
xOrigin, redirect back to main, mode `same-origin`):

1. Request created: origin = main (document), tainting =
   "`basic`" (initial).
2. First hop (current URL = xOrigin): the same-origin +
   "`basic`" branch does NOT match (xOrigin ≠ main). The
   Otherwise branch sets tainting to "`cors`". §4.6 step 3:
   mode `same-origin` AND tainting "`basic`" is false → no
   cookies on hop 1.
3. 302 to main/echo. §4.5 has NO tainting assignment anywhere
   in steps 1–22 (verified by reading the whole section), and
   step 22 re-runs main fetch with the new current URL.
4. Second hop (current URL = main): the same-origin +
   "`basic`" branch requires tainting "`basic`" — it is still
   "`cors`", because the only "`basic`" assignments in main
   fetch are the navigate/websocket/webtransport branch and
   the `data:` branch, neither of which applies to a
   `cors`-mode fetch. The Otherwise branch sets tainting to
   "`cors`" again. §4.6 step 3: still false → **no cookies
   on the redirected hop either.**

So the comparison base is effectively the ORIGINAL REQUEST
URL's origin: the first hop's origin relationship fixes the
tainting, and the tainting is sticky for the whole redirect
chain. The plan's document-origin rule is wrong, and the
M139 item-3 precedent applies: a plan premise corrected by
the live spec is legitimate, not a failure — recorded here
BEFORE any engine code was written, and the gate is written
to the spec's answer.

Consequences (all applied before the gate runs):

- `FetchCredentials.origin` stays the document origin (plan
  §2.1 unchanged — the taint is measured against the
  document origin, which is `request`'s origin in spec
  terms). What changes is §2.2: the helper gains the sticky
  `tainted` flag (see §2.2 above).
- Gate check 9 expectation FLIPPED: main sees NO cookie on
  the redirect-back hop.
- Negctl expectation becomes **3/9** (see §4.1).
- Test `fetch_credentials_redirect_restores_on_same_origin_hop`
  renamed to `fetch_credentials_redirect_stays_dropped`,
  assertion flipped (no `Cookie` on the redirected hop).

### §2.5 Non-goals (explicit)

- Module loader: unchanged. Cross-origin module fetches still
  send cookies unconditionally until Tier 2 wires the module
  loader's CORS check + `crossorigin` attribute → credentials
  mode (research note §2f: module scripts are always mode
  `cors`, credentials default `same-origin`,
  `crossorigin="use-credentials"` → `include`). Recorded as a
  remaining deviation in §5.
- Navigation / subresources: unchanged (`fetch_raw` path,
  `None`). Navigation sending cookies is correct.
- `Authorization` strip on cross-origin redirect + 303→GET
  conversion (Fetch §4.5, recorded M138 follow-ups): same site,
  separate milestones. Do not touch.
- `document.cookie`: not implemented; the gate plants cookies
  via `Set-Cookie` only.

## §3. Implementation

Built exactly per the plan §2, with the §2.4 flip and the
deviations in §5.

- `crates/veyra-core/src/credentials.rs` (NEW): `CredentialsMode`
  (`Omit` / `SameOrigin` / `Include`), re-exported from
  `veyra-core`, `veyra-net`, and `veyra-js` (§5.2 explains why
  it lives here, not in `veyra-net`).
- `crates/veyra-net/src/client.rs`:
  - `FetchCredentials { mode, origin }`, `same_origin_url`
    (scheme + host + effective port, mirrors
    `veyra-js/src/loader.rs:66`), `cookies_allowed(mode,
    hop_url, request_origin, tainted)` — the ONLY credentials
    logic in the milestone.
  - `HttpClient::fetch_raw_with_method` +
    `fetch_raw_with_method_no_cache` gain 6th param
    `credentials: Option<FetchCredentials>` (trait defaults
    ignore it; real impls thread it through
    `fetch_with_cache` → `fetch_async`).
  - `fetch_async` parses the request origin once and
    evaluates the taint for THIS hop BEFORE the attach
    decision each loop iteration (Fetch §4.1 step 12 before
    §4.6 step 3); `None` = today's unconditional attach
    (navigation / subresources); `Some` enforces the
    per-hop rule.
  - `fetch_many` (trait default + HyperClient override) and
    all other trait methods pass `None`.
  - 3 existing test call sites gain `None`.
- `crates/veyra-net/src/lib.rs`: re-exports
  `CredentialsMode`, `FetchCredentials`, `cookies_allowed`,
  `same_origin_url`.
- `crates/veyra-resource/src/loader.rs`: `fetch_api` gains
  `credentials: Option<FetchCredentials>`, forwarded to
  `fetch_raw_with_method`; 5 test call sites + the
  `CannedClient` test double gain `None` / the ignored param.
- `crates/veyra-js/src/runtime.rs`: `FetchHook` gains the 5th
  param `credentials: CredentialsMode`; `canned_hook` +
  `cors_canned_hook` record the mode as the 4th tuple element;
  the inline POST-test hook likewise; 3 destructuring
  patterns `|(_, m, _)|` → `|(_, m, _, _)|`; ADDITIVE canned
  route `/put-cred` (OPTIONS + PUT, specific ACAO +
  Allow-Credentials) for the credentialed preflight test
  (§5.6).
- `crates/veyra-js/src/lib.rs`: re-exports `CredentialsMode`.
- `crates/veyra-js/src/bindings.rs`: preflight hook call
  passes `CredentialsMode::Omit` ALWAYS; main hook call
  passes the parsed mode (`omit` → Omit, `include` →
  Include, else SameOrigin).
- `crates/veyra-js/src/xhr_bindings.rs`: hook call passes
  `Include` iff `withCredentials`, else `SameOrigin`.
- `crates/veyra-js/tests/xhr.rs`: canned hook gains the 5th
  param; `Seen` gains the mode (5th element, body stays
  `.3`). `crates/veyra-js/tests/fetch_companions.rs`:
  `echo_hook` gains the ignored 5th param.
- `crates/veyra-engine-api/src/lib.rs`: the engine hook
  closure takes `credentials: CredentialsMode` and passes
  `Some(FetchCredentials { mode: credentials, origin:
  fetch_doc_url.clone() })` to `fetch_api`; the auth retry
  (×2), interception fetch, and form POST pass `None`.
- Gates (NEW): `crates/veyra-bidi/tests/client/
  puppeteer-credentials-bidi.mjs` +
  `crates/veyra-devtools/tests/client/
  playwright-credentials.mjs`, 9 checks each (check 9 =
  NO cookie, §2.4 flip).
- Tests (16 new, §6): `CookieServer` harness +
  5 `cookies_allowed_*` + 6 `fetch_credentials_*` in
  `veyra-net` (`client.rs` `net_tests`); 5 binding tests in
  `veyra-js --lib` (`runtime.rs` tests). No old test
  changed except the signature updates listed above.

## §4. Gates

New scripts (both in the repo, permanent regressions):
`crates/veyra-bidi/tests/client/
puppeteer-credentials-bidi.mjs` (BiDi driver) and
`crates/veyra-devtools/tests/client/
playwright-credentials.mjs` (CDP driver). Fixture: two
loopback servers (main + xOrigin, different ports); both
echo the received `Cookie` header as the body (`""` when
absent); main plants `main=1`, xOrigin plants `sess=abc`
(via `credentials: 'include'` + specific ACAO +
Allow-Credentials). Checks: (1) omit cross → no Cookie;
(2) omit same → no Cookie; (3) default cross → no Cookie;
(4) default same → `main=1`; (5) include cross →
`sess=abc`; (6) include same → `main=1`; (7) redirect
default main→xOrigin → no Cookie; (8) preflight with
`include`: OPTIONS carries NO Cookie (server-side count,
exactly 1 OPTIONS) AND the main PUT carries `sess=abc`;
(9) redirect-back default xOrigin→main → NO cookie (§2.4
flip).

### §4.1 Negative control — expectation AFTER the §2.4 flip: 3/9

The live-spec read (§2.4) flips check 9's expectation, so the
negctl expectation is **3/9**, not the plan's 4/9. Checks 4, 5,
6 pass BY DESIGN on the old tree (same-origin + `include`
behavior is already correct: the unconditional attach sends
them). Check 9 now FAILS on the old tree — the old tree sends
the cookie where the spec says none, which is exactly the
discriminating behavior the gate must catch. Checks 1, 2, 3, 7,
8 fail on the old tree (the cookie arrives where it must not,
including on the OPTIONS request). Each passing check is a
control/pin, not a gap in the gate (M112 precedent) — the
discriminating checks are 1, 2, 3, 7, 8, 9, and the gate's
regression value is that they flip from fail to pass.

**Negctl result (unmodified tree, 2026-11-25 ~09:20 WIB):
BiDi 3/9, CDP 3/9 — exactly as expected.** Passing: 4, 5, 6
(both drivers). Failing: 1, 2, 3, 7, 8, 9 — every response
body was `"main=1; sess=abc"` on the old tree, and check 8's
OPTIONS carried a cookie (`cookieOnOptions=true`, 1 OPTIONS).
Logs: `~/workspace/m140-logs/gate-bidi-negctl.log`,
`gate-cdp-negctl.log`.

**Fixed-tree result: BiDi 9/9, CDP 9/9.** All nine checks
pass on both drivers, first run, no flakes. Logs:
`~/workspace/m140-logs/gate-bidi.log`, `gate-cdp.log`.

## §5. Deviations and follow-ups

### §5.1 The §2.4 flip (spec correction, not a failure)

Recorded in §2.4 + §4.1 before any engine code: gate check 9
flipped to NO cookie, negctl 3/9 (not 4/9), test renamed to
`fetch_credentials_redirect_stays_dropped` with its assertion
flipped. M139 item-3 precedent.

### §5.2 `CredentialsMode` lives in `veyra-core`, not `veyra-net`

The plan §2.1 put the enum in `veyra-net/src/client.rs`.
That does not compile: `FetchHook` in `veyra-js/src/
runtime.rs` is UNGATED (the stub build
`cargo test -p veyra-js --no-default-features` compiles it)
while `veyra-net` is an OPTIONAL dependency of `veyra-js`
(feature `js` only). The enum moved to a new
`veyra-core/src/credentials.rs` — `veyra-core` is a
non-optional dependency of both crates — and is re-exported
from `veyra-net` (`lib.rs`) and `veyra-js` (`lib.rs`). Same
type, same semantics, same call sites; only the home crate
changed. `FetchCredentials`, `cookies_allowed`, and
`same_origin_url` stay in `veyra-net` as planned.

### §5.3 `fetch_raw_with_method` takes `url: &str`, not `&VeyraUrl`

The plan §2.1 described the parameter as `&VeyraUrl`; the
actual signature (trait `:396`, real impl `:1164`) takes
`url: &str`. The added 6th parameter is
`credentials: Option<FetchCredentials>` in both. No behavior
impact; the helper parses URLs itself (`parse_http_url`).

### §5.4 Taint is evaluated per hop BEFORE the decision

The first implementation updated `tainted` only after a
redirect was resolved, based on the NEW current URL. That
misses the first hop: a fetch that STARTS cross-origin never
sets the flag, so a redirect BACK to the request origin
would re-attach — the exact case check 9 / test 11 pin.
Caught by tracing the redirect-back chain while writing the
tests, BEFORE any test run (the buggy version was never
executed). The fix evaluates the taint for the current hop
before the attach decision each loop iteration — matching
Fetch §4.1 step 12 running before the §4.6 step 3 decision.
`cookies_allowed` keeps its own same-origin check as a
second layer, so it stays correct when called with only the
prior hops' taint.

### §5.5 Hook-signature updates beyond the plan's list

The plan named the two canned hooks + the binding/XHR call
sites. Compilation required the same 5th-param update in:
the `CannedClient` test double (`veyra-resource/src/
loader.rs` tests, param ignored — it has no jar), the inline
POST-test hook (`veyra-js/src/runtime.rs` tests, mode
recorded), `crates/veyra-js/tests/xhr.rs` (canned hook +
`Seen` 5th element; body stays `.3`), and
`crates/veyra-js/tests/fetch_companions.rs` (`echo_hook`,
param ignored); plus 3 destructuring patterns
`|(_, m, _)|` → `|(_, m, _, _)|` in `runtime.rs` tests.
All are signature-only; no old assertion changed.

### §5.6 Additive canned route `/put-cred`

The existing canned `/put` pair sends ACAO `*` with no
`Allow-Credentials` — which CORRECTLY rejects credentialed
requests under the M139 preflight rule, so it cannot serve
a preflight test with `credentials: 'include'`. Added
`/put-cred` (OPTIONS + PUT, specific ACAO
`http://example.com` + `Allow-Credentials: true`) so
`fetch_preflight_passes_omit_to_hook` proves the real
contrast (OPTIONS → Omit, PUT → Include) end to end. No
old route changed; no old test touched.

### §5.7 Follow-ups (carried, NOT built here)

- CORS Tier 2: the module loader applies the CORS check +
  `crossorigin` → credentials mode (M137 deviation).
- CORS Tier 3: XHR `withCredentials` + unsafe-header rules;
  full credentials; opaque / `no-cors`; `Response.type`
  opaque arm.
- Worker-listing flake investigation (3rd occurrence in
  M139) — runs AFTER M140, per El 2026-11-25 08:56.
- `Authorization`-strip and 303→GET redirect rules (still
  open, §2.5).
- `document.cookie`: still not implemented.
- Same-origin `Origin` sending (M138 §5.3).
- `getHighEntropyValues` newer hints (M139 §5.4).

## §6. Tallies (builder)

All runs 2026-11-25 (WIB), sequential, on the final tree
(after the §5.2–§5.6 changes + the dead-field fix in §8).
Builds before the gates: `cargo build --offline` debug
exit 0 + release exit 0, warnings = the same 3
pre-existing (`bindings.rs:921`, `:942`, `observer.rs:215`
— line numbers shifted by the M140 edits; same
`let mut shared` warnings).

| Suite | Result |
|---|---|
| M140 gates (new) | BiDi **9/9**, CDP **9/9** (first fixed-tree run, no flakes) |
| Negative control | BiDi **3/9**, CDP **3/9** (passing: 4, 5, 6 by design; see §4.1) |
| Battery default | **1675 passed / 0 failed** (M139: 1659 → **+16**) |
| Battery real-text | **1695 / 0** (M139: 1679 → **+16**) |
| Battery no-default | **1675 / 0** (M139: 1659 → **+16**) |
| Battery stub | **65 / 0** (M139: 65 → **+0**) |
| Battery true-no-default | **73 passed / 47 failed** — failed SET identical to M139 (diff empty); exit 101 as expected |
| Fuzz | **2000/2000 iterations, 0 panics** (slowest 15,924 µs, #0) |
| M11 style hash | `m11_style_hashes_unchanged` ✓ |
| M11 geometry hash | `m11_geometry_hashes_unchanged` ✓ |
| Cross-check | **5183/47** (M139: 5135/47; delta +48 = 3 phases × 16) |
| Regressions | **172/172, fail 0** (M139: 170; +2 = the new gate scripts; M138 CORS gates 8/8 both, M65 network-post ALL STEPS OK) |
| Raw | **16/16, fail 0** |
| Gate 3 | **23/23, fail 0** |
| Modern probes | BiDi **11/11** (all `firstFailure: null`), CDP **11/11** (all `"firstFailure":null`) |
| Old probe | **3/3** (example, hackernews, wikipedia; Wikipedia goto 7,054 ms, title ok) |
| jscompat | BiDi **78/0/0**, CDP **78/0/0** (no new checks; unchanged) |

New engine tests: 16 (11 `veyra-net` client + 5
`veyra-js --lib`), all passing; battery delta is exactly
+16/+16/+16/+0 as the plan requires. No old test changed
except the signature updates in §5.5.

## §7. Parent verification

## §7. Parent verification

All runs 2026-11-25 (WIB), sequential, on the final tree.
Parent logs under `~/workspace/m140-logs-v/` (drivers copied
from `~/workspace/m139-logs-v/`, `L=` updated in all four,
diff vs M139 = ONLY the `L=` line in each).

### §7.1 Builds

Own runs: `cargo build --offline` debug exit 0 + release
exit 0. Warnings = the same 3 pre-existing (`let mut shared`
unused-mut at `bindings.rs:921`, `:942`, `observer.rs:215`
— line numbers shifted by the M140 edits; none in an
M140-edited region). Logs `build-debug.log`,
`build-release.log`.

### §7.2 Engine tests — all 16 new, by name, in own runs

`veyra-net --lib`: 5 `cookies_allowed_*` + 6
`fetch_credentials_*` (including the renamed
`fetch_credentials_redirect_stays_dropped`) — 11/11.
`veyra-js --lib`: 3 `fetch_binding_passes_*` +
`fetch_preflight_passes_omit_to_hook` +
`xhr_passes_include_when_with_credentials` — 5/5.

### §7.3 Gates — own runs 9/9 both, exit 0, first run

BiDi (`puppeteer-credentials-bidi.mjs`) 9/9, CDP
(`playwright-credentials.mjs`) 9/9. Check 9 = NO cookie on
the redirect-back hop (the flipped expectation). Logs
`gate-bidi.log`, `gate-cdp.log`. The check logic is
identical between the two scripts (diff of the check lines
= empty).

### §7.4 Negative control — parent READ BOTH builder negctl logs in full: 3/9 both

Passing set {4, 5, 6} identical on both drivers. Every
failing check's observed cookie was `"main=1; sess=abc"`
— the unconditional attach: both host cookies, since main
and xorigin share host `127.0.0.1` and the jar matches by
host, not port (RFC 6265-correct). Check 8's OPTIONS
carried a cookie (`cookieOnOptions=true`, 1 OPTIONS).
The 3/9 expectation is the §2.4-flipped one (the plan's
4/9 superseded before the fixed-tree run): check 9 now
FAILS on the old tree because the old tree sends the
cookie where the spec says none — exactly the
discriminating behavior the gate must catch.
Logs: `~/workspace/m140-logs/gate-bidi-negctl.log`,
`gate-cdp-negctl.log`.

### §7.5 The §2.4 flip — INDEPENDENTLY VERIFIED by the parent's own live read

Parent read `fetch.spec.whatwg.org` directly (crawled
2026-11-25 03:46 UTC), all four quoted steps confirmed
verbatim:

- §2.2.5: response tainting is "`basic`", "`cors`", or
  "`opaque`"; "Unless stated otherwise, it is "`basic`"."
- §4.1 step 12 (main fetch), first matching statement:
  "*request*'s current URL's origin is same origin with
  *request*'s origin, and *request*'s response tainting
  is "`basic`""; the Otherwise branch sets tainting to
  "`cors`".
- §4.5 steps 1–22 contain NO tainting assignment (verified
  by reading the whole section). Step 10: "If *request*'s
  response tainting is "`cors`" and *locationURL* includes
  credentials, then return a network error. This catches a
  cross-origin resource redirecting to a same-origin URL."
  Step 22 re-runs main fetch: "This has to invoke main
  fetch to get *request*'s response tainting correct."
- §4.6 step 3: "Let *includeCredentials* be true if one
  of — *request*'s credentials mode is "`include`" —
  *request*'s credentials mode is "`same-origin`" and
  *request*'s response tainting is "`basic`" — is true;
  otherwise false."

The builder's chain holds: hop 1 cross-origin → the
Otherwise branch sets tainting "`cors`" → §4.6 step 3 is
false for `same-origin` mode → no cookies; the
redirect-back hop: tainting is still "`cors`" (no
assignment in §4.5) → step 12's first condition requires
tainting "`basic`" and does not match → Otherwise sets
"`cors`" again → still no cookies. The implementation
(sticky `tainted`, evaluated per hop BEFORE the decision)
matches the spec's mechanics. Side note from the same
read: §4.5 step 13 strips CORS non-wildcard headers
(including `Authorization`) on a cross-origin redirect hop
— the recorded Authorization-strip follow-up is real and
still open (§5.7).

### §7.6 Code reads — all match the plan + eval §3/§5

- `crates/veyra-core/src/credentials.rs` (NEW): the enum
  + its doc comment recording the §5.2 reason.
- `cookies_allowed` (`client.rs:334`): Omit → false,
  Include → true, SameOrigin → `!tainted` AND the hop is
  same-origin with the request origin — with the current-hop
  check as a second layer, so it stays correct when called
  with only the prior hops' taint.
- `same_origin_url` (`:317`): scheme + host + effective
  port, mirroring `loader.rs:66`.
- `fetch_async`: request origin parsed once (`:934`,
  unparseable → `None`, which never attaches under
  `SameOrigin`); the taint is evaluated for THIS hop
  BEFORE the attach decision each loop iteration
  (`:1022-1025`); `None` = today's unconditional attach
  (navigation / subresources).
- Trait `fetch_raw_with_method` + `_no_cache` gain the 6th
  param `credentials: Option<FetchCredentials>`; the
  defaults ignore it (`:458-493`).
- `FetchHook` gains the 5th param (`runtime.rs:199`).
- Preflight passes `CredentialsMode::Omit` ALWAYS
  (`bindings.rs:5248-5258`); the main call passes the
  parsed `credentials_mode` (derivation at `:5223`, call
  at `:5307-5312`).
- XHR: `Include` iff `withCredentials`, else
  `SameOrigin` (`xhr_bindings.rs:698-712`).
- Engine hook passes
  `Some(FetchCredentials { mode: credentials, origin:
  fetch_doc_url.clone() })` (`engine-api/src/lib.rs:1552`);
  `fetch_api` gains the param (`loader.rs:392-400`).
- `/put-cred` canned route (`runtime.rs:5506`, `:5522`) +
  the preflight test (`:6109-6122`).
- §5.2 verified: `veyra-net` IS optional in `veyra-js`
  (`Cargo.toml:39`, feature `js` only) while the
  `FetchHook` seam is ungated — the `veyra-core` move is
  required, not a preference.
- §5.3 verified: the trait takes `url: &str`
  (`client.rs:458-466`), not `&VeyraUrl`.
- Fixture sound: main plants `main=1`, xorigin plants
  `sess=abc` (specific ACAO + Allow-Credentials); `/echo`
  returns the received `Cookie` header; redirects are
  302s; OPTIONS `/put` is counted AND its cookie
  presence recorded. The main `/echo`'s ACAO `*` is fine
  for check 9: the final hop is same-origin with the
  document and the CORS check runs on the ORIGINAL
  request's cross-origin mode with credentials mode
  `same-origin` (not `include`).
- Assertion shapes honest: checks 1/2/3/7/9 assert exact
  empty (the mode gate suppresses everything); checks
  4/5/6 assert substring (`has(main=1)` / `has(sess=abc)`)
  — correct, because the jar legitimately sends BOTH host
  cookies to either port (host-only match, RFC 6265), so
  exact equality would be the wrong assertion.

### §7.7 Battery — parent's own run (10:44:47–10:53:50 WIB)

Default **1675/0**, realtext **1694/1 as-run** (the one
failure is `text::tests::measurer_counters_add_up` — the
KNOWN timing flake: "counters sum 7753906ns exceeds wall
4745431ns — counters double-count"; isolated re-run **1/1
PASS** → **1695/0 effective**), nodefault **1675/0**,
stub **65/0**, TND **73/47** with the 47-name failed SET
diff-verified **IDENTICAL to M139** (extraction note: the
naive `^test .* FAILED` pattern also catches the
"test result: FAILED" summary lines — the correct
pattern is `^test .+ \.\.\. FAILED`, per the M131
lesson), fuzz **2000/2000** (slowest 13,453 µs #0),
M11 ✓✓, cross-check **5183/47**. Delta exactly
+16/+16/+16/+0 vs M139.

### §7.8 Regressions, raw, Gate 3, probes, jscompat — parent's own runs

- Regressions **172/172, fail 0** (driver tally; both new
  gates 9/9 inside the run —
  `reg-bidi-puppeteer-credentials-bidi.mjs.log` and
  `reg-playwright-credentials.mjs.log`; M138 CORS gates
  8/8 both).
- Raw **16/16** (including the M131 exception-line-col
  gates on both drivers).
- Gate 3 **23/23**.
- Modern probes **11/11 both** (BiDi exit 0, 11×
  `firstFailure: null`; CDP exit 0, 11×
  `"firstFailure":null`).
- Old probe **3/3 as-run** (Wikipedia title "Wikipedia
  The Free Encyclopedia").
- jscompat **78/0/0 both** (no new checks — credentials
  are not in the jscompat matrix).

### §7.9 §8.1 adjudication — the two discarded builder runs

Honestly recorded, and the parent's own runs make them
moot. (1) The M121 violation (source edit + `cargo check`
beside a live battery): the mixed-tree battery was killed
and restarted from scratch; the parent's battery ran on
the final tree only, and the dead-field fix is
behavior-neutral (the 11 client tests pass identically;
the fix removes a never-read field). (2) The
service-restart kill: the partial run was discarded, never
tallied. The §6 tallies come from the builder's third
complete run; the parent's independent tallies match them
exactly on every suite, so the builder's numbers stand.

### §7.10 Verdict — M140 DONE & verified

The M138 §5.4 deviation is CLOSED: credentials are now
real for `fetch()` — `omit` never attaches, `same-origin`
(the default) attaches only while the fetch is untainted
(sticky taint per the live Fetch Standard), `include`
always attaches, preflights always `omit`; XHR
`withCredentials` → `Include`. Remaining open: CORS Tier
2 (module loader), Tier 3 (XHR same-origin-only +
opaque/`no-cors`), Authorization strip + 303→GET,
`document.cookie`, same-origin `Origin` sending,
`getHighEntropyValues` newer hints. The worker-listing
flake investigation runs next per El's 2026-11-25
sequencing (research note 2026-11-25 prepared it: the
starvation-by-silence hypothesis).

## §8. Logs

All under `~/workspace/m140-logs/` (drivers copied from
`~/workspace/m139-logs-v/`, `L=` updated in all four,
diff vs M139 = ONLY the `L=` line in each):

- `build-debug.log`, `build-release.log` — pre-negctl
  builds (unmodified tree, exit 0, 3 warnings).
- `build-debug-fixed.log`, `build-release-fixed.log` —
  final-tree builds (exit 0, 3 warnings).
- `gate-bidi-negctl.log`, `gate-cdp-negctl.log` — 3/9 each.
- `gate-bidi.log`, `gate-cdp.log` — 9/9 each.
- `battery-driver.log`, `battery-progress.txt`,
  `battery-default.log`, `battery-realtext.log`,
  `battery-nodefault.log`, `battery-stub.log`,
  `battery-true-nodefault.log`, `fuzz.log`,
  `battery-m11-style.log`, `battery-m11-geometry.log`.
- `regressions-driver.log`, `reg-*.log` (172).
- `raw-driver.log`, `raw-*.log`.
- `gate3-driver.log`.
- `probe-bidi.log`, `probe-cdp.log`, `probe-old.log`.
- `jscompat-bidi.log`, `jscompat-cdp.log`.

### §8.1 Two runs were discarded and redone (honest record)

1. **M121 violation — my own fault.** While the FIRST
   battery run was in its default phase, I noticed the new
   `CookieServer.log` field produced a 4th warning
   (`field 'log' is never read`) and I edited the source +
   ran `cargo check` BESIDE the live battery — exactly what
   the M121 lesson forbids. The battery would have tested a
   mixed tree (default phase = pre-fix code, later phases =
   post-fix code). I killed the `cargo check` and the whole
   battery run, removed the dead field, verified zero
   warnings (`cargo check -p veyra-net --tests`), rebuilt
   debug + release on the final tree, re-ran both gates
   (9/9 each), and restarted the battery from scratch.
   The fix is behavior-neutral (dead field only) — the 11
   client tests pass identically with and without it — but
   the tallies in §6 come from the clean rerun only.
2. **Service restart killed the clean rerun.** Mid-way
   through the restarted battery's default phase (still
   compiling, 0 test-result lines), the runtime service
   restarted and killed the driver + cargo. Per the
   restart lesson, the partial run was discarded (never
   tallied) and the battery was restarted a third time from
   scratch; the §6 tallies are from that third, complete
   run (ALL DONE 03:14:36).
