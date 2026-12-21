# M57 — JS History API + BiDi `traverseHistory`: Evaluation

Milestone M57 (second of the El-authorized M56–M59 chain).
Plan: `docs/M57_PLAN.md`. Status: IMPLEMENTED, gates green, verified
by the builder; §7 (parent verification) pending.

## 1. What was built

Tier 1 (all landed):

- **JS `history` API** (`veyra-js/src/bindings.rs`, `build_history`
  rewritten): `length` / `state` getters, `scrollRestoration`
  accessor (plain stored attribute, default `"auto"`, invalid values
  ignored — no behaviour, no scrolling exists), `back()` /
  `forward()` / `go(delta)` / `pushState()` / `replaceState()`.
  - `history.state` is `null` initially and after plain navigations.
  - `go(0)` = reload (forward stack intact); out-of-range /
    at-an-end traversals are no-ops, no `popstate`.
  - `pushState` / `replaceState` are same-origin enforced
    (cross-origin throws a `SecurityError` TypeError — Veyra has no
    `DOMException`, the named-`TypeError` convention from M51);
    omitted URL keeps the current URL; a fragment-only change
    still creates the entry; no navigation, no `popstate`.
  - State is cloned synchronously at the call (a `DataCloneError`
    throws synchronously) and the URL is validated synchronously;
    only the mutation itself is deferred.
  - `window.onpopstate` is a new global accessor (no `on*`
    property existed anywhere in Veyra): getter returns the
    callback or `null`; setter registers/replaces one
    `window_listeners["popstate"]` entry (at most one live);
    setting `null`/non-function clears it. It fires alongside
    `addEventListener` handlers, in registration order.
- **State lifecycle**: per-tab `Vec<Option<IdbValue>>` owned by the
  Engine (`Engine.history_states`, next to `storage_maps` /
  `idb_maps`), synced to history length after every
  navigation/traversal. NOT a `HistoryEntry` field (veyra-core
  must not depend on Boa values; entries derive `Eq`) and NOT in
  `TabJs` (rebuilt per load). `setup_js_for` re-injects the
  current entry's state into each fresh runtime via
  `BoaRuntime::set_history_state`, like `set_history_length`.
  State survives traversal back to its entry; plain navigation
  pushes `null`; `replaceState` then traverse away/back restores
  the REPLACED state; `pushState` drops forward states.
