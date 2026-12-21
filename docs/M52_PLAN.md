# M52 — Navigation history (`page.goBack()` / `page.goForward()`)

**Status: DONE — verified by parent 2026-11-10 ~10:00 WIB
(see `docs/HISTORY_EVALUATION.md` §7). Build complete.
Authorized by El's chain "Lanjutkan
semua gap nya" (2026-11-10 03:34:10 WIB) — M52 is next
after M51 in that chain.**

## §0. Audit (parent, verified from source)

### What already exists (and what it does NOT do)

The veyra-core history stack is COMPLETE: `History`
(history.rs:27 — index-based, `push` truncates forward
entries, `replace_current`, `back`/`forward`,
`can_go_back`/`can_go_forward`, `len`, `html_bytes`,
`clear`; HTML kept for the last 20 entries only,
M47 Phase 3 — older entries keep url/title, `html: None`).
`Tab::load_html` (tab.rs:56) pushes an entry for EVERY
navigation (local AND network). `Tab::restore_entry`
(tab.rs:92) re-parses stored HTML (or yields a title-only
tab, `document: None`, for stripped entries — honest,
never stale). `Browser::go_back/go_forward`
(browser.rs:253/267) move the index + `restore_entry`,
return bool. Engine-api test `navigation.rs` asserts
`go_back`/`go_forward` at the Browser level — but only
`document_title()`.

**What that path does NOT do — the actual gap:**
`restore_entry` re-parses HTML and NOTHING else. It
never calls `setup_js_for` (no fresh `TabJs` — the old
runtime still points at the previous document), never
recomputes styles, never loads subresources, never runs
scripts, never fires DCL/load, never touches the network
log. An engine-level back/forward today produces a
title-correct but otherwise DEAD document. There is NO
engine-level traversal method at all, and NO CDP surface:
`grep -rn "navigateToHistoryEntry|getNavigationHistory"
crates/ --include="*.rs"` = **0 hits**.

### Driver contract (playwright-core 1.65.0, CRNetworkManager
path — read with python offset windows, same method as
M49/M50/M51)

`Page.goBack()` → `delegate.goBack()` → `_go(-1)`
(~offset 1974516):
```js
async _go(delta) {
  const history = await this._mainFrameSession._client.send("Page.getNavigationHistory");
  const entry = history.entries[history.currentIndex + delta];
  if (!entry) return false;
  await this._mainFrameSession._client.send("Page.navigateToHistoryEntry", { entryId: entry.id });
  return true;
}
goBack() { return this._go(-1); }
goForward() { return this._go(1); }
```
`page.goBack()` (public API) wraps it in
`raceNavigationAction` + `waitForNavigation` — **the
driver WAITS for a navigation (lifecycle) after
`navigateToHistoryEntry`**. If the server swaps the
document silently without emitting frameNavigated +
DOMContentLoaded + load, `page.goBack()` times out.
The lifecycle emission is load-bearing, not cosmetic.
(The WebKit path uses `window.history.back()` instead —
NOT our path. The BiDi path uses
`browsingContext.traverseHistory` — NOT M52's scope;
M53 is `locateNodes`, traverseHistory is a separate
BiDi method and a named follow-up.)

`Page.getNavigationHistory` (Chrome shape):
`{ currentIndex, entries: [{ id, url, userTypedURL,
title, transitionType }] }` — ids are opaque but
stable per entry. The driver reads ONLY `entry.id`
(and `currentIndex`); `url`/`title`/`transitionType`
are never read by the `_go` code. Veyra's entry ids:
**the history INDEX as the id** (documented
simplification, same class as M27's
nodeId==backendNodeId). It is stable for every entry
that still exists: `push` truncates only AFTER the
current index, so indices ≤ current never shift;
forward entries disappear when a new navigation lands
— which is exactly the correct behaviour.

### The `Page.reload` pattern to mirror

Server arm (server.rs:2390): `actor.reload(target_id)`
→ `EngineCommand::Reload` (actor.rs:266/1446) →
engine-thread arm → `await_with_live_events` (M44 live
DCL/load) → reply `{ frameId, loaderId }`.
`navigateToHistoryEntry` follows the SAME shape with a
new `EngineCommand::NavigateToHistoryEntry { target_id,
entry_id, reply }`.

### JS `history` — scope call (audit settles it)

