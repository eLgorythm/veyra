# M98 Plan — emit `browsingContext.navigationCommitted`

El gassed M98 (2026-11-20 01:56 WIB, "Ya" + "ga revert versi kan?" — pin
stays at 25.18.1, no revert). M98 is the follow-up M97 named: Veyra never
emits `browsingContext.navigationCommitted`, and Puppeteer 25.18.1 gates
every navigation wait behind it, so all BiDi navigations hang to the
timeout. Emit the event at commit time. Driver-side fix with one engine
touch (the commit signal); no other engine behaviour changes.

## 0. Audit (parent, 2026-11-20 01:56 WIB — verified in code, not assumed)

- **The gap:** `grep -rn navigationCommitted crates/veyra-bidi/src/` → **0
  matches**. Veyra emits `navigationStarted` / `domContentLoaded` / `load`
  / `historyUpdated` and nothing else in the navigation family.
- **The spec shape** (vendored `webdriver-bidi-protocol/out/gen/main.d.ts`):
  `NavigationCommitted` params = `BrowsingContext.NavigationInfo` =
  `BaseNavigationInfo` = `{context, navigation: Navigation | null,
  timestamp: JsUint, url, userContext?}` — the SAME shape as
  `navigationStarted`. Veyra's `navigationStarted` payload already matches
  it (`dispatch.rs`, `NavigationStarted` arm: `context` / `navigation:
  loader_id` / `timestamp: epoch_ms()` / `url`).