- **Deferred traversal** (plan §2, exactly as designed): JS
  history methods only append a `HistoryAction` to a sink;
  `after_js_for` drains it after the script task. Traversals
  run the FULL load (M52 machinery); `pushState`/`replaceState`
  mutate the entry URL + state vector without loading.
  `popstate` fires only for traversals, after the traversal load
  completes (after the new document's scripts run) and before the
  call returns to the driver, with `event.state` = the target
  entry's state. The drain loops (re-takes after each batch) so a
  `popstate` listener queuing more actions applies next, in order.
- **Value conversion reused**: `boa_to_idb_value` /
  `idb_value_to_boa` via the now-`pub(crate)` `clone_js_value` /
  `idb_value_to_boa` (`indexed_db_bindings.rs`). No second
  converter was written. Same clone boundary as IndexedDB:
  symbols/bigints/functions/cyclic → `DataCloneError` TypeError.
- **BiDi `traverseHistory`** (`veyra-bidi/src/dispatch.rs`):
  `{context, delta}` → `{}` on success. Mirrors
  `browsing_context_navigate`: missing/non-integer `delta` →
  `invalid argument`; unknown context → `no such browsing
  context`; delta 0 → reload; out-of-range delta →
  `invalid argument` (plan §0 decision 3, mirroring CDP
  `navigateToHistoryEntry` unknown id → -32602). This unlocks
  `page.goBack()` / `page.goForward()` over Puppeteer/BiDi.
- **Same-document URL notification** (found during Gate 1
  debugging, §5): `pushState`/`replaceState` now emit CDP
  `Page.navigatedWithinDocument` (`navigationType:
  "historyApi"`) and BiDi `browsingContext.historyUpdated`,
  so `page.url()` follows the push in both drivers. The engine
  also now keeps `tab.url` in sync with the current entry's URL
  (it used to stay at the pre-pushState URL).
- **popstate on every traversal path** (found during Gate 1
  debugging, §5): the dispatch moved from the JS drain into the
  shared `navigate_to_history_entry_with_loader`, so CDP
  (`navigateToHistoryEntry` / `goBack` / `goForward`) and BiDi
  (`traverseHistory`) traversals fire `popstate` exactly like
  JS-triggered ones. Reloads never pass through that function,
  so no popstate on reload — correct.

Tier 2: fractional-delta coercion landed — `go()` uses
`to_number` + `trunc() as i32` (NaN → 0 = reload; the saturating
cast keeps out-of-range values as drain no-ops). One line, as
the plan allowed.

Out of scope (not built): bfcache, `scrollRestoration`
behaviour, `hashchange`, `PopStateEvent` constructor,
`window.navigation` / `NavigateEvent` / `beforeunload`, any
change to M52 CDP history behaviour (beyond the popstate
dispatch, which the M52 gates do not assert on).

## 2. Design notes

- **Sink location (deviation from plan §2, §5)**: the pending
  actions live in `HostState` (`history_actions:
  RefCell<Vec<HistoryAction>>`, drained via
  `BoaRuntime::take_history_actions()`), NOT in `TabJs` cloned
  into hooks like `network_sink` — the history native fns only
  have access to `HostState`. Drain point and ordering semantics
  are identical to the plan.
- **URL resolution**: `VeyraUrl::resolve` drops fragments, so
  the binding splits the fragment off first, resolves the rest,
  re-appends `#fragment`. Same-origin check is `(Some(a),
  Some(b)) => a == b`, else throw — opaque origins (`about:blank`,
  `data:`) reject ANY URL argument (Chrome behaviour).
- **`location.href` staleness**: the drain updates the live
  runtime's `document_url` on pushState/replaceState (new
  `BoaRuntime::set_document_url`; none existed), or
  `location.href` would go stale. `document.URL` does not exist
  in Veyra (only the `URL` constructor).
- **`onpopstate` does NOT survive navigation** (correct Chrome
  behaviour — a one-off assignment is lost on the fresh-`TabJs`
  rebuild; the page script must re-assign it). Gate 0's first
  draft forgot this; the test was restructured.
- **Fresh tab entry counts differ per protocol**: CDP tabs start
  with TWO about:blank entries (M52 note); BiDi tabs start with
  ONE. Gates 1/2 (CDP) use lengths 3/4/5 after goto A/B/C;
  Gate 3 (BiDi) uses 1/2/4.
- **Actor lifecycle burst** (beyond the plan — see §5): a JS
  traversal inside `Runtime.evaluate` / `Runtime.callFunctionOn`
  now gets the same burst a `Page.navigate` gets, emitted by the
  actor (`EvaluateOutcome.navigated`, loader-id detection):
  `NavigationStarted` ("init") BEFORE the network drain
  (request before commit, the M44 rule), then
  `DomContentLoaded` (frameNavigated + DCL +
  domContentEventFired) + `InfoChanged` + `ContextsRecreated`
  + `LoadFired` after it. The BiDi side converts the same
  `TargetEvent`s, so this one fix covers BiDi
  evaluate-triggered traversals too.
- **Same-document detection** (actor): `EvaluateOutcome` gained
  `same_document_url: Option<String>`, computed by
  `same_document_url_during_call` (loader unchanged AND tab URL
  changed). The `Page.navigatedWithinDocument` /
  `browsingContext.historyUpdated` events are broadcast from the
  `Evaluate` / `CallFunctionOn` arms after the network drain.
  A full navigation and a same-document change cannot co-occur
  in one call's detection (the loader check excludes it), so no
  ordering question arises; if a pushState follows a traversal
  inside one evaluate, the burst's `frameNavigated` carries the
  final URL.
