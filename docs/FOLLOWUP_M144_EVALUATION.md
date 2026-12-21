# M144 — CORS Tier 2 follow-up bundle — Evaluation

## §0. Scope and order

M144 is the six-item follow-up bundle to M142 (CORS Tier 2 for the
module loader), ordered by El on 2026-11-25 19:21–19:22 WIB
("selesaikan gap CORS Tier 2 dulu" + "Dan follow up cors 2"):
M143 first (the Tier 2 gap, the 16th worker gate check), then this
bundle. Plan: `docs/M144_PLAN.md` (parent-written, read in full
before any work). Builder: one subagent (this session), brevity
guard in force (all long output to `~/workspace/m144-logs/`, one
concise report-back).

Work order (plan §1): **(6) first, then (1), (5), (4), then (2)+(3)
together** (items 2 and 3 share the `fetch_async` redirect loop).
Gates: cross-origin-modules 16→**19** on BiDi / **18** on CDP
(corrected — item 1 gets NO gate check, §5.1; item 4's check 20 is
BiDi-only, §5.4), cors-fetch 8→10. Negctl with the preserved M141
binary (`~/workspace/m142-logs/negctl-bin/veyra-debug`); the M144
binary is preserved first and restored byte-identical after
(M142/M143 swap-restore pattern).

**Honesty note on eval timing (M112 precedent):** the fixed-tree
gate runs for items 6/5/4 happened BEFORE this eval was written
(the builder worked item by item, gates first per item). What is
written BEFORE the negctl run — and therefore not fitted to any
observed negctl failure — is the negctl expectation in §6.1 below.
The fixed-tree tallies in §6 are the builder's own runs, for the
parent to verify independently.

## §1. Design (per item)

### Item 6 — gate pin: the anonymous entry fetch sends `Origin`
Gate-only, no engine change. The x-origin fixture records the
`Origin` header seen on `/entry13.js` (`observedEntry13Origin`,
null = never fetched / no `Origin`) and exposes
`GET /__observed-entry13-origin`; the gate reads it node-side after
the entries page loads and asserts it EQUALS the main origin.
→ check **17**. Pins the M142 same-origin-vs-omit distinction
(anonymous → `same-origin`, NOT omit) at the gate level.
Fails on the M141 binary by design (no `Origin` insertion pre-M142).

### Item 1 — entry both-bad error order
When a module ENTRY fails BOTH the CORS check and the MIME check,
which error does the loader record? The import path (`lib.rs:1747`
Err arm) re-checks CORS when `err.http_response` is `Some` and
replaces the JS-surface error; the batch-1 Err arm (`lib.rs:6708`)
discarded the error. Audit found NO protocol-visible observable
for which error was recorded: `fetch_many_logged` records Err via
`record_failed_resource` → with `http_response` →
`record_response_chain` (plain 200 response events, no `fetchError`
/ error text); `record_fetch` with error_text + response → response
chain only; no Log entries for resource errors; no `error`-event
dispatch on failed script loads (M99 §5 open follow-up);
`resource_errors` is engine-side only. Both outcomes are identical
on the wire (entry never runs, one 200 response). **Decision:
engine fix + engine tests only — NO gate check** (§5.1).
Fix: new `ResourceLoader::replace_error_reason(url, reason)`
(`loader.rs`, next to `record_cors_failure`; replaces the MOST
RECENT entry for the URL, no stats change, no-op when absent);
the batch-1 Err arm (js-gated `if let (Some(mode), Some(resp))`)
calls `cors_check_module_fetch(&req.referrer, mode,
&resp.redirects, &resp.final_url, &resp.headers)` and replaces the
reason on CORS failure; on CORS pass the original error stands.
Classic scripts are never checked; response-less failures are
untouched. The loader is `reset()` per load and the engine syncs
loader errors into `resource_errors` AFTER the batch loops, so the
replaced reason is what `resource_errors()` reports.
Test: `module_entry_both_bad_reports_cors_error`
(`crates/veyra-engine-api/tests/modules.rs`) — two TestServer
instances (two origins); cross-origin entry `/mod-wrong-mime.js` =
200 `text/html`, no ACAO (TestServer never sends ACAO); asserts
exactly 1 error for the URL, reason contains "CORS check failed",
`http_response` is Some; page still renders 'classic'.

### Item 5 — inline-module mode-map key collision
`modes: RefCell<HashMap<String, CredentialsMode>>`
(`veyra-js/src/loader.rs:200`) keyed by absolute URL;
`record_mode` (`:219`), `mode_for_referrer` (`:232`). Inline
modules key by document URL — two inline modules with different
`crossorigin` collide, last wins. **Fix: key the map by MODULE
IDENTITY** — Boa 0.22 `Module` is `Hash`+`Eq` by GC-pointer
identity (`Gc::ptr_eq`, `std::ptr::hash`,
`boa_engine-0.22.0/src/module/mod.rs:755-764`). Changes:
`modes: RefCell<HashMap<Module, CredentialsMode>>` + doc comment;
`record_mode(&self, module: &Module, mode)`; `mode_for_referrer`
looks up `modes.get(module)` directly (no path string);
`load_imported_module` records `(&module, mode)` after parse; new
`eval_module_with_mode` / `eval_module_cached_with_mode` in
`runtime.rs` (record right after parse, before `run_module`;
`eval_module`/`eval_module_cached` delegate with `None`); stubs
added for both in the non-js impl block; `record_module_mode`
REMOVED (js + stub variants); the executor passes
`entry.credentials_mode` into the eval calls instead of recording
beforehand. **Side-effect behavior change (spec-correct): a
duplicate external entry keeps the FIRST fetch's mode** (the cached
module is never re-recorded); M142 re-recorded the second entry's
mode. Holding a `Module` key pins that module until the
per-document loader drops (noted in the field doc).
Test: `inline_modules_with_different_modes_do_not_collide`
(`veyra-js/src/executor.rs` tests) — two inline modules,
`anonymous` vs `use-credentials`; the first only DEFINES its
import (a static import would run during its own entry's
evaluation right after its own recording and the sequential
executor would mask the collision — a defer classic script calls
it after BOTH entries recorded); each imports a DIFFERENT URL
(the parse cache dedupes by URL); the hook records (url, mode);
asserts `[(b.js, Include), (a.js, SameOrigin)]` +
`window.__b`/`__a` via `eval_awaited`.
Gate check **19** (both drivers): new page5 `/inline19` — A
anonymous defines `__import19a` importing `/echo-noacac.js`; B
use-credentials dynamically imports `/echo-acac.js` (must load)
and `/echo-noacac.js?b=1` (must CORS-fail; query differs so no
cache dedup); defer classic script triggers A's import; poll for
`__e19a` + `__e19b.allow/deny`.

