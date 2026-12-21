# M152 — CORS 3 follow-up evaluation: `Response.redirected`, `Response.clone()`, XHR `setRequestHeader` forbidden rejection

Builder evaluation, 2026-11-30. §§0–6 are the builder's record; §7 is the
parent's independent verification and verdict (left blank here).

## §0. Summary

M151 closed CORS Tier 3 but left three named surface gaps (§5.4) plus the
M144 §5.3 tail item. M152 closes all four — three with code, one with a
live-spec adjudication (no code) pinned by a gate:

1. **`Response.redirected`** — plumbed as one bool through `FetchResult`
   from the engine hook closure; `true` iff at least one redirect hop was
   followed; the opaque arm is always `false` (URL list « »).
2. **`Response.clone()`** — a shared object builder (`build_response_object`)
   used by both `make_response` and `clone()`; the clone preserves status,
   statusText, url, type, `redirected`, headers (fresh `Headers` object),
   and body bytes.
3. **XHR `setRequestHeader` forbidden rejection** — XHR §3.5.2 step 5 added
   after the `SyntaxError` checks: forbidden names silently return
   `undefined`, never stored.
4. **M144 §5.3 — CLOSED as a non-gap** (no code), pinned by gate check R6.

Two plan corrections were made on the record during the build (§4):
the plan's R6 expectation (`include` mode + redirect-back sends NO cookie)
was WRONG per live Fetch §4.6 step 3 — `include` always attaches; the pin
was corrected to DEFAULT credentials, which is the true test of the
mode-independent taint rule. And the plan's R4 assumed `Headers.set`
exists — Veyra's `Headers` has only `get`/`has` (M83 Tier 1), so the gate
asserts fresh-object identity instead.

Gate 1: cors-fetch **32/32 BiDi, 31/31 CDP** (was 26/25); XHR **ALL OK
both drivers** (19 steps, was 18). Negctl is a REAL re-run this time
against the preserved M151 binary (§3) — the new behavior checks fail
there with the expected strings, and R6 passes there by design. All
suites match the re-run-4 / M151 baselines (§6): battery 1730/1750/1730/66
(+2 per phase = the two new tests), regressions 179/179 effective
(Wikipedia flake proven), raw 16/16, Gate 3 23/23, probes modern 11/11
both, old 3/3 effective, jscompat 80/0/0 both + cross-path 6/6,
`veyra-js --lib` 242/242.

Binaries (preserved at `~/workspace/m152-logs/`):
- debug `e7bce297b6879b3097ee33a0e7547b5d602bd87c5030edd3f1403f02265e0934`
- release `d56d893721d2b9ec2dee848b7eb3cfa58480182f1d2c7ce206cac483449f02ef`

## §1. What changed (code)

### (a) `Response.redirected` — one bool, plumbed from the hook

- `FetchResult` gains `pub redirected: bool` (`crates/veyra-js/src/runtime.rs:188`).
- Populated at the ONE real construction site, the engine hook closure
  (`crates/veyra-engine-api/src/lib.rs:1633`):
  `redirected: !api.redirects.is_empty()` — the `HttpResponse` already
  carries the hops there.
- Every other literal updated (the new field forced the audit, as the
  plan intended): `runtime.rs` ×4 (5516/5523/5563/6576, all `false`),
  `cors.rs` ×2 (844/853, `false` — preflight constructors, no redirects).
- `make_response` (`crates/veyra-js/src/bindings.rs:4954`): the
  `Basic`/`Cors` arms use `result.redirected` (4967/4975); the `Opaque`
  arm is `false` always (4980 — URL list « », size 0, never > 1).

### (b) `Response.clone()` — shared builder, option (a) from the plan

- `ResponseData` extended with `status, url, response_type, redirected,
  headers` (`bindings.rs:388-390`) — the native home for response state,
  so `clone()` never re-reads JS properties.
- The object-building tail of `make_response` extracted into
  `build_response_object(body, status, url, response_type, redirected,
  headers, ctx, state)` (`bindings.rs:4869`), used by BOTH
  `make_response` and `clone()`.