- **Background-tab traversal switches the active tab**
  (`navigate_to_history_entry_with_loader` calls
  `switch_to_tab`; same as the CDP path — the engine is
  single-active-tab by design). Noted, not changed.
- **`scrollRestoration` resets to `"auto"` on navigation**
  (fresh runtime per load; Chrome's persistence behaviour
  unasserted).
- **A `popstate` listener queuing a further traversal during a
  CDP/BiDi traversal** leaves the action in the runtime sink
  until the next JS entry point drains it (the CDP path has no
  `after_js_for`); the JS-drain path applies it in the same
  drain loop. Edge case, unasserted.

## 3. Gates

Step 0 probe (against the pre-M57 build, `~/workspace/m57-logs/step0-probe.log`):
CDP `typeof history.back/forward/go/pushState/replaceState` all
`"undefined"`, `history.length` 1, `typeof history.state`
`"undefined"`, `typeof history.scrollRestoration` `"undefined"`,
`typeof PopStateEvent` `"undefined"`; raw BiDi
`browsingContext.traverseHistory` → error `"unknown method:
browsingContext.traverseHistory"`; Puppeteer `page.goBack()`
over BiDi → threw `Protocol error
(browsingContext.traverseHistory): unknown method...`. Gap
confirmed exactly as the plan predicted.

Gate 0 — Rust tests, GREEN (`~/workspace/m57-logs/gate0.log`):
`tests/history_js.rs` **13/13** (methods exist + state null
initially; pushState round-trip + survives back; replaceState
then back restores replaced state; pushState without URL keeps
URL, plain nav pushes null; cross-origin pushState throws on
opaque origin + function state throws DataCloneError; go
out-of-range + forward-at-end no-ops; go(0) reload keeps
forward stack; scrollRestoration stored attribute; onpopstate
assignment fires after addEventListener + null clears; pushState
relative URL changes location + entry; pushState absolute
cross-origin URL throws; fragment-only pushState creates entry
with fragment; two back() in one evaluate → two popstates in
order via `localStorage['pop-log']`); M52 `tests/history.rs`
**10/10** (incl. updated
`history_nav_methods_exist_and_length_follows_traversal`,
which replaced
`history_length_is_a_pure_read_and_nav_methods_are_absent`).
New fixture routes `/hist-a`, `/hist-b` in `tests/server.rs`
(`hist_page` helper: popstate logger into `window.__pop` +
`localStorage['pop-log']`).

Gate 1 — `playwright-history-js.mjs`, GREEN, **11/11 steps, 50
OK assertions** (`~/workspace/m57-logs/gate1.log`,
`{"ok":true,"steps":11}`): length/state/types; pushState;
replaceState; back(); go(-2)/go(2); go(0) reload + forward;
no-op forward/go(99); two back() in one evaluate; cross-origin
pushState throws; state survives real navigation + CDP goBack;
onpopstate. See §5 for the two debugging rounds this gate
needed (driver-race waits; `navigatedWithinDocument`).

Gate 2 — `cdp-history-js.mjs`, GREEN, **11/11 steps, 56 OK
assertions** (`~/workspace/m57-logs/gate2.log`,
`{"ok":true,"steps":11}`): same surface via raw CDP
`Runtime.evaluate` + `Page.getNavigationHistory` (which proves
the pushState entry: URL `/c1`, title `Page C`, currentIndex
4; replaceState entry URL `/c2`). CDP tab starts with ONE
blank entry (length 4 after A/B/C). Step 10 asserts the CDP
`goBack` landing fires popstate (`pop-log` `{"p":"B1"};`).

Gate 3 — `puppeteer-traverse-history-bidi.mjs`, GREEN,
**10/10 steps, 42 OK assertions**
(`~/workspace/m57-logs/gate3.log`, `{"ok":true,"steps":10}`):
`page.goBack()` / `page.goForward()` over Puppeteer/BiDi;
pushState/replaceState with `page.url()` following the push
(`historyUpdated` event); JS `history.back()` evaluated over
BiDi; goBack-to-blank returns `null`; goBack/goForward past
the ends throw `invalid argument` (URL stays); cross-origin
pushState throws; onpopstate. BiDi tab starts with ONE blank
entry (length 4 after A/B/C).

