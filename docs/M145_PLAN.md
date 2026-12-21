# M145 — Fetch §4.5 steps 12+13: redirect header hygiene — Plan

## §0. Scope and order

El picked this 2026-11-28 11:48 WIB ("Gas header hygiene dulu") as
the milestone after M144, from the parent's "Apa selanjutnya" choice
(the other candidates: CORS Tier 3, re-run tiga testing — both
deferred, not cancelled). Research: `research-2026-11-27-redirect-
header-hygiene.md` (daily research 2026-11-27, read in full before
any work). Parent audit: 2026-11-28, code-level, all claims below
verified against the repo unless marked as the builder's to verify.

**What this is:** two Fetch Standard §4.5 steps Veyra never built,
both in the shared `fetch_async` redirect loop
(`crates/veyra-net/src/client.rs`):

- **Step 12 — 303 (and 301/302 + POST) → GET**: method becomes
  `GET`, body becomes null, and the four *request-body-header
  names* are deleted from the header list. Veyra today resends
  the SAME method + body on every hop (M65 comment, client.rs
  loop: "no 303→GET conversion (follow-up per plan §3.12)").
- **Step 13 — strip on cross-origin hop**: the moment one redirect
  hop changes origin, every header whose name is NOT one of the
  four CORS-safelisted names is deleted — above all
  `Authorization`. Veyra today leaks it: the loop rebuilds the
  request from scratch each hop and re-inserts ALL of
  `extra_headers` wholesale (client.rs:1035-1043), so
  `Authorization` from `fetch()` `init.headers`, from XHR
  `setRequestHeader`, and from the M68 Digest retry follows the
  redirect to the new origin — including cross-origin.

