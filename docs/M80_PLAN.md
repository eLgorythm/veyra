# M80 — `document.readyState` + `a.href`

## §0 — Why this milestone, and its number

El 2026-11-13 ~05:00: "Oke selesaikan dulu semua nya jangan lanjut 79 dulu".
El 2026-11-13 05:01: "Tapi bab 4 skripsi jangan dulu".

So: the finish-everything queue runs, **M79 (Playwright-protocol
implementation) stays parked**, and **Bab IV thesis measurements are
EXCLUDED** from the queue. M79 keeps its number for the Playwright work
when El revives it; the remaining work starts at **M80**.

Order of the queue (parent's order, approved by El's "selesaikan dulu
semuanya"; El may redirect at any report):

1. **M80 — `document.readyState` + `a.href`** (this milestone)
2. M81 — `XMLHttpRequest`
3. M82 — `WebSocket`
4. M83 — fetch-companion APIs (`FormData` / `Blob` / `FileReader` /
   `URLSearchParams` / `AbortController`)
5. M84 — `crypto` (`getRandomValues`, `randomUUID`; `crypto.subtle` is
   scoped by the M84 plan, not assumed here)
6. M85 — Canvas 2d (`getContext('2d')`)
7. M86 — SVG `createElementNS`
8. M87 — `calc()` + `CSS.supports`
9. M88 — scrolling (`window.scrollTo`, `Element.scrollIntoView`)
10. M89 — React TodoMVC non-mount diagnosis (re-probe first after the
    API gaps land — it may mount once XHR/WebSocket/etc. exist)
11. M90 — warm-goto teardown deferral (M72 §6 rec 2, 43.28 ms)
12. M91 — (b) lazy fill vs (c) `CssValue` interning (M76 §6 rec 3;
    the M91 plan measures first — post-M78 the fill matters only at
    B-2017 scale, so a measured no-win is a live outcome)
13. M92 — bench overhead-formula fix + reconcile ≥ 90% (M77 §4/§6)
14. M93 — small-fixes bundle: second-load +17 MiB retention, tab A
    external-sheet loss on tab B navigation, corrupt 1×1 PNG fixture
    in `cdp-preload.mjs:57`
15. Probe-scripts exclusion — decided by the parent as part of the
    queue (exclude the two live-site M71 probe scripts from the
    regression glob; they stay runnable manually), stated in the
    report so El can reverse it.
16. Storage login re-test — **BLOCKED, not queued**: El must install a
    valid certificate on storage.0xfndlabs.my.id first. Verified
    2026-11-13 05:00 WIB: still self-signed (`CN=localhost`, verify
    code 18). Veyra's refusal is correct behavior.

## §0.1 — Why readyState + a.href first

The M71 probe (diagnostic, zero engine changes) found both drivers
agree on the checklist except the load step:

- **BiDi 11/11 `load` steps FAIL** — Puppeteer's goto polls
  `document.readyState === "complete"` and it does not exist
  (ReferenceError), so the poll never resolves. Every BiDi load step
  in the probe failed for this one reason.
- CDP 11/11 firstFailure none — Playwright waits on the
  `Page.loadEventFired` CDP event, which the actor emits (actor.rs
  `LoadFired` burst), so CDP never needed readyState.

`a.href` is the same class of gap: `HTMLAnchorElement` exists only as
a table entry, `a.href` evaluates to `undefined`, and any script that
reads link targets (routers, crawlers, TodoMVC's own code paths) gets
nothing. Both are small, both are in the M71 top-10 list's "outside
top-10" tail, and readyState unblocks the entire BiDi load path — so
they go first.

## §1 — Audit findings (parent, 2026-11-13)

### 1.1 `document.readyState` is genuinely absent

- The only `readyState` in `crates/veyra-js/src/` is the IndexedDB
  request accessor (`indexed_db_bindings.rs:1619-1623`) — a different
  object, a different spec.
- The `document` object is built in `crates/veyra-js/src/bindings.rs`
  (~6593: `document` set on the global; `Document` constructor at
  6370; `documentElement` accessor at 3237, `defaultView` at 3298).
  No `readyState` accessor exists on the `Document` prototype.

### 1.2 There is no engine-side `load` milestone — the engine is synchronous

- `NavigationMilestone` (`crates/veyra-engine-api/src/lib.rs:269`)
  has exactly four variants: `Started`, `DomContentLoaded`,
  `DocumentNetwork`, `NetworkEvents`. There is **no `Load` variant**.
- `fire_dom_content_loaded` (lib.rs:2843) fires live, mid-navigation:
  after parse + `setup_js_for`, BEFORE `load_subresources` (M44
  early-DCL comment at lib.rs:4213).
- Load completion is visible only at the actor layer: the DevTools
  actor sends `TargetEvent::LoadFired` (actor.rs:62, sent at :2454)
  in the post-load burst, and `navigate_network` returns after the
  load (server.rs:2388 comment: "`LoadFired` before replying — so
  `loadEventFired` reaches the client AFTER this command's
  response", honest ordering for a synchronous engine).

Consequence for the design: readyState cannot be driven by an
engine event that does not exist. Its transitions must be driven
from the navigate path itself:

- `"loading"` — from navigation start until the document is parsed
  (the state a script sees if it evaluates mid-parse, and the state
  on a never-navigated blank tab — see the M71 evaluate-on-blank-tab
  hang note: that hang is a SEPARATE follow-up, not this milestone).
- `"interactive"` — at `fire_dom_content_loaded` (DCL).
- `"complete"` — when the load finishes: after subresources +
  scripts, i.e. the point where the actor's `LoadFired` burst runs.
  The builder wires the transition into the same place the load
  completes, so the JS-visible state and the CDP-visible event
  agree.

### 1.3 `a.href` is a table entry, not a prototype

- `bindings.rs:1827`: `("HTMLAnchorElement", &["a"])` — a tag-to-
  constructor mapping only. There is no `HTMLAnchorElement`
  prototype with accessors.
- Patterns to copy: `URL.prototype.href` (bindings.rs:3621,
  `get_href` native fn) and `location.href` (:4103). The anchor
  getter must resolve the attribute against the **document base
  URL** (relative `href="/x"` on `https://example.com/a/b` reads back
  `https://example.com/x`). The builder finds the engine's existing
  base-URL / relative-resolution helper (navigation and fetch already
  resolve relative URLs) and reuses it — no second resolver.
- `a.href` setter (spec: setting it changes the attribute, and
  navigation happens only on click, not on set): implement the
  setter to set the attribute. Setting must NOT navigate.
- `a.href` on an anchor with NO `href` attribute reads back `""`
  (spec), not `undefined` and not the document URL.

### 1.4 What this milestone does NOT do

- No `readystatechange` event (the event fires on state change;
  wiring it is a small follow-up IF the gate scripts need it — the
  plan does NOT require it; if the builder finds it trivially falls
  out of the transition points, it may include it and say so).
- No `window.onload` / `document.onload` handler properties.
- No change to the evaluate-on-never-navigated-blank-tab hang.
- No change to `loadEventFired` ordering or the DCL timing.
- No change to any other element's IDL attributes (`input.name`,
  `input.placeholder`, `document.forms` from the storage test are
  separate follow-ups — they stay on the list, they are NOT smuggled
  into M80).

## §2 — Design (builder implements; parent verifies)

### 2.1 `document.readyState`

- Add a `readyState` accessor on the `Document` prototype returning
  the string `"loading"` / `"interactive"` / `"complete"`.
- The state lives per document/tab (M41: per-tab JS runtimes — the
  state must NOT leak across tabs; a navigation in tab B must not
  change tab A's readyState). Store it where the binding can read
  it: either a field on the tab's document state in engine-api
  (read through the runtime's state closure, as other bindings do)
  or a field on the `BoaRuntime` — builder's choice, stated in the
  eval doc §1 with the reason.
- Transitions:
  1. Navigation start (including `about:blank` on a fresh tab):
     `"loading"`.
  2. `fire_dom_content_loaded` call site: `"interactive"`.
  3. Load completion (the point the actor's `LoadFired` burst is
     sent for / `navigate_network` returns): `"complete"`.
- A failed navigation (network error, TLS error): readyState stays
  at whatever the failure path leaves it — the builder documents
  the actual behavior in the eval doc; it must NOT fake
  `"complete"` on a failed load. (Veyra never fakes unimplemented
  APIs; a failed load is not a completed load.)
- Read-only accessor (setter absent — spec: `readyState` is
  readonly; assigning it must be a no-op in sloppy mode / throw in
  strict mode per Boa's default accessor behavior, not a custom
  error).

### 2.2 `a.href`

- Add an `HTMLAnchorElement` prototype with `href` getter + setter.
- Getter: if the element has no `href` attribute, return `""`. Else
  resolve the attribute value against the document base URL and
  return the serialized absolute URL. Unparseable value: return the
  attribute value as-is (spec's "cannot be parsed" fallback — the
  builder states the exact rule it implemented and tests it).
- Setter: set the `href` attribute to the given string. No
  navigation, no fetch.
- The prototype must be reachable the way other `HTML*Element`
  prototypes are (M54: globals exist — the builder wires the
  constructor/prototype into the same table-driven mechanism, or
  states why a dedicated path is needed).

## §3 — Gates

### Gate 1 — the behavior (CDP + BiDi, new scripts)

New driver scripts (builder writes, in the same dirs as the M71
probe scripts so the parent can run them verbatim):

- `crates/veyra-devtools/tests/client/cdp-readystate.mjs` (CDP /
  Playwright) and
  `crates/veyra-bidi/tests/client/puppeteer-readystate-bidi.mjs`
  (BiDi / Puppeteer). Each script:
  1. Navigates a local fixture page (served by the existing local
     fixture server pattern — NO live sites in a gate script) that
     records `document.readyState` at parse time (inline script in
     `<head>` reads it during parsing), at `DOMContentLoaded`, and
     at `load`.
  2. After `goto` resolves, evaluates `document.readyState` — must
     be `"complete"`.
  3. Evaluates `a.href` on three anchors: absolute href, relative
     href (`/x`, `../y`, `page.html`), and an anchor with no href
     attribute — expected: serialized absolute URL, serialized
     absolute URL, `""`.
  4. Sets `a.href = "/set"` and reads back the attribute + the
     resolved value; asserts the page did NOT navigate (URL
     unchanged).
- **Gate 1 passes when:** both scripts exit 0 with all assertions
  green; the parse-time read is `"loading"`, the DCL read is
  `"interactive"`, the post-goto read is `"complete"`; all three
  `a.href` reads match; the setter test passes.
- **BiDi load-step re-check (the M71 payoff):** re-run the M71 BiDi
  probe script (`puppeteer-modern-probe-bidi.mjs`) — the 11/11
  `load` FAIL must become 11/11 load PASS (or the eval doc names
  exactly which sites still fail and why — a site failing for a
  different reason, e.g. a timeout, is a finding, not a pass). The
  CDP probe re-run must stay 11/11 firstFailure none.

### Gate 2 — zero drift (vs M78 parent baselines)

- Battery: default **1226**, real-text **1246**, no-default **1226**,
  stub **45**, true-no-default **70/47** with the failure set
  byte-identical to M78, M11 hashes unchanged (style
  `0x6a9085a8656cf962`, flex-grid `0xcb0928bc735737b3`; geometry
  layout-1000 `0x4ce347036db9a169`, layout-10000 `0x4b8561e050956a0d`,
  layout-block `0x8c6fc9f7a14434c7`, layout-flex100
  `0xbe223f555cf2551a`, layout-grid10x10 `0xd91d7e71817466e3`,
  layout-flex-in-grid `0x096f805fbe8b3dbc`), fuzz 2000/2000.
- Regressions **73/73** (effective — the Wikipedia flake procedure
  applies if it fails), raw **9/9**, Gate 3 **23/23**.
- The two new gate scripts are NOT globbed into the regression
  runner (like `goto-timing.mjs`); the M71 probe scripts stay
  globbed (their exclusion is decided separately, §0 item 15).
- New unit tests for the readyState transitions (at least: fresh
  tab is `"loading"`, DCL flips to `"interactive"`, load completion
  flips to `"complete"`, failed navigation does not fake
  `"complete"`) and for `a.href` (absolute / relative / missing /
  setter-no-navigate / unparseable) — the builder states the count
  in the eval doc; the parent runs them.

### Gate 3 — eval doc

`docs/READYSTATE_EVALUATION.md` §§1–6 + §7 (parent): what was
built, where the state lives and why, the transition points, the
`a.href` resolution rule, the BiDi probe re-run numbers, the
zero-drift numbers, and the explicit non-goals (§1.4) restated as
still-open follow-ups.

## §4 — Build rules (standing, from the milestone workflow)

- Parent audits first (done, §1 above) — the builder builds from
  THIS plan, not from its own audit.
- `cargo build --offline` debug + release BEFORE any gate run;
  gate scripts do not rebuild the binary.
- Battery driver: copy `~/workspace/m78-logs-v/run-battery.sh`,
  update its hardcoded `L=` to the new log dir FIRST.
- All long output goes to log files under `~/workspace/m80-logs/`;
  the report-back to the parent is ONE concise message: what
  changed (files), the gate numbers, and the eval-doc path. No
  widget tokens, no pasted logs.
- Run suites SEQUENTIALLY; never start a second full cargo run
  beside a live one.
- Every `muse.exec` cargo invocation prefixes
  `export PATH="$HOME/.cargo/bin:$PATH"` AND `cd ~/workspace/veyra`
  in the SAME command.
- Keep verification logs OUTSIDE /tmp.