### Item 4 — M68 auth retry carries the module credentials mode
`retry_subresource_with_auth` (`veyra-resource/src/loader.rs:568`)
called plain `fetch_raw_with_headers[_no_cache]` (no credentials).
Both call sites (`:1041` auth consult, `:1088` Digest `stale=true`
re-retry) go through it. Fix: the function gains `credentials:
Option<FetchCredentials>` and calls
`fetch_raw_with_method[_no_cache](ctx, url, "GET",
&[("authorization", auth)], None, credentials)`; both call sites
pass `req.module_credentials.map(|mode| FetchCredentials { mode,
origin: req.referrer.clone() })` (the same construction as phase-1
`fr.credentials` in `fetch_many_with_hook`, `loader.rs:646`).
`None` (non-module requests) keeps today's behavior. The trait
defaults (`client.rs:471-520`) ignore credentials; the real client
implements the full combination (`fetch_raw_with_method[_no_cache]`
→ `fetch_with_cache(..., credentials)` → `fetch_async`), verified
by reading the real impl — the retry's mode is honored end to end.
The Digest `stale=true` re-retry shares the same function, so one
fix covers both call sites.
Test: `fetch_many_with_hook_auth_retry_carries_module_credentials`
(`veyra-resource/src/loader.rs` tests) — `CannedClient` gains a
`credentials_seen: Arc<Mutex<Vec<Option<FetchCredentials>>>>`
field (all 3 constructors) recorded in its
`fetch_raw_with_method` override, plus a
`loader_with_auth_credentials` helper; the test asserts the retry
carries `Some(FetchCredentials{mode: Include, origin:
"http://example.com/page.html"})`. See §3.4 for the batch-path
finding that shaped this test (it asserts ONLY the retry).
Gate check **20** (BiDi-only, §5.4): x-origin `/auth-entry.js`
401 Basic → 200 echo-Origin + ACAC, records `Origin` ONLY on the
retried (Authorization-carrying) request; the driver calls
`page.authenticate({username: 'user', password: 'pass'})` before
navigating to `/auth20` (a `use-credentials` entry); asserts the
entry loads (`__e20 === 'e20-auth-ok'`) AND the observed retried
`Origin` equals the main origin. `page.authenticate(null)` disarms
afterwards so check 16 runs exactly as before.

### Item 2 — `Origin` on the redirect-back hop (CORRECTED — §2.1)
The plan's premise ("post-cross-origin-hop `Origin: null`") is
WRONG — the live Fetch Standard has no such rule (§2.1). The real
gap: Veyra's M142 code inserted `Origin` only when the hop itself
was cross-origin, so a redirect BACK to the document origin sent
NO `Origin`. **Correct fix: condition the insertion on the sticky
`tainted` flag** (evaluated for the current hop BEFORE insertion,
same loop) instead of only the current hop being cross-origin —
`if tainted && !req.headers().contains_key("origin")` in
`fetch_async` (`veyra-net/src/client.rs`). No `null` anywhere.
Same-origin-only chains unchanged (tainted stays false → no
`Origin` — spec-correct for GET/HEAD; the untainted non-GET/HEAD
case is the M138 §5.3 follow-up, still open).
Tests (`veyra-net --lib client::tests::net_tests`, CookieServer
harness gained `/echo-origin`, `/redirect-chain`,
`/redirect-back` routes + an `Origin` extraction):
`fetch_origin_sent_on_redirect_back_hop` (chain A
/redirect-chain → B /redirect-back → A /echo-origin; asserts the
final hop carried `Origin == http://127.0.0.1:{a.port}`) and
`fetch_origin_absent_on_same_origin_only_chain` (control).
Gate check **9** (both drivers, cors-fetch gates): a dynamic
import whose chain is X `/hop-a.js` → X `/hop-b.js` → main
`/echo-origin.js`; the main target records the `Origin` its fetch
carried and echoes ACAO (the import is cors-tainted by the first
hop, so the final response needs ACAO to pass the module CORS
check — M142 sticky taint); the gate asserts the module loads
(`m.v === 'rb-ok'`) AND the node-side observed `Origin` equals
the main origin. Driven by `import()`, NOT `fetch()`: `fetch()`
carries its own `Origin` in the extra headers, re-sent on every
hop, so a page fetch would pass on the old tree too (§5.5). The
302s carry ACAO `*` (the module CORS check runs on EVERY tainted
hop, M142 §2.5 — §5.6).

