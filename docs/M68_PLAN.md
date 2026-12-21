# M68 Plan — Digest authentication over BiDi (`network.continueWithAuth`)

## 1. Goal

Close the M64 Tier 2: the engine answers `WWW-Authenticate: Digest`
challenges instead of resuming with the 401. Headline:

> **`page.authenticate({username, password})` resolves a Digest-auth
> navigation to 200 through Puppeteer/BiDi** — MD5 and SHA-256, `qop=auth`
> and no-qop, document and subresource, plus a bounded `stale=true`
> re-retry.

No new BiDi method (count stays **38**): `network.continueWithAuth`
already exists; the engine learns a second scheme. No protocol change,
no pump change, no hook-type change — `ContinueWithAuth` credentials
stay just username/password; the **engine** picks the scheme from the
challenge, never trusting the driver to pick.

## 2. Audit (parent-verified 2026-11-11)

### 2.1 The auth consult exists at exactly two sites

- **Document path** — `crates/veyra-engine-api/src/lib.rs:3376–3490`
  ("M64: the THIRD consult"): after the response-phase consult, only
  when `intercepted && resp.status == 401` and at least one
  `WWW-Authenticate` header parses. The decision is applied to the
  FETCH, not to `resp` in place: `provideCredentials` re-issues the
  SAME request with an `Authorization` header and the retried response
  replaces `resp` wholesale under the SAME loader id, exactly once.
- **Subresource path** — `crates/veyra-resource/src/loader.rs:834–960`
  (phase 3, per entry, document order): same rules; the query's
  `method` is hardcoded `"GET"` (subresources are GET).

Both sites share the guard that M68 replaces:

```rust
InterceptDecision::ContinueWithAuth { credentials: Some((u, p)) }
    if challenges.iter().any(|(s, _)| s.eq_ignore_ascii_case("Basic"))
```

A Digest-only challenge resumes with the 401 today — enforced in the
engine, not the driver (M64 Tier 2, deliberate).

### 2.2 The challenge parser drops everything Digest needs

`parse_auth_challenges` (`crates/veyra-resource/src/intercept.rs:256`)
returns `Vec<(String, String)>` — `(scheme, realm)` only. Its doc
comment says so explicitly: "Only `realm` is kept — the other
parameters (e.g. Digest `nonce`) are dropped". The top-level
comma-split is quote-aware; the per-part scanner reads `name=value`
pairs (quoted string with backslash escapes, or bare token) and keeps
only the first `realm`. The existing tests
(`parse_auth_challenges_basic_with_realm`,
`parse_auth_challenges_multiple_in_order`,
`parse_auth_challenges_no_realm_is_empty_realm`,
`parse_auth_challenges_quoted_comma_and_malformed`) pin this behavior
— **they must pass unchanged**.

M68 needs the full params (`nonce`, `qop`, `opaque`, `algorithm`,
`stale`, `charset`, `userhash`). Refactor, don't duplicate: extract the
splitter + param scanner into shared helpers
(`split_challenge_list`, `parse_challenge_params`); build both
`parse_auth_challenges` (wire shape, unchanged) and the new full-param
parser on top of them.

### 2.3 The retry is GET-only — a latent M64 x M65 bug

`fetch_raw_with_headers` / `fetch_raw_with_headers_no_cache`
(`crates/veyra-net/src/client.rs:1034–1055`) hardcode `"GET", None`
into `fetch_with_cache`. The document-path retry calls them, so a POST
navigation that 401s is retried as a **GET** today. M68 fixes
method+body preservation at the document site — the Basic path gets it
free, since it shares the call site. The cache-disabled branch needs a
new trait method (`fetch_raw_with_method_no_cache`: default delegates
to `fetch_raw_with_method`; the real client passes `use_cache=false`),
because `fetch_raw_with_method` (client.rs:1055) passes
`use_cache=true`. A 401 is never cached (only 200s are), so the retry
always hits the network; the retried 200 must NOT be cached on a
cache-disabled tab.

### 2.4 No MD5 / SHA-256 in the workspace; no randomness source

- `Cargo.lock` has `digest` (the trait crate) and `sha1` only. There
  is **no** `md-5` and **no** `sha2` in the lock or in the local
  registry cache (verified 2026-11-11).
- No crate in the workspace directly depends on `rand`, `uuid`, or
  `getrandom` (grep over `crates/*/Cargo.toml`).
