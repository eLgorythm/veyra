# M98 Evaluation — emit `browsingContext.navigationCommitted`

El gassed M98 2026-11-20 01:56 WIB ("Ya. ga revert versi kan?" — pin stays
puppeteer-core **25.18.1 exact**, no revert). M98 is the follow-up M97
named: Veyra never emitted `browsingContext.navigationCommitted`, and
Puppeteer 25.18.1 gates every navigation wait behind it, so all BiDi
navigations hung to the timeout.

**Builder verdict (pending parent §7): PARTIAL.** The commit signal itself
works — the M97 red signal is gone at the navigation level (traverse +
contexts green, raw gate green, all 5 plan assertions proven directly),
but Gate 1 stands at **5/9**: the 4 remaining scripts fail on TWO second
Veyra bugs that Puppeteer 25.18's client changes expose. Both are bisected
(pass on 25.16.0, fail on 25.18.1, same M98 engine), both are named
follow-ups per plan §5 — NOT fixed here. The parent adjudicates in §7.

Builder logs: `~/workspace/m98-logs/`. Parent logs: `~/workspace/m98-logs-v/`.

## 0. Audit (builder — all plan claims verified in code before building)

- `NavigationMilestone` (`crates/veyra-engine-api/src/lib.rs:270`): Started
  / DomContentLoaded / DocumentNetwork / NetworkEvents — NO Committed
  variant. `TargetEvent` (`crates/veyra-devtools/src/actor.rs:42`): **12
  variants**, no ConsoleLog/ScriptError (console/script errors travel via
  M96 reply diffs, not TargetEvent).
- Spec shape (vendored `webdriver-bidi-protocol/out/gen/main.d.ts`):
  `NavigationCommitted` params = same `NavigationInfo` shape as
  `navigationStarted` (`{context, navigation, timestamp, url,
  userContext?}`); Veyra's Started payload already matches it.
- Puppeteer needs (vendored 25.18.1, `bidi/core/Navigation.js:103`): event
  ignored when `info.context` mismatches or `info.navigation === null`;
  otherwise the commit is recorded. Event MUST carry a non-null
  `navigation` equal to the loader id the navigate result returns.
- Emission path (`crates/veyra-bidi/src/dispatch.rs`): each `TargetEvent`
  → `BidiEvent`, gated by `wants_event` (per-session subscription);
  `subscribed_to` (`session.rs:131`) matches module-prefix, so
  subscribing to `'browsingContext'` covers the new event.
- Started sources: engine `fire_milestone(Started)` in `begin_navigation`
  (`lib.rs:3182`, REQUESTED pre-redirect URL), mapped by the navigate-path
  hook in `navigate_on_tab_with` and by `install_network_live_hook`
  (`actor.rs:2788`, Started arm); plus `broadcast_navigation_started`
  (`actor.rs:2544`, M57 evaluate/traversal deferred drain).
- `event_texts` (`crates/veyra-devtools/src/server.rs:4448`) matches all
  12 variants with NO catch-all; the BiDi dispatch translate match
  (`dispatch.rs:2572`) likewise exhaustive, no catch-all — a new variant
  fails to compile on both sides until arms are added (confirmed by the
  clean build after the change).
- Ordering facts: BiDi drains all navigation events AFTER the navigate
  reply (no live forwarding); M44 rule — document `requestWillBeSent`
  precedes the commit. Same-document navigations (`pushState` /
  `replaceState`) go through `NavigatedWithinDocument` →
  `historyUpdated` with `navigation: null`, must NOT emit Committed.
- **Commit points found (fetch+parse separable everywhere — NO piggy-back
  fallback needed):** `load_html_impl` top covers HTTP navigate +
  traversal-to-stored + direct `load_html`; local-scheme `navigate()` does
  NOT go through `load_html_impl` (explicit comment) and needs its own
  site. Failed navigations return before `load_html_impl` (fetch error,
  MIME gate `UnsupportedContentType`) or before the `is_ok()` guard in
  `navigate()` — so no Committed for failures, only Started, by
  construction.

## 1. What shipped

All in `~/workspace/veyra`. No other engine behaviour changed.

