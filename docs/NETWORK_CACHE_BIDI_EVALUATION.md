# M62 — BiDi cache control: `network.setCacheBehavior` + `page.setCacheEnabled()`

Status: **IN PROGRESS** (builder report; §7 is the parent's)

## §1 — Scope

Cache bypass works over BiDi: the raw command
`network.setCacheBehavior {contexts?, cacheBehavior:
"default" | "bypass"}` plus Puppeteer's
`page.setCacheEnabled(false)` (which drives it) both land on
the engine's existing per-tab cache flag (M50).

**Step 0 probe** (`~/workspace/m62-logs/step0-probe.log`,
run against the pre-M62 debug binary): the gap, verbatim.

- `network.setCacheBehavior {contexts: ["2"], cacheBehavior:
  "bypass"}` → `error` / `unknown method` / `unknown method:
  network.setCacheBehavior`.
- `network.setCacheBehavior {cacheBehavior: "bypass"}` (no
  contexts) → same `unknown method`.
- `network.setCacheDisabled {cacheDisabled: true}` → `error` /
  `unknown method` / `unknown method:
  network.setCacheDisabled`.
- Puppeteer `page.setCacheEnabled` exists (`function`), and
  `page.setCacheEnabled(false)` throws:
  `Protocol error (network.setCacheBehavior): unknown method
  unknown method: network.setCacheBehavior`.

That last line independently confirms the plan's §1: over a
pure-BiDi connect Puppeteer sends `network.setCacheBehavior`,
not `setCacheDisabled`.

**Spec verification (read, not guessed).** W3C WebDriver BiDi,
Working Draft 2026-06-22
(`https://www.w3.org/TR/2026/WD-webdriver-bidi-20260622/`),
§7.5.5.12 "The network.setCacheBehavior Command":

```
*network.SetCacheBehaviorParameters* = {
  *cacheBehavior*: *"default"* / *"bypass"*,
  ? *contexts*: [+browsingContext.BrowsingContext]
}
*network.SetCacheBehaviorResult* = EmptyResult
```

Remote-end steps: with no `contexts`, set the *default cache
behavior* and clear the navigable cache behavior map (global);
with `contexts`, set the per-navigable entries. Result is
`EmptyResult` — the reply is `{}`.

**There is no BiDi `network.setCacheDisabled`.** Verified two
ways: (1) the `NetworkCommand` CDDL lists only
`AddIntercept`, `ContinueRequest`, `ContinueResponse`,
`ContinueWithAuth`, `FailRequest`, `ProvideResponse`,
`RemoveIntercept`, `SetCacheBehavior`; (2) a find for
`setCacheDisabled` over the whole spec text returns zero
matches. It is a CDP-only name. It stays `unknown method`
honestly — no alias was invented to match the option's label
(a Gate 0 test pins this).

**Driver verification (Puppeteer-core 25.16.0, read from the
installed source — matches the plan's §1 exactly).**
`bidi/Page.js:560` `setCacheEnabled(enabled)`: when
`!this.#browserContext.browser().cdpSupported` (false for a
pure-BiDi connect, `bidi/Browser.js:188`), it awaits
`this.#frame.browsingContext.setCacheBehavior(enabled ?
'default' : 'bypass')` and returns; the CDP
`Network.setCacheDisabled` send below it only runs with a CDP
connection. `bidi/core/BrowsingContext.js:364`
`setCacheBehavior(cacheBehavior)` sends
`network.setCacheBehavior {contexts: [this.id],
cacheBehavior}`, typed `'default' | 'bypass'`
(`BrowsingContext.d.ts:105`). A grep for
`network.setCacheDisabled` over `bidi/` returns nothing.

## §2 — Design

### §2.1 The BiDi arm (new, `veyra-bidi` only)

New dispatch arm `"network.setCacheBehavior"` in
`crates/veyra-bidi/src/dispatch.rs` (next to the other
`network.*` arms), implemented by
`network_set_cache_behavior` (same file):

- Session required (same `invalid_session_id` shape as
  `network.addIntercept`).
- `cacheBehavior` required, must be a string, must be
  `"default"` or `"bypass"` — anything else (missing,
  non-string, `"off"`) → `invalid argument`.
- `contexts` optional. Absent = all live targets (the M60
  `addIntercept` rule — the engine flag is per-tab, so the
  spec's global case is applied target by target). Each entry
  must be a context-id string resolving to a live target via
  the same `get_target` shape as `addIntercept`; unknown →
  `no such browsing context`.
- `"bypass"` → `EngineActor::set_cache_disabled(target,
  true)`; `"default"` → `set_cache_disabled(target, false)`.
  Reply `{}`.
- No new session state: the flag lives in the engine per tab.
  A tab created AFTER the command defaults to cache enabled
  (the client re-sends per context; Puppeteer calls
  `setCacheBehavior` per page). No auto-arming — plan §2.2.
- Synchronous, no pause, no pump involvement:
  `is_network_decision` does NOT gain it (it is not a
  decision — the M60 pump lesson does not apply). Normal
  dispatch path, like `network.getData`.

### §2.2 What the flag already did — and the two engine findings

The engine flag (`Engine::set_cache_disabled_for_tab`,
`cache_disabled_tabs: HashSet<u64>`) existed since M50, and
the document path already honoured it (`navigate_network`,
`fetch_raw_with_headers_no_cache` when set). The
`EngineActor::set_cache_disabled` call is the same one the
CDP `Network.setCacheDisabled` handler uses — the BiDi arm
calls it unchanged. No protocol change, no new error code
(reused `invalid argument` / `no such browsing context`).

But Gate 1 failed on the first run, and the failure exposed
two real engine defects (both fixed in-engine, see §5 for
the deviations):

1. **The flag was silently ignored for subresources whenever
   interception was NOT armed.** `fetch_many_logged`
   (lib.rs:3662) read the flag but only passed it to
   `loader.fetch_many_with_hook` on the intercepted branch;
   the normal branch called plain `fetch_many(reqs)` — and
   `fetch_many` is literally `fetch_many_with_hook(reqs,
   None, false)` (loader.rs:494-498), hardcoded
   `cache_disabled: false`. So `Network.setCacheDisabled`
   (M50) and BiDi `setCacheBehavior` were no-ops for
   subresources; only the document path honoured the flag.
   The plan's §2.1 claim ("subresource path reads it and
   passes it to the loader") holds only for the intercepted
   branch.
2. **The preload thread double-fetched on a cold cache
   while bypassed.** `start_preload` (lib.rs:3534) spawns a
   thread that fetches with `use_cache: true` and never
   consults the flag, so on a cold cache it fetched every
   subresource once AND the bypassing main fetch fetched it
   again (2 hits per URL on the first bypass load). The
   preload's only effect is warming a cache the bypass
   never reads (a bypass fetch neither reads nor writes the
   cache — client.rs `fetch_async`: both the cache lookup
   and the `c.put` sit behind `if use_cache`).

Both fixes are in `crates/veyra-engine-api/src/lib.rs`
only; no loader, client, CDP, or BiDi-server change beyond
the arm itself.

## §3 — Files changed

- `crates/veyra-bidi/src/dispatch.rs` — the
  `network.setCacheBehavior` arm + `network_set_cache_behavior`
  + 2 Gate 0 tests in the same file's test module.
- `crates/veyra-devtools/src/actor.rs` — new read-only
  `EngineCommand::IsCacheDisabled` + handler arm +
  `EngineActor::is_cache_disabled` (deviation (a)).
- `crates/veyra-engine-api/src/lib.rs` — new read-only
  `Engine::is_cache_disabled_for_tab` (deviation (a)); the
  `fetch_many_logged` non-intercepted branch now routes
  through `fetch_many_with_hook(reqs, None, cache_disabled)`
  (deviation (b)); `start_preload` returns early when the
  active tab's cache is disabled (deviation (c)).
- New gate scripts (§5): `crates/veyra-bidi/tests/client/
  puppeteer-network-cache-bidi.mjs` (Gate 1),
  `raw-network-cache-bidi.mjs` (Gate 2).
- No loader, client, CDP-server, or protocol change. No new
  error code.

## §4 — Driver evidence

- **Puppeteer `page.setCacheEnabled(false)` works over
  BiDi.** Gate 1 step 2: after the call, a navigation
  re-fetches every subresource (server hit counts +1 each,
  `fromCache: false` on every `responseCompleted`-derived
  response). Step 3 restores it. Step 4 proves per-target
  independence (page 1 bypassed, page 2 in the same default
  context still served from the shared context cache).
- **Raw BiDi `network.setCacheBehavior` works per context.**
  Gate 2 Phase A: bypass on context A only — A fresh both
  times, B cached the second time. Phase B: `default` with
  NO `contexts` applies to all targets. Phase C: the error
  cases, including `network.setCacheDisabled` →
  `unknown method` with the verbatim message.
- **No Puppeteer-side change was needed.** The driver
  already sent the right command (Step 0 error proves it);
  the server was the only missing piece (plus the two
  engine defects in §2.2).
- **CDP `Network.setCacheDisabled` is repaired as a side
  effect.** Deviation (b) fixes the same silent no-op for
  the CDP command's subresource path — the flag, the call
  sites, and the bug are shared. Gate 3's
  `playwright-network` / `cdp-network` still pass
  `{"ok":true}` (see §5).

## §5 — Gates (measured numbers)

Builds: `cargo build --offline` debug + release, exit 0
both, before every gate (the binary is the gate
precondition). Logs: `~/workspace/m62-logs/`.

- **Gate 0 (Rust, BiDi lib):** `cargo test --offline -p
  veyra-bidi --lib --no-fail-fast` → **44/44** (M61: 42; +2
  new: `set_cache_behavior_validation_and_flag_flip`,
  `set_cache_disabled_is_not_a_bidi_command`).
  `set_cache_behavior_validation_and_flag_flip` asserts:
  missing / non-string / `"off"` `cacheBehavior` →
  `invalid argument`; non-array `contexts` → `invalid
  argument`; unknown context → `no such browsing context`;
  `"bypass"` on context `"1"` → success `{}` + the actor
  read path reports the flag set; `"default"` → success +
  flag cleared; absent `contexts` → success + flag set on
  all live targets (tab 1) and cleared again.
  `set_cache_disabled_is_not_a_bidi_command` pins §1:
  `network.setCacheDisabled` → `unknown method`.
- **Gate 1 (`puppeteer-network-cache-bidi.mjs`, NEW):**
  **ALL STEPS OK, 42 assertions.** Fixture server counts
  hits per URL; subresources `Cache-Control: max-age=60`,
  document no freshness lifetime. Step 1 control: load 1
  hits `{page:1, css:1, js:1, img:1}`; load 2 hits
  `{page:2, css:1, js:1, img:1}` with `fromCache: true`
  on all subresources and `false` on the document; CSS
  applied, script ran. Step 2 `setCacheEnabled(false)`:
  hits `{page:3, css:2, js:2, img:2}`,
  `fromCache: false` everywhere. Step 3
  `setCacheEnabled(true)`: hits `{page:4, css:2, js:2,
  img:2}`, `fromCache: true`. Step 4 per-target
  independence: page 2 (same default context, enabled)
  loads from cache (hits flat, `fromCache: true`) while
  page 1 bypassed re-fetches twice (hits +1 each load,
  `fromCache: false`); restoring page 1 to enabled gives
  a cached load again (hits flat).
- **Gate 2 (`raw-network-cache-bidi.mjs`, NEW):** **ALL
  STEPS OK, 46 assertions.** Phase A: bypass on A only —
  A navigated twice, hits `{page:1→2, css:1→2, js:1→2,
  img:1→2}`, `fromCache: false` throughout; B navigated
  twice, hits `{page:3→4, css:3, js:3, img:3}`,
  `fromCache: true` on the second load's subresources.
  Phase B: `default` with no `contexts` → A + B both
  cached (hits flat, `fromCache: true`). Phase C error
  cases: unknown context → `no such browsing context`;
  `"off"` / missing / non-string `cacheBehavior` /
  non-array `contexts` → `invalid argument`;
  `network.setCacheDisabled` → `unknown method` with the
  verbatim message `unknown method:
  network.setCacheDisabled`.
- **Gate 3 (CDP + M59/M60/M61 BiDi, unmodified):**
  `playwright-network` + `cdp-network` +
  `playwright-intercept` + `cdp-intercept` all
  `{"ok":true}`; M59 `puppeteer-network-bidi` +
  `raw-network-bidi`, M60
  `puppeteer-network-intercept-bidi` +
  `raw-network-intercept-bidi`, M61
  `puppeteer-network-response-bidi` +
  `raw-network-response-bidi` — **ALL STEPS OK**.
- **Regression:** runner (20 Gate 1 + 30 Gate 2 + 11 BiDi
  Puppeteer + 3 extras = 64 scripts) → **63/64**; the one
  failure is `playwright-wikipedia.mjs`, proven
  environmental the M59/M60/M61 way (release 30 s-timeout
  copy inside the client dir, diff-verified to change only
  the `10_000` → `30_000` strings: `{"ok":true,"ms":7989,
  "title":"Internet - Wikipedia"}`; curl total 3.19 s,
  TTFB 2.02 s, HTTP 200; copy deleted after). Raw scripts
  run separately: `raw-network-bidi`,
  `raw-network-intercept-bidi`,
  `raw-network-response-bidi`, `raw-network-cache-bidi`
  — **4/4 ALL STEPS OK**. Effective total: **67/68**,
  the one failure environmental (the gate was never
  weakened).
- **Battery / M11 / fuzz / true-no-default:**
  default **1096/0**, real-text **1116/0**, no-default
  **1096/0**, stub **45/0**, paint **38/0**, bidi **65/0**,
  devtools **106/0**. Every total is exactly +2 over M61
  (1094 / 1114 / 1094 / 63) — the two new Gate 0 tests, no
  other movement. M11 style + geometry hash tests pass
  (exit 0 — the asserted hashes are unchanged). Fuzz
  **2000/2000, 0 panics**, slowest iteration 10,436 µs.
  True-no-default **70/47** (exit 101, expected);
  `true-nodefault-failed.txt` diffs clean against M60's
  file — the failure set is byte-identical to M60's (and
  M61's set was identical to M60's), all 47 pre-existing
  js-dependent tests with no `cfg` gate.
  - Incident: the first full battery-driver run was killed
    by SIGTERM mid-`nodefault` (~18.7 min in, after
    default + realtext had completed exit 0; no cargo
    process survived). Cause unknown — not a test failure.
    The remaining suites were re-run as separate, shorter
    commands: `nodefault` re-run in full (1096/0), then
    stub, true-no-default, fuzz, M11, paint, bidi,
    devtools — all complete, logs in
    `~/workspace/m62-logs/`.

## §6 — Deviations

(a) **The plan's "actor mock" does not exist — a read-only
getter was added instead (engine + actor, no behaviour
change).** Gate 0's target says '"default" clears the flag,
"bypass" sets it — assert via the actor mock the M60 tests
use'. There is no mock: `grep -i mock` over
`crates/veyra-bidi/src/*.rs` returns zero hits, and the M60
tests dispatch against the REAL actor + engine
(`ServerState::test_state()`) asserting reply shapes only —
there was no read path for the flag anywhere (the engine
method `active_tab_cache_disabled` is private and
active-tab-only; the actor exposes only the setter). To
make Gate 0 assert the flag flip as targeted, a read-only
path was added: `Engine::is_cache_disabled_for_tab`
(lib.rs) + `EngineCommand::IsCacheDisabled` + handler arm +
`EngineActor::is_cache_disabled` (actor.rs). It only reads
`cache_disabled_tabs`; no fetch, navigation, or cache
behaviour changes. The new Gate 0 test uses it.

(b) **The plan's §2.1 premise about the subresource path
was wrong — the flag was a silent no-op without
interception (engine fix, one branch).** Evidence: Gate 1
step 2 failed on the first run — after
`setCacheEnabled(false)` the subresource hit counts stayed
flat (`{page:3, css:1, js:1, img:1}`, expected css/js/img
2). Code trace: `fetch_many_logged` (lib.rs:3662) reads
`cache_disabled` but passes it to
`fetch_many_with_hook` ONLY on the intercepted branch; the
normal branch calls plain `fetch_many(reqs)`, and
`fetch_many` is `fetch_many_with_hook(reqs, None, false)`
(loader.rs:494-498). Fix (lib.rs, `fetch_many_logged`):
the non-intercepted branch now calls
`fetch_many_with_hook(reqs, None, cache_disabled)`. With
the flag clear this is literally the same call
`fetch_many` makes, so default behaviour is unchanged;
with the flag set the loader gets `use_cache: false` on
every batch entry. This also repairs CDP
`Network.setCacheDisabled` for subresources (same flag,
same path — M50's CDP command had the same silent no-op).
Gate 1 + Gate 2 + Gate 3's `playwright-network` /
`cdp-network` all pass after the fix. The JS `fetch()`
call site (lib.rs:3450, plain `fetch_many`) is untouched
— same scoping as M61 (response-phase coverage keeps
parity with request-phase coverage: same call sites
only); JS-fetch cache bypass is a named follow-up, not
smuggled in here.

(c) **Preload double-fetch while bypassed (engine fix,
early return).** Evidence: Gate 2 Phase A failed on the
first run — A1 hit counts were `{css:2, js:2, img:2}`
instead of 1 each. Code trace: `start_preload`
(lib.rs:3534) spawns a thread fetching with `use_cache:
true` and never consults the flag; on a cold cache it
fetched every subresource once, then the bypassing main
fetch fetched it again. Fix (lib.rs, `start_preload`):
return early when `active_tab_cache_disabled()`, same
shape as the M50 interception early-return directly
above it. A bypass fetch neither reads nor writes the
cache (client.rs `fetch_async`: both the lookup and the
`c.put` sit behind `if use_cache`), so preloading while
bypassed can only warm a cache the bypass never reads.
After the fix A1 = 1 hit per subresource and the cache
stays cold while bypassed, which is also what makes
Gate 2's B1 first-load expectations hold (B loads fresh
from the network, exactly one hit per subresource).

(d) **Two Gate 2 test bugs, implementation correct both
times.** (1) `eq(setA.result, {}, ...)` — strict `===`
on two distinct `{}` objects is always false; fixed to
`JSON.stringify` comparison. (2) The B1 expectation
`fromCache: false` for all subresources on B's first
load was wrong: B's first load can legitimately serve
subresources from cache (preload warming, M59 deviation
(i) — and, before fix (c), A's preload writes into the
shared per-context cache). The assertion was replaced by
the deterministic ones: hit counts (exactly one network
hit per subresource) + document `fromCache: false` (the
document is never preloaded). The warm-cache
`fromCache: true` assertions (B2, A3, B3) are unchanged
and deterministic — the cache is warm before those
navigations start.

(e) **Spec-vs-implementation scope note (not a deviation
from the plan, recorded for the parent):** the spec's
absent-`contexts` case sets a *global default* that
applies to navigables created later, while Veyra's
per-tab flag applies only to live targets (a tab created
after the command defaults to cache enabled). The plan
§2.2 explicitly scopes it this way ("the client re-sends
per context"), and Puppeteer does re-send per page — so
no behaviour was built beyond the plan. A global default
flag (spec-faithful for future tabs) is a named
follow-up, same class as M60's auto-arming follow-up
for intercepts.

## §7 — Parent verification (independent)

Builds: debug + release exit 0 (incremental, logs
`m62-logs-v/build-*.log`). Every number below was
re-measured by the parent; every total matches the
builder's exactly except the regression runner, where the
parent is one script better (see 8).

1. **Spec verified independently from the W3C WD
   2026-06-22** (fetched and read by the parent, not taken
   from the builder): §7.5.5.12 "The
   `network.setCacheBehavior` Command" — params exactly
   `{cacheBehavior: "default" | "bypass", ?contexts:
   [+browsingContext.BrowsingContext]}`, result
   `EmptyResult`; `setCacheDisabled` returns ZERO matches
   over the whole spec text (15,693 lines). The builder's
   §1 and the option-label correction stand: there is no
   BiDi `network.setCacheDisabled`, it is a CDP-only name,
   and it stays `unknown method` honestly.
2. **Code read.** The arm (`dispatch.rs:163`, implemented
   by `network_set_cache_behavior` at :3380) validates in
   the order session → `cacheBehavior` (required, string,
   enum `"default"`/`"bypass"`, else `invalid argument`)
   → `contexts` (non-array / non-string entries →
   `invalid argument`; unparseable id → `invalid
   argument`; unknown target via `get_target` →
   `no such browsing context`) → absent `contexts` = all
   live targets via `list_targets` → `set_cache_disabled`
   per target → `Ok(json!({}))`. No new session state, no
   pump involvement (`is_network_decision` correctly
   untouched — it is not a decision). The doc comment
   states the scope plainly, including the no-auto-arming
   rule.
3. **Deviation (a) accepted.** Parent re-ran the grep:
   `grep -ri mock crates/veyra-bidi/src/*.rs` = 0 hits —
   there is no actor mock, and the M60 tests dispatch
   against the real actor asserting reply shapes only.
   The read-only getter (`Engine::
   is_cache_disabled_for_tab`, lib.rs:2681;
   `EngineCommand::IsCacheDisabled`, actor.rs:460, handler
   :1892; `EngineActor::is_cache_disabled`, actor.rs:1102)
   only reads `cache_disabled_tabs`; no fetch, navigation,
   or cache behaviour changes.
4. **Deviation (b) accepted — the milestone's most
   important find, and the plan's §2.1 premise was wrong.**
   Parent-verified by code read: `fetch_many` is literally
   `fetch_many_with_hook(reqs, None, false)`
   (loader.rs:494-498), and the old normal branch of
   `fetch_many_logged` called plain `fetch_many` — so the
   flag was a silent no-op for subresources whenever
   interception was NOT armed, and the plan's "subresource
   path reads it" held only for the intercepted branch.
   The fix (lib.rs:3735, `fetch_many_with_hook(reqs, None,
   cache_disabled)`) is one branch; with the flag clear it
   is literally the same call `fetch_many` makes, so
   default behaviour is unchanged. **Side effect, stated
   precisely: CDP `Network.setCacheDisabled` (M50) is
   repaired for subresources by the same fix — but that
   half is code-traced, not gate-proven.** No CDP gate
   asserts CDP-setCacheDisabled subresource bypass; Gate 3
   only proves no-regression (`{"ok":true}`). Named
   follow-up (same class as M61's redirect finding):
   a CDP-side gate that sets cache disabled via CDP and
   asserts subresource hit counts, to close the loop.
5. **Deviation (c) accepted.** Code read confirms
   `start_preload` never consulted the flag; the
   early-return (`active_tab_cache_disabled()`) sits
   directly under the M50 interception early-return and
   mirrors its shape and comment. Gate 2 Phase A
   first-load hit counts (exactly 1 per subresource)
   prove the double-fetch is gone.
6. **Deviation (d) accepted.** Two Gate 2 test bugs,
   implementation correct both times; the `fromCache`
   correction (preload warming, M59 deviation (i)) is
   the right call.
7. **Deviation (e) sharpened by the parent's own spec
   read.** The spec's absent-`contexts` case does not just
   set a default — remote-end steps 2–3 say: set the
   default cache behavior AND clear the navigable cache
   behavior map, so it applies to navigables created
   later too. Veyra applies to live targets only. This is
   plan-conformant (plan §2.2 scoped it this way), and the
   follow-up stands: a global default flag. Note for the
   chain: M63's auto-arm is about intercepts, not cache —
   the cache global-default stays its own follow-up, it is
   NOT folded into M63.
8. **Regression: parent 64/64 + 4/4 raw = 68/68 — one
   better than the builder.** The builder's single failure
   (`playwright-wikipedia.mjs`, environmental) PASSED in
   the parent run: `{"ok":true,"ms":9335,"title":
   "Internet - Wikipedia"}` — 9,335 ms, inside the 10 s
   timeout on another slow-network day (same pattern as
   M59–M61). The gate was never weakened. All 64
   per-script logs exist in `m62-logs-v/`.
9. **Battery (parent, 442 s, clean end-to-end — the
   builder's SIGTERM incident did not recur, no action):**
   default **1096/0**, real-text **1116/0**, no-default
   **1096/0**, stub **45/0**, paint **38/0**, bidi **65/0**
   (lib 44 + integration 21), devtools **106/0**, M11
   style + geometry hash tests pass (exit 0 — hashes
   unchanged), fuzz **2000/2000, 0 panics** (slowest 997
   µs vs the builder's 10,436 µs — VM load, no
   conclusion), true-no-default **70/47** (exit 101,
   expected; failure set diffed by test-name against
   M60's, **identical 47/47** — the first raw diff looked
   different only because the M60 file keeps the `test …
   … FAILED` decoration and mine strips it; normalized
   both sides first). Every total is exactly +2 over M61
   (the two new Gate 0 tests), no other movement.
10. **Gate counts, parent re-run:** Gate 0 BiDi lib
    **44/44** (both new tests named in the log:
    `set_cache_behavior_validation_and_flag_flip`,
    `set_cache_disabled_is_not_a_bidi_command`); Gate 1
    **42 OK assertions, ALL STEPS OK**; Gate 2 **46 OK
    assertions, ALL STEPS OK**; Gate 3 CDP 4 ×
    `{"ok":true}` + M59/M60/M61 6 BiDi scripts ALL STEPS
    OK, all unmodified.

**Verdict: M62 DONE.** `network.setCacheBehavior` +
`page.setCacheEnabled()` work over BiDi, the two engine
defects the gates exposed are fixed in-engine, and the
only open threads are the named follow-ups: (i) a
CDP-side gate for the deviation-(b) side effect, (ii) a
global default cache flag for future tabs (deviation (e)),
(iii) JS `fetch()` cache bypass (call site untouched by
design, same scoping as M61).
