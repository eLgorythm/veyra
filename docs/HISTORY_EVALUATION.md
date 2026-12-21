# M52 — Navigation History Evaluation (§§1–6)

Navigation history through the real Playwright driver:
`page.goBack()` / `page.goForward()` via `Page.getNavigationHistory` +
`Page.navigateToHistoryEntry`, with the full load on traversal
(parse → fresh `TabJs` → DCL → subresources → scripts) and no push,
plus Tier 2 (`Page.goBack` / `Page.goForward` CDP methods, JS
`history.length`) and one pre-existing bug the gates exposed: the
CDP reload path re-navigated WITH push since M21, silently
truncating the forward stack.

Status: **all gates green** (Gate 0 10/10, Gate 1 8/8, Gate 2 5/5,
Gate 3 battery + regressions + fuzz — numbers in §4.4). §7 (the DONE
decision) is the parent's, not written here.

Logs: `~/workspace/m52-logs/` (gate logs, battery logs, `m11-*.txt`,
`fuzz.txt`, `regress-*.txt`).

## §1 — The gap, and the driver contract (re-verified from source)

### §1.1 — What was blocked

Before M52 the engine had a complete in-memory history stack
(`History`: index-based, push truncates forward, `replace_current`,
`back`/`forward`, HTML kept for the last 20 entries only — M47
Phase 3) and `Browser::go_back`/`go_forward` moved the index and
re-parsed the stored HTML, but there was NO engine-level traversal
method and NO CDP surface at all (`grep` for
`navigateToHistoryEntry`/`getNavigationHistory` in `.rs` = 0 hits).
`Tab::restore_entry` re-parsed stored HTML but did NOT run JS,
styles, subresources, scripts, DCL/load — a back-navigation restored
a dead document. Playwright's `page.goBack()` therefore had nothing
to call: the driver needs `Page.getNavigationHistory` +
`Page.navigateToHistoryEntry`, and the server must emit the full
navigation lifecycle for the traversal or `goBack()` times out.

### §1.2 — The driver contract, re-read from `coreBundle.js` (1.65.0)

All of the following was re-verified against the bundled driver
during this milestone (the plan's audit already had the `_go` shape
right; the `waitForNavigation` mechanics in §3.3 were NOT in the
plan and were found by tracing the failing Gate 1 run):

- **`_go(delta)`** (CRNetworkManager / `CRPage._go`): `Page.getNavigationHistory`
  → `entries[currentIndex + delta]`; no entry → return `false`
  (public `page.goBack()` then returns `null`, NOT a throw); else
  `Page.navigateToHistoryEntry { entryId }` → `true`. The driver
  reads ONLY `entry.id` and `currentIndex` from the history reply.
- **Public `page.goBack()`** wraps `_go` in `raceNavigationAction`
  + `waitForNavigation(progress, requiresNewDocument=false, options)`:
  the wait starts BEFORE `_go` runs, and it resolves on the frame's
  `InternalNavigation` event — which fires on `Page.frameNavigated`
  — then returns `navigationEvent.newDocument.request ?
  request._finalRequest().response(progress) : null`. So a traversal
  that lands but carries NO document request still makes `goBack()`
  return `null` (see §3.3).
- **`waitForNavigation`'s pending document** is built by
  `FrameManager.requestStarted`: a document `requestWillBeSent`
  whose `requestId === loaderId` and `type === "Document"` sets
  `pendingDocument = { documentId: loaderId, request }`; the
  `frameNavigated` commit (same `loaderId`) promotes it to the
  current document WITH the request. A `frameNavigated` with no
  preceding document request commits `{ documentId, request:
  undefined }` → the wait returns `null`.
- **`page.reload()`** is `waitForNavigation(progress, requiresNewDocument=true, options)`
  raced against `delegate.reload()` — the reload must therefore
  emit a NEW document (new `loaderId`), or the wait keeps waiting.
  (The old CDP reload re-navigated, which did emit one — but with
  push; see §3.4.)

### §1.3 — Pre-existing findings the build had to absorb