## 4. Battery + regressions

Full regression suite, unmodified (parent's
`run-regressions.sh`, copied to `~/workspace/m57-logs/`):
**57/57 pass, 0 fail**
(`~/workspace/m57-logs/regression-summary.log`) — 51 devtools
scripts (19 Playwright incl. the new `playwright-history-js`,
29 CDP incl. the new `cdp-history-js`, plus extras
`playwright-probe` / `playwright-test` /
`playwright-wikipedia`) + 6 BiDi scripts (4 named + the new
`puppeteer-traverse-history-bidi` + `puppeteer-locate-nodes-bidi`).
M56 total was 54; the +3 are the new M57 gates.

Battery (fixed driver `~/workspace/m57-logs/run-battery.sh`,
workspace runs `--no-fail-fast`, m11 via veyra-style +
veyra-layout), after the stale-assertion fix (§5):

- default: **1036 passed / 0 failed** (M56: 1023/0; +13 = the
  new `history_js` tests)
- real-text: **1056 / 0** (M56: 1043/0; +13)
- no-default: **1036 / 0** (M56: 1023/0; +13)
- stub (`-p veyra-js --no-default-features`): **45 / 0**
  (baseline 45)
- true no-default (`-p veyra-engine-api
  --no-default-features`): **70 passed / 47 failed** — failure
  set byte-identical to M56 (diffed, 47/47)
- paint: **38 / 0** (M56: 38); bidi: **42 / 0** (M56: 42);
  devtools: **106 / 0** (M56: 106)
- M11 hashes: style ✓, geometry ✓ (correct crates)
- fuzz: **2000/2000, 0 panics** (`fuzz.log`)

The first battery run exited 101 on default/realtext/
nodefault with exactly ONE failure (see §5); after the fix,
all three re-ran exit 0. The first battery run was also
interrupted by a runtime restart mid-default-run (only the
default step had started; its log was partial); it was
re-run cleanly from the top — no partial effects.

## 5. Deviations from the plan (and why)

1. **History sink lives in `HostState`, not `TabJs`.** The
   plan's §2 put the pending-action sink in `TabJs` cloned
   into hooks (the `network_sink` shape). The history native
   fns only have access to `HostState`, so the sink is
   `HostState.history_actions: RefCell<Vec<HistoryAction>>`,
   drained via `BoaRuntime::take_history_actions()`. Drain
   point and ordering semantics are identical.
