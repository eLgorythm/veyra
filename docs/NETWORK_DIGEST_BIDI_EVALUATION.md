# M68 Evaluation — Digest authentication over BiDi

## 1. Audit

### 1.1 RFC vectors (verified independently, Python `hashlib`)

All vectors were checked against the RFC text fetched from rfc-editor.org
on 2026-11-11, not against the plan's transcription.

- **RFC 7616 §3.9.1** — MD5 `response="8ca523f5e9506fed4657c9700eebdbec"`,
  SHA-256 `response="753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1"`.
  Both MATCH.
- **RFC 2617 §3.5** — user "Mufasa", password "Circle Of Life",
  realm "testrealm@host.com", nonce "dcd98b7102dd2f0e8b11d0f600bfb0c093",
  uri "/dir/index.html", qop=auth, nc=00000001, cnonce "0a4f113b",
  response "6629fae49393a05397450978507c4ef1",
  opaque "5ccc069c403ebaf9f0171e9517f40e41". Matches the plan exactly.
- **`-sess` values computed with Python `hashlib`** (same §3.9.1 fields +
  fixed cnonce, correct "Circle of Life" password): MD5-sess
  `e783283f46242139c486a698fec7211d`, SHA-256-sess
  `2fd51b3a77ad75bad6afad6003e818d767133c46d9e2749e7f5232ae1ea3efd7`.
  No-qop MD5 (§3.9.1 fields, correct password):
  `7b2cc3b30e75b4777ea31027084363fd` (an earlier Python run with the
  wrong password casing gave `006fab0d32a2127b7667b49615e01b41` — that
  value is WRONG, do not use).
- **RFC 7616 §3.9.2 (SHA-512-256 + userhash) NOT reproduced**: the
  userhash formula from §3.4.4 (`username = H(unq(username) ":"
  unq(realm))`) was tried with 4 variants (H(user), H(user:realm),
  H(user:realm:password), realm "api.example.org"); hashlib itself was
  verified correct (SHA-512-256 empty-string vector
  `c672b8d1ef56ed28ab87c3622c5114069bdd3ad7b8f9737498d0c01ecef0967a`
  matches). None matched the RFC's
  `488869477bf257147b804c45308cd62ac4e25eb717b12b298c79e62dcea254ec`.
  The §3.9.2 vector is NOT pinned anywhere; userhash is Tier 2 anyway.

**PLAN CORRECTIONS (audit):**

- (a) **Password casing.** The plan's §2.8 password `"Circle Of Life"`
  is miscased for §3.9.1 — the RFC text says the password is
  `"Circle of Life"` (lowercase "of"). "Circle Of Life" (capital "Of")
  is the RFC 2617 §3.5 password. Unit tests use the correct casing per
  RFC.
- (b) **Quoting.** RFC 7616 §3.5: "a sender MUST NOT generate the
  quoted string syntax for the following parameters: qop and nc" — and
  the §3.9.1 examples send `algorithm` as a bare token
  (`algorithm=MD5`, `algorithm=SHA-256`). The plan's "Quote all string
  values" is over-broad: the engine emits quoted username / realm /
  uri / nonce / cnonce / response / opaque, and UNQUOTED algorithm /
  qop / nc. Field order matches the RFC examples exactly (username,
  realm, uri, algorithm, nonce, nc, cnonce, qop, response, opaque),
  so the unit tests assert whole headers byte-for-byte against §3.9.1.

### 1.2 Engine audit (confirmed by code read)

- **Auth consult sites:** document path
  `crates/veyra-engine-api/src/lib.rs:3376–3490` (third consult, after
  the response-phase consult); subresource path
  `crates/veyra-resource/src/loader.rs:834–960` (phase 3, per entry).
  Both had a Basic-only guard.
- `parse_auth_challenges` (`crates/veyra-resource/src/intercept.rs:256`)
  returns only `(scheme, realm)` — the full Digest params were not
  available anywhere; a new parser was needed.
- `fetch_raw_with_headers` / `fetch_raw_with_headers_no_cache`
  (`crates/veyra-net/src/client.rs:1034–1055`) hardcode `"GET", None` —
  the §2.3 GET-only retry bug, confirmed present.
- `fetch_async` enforces `use_cache = use_cache && is_get`
  (client.rs:799), so a non-GET retry never touches the cache even
  with `use_cache=true`.
- `VeyraUrl` exposes `pub path: String` + `pub query: Option<String>`
  (`crates/veyra-core/src/url.rs:21–22`).