`window.history` does NOT exist today (bindings.rs doc
comment lists `history` among the unimplemented). And
`location.href` is getter-only BY DESIGN
(bindings.rs:3399: "assigning `location.href` is a
navigation and belongs to M8/shell work"). JS-triggered
navigation (`history.back()` / `go()` / `pushState`)
would need a NEW engine hook AND a re-entrancy rule
(the engine is mid-evaluation when JS runs; Chrome
defers it) — a real sub-project, not a small addition.
**OUT of M52's gated scope; named follow-up.**
`history.length` (a pure read of the stack length) is
Tier 2 if straightforward (same hook pattern as the
style hook, no navigation involved).

## §1. Design

### Engine (NEW, `crates/veyra-engine-api/src/lib.rs`
+ `crates/veyra-core/src/{history,browser}.rs` if needed)

```rust
// Engine-level traversal. Returns the entry's URL on success.
pub fn navigate_to_history_entry(&mut self, tab_id: u64, entry_id: u64) -> Result<String, String>;
// Read-only, for the CDP surface + tests.
pub fn navigation_history(&self, tab_id: u64) -> Option<(usize, Vec<HistoryEntryView>)>;
// HistoryEntryView { id: u64, url: String, title: String } — id = index.
```

- **Index move:** a new `History::go_to(index) -> bool`
  (bounds-checked; `false` when out of range) — direct
  index set is cleaner than stepping `back()`/`forward()`
  N times. `navigate_to_history_entry` resolves
  `entry_id` as the index, calls `go_to`, and loads.
- **The load MUST be the full path, WITHOUT pushing:**
  a history traversal re-runs `load_html`'s body (parse
  → `setup_js_for` (fresh TabJs) → DCL → `load_subresources`
  → `run_scripts`) but must NOT call `Tab::load_html`
  (which pushes and would truncate the forward stack +
  move the index). The `Tab::reload` shape is the
  precedent: add a `load_html_no_push` variant (engine)
  + `Browser::load_html_in_active_replace` (core) that
  uses `replace_current` instead of `push`. The stored
  HTML is the source (local AND network entries — a
  network entry with `html: Some` re-loads from the
  stored source, no network; Chrome-like enough without
  a bfcache).
- **Stripped entry (`html: None`, beyond the 20-cap):**
  re-fetch the entry's URL over the network
  (`navigate_network` body) and REPLACE the current
  entry with the fetched HTML (never push — same
  no-push variant + `replace_current`). If the fetch
  fails, the traversal FAILS honestly (the index stays
  where it was — do NOT leave the tab on a half-moved
  entry; move the index only after the load succeeds,
  or roll it back on error — the plan's implementer
  picks one and the eval records which).
- **Same-document entries do not exist yet** (no
  pushState) — every entry is a full document load.
- **Interception + preload:** `navigate_on_tab`'s hook
  installation (M44 navigation hook, M50 interception
  hook) applies to history navigations too — Chrome
  re-runs request interception on back/forward (the
  chromium switches comment even cites
  `--disable-back-forward-cache` "Avoids surprises like
  main request not being intercepted during
  page.goBack()"). `start_preload` runs for the restored
  HTML exactly as for a fresh load.
- **Lifecycle:** the actor's history-navigation command
  emits the same milestone burst as `navigate_on_tab`
  (NavigationStarted / DomContentLoaded / LoadFired,
  with a fresh loaderId) so `waitForNavigation`
  resolves. `Page.navigate`'s reply shape is the model
  (`{ frameId, loaderId }`).

### CDP server (NEW arms in `crates/veyra-devtools/src/server.rs`,
actor command in `crates/veyra-devtools/src/actor.rs`)

- `Page.getNavigationHistory` → actor read (no engine
  thread hop needed if the read is synchronous — the
  M44/M50 pattern reads engine state via the actor's
  synchronous accessors where they exist; otherwise a
  call like `reload`). Returns `{ currentIndex,
  entries: [{ id, url, title, transitionType: "link" }] }`.
  `transitionType` is UNMODELED — the driver never reads
  it; `"link"` is the value, documented as a placeholder.
  `userTypedURL` is NOT sent (the driver never reads it;
  Chrome sends it, Veyra does not track it — documented).