- **crates.io IS reachable** from this VM (verified 2026-11-11:
  `static.crates.io` returns 200 through the proxy for the
  `md-5-0.10.6.crate` file).

Plan: add to `crates/veyra-resource/Cargo.toml` —
`md-5 = "0.10"`, `sha2 = "0.10"`, `getrandom = "0.3"` (RustCrypto,
audited, minimal transitive deps: `digest`, `block-buffer`,
`crypto-common`, `cfg-if`). Run **one ONLINE** `cargo build` to fetch
and update `Cargo.lock`; every gate and every later build runs
`--offline`. If the online fetch fails in the builder's environment:
**stop and report to the parent** — do NOT hand-roll MD5/SHA-256
silently. The fallback (hand-rolled hashes) is a plan change, not a
quiet substitution.

### 2.5 Puppeteer is scheme-agnostic — Gate 1 is a real gate

Puppeteer-core 25.16.0, CJS source under
`crates/veyra-bidi/tests/client/node_modules/puppeteer-core/lib/puppeteer/`:

- `bidi/Page.js:650` `authenticate(credentials)`: adds an
  `authRequired` intercept (`#toggleInterception`) + stores per-Page
  `_credentials`. `authenticate(null)` removes the intercept.
- `bidi/HTTPRequest.js:217–245` `#handleAuthentication`: per request,
  once (`#authenticationHandled`), sends
  `continueWithAuth({action: 'provideCredentials', credentials:
  {type: 'password', username, password}})`; with no credentials it
  sends `{action: 'cancel'}`. The driver never sees the scheme — the
  server computes the Digest header. A stale re-retry is
  engine-internal (same request id, Puppeteer already answered once),
  so it needs no second driver consult.

### 2.6 BiDi wire: unchanged

