# M145 — Fetch §4.5 steps 12+13: redirect header hygiene — Evaluation

## §0. Scope and order

El picked this 2026-11-28 11:48 WIB ("Gas header hygiene dulu") as
the milestone after M144, from the parent's "Apa selanjutnya" choice
(the other candidates: CORS Tier 3, re-run tiga testing — both
deferred, not cancelled). Research:
`research-2026-11-27-redirect-header-hygiene.md` (daily research
2026-11-27). Plan: `docs/M145_PLAN.md`.

**What this is:** two Fetch Standard §4.5 steps Veyra never built,
both in the shared `fetch_async` redirect loop
(`crates/veyra-net/src/client.rs`):

- **Step 12 — 303 (and 301/302 + POST) → GET**: method becomes
  `GET`, body becomes null, and the four *request-body-header
  names* are deleted from the header list. Veyra resends the SAME
  method + body on every hop (M65 comment, client.rs loop: "no
  303→GET conversion (follow-up per plan §3.12)").
- **Step 13 — strip on cross-origin hop**: the moment one redirect
  hop changes origin, every header whose name is NOT one of the
  four CORS-safelisted names is deleted — above all
  `Authorization`. Veyra leaks it: the loop rebuilds the request
  from scratch each hop and re-inserts ALL of `extra_headers`
  wholesale, so `Authorization` from `fetch()` `init.headers`
  and from the M68 Digest retry follows the redirect to the new
  origin — including cross-origin.

**What this is NOT:** step 11 (body non-null + source null — Veyra
has no streaming bodies, source is always a byte slice: not
reachable, do NOT gate); `redirect: "manual"` / `opaqueredirect`
(`fetch()` doesn't read `init.redirect` yet — Tier 3 note);
CORP; preflight changes; cookie rules (M140 untouched); the
`no-cors` over-block follow-up from M144 §5.3 (separate item).

**Order (as built):** live-spec read (§2) + repro-first (§3) →
step 13 → step 12 → gates (a)–(h) → negctl → full suites.

## §1. Design

### §1.1 The seam (one place, shared loop)

Both steps land in the `fetch_async` redirect branch
(`client.rs`, after the M144 item-3 credentialed-redirect block,
before `redirects += 1; current = target; revalidate.clear();
continue;`). Spec order: step 12 first, then step 13. Everything
needed is in scope there: the response `status`, the current
method/body, `current` (the URL that answered) vs `target` (the
locationURL), and the hop list (`hops`, M39).

### §1.2 Loop-owned mutable state (the shape of the fix)

`method`/`body`/`extra_headers` were function parameters, reused
unchanged every hop. The fix clones them ONCE into loop-owned
mutables before the loop and the request build uses those:

- `cur_method: String` + `cur_body: Option<Vec<u8>>` — step 12
  mutates them (GET + null). Once converted, they stay converted
  for the rest of the chain (a later 307 does NOT restore POST).
- `cur_headers: Vec<(String, String)>` — cloned from
  `extra_headers` once; step 13 filters it. The request-build
  loop inserts `cur_headers`, not the parameter.
- `stripped: bool` latch — set true the first time a hop's
  `origin(current) != origin(target)`; while true, `cur_headers`
  is filtered to the four safelisted names on every subsequent
  hop. The latch is permanent because the spec mutates the
  request's header list permanently, and Veyra's loop rebuilds
  from the owned clone — filtering the parameter each hop would
  not stick.

### §1.3 The strip condition is NOT `tainted`

The M140 `tainted` flag is the WRONG condition — proven by
counterexample (research §2.2, plan §2.3): document A `fetch()`es
B (already cross-origin), B 302s to B' (same origin as B) — the
spec does NOT strip on that hop (B vs B' same origin), but
`tainted` has been true since hop 1. The correct trigger is the
per-hop origin PAIR: `origin(current) != origin(target)`.
Consequences honored:

- An initially cross-origin fetch is NOT a trigger by itself.
- Once stripped, the headers never come back, even if a later
  hop returns to an earlier origin (the latch + the owned clone
  make this structural, not a per-hop decision).
- NO strip on hop 1 (no redirect → no strip).

### §1.4 What must NOT be stripped

Engine headers are added separately AFTER the `extra_headers`
insertion (Origin M142/M144 item 2, Cookie M140, User-Agent,
`Accept: */*`) — they are NOT in `cur_headers` and step 13 does
not touch them. Edge case: an author-set `Origin` in
`init.headers` IS stripped by step 13 (not a safelisted name);
after the strip the engine `Origin` insertion applies again
because no `Origin` remains in the list.

### §1.5 Name-only predicate (do NOT reuse `is_cors_safelisted_header`)

`crates/veyra-js/src/cors.rs` has `is_cors_safelisted_header(name,
value)` — name AND value (Content-Type only safelisted for three
essences; Range conditionally safelisted). Step 13 is NAME-only:
the four names stay regardless of value, `Range` goes regardless
of value. Reusing the (name, value) predicate would WRONGLY strip
e.g. `Content-Type: application/json`. New name-only predicates
(§4.1), with their own unit tests.

### §1.6 Leak paths (all flow through the same `extra_headers`)

Parent-verified in the plan (§2.6): all three author-header
sources reach `fetch_async` as `extra_headers`, so ONE fix in
the loop covers all of them (no per-caller forks):

1. `fetch()` `init.headers` — `read_init_headers`
   (bindings.rs:4982) → hook → `fetch_async(..., &headers, ...)`
   (client.rs:917).
2. XHR `setRequestHeader` — same path once Tier 3 opens XHR
   cross-origin (still same-origin-only today — `fetch()` alone
   proves the leak).
3. M68 Digest retry — `retry_navigation_with_auth`
   (lib.rs:5204) builds `headers = [("authorization", auth)]`
   (+ `content-type` urlencoded for POST) → `fetch_raw_with_method`
   → `extra_headers`. A 401 → retry → 302 cross-origin leaks
   today. This is gate (f)'s repro path.
4. Interception override — parent-verified: the navigation
   interception path passes its headers (`fetch_headers`, from
   the override or the POST default) into
   `client.fetch_raw_with_headers[_no_cache]` /
   `fetch_raw_with_method` (lib.rs:5356-5380) — the SAME
   `fetch_async` entry point. The strip therefore applies to
   override headers too; proven by construction (same function,
   same argument) + the direct `fetch_raw_with_method` engine
   tests (§3.3), no per-caller branch.

### §1.7 Gate design (decided by the builder)

- Cors-fetch gates extended in place, 10→18 BiDi / 10→17 CDP;
  check (f) Digest is BiDi-only (CDP has no auth stage — same
  reason as M144 check 20 and the M64 auth gates). Checks
  (a)–(h) in order as checks 11–18 (CDP skips (f)).
- Observation channel: the `/echo-headers` response BODY
  (page-readable for fetch() checks), not server-side observed-*
  variables. The fixture adds OPTIONS preflight branches for the
  new routes (Authorization/X-Custom trigger preflight; the
  default OPTIONS handler returns ACAO `*` but no Allow-Headers
  — the new routes need explicit `Allow-Methods` +
  `Allow-Headers: authorization, x-custom` (+ `content-type`
  for the application/json half of (h))).
- Check (h) asserts BOTH `Content-Type: text/plain` AND
  `Content-Type: application/json` survive (the json half
  catches reusing the (name,value) predicate).
- Gate (f): navigation with `page.authenticate()` to a
  main-origin 401 Digest route that 302s cross-origin to the
  echo (M68 `retry_navigation_with_auth` builds
  `headers = [("authorization", auth)]` → `fetch_raw_with_method`
  → `extra_headers`; verified at `lib.rs:5195–5228`). Node-side,
  AFTER `#out` is collected — the navigation leaves `/page`,
  so it runs after checks 11–15 + 17–18 (all read from the
  already-captured `o`); `page.authenticate(null)` disarms
  afterwards.
- Engine tests: step-13 strip set (cross strip, same-origin
  control, (g) trap, latch permanence via `/r302-to-redirect`
  → B `/r302-same` → B `/echo-headers`), step-12 conversion set
  (POST 303 cross, POST 302 same-origin, POST 307 keeps
  POST+body, POST 301 cross, PUT 303 cross), predicate tests.
  `fetch_raw_with_method` on the real `HyperClient` is the call
  path (trait default ignores credentials; real override at
  `client.rs:1381` forwards them).

## §2. Live-spec answers (read BEFORE any engine code)

Source: Fetch Standard, fetch.spec.whatwg.org, crawled
2026-11-28 04:55 UTC (page 803753665642776268). **The spec
confirms the plan; no correction needed.** The governing steps
verbatim:

### §2.1 Step 12 (§4.5, L4595–4605)

> 12. If one of the following is true
> - *internalResponse*'s status is 301 or 302 and *request*'s
>   method is `POST`
> - *internalResponse*'s status is 303 and *request*'s method is
>   not `GET` or `HEAD`
> then:
> 1. Set *request*'s method to `GET` and *request*'s body to
>    null.
> 2. For each *headerName* of request-body-header name, delete
>    *headerName* from *request*'s header list.

*Request-body-header name* (§2.2.2, L860–868):
`Content-Encoding`, `Content-Language`, `Content-Location`,
`Content-Type`. `Content-Length` is NOT in the list (hyper
derives it from the body). Step 12 runs on same-origin
redirects too — it is NOT a cross-origin rule.

### §2.2 Step 13 (§4.5, L4607–4613)

> 13. If *request*'s current URL's origin is not same origin
> with *locationURL*'s origin, then for each *headerName* of
> CORS non-wildcard request-header name, delete *headerName*
> from *request*'s header list.
>
> I.e., the moment another origin is seen after the initial
> request, the `Authorization` header is removed.

*CORS non-wildcard request-header name* = a name that is NOT one
of the four CORS-safelisted names (§2.2.2, L753–763): `Accept`,
`Accept-Language`, `Content-Language`, `Content-Type`. NOTE:
this is a NAME-only list. `Range` is NOT one of the four
(privileged, §2.2.2 L719–725) — it gets stripped.

At redirect time, *request*'s current URL is the URL that
produced the response (the builder's `current`), and
*locationURL* is the Location target (the builder's `target`) —
so the condition is the per-hop origin pair, exactly as the
plan §2.3 states. The (g) trap (§1.3) follows directly.

### §2.3 §4.6 step 21 (L4827–4843)

`Authorization` from the auth entry is added PER network fetch,
after redirect resolution — it is NOT in the request header
list at redirect time, so step 13 does not touch it. Veyra's
M68 retry passes auth as an `extra_header`, which IS in the
list — that is why gate (f) asserts the strip on the retry's
header.

### §2.4 Spec sections cited (for the parent's independent check)

- §4.5 steps 12–13: L4595–4613 (quoted above).
- §2.2.2 CORS-safelisted request-header names: L753–763.
- §2.2.2 request-body-header names: L860–868.
- §2.2.2 privileged `Range`: L719–725.
- §4.6 step 21 (auth entry per network fetch): L4827–4843.

## §3. Reproduction (repro-first, per item)

### §3.1 Harness (rewritten for this milestone)

`client::tests::net_tests` (CookieServer harness): buffered
request parsing (headers until `\r\n\r\n` + Content-Length
body); `/echo-headers` route echoing `method`/`body-len`/`body`/
authorization/x-custom/accept/content-type/content-language/
origin as `k=v` lines; routes `/r302-other`, `/r303-other`,
`/r307-other`, `/r301-other`, `/r302-same`, `/r302-to-redirect`
via `to_peer`/`to_self` helpers with ACAO `*`.

### §3.2 Repro FIRST on the OLD tree

11 new engine tests written (9 in `client::tests::net_tests` +
2 predicate tests), run on the M144 tree BEFORE any engine
change: **34 passed / 7 failed — exactly the discriminating
ones** (log: `~/workspace/m145-logs/repro-net-tests.log`):

- `fetch_auth_stripped_on_cross_origin_redirect` — FAILED
  (step 13: `Authorization: Bearer x` leaked to target).
- `fetch_auth_stays_stripped_after_redirect_back` — FAILED
  (latch: Authorization reappeared after redirect-back).
- `fetch_post_303_cross_origin_converts_to_get` — FAILED
  (`POST` resent instead of `GET`).
- `fetch_post_302_same_origin_converts_to_get` — FAILED.
- `fetch_post_301_cross_origin_converts_to_get` — FAILED.
- `fetch_put_303_cross_origin_converts_to_get` — FAILED.
- `fetch_post_307_cross_origin_keeps_post` — FAILED (method +
  body kept correctly, but `Authorization` leaked — the step-13
  half of the assertion).

Controls PASS on the old tree (as designed):
`fetch_auth_kept_on_same_origin_redirect`,
`fetch_auth_kept_when_redirect_hop_is_same_origin` (the (g)
trap), both predicate tests.

### §3.3 Fixed-tree engine tests

After the fix: `veyra-net --lib net_tests` **41 passed / 0
failed** (log: `~/workspace/m145-logs/fixed-net-tests.log`).
All 11 new tests pass, including the two predicate tests
(`cors_safelisted_header_names`,
`request_body_header_names`).

### §3.4 Gates — fixed-tree runs (builder's own)

- BiDi `puppeteer-cors-fetch-bidi.mjs`: **18/18, exit 0**
  (log: `~/workspace/m145-logs/gate-cors-fetch-bidi.log`).
- CDP `playwright-cors-fetch.mjs`: **17/17, exit 0**
  (log: `~/workspace/m145-logs/gate-cors-fetch-cdp.log`).
- Checks 1–10 unchanged and green on both (M138 + M144
  behavior intact).

## §4. Implementation (files changed)

### §4.1 `crates/veyra-net/src/client.rs` (engine — the only engine file)

- **Predicates** (new, next to nothing else — see §5.1):
  `is_cors_safelisted_header_name(name) -> bool` (four names,
  case-insensitive) and `is_request_body_header_name(name) ->
  bool` (four names, case-insensitive).
- **Loop-owned state** (before the loop): `cur_method:
  String`, `cur_body: Option<Vec<u8>>`, `cur_headers:
  Vec<(String, String)>` (cloned from `extra_headers` once),
  `stripped: bool` (false). The request build uses
  `cur_method`/`cur_body`/`cur_headers`.
- **M123 retry guard**: `is_safe_method(method)` →
  `is_safe_method(&cur_method)` — the retry decision must
  follow the converted method (a POST converted to GET by step
  12 is retryable; a POST that stays POST is not).
- **Step 12 + step 13** (in the redirect branch, after the
  M144 item-3 block, before `hops.push(...)`, in spec order):
  step 12 converts `cur_method` to `GET`, `cur_body` to
  `None`, and deletes the four request-body-header names from
  `cur_headers` when `(301|302) + POST` or `303 + not
  GET/HEAD`; step 13 sets `stripped = true` when
  `!same_origin_url(&current, &target)` and, while `stripped`,
  retains only the four safelisted names in `cur_headers`.
- **Comment update**: the M144 item-3 block's "The §4.5 step 13
  Authorization strip stays a separate follow-up" now reads
  "is built by M145, directly below" — it is no longer a
  follow-up.

### §4.2 Gate files (in place, twins)

- `crates/veyra-bidi/tests/client/puppeteer-cors-fetch-bidi.mjs`
  — 10→18 checks; `/echo-headers` on both origins; main-origin
  redirect routes `/r302-a`, `/r303-c`, `/r307-e`, `/r302-h`
  (302/303/307 to the X echo) + same-origin routes `/r302-b`,
  `/r302-d`; X-origin trap route `/r302-g`; BiDi-only
  `/auth302` Digest route; OPTIONS preflight branches on both
  servers; page probes `stripA/B/C/D/E/G/H`; node-side check
  16 (f) navigation.
- `crates/veyra-devtools/tests/client/playwright-cors-fetch.mjs`
  — the CDP twin, 10→17 checks (no (f)); diff after edit shows
  only the pre-existing driver-specific parts plus the check
  counts and the BiDi-only (f) block.

### §4.3 Builds

- `cargo build --offline` (debug): exit 0.
- `cargo build --offline --release`: exit 0.
- 3 pre-existing warnings, same as M144
  (`bindings.rs:921`, `:942`, `observer.rs:215` — unused `mut`).
- M145 debug binary preserved at
  `~/workspace/m145-logs/fixed-bin/veyra-debug`, sha256
  `2f36741ae67f95e92f76a8806f08b2920dab5bf0d09101e1e04c7eb945177c43`
  (byte-identical to `target/debug/veyra` at build time).

## §5. Deviations and adjudications (parent to rule in §7)

### §5.1 Predicates live in veyra-net, NOT next to `is_cors_safelisted_header` in veyra-js (plan §2.5 correction)

The plan said to add `is_cors_safelisted_header_name` "next to"
`is_cors_safelisted_header` in `crates/veyra-js/src/cors.rs`.
That cannot work: `veyra-net` cannot depend on `veyra-js`
(only on `veyra-core` + hyper) — the redirect loop that needs
the predicates lives in `veyra-net`. The predicates therefore
live in `veyra-net/src/client.rs`. The name-only semantics are
unchanged (four exact names, case-insensitive); the unit tests
live with them (`net_tests`). No duplication: `veyra-js` keeps
its own (name,value) predicate for the fetch CORS check and
preflight; the two predicates answer different questions.

### §5.2 Plan §4 "ALL eight new checks FAIL on the old tree" is WRONG (M112 precedent — corrected twice)

The plan claims all eight new checks fail on the M144 binary.
That is wrong on two counts, corrected here in order:

1. **(b), (g) are controls — they PASS on the old tree.** (b)
   asserts `Authorization` SURVIVES a same-origin 302; (g)
   asserts it SURVIVES the A→B→B' trap. The M144 binary never
   strips anything, so both pass. They are spec-shape
   assertions, not failure detectors. (g) passes on the old tree
   AND the fixed tree — it fails only on a `tainted`-based
   implementation. That is its purpose; record it explicitly.
2. **(h) FAILS on the old tree — not passes.** The first
   correction (recorded in the handoff) listed (h) as passing
   because "it never strips anything". That reasoning missed
   that check 18 is a CONJUNCTION: the safelisted names do
   survive on the old tree (✓), but the check ALSO asserts
   `authorization === null` on both echoes — and the old tree
   leaks it (✗). So (h) fails on the old tree, for the same
   reason (a) does.
3. **Checks 9 and 10 PASS on the M144 binary.** The first
   correction listed {9,10} as failing — that assumed the
   negctl binary was pre-M144. The negctl binary IS the M144
   binary (sha256 `c0be2457…`), which CONTAINS items 2+3: the
   parent's own M144 verification ran these gates on it at
   10/10. So on the M144 binary, checks 1–10 all pass.

Final corrected expectation (§6.1): BiDi 12/18 passing
{1–12, 17(g)}, failing {11(a), 13(c), 14(d), 15(e), 16(f),
18(h)}; CDP 12/17 passing {1–12, 16(g)}, failing {11, 13, 14,
15, 17(h)}.

### §5.3 Plan §4 gate (g) "needs a THIRD origin" is a miscount

The §2.3 counterexample needs only TWO origins: the page
(main) fetches B (X), B 302s to B/echo-headers (same server =
same origin). The trap works because `tainted` is true from
hop 1 while the hop pair is same-origin. No third server was
added; the fixture uses the two existing origins.

### §5.4 Gate fixture correction: (a)/(c)/(e)/(h) redirect routes belong on the MAIN server (engine right, fixture wrong)

The first draft of the gates put the (a)/(c)/(e)/(h) redirect
routes on the X server (fetch X → 302 → X echo). That made the
hop X→X same-origin — NO strip per §2.2 — and the four checks
failed on the FIXED tree (14/18) while (b), (d), (f), (g)
passed. The echo proved it: `stripA` showed
`authorization: "Bearer a"` present at the X target while the
engine tests (genuine cross-origin hops) passed — the engine
was right; the fixture was wrong. The plan §4 shapes say
"(a) 302 main→cross", "(c) POST 303 → cross", "(e) POST 307
cross-origin": the fetch STARTS on main and the redirect goes
to the X echo, so the hop main→X IS cross-origin. The routes
were moved to the main server (`/r302-a`, `/r303-c`,
`/r307-e`, `/r302-h` → `xOrigin + '/echo-headers'`), with
OPTIONS preflight branches added to the main server (the
(a)/(c)/(e)/(h) fetches preflight against main, not X). After
the move: BiDi 18/18, CDP 17/17. The X server keeps only the
trap route `/r302-g` (X→X) plus `/echo-headers`.

### §5.5 M123 retry guard follows the converted method

The `is_safe_method(method)` retry guard in the send-error arm
now reads `cur_method`, not the parameter. Consequence: a POST
converted to GET by step 12 becomes retryable (GET is safe);
a POST that stays POST (e.g. 307) is still never retried.
This is the spec-faithful reading (the retry decision is about
the request as it will be re-sent), and it is the only
`method`/`body`/`extra_headers` reference in the loop that
changed outside the redirect branch — the request build and
the retry guard are the two consumers of the loop-owned state.

### §5.6 What stays open (not in this milestone)

Step 11; `redirect: "manual"`; CORP; the M144 §5.3 `no-cors`
over-block (plumb the real `init.mode`); CDP auth stage; M138
§5.3 (same-origin `Origin` for fetch/XHR, untainted
non-GET/HEAD); M99 §5. **CORS Tier 3 and the three-testings
re-run remain deferred, not cancelled** (El's pick was header
hygiene first).

## §6. Tallies

### §6.1 NEGCTL EXPECTATIONS — written BEFORE the negctl run (M112 precedent)

Negctl binary: the preserved M144 binary
(`~/workspace/m144-logs-v/fixed-bin/veyra-debug`, sha256
`c0be2457087748a9447aa1876c9bd0106cc3ca40b09d7fac36db0fd11b553e23`).
The M145 binary is preserved first
(`~/workspace/m145-logs/fixed-bin/veyra-debug`, sha256
`2f36741a…`) and restored byte-identical after.

**BiDi — expected 12/18 passing {1–12, 17}, failing
{11, 13, 14, 15, 16, 18}:**

- 1–8 pass: M138 behavior, present in the M144 binary.
- 9 passes: M144 item 2 (redirect-back `Origin`), present in
  the M144 binary (parent-verified 10/10 on it).
- 10 passes: M144 item 3 (credentialed-redirect block),
  present in the M144 binary.
- 11 (a) FAILS: the M144 binary never strips — `Authorization:
  Bearer a` present at the X echo.
- 12 (b) PASSES: control — same-origin 302 keeps
  `Authorization` on every tree.
- 13 (c) FAILS: the M144 binary resends POST on 303 (method
  stays POST, body + Content-Type resent).
- 14 (d) FAILS: same — POST resent on same-origin 302.
- 15 (e) FAILS: method + body kept (correct for 307), but
  `Authorization: Bearer e` leaks (step 13 missing).
- 16 (f) FAILS: Digest retry → 302 cross-origin →
  `Authorization` leaks.
- 17 (g) PASSES: trap — X→X hop, the M144 binary never
  strips, so `Authorization: Bearer g` survives (same as on
  the fixed tree; this check only fails on a `tainted`-based
  implementation).
- 18 (h) FAILS: safelisted names survive (✓) but
  `Authorization: Bearer h` leaks on both echoes (✗) — the
  check is a conjunction (§5.2 point 2).

**CDP — expected 12/17 passing {1–12, 16}, failing {11, 13,
14, 15, 17}:** same reasoning, no (f) (CDP has no auth
stage); (g) is check 16, (h) is check 17.

### §6.2 Negctl results (M144 binary — run AFTER §6.1 was written)

- BiDi: **12/18 passing**, failing exactly {11, 13, 14, 15, 16,
  18} — matches §6.1 (log:
  `~/workspace/m145-logs/negctl-cors-fetch-bidi.log`).
- CDP: **12/17 passing**, failing exactly {11, 13, 14, 15, 17}
  — matches §6.1 (log:
  `~/workspace/m145-logs/negctl-cors-fetch-cdp.log`).
- The M145 binary was restored byte-identical after negctl
  (sha256 `2f36741a…` before and after).

### §6.3 Fixed-tree tallies (builder's own runs — parent to verify)

- Builds: debug exit 0, release exit 0; 3 pre-existing
  warnings (bindings.rs:921, :942, observer.rs:215).
- Engine tests: `veyra-net --lib net_tests` 41 passed / 0
  failed (30 pre-existing + 11 new).
- Gates: cors-fetch BiDi 18/18, CDP 17/17.
- Battery: default **1707/0**, realtext **1727/0**, nodefault
  **1707/0**, stub **66/0**, true-nodefault **73/47** (baseline),
  fuzz **2000/2000, 0 panics** (slowest 13,432 µs #0), M11
  style + geometry hash tests ✓✓. Cross-check **5280/47**
  (M144: 5247/47 — delta +33 = +11 × 3 phases, exactly the 11
  new engine tests; stub +0, TND passed unchanged). TND failed
  set identical to M144 (diff shows only timing differences in
  the `result:` summary lines). Battery ran 05:17–06:08 UTC
  (~51 min — slow on shared CPU; the first attempt died
  mid-default-phase at ~05:16 in a service restart and was
  re-run from scratch, partial log discarded).
- Regressions: **172/173 as-run**, only `playwright-wikipedia.mjs`
  failing (`page.goto: Timeout 10000ms exceeded` — the known
  DEBUG 10 s flake). Release proof passed (goto 6,937 ms,
  bodyChars 146,826, title "Internet - Wikipedia"), so
  effectively **173/173**. The cors-fetch gates pass inside the
  regressions run on both drivers.
- Raw: **16/16**.
- Gate 3: **23/23**.
- Probes: BiDi modern **11/11**, CDP modern **11/11**, old probe
  **2/3 as-run** (Wikipedia 10 s DEBUG goto timeout — the same
  known flake; the same page passed in the modern CDP probe
  minutes earlier and in the release proof), effectively **3/3**.
- jscompat: **78/0/0 both** drivers.
- Binary note: `target/debug/veyra` was rebuilt by the battery's
  `cargo test` at 05:28 UTC (hash differs from the preserved
  fixed binary). No `.rs` file changed after the build, so the
  rebuild is from the identical M145 source; the preserved
  binary is intact (sha256 `2f36741a…`), and the post-battery
  suites prove the rebuilt binary is the same code — the new
  cors-fetch checks pass 18/18 on it and fail 12/18 on any
  pre-M145 binary per negctl (§6.2).

## §7. Parent verification (parent-written)

### §7.1 Parent's own tallies (= builder's, except where noted)

- Builds: debug + release exit 0, exactly the 3 pre-existing
  warnings (`veyra-js` lib, `variable does not need to be mutable`).
- Engine tests: `veyra-net --lib net_tests` 41 passed / 0
  failed (30 pre-existing + 11 new).
- Gates: cors-fetch BiDi 18/18, CDP 17/17. Negctl on the M144
  binary matches the §6.1 expectation exactly: BiDi 12/18 fail
  {11,13,14,15,16,18}, CDP 12/17 fail {11,13,14,15,17}.
- Spec: the parent re-read Fetch §4.5 steps 12+13 from the live
  text — they match the builder's quotes, no correction. The (g)
  trap is a per-hop origin-pair condition, not the M140 tainted
  flag — the gate catches it.
- Battery: default **1707/0**, realtext **1727/0**, nodefault
  **1706/1** (the 1 is the flake in §7.2), stub **66/0**,
  true-nodefault **73/47** (failed set identical to M144 —
  diff shows only timing differences in the `result:` summary
  lines), fuzz **2000/2000, 0 panics** (slowest 13,907 µs #0),
  M11 style + geometry hash tests ✓✓. Cross-check **5279/48**
  (builder 5280/47 — the −1/+1 is the single flaky probe test,
  §7.2). Battery ran 15:41–15:52 WIB (~11 min); the first
  parent attempt died mid-default at 14:04 in a service
  restart and was re-run from scratch, partial log discarded —
  the same failure mode as the builder's first attempt.
- Regressions: **173/173 as-run** — Wikipedia PASSED in the
  parent run (8,644 ms, bodyChars 146,828, title
  "Internet - Wikipedia"), so no release proof was needed
  (builder: 172/173 as-run, release proof 6,937 ms).
- Raw: **16/16**. Gate 3: **23/23**.
- Probes: BiDi modern **11/11**, CDP modern **11/11**, old probe
  **2/3 as-run** (Wikipedia 10 s DEBUG goto timeout — the known
  flake; effectively **3/3** via the regressions Wikipedia pass
  minutes earlier on the same binary). The CDP probe's first
  parent attempt died mid-flight at react-dev in a runtime
  restart (16:17 WIB recovery) and was re-run from scratch.
- jscompat: **78/0/0 both** drivers.
- Delta vs M144 battery: +11/+11/+10/+0 (nodefault +10 as-run,
  +11 effective — the flake accounts for the missing 1).

### §7.2 The one nodefault failure — flake, proven

- `layout::tests::m12_probe_layouts_stay_out_of_phases`
  panicked at `crates/veyra-layout/src/layout.rs:2752:9`
  ("this fixture runs probe layouts") in the parent nodefault
  run only.
- Evidence it is a flake, not an M145 regression: (1) it passes
  on the builder's tree (builder nodefault 1707/0); (2) it
  passed in M144's parent nodefault run; (3) it passes 3/3 on
  standalone re-runs in the same `--no-default-features`
  config; (4) the test's own comment says it passes in
  full-suite runs only because the probe counters are
  process-wide and concurrently-running tests increment them —
  the assertion reads a process-wide counter after reset, so it
  is order/parallelism-sensitive by construction; (5) M145
  touches `client.rs` fetch code, not layout.
- Recorded as 1706/1 as-run; effective nodefault 1707/0.

### §7.3 What the parent did not re-verify / limits

- The interception-override proof stays by construction +
  engine tests (§8 note) — no end-to-end gate drives an
  override header through a cross-origin redirect.
- The parent did not re-run the builder's spec-quote check
  beyond §4.5 steps 12+13; the rest of the plan's spec
  citations are taken from the builder's §6.

## §8. Notes and open follow-ups

- The (g) trap gate is now a permanent regression: any future
  strip implementation conditioned on the M140 `tainted` flag
  (instead of the per-hop origin pair) fails check 17/16.
- The interception-override proof is by construction (same
  `fetch_async` entry point, same argument) + the direct
  `fetch_raw_with_method` engine tests — there is no gate that
  drives an override header through a cross-origin redirect
  end-to-end. If a future milestone adds override-header
  coverage, this is the shape to gate.
- The M123 retry guard now follows `cur_method` (§5.5) — a
  POST→GET conversion makes the hop retryable. Worth a
  regression watch if a future flake ever implicates the
  keep-alive retry path.
- Open follow-ups (carried, unchanged): CORS Tier 3 (XHR
  `withCredentials` + unsafe-header rules; opaque/`no-cors`;
  `Response.type` opaque arm); re-run the three testings
  (re-baseline after the CORS work settles); M144 §5.3
  `no-cors` over-block; CDP auth stage (`Fetch.continueWithAuth`
  + `Fetch.authRequired`); M138 §5.3; M99 §5; Fetch §4.5 step
  11; `redirect: "manual"` / `opaqueredirect`; CORP.
