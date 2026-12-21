# Location Surface — Evaluation (M100)

## §0. What shipped

M100 implements the fix M99 named: `window.location` now exposes
all nine getters (`href`, `hash`, `pathname`, `search`,
`protocol`, `host`, `hostname`, `port`, `origin`), the fragment
becomes part of `VeyraUrl`, and `document.location ===
window.location` (same singleton object, proven by gate).
`URL.prototype.hash` returns the fragment instead of the
hardcoded `""`. Fragment-only anchor clicks update the document
URL and the current history entry in place, without refetching.
The React TodoMVC bundle (M99 stall app) now MOUNTS on both
drivers: h1 "todos", lanes clear, `ROOT-HTML-LEN` 872, zero
driver-visible errors — the M95 H1 / M99 stall is closed.

### Deviations from the plan (§1 design)

Two in-milestone amendments, both gate-found, both in the M98
F1/F2 precedent (the gate found a pre-existing gap the plan did
not know about; the fix is bundled, not renegotiated):

- **Amendment 1 — `input.type` / `input.defaultValue` setters.**
  Both were getter-only accessors; React's input render assigns
  both in strict mode (`e.type = l`, `e.defaultValue = t`),
  throwing `TypeError: cannot set non-writable property: type`
  and recovering to an empty root. The mount gate found it after
  the location fix landed (the bundle evaluated cleanly, the
  root stayed empty). Setters added in `install_input_members`
  (bindings.rs:2311): `type` reflects the content attribute
  lowercased (unknown → `text` on read), records an attributes
  mutation, clears value for `file`, sanitizes for `number`;
  `defaultValue` reflects the `value` attribute (inputs) plus
  the stored default, live value left alone; textarea updates
  the stored default only. `defaultChecked` does NOT exist
  (Tier 2 per form.rs:18) — the bundle's
  `e.defaultChecked = ...` just creates an own property, no
  throw, left as-is.
- **Amendment 2 — `attachEvent` / `detachEvent` (IE legacy).**
  After Amendment 1 the app mounted but the mount gate failed
  on ONE deterministic page error: `TypeError: not a callable
  function` at bundle:2:187555, surfacing only after the first
  Playwright-driven evaluate. Diagnosis (diag-pageerror.mjs):
  React 19's input-value tracking falls back to the IE path
  when `"oninput" in document` is false — Veyra defines no
  `on*` IDL attributes on Document/Element yet — so on every
  `focusin` into an input it calls
  `target.attachEvent("onpropertychange", qn)` (React DOM's
  `Kn`; the app's new-todo input has `autoFocus`, so the first
  focusin happens during the mount commit). The method did not
  exist. This is a REAL registration, not a stub: the listener
  is stored in `HostState::listeners` exactly like
  `addEventListener` (bubble phase only) and fires if a
  `propertychange` event is ever dispatched; Veyra dispatches
  none today, so the handler is inert in practice. `type` must
  carry the `on` prefix (IE rule, stripped for the map key);
  returns `true` on success, `false` on a bad type or a
  non-function listener. The proper fix — `oninput` (and the
  GlobalEventHandlers family) so React takes the modern path —
  is a milestone-sized feature in its own right; recorded in
  §4. The mount gate is green with zero driver-visible errors
  after this amendment.

- **Amendment 3 — fragment-only clicks queue for the drain
  (test update).** Battery run 1 failed on exactly one
  pre-existing test in all three js phases:
  `runtime::tests::anchor_click_edge_cases_queue_nothing`
  ("fragment-only: same document, nothing to navigate to").
  The M100 form.rs change queues `NavigateAction`
  unconditionally, so the fragment-only click now queues one
  action. The old expectation cannot come back: the handler
  cannot do the in-place update itself — the tab URL and the
  history entry live in the engine, not the runtime — so the
  action MUST reach the drain, where `apply_fragment_only`
  updates all three (tab URL, current entry, runtime
  `document_url`) together. The test is updated, not
  weakened: the fragment-only click is split out into a new
  test `anchor_click_fragment_only_queues_for_drain`
  (asserts exactly one action, URL
  `http://127.0.0.1/page-form.html#top`), while
  `target=_blank` and `mailto:` still queue nothing; the
  in-place outcome (no refetch, no new entry) is proven at
  the engine level by `location_anchor_clicks`. New engine
  tests total is now **12** (was 11 before this amendment).