- `network.continueWithAuth` (`crates/veyra-bidi/src/dispatch.rs:4122`)
  passes username/password through; update its stale comment ("the
  engine only knows Basic").
- `network.authRequired` carries `authChallenges: [{scheme, realm}]`
  only (spec §7.5.4.1; M64-verified). The full Digest params are
  engine-internal. `InterceptQuery.auth_challenges` keeps its
  `(scheme, realm)` shape.
- CDP: the `AuthPaused` arm (`crates/veyra-devtools/src/actor.rs:205`,
  `:2546`) auto-continues immediately and emits nothing — **unchanged**.
  CDP has no credentials surface, so Digest pauses resume 401 there.

### 2.7 Fixtures already exist — both must become real verifiers

- Rust TestServer `crates/veyra-engine-api/tests/server.rs:346`:
  `/basic-digest` always 401s with
  `Digest realm="Veyra", nonce="abc123"` (no `qop`, no `algorithm`, no
  `opaque` — a minimal RFC 2617 challenge). M68 turns it into a real
  gate: verify the `Authorization` header by recomputing the expected
  response from the header's own fields + the known password.
- Node Gate 1 fixture
  (`crates/veyra-bidi/tests/client/puppeteer-network-auth-bidi.mjs`,
  in-script `http` server, same always-401 `/basic-digest` route).
  M68's Gate 1 is a NEW script with its own node server that verifies
  every Digest `Authorization` with **`node:crypto`** (`md5`/`sha256`)
  — an implementation independent of the Rust crates. That is the
  cross-check; the Rust TestServer check alone would be circular (same
  hash code on both sides), and the RFC-vector unit tests (§4 Gate 0)
  break the circularity from the other side.

### 2.8 RFC test vectors (parent-verified from the RFC text, 2026-11-11)

RFC 7616 §3.9.1 (rfc-editor.org, `rfc7616.txt`), user `"Mufasa"`,
password `"Circle Of Life"`, realm `"http-auth@example.org"`,
`uri="/dir/index.html"`,
nonce `"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v"`,
opaque `"FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS"`,
`nc=00000001`, cnonce `"f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ"`,
`qop=auth`:

- MD5: `response="8ca523f5e9506fed4657c9700eebdbec"`
- SHA-256: `response="753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1"`

RFC 7616 §3.9.2 (SHA-512-256 + `userhash`, **Tier 2** vector — pin it
here for the future builder):
`response="ae66e67d6b427bd3f120414a82e4acff38e8ecd9101d6c861229025f607a79dd"`.

RFC 2617 §3.5 classic vector (realm `"testrealm@host.com"`,
nonce `"dcd98b7102dd2f0e8b11d0f600bfb0c093"`, cnonce `"0a4f113b"`,
response `"6629fae49393a05397450978507c4ef1"`): the builder must verify
it against the RFC 2617 text, **not** take it from this plan's memory
— the §3.9.1 pair above is the required pair.

### 2.9 Request-target

`VeyraUrl` exposes `pub path: String` + `pub query: Option<String>`
(`crates/veyra-core/src/url.rs:21–22`). The Digest `uri` is the
request-target: `path` + optional `?query` — never the full URL. Use
the crate's existing URL parser; do not write a new one.

### 2.10 Baselines (M67, parent-verified)

Battery default **1167** / real-text **1187** / no-default **1167**,
stub **45**, paint **38**, bidi **85**, devtools **106**, true-no-default
**70/47**, M11 hashes unchanged, fuzz **2000/2000**, regressions **78**
(70 runner + 8 raw), BiDi methods **38**.

## 3. Design

### 3.1 New module `crates/veyra-resource/src/digest_auth.rs`

```rust
pub enum DigestAlgorithm { Md5, Md5Sess, Sha256, Sha256Sess, Sha512_256, Sha512_256Sess }
pub struct DigestChallenge {
    pub realm: String,
    pub nonce: String,
    pub opaque: Option<String>,
    pub algorithm: DigestAlgorithm,      // MD5 when absent
    pub qop: Vec<String>,                // lowercased, in order
    pub stale: bool,
    pub charset: Option<String>,
    pub userhash: bool,
}
```

- `parse_digest_challenges(header_value: &str) -> Vec<DigestChallenge>`:
  reuse the §2.2 shared helpers; keep ALL params (names lowercased,
  values unquoted/unescaped). A `Digest` challenge without a `nonce`
  is unusable (skip it — a nonce-less Digest challenge can never be
  answered). `algorithm` parses case-insensitively (`MD5`, `MD5-sess`,
  `SHA-256`, `SHA-256-sess`, `SHA-512-256`, `SHA-512-256-sess`);
  anything else → `Unsupported`. `qop` splits on commas, trims,
  lowercases. `stale` / `userhash` parse `true` case-insensitively.
- `digest_auth_header(challenge, username, password, method, uri, cnonce)
  -> Option<String>`: `None` when unsupported (unknown algorithm,
  `userhash == true`, qop list present without `auth` — i.e. only
  `auth-int` — or `charset` present and not UTF-8). Otherwise:
  - `HA1 = H(username ":" realm ":" password)`; `-sess` variants:
    `HA1 = H(HA1_hex ":" nonce ":" cnonce)`.
  - `HA2 = H(method ":" uri)` (both `qop=auth` and no-qop; `auth-int`
    is Tier 2, so no entity-body hash here).
  - `qop=auth`: `response = H(HA1_hex ":" nonce ":00000001:" cnonce
    ":auth:" HA2_hex)`. No-qop (RFC 2617): `response = H(HA1_hex
    ":" nonce ":" HA2_hex)`.
  - Hex is lowercase (RFC 7616 §3.2). `nc` is always `"00000001"` —
    no per-nonce state is kept (see §3.5).
  - Header field order: `username`, `realm`, `uri`, `algorithm`
    (emit iff the challenge specified one or the algorithm is not
    MD5), `nonce`, `nc`, `cnonce`, `qop` (iff used), `response`,
    `opaque` (iff present). Quote all string values; escape `"` and
    `\` inside quoted values (RFC 7616 §3.4.5).
- `new_cnonce() -> String`: 16 bytes from `getrandom`, lowercase hex
  (32 chars).
- `request_target(url: &VeyraUrl) -> String`: `path` + optional
  `?query` (§2.9).

Hash dispatch: one `fn hash(algorithm, bytes) -> Vec<u8>` over
`md-5` / `sha2` (`Md5`, `Sha256`, `Sha512_256`); the `-sess` variants
reuse the same function. All hex encoding is lowercase.

### 3.2 Selection rule (both consult sites — replaces the Basic-only guard)

Given the parsed challenges (full params) and the driver decision:

1. If a usable Digest challenge exists → compute the Digest header and
   retry with it. **Digest is preferred over Basic when both are
   offered** (Chrome behavior; RFC 7616 §5.6 notes the downgrade risk
   of offering Basic alongside Digest — preferring the stronger scheme
   is the correct side).
2. Else if a Basic challenge exists → the M64 Basic path (now with
   method+body preserved, §3.3).
3. Else → resume with the 401 (includes: Digest with unsupported
   algorithm / `auth-int`-only / `userhash=true` / bad charset, and
   `ContinueWithAuth{None}` / plain `Continue` / closed-channel
   fail-open).

The engine decides the scheme from the challenge; the driver's
credentials are never trusted to pick it. A wrong password → the
server 401s again with `stale=false` (or a fresh nonce, `stale`
absent) → that response loads as a normal document / flows to the
`>= 400` branch. One retry per consult — no loop.

### 3.3 Retry mechanics (both sites)

Re-issue the SAME request — document site: the navigation's real
`method` + `body` (fixes §2.3 for Basic too); subresource site: GET —
with the computed `Authorization` header, under the SAME network
request id; the retried response replaces `resp` wholesale. Honor
`cache_disabled` via the new `fetch_raw_with_method_no_cache` (§2.3).
The record below (and the MIME gate) then see the retried response,
exactly once. A retry that fails at transport fails the navigation
honestly, exactly like the M64 Basic retry does today.

### 3.4 `stale=true` — Tier 1, bounded, engine-internal

After a Digest retry, if the response is a 401 AND its challenge has
`stale=true` AND a nonce different from the one just used: compute a
fresh Digest header against the NEW nonce (new cnonce, `nc` stays
`00000001`) and re-fetch ONCE more with the same credentials — **no
second driver consult** (Puppeteer answered once per request, §2.5).
A second `stale=true` (or any other 401) loads as a normal document /
flows to the `>= 400` branch. At most 2 fetches after the original.
If the second 401 offers Basic instead, do NOT downgrade — resume
with the 401.

### 3.5 Non-goals inside the design

- `nc` stays `00000001` with a fresh random cnonce per retry. No
  per-nonce state is kept. A server that demands strictly increasing
  `nc` for a reused nonce across navigations will re-challenge; the
  engine answers the fresh challenge. Documented, not fixed.
- No preemptive `Authorization` (never sent before a 401 — same as
  M64 Basic). `domain`, `Authentication-Info` / `nextnonce` are
  ignored (no preemptive-auth cache).

### 3.6 Feature gates (M59 lesson)

The Digest code must compile under `--no-default-features`: the
true-no-default failure set must stay **70/47**. `md-5` / `sha2` /
`getrandom` are pure-Rust with no optional deps of their own, but the
module's imports at the consult sites must sit behind exactly the
same `cfg` structure as the existing `parse_auth_challenges` import
(`lib.rs:65`) — any use of an optional-dependency type outside its
feature gate breaks the build the way `version_string` did in M59.

## 4. Gates

### Gate 0 — unit + engine integration (all must pass)

`veyra-resource` lib tests (new `digest_auth.rs` tests):

- RFC 7616 §3.9.1 MD5 + SHA-256 vectors, exact values from §2.8
  (feed the builder the challenge fields + fixed cnonce; assert the
  `response=` in the produced header byte-for-byte).
- RFC 2617 §3.5 vector — verified against the RFC text first (§2.8).
- MD5-sess + SHA-256-sess: cross-check the expected response with
  **Python `hashlib`** (stdlib, independent of the Rust crates)
  before pinning it in the test — do not pin a hand-computed value.
- No-qop response (`H(HA1:nonce:HA2)`); unknown algorithm → `None`;
  `userhash=true` → `None`; `auth-int`-only → `None`;
  `charset=UTF-8` accepted, `charset=ISO-8859-1` → `None`.
- Parse: Basic+Digest in one header value (in order); quoted comma
  inside `realm`; `Digest` without nonce skipped; `stale=true`
  parsed; `qop="auth, auth-int"` picks `auth`.
- `request_target`: `/dir/index.html`, `/a?b=c`, `/`.
- Existing `parse_auth_challenges` tests pass **unchanged**.

Engine integration (extend the M64 tests in
`crates/veyra-engine-api/tests/`; extend the TestServer's
`/basic-digest` into a real verifier + add routes as needed):

- Digest-only challenge + correct creds → 200 (document).
- Wrong creds → 401 loads, no hang (one-retry rule).
- Mixed Basic+Digest → 200 AND the server saw a `Digest`
  `Authorization`, never `Basic`.
- `stale=true` once → 200 after the bounded second fetch (server
  counts the two authed attempts: first with nonce N1, second with
  nonce N2).
- SHA-256 challenge → 200.
- Subresource behind Digest → loads (loader path).
- POST navigation + Basic auth → retried as POST (the §2.3 fix):
  assert the retried request's method + body at the server.

### Gate 1 — Puppeteer over BiDi (NEW script `puppeteer-network-digest-bidi.mjs`)

Own in-script node fixture server (M64 pattern). The server verifies
every Digest `Authorization` with `node:crypto` by recomputing the
expected response from the header's own fields + the known password
(`user` / `pass`). Routes: `/digest` (MD5, `qop=auth`),
`/digest-sha256` (`algorithm=SHA-256`), `/digest-stale` (first correct
response → 401 `stale=true` + fresh nonce, second correct response →
200), `/digest-mixed` (Basic + Digest — assert the server saw
`Digest`, never `Basic`), `/digest-img` + `/digest-js` (subresources),
`/digest-form` (POST, Digest-gated — verify method + body, echo them),
`/basic-form` (POST, Basic-gated — the §2.3 Basic fix). Steps:

1. Control: no authenticate → `/digest` 401 loads as a document.
2. `page.authenticate({username: 'user', password: 'pass'})` →
   `/digest` → 200 + marker, exactly ONE `'request'` event (M64 step-2
   invariant: the original Request adopts the retried response).
3. `/digest-sha256` → 200.
4. `/digest-stale` → 200 (server saw exactly two authed attempts,
   nonces N1 then N2).
5. `/digest-mixed` → 200, server saw `Digest` only.
6. Wrong credentials → 401 loads, no hang.
7. Subresources `/digest-img` + `/digest-js` load after authenticate
   (loader path).
8. Form POST to `/digest-form` → 200 with the POST body echoed
   (method+body preserved through the Digest retry); same for
   `/basic-form` (Basic path).
9. `page.authenticate(null)` → 401 loads (intercept removed, single
   fetch, no retry).

### Gate 2 — raw BiDi (NEW script `raw-network-digest-bidi.mjs`)

Mirror the M64 raw script's structure (`conn.send`, no Puppeteer):
`addIntercept` with the `authRequired` phase; navigate `/digest`;
assert the blocked `authRequired` event's `authChallenges` list
contains `{scheme: "Digest", realm: "Veyra"}` (wire shape); answer
with raw `network.continueWithAuth` → 200. Wrong-creds raw case → 401.
Stale raw case → 200 after the engine-internal second fetch (the
driver sends exactly one `continueWithAuth`).

### Gate 3 — no regression

Run the M64 auth scripts **unmodified** (Basic still green — the
mixed-challenge precedence change must not break Basic-only), plus the
CDP auth scripts and the M59–M67 BiDi scripts (parent's
`run-gate3.sh`), plus the M66 form script (the form-POST path is
shared). Then the full regression suite (70 runner + 8 raw) and the
full battery (parent procedure: copy `run-battery.sh`, update `L=`,
`--no-fail-fast`, sequential, idle VM).

## 5. Tier 2 / accepted deviations

- `qop=auth-int` only → resume 401. (For GET the entity body is
  empty so it is computable — the fixture + spec work stays Tier 2.)
- `userhash=true` → resume 401. Vector pinned in §2.8 for the future
  builder.
- `charset` other than UTF-8 → resume 401 (UTF-8 is the only allowed
  value; anything else is a protocol violation).
- Unknown `algorithm` → no Digest attempt (fall through to Basic if
  present, else 401).
- `domain` ignored; `Authentication-Info` / `nextnonce` ignored; no
  preemptive auth; `nc` stays `00000001` (§3.5).
- 407 / proxy auth: out of scope (no proxy support in Veyra).
- CDP: Digest pauses resume 401 (no credentials surface) — unchanged.
- `algorithm` is echoed in the `Authorization` header iff the
  challenge specified one or the algorithm is not MD5.

## 6. Eval doc

`docs/NETWORK_DIGEST_BIDI_EVALUATION.md`, §§1–6 builder (§7 parent):
audit (with the corrected/verified facts), design, gate results with
exact numbers, deviations (§5 + anything found during the build),
follow-ups. Same structure as `docs/NETWORK_AUTH_BIDI_EVALUATION.md`.

## 7. Parent verification (parent fills in)

(Left blank for the parent: own builds, Gate 0/1/2/3 runs, regression
suite, battery, code reads, §7 findings.)