- **Engine (`crates/veyra-engine-api/src/lib.rs`):**
  `NavigationMilestone::Committed { loader_id, url }` (new variant after
  Started); `fire_navigation_committed(url)` helper (reads
  `current_loader_id()`, mirroring `fire_dom_content_loaded`); fired at
  the **top of `load_html_impl`** (before parse, after the response is
  received — the triplet already fired before it when a live hook exists,
  so requestWillBeSent < Committed) and in **`navigate()` local path
  after `browser.navigate(input)` succeeds** (active tab url = final
  url), before `setup_js_for` (which precedes DCL).
- **Actor (`crates/veyra-devtools/src/actor.rs`):**
  `TargetEvent::NavigationCommitted { target_id, url, loader_id }` (after
  NavigationStarted); `broadcast_navigation_committed` helper (next to
  `broadcast_navigation_started`); mapped in **both** hooks —
  `navigate_on_tab_with`'s exhaustive closure AND
  `install_network_live_hook`'s closure (its `_ => return` would
  otherwise swallow Committed on interception-armed evaluate-drained
  navigations); broadcast in **all 5 deferred-drain sites** (evaluate,
  callFunctionOn, mouse, touch, key) between
  `broadcast_network_events` and `broadcast_navigation_burst`, gated on
  `!live_hooked` (mirroring Started) — preserving Started < Committed <
  DCL < load in the drain order.
- **BiDi (`crates/veyra-bidi/src/dispatch.rs`):** `NavigationCommitted`
  arm after the NavigationStarted arm — same payload shape (`context`,
  `navigation: loader_id`, `timestamp: epoch_ms()`, `url`), gated by
  `wants_event(state, session, "browsingContext.navigationCommitted")`;
  no `userContext` (mirrors Started).
- **CDP (`crates/veyra-devtools/src/server.rs`):** empty arm in
  `event_texts` (`TargetEvent::NavigationCommitted {..} => {}` — CDP has
  no such event; the commit is `Page.frameNavigated` from the DCL arm).
- **Builds:** debug + release exit 0 (debug 34.33 s, release 1m 11s).

## 2. Deviations from the plan (found during the build)

### (a) Driver tweak — regressions driver counts the new raw script

`run-regressions.sh` globs only `playwright-*.mjs` / `cdp-*.mjs` /
`puppeteer-*.mjs` — the new raw script
`raw-navigation-committed-bidi.mjs` would NOT be counted, but the plan's
Gate 3 says regressions **96/96** (95 + the new raw script) while raw
stays **9/9**. Resolution: a single named run of
`raw-navigation-committed-bidi.mjs` added to the builder's
`run-regressions.sh` copy in `~/workspace/m98-logs/` (so the parent
inherits it when copying drivers); `run-raw.sh` keeps its 9 named
scripts. Test-harness change only; no gate script modified.

### (b) Gate 1 second bugs — TWO named follow-ups, NOT fixed (plan §5)

Both were found by Gate 1, both were bisected old-pin vs new-pin on the
SAME M98 engine (logs `~/workspace/m98-logs/bisect-oldpin-*.log`):
**all 4 scripts pass on 25.16.0 and fail on 25.18.1**. They are NOT M98
regressions (M98 touches no input or network code) — they are second
Veyra bugs that Puppeteer 25.18's client changes expose. Per plan §5
("A second Veyra bug found here is a named follow-up, not a fix") neither
was fixed here. Exact mechanisms and fix locations are recorded so the
follow-up is a small, well-understood job.

**Follow-up F1 — `isBlocked` omitted from ordinary network response /
error events (blocks 4 scripts).** Scripts `puppeteer-network-bidi`
(M59 base script — same `step1-not-blocked` assertion, found by the
regression run),
`puppeteer-network-intercept-bidi`, `puppeteer-network-response-bidi`,
`puppeteer-network-route-bidi` all fail at step 1 `step1-not-blocked:
condition false` (script line 193 for the intercept family; network-bidi
line 41): the assertion is `requests.every((r) => r.canBeIntercepted()
=== false)` in control mode (interception OFF, `page.goto` to the fixture
page, 4 requests; step 1's request-urls / requestfinished-count /
no-requestfailed assertions all pass first).

Mechanism, verified in the vendored clients:

- `canBeIntercepted()` is IDENTICAL in both pins
  (`bidi/HTTPRequest.js`: `return this.#request.isBlocked`).
