# M57 — JS `history` API + BiDi `traverseHistory`

**Status: DONE — verified by parent 2026-11-10 ~16:20 WIB.
Authorized by El 2026-11-10 13:35 WIB ("oke selesaikan
semua" — chain M56→M59, no fresh pick between steps).
Post-M56 baselines (parent-verified): default 1023,
real-text 1043, no-default 1023, stub 45, paint 38,
bidi 42, devtools 106, true no-default 70/47, M11 hashes
unchanged, fuzz 2000/2000, regressions 18 Gate 1 + 28
Gate 2 + BiDi 4/4 (named suite; 54 scripts total in the
two client dirs, all green).**

## §0. Audit (parent, verified from source)

### What exists today

- `window.history` exists with **only `length`**
  (`veyra-js/src/bindings.rs:3682`, `build_history`).
  `back` / `forward` / `go` / `pushState` /
  `replaceState` / `state` / `scrollRestoration` are
  all absent. `set_history_length` is called from the
  engine per document load (`lib.rs:1091`).
- The engine history stack is `History`
  (`veyra-core/src/history.rs`): index-based,
  `push` (truncates forward entries),
  `replace_current`, `go_to`, `back`, `forward`,
  `can_go_back/forward`, `len`. Entries
  (`HistoryEntry`: url/title/html) keep HTML only for
  the last 20 (M47 Phase 3). **Entries have NO state
  field.**
- Engine traversal exists: `navigate_to_history_entry`
  / `navigate_to_history_entry_with_loader`
  (`lib.rs:2956/2967`) + `traverse_to_stored` (3080).
  Mutations happen in veyra-core (`tab.rs:65` push,
  `:86`/`:104` replace_current, `browser.rs:264/278`
  back/forward).
- **A fresh `TabJs` is built per load** (comments at
  `lib.rs:165,181`). So `history.state` CANNOT live in
  the runtime — it must live engine-side and be
  re-injected into each fresh runtime at setup, like
  `set_history_length`.
- Window event dispatch exists: `dispatch_event_at_window`
  (`veyra-js/src/events.rs`, called at
  `bindings.rs:6157` — M24). A `popstate` dispatch after
  a traversal load reuses it.
- `after_js_for` (`lib.rs:1379`) runs after EVERY JS
  entry point (called at 1371 — the evaluate wrapper —
  and at 1593 in `tick_js`): it drains mutation flags
  and the fetch network records. **This is the drain
  point for a pending traversal** (see §2).
- The `fetch()` hook pattern is the host-hook template:
  the engine installs shared sinks into the runtime at
  setup (`setup_js_for`, `lib.rs:973`), the JS native
  fns write records into them, `after_js_for` drains
  them into the engine. A history sink follows the
  same shape.
- Value conversion exists and is reusable:
  `boa_to_idb_value` (`veyra-js/src/indexed_db_bindings.rs:142`,
  depth limit + cycle stack) converts a Boa value into
  the structured-clone-like Rust enum `IdbValue`
  (`indexed_db.rs:65`: Undefined/Null/Bool/Number/
  String/Bytes/Date/Array/Object) — and a reverse
  conversion exists (builder finds its name; M51 uses
  it to materialize stored values).
- BiDi dispatch (`veyra-bidi/src/dispatch.rs`) has
  `browsingContext.create/navigate/getTree/close/
  captureScreenshot/reload/activate/locateNodes` —
  **no `traverseHistory` yet**. The `navigate` handler
  (`browsing_context_navigate`, ~1322) is the template
  for the new handler.
- Driver contract (verified from Puppeteer-core 25.16.0
  source): `BrowsingContext.traverseHistory(delta)`
  sends `browsingContext.traverseHistory`
  `{context, delta}` (`BrowsingContext.js:345`); Puppeteer
  `Page.goBack/goForward` (`Page.js:811/814`) call it
  with delta −1/+1. **M57 unlocks `page.goBack()` /
  `page.goForward()` over Puppeteer/BiDi.**

### The three design decisions (parent's, builder verifies)

1. **State storage: a per-tab `Vec<Option<IdbValue>>`
   owned by the Engine, synced to the history length
   after every navigation/traversal** (truncate/extend
   with `None`, states kept by index). NOT a field on
   `HistoryEntry` (veyra-core must not depend on Boa
   values, and the entry derives `Eq`) and NOT in
   `TabJs` (rebuilt per load). The sync runs at the
   sites that already update `history_length`
   (`setup_js_for` + after each traversal). The
   `IdbValue` domain is much closer to Chrome's
   structured clone than a JSON string (keeps
   `undefined`, `Date`, nested objects/arrays); values
   outside that domain are converted by
   `boa_to_idb_value`'s existing rules (builder records
   exactly what happens to functions/symbols/circular
   refs — reuse, do not invent a second converter).