Two gate-script corrections (test-only, no engine change):

- **Fiber read.** The `__reactContainer$xxx` key holds the
  CREATION-time HostRoot fiber (always lanes 32, child null —
  mounted or stalled; the M99 probe's fiber reading was
  non-discriminating and the DOM was the real evidence). After
  the first commit, `root.current` is the fiber's ALTERNATE
  (`{lanes:0, hasChild:true}`). Both mount scripts now read
  `f.alternate || f` (React's own `getClosestInstanceFromNode`
  checks both).
- **Lanes comparison.** The BiDi mount gate failed ONLY on JSON
  key order (`{"hasChild":true,"lanes":0}` vs
  `{"lanes":0,"hasChild":true}` — BiDi serializes object keys
  in a different order; `JSON.stringify` comparison is
  order-sensitive). Both mount scripts now compare the fields
  separately.

One hash-navigation gate correction (test-only, script bug,
not an engine bug): the first draft asserted that a RAW
`history.pushState` to `#/completed` flips the filter, and
that clicking the footer link flips it back. Both assertions
are wrong. The footer links are PLAIN `<a>` tags (not Router
`<Link>`s) and the app's Router (`history` v5 hash history,
v5Compat) subscribes ONLY to `popstate` — there is no
`hashchange` listener anywhere in the bundle (exactly one
`hashchange` string: React DOM's event-priority table). So a
plain-anchor click changes the URL but cannot update the app
in ANY browser (hashchange fires, popstate does not), and raw
`pushState` correctly fires NO event (spec) — the first draft
failed at step 2 on both drivers, which is the spec-correct
outcome. The gate now drives the Router's OWN push semantics
(plan §2(c) "(Router pushState)"): raw `pushState` (the URL
change, M100 plumbing) + a synthetic `popstate` dispatch (the
exact event the Router subscribes to — its listener re-reads
the live `window.location.hash`). The rendered result is
identical to a real Router push (the app only reads
`location.pathname`). The gate also asserts the negative:
after pushState alone the filter does NOT flip (no
over-firing). `PopStateEvent` has no JS constructor in Veyra
yet, so the dispatch uses a plain `Event('popstate')` — the
Router's listener ignores the event object (§4 follow-up).

## §1. Code map

| Area | File | What changed |
| --- | --- | --- |
| Fragment in URL | `crates/veyra-core/src/url.rs:28,36,58,83-107` | `VeyraUrl.fragment: Option<String>` (`#` alone → `Some("")`); `parse_url` splits on the FIRST `#`; `resolve` follows RFC 3986 §5.3 (fragment-only ref inherits path/query and SETS the fragment; a ref with `#` sets it; a ref without `#` CLEARS it; empty ref keeps self); `to_display()` UNCHANGED (fragment-free, fetch-safe); new `to_href()` (display + `#fragment`, used ONLY where a document URL is minted) |
| Location surface | `crates/veyra-js/src/bindings.rs:4856,4873,7472` | `location_url()` helper (parses `document_url`, falls back to `about:blank`); `build_location` now has all 9 getters (`hash` with leading `#` or `""`, `pathname`, `search` with leading `?`, `protocol` with trailing `:`, `host`/`hostname`/`port` mirroring `URL.prototype` non-default-port logic, `origin` serialized for http(s) else `"null"`); Location stored in `__veyra_refs` as `__location` at setup; `document.location` accessor on the document proto returns the SAME singleton (spec identity) |
| `URL.hash` | `crates/veyra-js/src/bindings.rs` (URL proto) | `URL.prototype.hash` returns the fragment with leading `#` (was hardcoded `""`); `URL.href`/`toString` still use `to_display()` (fragment omitted) — out of pinned scope, §4 follow-up |
| Anchor clicks | `crates/veyra-js/src/form.rs:764` | `resolve_href` returns the href form (was display form); the anchor-click handler queues `NavigateAction` unconditionally (the old `is_same_document_url` gate compared fragment-free resolved URL vs fragment-carrying `document_url` and broke with fragments; helper deleted, decision moved to the drain) |
| Fragment plumbing | `crates/veyra-engine-api/src/lib.rs:1780,3484,4062` | `navigate_network_impl` carries `requested_fragment` around the fetch and re-attaches it when minting the document URL for `load_html_impl` (a `final_url` already containing `#` wins); new `apply_fragment_only(tab_id, href)`: when the action URL's display form equals the tab's current URL display form, updates tab URL + current history entry + live runtime `document_url` in place, NO refetch (updates the CURRENT entry rather than pushing — browsers push, documented deviation, §4); the `after_js_for` drain calls it before falling back to `navigate_with_body`; traversal passes entry URLs verbatim (stripped entries re-fetch via `navigate_network_no_push`, which now carries fragments too) |
| Redirects | `crates/veyra-net/src/redirect.rs` | NO code change; `resolve` change only. A redirect `Location` WITH a fragment is recorded by `resolve` but the client mints `final_url` via `to_display()`, so it does not reach the document URL yet; the engine re-attaches the REQUESTED fragment, which is the fetch-spec behaviour for fragment-free redirects (§4) |
| Input setters (Amdt 1) | `crates/veyra-js/src/bindings.rs:2311` (`install_input_members`) | `input.type` + `input.defaultValue` setters (see §0) |
| `attachEvent` (Amdt 2) | `crates/veyra-js/src/bindings.rs:1573,1616` (node proto) | `attachEvent(type, listener)` / `detachEvent(type, listener)` — genuine registration in `HostState::listeners`, `on` prefix required, boolean return (see §0). Document inherits it through the node-proto chain; window does not get it (React calls it on elements only) |

### Engine tests (new)

- `crates/veyra-engine-api/tests/location.rs` (5 tests):
  getters on a fragment URL, no-fragment/empty-fragment,
  pushState/replaceState + back/forward traversal, `URL.hash`,
  anchor clicks (fragment-only in place with `history.length`
  unchanged at 2.0; cross-document click with fragment
  navigates and keeps it).
- `crates/veyra-engine-api/tests/input_accessors.rs`
  (2 tests): `input_type_setter`, `input_default_value_setter`
  (incl. strict-mode assignment not throwing, textarea `type`
  is `undefined`).
- `crates/veyra-engine-api/tests/attach_event.rs` (2 tests):
  `attach_event_registers_and_fires` (returns `true`, the
  listener fires on a dispatched `propertychange`, does not
  fire for other types), `detach_event_removes_and_rejects_bad_args`
  (detach removes, second detach returns `false`, missing
  `on` prefix / non-function listener return `false`, the
  React `Qn()` detach shape does not throw).
- `crates/veyra-core/src/url.rs`: `fragment_parse_and_href`
  (1 new test); `parses_hierarchical_and_opaque_urls` +
  `resolve_relative_references` extended with fragment
  assertions.
- `crates/veyra-net/src/redirect.rs`:
  `redirect_fragment_handling_m100` (1 new test).

New engine tests total: **12** (5 + 2 + 2 + 1 + 1 + 1 —
the `+1` is `anchor_click_fragment_only_queues_for_drain`,
Amendment 3).

### Gate scripts (new, 6 total → suite 96 → 102)

- CDP (`crates/veyra-devtools/tests/client/`):
  `cdp-location.mjs`, `cdp-hash-navigation.mjs`,
  `cdp-react-mount.mjs`.
- BiDi (`crates/veyra-bidi/tests/client/`):
  `puppeteer-location-bidi.mjs`,
  `puppeteer-hash-navigation-bidi.mjs`,
  `puppeteer-react-mount-bidi.mjs`.
- Fixture bundle copied to both
  `tests/client/fixtures/react-todomvc.bundle.js` (236,914
  bytes, from `~/workspace/m89-logs/app.bundle.js`).
- `evalNav` / `waitHash` / `waitFor` helpers swallow exactly
  the "Execution context was destroyed" error when a
  `history.back()` / `forward()` traversal destroys the
  context mid-evaluate (the error is the traversal landing,
  not a failure); both helpers take `page` as a parameter.

## §2. Gates

### (a) New gate scripts — 6/6 green (both drivers)

| Script | Result |
| --- | --- |
| `cdp-location.mjs` | PASS (`gate1-cdp-location.log`) |
| `puppeteer-location-bidi.mjs` | PASS (`gate1-puppeteer-location-bidi.log`) |
| `cdp-hash-navigation.mjs` | PASS (`gate1-cdp-hash-navigation.log`) — 4 steps: load `#/active`, Router push to `#/completed` (+ spec negative), back → Active, forward → Completed |
| `puppeteer-hash-navigation-bidi.mjs` | PASS (`gate1-puppeteer-hash-navigation-bidi.log`) — same 4 steps |
| `cdp-react-mount.mjs` | PASS (`gate1-cdp-react-mount.log`) — h1 "todos", H1: 1, ROOT-HTML-LEN 872, `.todoapp` present, lanes clear, zero driver-visible errors |
| `puppeteer-react-mount-bidi.mjs` | PASS (`gate1-puppeteer-react-mount-bidi.log`) — same |

All six ran on the FINAL binary (debug + release rebuilt
after Amendment 2; the location scripts were re-run after the
rebuild).

### (b) Mount gate — green, both drivers (see (a))

The M95 H1 / M99 stall is closed: the bundle mounts,
commits, lanes clear, zero driver-visible errors.

### (c) Hash-navigation case — green, both drivers (see (a))

Load `#/active` → Active filter; Router push to
`#/completed` → Completed filter; back → Active; forward →
Completed (popstate path).

### (d) Engine tests — 12 new, all pass

`location` 5/5, `input_accessors` 2/2, `attach_event` 2/2,
`url::fragment_parse_and_href` 1/1 (plus fragment assertions
in 2 existing url tests), `redirect::redirect_fragment_handling_m100`
1/1, `anchor_click_fragment_only_queues_for_drain` 1/1
(Amendment 3 — the updated
`anchor_click_edge_cases_queue_nothing` also passes).
`veyra-core` url tests 5/5, `veyra-net` lib tests 33/33.

### (e) No-change audit for the risky neighbors

- `to_display()` callers: 62 call sites, untouched — the
  function is byte-identical; only the two document-URL
  minting sites use `to_href()`.
- Same-document checks (`form.rs` fragment-only detection):
  the old `is_same_document_url` helper is deleted; the
  decision moved to the drain (`apply_fragment_only`), and
  the anchor-click engine test proves fragment-only clicks
  update in place while cross-document clicks navigate.
- Redirect fragment handling: `redirect.rs` has no code
  change; its new test passes; `veyra-net` 33/33 green.

### Gate 2 — battery — GREEN (run 3, fixed tree)

Run 1 (broken tree) failed on exactly one pre-existing test
in all three js phases
(`anchor_click_edge_cases_queue_nothing` — Amendment 3) plus
the known flake `microbenchmark_split_sane` in realtext;
run 2 was killed by a VM restart in the default phase
(partial, never tallied). Run 3, on the fixed tree:

- default **1439** passed, 0 failed (M99 1427 + 12)
- realtext **1459** passed, 0 failed (M99 1447 + 12)
- nodefault **1439** passed, 0 failed (M99 1427 + 12)
- stub **52** passed (M99 52)
- true-nodefault **73** passed / **47** failed — TND
  failure-set diff vs M99: EMPTY (47 = 47, identical names)
- fuzz **2000/2000**, 0 panics, slowest 14,349 µs (#0)
  (run 1's 43,483 µs was VM noise; M99 slowest 12,643 µs)
- M11 style + geometry hashes unchanged ✓✓
- cross-check **4462/47** = M99 4426 + 3×12 ✓

No tally moves except the 12 named new tests.

### Gate 3 — regressions / raw / Gate 3 / probes — GREEN

- regressions **101/102** (suite 96 → 102; only
  `playwright-wikipedia.mjs` failed — the KNOWN flake).
  Proof (isolated re-run, release binary, 30 s timeout,
  diff-verified to differ only in timeout + binary path):
  exit 0, **9,412 ms, bodyChars 146,726** — inside the
  M82–M99 proof band (~4.6–11.1 s, ~146,7xx chars), so the
  failure is the debug-binary 10 s timeout, not an M100
  regression. Proof copy deleted after the run.
  (`proof-wikipedia-flake.log`)
- raw **9/9** (`raw.log`)
- Gate 3 **23/23** (`gate3.log`)
- probes **11/11 both drivers** (CDP `probe-cdp.log`,
  BiDi `probe-bidi.log`: 11 sites, 11 `load` ok, 11
  `firstFailure: null`)
- old probe **3/3** (`probe-old.log`): WS opened, first
  message is Playwright `initialize` (not `session.new`),
  `firefox.connect` times out — the M22 negative result
  holds. First run failed only because the VM restart had
  wiped `/tmp/m22-f0/` (the probe's raw-log dir);
  recreated, re-ran green.

## §3. Fragment-plumbing proof

Probe evidence (engine tests + gates; logs in §5):

1. **Load navigation keeps the fragment.** `location.rs`:
   loading a URL with `#frag` yields `location.hash ===
   "#frag"`, `location.href` carries `#frag`, and
   `document.location === window.location`. The mount gate
   loads the fixture at `#/active` and the app reads the route
   from the hash on first render (Active filter selected) —
   the M99 throw site (`window.location.hash.substring(1)`)
   now returns `"/active"`.
2. **pushState / replaceState.** `location.rs`: pushState to a
   fragment URL updates `location.hash` and the history entry;
   replaceState does the same without growing `history.length`;
   back/forward traversal restores each entry's fragment
   (verified at the engine level AND at the app level by the
   hash-navigation gates' steps 3–4, where the Router re-reads
   the hash on popstate and renders the matching filter).
3. **Traversal.** `location.rs` back/forward across
   fragment-carrying entries; the location gates assert
   `hash after forward` on both drivers; the hash gates'
   back/forward steps prove the same through the React app.
4. **Anchor clicks.** `location.rs`: a fragment-only click
   updates the URL + current entry in place, no refetch,
   `history.length` unchanged; a cross-document click with a
   fragment navigates and keeps the fragment in the new
   document URL. The `form.rs` same-document gate that broke
   with fragments is gone (decision in the drain).
5. **`URL.hash`.** `location.rs` + the location gates:
   `new URL(href).hash` returns the fragment with leading
   `#` on a fragment URL, `""` without one.

## §4. Open items

Carried from M100's own follow-ups, plus the two new ones
this milestone surfaced:

- `URL.href` / `toString` omit the fragment (WHATWG includes
  it) — `to_display()` is still the href form; needs a
  decision on whether `URL` serializes via `to_href()`.
- Redirect `Location` WITH a fragment does not reach the
  document URL (needs `final_fragment` surfaced from the HTTP
  client); the engine re-attaches the REQUESTED fragment,
  which is the fetch-spec behaviour for fragment-free
  redirects.
- Fragment-only anchor clicks update the CURRENT history
  entry instead of pushing a new one (browsers push) —
  documented deviation in `apply_fragment_only`.
- `input.defaultChecked` missing (Tier 2); textarea
  `defaultValue` setter does not write the text content;
  type-change checkedness rules not implemented.
- **`hashchange` event dispatch: NOT implemented** (plan §1.5,
  §3 — out of scope). A plain-anchor click changes the URL
  but no `hashchange` fires; this app's Router does not
  subscribe to it, so the gate does not need it — but any
  app that listens for `hashchange` (or relies on the
  browser firing it on fragment navigation) will not update.
  Scroll-to-fragment on fragment-only clicks is also out of
  scope.
- **`oninput` / GlobalEventHandlers: NOT implemented.**
  `"oninput" in document` is false, which is why React 19
  takes its IE `attachEvent` fallback for input-value
  tracking. `attachEvent` (Amendment 2) makes the fallback
  work without throwing, but the value tracking itself is
  inert (no `propertychange` events exist). The proper fix is
  the `on*` IDL attribute family on Document/Element/Window,
  backed by the node-listener map — a milestone of its own.
- `PopStateEvent` has no JS constructor (the hash gate
  dispatches a plain `Event('popstate')` instead).
- `attachEvent` is on the node proto only (Document inherits
  it); `window.attachEvent` does not exist.
- `window.self` missing; `<script src>` onload/onerror never
  fire; `setImmediate` presumably absent (unverified);
  console `console.error` framework errors invisible to the
  driver except by in-page console wrapping; no JS
  `DOMContentLoaded` / `load` events dispatched to the page
  (M80).

## §5. Log index

All logs in `~/workspace/m100-logs/` (drivers copied from
`~/workspace/m99-logs/`, `L=` updated in ALL four, diff-verified
to differ only in `L=`):

- `run-battery.sh`, `run-regressions.sh`, `run-raw.sh`,
  `run-gate3.sh` (suite drivers)
- `gate1-cdp-location.log`,
  `gate1-puppeteer-location-bidi.log`,
  `gate1-cdp-hash-navigation.log`,
  `gate1-puppeteer-hash-navigation-bidi.log`,
  `gate1-cdp-react-mount.log` (+ `-r1`, `-r2` pre-fix runs),
  `gate1-puppeteer-react-mount-bidi.log`
- `diag-mount.log`, `diag-mount2.log`, `diag-mount3.log`,
  `diag-mount.mjs`, `diag-mount2.mjs`, `diag-mount3.mjs`,
  `diag-fiber.mjs` (mount-gate diagnosis; the pageerror
  diagnosis ran as `diag-pageerror.mjs`, deleted after the
  run — its output is summarized in §0 Amendment 2)
- `battery.log`, `battery-progress.txt`, `battery-*.log`
  (Gate 2; see §2)
- `regressions.log`, `raw.log`, `gate3.log`, probe logs
  (Gate 3; see §2)

## §6. (placeholder — parent §7 follows)

## §7. Parent verification (parent only)

### 7.1 What the parent checked independently

- **Own live probe — the Location surface.**
  `m100-logs-v/parent-location-verify.mjs` (CDP, debug binary,
  fixture URL `/some/path?x=1#frag`): `href` carries `#frag`,
  `hash` is `#frag`, `pathname` `/some/path`, `search` `?x=1`,
  `protocol` `http:`, `host` `127.0.0.1:36241`, `hostname`
  `127.0.0.1`, `port` `36241`, `origin`
  `http://127.0.0.1:36241` — all nine getters correct.
  `document.location === window.location` is `true`.
  `new URL(href).hash` is `#frag`; the M99 throw site
  `window.location.hash.substring(1)` now returns `"frag"`.
  `pushState` to `/other?q=2#pushed` updates `hash`/`pathname`/
  `href` live. The parent also independently observed the §4
  follow-up: `new URL(href).href` returns WITHOUT the fragment
  — `URL.href`/`toString` still serialize via `to_display()`.
- **Mount gate re-run by the parent.** Both mount scripts run
  from the client dirs on the final binary: CDP `ALL OK`
  (`todoapp present`, `lanes clear + child mounted`, `zero
  driver-visible errors`) and BiDi `ALL OK` (same). The M95 H1 /
  M99 stall is closed — confirmed by the parent's own run, not
  by trusting the builder's log.
- **New engine tests re-run by the parent.**
  `cargo test -p veyra-engine-api --test location
  --test input_accessors --test attach_event`: 5/5, 2/2, 2/2.
  `cargo test -p veyra-core url`: 5/5, including
  `fragment_parse_and_href`.
- **Gates tallied from the builder's saved logs.** Battery
  (run 3, fixed tree): default 1439/0, realtext 1459/0,
  no-default 1439/0, stub 52/0, true-nodefault 73/47, fuzz
  2000/2000 (slowest 14,349 µs), M11 ✓✓ — exactly M99 + 12
  in each js phase (the 12 new engine tests), nothing else
  moved. TND failure-set diff vs M99 verified by the parent
  (failure-name sets, 47 vs 47, diff EMPTY). Cross-check
  4462/47 verified by arithmetic from the tallied phases
  (1439+1459+1439+52+73 = 4462). Regressions 101/102, only
  `playwright-wikipedia.mjs` (the known flake; proof log
  read: `{"ok":true,"ms":9412,"bodyChars":146726}` — inside
  the M82–M99 proof band). Raw 9/9, Gate 3 23/23, probes
  11/11 both drivers. Drivers: all four differ from m99 by
  exactly 2 lines (the `L=` lines).
- **Code reads for the three amendments.** `input.type` /
  `input.defaultValue` are real accessors with setters
  (bindings.rs:2483/:2528; the `type` setter writes the
  attribute, :2457). `attachEvent`/`detachEvent`
  (bindings.rs:1573,1616) are a REAL registration: `on`
  prefix required, function listener required, stored in
  `HostState::listeners` exactly like `addEventListener`
  (bubble phase), boolean return — not a stub.
  `apply_fragment_only` (lib.rs) compares the fragment-free
  display forms, then updates tab URL + current history
  entry + live runtime `document_url` in place. `to_href()`
  is used only at the document-URL minting sites (form.rs
  resolve_href); the navigate path re-attaches the requested
  fragment with `format!("{final_url}#{fragment}")`.
- **The hash-gate correction's premise, verified against
  the bundle.** The string `hashchange` occurs exactly ONCE
  in `app.bundle.js`, inside React DOM's event-priority
  table (`case"hashchange":case"popstate":...return 2`) —
  there is no `hashchange` listener in the app's Router
  code, and `popstate` occurs 3 times. The builder's claim
  stands: the Router subscribes only to `popstate`, so a
  plain-anchor click cannot update this app in any browser
  (hashchange fires, nobody listens), and raw `pushState`
  correctly fires no event. The gate drives the Router's own
  push semantics (pushState + synthetic `popstate`) plus the
  spec-negative assertion — the right gate for the actual
  mechanism.

### 7.2 Adjudication of the three amendments (all accepted)

All three follow the M98 F1/F2 precedent: the gate found a
pre-existing gap the plan did not know about, the fix is
minimal and real, and it is bundled rather than renegotiated.

- **Amendment 1 — `input.type`/`input.defaultValue`
  setters.** Gate-found: React's strict-mode render assigns
  both and the getter-only accessors threw, recovering to an
  empty root. Without this fix the milestone's own success
  criterion (the mount) cannot pass. The setters reflect the
  content attribute with the documented semantics
  (lowercased type, unknown → `text` on read, value cleared
  for `file`, sanitized for `number`; `defaultValue`
  reflects the `value` attribute, live value untouched).
  `defaultChecked` correctly left out (Tier 2).
- **Amendment 2 — `attachEvent`/`detachEvent`.** Gate-found:
  after Amendment 1 the app mounted but the mount gate
  failed on one deterministic page error — React 19's
  input-value tracking falls back to the IE path when
  `"oninput" in document` is false, and calls
  `attachEvent("onpropertychange", ...)` on every focusin
  into the autoFocused input. The method did not exist. The
  implementation is a genuine registration (see §7.1), and
  the proper fix — the GlobalEventHandlers family so React
  takes the modern path — is recorded in §4 as its own
  milestone. The value tracking itself stays inert (no
  `propertychange` events are dispatched), recorded honestly.
- **Amendment 3 — fragment-only clicks queue for the drain
  (+ test update).** The old test
  (`anchor_click_edge_cases_queue_nothing`) pinned behavior
  the milestone intentionally changed: the handler cannot do
  the in-place update itself (tab URL and history entry live
  in the engine, not the runtime), so the action MUST reach
  the drain. The test is updated, not weakened: the
  fragment-only case is split into its own test asserting
  exactly one queued action, `target=_blank` and `mailto:`
  still queue nothing, and the in-place outcome (no refetch,
  no new entry) is proven at engine level by
  `location_anchor_clicks`. Battery run 1 caught it; run 3
  is green.

### 7.3 Correction on the record — the parent's plan arithmetic was wrong

The plan (§2) said the suite grows 96 → 98. It grows 96 →
**102**: three gate groups (location, hash-navigation,
mount) × two drivers = **6** new scripts, not 2. The builder
counted correctly; the parent's plan miscounted. The
regression tally 101/102 is green on the correct
denominator (only the Wikipedia flake failed).

### 7.4 Known deviations (accepted, recorded — not blockers)

- Fragment-only anchor clicks update the CURRENT history
  entry instead of pushing a new one (browsers push) —
  documented in `apply_fragment_only` and §4. Follow-up:
  push an entry per spec.
- `URL.href`/`toString` omit the fragment (WHATWG includes
  it) — parent-observed live (§7.1). Follow-up: decide
  whether `URL` serializes via `to_href()`.
- A redirect `Location` WITH a fragment does not reach the
  document URL (needs `final_fragment` from the HTTP
  client); the engine re-attaches the REQUESTED fragment,
  which is the fetch-spec behaviour for fragment-free
  redirects. Follow-up.
- `hashchange` is not dispatched; `PopStateEvent` has no JS
  constructor (the gate dispatches a plain `Event`); the
  GlobalEventHandlers family is missing (Amendment 2's
  proper fix). All recorded in §4.

### 7.5 Verdict: M100 DONE

The M99 stall is closed by a real fix, proven by the
parent's own runs: the bundle mounts on both drivers with
lanes clear and zero driver-visible errors, the Location
surface is complete and correct, and the fragment survives
load navigation, pushState/replaceState, and traversal.
Phase 5's React-mounting milestone is met — a standard
React app with hash routing now runs in Veyra.