2. **Gate 1's first failure was a racy test pattern, not an
   engine bug — but it exposed a real engine gap (items 3–4).**
   Step 4 (`evaluate(back); title()`) returned `Loading
   <url>`. Root cause, proven from the Playwright 1.65.0
   driver source (`coreBundle.js`): `page.title()` runs
   inside `raceAgainstEvaluationStallingEvents`, and
   `Network.requestWillBeSent` sets `_pendingDocument` AND
   invalidates any in-flight evaluate ("Navigation interrupted
   the evaluation") — so a `title()` sent immediately after a
   JS-triggered traversal always loses. In real Chrome the
   `requestWillBeSent` arrives BEFORE the evaluate reply (the
   navigation starts synchronously with `back()`), so the same
   pattern returns `Loading...` against Chrome too; real
   scripts must wait (`waitForNavigation` / `waitForURL`),
   as the M52 gate already does (it only ever reads state
   after `page.goBack()`, which waits). The gate now waits:
   `waitForURL('**/a')` after single traversals,
   `Promise.all([waitForNavigation(), evaluate(go(0))])` for
   the reload (URL unchanged), `waitForURL` for the two-back()
   step (waitForNavigation would resolve after the FIRST load
   and race the second traversal). The engine burst itself was
   proven correct by a raw-CDP probe (title "Page A" ✓,
   popstate ✓) before the gate was touched.
3. **`Page.navigatedWithinDocument` /
   `browsingContext.historyUpdated` (engine addition beyond
   the plan).** The `waitForURL` fix in (2) still failed: the
   wait resolved immediately because Playwright's `frame._url`
   was stale (`/a` after a `replaceState` to `/a2`) — no event
   ever told the driver the URL changed. Chrome sends
   `Page.navigatedWithinDocument` (`navigationType:
   "historyApi"`) for the history API, which Playwright maps
   to `frameCommittedSameDocumentNavigation` → `frame._url =
   url`; Puppeteer sets `BrowsingContext.#url` from BiDi
   `browsingContext.historyUpdated`. Implemented via a new
   `TargetEvent::NavigatedWithinDocument`, detected in the
   actor (`EvaluateOutcome.same_document_url`, loader
   unchanged + URL changed), emitted from the `Evaluate` /
   `CallFunctionOn` arms, converted in both servers. This
   required a second engine fix: the pushState/replaceState
   drain updated the history entry URL and the runtime's
   `document_url` but never `tab.url`, so the actor's URL
   snapshot saw no change — `apply_history_action` now sets
   `tab.url = new_url` in both arms (the tab's URL IS the
   current entry's URL). Proven by the raw-CDP probe:
   `Page.navigatedWithinDocument {... "url": ".../a1"}` after
   pushState.
4. **popstate moved to the shared traversal path (engine
   addition beyond the plan).** Gate 1 step 11 expected the
   CDP `goBack` landing (step 10) to log a popstate; it
   logged none — the dispatch lived only in the JS drain, so
   CDP/BiDi traversals silently skipped it. Per spec, popstate
   fires on ANY traversal regardless of trigger. The dispatch
   moved into `navigate_to_history_entry_with_loader` (both
   load arms: stored-HTML and re-fetch), guarded by
   `landed == index` (the drain's old guard: a new document's
   own scripts traversing mid-load already dispatched the
   inner popstate); the drain's copy was removed. Reloads
   never pass through that function, so no popstate on reload.
5. **Gate 3's "goBack at start = no throw" needed
   pinning down.** Probed empirically (`probe-bidi-goback.mjs`,
   debug binary): fresh BiDi tab has ONE blank entry; `goBack`
   from A to the blank returns `null` (no throw, URL
   `about:blank`); a FURTHER `goBack` throws `invalid
   argument history delta -1 out of range (current index 0, 2
   entries)` and the URL stays. The gate asserts exactly that
   (the plan's §0 decision 3 — out-of-range delta is an error
   — governs the past-the-start case; the "no throw" line
   covers the landing on the blank).
6. **Gate 3 step 8 was miscounted (test fix, not engine).**
   The first draft expected `goForward` past the end to throw
   after three forwards — but step 2's pushState had left the
   C2 entry in the forward stack, so the fourth forward lands
   on C2 (title Page C, state C2) and only the fifth throws.
   The gate now asserts the C2 landing explicitly.
7. **Stale battery assertion (test fix, not engine).**
   `runtime::tests::unimplemented_web_apis_are_reference_errors`
   asserted `history.back/forward/go/pushState/replaceState`
   "must not exist" (the M52 minimal-history shape). M57
   implements them, so the test now asserts the M57 shape:
   the five methods exist as functions, `state` is `null`,
   `scrollRestoration` is `"auto"` in the empty runtime.
   (First attempt used `eval_str("history.state")`, which
   panics on a Null result — `String(history.state)` is the
   correct form, as with `history.length`.)
8. **Actor burst (item in §2, beyond the plan).** The plan
   did not foresee the driver-lifecycle gap for
   evaluate-triggered traversals; the actor now emits the
   full burst (`NavigationStarted` before the network drain,
   the rest after) for `Evaluate` / `CallFunctionOn` when
   the loader id changed during the call. Genuine M57 scope
   addition for the parent to judge in §7.

## 6. Follow-ups (not done, need a pick or a later milestone)

Carried over (unchanged): `values`-maps audit (661,032
entries), 304 heuristic freshness, architecture-review recs 2
+ 3, storage Proxy `defineProperty` trap, multi-tab
same-context external-sheet loss (M47), `browserContext.route()`
fan-out, JS `fetch()` interception, `Page.navigate` reply-at-DCL,
innerText cross-node whitespace collapse, OPFS + service workers,
IDB cursor advance/delete/update + onversionchange +
deleteObjectStore gate coverage, bfcache, CreateTarget
double-blank, memory-served traversal bypassing Fetch
interception, the 47 ungated js-dependent true-no-default tests,
evaluate-on-never-navigated-blank-tab Playwright hang,
`Target.attachToBrowserTarget` (newCDPSession), an XPath engine,
an accessibility tree, iframes/sub-frames, shadow DOM, immediate
Boa-side ref release in `script.disown`, exact per-text-node
fragment rects for Range + partial-range shrinking (M54),
`Document` global + `DOMRect` + real getClientRects fragment
lists (M54 — M58 next), `createTreeWalker` + `NodeFilter` (M58
next), `window.getSelection`/`Selection` + `isContentEditable`
+ contenteditable typing + Range mutation methods (M54 — M58
next), reactive img fetch on `src` set (M54),
`HTMLInputElement.checked` / `check()` / `selectOption()` /
`setInputFiles()`, the corrupt 1×1 PNG fixture in
`cdp-preload.mjs:57`, select width = longest option + arrow +
`optgroup` labels (M55 divergence), per-type input widths,
`type=file` rendering, `datalist`, `fieldset`/`legend` layout,
UA padding/border/font styling for controls, form submission,
`ismap`/`usemap` click coordinates, `alt`-text rendering,
broken-image icon rendering.

New from M57:

- A `popstate` listener queuing a further traversal during a
  CDP/BiDi traversal drains only at the next JS entry point
  (asymmetry vs the JS-drain path, which applies it in the
  same drain loop) — §2.
- A `pushState` after a traversal inside ONE evaluate has no
  same-document event of its own (the burst's `frameNavigated`
  carries the final URL) — §2.
- `scrollRestoration` persistence across navigations is
  unasserted (resets to `"auto"` on navigation; Chrome's
  behaviour unasserted) — §2.
- Traversal from a background tab's JS switches the active tab
  (engine is single-active-tab by design) — §2.
- The actor-burst fix (§5 item 8) is a genuine scope addition
  beyond the plan for the parent to judge in §7.

## 7. Parent verification (2026-11-10 ~16:20 WIB)

All numbers below are the parent's own runs (logs
`~/workspace/m57-logs-v/`), not the builder's.

- **Gate 0: 13/13 + 10/10** — `cargo test -p veyra-engine-api
  --test history_js --test history`, exit 0.
- **Gate 1: 11/11** (`playwright-history-js.mjs`,
  `{"ok":true,"steps":11}`), **Gate 2: 11/11**
  (`cdp-history-js.mjs`, `{"ok":true,"steps":11}`),
  **Gate 3: 10/10** (`puppeteer-traverse-history-bidi.mjs`,
  `{"ok":true,"steps":10}`).
- **Regressions: 57/57** — every script in both client dirs,
  parent's `run-regressions.sh`; each log's last line
  `"ok":true`. Named suite 19 Gate 1 + 29 Gate 2 + BiDi 6.
- **Battery (fixed driver, `--no-fail-fast`, m11 in the right
  crates): default 1036/0, real-text 1056/0, no-default
  1036/0, stub 45/0, paint 38, bidi 42, devtools 106**
  (extracted from the parent's own default log),
  **true no-default 70/47** (exit 101, expected — failure
  set diffed against M56's: **47/47 byte-identical**),
  **M11 style ✓ / geometry ✓, fuzz 2000/2000, 0 panics**.
- **Code read by the parent:** `build_history` + URL
  validation (`bindings.rs:3677–3840`), the `after_js_for`
  drain + `apply_history_action` (`lib.rs:1420–1640`),
  the `popstate` dispatch in
  `navigate_to_history_entry_with_loader` (`lib.rs:3244`),
  `dispatch_popstate` (`runtime.rs:2245`), the BiDi handler
  (`dispatch.rs:1391–1500`), the actor burst +
  `same_document_url_during_call` (`actor.rs:1640–1745,
  2362–2426`), and the updated stale test
  (`runtime.rs:3273`).

**Deviation verdicts (all ACCEPTED):**

1. **Sink in `HostState`, not `TabJs`.** The plan's TabJs
   shape was aspirational — the history native fns only
   have `HostState`. Drain point and ordering semantics are
   identical to the plan (parent read the drain loop).
2. **Gate 1 race fix (`waitForURL` after a JS traversal).**
   Honest: the gate waits for the URL the traversal lands
   on, then reads state — the same pattern real Chrome
   needs. The comment documents the driver mechanism
   correctly (`requestWillBeSent` invalidates the in-flight
   evaluate), and the engine burst was proven correct by a
   raw-CDP probe before the gate was touched.
3. **`Page.navigatedWithinDocument` /
   `browsingContext.historyUpdated` + `tab.url` sync.**
   In-scope, not creep: a `pushState` that leaves
   `page.url()` stale is a broken history API, and Chrome
   sends `navigatedWithinDocument` for exactly this. The
   detection (loader unchanged + URL changed) is mutually
   exclusive with the full-navigation burst by the loader
   check, and the builder proved the event on the wire
   with a raw-CDP probe.
4. **`popstate` moved into the shared traversal path.**
   A genuine **M52 bug fix**: CDP/BiDi traversals silently
   skipped `popstate` before M57. The `landed == index`
   guard prevents a double-fire when the new document's own
   scripts traverse again mid-load. Gate 1 step 11 (CDP
   `goBack` landing logs the popstate) proves it.
5. **Gate 3 goBack-at-start semantics.** Probed
   empirically: landing on the blank returns `null`
   (Puppeteer semantics — no document navigation), going
   past the start throws `invalid argument` per the plan's
   §0 decision 3. The gate asserts both.
6. **Gate 3 step-8 miscount.** Test fix, not engine: the
   C2 landing is now asserted explicitly.
7. **Stale battery assertion.** Justified CONTRACT update,
   parent-read: the test asserted the M52 minimal-history
   shape; M57 implements the methods. The new assertions
   are stronger (five methods exist as functions, `state`
   null, `scrollRestoration` auto), not a weakening.
8. **Actor burst for evaluate-triggered traversals.**
   Required: without the lifecycle burst the driver keeps
   a pending document and reads the title as
   `Loading <url>`. The order (NavigationStarted before the
   network drain, the rest after) matches Chrome's
   request-before-commit rule, and one fix covers both CDP
   and BiDi (same `TargetEvent`s).

**Parent findings (new, not in §§1–6):**

- **Doc nit:** eval §2 says "CDP tabs start with TWO
  about:blank entries" while Gate 2's header says ONE.
  Both are true for their own setups — Playwright-created
  pages start with two, the raw-CDP tab the gate creates
  starts with one. The §2 sentence should name the setups.
- **`history.state` identity is NOT Chrome's:** M57's
  `get_state` converts the stored `IdbValue` anew on every
  read, so `history.state === history.state` is `false`
  for object states; Chrome caches the deserialized value
  per document. Unasserted anywhere — carried as a
  follow-up (M58 plan §6).
- The three failed execs in the builder's record (exit 1)
  are accounted for: the Gate 1 first failure, the
  stale-assertion battery exit 101, and the runtime-restart
  interruption — all explained in §5. The final battery is
  a clean full rerun (progress file: every step exit 0
  except the expected true-no-default 101).

**Verdict: M57 DONE.** `page.goBack()` / `page.goForward()`
work over Puppeteer/BiDi for the first time, the JS history
API is complete through `popstate`, and the two
beyond-plan engine additions (same-document URL events,
popstate on every traversal path) are the correct fixes,
not scope creep.
