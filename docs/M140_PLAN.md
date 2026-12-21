# M140 PLAN — Credentials channel to the client

## §0. Summary

El picked the credentials channel (2026-11-25 ~08:56 WIB, widget
tap) after M139 DONE — the sharpest M138 follow-up (M138 §7.4):
`credentials: 'omit'` does NOT suppress cookies, and the default
`same-origin` mode ALSO still sends cookies cross-origin, because
the client attaches domain-matched cookies to EVERY request and
the `FetchHook` signature carries no credentials channel. M138
forbade changing the hook signature; M140 lifts that ban and
builds the channel.

One milestone. Gate = 9 checks, both drivers. The worker-listing
flake investigation runs AFTER M140 (El: "Lalu investigasi
flake").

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

### §2.2 The per-hop rule (the ONLY logic in the milestone)

In `fetch_async`, at the cookie-attach site (`:933`), replace
the unconditional attach with one pure helper, unit-testable
with no runtime:

```rust
fn cookies_allowed(mode: &CredentialsMode, hop_url: &VeyraUrl, request_origin: &VeyraUrl) -> bool
```

- `Omit` → never attach.
- `Include` → always attach.
- `SameOrigin` → attach iff the hop URL is same-origin with the
  request origin (scheme + host + effective port, `VeyraUrl`
  fields — mirror `same_origin` in `loader.rs:66`; `VeyraUrl`
  lives in `veyra-core/src/url.rs:21`, `effective_port()` at
  `:75`).
- `None` (no credentials passed) → attach, today's behavior.

The decision is per HOP, inside the redirect loop: a redirect
re-evaluates against the new hop URL. A redirect to a
cross-origin URL drops the cookies; a redirect back to a
same-origin URL re-attaches them (see §2.4 for the one open
question, pinned by gate check 9).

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

### §2.4 The one open question — SETTLE BY LIVE SPEC BEFORE BUILDING

The per-hop rule compares the hop URL against the REQUEST's
origin. The research note (`research-2026-11-24-cors-m137-followup.md`
§2, Fetch §4.6) formulates it as: `includeCredentials` = mode
`include`, OR mode `same-origin` AND tainting `basic` — where the
tainting is evaluated against the request's origin (the
initiating document). The PRIMARY rule in this plan is therefore:

> hop URL same-origin with the DOCUMENT origin → attach under
> `SameOrigin`; otherwise don't.

Consequence: a cross-origin `fetch()` under default mode that
redirects BACK to the document's origin DOES carry cookies on
the redirected hop (gate check 9 expects the cookie present).

**But do not trust this paragraph.** Before writing any engine
code, read the LIVE Fetch Standard §4.5 (HTTP-redirect fetch)
+ §4.6 (HTTP fetch) at `fetch.spec.whatwg.org` and quote the
deciding steps in the eval §2. If the live text says the
comparison is against the ORIGINAL REQUEST URL's origin
instead of the document origin, use THAT (the threading already
carries the original URL — `fetch_async` has it as `url`) and
record the change in the eval §7, with the gate check 9
expectation flipped (no cookie). M139 item 3 precedent: a plan
premise corrected by the live spec is legitimate, not a
failure — but the correction must be on the record BEFORE the
gate runs, and the gate must be written to the spec's answer,
not to this plan's guess.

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

1. `veyra-net`: `CredentialsMode` + `FetchCredentials` +
   `cookies_allowed` helper + unit tests for the helper (pure,
   no runtime): all 3 modes × same/cross-origin hop ×
   default-port equivalence (`http://host` == `http://host:80`).
2. Thread the param through §2.1 steps 2–5 (trait + real impl +
   `fetch_api` + engine hook + `FetchHook` type).
3. `fetch_binding`: main call passes the parsed mode; preflight
   call passes `Omit`. XHR passes per `withCredentials`.
4. Test helpers: `canned_hook` + `cors_canned_hook` record the
   mode; add binding tests asserting the mode reaches the hook
   for `omit` / `same-origin` / `include` / preflight-Omit, and
   an XHR test asserting `withCredentials=true` → `Include`.
5. `veyra-net` client tests: extend the local-server harness
   (the `server.url("/echo")` pattern in `client.rs` tests) with
   a cookie-echo route (response body = the received `Cookie`
   header or `"(none)"`) + a `Set-Cookie` planting route, and a
   matrix test: mode × {same-origin, cross-origin} ×
   {direct, redirect-to-cross, redirect-back-to-same} asserting
   the Cookie header the server saw. The redirect cases run
   through the REAL `fetch_async` loop (the harness server can
   302 between its own routes on two ports — same shape as the
   gate fixture).
6. Docs: matrix row 128 note (credentials now real for `fetch()`);
   results doc; COMPATIBILITY Fetch row "Since M140" clause.

New tests (exact names; the battery delta must equal this count):

- `veyra-net` client: `cookies_allowed_omit_never`,
  `cookies_allowed_include_always`,
  `cookies_allowed_same_origin_matches`,
  `cookies_allowed_same_origin_cross_origin_drops`,
  `cookies_allowed_default_port_equivalence`,
  `fetch_credentials_omit_suppresses_cross_origin`,
  `fetch_credentials_omit_suppresses_same_origin`,
  `fetch_credentials_default_drops_cross_origin`,
  `fetch_credentials_include_sends_cross_origin`,
  `fetch_credentials_redirect_drops_on_cross_origin_hop`,
  `fetch_credentials_redirect_restores_on_same_origin_hop`
  (11; the last one is written to the §2.4 answer — if the live
  spec flips the rule, rename it to
  `fetch_credentials_redirect_stays_dropped` and flip the
  assertion).