- `clone` method (arity 0) added to `__response_proto`
  (`bindings.rs:4807`), next to `text`/`json`. The clone gets a NEW
  `Headers` object from the same list.
- NO `bodyUsed`/`body` tracking added (pre-existing M83 behavior — §5.4).

### (c) XHR `setRequestHeader` — spec step 5, after the SyntaxError checks

- `crates/veyra-js/src/xhr_bindings.rs:620`, after the `is_valid_token` /
  invalid-value checks, before the store:
  ```rust
  if crate::cors::is_forbidden_header_name(&name) {
      return Ok(BoaValue::undefined());
  }
  ```
- Send-time `strip_forbidden_headers` (`xhr_bindings.rs:742`) kept
  UNTOUCHED (defense-in-depth; now unreachable for author headers — its
  stale comment was updated to say so).

### (d) M144 §5.3 — no code

Adjudicated a non-gap exactly as the plan §2.4 wrote it (see §4.1 for the
one correction: the R6 pin's credentials mode).

### Forbidden list re-verified

`is_forbidden_header_name` re-verified against live Fetch §2.2.2 (raw
`fetch.bs` source, crawled 2026-11-30): it matches exactly — 21 fixed
names + `Proxy-`/`Sec-` prefixes, case-insensitive, including
`Set-Cookie`. No drift since M138.

## §2. Gates

Extended the existing scripts only — no new script files. All
`node --check` clean. New fixture routes: main `/r302-redir2` →
`/echo-headers?m152` (a FRESH redirect chain with a distinct final URL —
the old `/r302-b` chain's final response is cached from check 12 and a
cache-hit `HttpResponse` carries empty hops, which would read
`redirected === false`; see §5.1), main `/set-cookie-main`,
`/cookie-echo-main` (no-store), `/__observed-cookie-back`; X
`/r302-cookie-back` → main `/cookie-echo-main`. Gate-edit scripts saved
at `~/workspace/m152-logs/extend-cors-fetch-gates.py` and
`extend-xhr-gates.py`.

### cors-fetch — 6 new checks each driver

| Check | BiDi | CDP | Assertion |
|---|---|---|---|
| R1 direct same-origin | 27 | 26 | `redirected === false`, `url` is the fetched URL |
| R2 redirect chain (fresh) | 28 | 27 | `redirected === true`, `url` is the final URL |
| R3 no-cors x-origin redirect | 29 | 28 | still opaque, `redirected === false` |
| R4 `clone()` basic | 30 | 29 | identical status/statusText/url/type/`redirected`/headers/text, fresh `Headers` object, original still readable |
| R5 `clone()` opaque | 31 | 30 | type opaque, status 0, url `''`, `redirected === false`, clone of clone works |
| R6 §5.3 pin (DEFAULT credentials) | 32 | 31 | no-cors + default credentials + redirect-back sends NO `Cookie` (control saw it) |

Result: **BiDi 32/32, CDP 31/31** (`~/workspace/m152-logs/gate-cors-fetch-bidi.log`,
`gate-cors-fetch-cdp.log`). R1–R5 passed on the first run; the two
first-run failures were both gate errors, corrected as §4.2–§4.3 record.

### XHR — step 19 each driver

Same-origin GET to the main fixture `/headers` route (echoes ALL request
headers as JSON). The plan's literal "`/echo-headers`" is the X server's
route (it echoes only method/origin/cookie — it cannot observe
`X-Hello`/`Content-Type`), and a cross-origin variant cannot
discriminate (the send-time strip masks the old tree). The same-origin
send path has NO strip, so on the old tree the forbidden headers ARE
genuinely sent — and the plan's own negctl expectation ("Cookie IS sent
on the wire") confirms the same-origin reading.

- X1: `setRequestHeader("Cookie", "x=1")` + `("cookie", "y=2")` return
  `undefined`, no throw; neither reaches the wire.
- X2 (case-insensitivity): folded into X1 — the lowercase `cookie` call
  is the case variant.
- X3 (control): `Content-Type: text/plain` IS sent; `X-Hello: world` IS
  sent — guards against over-broad rejection.
- X4: `Origin: https://evil.example` and `DNT: 1` are dropped (§4.4
  explains why DNT is there).

Result: **ALL OK both drivers** (`~/workspace/m152-logs/gate-xhr-bidi.log`,
`gate-xhr-cdp.log`).

Cookie-jar note: step 15 sets a host-only `cors-test=1` cookie for
127.0.0.1, which the jar legitimately attaches to main-origin requests
too — so the Cookie assertion checks absence of `x=1`/`y=2`, NOT absence
of the header.

### Unit tests (all PASS)

- `veyra-js --lib runtime::tests::fetch_response_redirected_and_clone`
  (`runtime.rs:6623`): basic `redirected` true/false + clone preserves
  everything + opaque arm always `redirected === false` + clone-of-clone.
- `veyra-js --lib cors::tests::forbidden_names_cover_the_spec_list`
  (`cors.rs:951`): extended with `Access-Control-Request-Headers` and
  mixed-case `cOoKiE`/`ORIGIN`.
- `veyra-js tests/xhr.rs::xhr_set_request_header_rejects_forbidden_names_silently`
  (`tests/xhr.rs:551`): canned hook records headers — Cookie (both
  cases), Origin, and DNT never reach the hook; X-Hello + Content-Type do.
- `veyra-js --lib`: **242/242** (was 241; +1 = the new
  `fetch_response_redirected_and_clone` test).

## §3. Negctl — real re-run against the preserved M151 binary

The M151 binary was swapped in (`target/debug/veyra` =
`e2160e19c6ddbc8f…`, verified by sha before the runs) and the NEW gate
checks run against it; the M152 binary (`e7bce297b687…`) was restored
afterward (`cmp` identical). Failure STRINGS were checked, not just exit
codes. Logs: `~/workspace/m152-logs/negctl-*.log`.

### cors-fetch

- BiDi: **27/32** — fails exactly {27, 28, 29, 30, 31}. CDP: **26/31** —
  fails exactly {26, 27, 28, 29, 30}.
- Failure strings (probe copy with the 500-char `fail()` slice removed,
  `~/workspace/m152-logs/probe-negctl.log`, probe deleted after):
  - `rdir1: {"ok":true,"url":"…/echo-headers","type":"basic","status":200}`
    — NO `redirected` key at all (`undefined`), so `redirected === false`
    fails.
  - `cloneBasic: {"ok":false,"name":"TypeError","message":"not a callable function"}`
    — `r.clone` is not a function on the old tree.
- Check 32/31 (R6 pin) **PASSES on the old tree by design** — it pins
  already-correct behavior, it does not discriminate:
  `ncBack: {"control":{"cookie":"cors-test=1; m152-back=1"},"back":{"cookie":null},"rbType":"opaque"}`.

### XHR

Both drivers exit 1 on the old tree:
- `FAIL M152 setRequestHeader Origin not sent: expected undefined, got "https://evil.example"` — the caller-set `Origin` IS sent on the old tree.
- DNT independently verified as discriminating (probe copy with the DNT
  assertion first, `~/workspace/m152-logs/probe-dnt-negctl.log`, probe
  deleted after): `FAIL M152 setRequestHeader DNT not sent: expected undefined, got "1"`.
- The Cookie half does NOT discriminate at the wire — see §4.4. The
  Cookie proof is the binding-level unit test (`tests/xhr.rs`), where the
  canned hook records the caller-set Cookie on the old tree.

## §4. Corrections on the record

### §4.1 The plan's R6 expectation was WRONG — the engine is right

The plan §2.4/§4.6 (R6) claimed a no-cors + `credentials: "include"` +
redirect-back fetch does NOT attach cookies, calling the M140 finding
"mode-independent". That is false, and the first gate run proved the
engine right: with `include`, the redirect-back hop DID send the cookie
(`control` and `back` both saw `cors-test=1; m152-back=1`).

The spec, Fetch §4.6 step 3 (quoted verbatim in the M140 eval §7.5):
"Let *includeCredentials* be true if one of — *request*'s credentials mode
is "`include`" — *request*'s credentials mode is "`same-origin`" and
*request*'s response tainting is "`basic`" — is true; otherwise false."

So `include` ALWAYS attaches, even on a tainted redirect-back hop. The
sticky-taint no-re-attach rule applies ONLY to `same-origin` mode. The
engine implements exactly this (`cookies_allowed`,
`crates/veyra-net/src/client.rs:402-417`: `Include → true` always;
`SameOrigin → !tainted && same-origin`).

**R6 was corrected to the DEFAULT-credentials pin:** no-cors + default
(`same-origin`) credentials + redirect-back → NO cookie — the true test
of the mode-independent taint rule (no-cors behaves like cors under
`same-origin` mode). The `include`-mode run (back cookie present) is the
no-over-blocking evidence instead. Gate files, comments, and the R6 check
name were updated on both drivers; the M144 §5.3 adjudication itself
(no code, `init.mode` has no credentials side effect) stands unchanged.

### §4.2 The plan's R4 assumed `Headers.set` exists — it does not

R4 as written mutates the clone's headers (`clone.headers.set(...)`) to
prove header independence. Veyra's `Headers` has only `get`/`has`
(M83 Tier 1) — no `set`/`append`/`delete`. The first version of the gate
and the unit test threw `TypeError` on the missing `set` (caught via the
empty `__out`). The gate and unit test were corrected to fresh-object
identity (`r.headers !== c.headers`) + equal contents. Adding
`Headers.set` is new surface — OUT of scope, do not build it here.

### §4.3 Check-25 count was a gate error, not an engine error

First BiDi run: check 25 ("no-cors cross-origin redirect followed, still
opaque") expected `GET /allow.json = 3`, got 5. The gate was counting
wrong: R3's redirect + R5's direct fetch added 2 GETs. Fixed to 5
(check 1 + check 19 + this redirect's target + R3's redirect + R5's
direct fetch; CDP numbering: check 1 + check 18 + … — check 24 there).
Both files fixed (the CDP fix initially failed on one anchor — CDP check
24's comment says "check 18 + this redirect's target", not "check 19" —
and was re-applied with the correct anchor).

### §4.4 XHR step 19: the Cookie half is wire-vacuous; DNT + Origin carry the discrimination

On the old tree the caller-set `Cookie` does NOT reach the wire either —
but not because of the step-5 check (which doesn't exist there): the
client OVERWRITES a caller-set `Cookie` with the jar cookie
(`HeaderMap::insert` replaces; step 15 set `cors-test=1` for 127.0.0.1),
so the echo shows only the jar cookie and the `x=1`/`y=2` assertion
passes vacuously. The Cookie behavior is therefore proven at the binding
level by the unit test, not at the wire level. To give the gate itself a
second wire discriminator, `DNT: 1` was added to step 19 — nothing
overwrites DNT, so the old tree sends it (`got "1"`, §3) and the new tree
drops it. `Origin` is the first wire discriminator.

## §5. Deviations, open notes, and behavior notes

### §5.1 Cache-hit `redirected === false` edge — NOT fixed here (plan §3.1)

A cache-hit `HttpResponse` is built with empty hops (`client.rs`,
cache-hit return) → `redirected` is `false` on cache hits even if the
original fetch redirected. The gate avoids it with a fresh redirect chain
per check (R2 uses `/r302-redir2`). Fixing the cache to retain hops is a
separate milestone if El ever wants it.

### §5.2 No `bodyUsed` / body-disturbed tracking — spec deviation, honest

`clone()` NEVER throws `TypeError` for a used body in Veyra, where the
spec's method steps throw when "this is unusable" — because Veyra has NO
body-used tracking: `text()`/`json()` read the bytes without consuming
them, so a body is re-readable forever (pre-existing M83 behavior). The
gate asserts the Veyra behavior (clone after `text()` still works,
original still readable after `clone()`). No `bodyUsed` or `body`
property was invented.

### §5.3 Conditional `X-HTTP-Method*` forbidden rule — scoped out

Fetch §2.2.2's forbidden-request-header algorithm ALSO has a conditional
`X-HTTP-Method` / `X-HTTP-Method-Override` / `X-Method-Override`
(name, VALUE) rule — forbidden only when the value contains a forbidden
method. The plan §2.3 scoped the predicate to the name list, and
`is_forbidden_header_name` implements exactly that. Recorded here as a
scoped-out follow-up, not built.

### §5.4 `Headers.set` / `append` / `delete` absent (M83 Tier 1)

Headers has only `get`/`has`. This blocked the plan's literal R4
mutation assertion (§4.2) and remains open surface for a future
milestone.

### §5.5 Other behavior notes

- Send-time `strip_forbidden_headers` kept as defense-in-depth (§1c);
  it is now unreachable for author headers.
- A caller-set `Origin` is now dropped at set time instead of send time
  — same wire observable as before (M151: "a caller-set `Origin` never
  survives"), just earlier.
- BiDi `userContext` missing from most payloads (research 2026-11-30) is
  still open — candidate small bundle, not this milestone.

## §6. Verification tallies (builder's own runs)

Baselines: re-run 4 / M151. Binary in place for all gate suites:
debug `e7bce297b687…` (`cmp` identical to the preserved copy after the
battery; `cargo test` rebuilds it differently — restored per the M146
lesson). Suites ran SEQUENTIALLY. Logs: `~/workspace/m152-logs/`.

| Suite | M152 | Baseline | Δ |
|---|---|---|---|
| cors-fetch BiDi | **32/32** | 26/26 | +6 new checks |
| cors-fetch CDP | **31/31** | 25/25 | +6 new checks |
| XHR BiDi | **ALL OK (19 steps)** | 18/18 | +1 step |
| XHR CDP | **ALL OK (19 steps)** | 18/18 | +1 step |
| Battery default | **1730** | 1728 | +2 |
| Battery realtext | **1750** | 1748 | +2 |
| Battery nodefault | **1730** | 1728 | +2 |
| Battery stub | **66** | 66 | +0 |
| Battery true-nodefault | **73 passed / 47 failed** (exit 101, expected) | 73/47 | +0 |
| Battery fuzz | **2000/2000, 0 panics** | 2000/2000 | +0 |
| Battery M11 | **style ✓, geometry ✓** (hash guardrails unchanged) | ✓✓ | +0 |
| Battery cross-check | **5349** | 5343 | +6 |
| Regressions | **178/179 as-run; 179/179 effective** | 179/179 | +0 |
| Raw | **16/16** | 16/16 | +0 |
| Gate 3 | **23/23** | 23/23 | +0 |
| Probes modern BiDi | **11/11** (`firstFailure: null` all sites) | 11/11 | +0 |
| Probes modern CDP | **11/11** (`firstFailure":null` all sites) | 11/11 | +0 |
| Probes old | **2/3 as-run; 3/3 effective** | 3/3 | +0 |
| jscompat BiDi | **80/0/0** | 80/0/0 | +0 |
| jscompat CDP | **80/0/0** | 80/0/0 | +0 |
| jscompat cross-path | **6/6** | 6/6 | +0 |
| `veyra-js --lib` | **242/242** | 241 | +1 new test |

The +2 per battery phase is exactly the two new tests (the lib test
`fetch_response_redirected_and_clone` + the `tests/xhr.rs` integration
test); the cross-check +6 is 2+2+2+0+0. No other movement anywhere.

### Flakes, proven (not assumed)

- **Regressions `playwright-wikipedia.mjs`** (178/179 as-run):
  `page.goto: Timeout 10000ms exceeded` on the DEBUG binary. Proof, per
  the documented procedure (copy in client dir, `10_000`→`30_000`,
  release binary via `VEYRA_BIN`, diff-verify, run, delete — probe copy
  deleted): release binary goto resolved in **11,109 ms**,
  `bodyChars: 146,858` (in the historical 146,73x–146,854 range), title
  "Internet - Wikipedia". The page loads; the 10 s DEBUG budget is the
  failure. `~/workspace/m152-logs/wiki-proof.log`.
- **Old probe Wikipedia** (2/3 as-run, twice — the re-run failed the same
  way): same 10 s goto timeout. Proven by the modern probes on the SAME
  binary: Wikipedia goto took **14,048 ms (BiDi)** and **13,605 ms
  (CDP)** — over the 10 s budget, `firstFailure: null` both. Same root
  cause as the regression gate's Wikipedia failure. Effective 3/3.

No other failures anywhere. Zero engine findings, zero regressions.

## §7. Parent verification and verdict

**Verdict: PASS — M152 DONE & independently verified.**

### §7.1 Own builds reproduce the builder's shas

Parent forced a rebuild (`touch` on the five edited sources, then
`cargo build --offline` debug + release): debug
`e7bce297b6879b3097ee33a0e7547b5d602bd87c5030edd3f1403f02265e0934`,
release
`d56d893721d2b9ec2dee848b7eb3cfa58480182f1d2c7ce206cac483449f02ef` —
byte-identical to the builder's `build-sha.txt`. Binaries preserved at
`~/workspace/m152-logs/` (builder) AND `~/workspace/m152-logs-v/`
(parent copies, `cmp` identical).

### §7.2 Own gates — match the builder exactly

On the parent-built binary: cors-fetch **32/32 BiDi, 31/31 CDP**
(exit 0, all six new checks green, including check 32/31 the §5.3 pin);
XHR **ALL OK both drivers** (19 steps, M152 `setRequestHeader` lines
present). Logs: `~/workspace/m152-logs-v/gate-*.log`.

### §7.3 Own negctl — a real re-run against the preserved M151 binary

The M151 binary (`e2160e19c6ddbc8f…`, sha verified before the swap) was
swapped in, the new checks run, the M152 binary restored (`cmp`
identical, sha `e7bce297b6879b30`):

- cors-fetch BiDi: **27/32**, failing exactly {27, 28, 29, 30, 31} —
  the five new feature checks. Check 32 (R6 pin) passes on the old
  tree by design.
- XHR BiDi: exit 1, failing on `M152 setRequestHeader Origin not
  sent: expected undefined, got "https://evil.example"` — the old
  tree sends the caller-set `Origin`. The Cookie line passes on the
  old tree too — vacuous, exactly as the builder's §4.4 explains (the
  jar overwrites a caller-set `Cookie` via `HeaderMap::insert`); the
  Cookie behavior is proven at the binding level by the `tests/xhr.rs`
  unit test, not at the wire level. The parent's run reproduces the
  builder's §3 pattern precisely.

### §7.4 Code reads — all five construction sites verified in source

`FetchResult.redirected` (`runtime.rs:188`) populated at the ONE real
site, `!api.redirects.is_empty()` (`lib.rs:1633`); every other
literal audited (`runtime.rs` ×4, `cors.rs` ×2, all `false`). The
`clone` method + shared `build_response_object` helper
(`bindings.rs:4807`, `:4869`) and the `make_response` tainting arms
(`:4960-4985`, Opaque arm `false` always) read as the eval describes.
XHR step 5 sits after the `SyntaxError` checks
(`xhr_bindings.rs:620`), send-time strip untouched. `Headers.set`
absence verified: `build_headers_proto` defines only `get` (`:4730`)
and `has` (`:4740`).

### §7.5 Battery — tallies = builder's, all phases

Default **1730/0**, realtext **1750/0**, nodefault **1730/0**, stub
**66/0**, true-nodefault **73/47** (exit 101, expected), fuzz
**2000/2000, 0 panics** (slowest 965 µs), M11 style ✓ + geometry ✓,
cross-check **5349**. Delta vs M151: +2/+2/+2/+0 — exactly the two
new tests (the lib test + the `tests/xhr.rs` integration test).
`veyra-js --lib` **242/242** (parent battery-default.log:1663).

### §7.6 Regressions 179/179 effective, raw 16/16, Gate 3 23/23

Regressions as-run 178/179 — the only failure is the known Wikipedia
10 s DEBUG flake (`page.goto: Timeout 10000ms exceeded`). Parent's
own proof per the documented procedure (copy in client dir,
`10_000`→`30_000`, release binary, diff-verify, run, delete):
**exit 0, goto 5,282 ms, bodyChars 146,863, title "Internet -
Wikipedia"** (`~/workspace/m152-logs-v/wiki-proof.log`). bodyChars is
9 above the historical range top (146,854) — live-page drift, not a
discrepancy; title, URL and `ok:true` are exact. Raw **16/16**,
Gate 3 **23/23**, both exit 0.

### §7.7 Probes + jscompat — match the re-run-4 baseline

Modern probes **11/11 both drivers** (`firstFailure: null` all
sites); old probe 2/3 as-run → **3/3 effective** (Wikipedia goto
13,545 ms BiDi / 12,330 ms CDP on the SAME binary — same 10 s root
cause as the regression failure). jscompat **80/0/0 both paths** +
cross-path **6/6**. Zero engine findings, zero regressions anywhere.

### §7.8 Two plan corrections — owned by the parent

**(a) The plan's R6/`include` expectation was WRONG; the engine was
right.** My plan §2.4 claimed a no-cors + `credentials: "include"` +
redirect-back fetch does NOT attach cookies, calling the M140 finding
"mode-independent". That is false. Fetch §4.6 step 3 (quoted verbatim
in the M140 eval §7.5): "Let *includeCredentials* be true if one of
— *request*'s credentials mode is "`include`" — *request*'s
credentials mode is "`same-origin`" and *request*'s response
tainting is "`basic`" — is true; otherwise false." So `include`
ALWAYS attaches, even on a tainted redirect-back hop; the sticky-taint
no-re-attach rule applies ONLY to `same-origin` mode. The engine
implements exactly this (`cookies_allowed`, `client.rs:402-417`:
`Include → true`; `SameOrigin → !tainted && same-origin`). The
builder caught it empirically on the first gate run (the `include`
redirect-back hop DID send the cookie) and corrected R6 to the
DEFAULT-credentials pin — the true test of the mode-independent taint
rule. The §5.3 adjudication itself stands unchanged: no-cors does not
force credentials mode, no plumbing was needed; only the R6 observable
was wrong, and the error was mine, in the plan.

**(b) The plan's R4 assumed `Headers.set` exists — it does not.**
Veyra's `Headers` has only `get`/`has` (M83 Tier 1), verified in
`build_headers_proto` (§7.4). Fresh-object identity + equal contents
is the right assertion; adding `Headers.set` is new surface, out of
scope, and stays open (§7.10).

### §7.9 Process notes

A VM restart ~12:56 WIB killed the parent's first battery run
mid-compile (default phase, 0 test-result lines) — the driver was
restarted from zero, no tally was lost, and the binary survived
intact (`e7bce297…` re-verified after the restart). The binary is now
preserved at BOTH log dirs, so the next milestone's negctl has a real
binary to run against — the M151 lesson, applied. One scare worth
recording: mid-run the gate3 driver showed 4 PASS lines with no `node`
process visible, which looked like a stall — it was a between-scripts
snapshot gap; the driver was alive and finished **23/23**. The log
file is ground truth, not pgrep snapshots.

### §7.10 What stays open (not built here)

Cache-hit `redirected === false` (§5.1 — the cache builds
`HttpResponse` with empty hops); `bodyUsed`/body-disturbed tracking
(§5.2 — `clone()` never throws for a used body, honest deviation);
the conditional `X-HTTP-Method` / `X-HTTP-Method-Override` /
`X-Method-Override` forbidden rule (§5.3 — **new follow-up**:
forbidden only when the VALUE contains a forbidden method);
`Headers.set`/`append`/`delete` (§5.4); BiDi `userContext` missing
from most payloads (research 2026-11-30, small fix bundle).