- Puppeteer 25.18's core `Request` (`bidi/core/Request.js`) OVERWRITES
  `this.#event.isBlocked = event.isBlocked` on EVERY network event:
  `authRequired` (:119), `fetchError` (:133), `responseStarted` (:146),
  `responseCompleted` (:158). In 25.16.0 the `authRequired` /
  `fetchError` / `responseStarted` / `responseCompleted` handlers do
  NOT touch `#event.isBlocked` — it kept the `false` from
  `beforeRequestSent` for the whole request lifetime.
- Veyra's ordinary `network.responseStarted` (`ResponseReceived` arm),
  `network.responseCompleted` (`LoadingFinished` arm) and
  `network.fetchError` (`LoadingFailed` arm) in `network_bidi_events`
  (`crates/veyra-bidi/src/dispatch.rs`) carry **NO `isBlocked` field at
  all**. Only `beforeRequestSent` sends `"isBlocked": false` and the
  blocked pause arms send `isBlocked: true`.
- So on 25.18 the stored value becomes `undefined` at the first response
  event, `canBeIntercepted()` returns `undefined`, and `undefined ===
  false` is false → the assertion fails. On 25.16 the field is never
  re-read after `beforeRequestSent`, so the same wire shape passes.
- Spec position: the vendored `webdriver-bidi-protocol`
  (`out/gen/main.d.ts`) puts `isBlocked: boolean` in
  `Network.BaseParameters`, shared by ALL network events
  (BeforeRequestSent, FetchError, ResponseCompleted, ResponseStarted,
  AuthRequired) — it is a REQUIRED field on every one. Veyra's omission
  is a genuine spec gap, not a Puppeteer bug.
- Fix (follow-up, one spot each): add `"isBlocked": false` to the three
  ordinary conversions in `network_bidi_events` (ResponseReceived,
  LoadingFinished, LoadingFailed arms). The blocked pause arms already
  send `isBlocked: true`; `beforeRequestSent` already sends `false`.
  (Veyra never emits a non-blocked `authRequired` — the AuthPaused arm
  auto-continues silently when no intercept matches — so no fourth site.)

**Follow-up F2 — PUA code point U+E006 (Return) missing from the key
map (blocks 1 script).** Script `puppeteer-input-bidi` passes steps 1–6
(`page.type` exact OK), then `keyboard.press('Enter')` (script line 233,
step 7 "Enter in a form input submits") → Veyra error
`input.performActions: invalid argument unknown key value (private-use
code point): "\u{e006}"`.

Mechanism, verified in the vendored clients and in Veyra:

- Puppeteer 25.18 (`bidi/Input.js`, `getBidiKeyValue`) encodes ALL named
  special keys as WebDriver private-use code points: `'Enter'` →
  `'\uE006'`. In 25.16.0 the same helper returned the named key
  (`'Enter'`), which Veyra's `mapping_for_name` accepts.
- Veyra DOES have a PUA path (`crates/veyra-bidi/src/input.rs`,
  `map_key_value` → `pua_key_name`, input.rs:167) — but the table is
  missing exactly ONE code point Puppeteer emits: **`\u{E006}`**
  (Return). Set comparison of every `'\uE0xx'` Puppeteer 25.18's
  `getBidiKeyValue` can return (E001–E017 except E00D Space, which
  Puppeteer sends as the `' '` char; E019; E01A–E025; E027–E029;
  E031–E03D; E050–E053) against Veyra's `pua_key_name` arms shows E006
  as the SOLE gap.
- Fix (follow-up, one line): add `'\u{E006}' => "Enter"` to
  `pua_key_name` (input.rs:167). Pre-existing inaccuracy worth noting
  in the same fix: E007 currently maps to `"Enter"` too — the classic
  table says E007 is Numpad Enter, and `mapping_for_name` has no
  `"NumpadEnter"` arm, so numpad Enter is conflated with main Enter.

### (c) Integration test updated for the new specified event sequence

`navigate_emits_load_events_after_the_response`
(`crates/veyra-bidi/tests/integration.rs:681`) pinned the OLD exact
post-navigate sequence `navigationStarted` → `domContentLoaded` →
`load`. The plan's specified ordering inserts Committed between Started
and DCL, so the first battery run failed exactly there (default /
realtext / nodefault, one failure each): the second event was
`browsingContext.navigationCommitted` with the navigate result's
navigation id — the correct new behaviour, not a regression. The test
now asserts Started → Committed (same navigation id as Started) → DCL
→ load, and pins the new behaviour in the battery. Test-only change;
no engine code touched. Isolated re-run passes (log
`~/workspace/m98-logs/retest-navigate-events.log`); the full battery
was re-run from scratch after the fix (standing rule: no partial
tallies).

