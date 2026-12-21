# M163 — AX events `loadComplete` / `nodesUpdated` — Plan

Chain item 7 of 25 (El's order 2026-12-01 00:47 WIB, "Perbaiki semua
bug/gap tersebut dulu"; picked 2026-12-04 17:41 WIB "Gas item 7 dulu
(AX events)"). M153's first follow-up (eval §5, plan §4b).

## §0. Gap

The CDP `Accessibility` domain (M153) has 8 methods and NO events:
`grep -rn "loadComplete\|nodesUpdated" crates/` = 0 hits. A client
that enables the domain today never learns when the tree is ready
or when it changes — it must poll `getFullAXTree`. The live
protocol text (`browser_protocol.json` 1.3, pinned in the repo at
`crates/veyra-bidi/tests/client/node_modules/devtools-protocol/json/browser_protocol.json`)
defines two experimental events:

- `Accessibility.loadComplete` — "The loadComplete event mirrors
  the load complete event sent by the browser to assistive
  technology when the web page has finished loading."
  Parameters: `root` — "New document root node" (`AXNode`).
- `Accessibility.nodesUpdated` — "The nodesUpdated event is sent
  every time a previously requested node has changed in the tree."
  Parameters: `nodes` — "Updated node data" (`AXNode[]`).

BiDi has no AX events (the BiDi `accessibility` locator is chain
item 8, separate) — M163 is CDP-only. No new CDP methods: the
dispatch region gains 2 event strings only (M161: 107 strings −
15 events = 92 methods; M163: 109 strings − 17 events =
**92**). Recount at verification (§4).

## §1. Audit (parent, 2026-12-04 — read the code, not the summary)

### What M153 built

- Tree builder `crates/veyra-engine-api/src/ax.rs` (2,452 lines):
  stateless rebuild per call from DOM + computed style. `AxNode`
  carries `ax_id: String`, `backend_dom_node_id: u64`, role, name,
  description, value, properties, ignored (+ reasons), parent /
  children indices. `nodes_json` → `{"nodes": [...]}` (dropped
  nodes filtered out).
- `ax_id` minting (`ax.rs:493`): `self.next_ax.to_string()` — a
  **per-build counter in document order** (module doc line 7).
  The M153 eval claims determinism satisfies the protocol's
  `enable()` "stable ids" promise — that claim is TRUE only for
  an UNCHANGED document. After ANY mutation, document order
  shifts and every later node gets a different id; a
  previously-handed-out id can resolve to a DIFFERENT node
  (`ax_get_child_nodes` matches by `ax_id` string equality,
  `ax.rs:1724`). That is a latent hazard in M153's surface, and
  it makes a naive nodesUpdated diff-by-id meaningless.
- `backend_dom_node_id` comes from `DomRegistry.id_for`
  (`crates/veyra-engine-api/src/dom.rs:42-64`): ids assigned
  lazily on first sight, **never reused while the engine lives**,
  `clear()` runs on every document load. STABLE per DOM node
  within a document. This is the diff key — and the stable-id
  source (see §2 D1).
- `ax_enabled` session flag (`server.rs:1132`, M153): ENFORCED for
  `getRootAXNode` / `getAXNodeAndAncestors` / `getChildAXNodes`
  (`require_ax_enabled`, `-32602` without it); the other three
  query methods work without it. Events go ONLY to `ax_enabled`
  sessions (the `network_enabled` pattern: "Network events go
  only to sessions with this flag").
- The M153 gate (`playwright-ax-tree.mjs`, CDP-only, 44/44,
  negctl 2/44) uses nodeIds OPAQUELY — it passes them back, never
  asserts a literal id. Changing the id minting scheme does NOT
  break that gate's assertions (verify by re-running it: §4).

### Event plumbing

- Engine `TargetEvent` → server `event_texts()` (SYNC,
  `server.rs:5453`) → `CdpEvent::for_session` / `CdpEvent::new`
  texts. The `LoadFired` arm (`server.rs:5880`) emits
  `Page.lifecycleEvent "load"` + `Page.loadEventFired` to
  `page_enabled` sessions (named + default), AFTER the
  `Page.navigate` response (honest for a synchronous engine).
- `event_texts` is sync — it CANNOT await an actor call to build
  a tree. Anything needing a fresh tree must either arrive IN
  the event (built by the actor before sending) or be emitted
  from the ASYNC dispatch path, whose arms return
  `(result, extra_event_texts)` (the `DOM.requestNode` precedent:
  `DOM.setChildNodes` events ride the extras vec, after the
  response).
- NO DOM-mutation `TargetEvent` exists (enum:
  Created/Destroyed/InfoChanged/LoadFired/NavigationStarted/
  NavigationCommitted/DomContentLoaded/NavigatedWithinDocument/
  ContextsRecalculated/NetworkEvents/FetchPaused/ResponsePaused/
  AuthPaused/Worker*). `DOM.setChildNodes` is emitted ONLY as a
  dispatch extra after `DOM.requestNode` — there is NO live
  mutation feed to the server today.
- The mutation seam EXISTS engine-side: `SharedDocState.mutation_log:
  RefCell<Vec<MutationEvent>>` (`crates/veyra-js/src/runtime.rs:1405`)
  with per-runtime read cursors (the M23 MutationObserver log).
  The actor can drain "new mutations since cursor X" after a
  command — that is the nodesUpdated trigger (§2 D3).

### What Playwright/Puppeteer use

Neither driver's `accessibility.snapshot()` waits on these
events (both call `getFullAXTree` / `getPartialAXTree`
directly). The consumers are AT-mirroring clients and any
client that `session.on('Accessibility.loadComplete')` /
`('Accessibility.nodesUpdated')` to avoid polling. The gate
therefore uses a raw Playwright CDP session with listeners
(same driver as M153), not the snapshot API.

## §2. Design (parent's decisions — follow them; the gate is the arbiter)

### D1 (MANDATED): AX ids become stable — derive them from the backend DOM id

Change `ax_id` minting in `AxBuilder::add_node` (`ax.rs:493`)
from the per-build counter to the node's backend DOM id
(`ax_id = backend_dom_node_id.to_string()`). The root
`RootWebArea` takes the document node's registry id (same
source). Rationale:

- Per-build counters shift after any mutation, so a
  previously-handed-out id can resolve to a different node —
  a real hazard for `getChildAXNodes` TODAY, not just for
  events. Stable ids fix the hazard and make nodesUpdated
  diff-by-id trivially correct.
- Backend ids are 1:1 with AX nodes (at most one AX node per
  DOM node — `ax_find`, `ax.rs:1621`) and stable within a
  document (registry never reuses; `clear()` on load).
- The M153 gate never pins a literal id (see §1) — re-run it
  as the regression guard (§4). The `ax.rs` unit test at
  line 1945 asserts id EQUALITY between two nodes, which is
  scheme-independent.
- `ax_get_child_nodes` keeps matching by `ax_id` string
  equality — it now resolves stably across mutations, which
  is the Chrome behavior the protocol promises.

### D2: `loadComplete` rides the `LoadFired` event

- The actor builds the root AXNode at load time and carries it
  in `TargetEvent::LoadFired` (new field, e.g.
  `ax_root: Option<Value>` — full-tree build, serialize
  `nodes[0]` only). Cost: one tree build per navigation,
  unconditional (the actor does not know session flags; one
  rebuild per load is negligible next to parse + style +
  layout — deliberate tradeoff, recorded here).
- The server's `event_texts` `LoadFired` arm forwards
  `Accessibility.loadComplete` `{"root": ax_root}` to
  `ax_enabled` sessions on that target (named + default,
  same loops as `loadEventFired`). SINGLE emission site —
  do NOT also emit from the navigate/reload/setContent arms
  (no double-fire).
- `setContent` loads are covered: M161's drain mints a loader
  id, so `LoadFired` fires there too (gate check 13 pins it).
- The root in the event MUST equal `getFullAXTree`'s root
  (same nodeId — D1 makes this checkable; gate check 3).

### D3: `nodesUpdated` from the async dispatch path

- Per-session state in the server: `ax_requested` — for each
  session, `backend_dom_node_id → last-serialized-AXNode-JSON`.
  Recorded from the SIX query methods' responses (extract
  `nodes[]` from each returned `Value`; `getRootAXNode` /
  `getAXNodeAndAncestors` / `getChildAXNodes` return single
  nodes or small lists — read their exact shapes from the
  M153 arms and record those too). CLEARED on navigation
  (registry `clear()` = new document; `loadComplete` is the
  signal for a new document, not `nodesUpdated`).