- `network.continueWithAuth` arm at
  `crates/veyra-bidi/src/dispatch.rs:4122` (its comment — "the engine
  only knows Basic" — is now stale; fixed in this milestone).
- **Puppeteer 25.16.0 is scheme-agnostic** (`bidi/Page.js:650`
  authenticate; `bidi/HTTPRequest.js:217–245` `#handleAuthentication`,
  once per request, `continueWithAuth` provideCredentials/cancel). So
  Gate 1 IS a real Puppeteer gate for Digest, exactly as it was for
  Basic in M64.
- **TestServer** `crates/veyra-engine-api/tests/server.rs:346`
  `/basic-digest` always 401s with
  `Digest realm="Veyra", nonce="abc123"`; the server is stateless
  (`handle` is a free fn, no shared state) — so a "count the two
  authed attempts" stale test cannot count; the outcome (200 +
  exactly one Auth pause) proves the bounded second fetch instead
  (deviation (e)).
- M64 engine tests in `crates/veyra-engine-api/tests/intercept.rs:236–380`
  (Basic doc / wrong-creds / default / Digest-only-never-retries /
  subresource). M64 Gate 1
  `crates/veyra-bidi/tests/client/puppeteer-network-auth-bidi.mjs`
  (6 steps, in-script fixture server, debug `veyra bidi --port 0`);
  Gate 2 `raw-network-auth-bidi.mjs` (phases A–F, `conn.send`,
  `decideAuth` callback shape).

### 1.3 Dependencies

- crates.io reachable (verified 2026-11-11: `static.crates.io`
  returns 200; `curl -sI
  https://static.crates.io/crates/md-5/md-5-0.10.6.crate` → 200).
  getrandom 0.3.4 was already in the local registry cache; md-5/sha2
  were not. **ONE online `cargo build -p veyra-resource` succeeded**
  (35.54 s); Cargo.lock now has md-5 **0.10.6**, sha2 **0.10.9**,
  getrandom **0.3.4**. Offline `cargo build --offline` verified working
  after. Every gate after that ran `--offline`.

## 2. Design

### 2.1 New module `crates/veyra-resource/src/digest_auth.rs` (24,000 bytes)

- `DigestAlgorithm { Md5, Md5Sess, Sha256, Sha256Sess, Sha512_256,
  Sha512_256Sess }` (+ `parse` case-insensitive, `name`, `is_sess`).
- `DigestChallenge { realm, nonce, opaque, algorithm,
  algorithm_specified, qop: Vec<String>, stale, charset, userhash }`
  — `algorithm_specified` is an addition vs the plan's struct sketch
  (needed to implement the plan's own "echo algorithm iff specified"
  rule; deviation (c)).
- `parse_digest_challenges` — grouping rule: a part whose first
  whitespace-token contains no `=` starts a new challenge; other parts
  are continuations; nonce-less Digest skipped; unknown algorithm
  dropped.
- `digest_auth_header` — `None` on userhash / non-UTF-8 charset /
  auth-int-only qop; HA1/HA2/response formulas per §3.1; nc always
  `00000001`; nc/cnonce emitted only with qop=auth; escapes `"` and
  `\` in quoted values.
- `new_cnonce` — 16 bytes, 32 lowercase hex; getrandom failure →
  zeroed buffer, no panic.
- `request_target` — path + optional `?query`.
- Two API fixes applied during the build: `use digest::Digest` does
  NOT resolve (`digest` is not a direct dep) — use
  `use sha2::Digest as _;`; getrandom 0.3 renamed the free fn — use
  `getrandom::fill(&mut buf)`.
- Exported from `crates/veyra-resource/src/lib.rs`.
- `intercept.rs` refactor: shared helpers `split_challenge_list` +
  `parse_challenge_params` (exact pre-refactor scanner, names
  lowercased, values unquoted/unescaped); `parse_auth_challenges`
  rebuilt on them. 4 pinned `parse_auth_challenges` tests pass
  unchanged; intercept lib tests 10/10.

### 2.2 Client (`crates/veyra-net/src/client.rs`)

Trait method `fetch_raw_with_method_no_cache` (default delegates to
`fetch_raw_with_method`) + HyperClient impl
(`fetch_with_cache(..., use_cache=false, raw=true, ...)`), both placed
right after `fetch_raw_with_method`.

### 2.3 Document site (`crates/veyra-engine-api/src/lib.rs`)

- Helper `retry_navigation_with_auth` (fn at:3041,
  `#[cfg(feature = "network")]`): re-issues the same method+body+URL,
  POST keeps `content-type: application/x-www-form-urlencoded`,
  cache-disabled → `fetch_raw_with_method_no_cache`.