- **Double-blank start (M21/M40 era):** a fresh tab honestly had
  TWO `about:blank` entries — `Browser::new`/`new_tab_in_context`
  loads blank (push #1) AND a second load pushes again. Two
  distinct sites: (a) the `engine_thread_main` startup load —
  FIXED in M52 (see §3.1); (b) Playwright `newPage()`:
  `Target.createTarget` with url `about:blank` → the actor
  navigates to about:blank (push #2) — LEFT AS-IS (fixing it
  would need same-URL/initial-document semantics in `CreateTarget`,
  and the navigate also creates the tab's JS runtime; skipping it
  risks the known "evaluate on a never-navigated blank tab hangs
  Playwright-side" gap). Gate 1 therefore expects
  `history.length` 3/4/5 after A/B/C and walks two blanks at the
  bottom of the stack.
- **Re-confirmed known gap:** `page.evaluate()` on a
  never-navigated blank tab HANGS Playwright-side — a probe hung
  25 s at `page.evaluate(() => history.length)` right after
  `newPage()`; gates must navigate first.
- **`page.context().newCDPSession(page)` is NOT supported** by
  Veyra: `Target.attachToBrowserTarget: Method not found` —
  pre-existing, unrelated to M52; Gate 2 uses a raw WebSocket
  instead.

## §2 — Design (what was built, and the two load-bearing choices)

### §2.1 — Shape

- **Core:** `History::go_to(index) -> bool` (bounds-checked;
  the index is untouched on failure). `Tab::load_html_no_push(url,
  html)` (parse + `replace_current`, no push). `Browser::
  load_html_in_active_replace` (no-push load, adds NO
  global-history row — a traversal is not a new visit).
- **Engine:** `HistoryEntryView { id: u64, url: String, title:
  String }` — `id` IS the history index (documented
  simplification, same class as M27's `nodeId==backendNodeId`).
  `navigation_history(tab_id) -> Option<(usize,
  Vec<HistoryEntryView>)>`; `navigate_to_history_entry(tab_id,
  entry_id) -> Result<String, String>` +
  `navigate_to_history_entry_with_loader(tab_id, entry_id,
  loader_id: Option<String>)`. `load_html` refactored to
  `load_html_impl(url, html, push: bool)`; new pub
  `load_html_no_push`; `navigate_network` refactored to
  `navigate_network_impl(input, push: bool)` + private
  `navigate_network_no_push` (both cfg variants).
- **Actor:** new `EngineCommand::NavigateToHistoryEntry {
  target_id, entry_id, reply }` and `GetNavigationHistory {
  target_id, reply }`; `navigate_on_tab` refactored into
  `navigate_on_tab_with(engine, events, interception_enabled,
  target_id, run: impl FnOnce(&mut Engine, String) ->
  Result<String, String>)` + thin wrappers `navigate_on_tab`
  (calls `navigate_with_loader`) and `navigate_history_on_tab`
  (calls `navigate_to_history_entry_with_loader`); identical hook
  install, live network drain, and final `InfoChanged` /
  `ContextsRecreated` / `LoadFired` burst.
- **Server:** `Page.getNavigationHistory` →
  `{ currentIndex, entries: [{ id, url, title, transitionType:
  "link" }] }`; `transitionType` unmodeled (`"link"`,
  documented); `userTypedURL` NOT sent (the driver never reads
  it). `Page.navigateToHistoryEntry { entryId }` → the shared
  `navigate_to_history_entry` helper (same
  `await_with_live_events` shape as `Page.navigate`/`Page.reload`);
  any engine error → **-32602** (the `Page.navigate` convention;
  unknown entry id is the gated case).
- **Tier 2 — both LANDED:** `Page.goBack` / `Page.goForward`
  (resolve current ± 1 via `navigation_history`, then the same
  helper; no entry in that direction → **-32602**, an honest
  error, not a silent no-op — the Chromium driver does NOT use
  these methods); JS `history.length` (pure read —
  `HostState.history_length: Cell<usize>` + `BoaRuntime::
  set_history_length`, mirroring `set_viewport`/
  `set_max_touch_points`; `build_history` installs
  `window.history` with ONLY a `length` getter, snapshotted from
  the tab history length when the runtime was built; navigation
  methods deliberately ABSENT — `typeof history.back ===
  "undefined"`).
- **OUT (not built, per plan §4):** JS `history.back()`/
  `forward()`/`go()`/`pushState()`/`replaceState()`/`popstate`,
  BiDi `browsingContext.traverseHistory`, bfcache,
  `location.href` assignment.

### §2.2 — Choice 1: index-move-on-error

- **Stored source:** the index moves BEFORE the load (the load
  cannot fail — parsing is infallible, scripts never fail a load).
- **Stripped entry:** the index moves BEFORE the refetch (so the
  fetched HTML lands on the target entry via `replace_current`)
  and rolls BACK to the original index on fetch failure; the
  document/title/url/JS runtime are untouched on that path, only
  the network log was cleared by `begin_navigation` (the same as
  any failed navigation).
- **Stripped-entry derivation:** `about:blank` → `""`;
  `veyra:home` → `home_page_html()`; `data:` →
  `decode_stripped_data_url` (same decode as `Browser::navigate`,
  except base64 payloads are decoded, not refused — the entry was
  already navigated once); `http(s)` → `navigate_network_no_push`
  refetch.
- Interception + preload hooks apply to history navigations (via
  the shared `navigate_on_tab_with` path and `load_html_no_push`
  → `start_preload`). One honest limit, recorded here: the M50
  interception hook is only CONSULTED where a fetch happens — a
  memory-served stored traversal has no fetch to pause, so
  `page.route()` does not see it (same class as a bfcache restore
  bypassing `Fetch` in Chrome). Stripped `http(s)` entries DO go
  through the hook, because they re-fetch.

### §2.3 — Choice 2: the memory-served document triplet (§3.3's fix)

A traversal to a STORED `http(s)` entry performs no fetch, yet the
driver needs the document's `requestWillBeSent` (`requestId ==
loaderId`, `type == "Document"`) BEFORE the commit, or `goBack()`
returns `null` despite landing. The engine therefore synthesizes
the triplet from the stored bytes: status 200, `text/html`, the
stored HTML as the body (so `Network.getResponseBody` works) —
`record_document_from_memory` / `record_document_body_from_memory`
in `network.rs`, fired live via the `DocumentNetwork` milestone
before `load_html_no_push`, exactly as the M44 live path does for
a fetched document. Chrome serves a history traversal from its
cache with the same triplet, so this is the honest CDP shape for
a memory-served document.

Local schemes get NO triplet: Chrome fires no document request
for `about:blank` / `data:` / `veyra:home`, and the driver's
`goBack()` to one returns `null` while still navigating (same as
`page.goto('about:blank')`). Gate 1 step 4/5 asserts exactly
that: null + the title proving the navigation landed.

## §3 — Implementation & the two diagnoses

### §3.1 — Files changed

| File | Change |
|---|---|
| `crates/veyra-core/src/history.rs` | `History::go_to(index) -> bool` + `go_to_jumps_and_bounds_check` test |
| `crates/veyra-core/src/tab.rs` | `Tab::load_html_no_push(url, html)` + `load_html_no_push_replaces_instead_of_pushing` test |
| `crates/veyra-core/src/browser.rs` | `Browser::load_html_in_active_replace` |
| `crates/veyra-engine-api/src/lib.rs` | `HistoryEntryView`, `navigation_history`, `navigate_to_history_entry` (+ `_with_loader`), `traverse_to_stored` (incl. §3.3 triplet + §2.2 stripped handling), `load_html_impl` / `load_html_no_push`, `navigate_network_impl` / `navigate_network_no_push`, `decode_stripped_data_url`, `reload_with_loader` (§3.4) |
| `crates/veyra-engine-api/src/network.rs` | `record_document_from_memory`, `record_document_body_from_memory` |
| `crates/veyra-devtools/src/actor.rs` | `EngineCommand::NavigateToHistoryEntry` / `GetNavigationHistory`, `navigate_history_on_tab`, `navigate_on_tab_with` refactor, `Reload` arm fix (§3.4), startup `load_html` → `load_html_no_push` (double-blank fix, §1.3) |
| `crates/veyra-devtools/src/server.rs` | `Page.getNavigationHistory`, `Page.navigateToHistoryEntry`, `Page.goBack`, `Page.goForward` arms |
| `crates/veyra-js/src/runtime.rs` | `HostState.history_length`, `BoaRuntime::set_history_length`, `unimplemented_web_apis_are_reference_errors` test update |
| `crates/veyra-js/src/bindings.rs` | `build_history` (`window.history` with `length` only) + doc comment |
| `crates/veyra-engine-api/tests/history.rs` | Gate 0: 9 tests (was 0) |
| `crates/veyra-devtools/tests/client/playwright-history.mjs` | Gate 1: 8 steps |
| `crates/veyra-devtools/tests/client/cdp-history.mjs` | Gate 2: 5 steps |

Lessons recorded while building (not in the plan):

- **`go_to` moves the index only** — it does NOT restore the
  document/title; the caller must load. Learned the hard way
  (a first traversal attempt moved the index and showed the old
  document).
- **`getComputedStyle().color` is `undefined`** — only the 7
  driver-read camelCase props are accessors; other properties
  need `getPropertyValue('color')`. The Gate 0 style assertion
  was written self-consistent (capture on first load, compare
  after traversal) instead of hardcoding a serialization.
- **`decode_base64` returns `Option<Vec<u8>>`, NOT `Result`**
  (compile error fixed during the session).

### §3.2 — The startup double-blank fix

`engine_thread_main` changed `engine.load_html("about:blank", "")`
→ `engine.load_html_no_push("about:blank", "")` — `Browser::new`
already pushed the blank entry for tab 1, so the startup load
only creates the runtime. The initial tab now honestly has
`history.length` 1 (Gate 2 asserts blank+A+B+C = 4 entries,
`currentIndex` 3). Verified no test/gate depended on 2 initial
entries (only `browser.rs:352` asserts a length after 22
navigations on a fresh `Browser`, unaffected).

### §3.3 — Diagnosis 1: `page.goBack()` returned `null` while the traversal succeeded

**Symptom.** Gate 1 failed at step 2: `page.goBack()` returned
`null` instead of a response. Gate 2 (raw CDP) was green on the
same server — the server side was correct.

**Investigation (traced, not guessed).** A temporary
`[m52-trace]` server log (added, measured, REMOVED — `grep -rn
"m52-" crates/` = 0 before and after the gates) showed the driver
DID call `Page.getNavigationHistory` on the right target (target
2, session `veyra-00000002`) and then `Page.navigateToHistoryEntry
{ entryId: 3 }`, which returned `Ok({ frameId: "2", loaderId:
"loader-4" })` — and the page's title/url after the call were
`Page B` / `.../b`. The traversal SUCCEEDED; only the driver's
`waitForNavigation` returned `null`.

**Root cause (driver source, `coreBundle.js` 1.65.0).**
`waitForNavigation` resolves on the frame's `InternalNavigation`
event and returns `navigationEvent.newDocument.request ?
request._finalRequest().response(progress) : null`. The pending
document gets its `request` only from `requestStarted` — a
document `requestWillBeSent` with `requestId === loaderId` and
`type === "Document"` — and a stored-HTML traversal performs NO
fetch, so no such event ever arrived: `frameNavigated` committed
`{ documentId: loader-4, request: undefined }` → `null`.

**Fix.** The memory-served document triplet (§2.3):
`traverse_to_stored` records `record_document_from_memory` and
fires the `DocumentNetwork` milestone BEFORE `load_html_no_push`
(live path), re-storing the body after the load; without a hook
it records after the load, prepended ahead of the subresource
events. The triplet is `http(s)`-only; local schemes get none
(§2.3). Pinned by the Gate 0 test
`stored_http_traversal_records_the_memory_served_document_triplet`
(first event is the document `requestWillBeSent` with
`requestId == loaderId`, plus `responseReceived` +
`loadingFinished`; no document event for a blank traversal; fetch
count unchanged at 2).

**Dead ends, for the record.** The first probe ran against a
STALE debug binary (`cargo build -p veyra-devtools` builds the
library, not the `veyra` CLI — it answered `Method not found`
for `getNavigationHistory`); the trace only became meaningful
after `cargo build -p veyra-cli`. Session-mapping and
`currentIndex`-shape hypotheses were ruled out by the probe
that read every target's history over raw WS (server state was
correct: `currentIndex` 4, 5 entries).

### §3.4 — Diagnosis 2: reload pushed, truncating the forward stack

**Symptom.** After the §3.3 fix, Gate 1 steps 1–7 went green and
step 8 failed at its last assertion: after `goBack()` to B and
`page.reload()`, `goForward()` to D returned `null` — while
`history.length` was still 5 and the title/marker were B.

**Root cause (pre-existing, M21 era — NOT an M52 artefact).**
The actor's `EngineCommand::Reload` arm re-navigated to the
tab's current URL via `navigate_on_tab` → `navigate_with_loader`
→ `navigate_network_impl(input, push: true)`. After back-to-B
the history was `[blank, blank, A, B, D]` (`currentIndex` 3); the
reload pushed a duplicate B′ — truncating D, then appending —
`[blank, blank, A, B, B′]` (`currentIndex` 4, length still 5 by
coincidence). Core `Tab::reload` was already correct
(`replace_current`, no push); only the CDP path pushed.

**Fix.** New `Engine::reload_with_loader(loader_id)` + the actor
arm now runs it through the same `navigate_on_tab_with` hook +
lifecycle shape: `http(s)` is RE-FETCHED (interception still
applies; a changed server body still shows up — reload keeps
its Chrome meaning) and REPLACED via `navigate_network_no_push`;
local schemes re-run the current entry's stored HTML (the same
source core `Tab::reload` re-parses). Pinned by the Gate 0 tests
`reload_after_a_back_preserves_the_forward_stack` (back to A,
reload, still A, `(current, len)` = `(1, 3)`, forward to B still
works) and `reload_after_a_back_reruns_scripts` (`cfg(js)` — the
counter re-runs at 1 after the reload; see §4.1 for why they are
split).

**Scope note.** The plan's Gate 1 step 8 requires exactly this
(reload replaces, does not push; forward preserved), so the fix
is inside the milestone's gated contract even though the bug
predates it. No other gate uses `page.reload()` except
`playwright-storage.mjs` (persistence across reload — re-fetch
preserves it, verified in §4.4).

## §4 — Gates

### §4.1 — Gate 0: Rust tests — GREEN, 10/10

`cargo test --offline -p veyra-engine-api --test history` — 10/10
(final source; was 7/7 before the §3.3/§3.4 fixes, +2 tests
pinning them, +1 more from the no-default split below):

- Traversal reloads fully without pushing (title/body/JS re-runs/
  fresh-realm counter `window.__n` restarts at 1/
  `getComputedStyle().getPropertyValue('color')` self-consistent).
- Unknown entry/tab are honest errors with history unmoved.
- Push-after-back truncates forward + reload does not push.
- Stripped entry refetched + replaced (stub `HttpClient`, fetch
  count 22→23, length unchanged at 23).
- Failed refetch rolls the index back (title/document untouched).
- Stripped `data:` entry decoded from its URL.
- `history.length` pure read + nav methods absent.
- **NEW** Stored-http traversal records the memory-served
  document triplet (§3.3; no document event for a blank
  traversal; no refetch).
- **NEW** Reload after a back preserves the forward stack (§3.4).
- **NEW** Reload after a back re-runs scripts (`cfg(js)` only,
  see below).

**The no-default split (Gate 3 finding, fixed in the test, not
in the engine).** The first true no-default run of
`veyra-engine-api` alone failed
`reload_after_a_back_preserves_the_forward_stack`:
`left: Some("A") right: Some("A-js")` — without the `js`
feature scripts never run, so the marker stays `"A"`. The test
was asserting a js-dependent fact without a gate. It is now
split: the ungated test asserts only title + history position +
forward-preserved (all js-independent), and the marker/counter
re-run lives in the separate `cfg(js)` test
`reload_after_a_back_reruns_scripts`. Gate 0 is 10/10 with
features on; the ungated 2/2 history tests pass with features
off (see §4.4).

Supporting runs (final source): `veyra-core` 14 passed;
`veyra-js` 95 lib + all integration suites green (after the
`history` test update); `veyra-devtools` 5 + 101 after the server
arms. Release binary rebuilt from final source before Gates 1–3.

### §4.2 — Gate 1: Playwright `playwright-history.mjs` — GREEN, 8/8

`node playwright-history.mjs` (release binary):
`{"ok":true,"steps":8}`, exit 0.

1. goto A, B, C — titles, markers, `history.length` 3/4/5 (the
   double-blank bottom of the stack, §1.3).
2. `goBack()` → B — response (not null), body marker + JS marker
   re-ran, fresh realm counter `1`, length unchanged at 5.
3. `goBack()` → A — same, counter `1`.
4. `goBack()` walks the two blanks — each returns `null` (no
   document request for `about:blank`, §2.3) while the title
   proves the landing (`''`); `goBack()` at the first entry →
   `null`, still on blank.
5. `goForward()` → blank (`null` + title `''`), → A, → B, → C
   (responses, markers, counter `1`); `goForward()` at the last
   entry → `null`.
6. `goBack()` to B, goto D → forward GONE (`goForward()` →
   `null`); length unchanged at 5 after the truncating goto.
7. Back/forward preserves the JS marker per page (B-js vs D-js,
   counter `1` — the fresh-`TabJs` proof).
8. `page.reload()` after a back still shows B (marker B-js,
   length 5); `goForward()` to D works, second `goForward()` →
   `null`.

**History of the run.** First run: FAIL at step 2 (`goBack()`
returned `null`) — §3.3. After the triplet fix: steps 1–7 green,
step 8 FAIL at the last assertion (`goForward()` to D `null`
after reload) — §3.4. After the reload fix: 8/8 green, first
try, no flakes.

### §4.3 — Gate 2: raw-CDP `cdp-history.mjs` — GREEN, 5/5

`node cdp-history.mjs` (release binary):
`{"ok":true,"steps":5}`, exit 0.

1. Navigate A, B, C on the initial tab; `history.length` 4
   (blank + A + B + C — the startup fix, §3.2).
2. `getNavigationHistory` shape: `currentIndex` 3, ids
   `[0,1,2,3]`, urls/titles, `transitionType` `"link"`.
3. `navigateToHistoryEntry` to entry 2 — title + body `B-js`,
   reply carries `frameId` + `loaderId`; `currentIndex` 2 after.
4. Unknown id 99 → -32602, index unmoved, still on B.
5. Tier 2 `Page.goBack`/`Page.goForward` round-trip: B → A →
   blank (`-32602` at the first entry) → A → B → C (`-32602` at
   the last entry).

Gate 2 was green from the first run (before the §3.3/§3.4 fixes
— raw CDP has no `waitForNavigation` and no reload in its steps,
so neither diagnosis showed there).

### §4.4 — Gate 3: battery + regressions + fuzz — GREEN (with one honest no-default note)

**Battery (per-crate composition, same method the M51 parent
used for real-text — a single full-workspace run does not fit
the exec limit; see the note below).** Post-M51 baselines:
default 960, real-text 980, no-default 960, stub 24, paint 36,
bidi 36, devtools 106. M52 deltas: +10 history tests, +1
`History::go_to`, +1 `load_html_no_push` core test → predicted
default 972, real-text 992, no-default 972.

| Suite | M51 | M52 | Log |
|---|---|---|---|
| default | 960 | **972** | composition below |
| real-text | 980 | **992** | composition below |
| no-default (M51 sense) | 960 | **972** | `battery-nodefault-a.txt` + §4.4 note |
| stub | 24 | **24** | `battery-stub.txt` |
| paint | 36 | **36** | `battery-paint.txt` |
| bidi | 36 | **36** | `battery-bidi.txt` |
| devtools | 106 | **106** | `battery-devtools.txt` |

- **Default 972/0.** Batch A (cli 0, compositor 24, core 14,
  css 29, dom 13, html 22, layout 109 + 1 flake — see below) =
  212 with the isolated re-run; batch A2 (net + resource) = 86;
  batch B2 (`veyra-engine-api`, re-run after the §4.1 split) =
  170/0 over 27 binaries; batch C (style 30 + js 296) = 326;
  paint 36; devtools 106; bidi 36. 212 + 86 + 170 + 326 + 36 +
  106 + 36 = **972**, exactly the predicted 960 + 12. Logs:
  `battery-default-a.txt`, `battery-default-a2.txt`,
  `battery-default-b2.txt` (supersedes `battery-default-b.txt`,
  169 — the pre-split run), `battery-default-c.txt`. The
  partial full-workspace run `battery-default.txt` was killed
  mid-run by a pending-user-confirmation card (~6.3 min, 35
  binaries, 391 passed, 0 failed) and is NOT counted as a
  result.
- **Real-text 992/0, by composition.** Default 972 + the three
  isolated real-text-gated binaries: layout lib 110→125 (+15),
  paint lib 9→10 (+1), paint raster 10→14 (+4) = +20.
  Logs: `realtext-layout-lib.txt` (125/0), `realtext-paint-lib.txt`
  (10/0), `realtext-paint-raster.txt` (14/0). No other binary
  changes under `real-text`.
- **No-default (M51 sense) 972.** See the note below — the
  M51 "no-default" run is a second default run by feature
  unification, so its M52 total is the default total, 972.
  Evidence: `battery-nodefault-a.txt` (the 6 feature-bearing
  crates under `--no-default-features`) = 315, exactly their
  default sum at the time: engine-api 169 (pre-split) + cli 0
  + net+resource 86 (batch A2) + paint 36 + compositor 24 =
  315 ✓.
- **True no-default (features really off) — the honest note.**
  `cargo test --offline --no-default-features -p
  veyra-engine-api` alone: **67 passed, 37 failed** (exit 101),
  log `battery-nodefault-engine-api2.txt`. All 37 failures are
  pre-existing js-dependent tests (keyboard, touch, timers,
  multitab, script dispatch) failing with `JsError "JavaScript
  is disabled in this build (feature js off)"` — they require
  the `js` feature and carry no `cfg` gate, so they fail by
  configuration, not by M52. No history test fails there (the
  ungated 2/2 pass; the `cfg(js)`/`cfg(network)` history tests
  correctly do not compile in). The same 37 would fail on M51
  source: M51 never ran a true no-default engine-api suite
  (its "no-default" was the unified-default run above), so
  there is no green M51 baseline to regress from — this is a
  pre-existing condition of the configuration, exposed here
  for the first time, NOT an M52 regression. Fixing those 37
  gates is out of scope for M52; the one M52 test that failed
  here was fixed by the §4.1 split.
- **Stub 24/0, paint 36/0, bidi 36/0, devtools 106/0** — exact
  M51 baselines, first try.

**The M51 "no-default" mystery — solved.** M51's
`battery-nodefault.txt` is per-binary identical in counts to
its default log (960) yet has different binary hashes for
feature-bearing crates. The cause, proven with `cargo tree
-f "{p} [{f}]"`: `--no-default-features` disables the
*selected* packages' defaults, but cargo unifies features
across the build graph, and `veyra-devtools` / `veyra-bidi`
depend on `veyra-engine-api` WITHOUT `default-features =
false`, so they pull engine-api's `[default,js,network,
resources,skia]` back on — and any run that includes
`veyra-cli` (which depends on devtools/bidi) re-enables the
full default feature set. The single-package check
`cargo tree --no-default-features -p veyra-engine-api`
shows `[]` (features really off); the six-package run shows
engine-api `[default,js,network,resources,skia]`. So the M51
"no-default" 960 was a second default run under a misleading
label — and the M52 number in the same sense is 972. The
true no-default numbers are the engine-api-alone run above
plus the stub run (`-p veyra-js --no-default-features`, 24).

**Flakes (both confirmed green by isolated re-run, NOT
regressions, per the plan's known-flake class):**

- `m12_probe_layouts_stay_out_of_phases` (layout lib,
  probe-counter race): failed once in batch A (`109 passed;
  1 failed`), isolated re-run green (1 passed). Cargo stops
  the whole run at the first failing binary, so batch A never
  ran style/net/resource/cli in that pass; they were run
  separately afterwards.
- `engine_composite_scheduler_refuses_unchanged_frame`
  (`crates/veyra-engine-api/tests/composite.rs:128`, the
  assertion after `request_frame()` that the 16,666 µs
  wall-clock budget has not elapsed): failed once in the
  first engine-api run, isolated re-run green (1 passed). No
  M52 code runs between those two calls; the scheduler/budget
  code is untouched. Engine-api was re-run with
  `--no-fail-fast` to cover all binaries in one pass (170/0,
  27 binaries).

**M11 hashes — GREEN, unmoved.** `m11_style_hashes_unchanged`
(`veyra-style` lib, fixture `0x6a9085a8656cf962`) and
`m11_geometry_hashes_unchanged` (`veyra-layout` lib:
layout-1000 `0x4ce347036db9a169`, layout-10000
`0x4b8561e050956a0d`, layout-block `0x8c6fc9f7a14434c7`,
layout-flex100 `0xbe223f555cf2551a`, layout-grid10x10
`0xd91d7e71817466e3`, layout-flex-in-grid
`0x096f805fbe8b3dbc`) — both exit 0. Logs: `m11-style.txt`,
`m11-geometry.txt`.

**Fuzz — GREEN.** `./target/release/veyra fuzz --iterations
2000 --seed 42` → `2000/2000 iterations, 0 panics`
(slowest iteration 7635 µs, #0). Log: `fuzz.txt`.

**Regressions — GREEN, all of them.**

- **Gate 1 (Playwright), 15/15 `{"ok":true}`** (13 old +
  M51's `playwright-indexeddb` + M52's `playwright-history`),
  log `regress-gate1.txt`: click (`count 5`), contexts,
  dom-mo, early-dcl (dclMs 3029 < loadMs 3131 — early DCL
  holds), history (`steps 8`), indexeddb (`steps 8`),
  innertext, intercept (`{"ok":true}` — step 8 green; it
  was updated in M51's DONE pass to assert the restore
  succeeds, so the M50-era stale expectation no longer
  applies), keyboard, multitab (n1:8/n2:14, delta +6 — the
  same invariant as M51), network, screenshot-mo, stable,
  storage (`restoredViaPlaywright: true, restoreBlocker: null`
  — corroborates the M51 headline), touch.
- **Gate 2 (raw CDP), 24/24 `{"ok":true}`** (22 old +
  M51's `cdp-indexeddb` + M52's `cdp-history` + intercept),
  log `regress-gate2.txt`: contexts, dom, early-dcl (dclAtMs
  42 vs navAtMs 3021 — early DCL holds, same shape as M51's
  42 vs 3040), get-properties-enumerable, history (`steps
  5`), indexeddb (`steps 6`), innertext, input-keyboard,
  input-mouse, intercept, layout-metrics, matches-closest,
  multitab, network, node-dispatch, node-global,
  node-isconnected, objectid-fresh, preload (css/js/png
  25/25/25 ms vs DCL 355 ms — subresources well before DCL,
  same invariant as M51's 59/60/60 vs 770), raf-rect,
  return-by-value, screenshot-clip, storage (prologue still
  `SecurityError: indexedDB is not available for opaque
  origins` — the M51 wording, unchanged), timer-tick, touch.
- **BiDi `{"ok":true}`**, exit 0, log `regress-bidi.txt`
  (`node puppeteer-contexts-bidi.mjs`): echo isolation
  A=`session=A` B=`session=B` D=`(none)`, cookies() isolation,
  setCookie isolation, context close OK. (The bidi battery
  36/0 above also covers this via `integration.rs`.)

## §5 — Limitations (honest, not regressions)

1. **JS history navigation API is absent by design** (`back()` /
   `forward()` / `go()` / `pushState()` / `replaceState()` /
   `popstate` + `state`): `window.history` exposes `length`
   only. Named follow-up (plan §4 OUT).
2. **BiDi `browsingContext.traverseHistory` is absent.**
   Named follow-up (plan §4 OUT).
3. **No bfcache.** Every traversal is a full reload from the
   stored HTML (or a refetch for stripped entries) — no frozen
   state, no preserved scroll/JS heap. Named follow-up.
4. **`transitionType` is unmodeled** — always `"link"`.
   `userTypedURL` is never sent. The driver reads neither.
5. **The `createTarget` double-blank is unchanged** (§1.3b):
   a Playwright `newPage()` still pushes a second `about:blank`
   entry. Named follow-up: same-URL/initial-document semantics
   in `CreateTarget`.
6. **Memory-served traversals bypass `Fetch` interception**
   (§2.2): `page.route()` sees fetched history navigations
   (stripped entries) but not stored ones. Named follow-up if
   the driver contract ever requires it.
7. **Reload re-fetches `http(s)`** (by design, §3.4) — a reload
   of a page whose server body changed shows the new body; a
   reload of a STORED entry via `navigateToHistoryEntry` serves
   the stored bytes. The two paths deliberately differ
   (reload = revalidate, traversal = restore).
8. **Pre-existing, unchanged:** evaluate on a never-navigated
   blank tab hangs Playwright-side; `Target.attachToBrowserTarget`
   unsupported (`newCDPSession`); multi-tab same-context
   external-sheet loss on tab switch (M47); no `defineProperty`
   trap / `storage` event on storage (M49); IndexedDB cursor
   `advance()`/`delete()`/`update()`, `onversionchange`,
   `deleteObjectStore` gate coverage (M51 follow-ups).

## §6 — Files & logs

- New/changed source: §3.1 table.
- Gate logs: `~/workspace/m52-logs/gate1-playwright-history.log`
  (final green run; the two failing runs are described in
  §3.3/§3.4, not kept as separate logs — the §3.3 trace
  output is quoted in §3.3), `gate2-cdp-history.log`.
- Battery logs: `battery-default-a.txt`,
  `battery-default-a2.txt`, `battery-default-b2.txt`
  (supersedes `battery-default-b.txt`, the pre-split run),
  `battery-default-c.txt`, `battery-default.txt` (PARTIAL
  killed workspace run — NOT a result),
  `battery-nodefault-a.txt`,
  `battery-nodefault-engine-api.txt` /
  `battery-nodefault-engine-api2.txt` (true no-default,
  engine-api alone — before/after the §4.1 split),
  `battery-stub.txt`, `battery-paint.txt`,
  `battery-bidi.txt`, `battery-devtools.txt`,
  `realtext-layout-lib.txt`, `realtext-paint-lib.txt`,
  `realtext-paint-raster.txt`, `m11-style.txt`,
  `m11-geometry.txt`, `fuzz.txt`, `gate0-history.txt`.
- Regression logs: `regress-gate1.txt` (15 Playwright
  scripts), `regress-gate2.txt` (24 CDP scripts),
  `regress-bidi.txt` (`puppeteer-contexts-bidi.mjs`).
- Probe scripts used during the §3.3 investigation
  (`m52-probe.mjs`, `m52-probe2/3` variants) were scratch in
  the client directory or `/tmp` and were deleted after use;
  nothing of theirs remains in the repo. The `[m52-trace]`
  server instrumentation was removed before the final gates;
  `grep -rn "m52-" crates/` = 0.
- Binaries used for the gates: `target/release/veyra` rebuilt
  from final source after the §3.3/§3.4 fixes; `target/debug/veyra`
  rebuilt from the same source for the frozen regression scripts.

## §7 — Parent verification & DONE decision (parent, 2026-11-10 ~10:00 WIB)

**DONE.** Every number below is the parent's own run, on
binaries the parent rebuilt from the final source
(`target/release/veyra` 09:42, `target/debug/veyra` current).
Builder logs in `~/workspace/m52-logs/` agree with the
parent's logs in `~/workspace/m52-logs-v/` in every case.

- **Gate 0: 10/10** (`cargo test -p veyra-engine-api --test
  history`, parent log `gate0-history.txt`).
- **Gate 1: 8/8** (`playwright-history.mjs`,
  `{"ok":true,"steps":8}`), **Gate 2: 5/5**
  (`cdp-history.mjs`, `{"ok":true,"steps":5}`) — parent runs
  on the rebuilt release binary.
- **Battery, parent composition (no full-workspace run —
  same method as M51):** default **972** (batch A 212 =
  cli 0 + compositor 24 + core 14 + css 29 + dom 13 + html
  22 + layout 110; A2 86 = net 44 + resource 42;
  engine-api **170**; style 30 + js 296 = 326; paint 36;
  devtools 106; bidi 36 — 212+86+170+326+36+106+36 =
  972, exactly the predicted 960+12). Real-text **992**
  (parent runs: layout lib 125, paint lib 10, paint
  raster 14 — the +20 over default, same three binaries
  as M51). Stub **24/0**, paint 36, bidi 36, devtools 106
  — exact baselines. No flakes reproduced in the parent's
  runs (the layout `m12_probe…` and composite-scheduler
  flakes did not recur).
- **No-default — the M51 mystery is SOLVED and confirmed
  by the parent's own `cargo tree` run:** `--no-default-
  features` on the workspace leaves `veyra-engine-api
  [default,js,network,resources,skia]` — cargo unifies
  features across the graph and `veyra-devtools` /
  `veyra-bidi` depend on engine-api WITHOUT
  `default-features = false`; the single-package check
  shows `[]` (really off). **M51's "no-default 960" was a
  second default run under a misleading label, and the
  M52 number in the same sense is 972** — recorded as a
  correction in MEMORY.md, not as a regression. True
  no-default (`-p veyra-engine-api` alone, parent run):
  **67 passed / 37 failed** — all 37 are pre-existing
  js-dependent tests failing with `JsError "JavaScript is
  disabled in this build (feature js off)"` (keyboard,
  touch, timers, multitab, script dispatch, no `cfg`
  gate); no history test fails there (the ungated 2/2
  pass with features off, parent run). M51 never ran
  this configuration, so there is no green M51 baseline
  to regress from. Gating those 37 is out of scope for
  M52 (named follow-up).
- **M11 hashes: unmoved** (parent runs, both `ok`).
  **Fuzz: 2000/2000, 0 panics** (parent run, slowest
  1406 µs #1710).
- **Regressions, parent runs: Gate 1 15/15, Gate 2
  24/24, BiDi `{"ok":true}`** (parent logs
  `regress-gate1.txt`, `regress-gate2.txt`,
  `regress-bidi.txt`). Early DCL holds at both levels
  (Playwright dclMs 3056 < loadMs 3149; CDP dclAtMs 41
  vs navAtMs 3021); preload 25/25/25 ms vs DCL 342 ms;
  multitab delta +6 (n1 7, n2 13 — absolutes vary run
  to run, the delta is the invariant, same as M51);
  `playwright-storage.mjs` still reports
  `restoredViaPlaywright: true, restoreBlocker: null`
  (independent corroboration of the M51 headline);
  intercept green (step 8 restore assertion).
- **Code reads (parent):** `traverse_to_stored`
  (triplet fired live before `load_html_no_push`, body
  re-stored after; local schemes get none),
  `reload_with_loader` (http(s) re-fetch + no-push
  replace; local schemes re-run stored HTML),
  `navigate_network_impl` threads `push` to
  `load_html_impl` (line 2812), `record_document_from_
  memory` (status 200, `text/html`, body stored so
  `Network.getResponseBody` works), the four server arms
  + actor commands, the startup `load_html` →
  `load_html_no_push` fix, and `History::go_to`
  (bounds-checked, index untouched on failure) — all
  match the eval. The stripped-entry rollback on failed
  refetch is in the code (`go_to(current_index)` on
  `Err`) and pinned by the Gate 0 test.
- **Deviations accepted:** Tier 2 both landed
  (`Page.goBack`/`Page.goForward` + JS `history.length`
  pure read). The reload-push bug is a REAL pre-existing
  M21 bug, not an M52 artefact — fixing it was inside
  the milestone's gated contract (Gate 1 step 8 requires
  reload-not-push) and is pinned by two Gate 0 tests.
  The startup double-blank fix covers site (a) only;
  the `CreateTarget` second blank is left as-is with a
  named follow-up — the right call (skipping the
  navigate risks the known evaluate-on-blank-tab hang).
- **Cleanliness:** `grep -rn "m52-" crates/` = 0 (parent
  run, exit 1 = no matches); no stray `veyra` processes
  after the gates; probe scripts deleted; the eval's
  §3.3 trace output is quoted in the eval, not kept as
  a log (acceptable — the diagnosis is reproducible
  from driver source + the pinned Gate 0 test).

**Verdict: M52 DONE.** `page.goBack()` / `page.goForward()`
work through the real Playwright driver — full reload on
traversal, no push, forward stack preserved, reload no
longer corrupts it. The chain continues to M53 (BiDi
`locateNodes`) without a new tap.