- Single post-command step in the dispatch function: after ANY
  arm returns, ask the actor whether the target's DOM mutated
  since the last drain (new actor method over the
  `mutation_log` cursor — the M23 log). If mutated AND the
  session has `ax_enabled` on that target: rebuild the full
  tree (`ax_get_full_tree`), diff keyed by
  `backend_dom_node_id` against the session's recorded
  serializations, and append
  `Accessibility.nodesUpdated` `{"nodes": [changed serialized
  nodes]}` to the dispatch extras for that session.
- Changed = serialized JSON differs (role / name / value /
  properties / ignored / children id list). A node's children
  changing makes the node itself changed (its serialized
  children list differs) — so an append inside a requested
  subtree emits the PARENT, not the never-requested new node
  (gate check 9 pins exactly this).
- Nodes never requested are NEVER emitted (the "previously
  requested" clause — gate checks 6/9 pin it). Unchanged
  requested nodes are NEVER emitted. A no-op evaluate (log
  does not grow) emits NOTHING (gate check 7).
- Removals: a requested node that disappears has no current
  serialization — Tier 1 does NOT emit a removal entry (its
  parent IS emitted with the updated children list, which is
  how Chrome's clients observe removals too). Documented,
  not a gap.
- Perf guard: the drain is a cursor check (cheap when the log
  is empty); the rebuild happens ONLY when the log grew AND
  an `ax_enabled` session exists on the target. The post-step
  must not change behavior for non-AX commands.

### D4: scope

- CDP only. No new methods. No BiDi work (item 8 is the
  locator). No change to the 6 query methods' behavior
  besides D1's id scheme. No change to the M153 tree shape.
- Events only to `ax_enabled` sessions. `disable` stops them
  (gate check 12).

## §3. Gate — one new CDP script, 13 checks

New: `crates/veyra-devtools/tests/client/playwright-ax-events.mjs`
(Playwright CDP session, mirror the M153 harness:
`connectOverCDP`, `session.on(...)`, loopback fixture). Fixture:
page with h1, a button (`#save`, name "Save it"), a textbox,
a `<div id="box">` subtree, a second `<div id="other">`
subtree. One `evaluate` helper, TOTAL (try/catch) evaluates
(the M157 gate-totality lesson).

| # | Oracle |
|---|---|
| 1 | No `loadComplete` without `enable`: navigate, wait 500 ms, none arrives (VACUOUS on the old binary — documented) |
| 2 | After `enable` + `goto`: exactly one `loadComplete`, `root.role === "RootWebArea"`, `root.name ===` page title |
| 3 | `loadComplete` root `nodeId` === `getFullAXTree` root `nodeId` (D1 — same id) |
| 4 | Second navigation (different title): `loadComplete` arrives again with the NEW root (new title, new root id) |
| 5 | `getFullAXTree`, then evaluate changing the button's textContent: `nodesUpdated` arrives containing the button (role `button`, new name) |
| 6 | `getPartialAXTree` on `#box` ONLY, then mutate a node in `#other`: NO `nodesUpdated` within 500 ms (never-requested clause) |
| 7 | No-op evaluate (no DOM change): NO `nodesUpdated` within 500 ms (VACUOUS on the old binary — documented) |
| 8 | `setAttribute("aria-label", ...)` on the requested button: `nodesUpdated` with the new name |
| 9 | Append a new element inside requested `#box`: `nodesUpdated` contains the `#box` parent (children changed) and does NOT contain the new node itself (never requested) |
| 10 | Stable ids: button `nodeId` from `getFullAXTree` before the mutation === after (D1) |
| 11 | Remove a requested node: no crash; the parent is emitted with the updated children list; no removal entry |
| 12 | `disable`, then mutate: NO `nodesUpdated` (VACUOUS on the old binary — documented) |
| 13 | `page.setContent` (fresh content): `loadComplete` arrives with the new root |

Negctl vs the M162 binary: expect **3/13** — checks 1, 7, 12
pass VACUOUSLY there (a binary that never emits satisfies every
no-event assertion); the other 10 fail for the right reasons
(no such event exists). The plan's 3/13 expectation is part of
the gate: if negctl is 0/13 or higher than 3/13, the gate's
negative checks are wrong and the builder says so before
claiming discrimination.

Regressions 229 → **230** (one new script). Raw stays 17,
Gate 3 stays 23.

## §4. Verification (parent, independent — same shape as M162)

Own `cargo build --offline` (debug + release) reproducing the
builder's shas; own gate 13/13; own negctl 3/13 with the failed
set identical to the builder's; M153 gate re-run 44/44 (the D1
guard — a regression there fails the milestone); battery
verified from the builder's raw logs (NOT re-run, M161
precedent); regressions 230/230; raw 17/17; Gate 3 23/23;
jscompat 80/0/0 + 6/6; lib (new count = 309 + new tests);
matrix re-check (`gate-capability.py check` — new rows? The
events are not capability-matrix features; the matrix count
stays 189 unless the builder adds rows — record whatever it
is); CDP recount: region strings 109 − 17 events = **92**
methods. Watchdog cron (15m, goal-owned, foreground driver
runs only — the M162 launch lesson) owns the parent phases
through the DONE report.