2. **Traversal is deferred, never inline.** A JS
   `back()/forward()/go()` native fn must NOT run a
   full load while the engine is mid-`evaluate` (the
   runtime borrow is live; a reentrant load would
   panic or corrupt). The native fn appends to a
   pending queue (a `Vec<i32>` of deltas, in call
   order — two `back()` calls in one task traverse
   twice), and `after_js_for` drains it after the
   script task returns. `pushState`/`replaceState`
   are NOT navigations: they apply synchronously in
   the drain too (same sink, ordered with traversals),
   mutating the entry URL + state vector without
   loading. `popstate` fires only for traversals, after
   the traversal load completes (after the new
   document's scripts run), with `event.state` =
   the target entry's state.
3. **BiDi out-of-range delta is an error.** A
   `traverseHistory` whose target index is out of range
   cannot be performed; return `invalid argument`
   (mirrors CDP `navigateToHistoryEntry` with an
   unknown id → −32602). The builder records the
   choice in the eval and the gate asserts it. `delta`
   missing / non-integer → `invalid argument`; unknown
   context → `no such browsing context` (same shape as
   the `navigate` handler's errors — builder copies
   the existing error construction).

## §1. Scope

### Tier 1 (must)

1. **JS `history` API** (`window.history`):
   `length` (exists), `state` (current entry's state,
   `null` initially and after plain navigations),
   `back()`, `forward()`, `go(delta)` (integer delta;
   `go(0)` = reload via the existing reload path;
   out-of-range / at an end = no-op, no `popstate`),
   `pushState(state, unused, url?)` (new entry, same
   document, forward entries dropped, `length` +1,
   URL updated, NO navigation, NO `popstate`),
   `replaceState(state, unused, url?)` (current entry
   replaced in place, `length` unchanged, NO navigation,
   NO `popstate`), `scrollRestoration` as a plain
   stored attribute default `"auto"` (Veyra has no
   scrolling — NO behaviour, documented),
   `popstate` event on `window` (fires on traversals
   only, `event.state` = target entry's state;
   `window.onpopstate` assignment + `addEventListener`
   both work).
2. **URL rules for pushState/replaceState:** relative
   URLs resolved against the document URL; same-origin
   required, cross-origin throws (builder checks the
   existing error-throwing convention from source and
   uses the closest honest error type, recording it —
   do NOT invent a `DOMException` if none exists).
   `url` omitted/`undefined` = keep the current URL.
   A `pushState` URL that only changes the fragment
   (or is identical) still creates the entry (spec).
3. **State lifecycle:** `history.state` survives a
   traversal back to its entry (navigating away and
   back restores the entry's state); a plain navigation
   (`goto`/link) pushes a fresh entry with state
   `null`; `replaceState` on a pushed entry then
   traversing away and back restores the REPLACED
   state; forward entries dropped by a `pushState`
   lose their states with them.
4. **BiDi `browsingContext.traverseHistory`:**
   `{context, delta}` → traverses by delta through
   the same engine path as CDP
   `navigateToHistoryEntry` (full load, no push;
   memory-served triplet rule from M52 applies — a
   traversal must still emit the document
   `requestWillBeSent` with `requestId == loaderId`
   so drivers' `waitForNavigation` resolves).
   Result `{}` on success. Errors per §0 decision 3.
5. **Step 0 probe (builder's first action, recorded
   in the eval):** run `typeof history.back`,
   `history.length`, `history.state` and a
   `browsingContext.traverseHistory` call against the
   CURRENT build — expect `back` undefined, `state`
   undefined, BiDi error. Also probe
   `page.goBack()` over Puppeteer/BiDi today (expect
   a protocol error naming the missing method).

### Tier 2 (land if cheap; otherwise named follow-up)

- `history.go()` with a fractional delta (spec:
  ToInteger — `go(1.9)` = `go(1)`; `go(NaN)` = `go(0)`
  = reload). If the integer coercion is one line,
  land it; else record it.

### Explicitly OUT of scope

- bfcache (traversal re-runs the full load, M52
  behaviour unchanged).
- `scrollRestoration` behaviour (no scrolling exists).
- `hashchange` events (fragment-only `pushState`
  creates the entry but fires no `hashchange` — Chrome
  does not fire it for pushState either; a real
  fragment navigation firing `hashchange` is a
  separate milestone).
- `PopStateEvent` constructor (the engine dispatches
  the event with a `state` own-property; a constructible
  `PopStateEvent` global is a follow-up).
- `window.navigation` API, `NavigateEvent`, `beforeunload`
  / `promptUnload` semantics.
- Any change to M52's CDP history behaviour.
- M11 hashes must not move.

## §2. Design notes for the builder

- **Sink shape (follow the `fetch()` / network-sink
  pattern):** a shared `Rc<RefCell<Vec<HistoryAction>>>`
  installed in `setup_js_for`, where `HistoryAction` =
  `PushState { state: IdbValue, url: Option<String> }`
  | `ReplaceState { state: IdbValue, url: Option<String> }`
  | `Traverse { delta: i32 }`. The JS native fns ONLY
  append (converting the state with
  `boa_to_idb_value` at capture time — the value must
  be frozen at the call, not re-read later) and return
  `undefined` immediately. `after_js_for` drains the
  sink IN ORDER after the script task: push/replace
  mutate the core history entry + the engine's state
  vector (push = clone the current entry with the new
  URL, `history.push`, state vector truncate-forward +
  push; replace = `replace_current` with the new URL,
  state vector[current] = state); traversals run the
  engine traversal path and then dispatch `popstate`
  on the new document's window.
- **URL resolution for pushState/replaceState:** the
  native fn needs the document URL — take it from the
  runtime the same way the `fetch()` hook takes
  `fetch_doc_url` in `setup_js_for`. Same-origin check
  = scheme + host + port equal (fragment ignored for
  the origin comparison). A URL that fails to parse →
  throw (same error convention as the cross-origin
  case — record it).
- **State re-injection:** `setup_js_for` already calls
  `set_history_length`; add `set_history_state` (or
  the equivalent) that converts the current entry's
  `IdbValue` back into a Boa value in the fresh runtime
  (reuse the M51 reverse conversion). `history.state`
  is an accessor reading that stored value (like
  `length` reads `history_length`).
- **popstate dispatch:** after the traversal load
  completes (scripts ran), dispatch on the new
  document's window via `dispatch_event_at_window`
  with an event object carrying a `state` property
  (follow the M24 `CustomEvent` `detail` pattern for
  attaching the payload — builder reads it). The
  dispatch must happen BEFORE the traversal call
  returns to the driver (CDP/BiDi/Playwright), so a
  driver's `page.evaluate("history.back()")` resolves
  after the event fired. A traversal that lands on an
  entry whose document could not be restored (stripped
  HTML beyond the 20-entry cap — re-fetch path, M52)
  still fires `popstate` after ITS load completes.
- **BiDi handler:** mirror `browsing_context_navigate`
  (param extraction, context resolution, error shapes).
  Resolve the target index as `current + delta`,
  bounds-checked; call the engine traversal path the
  CDP actor uses (`navigate_to_history_entry_with_loader`
  via the actor — read `actor.rs:857` + `server.rs:2529`
  for the exact call shape; the BiDi actor has its own
  wrapper — builder finds it). `delta: 0` = reload
  (same as JS `go(0)`).
- **`history.length` after pushState during a
  traversal's scripts:** the drain is ordered, so a
  pushState recorded by the NEW document's scripts
  applies after the traversal — correct per spec
  (the push happens in the new document's task).
- **Do NOT** run the traversal from inside a native
  fn, do NOT store Boa values in `HistoryEntry`, do
  NOT store the state vector in `TabJs` (rebuilt per
  load — it would silently lose states on the first
  navigation).

## §3. Gates (all must be green; builder writes them)

- **Gate 0 — Rust tests.**
  - State-vector sync: push truncates forward states;
    replace keeps length; traversal preserves states
    by index; a fresh navigation appends `None`.
  - `pushState` URL validation: same-origin relative
    + absolute OK; cross-origin rejected; unparseable
    rejected; omitted URL keeps the current URL.
  - `history.state` round-trip through
    `boa_to_idb_value` + the reverse conversion for
    the `IdbValue` domain (object/array/nested,
    `undefined`, `Date`, number/string/bool/null).
  - `popstate` dispatch: a window listener receives
    the event with the target entry's state; no event
    for `pushState`/`replaceState`; no event for an
    out-of-range `go()`.
  - BiDi param parsing: missing/non-integer `delta` →
    `invalid argument`; unknown context → `no such
    browsing context`; out-of-range delta →
    `invalid argument` (§0 decision 3).
- **Gate 1 — Playwright.** NEW
  `playwright-history-js.mjs`: local A/B/C fixture
  (same shape as M52's, each page with a marker +
  a script that can push state). Steps: (1) `length`
  after A→B→C is 3, `state` null; (2) `pushState`
  on C → length 4, `state` deep-equals, URL changed,
  marker/title UNCHANGED, no `popstate` fired;
  (3) `replaceState` → length still 4, state
  updated; (4) `back()` → lands on C (original),
  `popstate` fired once with state `null`, URL back;
  (5) `go(-2)` → lands on A, `popstate` fired, state
  = A's pushed state; (6) `go(0)` → reload (marker
  script re-ran), forward stack INTACT (`forward()`
  still lands on B); (7) `forward()` at the end +
  `go(99)` → no-ops (URL unchanged, no `popstate`);
  (8) two `back()` calls in ONE evaluate → lands two
  entries back, exactly two `popstate` events, in
  order; (9) cross-origin `pushState` throws
  (assert it throws; record the error type);
  (10) `history.state` survives a real navigation
  away and a `goBack()` to the pushed entry
  (CDP `page.goBack()` — M52 path — restores the
  state); (11) `window.onpopstate` assignment fires.
- **Gate 2 — raw CDP.** NEW `cdp-history-js.mjs`:
  same surface via `Runtime.evaluate` + CDP
  `Page.getNavigationHistory` proving the pushState
  entry exists (length +1, URL changed, new entry
  id) and that a traversal moves the current index;
  `popstate` observed via an in-page log read back
  with `Runtime.evaluate`.
- **Gate 3 — BiDi/Puppeteer.** NEW
  `puppeteer-traverse-history-bidi.mjs` (in
  `crates/veyra-bidi/tests/client/`): goto A→B→C,
  `page.goBack()` → B (URL + title), `page.goForward()`
  → C, `page.goBack()` at the start → no throw, URL
  stays; `page.evaluate("history.back()")` over BiDi
  → lands on the previous page AND the page's
  `popstate` log shows one event with the right state.
- **Regressions (must stay green, unmodified):** Gate 1
  18 scripts, Gate 2 28 scripts, BiDi 4 scripts
  (post-M56 named suite) + the 4 extra scripts the
  parent runs (`playwright-probe`, `playwright-test`,
  `playwright-wikipedia`, `puppeteer-locate-nodes-bidi`).
  Pay special attention to `playwright-history.mjs` /
  `cdp-history.mjs` (M52 — the traversal path must not
  change) and `playwright-storage.mjs` /
  `playwright-indexeddb.mjs` (the `IdbValue` conversion
  is shared — a change there is a regression in M51).

## §4. Battery + guardrails (parent-verified baselines)

- Post-M56 baselines: **default 1023, real-text 1043,
  no-default 1023, stub 45, paint 38, bidi 42,
  devtools 106, true no-default 70/47.** New tests ADD
  to the counts; a DROP is a regression until proven
  otherwise.
- **Battery driver (MANDATORY):** copy the parent's
  fixed driver `~/workspace/m56-logs-v/run-battery.sh`
  to `~/workspace/m57-logs/` and use it — workspace
  runs with `--no-fail-fast`, m11 via `veyra-style` +
  `veyra-layout`. Do NOT write a fresh driver from
  the M56 builder's copy (it had both bugs).
- **M11 hashes must not move** (style
  `0x6a9085a8656cf962`, flex-grid `0xcb0928bc735737b3`;
  geometry layout-1000 `0x4ce347036db9a169`,
  layout-10000 `0x4b8561e050956a0d`, layout-block
  `0x8c6fc9f7a14434c7`, layout-flex100
  `0xbe223f555cf2551a`, layout-grid10x10
  `0xd91d7e71817466e3`, layout-flex-in-grid
  `0x096f805fbe8b3dbc`).
- **Fuzz 2000/2000, 0 panics** (`./target/release/veyra
  fuzz --iterations 2000 --seed 42`).
- True no-default (`-p veyra-engine-api` alone,
  `--no-fail-fast`): post-M56 baseline **70 passed /
  47 failed** — all failures pre-existing js-dependent
  tests with no `cfg` gate. No new failure class.
- Run suites SEQUENTIALLY on the idle VM (M53 orphan
  lesson). The known flake
  `m12_probe_layouts_stay_out_of_phases` may fail a
  run once — confirm by isolated re-run, do not
  chase it.
- `grep -rn "m57-" crates/` must be 0; no frozen
  script changed.

## §5. Files the builder will most likely touch

- `crates/veyra-js/src/bindings.rs` — `build_history`
  (methods + `state` accessor), the history sink
  installation in the globals setup.
- `crates/veyra-js/src/runtime.rs` — `HostState`
  (pending queue / sink handle), `set_history_state`.
- `crates/veyra-js/src/indexed_db_bindings.rs` —
  reuse of `boa_to_idb_value` + the reverse
  conversion (no new converter).
- `crates/veyra-engine-api/src/lib.rs` —
  `after_js_for` drain, the engine's per-tab state
  vector + sync, `setup_js_for` state re-injection,
  `popstate` dispatch after traversal.
- `crates/veyra-bidi/src/dispatch.rs` — new
  `browsingContext.traverseHistory` handler (+
  command-table entry).
- `crates/veyra-devtools/tests/client/playwright-history-js.mjs`
  (NEW), `cdp-history-js.mjs` (NEW).
- `crates/veyra-bidi/tests/client/puppeteer-traverse-history-bidi.mjs`
  (NEW).
- `docs/HISTORY_JS_EVALUATION.md` (NEW) — the eval doc,
  §§1–6 by the builder; parent writes §7.

## §6. Named follow-ups (NOT this milestone)

- bfcache (traversals re-run the full load).
- `scrollRestoration` behaviour (needs scrolling).
- `hashchange` on real fragment navigation.
- Constructible `PopStateEvent`.
- `window.navigation` / `NavigateEvent` /
  `beforeunload`.
- `history.go()` fractional-delta coercion (if Tier 2
  does not land).
- Structured-clone fidelity beyond the `IdbValue`
  domain (Map/Set/ArrayBuffer views are already
  `Bytes` where the converter supports them —
  builder records the exact boundary).
- `history.state` for entries restored from stripped
  HTML (beyond the 20-entry cap — the state vector
  survives, the document re-fetches; verify the
  pairing holds past the cap in a later milestone).