- Auth arm: Digest-first selection (first usable Digest challenge,
  `new_cnonce()` per attempt), fall through to Basic, resume 401
  otherwise; method+body-preserving retry via the helper; bounded
  `stale=true` re-retry (only if the retried 401 carries a Digest
  challenge with `stale=true` AND nonce ≠ used nonce; fresh header,
  one more fetch; no downgrade to Basic; no second driver consult);
  single error path (M64's `record_document_failed_rest` /
  `record_document_failed` + `return Err(...)` verbatim).
- `request_target(&url)` for the Digest `uri` (`url` = `VeyraUrl`
  from `resolve_input`; the retry re-issues to `display`, so the uri
  is display's request-target).

### 2.4 Loader site (`crates/veyra-resource/src/loader.rs`)

Same rules, per subresource entry: helper
`retry_subresource_with_auth` (`&self` method on ResourceLoader),
Digest-first, Basic second, bounded stale re-retry, same network
request id. Import of `digest_auth_header, new_cnonce,
parse_digest_challenges, request_target` from the crate root; M64
comment above the phase-3 auth consult updated to M68.

### 2.5 Dispatch (`crates/veyra-bidi/src/dispatch.rs:4122`)

Stale comment fixed ("the engine only knows Basic" → Digest now
known). No protocol/pump/hook-type change. No new BiDi method —
count stays **38**.

### 2.6 TestServer (`crates/veyra-engine-api/tests/server.rs`)

Independent Digest verifier (own header parser, own response formula;
the hash PRIMITIVE is shared with the engine — same md-5/sha2 crates —
the RFC-vector unit tests break the circularity from the other side).
Routes: `/basic-digest` is now a real MD5 no-qop verifier (same
challenge shape as before: `Digest realm="Veyra", nonce="abc123"`,
200 → `DigestSecret` + `DIGEST-SECRET-MARKER`); `/digest-sha256`
(SHA-256 + qop=auth); `/digest-stale` (stateless: valid for N1 → 401
`stale=true` + N2; valid for N2 → 200); `/digest-mixed` (Basic +
Digest; accepts Digest ONLY, so a 200 proves the preference);
`/digest-js` + `/digest-img` (subresources behind Digest, MD5 no-qop);
`/auth-echo` (Basic-gated HTML echo of method+raw-body for the §2.3
POST test — returns text/html, not JSON, or the navigation fails the
MIME gate); `/page-digest.html` (script + image behind Digest).

### 2.7 Engine integration tests (`crates/veyra-engine-api/tests/intercept.rs`)

- M64 `hook_continue_with_auth_digest_only_never_retries_basic`
  UPDATED by design (deviation (f)): renamed to
  `hook_continue_with_auth_digest_only_resolves_with_digest`, now
  asserts 200 + `DIGEST-SECRET-MARKER` + exactly one Auth pause.
- 6 new tests: Digest wrong-creds → 401, one pause; mixed →
  Digest-only 200; stale → 200, one pause; SHA-256 → 200;
  subresource Digest (script runs + img `naturalWidth` 100, two
  pauses); POST navigation + Basic auth → retried as POST (echo
  contains `method=POST` + `name=Elfan`).
- Loader test `fetch_many_with_hook_auth_digest_only_never_retries_basic`
  likewise renamed to
  `fetch_many_with_hook_auth_digest_only_resolves_with_digest`: the
  canned client gains a `digest_auth` path (ANY `Authorization:
  Digest ...` header unlocks the success response — the cnonce is
  random, so no exact header can be pinned; correctness is proven by
  the real-server engine tests) + `loader_with_digest_auth` helper.

### 2.8 Gate scripts (new)

- Gate 1 `crates/veyra-bidi/tests/client/puppeteer-network-digest-bidi.mjs`:
  own in-script node fixture server, verifies every Digest
  `Authorization` with `node:crypto` md5/sha256, independent of the
  Rust crates. Routes `/digest` (MD5 qop=auth), `/digest-sha256`,
  `/digest-stale`, `/digest-mixed`, `/digest-img` + `/digest-js`,
  `/digest-form` (POST Digest-gated) + `/basic-form` (POST
  Basic-gated). Steps 1–9 per plan §4. Form submits go through
  `page.evaluate(() => form.submit())` (deviation (n)).
- Gate 2 `crates/veyra-bidi/tests/client/raw-network-digest-bidi.mjs`:
  mirrors `raw-network-auth-bidi.mjs` (same harness + a `creds`
  parameter on `setDecideAuth` for the wrong-creds phase). Phases
  A–F: Digest field-for-field, SHA-256, stale (exactly one driver
  decision + exactly 3 hits), mixed (both challenges in order),
  wrong-creds → 401, `default` → 401 no retry.

### 2.9 The actor fix (the milestone's real find — §5 (g)–(i))

Found by Gate 1 step 9a, in three layers. The Digest engine code was
correct throughout — every layer was an actor-side event-flow gap for
engine-side navigations (same class as M66's finding (h) and M67's
anchor-navigation find):

1. **The interception hook lived only in `navigate_on_tab_with`**
   (`crates/veyra-devtools/src/actor.rs:2485`, cleared at :2569). A
   form submit drained from an evaluate — or an anchor click from a
   mouse dispatch, Enter from a key dispatch — ran with NO hook at
   all: the POST fetched directly and the 401 loaded as the document.
   Fix: the install extracted into `install_interception_hook`
   (helper, `NEXT_INTERCEPT` moved to module scope) and wrapped
   around every actor entry point whose engine call can drain a
   navigation: `Evaluate`, `CallFunctionOn`, `DispatchMouseEvent`,
   `DispatchTouchEvent`, `DispatchKeyEvent` (plus the unchanged
   navigate path). No engine/CDP/`protocol.rs`/pump change.
2. **RWS ordering.** With only the interception hook installed, the
   blocked `authRequired` arrived BEFORE `beforeRequestSent` (raw
   probe: authRequired 0.61 s, BRS 0.66 s) — the document's
   `requestWillBeSent` fires as a milestone only while a navigation
   hook is live (`navigate_network_impl`'s `live` flag), and during
   an evaluate it was drained late by the arm's post-call
   `broadcast_network_events`. Puppeteer drops an `authRequired` for
   a request it has never seen, so the decision never came and the
   engine waited forever (Gate 1 hung ~220 s). Fix: a second helper,
   `install_network_live_hook`, installs a NETWORK-ONLY live hook
   (forwards `Started`, `DocumentNetwork`, `NetworkEvents`) in the
   same five arms, only when interception is armed for the target.
   `DomContentLoaded` stays with the arm's post-call burst (M57), or
   the driver would see it twice.
3. **`NavigationStarted` ordering.** With (2) fixed, Gate 1 step 9a
   failed differently: `navResp` was null. Puppeteer builds the
   `Navigation` the response attaches to from
   `NavigationStarted`, which still arrived post-evaluate (the arm's
   burst) while the network events streamed live. Fix: the live hook
   also forwards `Started`, and the arms skip their own
   `broadcast_navigation_started` when the live hook was installed
   (`live_hooked` bool). When interception is NOT armed, nothing
   changes: no hooks installed, the M57 post-call burst runs exactly
   as before.

## 3. Gate results

### Gate 0

| Suite | Result |
|---|---|
| `digest_auth` unit (new, `veyra-resource`) | **15/15** (RFC 7616 §3.9.1 MD5 + SHA-256 whole-header byte-for-byte; RFC 2617 §3.5; `-sess` vs Python hashlib; no-qop formula; unsupported-cases None; parse: Basic+Digest in order, quoted comma in realm, nonce-less skipped, stale + qop pick-auth, unknown algorithm dropped, two Digest challenges in order; `request_target`; `new_cnonce` 32 lowercase hex + distinct; escaping) |
| `veyra-resource` lib | **72/72** (was 57, +15) |
| `veyra-net` lib | **28/28** |
| `veyra-js` lib | **125/125** |
| `veyra-bidi` lib | **64/64** |
| `veyra-engine-api` full (`-p`, lib + integration + doc) | **251/251** (was 245, +6 — exactly the new intercept tests) |
| `veyra-core` lib | **14/14** |
| `veyra-engine-api` intercept integration | **18/18** (was 12, +6) |
| `veyra-devtools` lib | **5/5** |

### Gate 1 — `puppeteer-network-digest-bidi.mjs`

**ALL STEPS OK, 41 assertions** (9 steps, `~/workspace/m68-logs/gate1.log`).
Steps 1–4 mirror M64 (control 401 / authenticate 200 + one request
event / wrong creds 401 / authenticate(null) 401 single fetch);
step 5 SHA-256 → 200; step 6 stale → 200 with exactly 3 hits;
step 7 mixed → 200 (Digest preferred); step 8 subresources → script
runs + img loads (2 hits each); step 9 POST forms behind Digest and
Basic → 200 echo pages with `method=POST` + `name=Elfan` (2 hits each).

### Gate 2 — `raw-network-digest-bidi.mjs`

**ALL STEPS OK, 67 OK lines** (`~/workspace/m68-logs/gate2.log`).
Phases A–F: A Digest field-for-field (blocked, intercepts
`["intercept-1"]`, challenges `[{Digest, Veyra}]`, one BRS, one
responseStarted 200); B SHA-256 → 200; C stale → 200 with exactly
ONE `authRequired` + exactly 3 hits; D mixed → both challenges in
order, 200; E wrong creds → 401; F `default` → 401, no retry fetch.

### Gate 3 — `~/workspace/m68-logs/run-gate3.sh`

**22/23 PASS** (`~/workspace/m68-logs/gate3.log`). 6 CDP input scripts
+ 15 BiDi M59–M66 scripts + both new M68 scripts pass, unmodified
except the M68 additions. The single failure is
`bidi/raw-network-auth-bidi.mjs` (M64, frozen): its Phase B pins the
old Tier 2 behavior — `/basic-digest` hits 2 vs the pinned 1 (the
other 77 assertions in that script pass; phases C/D/F fail only on
the cumulative hits counter carrying the +1). By design, not a
regression — see §5 (f); the parent adjudicates the frozen script.

### Regressions

- Runner (`run-regressions.sh`, 71 scripts — the new
  `puppeteer-network-digest-bidi.mjs` auto-picked up by the glob):
  **70/71** (`~/workspace/m68-logs/regressions.log`). Only failure
  `playwright-wikipedia.mjs` (goto timeout 10 s — proven
  environmental: release 30 s copy
  `{"ok":true,"ms":4589,"title":"Internet - Wikipedia"}`, copy
  diff-verified to only the four `10_000`→`30_000` sites and deleted
  after; `~/workspace/m68-logs/reg-wikipedia-30s.log`).
- Raw (`run-raw.sh`, 9 scripts — `raw-network-digest-bidi.mjs`
  added): **8/9** (`~/workspace/m68-logs/regressions-raw.log`). Only
  failure `raw-network-auth-bidi.mjs` (the M64 Phase B pin, §5 (f)).
  The new `raw-network-digest-bidi.mjs` PASSES.
- **Effective: 79/80** (71/71 runner + 8/9 raw).

## 4. Battery

Full driver run `~/workspace/m68-logs/run-battery.sh` (exit 0, ALL DONE
11:46:15 WIB; `~/workspace/m68-logs/battery.log`,
`battery-progress.txt`). **Note:** the first battery attempt was cut
off by a runtime restart mid-default-phase (log ended mid-suite at
`test262_modules.rs`; no `default exit=` line; no orphaned processes
left). The driver was re-run clean from scratch; all numbers below
are from the second, complete run.

| Phase | Result | vs M67 |
|---|---|---|
| default | **1188/0** | 1167 → +21 |
| real-text | **1208/0** | 1187 → +21 |
| no-default (workspace) | **1188/0** | 1167 → +21 |
| stub (`veyra-js` no-default) | **45/0** | unchanged |
| paint | **38/0** | unchanged |
| bidi | **85/0** | unchanged |
| devtools | **106/0** | unchanged |
| true-no-default (`-p veyra-engine-api`, exit 101 expected) | **70 passed / 47 failed** | identical |
| fuzz (2000 iters, seed 42) | **2000/2000, 0 panics**, slowest 11,824 µs | unchanged |
| M11 style hash | ✓ (`m11_style_hashes_unchanged` 1 passed) | unchanged |
| M11 geometry hash | ✓ (`m11_geometry_hashes_unchanged` 1 passed) | unchanged |

The +21 is exact and accounted for: +15 `digest_auth` unit tests in
`veyra-resource` and +6 new intercept integration tests in
`veyra-engine-api` — both already in Gate 0. True-no-default failure
set normalized-diffed against M67's
(`~/workspace/m67-logs-v/battery-true-nodefault.log`): **identical
47/47** (`~/workspace/m68-logs/true-nodefault-failures.txt`).

## 5. Deviations

- (a) Plan §2.8 password casing: `"Circle Of Life"` → `"Circle of
  Life"` for §3.9.1 (RFC text); unit tests use the correct casing per
  RFC.
- (b) Plan "Quote all string values" corrected per RFC 7616 §3.5:
  qop / nc / algorithm are UNQUOTED; the rest quoted. Field order
  matches the RFC examples exactly.
- (c) `DigestChallenge.algorithm_specified` field added (needed for
  the plan's own "echo algorithm iff specified" rule).
- (d) RFC 7616 §3.9.2 (SHA-512-256 + userhash) vector NOT reproduced
  (4 variants tried, hashlib verified correct) — not pinned anywhere.
- (e) Stale-test server-counting replaced by outcome proof: the
  TestServer is stateless by design, so the 200 + exactly-one-Auth-pause
  assertion proves the bounded second fetch instead of a hit count.
- (f) **M64 Digest-only expectations flip by design.** The M64 engine
  test and loader test are renamed to `..._resolves_with_digest`
  (asserting 200 now). The M64 raw Gate 2 script
  `raw-network-auth-bidi.mjs` is FROZEN — not modified — so its Phase
  B (`B-hits-no-retry`, `/basic-digest` hits 1) now fails, and phases
  C/D/F fail only on the cumulative hits counter. The M64 Puppeteer
  script still passes (no step navigates `/basic-digest`). The parent
  adjudicates whether the frozen script's expectation is updated.
- (g) **THE find — the interception hook lived only in
  `navigate_on_tab_with`.** Engine-side navigations (evaluate-drained
  form submit, mouse/touch/key-drained navigations) ran with no hook:
  no interception, no auth retry. Fixed by extracting
  `install_interception_hook` and wrapping the five actor entry
  points (evaluate / callFunctionOn / mouse / touch / key). No engine,
  CDP, protocol, or pump change.
- (h) **RWS ordering.** During an evaluate, the blocked
  `authRequired` arrived before `beforeRequestSent` (no live
  milestone hook), so Puppeteer dropped it and the engine waited
  forever (Gate 1 hung ~220 s in the first run). Fixed by
  `install_network_live_hook` (network events only, armed-only) in
  the same five arms.
- (i) **`NavigationStarted` ordering.** With (h) fixed, Puppeteer's
  `waitForNavigation` resolved null — `NavigationStarted` still
  arrived post-evaluate while the network events streamed live.
  Fixed by forwarding `Started` in the live hook and skipping the
  arms' duplicate `broadcast_navigation_started` when the live hook
  was installed (`live_hooked`). `DomContentLoaded` still comes only
  from the post-call burst. When interception is not armed, the arms
  behave exactly as before (no hooks, M57 burst).
- (j) Loader splice anchor bug (process note, no code impact): two
  splice scripts failed before writing because the end anchor
  asserted `lines[end+1] == "))"` where `end` is the 0-indexed
  string line — but in loader.rs the string and `.to_string(),`
  sit on separate lines (unlike lib.rs, where they share one line).
  Correct splice: start index 888 (line 889), end index 939
  (line 940).
- (k) `dispatch.rs:4122` stale comment fixed ("the engine only knows
  Basic" → Digest now known).
- (l) CannedClient `digest_auth` path: ANY `Authorization: Digest
  ...` header unlocks the success response (random cnonce — no exact
  header can be pinned); the header's correctness is proven by the
  real-server engine tests, not the canned path.
- (m) Pre-existing `veyra-net` warning, untouched: unused import
  `std::collections::HashMap` at `client.rs:13` under
  `--no-default-features` (HashMap is used only inside
  `#[cfg(feature = "network")]` regions). Not from M68.
- (n) Gate 1 step 9 submits via `page.evaluate(() =>
  form.submit())`, not `page.click()` — deliberate: the submit path
  is what's under test, and `form.submit()` queues the navigation
  directly without a submit event (M66).

## 6. Follow-ups

- **M64 frozen script adjudication** (§5 (f)): `raw-network-auth-bidi.mjs`
  Phase B pins Tier 2 behavior that M68 intentionally changes. Either
  the script's expectation is updated (hits 2, responseStarted 200)
  or the failure stands as the documented flip. Parent's call.
- **CDP-side evaluate-triggered interception is ungated.** The actor
  fix is shared by CDP and BiDi, but no CDP gate exercises an
  evaluate-triggered pause (e.g. Playwright `page.route()` +
  `page.evaluate(() => form.submit())`). Worth a CDP gate script.
- **M68 Tier 2 (unchanged from the plan):** `qop=auth-int`-only →
  resume 401; `userhash=true` → resume 401; `charset` other than
  UTF-8 → resume 401; unknown `algorithm` → no Digest attempt (fall
  through to Basic/401); `domain` ignored; `Authentication-Info` /
  `nextnonce` ignored; no preemptive auth; `nc` stays `00000001`
  (the stale re-retry reuses it with a fresh cnonce against a fresh
  nonce — RFC-legal); 407/proxy out of scope; CDP Digest pauses
  resume 401 (no credentials surface).
- **M65 carried list (unchanged):** redirect-after-POST method
  conversion (301/302/303 → GET, 307/308 preserve);
  CDP `Network.getRequestPostData`; non-string fetch bodies
  (`FormData`/`Blob`/`ArrayBuffer`/`URLSearchParams`); PUT/PATCH/DELETE.
- The `request_methods` map / `bodySize` for evaluate-triggered
  navigations now carries the real POST body size (probe: BRS
  `bodySize: 10` for `name=Elfan`) — the live-hook fix closed that
  ordering gap too.
- The live-hook install is armed-only; unarmed evaluates keep the M57
  post-call burst byte-identically. If a future milestone installs
  the navigation hook unconditionally during evaluate, the
  `live_hooked` skip logic already handles the `NavigationStarted`
  dedup — but `DomContentLoaded` would need the same treatment.

## 7. Parent verification (parent's section)

Verified independently by the parent, 2026-11-11 ~19:10 WIB. All
numbers below are the parent's own runs, on an idle VM, sequential,
`--offline`, after a fresh debug + release build (both exit 0).

### 7.1 Gates (parent runs)

- **Gate 0 — all match the builder exactly:** `veyra-resource` lib
  **72/72** (+15 `digest_auth`), `veyra-net` **28/28**, `veyra-js`
  **125/125**, `veyra-bidi` **64/64**, `veyra-core` **14/14**,
  `veyra-devtools` **5/5**, `veyra-engine-api` full **251/251** (+6),
  intercept integration **18/18** (+6). Logs in
  `~/workspace/m68-logs-v/gate0-*.log`.
- **Gate 1** `puppeteer-network-digest-bidi.mjs` — **ALL STEPS OK, 41
  assertions** (`gate1.log`, 41 ` OK` lines).
- **Gate 2** `raw-network-digest-bidi.mjs` — **ALL STEPS OK, 67 OK
  lines** (`gate2.log`).
- **Gate 3** — first parent run **20/21**: the only failure was the
  frozen M64 `raw-network-auth-bidi.mjs` (see §7.3). After the
  adjudicated update, re-run with the builder's script list
  (6 CDP + 15 BiDi M59–M66 + 2 new M68): **23/23 PASS**
  (`gate3b.log`).

### 7.2 Regressions + battery (parent runs)

- **Regressions: 71/71 runner + 9/9 raw = 80/80, fully green.**
  Wikipedia passed in the parent run (no flake this time). Note:
  the parent's first `run-raw.sh` copy was the M67 list (8 scripts);
  the builder's list adds `raw-network-digest-bidi.mjs` — the
  parent re-ran with the corrected list, 9/9.
- **Battery (parent, exit 0, ALL DONE 19:09:03 WIB):** default
  **1188/0**, real-text **1208/0**, no-default **1188/0**, stub
  **45/0**, paint **38/0**, bidi **85/0**, devtools **106/0**;
  true-no-default **70 passed / 47 failed** (exit 101, expected);
  M11 style ✓ + geometry ✓; fuzz **2000/2000, 0 panics** (slowest
  10,995 µs). The +21 is exact (+15 resource +6 engine-api). The
  true-no-default failure set, normalized-diffed against M67's,
  is **identical 47/47** (`true-nodefault-failures.txt`).

### 7.3 Adjudication — the frozen M64 raw script (parent's call)

The first parent Gate 3 run failed `raw-network-auth-bidi.mjs`
with exactly **5 failures, all cumulative `/basic-digest` hit
counters** (`B-hits-no-retry`, `C-default-hits-no-retry`,
`C-cancel-hits-no-retry`, `D-hits`, `F-hits` — each expected `1`,
got `2`). Every other assertion in the script passed (77/82),
including Phase B's `B-response-started-401` and
`B-response-completed-401`. The parent read the script (Phase B,
lines 259–277) and the failure log before deciding:

- Phase B pins the M64 Tier 2: "Digest-only → provideCredentials
  resumes with the 401 (Tier 2, pinned — no retry fetch)".
- The +1 is the precise, minimal signature of M68's intentional
  change: the engine now retries with a Digest header. The M64
  fixture server **always 401s** (it never verifies Digest), so
  the retried response is a 401 too — that is why the event
  assertions still pass and only the hit count moved. The `/basic`
  counts are unchanged throughout (2/3/4/6/8), so nothing else
  re-fetches.
- **Correction to the eval's §6 suggestion:** it says the update
  is "(hits 2, responseStarted 200)" — that is wrong for the M64
  fixture. `responseStarted` stays 401 there; only the hit count
  moved. The parent's update is hits-only.
- **Decision:** the parent updated the frozen script minimally —
  the 5 hit expectations (`/basic-digest: 1` → `2`) and the Phase B
  comment (now records that M68 closed the Tier 2). The M64
  Puppeteer script still passes unmodified. Gate 3 re-run after
  the update: **23/23**. The old expectation is retired, not
  weakened: the behavior it pinned (no Digest retry) is exactly
  what M68 was built to change, and the new behavior is proven
  green by M68's own Gate 1/2 + engine tests.

### 7.4 Code reads (parent)

- **`digest_auth.rs` (646 lines) — read in full.** The formulas
  match RFC 7616 §3.4.1/§3.4.2 exactly (HA1, `-sess` re-hash,
  HA2, qop response, no-qop response); quoting matches §3.5
  (username/realm/uri/nonce/cnonce/response/opaque quoted,
  algorithm/qop/nc bare); `nc`/`cnonce` only with qop; escaping
  is backslash-first. The parser's grouping rule handles the
  comma ambiguity as documented; nonce-less challenges are
  skipped, unknown algorithms dropped. `request_target` is path
  + optional `?query`, never the full URL.
- **RFC vectors — independently re-verified by the parent with
  Python `hashlib`** (not taken from the plan or the builder):
  §3.9.1 MD5 `8ca523f5…` and SHA-256 `753927fa…` reproduce only
  with password `"Circle of Life"`; MD5-sess `e783283f…` and
  SHA-256-sess `2fd51b3a…` reproduce; no-qop MD5 `7b2cc3b3…`
  reproduces; RFC 2617 §3.5 `6629fae4…` reproduces with
  `"Circle Of Life"`.
- **Plan corrections (owned by the parent):** (a) the plan's §2.8
  password `"Circle Of Life"` was miscased for §3.9.1 — the RFC
  text is self-inconsistent (§3.4.2 says "Circle Of Life",
  §3.9.1 says "Circle of Life") and only the lowercase-"of"
  spelling validates the §3.9.1 vectors; the builder caught it
  and the parent confirmed it. (b) The plan's "quote all string
  values" was over-broad — RFC 7616 §3.5 forbids quoting qop/nc
  and the §3.9.1 examples send `algorithm` as a bare token.
- **Document arm (`lib.rs:3479–3590`) — read.** Digest-first
  (first usable challenge wins, in order), Basic fallback, resume
  401 otherwise; the retry re-issues the real method + body
  under the same loader id via `retry_navigation_with_auth`
  (POST keeps its urlencoded content-type; cache-disabled uses
  the new `fetch_raw_with_method_no_cache`, whose real impl
  passes `use_cache=false`); the stale re-retry fires only on a
  retried 401 carrying `stale=true` with a nonce ≠ the used one,
  one fresh header, one more fetch, no downgrade to Basic.
  `used_nonce` is `Some` only when Digest was used, so the stale
  block cannot fire on the Basic path.
- **Loader arm (`loader.rs:866–1030`) — structure confirmed by
  grep:** same Digest-first selection, same `used_nonce` +
  stale shape as the document arm. Gate 1 step 8 (subresources
  behind Digest) passing is the end-to-end proof.
- **Actor fix (`actor.rs:1779–2250`, `2494–2670`) — read.** This
  was the milestone's real find and it was NOT in the plan.
  `install_interception_hook` mirrors the navigate-path hook
  (same three phases, same fail-open); `install_network_live_hook`
  forwards `Started` + `DocumentNetwork` + `NetworkEvents` only,
  armed-only, and drops DCL so the arm's post-call burst still
  sends it once; all five arms (evaluate / callFunctionOn /
  mouse / touch / key) install both hooks, clear both on return,
  and skip their own `broadcast_navigation_started` when
  `live_hooked`. The parent's Gate 3 run (CDP input scripts +
  Playwright click/keyboard/touch + form script, all PASS) is
  the empirical check that no event is double-sent or lost.
  The fix is shared by CDP and BiDi, but no CDP gate exercises
  an evaluate-triggered pause — the builder's §6 follow-up
  stands, and the parent agrees it is worth a CDP gate script.
- **`dispatch.rs:4122`** — stale comment fixed; no protocol,
  pump, or hook-type change. BiDi method count stays **38**.

### 7.5 Findings

1. **The plan was wrong twice; the builder was right twice**
   (password casing, quoting). Both corrections are verified
   against the RFC text, not asserted. The M68 plan's §2.8
   should not be quoted as a source for either value.
2. **§3.9.2 (SHA-512-256 + userhash) not reproduced** — accepted.
   The builder tried 4 variants with a verified-correct hashlib;
   the vector is not pinned anywhere and userhash stays Tier 2.
3. **Stale is proven by outcome, not hit count, in the Rust
   tests** (the TestServer is stateless by design) — accepted:
   200 + exactly one Auth pause proves the bounded second fetch,
   and Gate 2 Phase C pins the hit count independently (exactly
   3 hits on the node server).
4. **M64 engine/loader test renames are by design** (the old
   names pinned the Tier 2 M68 closes). The M64 Puppeteer script
   passes unmodified.
5. **No new BiDi method** — count stays 38. Digest is answered
   inside the existing `continueWithAuth` flow.

### 7.6 Verdict

**M68 DONE.** `page.authenticate({username, password})` resolves
a Digest-auth navigation to 200 through Puppeteer/BiDi — MD5 +
SHA-256, qop=auth and no-qop, document + subresource, bounded
`stale=true` re-retry — with the M64 Basic path, the M62 cache
flag, and the M66 form POST path all still green in the parent's
runs. The M64 Tier 2 it closes is retired in the frozen script
with the reason recorded in §7.3, not silently dropped.