## §5. Follow-ups (not here)

- BiDi `accessibility` locator (chain item 8 — spec semantics
  still unpinned; separate milestone).
- `nodesUpdated` for nodes requested via `getChildAXNodes`
  with `depth` limits (partial subtrees — the recorded set
  covers only what the response carried; correct by
  construction, unpinned by the gate).
- AX-tree cost on very large pages (one build per load for
  `loadComplete` + one per mutating command while enabled —
  measure before optimizing; the Wikipedia goto path is the
  probe).
- The M153 `focused` / live-value limits (§5.1 of that eval)
  are untouched by this milestone.

## §6. Risks

- The dispatch post-step runs after EVERY command — a bug
  there breaks all of CDP, not just AX. Guard: the step
  short-circuits unless (a) the mutation cursor advanced AND
  (b) an `ax_enabled` session exists on the target. The
  regressions (230) are the tripwire.
- D1 changes every AX id in the system. The M153 gate is the
  tripwire (44/44 must hold); the builder re-runs it BEFORE
  writing the new gate.
- `loadComplete` timing: Chrome fires it when the page
  finishes loading; Veyra's `LoadFired` fires after the
  `Page.navigate` response (M44). The event therefore arrives
  after the response, like `loadEventFired` — honest for a
  synchronous engine, and the gate waits for it rather than
  assuming it precedes the response.
- The `mutation_log` cursor: the log is also read by
  MutationObserver delivery — draining for AX must use a
  SEPARATE cursor (the log already supports per-runtime
  cursors; do not consume the observers' cursor).