- `Page.navigateToHistoryEntry { entryId }` → actor
  command (same `await_with_live_events` shape as
  `Page.reload`) → reply `{ frameId, loaderId }` on
  success; unknown entry id → **-32602** (honest error,
  same class as M50's unknown requestId).
- `Page.goBack` / `Page.goForward` (Tier 2): thin
  wrappers over the same engine traversal (resolve
  current ± 1 via the history read, then the same
  command path). The Chromium driver does NOT use them
  — they exist for raw-CDP clients and for symmetry.

### §1.3 Tiers

- **Tier 1 (gated, must land):** engine traversal
  (full load, no push, stripped-entry refetch),
  `Page.getNavigationHistory`,
  `Page.navigateToHistoryEntry` (with lifecycle),
  actor command + server arms.
- **Tier 2 (include if straightforward, else a named
  follow-up recorded in the eval — do NOT let it block
  the headline):** `Page.goBack` / `Page.goForward`
  CDP methods; JS `history.length` (pure read).
- **OUT (named follow-ups, do NOT fold in):** JS
  `history.back()` / `forward()` / `go()` /
  `pushState()` / `replaceState()` / `popstate` (needs
  the JS→engine navigation hook + re-entrancy rule);
  BiDi `browsingContext.traverseHistory`; bfcache
  (no frozen DOM/state restoration — every traversal
  is a full reload from stored HTML or a refetch).

## §2. Gates

Post-M51 baselines: default **960**, real-text **980**,
no-default **960**, stub **24**, paint **36**, bidi **36**,
devtools **106**. M11 hashes unchanged. Fuzz 2000/2000.

- **Gate 0 — Rust:** core `History::go_to` (bounds,
  index move, forward truncation on next push);
  engine traversal (back → title + body + JS re-runs +
  styles recomputed; forward → same; back at the
  first entry → error/None honestly; unknown entry id
  → error; stripped entry (21+ navigations) →
  refetch + replace, history length unchanged);
  `navigation_history` read (currentIndex + ids).
- **Gate 1 — Playwright (NEW `crates/veyra-devtools/
  tests/client/playwright-history.mjs`):** steps (all
  exact): (1) goto page A (fixture server, marker in
  body + a script that sets a JS marker), goto page B,
  goto page C; (2) `page.goBack()` → B (body marker +
  JS marker re-ran + title); (3) `page.goBack()` → A;
  (4) `page.goBack()` at the first entry → returns
  `null` (driver returns null when `_go` returns
  false — assert the null, not a throw); (5)
  `page.goForward()` → B, `page.goForward()` → C;
  (6) goBack to B, then goto page D → forward history
  is GONE (`page.goForward()` returns null);
  (7) back/forward preserves the JS marker per page
  (no cross-page leakage — the fresh-TabJs proof);
  (8) `page.reload()` after a back still shows the
  back page (reload replaces, does not push — history
  length unchanged, assert via a second goForward
  returning null). Exit 0 iff all pass.
- **Gate 2 — raw CDP (NEW `crates/veyra-devtools/tests/
  client/cdp-history.mjs`):** `getNavigationHistory`
  shape (`currentIndex`, entries with `id`/`url`/
  `title`), `navigateToHistoryEntry` to the middle
  entry (title + body change), unknown entry id →
  **-32602**, `Page.goBack`/`Page.goForward` (Tier 2,
  if built) round-trip.
- **Gate 3 — battery + regressions + fuzz:** full
  battery (deltas only for the new tests), M11 style +
  geometry hashes, `./target/release/veyra fuzz
  --iterations 2000 --seed 42` → 2000/2000, 0 panics;
  regressions **13/13 Gate 1** + **23/23 Gate 2** +
  BiDi + early-DCL (CDP + Playwright) + preload +
  intercept + indexeddb gates. Temp instrumentation
  (if any) uses the `[m52-…]` prefix and is removed +
  `grep -rn "m52-" crates/` = 0 before and after the
  gates.

## §3. Delivery

- Eval doc: NEW `docs/HISTORY_EVALUATION.md` §§1–6
  (same shape as the per-milestone evals); parent
  writes §7 after independent verification.
- Flip this plan to DONE after the parent's DONE decision.
- `ENGINE_DECISIONS.md` §60, `ARCHITECTURE.md` §3.55,
  `ROADMAP.md` M52 entry, `COMPATIBILITY.md` (Playwright
  row M52 note; Navigation row if one exists, else a
  line in the Playwright row), MEMORY.md + GOAL.md,
  goal entry.
- Report to El in Indonesian, measured numbers only,
  then continue the chain (M53 BiDi locateNodes)
  without waiting for a new tap.

## §4. Out of scope (do NOT fold in)

- JS `history` navigation API (`back`/`forward`/`go`/
  `pushState`/`replaceState`/`popstate` + `state`).
- BiDi `browsingContext.traverseHistory`.
- bfcache / frozen-state restoration.
- `location.href` assignment (M8/shell work note stands).
- Any change to the cascade, layout, cookies, storage,
  interception, IndexedDB, or the drivers.