### Item 3 — Fetch §4.5 steps 9–10 credentialed-redirect block
(CONFIRMED verbatim from the live spec, §2.2.) In the
`fetch_async` redirect branch, BEFORE `resolve_redirect` for the
raw-string check: `location_includes_credentials(raw)` (new, in
`veyra-net/src/redirect.rs` — authority after `://` or leading
`//`, userinfo = part before the LAST `@`, counts iff username or
password non-empty; `"user"`, `":pass"`, `"user:pass"` yes; `""`,
`":"` no; no authority → no). Block iff `credentials.is_some()`
(the proxy for mode "`cors`" — a `fetch()`/XHR/module request;
navigation/subresources pass `None` and are never blocked,
`tainted` being always false there) AND includes-credentials AND
(`tainted` OR the resolved target is not same-origin with the
request origin). New `NetError::CredentialedRedirect { location }`
(`client.rs`, + `Display` + `net_error_text` arm → Chrome's
`net::ERR_FAILED`, + `net_reason` arm in the loader →
`"CredentialedRedirect"`); the JS layer surfaces it as a
`TypeError` (the hook's `Err(String)` → `JsNativeError::typ()`).
§4.5 step 13 (Authorization strip) stays a separate follow-up.
Known limitation: the `credentials.is_some()` proxy over-blocks a
`fetch()` with `init.mode: "no-cors"` (spec: no-cors + credentialed
redirect is allowed); gates use default cors mode (§5.3).
Tests (`client::tests::net_tests`, harness gained
`/redirect-to-credentialed` and
`/redirect-to-credentialed-same`):
`fetch_credentialed_redirect_cross_origin_target_is_blocked`
(step 9 — expects `NetError::CredentialedRedirect`),
`fetch_credentialed_redirect_without_channel_follows` (control —
`None` follows, userinfo stripped),
`fetch_credentialed_redirect_same_origin_target_follows` (control —
step 9 does not block a same-origin target on an untainted fetch).
Gate check **10** (both drivers, cors-fetch gates): `fetch()` to X
`/redirect-cred`, which 302s to
`http://user:pass@<main>/cred-target` — the step-10 shape (the
target IS the main origin, so only the sticky taint blocks it);
asserts rejection with `TypeError` whose message contains
`CredentialedRedirect` (the loader's short reason code, §5.7).

## §2. Live-spec answers (items 2+3 — read BEFORE any engine code)

Fetch Standard crawled 2026-11-26 00:51 UTC (page ID
803753665642776268, 8418 lines); URL Standard crawled 01:11 UTC
(page ID 2626706363929589374). The builder read the live text
first, per the hard rule; the plan's item-2 premise did not
survive it.

### §2.1 Item 2 — the plan premise is WRONG (corrected on the record)

There is NO post-cross-origin-hop `Origin: null` rule in the
current Fetch Standard:

- `find "set request's origin to"` → exactly ONE match in the
  whole spec: L7108, "Set *request*'s origin to '`client`'"
  (`Request` constructor step 13.4, service-worker request
  rewriting).
- `find "opaque origin"` → one match: `data:` URL documents
  (L3870).
- The `null` values in the append-`Origin` algorithm (§3.2,
  L2893/L2902/L2907) live ONLY inside step 4 — the non-`cors`,
  non-GET/HEAD branch (referrer-policy cases) — never on
  redirects.

**The correct live rule (opposite direction): §3.2 step 3 — "If
*request*'s response tainting is '`cors`' or *request*'s mode is
either '`websocket`' or '`webtransport`', then append (``Origin``,
*serializedOrigin*) to *request*'s header list"** — the request's
origin, serialized, never nulled by redirects — on EVERY hop once
tainted, including redirect-back. Tainting is sticky per §4.1
step 12 (L3840–3913: the first statement requires tainting
"`basic`", the Otherwise branch sets tainting "`cors`"); §4.5
step 22 (L4642) re-runs main fetch per hop: "This has to invoke
main fetch to get *request*'s response tainting correct"; §4.6
step 12 (L4756) appends the `Origin` header per hop. Veyra's
real gap was the redirect-back hop sending NO `Origin` (M142 code
inserted only when the hop itself was cross-origin). The fix in
§1 (item 2) implements the live rule. No `null` implementation
exists anywhere in this milestone.

### §2.2 Item 3 — CONFIRMED verbatim from the live spec

§4.5 step 9 (L4586–4587): "If *request*'s mode is '`cors`',
*locationURL* includes credentials, and *request*'s origin is not
same origin with *locationURL*'s origin, then return a network
error." Step 10 (L4589–4591): "If *request*'s response tainting is
'`cors`' and *locationURL* includes credentials, then return a
network error. This catches a cross-origin resource redirecting to
a same-origin URL." "Includes credentials" = URL username or
password non-empty (URL Standard L1356: "A URL *includes
credentials* if its username or password is not the empty
string"). §4.5 step 13 (Authorization strip, L4607–4613) stays a
separate follow-up, NOT in scope. The implementation (§1, item 3)
checks the RAW `Location` string before `resolve_redirect`
(`VeyraUrl` strips userinfo, `veyra-core/src/url.rs:256`).

### §2.3 Spec sections cited (for the parent's independent check)

Fetch §3.2 (append-`Origin`, L2870–2913), §4.1 step 12 (tainting,
L3840–3913), §4.4 step 4 (L4508), §4.5 steps 9–10 (L4586–4591) +
step 13 (L4607–4613) + step 22 (L4642–4644), §4.6 step 12 (L4756);
"set request's origin to" single match L7108; "opaque origin"
single match L3870; URL Standard L1356 ("includes credentials").

## §3. Reproduction (repro-first, per item)

### §3.1 Item 6 — gate pin, no repro needed
Gate-only by design. The check fails on the M141 binary by design
(no `Origin` insertion pre-M142) — proven by the negctl run (§6.1).

### §3.2 Item 1 — repro FIRST
`module_entry_both_bad_reports_cors_error` failed on the old tree
with `reason="BadContentType"`; PASSES after the fix (log
`~/workspace/m144-logs/item1-repro.log` vs `item1-fixed.log`).
Control `module_wrong_mime_is_rejected` still PASSES (same-origin
MIME-bad keeps `BadContentType`).

### §3.3 Item 5 — repro FIRST
`inline_modules_with_different_modes_do_not_collide` failed on the
old tree with `[(b.js, Include), (a.js, Include)]` — the collision
proven live; PASSES after the fix (log
`~/workspace/m144-logs/item5-repro.log` vs `item5-fixed.log`).
Full `veyra-js --lib`: **235 passed, 0 failed** (was 234 — +1 new
test; log `~/workspace/m144-logs/item5-lib.log`).

### §3.4 Item 4 — repro FIRST, plus an unexpected finding
`fetch_many_with_hook_auth_retry_carries_module_credentials`
failed on the old tree with `credentials_seen == []` — the retry
carried nothing (log `~/workspace/m144-logs/item4-repro.log`);
PASSES after the fix (log `~/workspace/m144-logs/item4-fixed.log`).
All 5 auth tests pass (log `~/workspace/m144-logs/item4-auth-suite.log`).

**Unexpected finding (the batch path):** the first version of the
test expected TWO `credentials_seen` entries (batch fetch + retry)
and failed with `left: []`, NOT the predicted `[Some(Include)]`.
Root cause: `fetch_many_with_hook` executes the batch via
`self.client.borrow_mut().fetch_many(&batch)` (`loader.rs:814`),
NOT via the single `fetch(req)` path (`loader.rs:524`, which does
route module requests through `fetch_raw_with_method` +
`FetchCredentials`). The trait default `fetch_many`
(`veyra-net/src/client.rs:394`) routes plain GETs to `fetch_raw`
(no credentials parameter) — only non-GET/body requests reach
`fetch_raw_with_method` (with `None` credentials). The REAL
client's `fetch_many` override (`client.rs:1382`) DOES pass
`req.credentials` to `fetch_async`. So with the canned client
(which does not override `fetch_many`), NEITHER the batch fetch
NOR the old-tree retry touches `fetch_raw_with_method` —
`credentials_seen` stays empty. **Resolution (option (a) — narrow
the test):** the test asserts only the retry's credentials entry
(`[Some(Include)]` after the fix, `[]` before — still
discriminates the retry, which is exactly item 4's scope). The
batch fetch's credentials are already covered by the M142
single-fetch path + the real client's `fetch_many` override
(proven by the M142 gates + the real-client code read). The
alternative (overriding `fetch_many` in `CannedClient` to record
each `FetchRequest`'s credentials) was rejected as too invasive
for a test double — it would diverge from the default's contract.

### §3.5 Items 2+3 — repro FIRST (toggle-off)
Both engine tests were toggled OFF (the two `fetch_async` changes
reverted in a scratch copy, restored byte-identical after) and
failed exactly as designed (logs `~/workspace/m144-logs/item2-repro.log`,
`item3-repro.log`):
- Item 2: final hop sent no `Origin` → echo `"(none)"`
  (expected the origin).
- Item 3: the credentialed redirect was FOLLOWED (200, userinfo
  stripped, `final_url` clean) instead of blocked.
Both PASS after the fix restore (log
`~/workspace/m144-logs/item23-net-tests-fixed.log`: 30 passed).

### §3.6 Gates — fixed-tree runs (builder's own)
- x-origin BiDi **19/19** (log `~/workspace/m144-logs/xorigin-final-bidi.log`),
  CDP **18/18** (log `~/workspace/m144-logs/xorigin-final-cdp.log`)
  — final tree, after the item 2+3 changes.
- cors-fetch BiDi **10/10** (log `~/workspace/m144-logs/item23-gate-bidi3.log`),
  CDP **10/10** (log `~/workspace/m144-logs/item23-gate-cdp.log`).

## §4. Implementation (files changed)

Engine (Rust):
- `crates/veyra-resource/src/loader.rs` — item 1:
  `replace_error_reason(url, reason)` (new, next to
  `record_cors_failure`); batch-1 Err arm re-checks CORS on the
  attached response and replaces the reason. Item 4:
  `retry_subresource_with_auth` gains `credentials:
  Option<FetchCredentials>`; both call sites pass the entry's mode
  + referrer; `net_reason` gains the `CredentialedRedirect` arm.
  Tests: `CannedClient.credentials_seen` + `loader_with_auth_credentials`
  helper + `fetch_many_with_hook_auth_retry_carries_module_credentials`.
- `crates/veyra-js/src/loader.rs` — item 5: `modes` keyed by
  `Module` identity; `record_mode(&Module)`; `mode_for_referrer`
  by identity; `load_imported_module` records after parse.
- `crates/veyra-js/src/runtime.rs` — item 5:
  `eval_module_with_mode` / `eval_module_cached_with_mode` (+
  non-js stubs); `eval_module`/`eval_module_cached` delegate.
- `crates/veyra-js/src/executor.rs` — item 5: `record_module_mode`
  REMOVED; the executor passes `entry.credentials_mode` into the
  eval calls. Test
  `inline_modules_with_different_modes_do_not_collide`.
- `crates/veyra-engine-api/src/lib.rs` — item 1: batch-1 Err arm
  (js-gated CORS re-check). No other engine-api change.
- `crates/veyra-net/src/client.rs` — items 2+3: `Origin`
  insertion conditioned on sticky `tainted`; redirect-branch
  credentialed-redirect block; new `NetError::CredentialedRedirect
  { location }` + `Display` + `net_error_text` arm; import of
  `location_includes_credentials`. Tests: CookieServer harness
  (`/echo-origin`, `/redirect-chain`, `/redirect-back`,
  `/redirect-to-credentialed`,
  `/redirect-to-credentialed-same` + `Origin` extraction) and 5
  new `net_tests` (30 total, was 25).
- `crates/veyra-net/src/redirect.rs` — item 3:
  `location_includes_credentials(raw)` + 1 new test (12 total in
  the `redirect` filter, was 11).
- `crates/veyra-engine-api/tests/modules.rs` — item 1 test
  `module_entry_both_bad_reports_cors_error`.

Gates (scripts, in place):
- `crates/veyra-bidi/tests/client/puppeteer-cross-origin-modules-bidi.mjs`
  — checks 17 (item 6), 19 (item 5), 20 (item 4, BiDi-only);
  header updated to 19 checks.
- `crates/veyra-devtools/tests/client/playwright-cross-origin-modules.mjs`
  — checks 17, 19 (no 20 — documented divergence); header
  updated to 18 checks.
- `crates/veyra-bidi/tests/client/puppeteer-cors-fetch-bidi.mjs`
  + `crates/veyra-devtools/tests/client/playwright-cors-fetch.mjs`
  — checks 9 (item 2) + 10 (item 3); headers updated to 10 checks.
  The two twins differ ONLY in the pre-existing driver-specific
  parts (import, connect, log prefix) — verified by diff.

Builds: debug + release exit 0, exactly the 3 pre-existing
warnings (`bindings.rs:921`, `:942`, `observer.rs:215`).
Logs: `~/workspace/m144-logs/build-debug4.log`,
`build-release3.log` (final tree).

## §5. Deviations and adjudications (parent to rule in §7)

### §5.1 Item 1 gets NO gate check (plan correction)
No protocol-visible observable distinguishes which error the
loader recorded (see §1, item 1 audit) — engine fix + engine
test only. Consequence: x-origin gates go 16→**19** (BiDi) /
**18** (CDP), not 20 as the plan said.

### §5.2 Item 2 — plan premise WRONG, corrected from live spec
See §2.1. There is no `Origin: null` rule; the live rule appends
the serialized request origin on every hop once tainted. The fix
implements the live rule; the gate check 9 asserts the echo
endpoint (final hop = redirect-back) saw `Origin: <main origin>`.

### §5.3 Item 3 — known limitation: the `credentials.is_some()` proxy
The block uses `credentials.is_some()` as the proxy for mode
"`cors`", which over-blocks a `fetch()` with `init.mode:
"no-cors"` (spec: no-cors + credentialed redirect is allowed).
Gates use default cors mode. A faithful `mode` channel (plumbing
the fetch `init.mode` through the hook) is a follow-up, not part
of this bundle.

### §5.4 Item 4 — check 20 is BiDi-only (driver limitation, not engine)
Veyra's CDP server has no auth stage: `Fetch.continueWithAuth`
does not exist and the CDP server auto-continues auth pauses
(`server.rs` `Fetch.enable` — "`handleAuthRequests` is accepted
and ignored: the engine never raises auth challenges, so there is
nothing to handle"). Playwright's `setHTTPCredentials` therefore
cannot provide credentials over Veyra CDP — the same reason the
M64 auth gates are BiDi-only. The CDP twin has 18 checks; the
BiDi twin has 19. Adding a CDP auth stage is a separate
milestone, NOT smuggled into this bundle.

### §5.5 Item 2 gate — driven by `import()`, not `fetch()`
`fetch()` carries its own `Origin` in the extra headers, re-sent
on every hop by `fetch_async`, so a page fetch would pass check 9
on the old tree too. The gate uses a dynamic module import, whose
fetch carries no binding-injected `Origin` — the ONLY `Origin`
source is `fetch_async`'s insertion. (The binding's per-hop
re-send is spec-consistent for a tainted cors-mode fetch; it is
not a defect.)

### §5.6 Check 9 fixture corrections (engine right, fixture wrong — twice)
(a) The first fixture's `/echo-origin.js` sent no ACAO: the
import CORS-failed ("no Access-Control-Allow-Origin header") even
though the `Origin` HAD arrived (`observedRb == mainOrigin`).
The import is cors-tainted by the first hop, so its final
response needs ACAO to pass the module CORS check (M142 sticky
taint) — the fixture now echoes ACAO. (b) The first fixture's
302s sent no ACAO: the module CORS check runs on EVERY tainted
hop (M142 §2.5), including redirect responses — the 302s now
carry ACAO `*` (mode is the default same-origin, so `*` passes).
Both corrections are fixture-only; the engine was right each
time. After both: BiDi 10/10, CDP 10/10.

### §5.7 Check 10 message — the short reason code, not the Display string
The JS-visible `TypeError` message is `"CredentialedRedirect"`,
not the `NetError::Display` text ("redirect to a URL with
embedded credentials is blocked: …"). The engine's fetch hook
converts `NetError` via the loader's `net_reason` short code
(same convention as `"RedirectDowngrade"`). The gate asserts the
short code. This is the honest, engine-consistent message.

### §5.8 Item 5 — duplicate-entry side effect (spec-correct)
A duplicate external entry keeps the FIRST fetch's mode (the
cached module is never re-recorded); M142 re-recorded the second
entry's mode. This follows from keying by module identity + the
URL-only parse cache (HTML §module-map keyed by (URL, type));
the mode map now follows the same identity the cache does.

### §5.9 Item 4 — batch-path finding (test narrowed, §3.4)
The trait-default `fetch_many` drops credentials (plain GETs go
to `fetch_raw`); only the real client's override forwards them.
The test asserts ONLY the retry's entry. The batch fetch's
credentials remain covered by the M142 single-fetch path + the
real-client override (M142 gates).

## §6. Tallies

### §6.1 NEGCTL EXPECTATIONS — written BEFORE the negctl run (M112 precedent)

Preserved M141 binary (`~/workspace/m142-logs/negctl-bin/veyra-debug`),
M144 binary preserved first, restored byte-identical after (`cmp` clean).

**x-origin BiDi (19 checks) — expect 11/19, failing exactly
{9,10,11,14,16,17,19,20}:**
- 9, 10, 11, 14: no CORS at all on the old tree → the denied
  imports/entries load.
- 16: worker import loads (`{"ok":true,"value":"noacao-ok"}` shape).
- 17: no `Origin` insertion pre-M142 → observed null.
- 19: B's deny half loads (no CORS) → `deny.ok === true`, but the
  check requires `deny.ok === false` + TypeError.
- 20: the entry loads (no CORS) so `e20` lands, but the retried
  request carries no `Origin` → the observation half fails.
- 1–8, 12, 13, 15 pass (allow cases load without CORS).

**x-origin CDP (18 checks, no 20) — expect 11/18, failing exactly
{9,10,11,14,16,17,19}.** Same reasoning as BiDi minus check 20.

**cors-fetch BiDi + CDP (10 checks) — expect 8/10, failing exactly
{9,10}:**
- 9: the module loads (no module CORS on the old tree) but the
  redirect-back hop sends no `Origin` → the observation half fails.
- 10: the credentialed redirect is followed (userinfo stripped)
  and the fetch resolves → `credRedirect.ok === false`.
- 1–8 pass (the old tree HAS M138 fetch CORS).

Any check whose negctl verdict differs from these sets means the
GATE is wrong (or the plan is), not the engine.

### §6.2 Fixed-tree tallies (builder's own runs — parent to verify)
- Builds: debug + release exit 0, exactly the 3 pre-existing
  warnings (`bindings.rs:921`, `:942`, `observer.rs:215`).
- Engine tests (targeted): `veyra-js --lib` **235 passed, 0
  failed** (+1 item-5 test); `veyra-net --lib net_tests` **30
  passed, 0 failed** (+5 items 2+3 tests);
  `veyra-net --lib redirect` **12 passed, 0 failed** (+1 helper
  test); `veyra-resource --lib` auth suite **5 passed, 0 failed**
  (+1 item-4 test); `veyra-engine-api --test modules`
  `module_entry_both_bad_reports_cors_error` PASS + control PASS.
- Gates fixed tree: x-origin BiDi **19/19**, CDP **18/18**;
  cors-fetch BiDi **10/10**, CDP **10/10**.
- Negctl (M141 binary, M144 binary preserved first at
  `~/workspace/m144-logs/fixed-bin/veyra-debug`, sha256
  `c0be2457…`, restored byte-identical after — `cmp` clean, sha256
  matches): x-origin BiDi **11/19, failing exactly
  {9,10,11,14,16,17,19,20}** (log
  `~/workspace/m144-logs/negctl-xorigin-bidi.log`); x-origin CDP
  **11/18, failing exactly {9,10,11,14,16,17,19}** (log
  `~/workspace/m144-logs/negctl-xorigin-cdp.log`); cors-fetch BiDi
  **8/10, failing exactly {9,10}** (log
  `~/workspace/m144-logs/negctl-corsfetch-bidi.log`); cors-fetch
  CDP **8/10, failing exactly {9,10}** (log
  `~/workspace/m144-logs/negctl-corsfetch-cdp.log`). All four match
  the §6.1 expectations written BEFORE the run.
- Battery (run 2, complete — run 1 was killed by a service restart
  in the realtext phase, ~02:27 UTC; its partial default tally
  1696/0 was DISCARDED, re-run from scratch; killed-run progress
  saved as `battery-progress-killed1.txt`):
  default **1696/0**, realtext **1716/0 effective** (1715/1 as-run —
  `measurer_counters_add_up`, the known timing flake, isolated
  1/1 PASS, log `~/workspace/m144-logs/measurer-isolated.log`),
  nodefault **1696/0**, stub **66/0**, true-nodefault **73/47**
  (exit 101 expected; the 47-name SET diff-verified IDENTICAL to
  M143), fuzz **2000/2000** (0 panics, slowest 11,226 µs #0),
  m11-style ✓, m11-geometry ✓. Cross-check **5247/47**. Delta vs
  M143: **+9/+9/+9/+0** (the 9 new tests run in all three workspace
  phases; stub +0 — the new tests are js-gated or live in other
  crates). Battery 02:30:42–02:53:24 UTC.
  **Binary note:** the battery's `cargo test` rebuilt
  `target/debug/veyra` at 02:16:52 UTC (mtime-based staleness
  after the negctl swap-restore `cp`), so the post-battery suites
  ran on a rebuild from the IDENTICAL fixed-tree sources (no
  source edits after `build-debug4`) — proven by all four M144
  gate scripts passing at full counts INSIDE the 173/173
  regressions run (logs `reg-bidi-puppeteer-cross-origin-modules-bidi.mjs.log`
  19/19, `reg-playwright-cross-origin-modules.mjs.log` 18/18,
  `reg-bidi-puppeteer-cors-fetch-bidi.mjs.log` 10/10,
  `reg-playwright-cors-fetch.mjs.log` 10/10). The preserved
  `fixed-bin` copy (sha256 `c0be2457…`) remains the byte-exact
  reference for the pre-battery fixed binary.
- Regressions: **173/173, fail=0** (log
  `~/workspace/m144-logs/regressions-driver.log`).
- Raw: **16/16, fail=0** (log `~/workspace/m144-logs/raw-driver.log`).
- Gate 3: **23/23, fail=0** (log
  `~/workspace/m144-logs/gate3-driver.log`).
- jscompat: **78/0/0 both drivers** (logs
  `~/workspace/m144-logs/jscompat-bidi.log`,
  `jscompat-cdp.log`).
- Probes (counted from the regressions logs): modern probe
  **11/11 both drivers** (11 sites, `firstFailure: null`, zero
  non-null); old probe **3/3** (`"ok":true` × 3).

## §7. Parent verification (parent-written 2026-11-26/28)

### §7.1 Parent's own tallies (= builder's exactly, except where noted)

- Builds: debug + release exit 0, exactly the 3 pre-existing
  warnings (`bindings.rs:921`, `:942`, `observer.rs:215`). Logs
  `~/workspace/m144-logs-v/build-debug.log`,
  `build-release.log`.
- Gates (fixed tree, parent's own runs, on the preserved binary
  sha256 `c0be2457…` before the battery): x-origin BiDi **19/19**,
  CDP **18/18**; cors-fetch BiDi **10/10**, CDP **10/10**.
- Negctl (M141 binary, fixed binary preserved first at
  `~/workspace/m144-logs-v/fixed-bin/veyra-debug`, restored
  byte-identical after — `cmp` clean, sha256 `c0be2457…`):
  x-origin BiDi **11/19, failing exactly {9,10,11,14,16,17,19,20}**;
  x-origin CDP **11/18, failing exactly {9,10,11,14,16,17,19}**;
  cors-fetch BiDi **8/10, failing exactly {9,10}**; cors-fetch
  CDP **8/10, failing exactly {9,10}**. All four match the §6.1
  expectations written BEFORE the run.
- Engine tests (by name): item-5
  `inline_modules_with_different_modes_do_not_collide` ok;
  `veyra-net --lib net_tests` **30 passed** (was 25, +5);
  `veyra-net --lib redirect` **12 passed** (was 11, +1);
  `veyra-resource --lib` auth filter **26 passed, 0 failed**
  (includes the 5 auth tests); item-1
  `module_entry_both_bad_reports_cors_error` ok. Log
  `~/workspace/m144-logs-v/engine-tests.log`. The builder's
  repro-first logs were spot-checked: item 1 failed
  `BadContentType` on the old tree, item 5 failed on the old
  tree, item 4 failed `credentials_seen == []` on the old tree
  — all pass after the fix.
- Battery (parent's own run, 2026-11-26 10:22–10:33 WIB):
  default **1696/0**, realtext **1716/0 CLEAN** (the builder's
  as-run 1715/1 `measurer_counters_add_up` flake did NOT recur),
  nodefault **1696/0**, stub **66/0**, true-nodefault **73/47**
  (exit 101 expected; the 47-name SET diff-verified IDENTICAL to
  M143), fuzz **2000/2000** (0 panics, slowest 10,853 µs #0),
  m11-style ✓, m11-geometry ✓. Cross-check **5247/47**. Delta vs
  M143: **+9/+9/+9/+0** (the 9 new tests run in all three
  workspace phases; stub +0).
- Regressions (parent's own run, 2026-11-27): **172/173 as-run**,
  the one failure `playwright-wikipedia.mjs` — the KNOWN
  DEBUG-binary 10 s flake. Proof (copy inside client dir,
  10_000→30_000, release binary via `VEYRA_BIN`, diff-verified,
  run, deleted): goto 4,575 ms, bodyChars 146,823, title
  "Internet - Wikipedia" — **effective 173/173**. The four M144
  gate scripts pass at FULL counts INSIDE the regressions run
  (19/19, 18/18, 10/10, 10/10).
- Raw (parent's own run, re-run from scratch after the first
  attempt died after 3 scripts): **16/16, fail=0**.
- Gate 3: **23/23, fail=0**. jscompat: **78/0/0 both drivers**.
  PROVENANCE NOTE (honest): the gate3/jscompat driver logs in
  `~/workspace/m144-logs-v/` were NOT produced by a command run
  in this chat — they appeared in the dir on 2026-11-27 ~15:51
  WIB (after the parent's regressions finished), most likely run
  by the main-side instance as with M143. The parent verified
  their CONTENT (gate3: 23 PASS lines + `GATE3: pass=23 fail=0`;
  jscompat: 78 PASS lines each +
  `{"ok":true,"passed":78,"failed":[],"deferred":[]}` both) and
  corroborated them independently: the same suites' scripts pass
  at full counts inside the parent's own regressions run, and the
  parent's own raw (16/16) and probe re-runs (below) are green on
  the same tree. No .rs file was modified after the builder's
  final build (mtime check, empty), so the tree under test is one
  tree.
- Probes — the network story, recorded honestly: the parent's
  regressions-run probes came back **0/11 both drivers + 0/3
  old** — every site failing with `connection reset by peer`
  (os error 104) or `TLS error: tls handshake eof`. That is a
  dead sandbox network during the run (2026-11-27), NOT a Veyra
  failure: the gate scripts (local fixtures) were unaffected and
  the release-binary Wikipedia proof passed the next morning.
  The parent re-ran all three probes standalone: modern BiDi
  **11/11**, modern CDP **11/11**, old probe **2/3 as-run** with
  the one failure being wikipedia's known 10 s DEBUG timeout —
  **effective 3/3** (release proof above). The CDP re-run took
  three attempts (two died mid-flight at the first sites — the
  same service-restart failure mode as the raw first attempt and
  the builder's battery run 1); the third attempt ran to
  completion, 11/11.
- Binary note: the current `target/debug/veyra` is sha256
  `47d49201…`, NOT the preserved `c0be2457…` — the battery's
  `cargo test` rebuilt it from IDENTICAL sources after the
  negctl swap-restore (mtime staleness, same as the builder's
  §6.2 note; no .rs file modified after the final build). The
  parent's gates ran on `c0be2457…`; regressions, raw, and probes
  ran on the rebuild — proven the same tree by the four M144
  gate scripts at full counts inside the regressions run.

### §7.2 Adjudications (all six items)

- **§5.1 item 1, no gate check — ACCEPTED.** The parent
  independently read the code: `record_failed_resource` with an
  `http_response` calls `record_response_chain` (plain 200
  response events, no error text — network.rs:1276-1290); the
  `error`-event dispatch the parent found (lib.rs:3231) is
  worker-load-only (`fail_worker_on_tab`); `resource_errors` is
  not exposed over either protocol server (zero matches in
  `veyra-devtools/src` and `veyra-bidi/src`). Both outcomes are
  identical on the wire. Engine fix + engine test only is
  correct; x-origin 16→19/18 (not 20) stands.
- **§5.2 item 2, plan premise WRONG — CONFIRMED by the
  parent's own live read** (Fetch Standard crawled 2026-11-26
  03:18 UTC, page ID 803753665642776268): §3.2 step 3
  (L2880–2881) appends the serialized request origin on EVERY
  hop once tainting is "`cors`"; the `null` values (L2893/L2902/
  L2907) live ONLY in step 4's non-`cors`, non-GET/HEAD
  referrer-policy branch; `find "set request's origin to"` has
  exactly ONE match (L7108, Request constructor). No
  `Origin: null` rule exists. The fix (condition on sticky
  `tainted`) implements the live rule. The parent also
  re-verified §4.5 steps 9–10 verbatim (L4586–4591) including
  the step-10 note, and step 13 (L4607–4613, Authorization
  strip — correctly out of scope here).
- **§5.3 item 3, `no-cors` over-block — ACCEPTED as a recorded
  limitation.** The `credentials.is_some()` proxy over-blocks a
  `fetch()` with `init.mode: "no-cors"`. Gates use default cors
  mode. Follow-up: plumb the real `init.mode` (named in §8).
  One ordering observation, not a defect: the raw-`Location`
  check is computed before `resolve_redirect`, and the block
  returns after it — per spec order (steps 6–7 before 9–10) a
  redirect that ALSO exceeds the count correctly returns the
  count error first; the downgrade case is Veyra-specific with
  no spec step.
- **§5.4 item 4, check 20 BiDi-only — ACCEPTED.** CDP has no
  auth stage (`Fetch.continueWithAuth` doesn't exist; the CDP
  server accepts-and-ignores `handleAuthRequests`) — same reason
  as the M64 auth gates. The §5.9 batch-path finding is honest
  and correctly narrowed: the trait-default `fetch_many` drops
  credentials (plain GETs → `fetch_raw`), only the real
  client's override forwards them; the test asserts only the
  retry, which is exactly item 4's scope. The batch fetch's
  credentials remain covered by the M142 single-fetch path +
  the real-client override + the M142 gates.
- **§5.5 item 2 gate driven by `import()` — ACCEPTED.**
  `fetch()` re-sends its own binding-injected `Origin` per hop,
  so a page fetch would pass check 9 on the old tree too; the
  dynamic import is the only `Origin` source in the gate. The
  (a)/(b) fixture corrections (§5.6) were fixture-only, engine
  right both times — the correct call both times.
- **§5.7 check-10 message — ACCEPTED.** The JS-visible
  `TypeError` carries the short reason code
  `"CredentialedRedirect"`, same convention as
  `"RedirectDowngrade"`. Honest and engine-consistent.
- **§5.8 item 5 duplicate-entry side effect — ACCEPTED.**
  A duplicate external entry keeps the FIRST fetch's mode
  (cached module never re-recorded) — follows from keying by
  module identity + the URL-only parse cache, and from the HTML
  module map keyed by (URL, type). Spec-correct; the M142
  re-record behavior was the deviation.
- **Item 6 gate pin — ACCEPTED.** Check 17 pins the M142
  same-origin-vs-omit distinction at the gate level via the
  `/__observed-entry13-origin` side channel. Fails on the M141
  binary by design (proven by negctl: check 17 in the failing
  set on both drivers).

### §7.3 What the plan got wrong, owned on the record

Two plan corrections, both caught before they shipped: (1) the
item-2 `Origin: null` premise — the live spec says the opposite
direction (serialized origin on every hop once tainted); (2)
item 1's gate — no protocol-visible observable exists, so the
x-origin gates go 16→19/18, not 20. Both are recorded here and
in §5.1/§5.2. Neither changes the milestone's verdict.

### §7.4 Verdict: PASS

All six items built, gated, and negctl'd exactly as designed.
Every parent tally equals the builder's (realtext cleaner).
The CORS Tier 2 follow-up bundle is DONE. The M142 §5
deviation list is now closed for the six items in this bundle.

## §8. Notes and open follow-ups

- **CORS Tier 3** (XHR `withCredentials` + unsafe-header rules;
  full credentials; opaque/`no-cors`; `Response.type` opaque arm)
  — still queued after M144.
- **Item 3 follow-up:** plumb the real fetch `init.mode` through
  the hook so a `no-cors` fetch is not over-blocked by the
  credentialed-redirect rule (§5.3).
- **Fetch §4.5 step 13** (Authorization strip on cross-origin
  redirect) + **303→GET conversion** — still open, same site as
  M140's loop, separate milestones.
- **CDP auth stage** (`Fetch.continueWithAuth` + `Fetch.authRequired`)
  — needed before any CDP auth gate can exist (§5.4); separate
  milestone.
- **M138 §5.3** (same-origin `Origin` for fetch/XHR, untainted
  non-GET/HEAD) — still open; item 2 closed only the tainted
  redirect-back half.
- **M99 §5** (no `error`-event dispatch on failed script loads) —
  the reason item 1 has no gate observable; still open.
- Matrix rows: the M142 rows (modules + fetch/CORS) gain the M144
  notes — the parent updates them in the wrap-up (builder did not
  touch the matrix in this bundle; the eval is the record).
- Scratch repro files: none left in the repo (the item 2/3
  toggle-off used a `/tmp` copy of `client.rs`, deleted by the
  restore step's `cp` — the `/tmp/m144-client-fixed.rs` copy is
  scratch and may be deleted).