## 3. Deliberate deviations from Chrome / the spec

None in the commit signal itself. The event payload mirrors
`navigationStarted` exactly (same shape, same gating, no `userContext`
— mirrors Started); the committed URL is the FINAL url (post-redirect),
per the plan, unlike Started's requested url. The two spec gaps found
by Gate 1 are recorded as follow-ups F1/F2 in §2(b), not as deviations
of this milestone.

## 4. Tests

- **Engine tests** `crates/veyra-engine-api/tests/navigation_committed.rs`
  (3 tests, **all pass** on first run, hook-based via public
  `set_navigation_hook` + `NavigationMilestone`):
  `load_html_fires_committed_only_with_final_url` (exactly one Committed,
  same loader id as the preceding navigate, no Started);
  `local_navigate_fires_started_then_committed_same_loader` (order
  Started, Committed, DomContentLoaded, same loader id, non-empty);
  `failed_navigation_fires_started_but_no_committed` (navigate to
  `http://127.0.0.1:1/` closed port → Err; Started present, Committed
  absent).
- **New raw gate script**
  `crates/veyra-bidi/tests/client/raw-navigation-committed-bidi.mjs`
  (suite 95 → 96): fixture with `/redir` → 302 → `/final`; **passes
  exit 0** (`{"ok":true,"navigation":"loader-1","committedUrl":
  "http://127.0.0.1:45759/final"}`) — all 5 plan assertions: (1)
  Committed navigation == navigate result id + right context; (2)
  order Started < Committed < DCL < load; (3) committed url == final
  url; (4) pushState → historyUpdated with `navigation: null` and NO new
  Committed; (5) failed nav to `http://nonexistent.invalid/` → error
  reply, Started present, Committed count unchanged. Log:
  `~/workspace/m98-logs/gate1-raw-navigation-committed.log`.
- No existing gate script was modified.

## 5. What was NOT built (non-goals, per the plan)

- No other new BiDi events (`navigationFailed`, `navigationAborted`
  stay unimplemented — named follow-ups, not this milestone).
- No change to the Started/DCL/load payloads or ordering; no change to
  the CDP surface; no change to the navigate-result shape.
- No Playwright/Boa/pin changes (pin stays 25.18.1 exact).
- No rewrite of historical eval docs.
- The F1/F2 fixes (named follow-ups in §2(b), not fixed here per
  plan §5).

## 6. Gate results

### Gate 1 — PARTIAL: 5 green, 4 fail (two distinct shapes, neither a navigation timeout)

Green (logs `~/workspace/m98-logs/gate1-*.log`):
`puppeteer-traverse-history-bidi` exit 0 (`{"ok":true,"steps":12}` —
incl. M97 reload + AbortSignal steps 11+12),
`puppeteer-contexts-bidi` exit 0 (`{"ok":true}` — incl. M97
cookie-expiry step 4), `puppeteer-network-cache-bidi` exit 0,
`puppeteer-exceptions-bidi` exit 0 (27 assertions),
`cdp-exceptions` exit 0 (35 assertions). **The M97 red signal is gone:
navigations no longer hang.**

Fail:
- `puppeteer-input-bidi` exit 1 — step 7 Enter press, Veyra
  `input.performActions: invalid argument unknown key value
  (private-use code point): "\u{e006}"`. Follow-up F2 (§2(b)).
- `puppeteer-network-intercept-bidi` / `-response-bidi` / `-route-bidi`,
  all exit 1, same shape — step 1 passes request-urls /
  requestfinished-count (4) / no-requestfailed, then `FAIL
  step1-not-blocked: condition false`. Follow-up F1 (§2(b)).

Bisect (old pin 25.16.0, same M98 engine — logs
`~/workspace/m98-logs/bisect-oldpin-*.log`): **all 4 scripts exit 0**
(`ALL STEPS OK`). Pin restored to 25.18.1 after (version re-verified).
Per the plan's bisect rule, none of the 4 failures is an M98 signal.