- **What Puppeteer needs** (vendored 25.18.1,
  `bidi/core/Navigation.js:103`): the handler ignores the event when
  `info.context !== this.#browsingContext.id` or `info.navigation ===
  null`; otherwise it records the commit in `#committedNavigations` and
  disposes the `Navigation` when it matches. So the event MUST carry a
  non-null `navigation` equal to the loader id the navigate result
  returns, and the right context id. `Frame.#waitForNavigation` waits for
  the event BEFORE the load wait (`Frame.js`, comment "Wait for the commit
  before the lifecycle events").
- **The emission path** (`crates/veyra-bidi/src/dispatch.rs`): each
  `TargetEvent` is translated to a `BidiEvent`, gated by `wants_event`
  (per-session subscription). The `NavigationStarted` arm is the template:
  same payload, same gating, event name
  `browsingContext.navigationCommitted`.
- **Where `NavigationStarted` comes from** (so the builder covers every
  site): `TargetEvent::NavigationStarted` (`actor.rs:73`) is broadcast
  from (1) the engine's `fire_milestone(NavigationMilestone::Started)`
  in `begin_navigation` (`lib.rs:3182`, REQUESTED pre-redirect URL),
  mapped by the navigate-path hook in `navigate_on_tab_with` and by
  `install_network_live_hook` (`actor.rs:2788`, Started arm); and (2)
  `broadcast_navigation_started` (`actor.rs:2544`, the M57
  evaluate/traversal deferred drain). `NavigationMilestone` has NO
  Committed variant (`lib.rs:270`: Started / DomContentLoaded /
  DocumentNetwork / NetworkEvents).
- **The CDP side is exhaustive:** `event_texts` (`server.rs:4448`)
  matches all 12 `TargetEvent` variants with NO catch-all — a new variant
  will not compile on the CDP side until an arm is added. That arm returns
  empty (CDP has no such event). The BiDi dispatch match must be checked
  the same way.
- **Ordering facts the design must respect:** the BiDi connection drains
  all navigation events AFTER the navigate reply (no live forwarding yet —
  `LoadFired` comment in `dispatch.rs`), so the client sees the burst in
  the order the dispatch produces it. The M44 rule: the document
  `requestWillBeSent` precedes the commit. Same-document navigations
  (`history.pushState`/`replaceState`) go through `NavigatedWithinDocument`
  → `historyUpdated` with `navigation: null` and must NOT emit a
  committed event.

## 1. Scope

Emit `browsingContext.navigationCommitted` with `{context, navigation:
<loader id>, timestamp: epoch_ms(), url}` for every navigation that
commits, on the BiDi side only, gated by the `browsingContext`
subscription like the other navigation events.

**Design decision (parent's — do not re-litigate): emit a real
`TargetEvent::NavigationCommitted` from the engine's commit point, NOT a
second event piggy-backed on the `NavigationStarted` arm in dispatch.**
Reason: the piggy-back would also fire for navigations that FAIL (the
Started milestone fires in `begin_navigation`, before the fetch), and
Puppeteer would record a commit for a navigation that never committed.
The commit point is: **immediately after the document response is
received and the loader id is known, before parsing begins** — in
`navigate_network_impl` / `load_html_impl` for the HTTP path, and after
`browser.navigate` succeeds for the local-scheme path (`navigate()` in
`lib.rs`). The committed URL is the FINAL url (post-redirect), unlike
Started's requested url. If the builder's §0 audit finds the fetch+parse
inseparable at any site, the fallback is the dispatch piggy-back ONLY
with a §2 deviation recording the failure-path behaviour AND a gate case
proving a failed navigation emits Started but NO Committed — the
deviation needs the parent's adjudication, it is not a silent swap.

**Coverage rule:** every site that can broadcast `NavigationStarted`
for a successful navigation must also produce the committed event:
navigate (both paths), reload (same navigate path), `goBack`/`goForward`
(traversal path via `broadcast_navigation_started` + burst), and the
interception-armed live-hook path. A new `NavigationMilestone::Committed`
variant is the natural carrier (mirrors Started); the actor maps it to
the new `TargetEvent`, the BiDi dispatch emits the event, the CDP
`event_texts` gains an empty arm.

**Non-goals:** no other new BiDi events (`navigationFailed`,
`navigationAborted` stay unimplemented — named follow-ups, not this
milestone); no change to the Started/DCL/load payloads or ordering; no
change to the CDP surface; no change to the navigate-result shape; no
Playwright/Boa/pin changes (pin stays 25.18.1 exact — El confirmed, no
revert); no rewrite of historical eval docs.

## 2. Gates

### Gate 1 — the M97 red set goes green + the event itself, proven directly

- **The 8 BiDi scripts that failed in M97, re-run as-is on 25.18.1:**
  `puppeteer-traverse-history-bidi.mjs` (incl. the M97 steps 11+12:
  reload + AbortSignal), `puppeteer-contexts-bidi.mjs` (incl. the M97
  step 4: cookie expiry), `puppeteer-network-cache-bidi.mjs` (M62),
  `puppeteer-input-bidi.mjs` (M38/M67), `puppeteer-network-intercept-bidi.mjs`
  + `puppeteer-network-response-bidi.mjs` + `puppeteer-network-route-bidi.mjs`
  (M60/M61), `puppeteer-exceptions-bidi.mjs` (M96, change (a) — the
  `pageerror` path now reachable). All must exit 0. `cdp-exceptions.mjs`
  must stay 35/35.
- **New gate script (raw-WS BiDi, no Puppeteer client):**
  `raw-navigation-committed-bidi.mjs` in `crates/veyra-bidi/tests/client/`
  (suite 95 → 96). It subscribes to `browsingContext`, navigates to a
  local fixture, and asserts: (1) `navigationCommitted` arrives with
  `navigation` equal to the navigate result's `navigation` id and the
  right `context`; (2) ordering `navigationStarted` < `navigationCommitted`
  < `domContentLoaded` < `load` in the received event stream; (3) the
  committed `url` is the final url; (4) a same-document
  `history.pushState` emits `historyUpdated` with `navigation: null` and
  NO `navigationCommitted`; (5) a failed navigation (unresolvable host)
  emits `navigationStarted` but NO `navigationCommitted`. The raw script
  proves the event itself; the Puppeteer scripts prove the client works.
- **Bisect rule (from M97):** if any of the 8 Puppeteer scripts still
  fails, bisect old-pin vs new-pin before blaming Veyra — the 25.16.0
  backup is at `~/workspace/m97-logs/node_modules-25.16.0/`. A failure
  that reproduces on the old pin is NOT an M98 signal.

### Gate 2 — battery, must match the M96 parent anchors EXACTLY

Default **1423/0**, real-text **1443/0**, no-default **1423/0**, stub
**52/0**, TND **73/47** (failure-set diff vs M96 EMPTY), fuzz **2000/2000**,
M11 style ✓✓ + geometry ✓✓, cross-check **4414/47**. In particular the
three Puppeteer integration tests (`puppeteer_flow`,
`puppeteer_contexts_flow`, `puppeteer_locate_nodes_flow`) must PASS
again — they are the M97 red signal, and their passing is the M98
success criterion at the battery level. Any other delta is a regression
until proven otherwise.

### Gate 3 — regressions + raw + gate3 + probes

Regressions **96/96** (95 + the new raw script), raw **9/9**, Gate 3
**23/23**, modern probes **11/11** `firstFailure: null` BOTH drivers,
old probe **3/3** null (in-suite; the Wikipedia screenshot flake, if it
appears, gets the standing release+30 s proof run). The BiDi modern
probe must be green in substance this time, not just on exit code.

## 3. Tests

- New raw gate script `raw-navigation-committed-bidi.mjs` (Gate 1,
  5 assertions above). No engine unit tests are prescribed — the builder
  adds them where the commit-point code needs pinning (e.g. the
  committed-url-is-final check, the no-committed-on-failure check at the
  engine level if reachable). No existing gate script is modified.

## 4. Docs + eval

Eval: `docs/NAVIGATION_COMMITTED_EVALUATION.md` (§§0–6 only — §7 is the
parent's). Update at wrap-up: ENGINE_DECISIONS §105, ARCHITECTURE §3.100,
ROADMAP M98 entry, COMPATIBILITY "Since M98" clause in the BiDi row
(the M97 clause there stays — it describes the gap M98 closes). Do NOT
rewrite historical eval docs. Logs: builder `~/workspace/m98-logs/`,
parent `~/workspace/m98-logs-v/`.

## 5. Rules (standing)

- Pin stays **25.18.1 exact** (El confirmed 2026-11-20 01:56 WIB, no
  revert). The 25.16.0 backup stays at `~/workspace/m97-logs/` until
  Gate 3 passes on the new pin.
- No engine-code changes beyond the commit signal + its plumbing
  (milestone, TargetEvent, dispatch arms). A second Veyra bug found
  here is a named follow-up, not a fix.
- All long output to log files; concise one-line report-back (see the
  spawn brief). Work in `~/workspace/veyra`. Each `muse.exec` is a fresh
  shell: prefix `export PATH="$HOME/.cargo/bin:$PATH"` AND
  `cd ~/workspace/veyra` in the SAME command as every cargo invocation.
  Run suites SEQUENTIALLY; never start a second full cargo run beside a
  live one. Copy ALL drivers per milestone and update `L=` in EVERY one
  before the first run (M80 lesson).