**What this is NOT:** step 11 (body non-null + source null — Veyra
has no streaming bodies, source is always a byte slice: not
reachable, do NOT gate); `redirect: "manual"` / `opaqueredirect`
(`fetch()` doesn't read `init.redirect` yet — Tier 3 note);
CORP; preflight changes; cookie rules (M140 untouched); the
`no-cors` over-block follow-up from M144 §5.3 (separate item).

## §1. Live-spec answers (builder reads BEFORE any engine code)

**HARD RULE (M139/M140/M142/M144 precedent):** read the LIVE Fetch
Standard text (fetch.spec.whatwg.org) BEFORE writing any engine
code, quote the governing steps in the eval, and if the spec
contradicts this plan, the spec wins — correct the plan on the
record. The research note's crawl (2026-11-27 02:14 UTC) is the
starting point, not a substitute for the builder's own read.

- §4.5 step 12 (L4595–4605): "If one of the following is true —
  internalResponse's status is 301 or 302 and request's method is
  POST — internalResponse's status is 303 and request's method is
  not GET or HEAD — then: 1. Set request's method to GET and
  request's body to null. 2. For each headerName of
  request-body-header name, delete headerName from request's
  header list."
- *Request-body-header name* (§2.2.2, L860–868): `Content-Encoding`,
  `Content-Language`, `Content-Location`, `Content-Type`.
  `Content-Length` is NOT in the list (hyper derives it from the
  body). Step 12 runs on same-origin redirects too — it is NOT a
  cross-origin rule.
- §4.5 step 13 (L4607–4613): "If request's current URL's origin is
  not same origin with locationURL's origin, then for each
  headerName of CORS non-wildcard request-header name, delete
  headerName from request's header list. I.e., the moment another
  origin is seen after the initial request, the Authorization
  header is removed."
- *CORS non-wildcard request-header name* = a name that is NOT one
  of the four CORS-safelisted names (§2.2.2, L753–763): `Accept`,
  `Accept-Language`, `Content-Language`, `Content-Type`. NOTE:
  this is a NAME-only list. `Range` is NOT one of the four
  (privileged, §2.2.2 L719–725) — it gets stripped.
- §4.6 step 21 (L4827–4843): `Authorization` from the auth entry
  is added PER network fetch, after redirect resolution — it is
  NOT in the request header list at redirect time, so step 13
  does not touch it. Veyra's M68 retry passes auth as an
  `extra_header`, which IS in the list — that is why gate (f)
  below asserts the strip on the retry's header.

## §2. Design (parent audit — verified against the repo)

### §2.1 The seam (one place, shared loop)

Both steps land in the `fetch_async` redirect branch
(`client.rs`, after the M144 item-3 credentialed-redirect block,
before `redirects += 1; current = target; revalidate.clear();
continue;`). Spec order: step 12 first, then step 13. Everything
needed is in scope there: the response `status`, the current
method/body, `current` (the URL that answered) vs `target` (the
locationURL), and the hop list (`hops`, M39).

### §2.2 Loop-owned mutable state (the shape of the fix)

Today `method`/`body`/`extra_headers` are function parameters,
reused unchanged every hop. The fix clones them ONCE into
loop-owned mutables before the loop and the request build uses
those:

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

### §2.3 The strip condition is NOT `tainted` (design correction)

The M140 `tainted` flag is the WRONG condition — proven by
counterexample (research §2.2): document A `fetch()`es B
(already cross-origin), B 302s to B' (same origin as B) — the
spec does NOT strip on that hop (B vs B' same origin), but
`tainted` has been true since hop 1. The correct trigger is the
per-hop origin PAIR: `origin(current) != origin(target)`.
Consequences the builder must honor:

- An initially cross-origin fetch is NOT a trigger by itself.
- Once stripped, the headers never come back, even if a later
  hop returns to an earlier origin (the latch + the owned clone
  make this structural, not a per-hop decision).
- NO strip on hop 1 (no redirect → no strip).

### §2.4 What must NOT be stripped

Engine headers are added separately AFTER the `extra_headers`
insertion (Origin M142/M144 item 2, Cookie M140, User-Agent,
`Accept: */*`) — they are NOT in `cur_headers` and step 13 must
not touch them. Edge case, one line in the plan: an author-set
`Origin` in `init.headers` IS stripped by step 13 (not a
safelisted name); after the strip the engine `Origin` insertion
applies again because no `Origin` remains in the list.

### §2.5 Name-only predicate (do NOT reuse `is_cors_safelisted_header`)

`crates/veyra-js/src/cors.rs` has `is_cors_safelisted_header(name,
value)` — name AND value (Content-Type only safelisted for three
essences; Range conditionally safelisted). Step 13 is NAME-only:
the four names stay regardless of value, `Range` goes regardless
of value. Reusing the (name, value) predicate would WRONGLY strip
e.g. `Content-Type: application/json`. Add a small name-only
predicate (e.g. `is_cors_safelisted_header_name(name) -> bool`,
four exact names, case-insensitive) next to it, with its own
unit tests. The request-body-header names for step 12 are a
second four-name set (Content-Encoding, Content-Language,
Content-Location, Content-Type) — same shape, separate predicate
or a shared name-set helper; builder chooses, parent adjudicates.

### §2.6 Leak paths (all flow through the same `extra_headers`)

Parent-verified: all three author-header sources reach
`fetch_async` as `extra_headers`, so ONE fix in the loop covers
all of them (no per-caller forks):

1. `fetch()` `init.headers` — `read_init_headers`
   (bindings.rs:4982) → hook → `fetch_async(..., &headers, ...)`
   (client.rs:917).
2. XHR `setRequestHeader` — `request_headers` per XHR
   (xhr_bindings.rs:609–616) → hook (xhr_bindings.rs:697–707).
   XHR is still same-origin-only today, but the path is the same
   once Tier 3 opens it — and `fetch()` alone proves the leak.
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
   override headers too; the builder proves it with a test or a
   gate assertion, not an assumption.

### §2.7 What stays open (not in this milestone)

Step 11; `redirect: "manual"`; CORP; the M144 §5.3 `no-cors`
over-block (plumb the real `init.mode`); CDP auth stage; M138
§5.3 (same-origin `Origin` for fetch/XHR, untainted non-GET/HEAD
— step 12's GET conversion does not close it); M99 §5.

## §3. Reproduction (repro-first, per item)

- **Step 13 leak**: engine test in `veyra-net --lib`
  (`client::tests::net_tests`, CookieServer harness): a
  `fetch()`-shaped call carrying `Authorization` + `X-Custom` +
  `Accept` to a same-origin URL that 302s cross-origin; the
  target echo endpoint records the headers it saw. MUST fail on
  the old tree (Authorization present at target) and pass after.
  The harness needs an `/echo-headers` route + a second origin
  (the M144 harness pattern: two TestServer/CookieServer
  instances, or a second port on 127.0.0.1 — a different port IS
  a different origin).
- **Step 12 conversion**: engine tests for (303 + POST →
  GET + empty body + no Content-Type), (302 + POST → GET,
  same-origin), (307 + POST → POST preserved). MUST fail on the
  old tree (method + body resent unchanged) and pass after.
  Toggle-off repro is acceptable where a direct old-tree run is
  awkward (M144 items 2+3 precedent) — but the leak repro above
  runs directly against the old tree first.
- **Gate (g) trap**: the A→B→B' chain MUST be a gate check, not
  just an engine test — it is the check that catches a naive
  `tainted`-based implementation. On the old tree it fails
  (Authorization stripped at B' or present at B — either way the
  assertion differs from the spec shape); the builder records
  the exact old-tree behavior in the eval before the fixed run.

## §4. Gates

Extend the cors-fetch gates IN PLACE
(`puppeteer-cors-fetch-bidi.mjs`,
`playwright-cors-fetch.mjs` — the two-origin fixture + echo
pattern already exists there): **10 → 18 checks BiDi, 10 → 17
checks CDP**. The eight new checks (research §4, shapes (a)–(h)):

- (a) `fetch()` + `Authorization` → 302 main→cross → target:
  `Authorization` ABSENT, `X-Custom` ABSENT, `Accept` PRESENT.
- (b) Control, same-origin: 302 main→main → `Authorization`
  PRESENT.
- (c) POST 303 → cross: method `GET`, body EMPTY,
  `Content-Type` ABSENT, `Authorization` ABSENT.
- (d) POST 302 same-origin: method `GET`, `Content-Type` ABSENT
  (step 12 runs same-origin too — the most likely trap).
- (e) POST 307 cross-origin: method stays `POST`, body INTACT,
  `Authorization` ABSENT (step 13 only).
- (f) Digest: 401 → retry → 302 cross-origin → `Authorization`
  ABSENT at target. **BiDi-only** — CDP has no auth stage
  (`Fetch.continueWithAuth` doesn't exist; same reason as M144
  check 20 and the M64 auth gates). The CDP twin has 17 checks.
- (g) Chain A→B→B' (B' same origin as B): `Authorization`
  PRESENT at B' — catches a `tainted`-based implementation.
  Needs a THIRD origin in the fixture (a second 127.0.0.1 port
  counts).
- (h) `Content-Type: text/plain` (safelisted) STILL PRESENT
  after a cross-origin strip; `Content-Language` too.

Fixture needs: an `/echo-headers` endpoint on each origin (echoes
the request method, body length, and the headers the target saw),
plus redirect routes for the shapes above. The 302s in the
cors-fetch fixture already carry ACAO `*` where the module CORS
check needs it (M144 §5.6) — a `fetch()`-driven gate does not
need module CORS, but the responses must still pass the M138
fetch CORS check on the final hop (ACAO `*` on the echo
targets). Twins stay identical (diff after edit; only
pre-existing driver-specific parts differ, plus check (f)).

Negctl expectations written in the eval BEFORE the fixed-tree
run (M112 precedent). Negctl binary: the preserved M144 binary
(`~/workspace/m144-logs-v/fixed-bin/veyra-debug`, sha256
`c0be2457…`) — the M144 binary is the "old tree" for this
milestone. ALL eight new checks FAIL on it by design (it leaks
Authorization and never converts 303); the old checks keep
their M144 negctl set {9,10} on cors-fetch. Any check whose
negctl verdict differs from its written expectation means the
GATE (or plan) is wrong, not the engine.

Engine tests for every engine item (step 12 conversion set +
step 13 strip set + name-only predicate tests). Regression count
stays **173** (all checks live inside existing gate scripts
already in the globs).

## §5. Implementation order

1. Live-spec read (§1) + repro-first (§3).
2. Step 13 (latch + name-only predicate + owned `cur_headers`).
3. Step 12 (`cur_method`/`cur_body` mutables).
4. Gates (a)–(h) + fixture.
5. Negctl (expectations first, M144 binary).
6. Full suites: battery, regressions, raw, Gate 3, probes,
   jscompat.

## §6. Seams (hard)

- Shared `fetch_async` redirect branch ONLY — no per-caller
  forks (fetch/XHR/modules/navigation all share it).
- `cur_method`/`cur_body`/`cur_headers`/`stripped` are the ONLY
  new loop state; no second channel, no trait changes.
- No `tainted` reuse for the step-13 trigger (the §2.3
  counterexample is the adjudication test).
- No preflight, cookie (M140), or `Origin` (M142/M144) changes
  except through the shared loop.
- No JS/bindings changes expected (one file `client.rs` + tests
  + gates); if a bindings change proves necessary, the builder
  stops and records it — it does not smuggle it in.

## §7. Parent verification (empty — for the parent)

## §8. Notes and open follow-ups

- CORS Tier 3 (deferred, not cancelled) — XHR
  `withCredentials` + unsafe-header rules; full credentials;
  opaque/`no-cors`; `Response.type` opaque arm. Steps 12+13
  unblock its XHR half (a cross-origin XHR 302 would otherwise
  leak the author's `Authorization`).
- Re-run tiga testing (deferred, not cancelled) — re-baseline
  after the CORS work settles, so it measures the finished state.
- M144 §5.3 `no-cors` over-block (plumb the real `init.mode`
  through the hook); CDP auth stage; M138 §5.3; M99 §5.