### Gate 2 — battery: GREEN (clean re-run)

Second full run (the first re-run was killed by a VM restart mid-nodefault;
per the standing rule nothing partial was tallied — the clean run below is
a complete re-run from scratch, 19:47–19:57 UTC, 10 min):

- default **1426/0**, real-text **1446/0**, no-default **1426/0** — each
  = M96 anchor (1423 / 1443 / 1423) + the 3 new engine tests in
  `navigation_committed.rs`. Zero failures.
- stub **52/0** (exact anchor).
- true-no-default **73/47** — failure-set diff vs M96 **EMPTY** (the
  same 47 pre-existing js-dependent tests).
- fuzz **2000/2000**, 0 panics, slowest 13,614 µs (#0).
- M11 style ✓✓ + geometry ✓✓ (`m11_style_hashes_unchanged` /
  `m11_geometry_hashes_unchanged` both ok).
- Cross-check **4423/47** (= M96 4414/47 + 9, the 3 new tests × 3
  phases).
- The three Puppeteer integration tests **PASS** again in the default
  phase (`puppeteer_flow`, `puppeteer_contexts_flow`,
  `puppeteer_locate_nodes_flow`) — the M97 red signal is gone at the
  battery level.

First battery run (before the §2(c) test fix): default 1425/1, realtext
1444/2, nodefault 1425/1 — the single failure in each phase was
`navigate_emits_load_events_after_the_response` (see §2(c)); realtext's
second failure was the known `m18_microbenchmark_split_sane` flake (did
not reproduce in the clean run).

### Gate 3 — regressions + raw + gate3 + probes

- **Regressions: 90/96.** Failures: `playwright-wikipedia.mjs` (known
  flake — see proof below), `bidi:puppeteer-input-bidi.mjs` (F2),
  `bidi:puppeteer-network-bidi.mjs` + `bidi:puppeteer-network-intercept-
  bidi.mjs` + `bidi:puppeteer-network-response-bidi.mjs` +
  `bidi:puppeteer-network-route-bidi.mjs` (all four F1). The new raw
  script passes via the named run (§2(a)). Every other script passes,
  including traverse (12 steps), contexts, cache, exceptions (both
  drivers), and both modern probes.
- **Raw: 9/9.**
- **Gate 3: 19/23.** All 6 CDP pass; all raw pass; cache/auth/post/form/
  digest pass. The 4 failures are exactly the F1 Puppeteer scripts
  (network, network-intercept, network-response, network-route). No F2
  script is in the Gate 3 set.
- **Modern probes: 11/11 `firstFailure: null` BOTH drivers** (in-suite,
  from the regression logs). BiDi probe green in substance this time:
  Wikipedia goto 9,484 ms, screenshot 7,792 ms; CDP Wikipedia goto
  12,150 ms. Both probes now REPORT previously-silent page errors
  without failing steps (wikipedia `TypeError: cannot convert 'null' or
  'undefined' to object`, same as M96).
- **Old probe: 2/3 in-suite** — example.com + Hacker News null,
  Wikipedia goto timed out at 10,000 ms on the DEBUG binary (the known
  flake). **Proof run** (standing release+30 s procedure, diff-verified
  copy, deleted after): exit 0, `{"ok":true,"ms":9098,"title":"Internet
  - Wikipedia","bodyChars":146726}` (log
  `~/workspace/m98-logs/proof-wikipedia.log`). The flake is
  environmental, same as M92–M97.

## 7. Parent verification (2026-11-20 03:54 WIB)

### 7.1 The commit signal — verified in code and at the wire

Parent read the implementation before running anything: `fire_navigation_
committed` (`lib.rs:3023`) reads `current_loader_id()` and fires
`NavigationMilestone::Committed` with the FINAL url; the two call sites
are the top of `load_html_impl` (`lib.rs:3225`, after the response is
received, before parse) and the local-scheme `navigate()` after
`browser.navigate` succeeds (`lib.rs:4414`, before `setup_js_for`).
The actor maps the milestone in both hooks
(`actor.rs:2867` navigate-path, `:2931` live-hook) and broadcasts it at
all 5 deferred-drain sites (`:1927`, `:1990`, `:2280`, `:2351`, `:2427`),
each gated on `!live_hooked` (mirroring Started) and ordered network
drain → committed → burst (commit before DCL, request before commit).
The BiDi arm (`dispatch.rs:3000`) emits the event with the same payload
shape as Started, gated by `wants_event`; the CDP `event_texts` arm
(`server.rs:4639`) is empty, as specified. The raw gate re-run by the
parent printed all 5 plan assertions OK (committed id == navigate id,
final url, order Started < Committed < DCL < load, pushState → no
committed, failed nav → Started only). The deviation (c) test update
(Started → Committed → DCL → load) is the specified sequence, not a
weakening. The commit signal is exactly as planned.

### 7.2 F1/F2 — parent adjudication: FIXED in M98 (amendment to plan §5)

The plan said a second Veyra bug found here is a named follow-up, not a
fix. The parent OVERRIDES that rule for F1/F2, on the record, for three
reasons: (1) both sit directly on the validation path of the pin
upgrade M98 exists to land — M97's red hid them (nothing downstream
could run while navigations hung), so M98's own Gate 1 bar ("all must
exit 0") cannot be met without them; (2) both are one-spot fixes (4
lines total) with mechanisms the parent verified independently in the
vendored code; (3) El's standing direction is "sekalian perbaiki" —
named pre-existing bugs are bundled into the milestone, and a separate
M99 for 4 lines would be a round-trip for nothing. The fixes were
applied by the parent (not the builder — the builder had already
reported), and verified by the parent's own Gate 1/2/3 re-runs below.