- `veyra-js --lib`: `fetch_binding_passes_omit_to_hook`,
  `fetch_binding_passes_include_to_hook`,
  `fetch_binding_passes_same_origin_to_hook`,
  `fetch_preflight_passes_omit_to_hook`,
  `xhr_passes_include_when_with_credentials`
  (5).
- Total new: 16. Battery delta must be exactly +16/+16/+16/+0
  (the client tests live in the `js`-feature subset; none in
  the stub subset — verify, don't assume).

## §4. Gates

New scripts (same two-server fixture shape as the M138 gate —
main origin + second origin on different loopback ports; the
servers echo the received `Cookie` header in the JSON body and
count OPTIONS per path):

- `crates/veyra-bidi/tests/client/puppeteer-credentials-bidi.mjs`
- `crates/veyra-devtools/tests/client/playwright-credentials.mjs`

Both join the regression globs automatically
(`puppeteer-*.mjs` / `playwright-*.mjs`) → regressions 170 → 172.

Cookie planting (page on main origin, before the checks):
- `fetch(mainOrigin + '/set-cookie-main')` → `Set-Cookie:
  main=1; Path=/` (same-origin, no CORS needed).
- `fetch(xOrigin + '/set-cookie-x', { credentials: 'include' })`
  → response sends `Access-Control-Allow-Origin: <main origin>`
  (specific origin, NOT `*` — §4.10 step 5 requires
  `Allow-Credentials: true` with `include`, and `*` fails it)
  + `Access-Control-Allow-Credentials: true` + `Set-Cookie:
  sess=abc; Path=/`. The M138 `/cred` fixture shape.

Checks (each asserts the Cookie header the server SAW, read
from the JSON body; exit 0 = all pass):

1. `omit`, cross-origin → xorigin sees no Cookie.
2. `omit`, same-origin → main sees no Cookie.
3. default (`credentials` unset → `same-origin`, mode `cors`),
   cross-origin → xorigin sees no Cookie.
4. default, same-origin → main sees `main=1`.
5. `include`, cross-origin → xorigin sees `sess=abc`.
6. `include`, same-origin → main sees `main=1`.
7. Redirect, default mode: `fetch(mainOrigin +
   '/redirect-to-x')` (302 → `xOrigin/echo`) → xorigin sees no
   Cookie (dropped on the cross-origin hop).
8. Preflight with `include`: `PUT` + `X-Custom` to
   `xOrigin/put` with `credentials: 'include'` → the OPTIONS
   request carries NO Cookie (preflight is always omit), and
   the main PUT then carries `sess=abc`. One check, both
   halves must hold.
9. Redirect-back (spec-decided, §2.4): default mode,
   `fetch(xOrigin + '/redirect-to-main')` (302 → `main/echo`)
   → PRIMARY expectation (document-origin rule): main sees
   `main=1`. If the live-spec read flips the rule, the check
   expects NO cookie instead — the gate is written to the
   spec's answer, and the flip is recorded in the eval §7.

Negative control (run live on the unmodified tree BEFORE any
engine change, both drivers): expected **4/9** — checks 4, 5, 6
pass BY DESIGN (same-origin + `include` behavior is already
correct on the old tree: the unconditional attach sends them),
check 9 passes BY ACCIDENT under the primary expectation (the
old tree attaches always, so the redirected hop carries the
cookie — the right value for the wrong reason). Checks 1, 2, 3,
7, 8 FAIL on the old tree (the cookie arrives where it must
not, including on the OPTIONS request). Each passing check is a
control/pin, not a gap in the gate (M112 precedent) — the
discriminating checks are 1, 2, 3, 7, 8, and the gate's
regression value is that they flip from fail to pass. If the
§2.4 read flips check 9's expectation, the negctl expectation
becomes **3/9** (check 9 then fails on the old tree too — the
old tree sends the cookie where the spec says none) — state
which expectation applies in the eval §4.1 BEFORE the
fixed-tree run.

The M138 gate (8/8) must stay green — `include` is unchanged,
and the M65 network-post regression gate uses `fetch()` with
default mode to a SAME-origin URL (no cookies planted there),
so no observable change.

## §5. Deviations and follow-ups

- Module loader still sends cookies unconditionally on
  cross-origin fetches (Tier 2: CORS check + `crossorigin` →
  credentials mode). The channel is built so Tier 2 only has
  to pass a mode through `ModuleFetchHook` — no client change.
- `Authorization` strip on cross-origin redirect + 303→GET:
  still open, same site (`fetch_async` loop), separate
  milestones.
- Subresource credentialed fetches keep today's behavior
  (unconditional via `loader.fetch`); governed by the loader's
  own path, not the channel.
- `document.cookie` still not implemented.
- Worker-listing flake investigation runs AFTER M140 (El's
  "Lalu investigasi flake").

## §6. Expected tallies (parent verifies all)

- Builds debug + release exit 0; warnings = the same 3
  pre-existing (`bindings.rs:920`, `:941`, `observer.rs:215`).
- Gates 9/9 BiDi + 9/9 CDP; negctl 4/9 both (or 3/9 if §2.4
  flips — see §4).
- Engine tests: 16 new by name (§3); battery delta exactly
  +16/+16/+16/+0; TND 73/47 same set; fuzz 2000/2000; M11 ✓✓.
- Regressions **172/172** (170 + 2 new gates).
- Raw 16/16; Gate 3 23/23; probes 11/11 both; old probe 3/3
  effective; jscompat **78/0/0** both (no new checks — the
  credentials behavior is not in the jscompat matrix).
- Docs: matrix row 128 note, results doc, COMPATIBILITY Fetch
  row "Since M140".