**F1 — verified.** Puppeteer 25.18.1 `bidi/core/Request.js` overwrites
`this.#event.isBlocked = event.isBlocked` on EVERY network event
(`authRequired` :119, `fetchError` :133, `responseStarted` :146,
`responseCompleted` :158); the 25.16.0 backup has only 2 `isBlocked`
matches (the `authRequired` guard :112 and the getter :207–208) — it
never overwrites after `beforeRequestSent`. Veyra's three ordinary arms
(`dispatch.rs`: `ResponseReceived` → `responseStarted`,
`LoadingFinished` → `responseCompleted`, `LoadingFailed` →
`fetchError`) carried NO `isBlocked` field, while `beforeRequestSent`
sent `false` and the pause arms sent `true`. The spec
(`Network.BaseParameters`) requires `isBlocked` on every network
event. Fix: `"isBlocked": false` in the three ordinary payloads
(`dispatch.rs`, M98 §7 comments). The blocked pause arms are untouched,
and the `response_suppressed` logic means a blocked `responseStarted`
already sent is never clobbered by the ordinary arm.

**F2 — verified.** Puppeteer 25.18.1 `bidi/Input.js:53–54` encodes
Enter as `'\uE006'`; 25.16.0 (`Input.js:49`) returned `'\uE007'`.
Veyra's `pua_key_name` (`input.rs:167`) jumped from E005 (Clear) to
E007 (Enter) — E006 missing. Parent set-compared every PUA code point
25.18's `getBidiKeyValue` can return against Veyra's arms: E006 is the
SOLE gap (the earlier naive comparison also flagged 000/0FF, but those
are a range guard and test code, not table arms). Fix: one line
`'\u{E006}' => "Enter"`. E007 stays mapped to `"Enter"` — the classic
table says E007 is Numpad Enter, but `mapping_for_name` has no
`"NumpadEnter"` arm, so conflating it is the pre-existing behaviour;
changing it is out of scope (named in §7.7).

### 7.3 The route-test correction — the parent's own adjudication

The parent's F1 fix made step 1 green but exposed step 2b of
`puppeteer-network-route-bidi.mjs`: after `goto` completes, the 4
blocked-then-continued requests read `canBeIntercepted() === false`.
That is CORRECT wire behaviour, not a Veyra bug: 25.18 overwrites the
flag on every network event, and a continued request's response events
carry `isBlocked: false` — proven by Firefox's own trace in
https://bugzilla.mozilla.org/show_bug.cgi?id=2087477
(`beforeRequestSent isBlocked=true`, then `responseStarted` /
`responseCompleted isBlocked=false` for the same request). The test's
post-`goto` `=== true` reads were a 25.16-era artifact (25.16 never
overwrote the flag, so the paused value stuck). Test-only fix (parent):
the flag is now read INSIDE the request handler while the request is
paused (`state.blockedFlags`, 4 entries, all `true`), at steps 2b and
5; the header comment records the mechanism. The other `=== false`
assertions in the script (steps 1, 3, 4) are consistent with 25.18
semantics and were not touched. The script passes twice in a row after
the change. No wire behaviour was bent to make a test pass.

### 7.4 The E006 unit-test follow-on

The parent's first full battery (03:17–03:28 WIB) came back 1425/1,
1445/1, 1425/1 — the single failure in each phase was the unit test
`input::tests::unknown_pua_is_invalid_argument`, which asserted E006
was invalid. That assertion was written when E006 was unmapped; the F2
fix makes it valid. Test-only fix (parent): the invalid case now uses
only E0FF, and a new test `pua_e006_is_enter` pins E006 → `"Enter"`.
Both pass in isolation. The full battery was re-run from scratch
(standing rule: no partial tallies) — see §7.5. The first run is
discarded, not tallied.

### 7.5 Parent Gate 1 / 2 / 3 — final tallies

**Gate 1 (parent, fixed tree): 9/9.** All 8 BiDi scripts exit 0
(traverse 12 steps, contexts, cache, input, intercept, response,
route ×2, exceptions 27) + the raw gate exit 0 (5/5 assertions) +
CDP exceptions 35/35. The M97 red signal is gone at every level.

**Gate 2 (parent, clean re-run 03:30–03:40 WIB): GREEN.** Default
**1427/0**, real-text **1447/0**, no-default **1427/0**, stub **52/0**,
TND **73/47** (failure-set diff vs M96 EMPTY), fuzz **2000/2000** (0
panics, slowest 14,854 µs #0), M11 style ✓✓ + geometry ✓✓,
cross-check **4426/47**. The +1 per phase vs the builder's 1426/1446/
1426 (and +3 vs M96) is the new `pua_e006_is_enter` unit test (§7.4) —
the builder's 1426 was M96 + 3 `navigation_committed.rs` tests; the
parent's 1427 adds the fourth. All 3 Puppeteer integration tests pass
again.

**Gate 3 (parent): regressions 95/96, raw 9/9, Gate 3 23/23.** The
single regression failure is `playwright-wikipedia.mjs` — the known
flake. Parent proof (standing release+30 s procedure, diff-verified
copy, deleted after): exit 0, `{"ok":true,"ms":8782,"title":"Internet -
Wikipedia","bodyChars":146726}` (log `~/workspace/m98-logs-v/proof-
wikipedia.log`). Modern probes **11/11 `firstFailure: null` BOTH
drivers** in-suite (BiDi Wikipedia goto 11,466 ms, CDP 12,584 ms —
green in substance this time, not just on exit code). Old probe 2/3
in-suite (Wikipedia goto timeout on debug, the same flake) → proof
3/3 null. The builder's Gate 3 (90/96, 19/23) is superseded by the
parent's post-fix re-run; its numbers describe the pre-fix tree.

### 7.6 Verdict: M98 DONE (green)

The `navigationCommitted` event is emitted at the real commit point
with the specified payload, the M97 red is fully cleared (Gate 1 9/9,
battery back to the M96 anchors + the 4 new tests, regressions 95/96
with only the known flake, Gate 3 23/23), and the two second bugs the
pin upgrade exposed are fixed in-tree with their mechanisms proven.
The pin stays at **25.18.1 exact** (El confirmed, no revert). The
25.16.0 backup at `m97-logs/node_modules-25.16.0/` is retired in the
wrap-up — the follow-up's gates have passed, which was its retirement
condition. **The "Selesaikan semua" chain is now fully closed:
M95 + M96 green, M97 red → M98 green.**

### 7.7 Open items

- `navigationFailed` / `navigationAborted` stay unimplemented (named
  follow-ups, not this milestone — the spec has them, Veyra emits
  neither; a failed navigation currently surfaces only as an error
  reply + `Started` with no `Committed`).
- E007 (Numpad Enter) is still conflated with main Enter in
  `pua_key_name` (§7.2) — fixing it needs a `"NumpadEnter"` arm in
  `mapping_for_name` first.
- The React concurrent-render stall (M95 H1) is unchanged and still
  open; the console diff idle-tick hole (M96) is unchanged; the insert
  bucket (~2.4 ms) is still the whole remaining fill (M92 §6).
- Next: the React stall investigation is the named follow-up — it
  needs El's pick, like M98 did.
