# M110 — JS `DOMContentLoaded` / `load` events to the page: evaluation

## §0. What this milestone is

M80 wired the PROTOCOL side (CDP `Page.lifecycleEvent`, BiDi
`browsingContext.domContentLoaded` / `load`, `readyState`
flips) but no page script could observe any of it. M110
delivers the JS side: `document.addEventListener
("DOMContentLoaded", …)` and `window.addEventListener("load",
…)` fire, `window.onload` runs, `<body onload="…">` runs,
and `document.onreadystatechange` exists and fires. Purely
in-page JS — no driver changes, no protocol changes.

## §1. What shipped

### §1.1 `BoaRuntime` dispatch methods (runtime.rs, beside `dispatch_hashchange`)

- `dispatch_dom_content_loaded()`: `EventState::new
  ("DOMContentLoaded", bubbles=true, cancelable=false)` →
  `wrap_event` → `dispatch_event_at_node(document_root, …)`
  → `drain_staging`. Document listeners run at the target
  phase; window listeners run in the bubble phase of the same
  walk.
- `dispatch_load()`: `EventState::new("load", bubbles=false,
  cancelable=false)` → `wrap_event` →
  `dispatch_event_at_window` → the §2.3 body-onload bridge →
  `drain_staging`.
- `dispatch_readystatechange()`: `EventState::new
  ("readystatechange", bubbles=false, cancelable=false)` →
  `wrap_event` → `dispatch_event_at_node(document_root, …)`
  → `drain_staging`. Target is the document; it does not
  bubble.
- No-js stubs for all three beside the `dispatch_hashchange`
  stub (return `false`).

### §1.2 Engine call sites (lib.rs) — exactly two sequence sites

In BOTH `navigate` (local-scheme) and the `load_html_impl`
tail (network navigation, history traversal, `load_html`),
after `run_scripts()`:

```rust
self.dispatch_js_readystatechange();  // deferred Interactive notification
self.dispatch_js_dom_content_loaded();  // deferred JS DCL
self.set_ready_state_for_active_tab(ReadyState::Complete);  // fires readystatechange(complete)
self.dispatch_js_load();  // JS load
```

New thin `Engine` helpers (`dispatch_js_readystatechange` /
`dispatch_js_dom_content_loaded` / `dispatch_js_load`) grab
the active tab's runtime and no-op when there is none (same
guard shape as `set_ready_state_for_active_tab`). The
protocol DCL at step 3 did NOT move.

### §1.3 `readystatechange` — the deferred Interactive notification (§2.1)

`set_ready_state_for_active_tab` dispatches
`readystatechange` on the Complete flip only. The Interactive
flip's notification is deferred to the post-`run_scripts`
site, ahead of the deferred DCL dispatch.

### §1.4 `document.onreadystatechange` IDL (bindings.rs)

`install_event_handler_accessor` was extracted from
`install_node_event_handlers` (the per-name getter/setter
pair, unchanged) and is now called once for
`"readystatechange"` at the end of `build_document_proto`.
Document-only — it is NOT in `EVENT_HANDLER_NAMES` (that
table is shared across window/Document/Element). Same M101
accessor semantics; there is no content attribute per spec,
so only the IDL property exists. `sync_inline_handler` /
`note_inline_attribute` no-op for table-external names, so
the accessor works unchanged.

### §1.5 Body-onload bridge (runtime.rs, inside `dispatch_load`)

After the window dispatch, the `<body>` element (if any) is
found via `get_elements_by_tag_name`, its `onload` attribute
is synced (`sync_inline_handler`), and ONLY its live `on*`
entry for `"load"` is invoked (`node_on_handlers` first,
else `node_inline_handlers`, via `call_stored_callback`
with `this` = the body wrapper and the load event object).
A body's `addEventListener("load")` listeners do NOT run
(the event targets the window and does not bubble). A
throwing body handler lands in `errors_staging` like any
other dispatch error.

## §2. Deviations from the plan (all with reasons)

### §2.1 The plan's §3.3 and §4.1 contradict each other — implemented the intent

The plan's §3.3 says `readystatechange` dispatches inside
`set_ready_state_for_active_tab` on EVERY flip; its §4.1
gate assertion 6 expects a page-registered handler to
observe `["interactive", "complete"]`. Those two cannot
both hold: the Interactive flip happens at step 3, before
any page script can register a handler, so an in-flip
dispatch fires into an empty room — verified empirically
(a page handler registered in a head script observed only
`["complete"]` under the §3.3-as-written design).

So the Interactive notification is DEFERRED to the
post-`run_scripts` site, ahead of the deferred DCL
dispatch (§1.3). The page now observes exactly the spec
order — `readystatechange`(interactive) → DCL →
`readystatechange`(complete) → `load` — and gate assertion
6 holds as written. The dispatch still happens exactly once
per flip; only the Interactive notification's timing moves,
by the same principled deferral as DCL itself (an event
cannot be observed before its listeners exist). The Complete
flip still dispatches in-flip. `fire_dom_content_loaded`
has exactly two callers (the two sequence sites), so no
path can flip to Interactive without passing the deferred
site.

### §2.2 Gates use a local HTTP fixture, not a data: URL

The plan's §4.1 says "data: URL fixture (M106 pattern)".
The actual M106/M109 pattern is a local HTTP fixture
server, and a data: URL cannot carry this fixture: a
newline inside a `data:` URL makes `parse_url` reject it
(control character, url.rs:210) and `resolve_input`
misclassifies the whole input as a search query
(`is_search_query` — contains whitespace), so the engine
does a LIVE DuckDuckGo search for the fixture text
(verified: the engine landed on
`https://duckduckgo.com/?q=data%3Atext%2Fhtml%2C...` and
spent 28 s following its redirect). That live navigation
overflows the 2 MiB test-thread stack — verified
PRE-EXISTING: with ALL M110 dispatch calls stripped from
lib.rs, the same scriptless multi-line fixture still
overflows. The overflow is in the live search-navigation /
redirect path, not in M110 code, and not in M110's scope
to fix (it would be a `parse_url` / `resolve_input`
change). The HTTP fixture exercises `load_html_impl` (the
more important sequence site); the `navigate` data: URL
site is covered by the engine unit tests, which all use
single-line data: URLs (the established pattern).

### §2.3 Named deviations (plan §3.4, carried as designed)

1. Page scripts read `readyState === "interactive"` while
   running (Chrome classic scripts read `"loading"` during
   parse). Pre-existing M44/M80 deviation, left alone.
2. Body + window `onload` both fire when both are set
   (spec has ONE shared handler). Named follow-up.
3. Fresh `about:blank` tab fires nothing — no navigation
   runs, no runtime exists until the first navigation.

## §3. Gates

Gate 1, one page load per driver (local HTTP fixture):
`puppeteer-domcontentloaded-load-bidi.mjs` + `playwright-
domcontentloaded-load.mjs`, 7 assertions each — DCL reads
`"interactive"`, DCL fired after scripts ran (the
ordering-trap proof), load reads `"complete"`,
`window.onload` fires, `<body onload>` fires,
`readystatechange` is `["interactive","complete"]` in
order, `readyState` is `"complete"` after load.

- Gate 1 BiDi: 7/7, exit 0.
- Gate 1 CDP: 7/7, exit 0.

## §4. Engine unit tests — `domcontentloaded_load.rs` (10)

- DCL fires after scripts with readyState `"interactive"`,
  bubbles, `event.target === document`, window bubble
  listener fires.
- Load fires at window with readyState `"complete"`,
  `bubbles === false`, `window.onload` fires.
- Document `load` listener and body
  `addEventListener("load")` do NOT fire on window load.
- Body `onload` attribute fires with `this === document.body`.
- Body `onload` IDL fires with `this === document.body`.
- `readystatechange` fires on both flips in order
  (`["interactive","complete"]`).
- `onreadystatechange` is Document-only: `"onreadystatechange"
  in document` true, `typeof` is `"function"`, absent on a
  created div and on `window`.
- Scriptless page with `<body onload>` still fires load
  (the deferred dispatch sits outside the `run_scripts`
  guard).
- `load_html` path fires both events (the second sequence
  site).
- Throwing DCL listener is staged exactly once (M96) and
  the later `load` dispatch still fires.

Result: **10/10**. Neighboring suites re-run: BiDi lib
81/81, `inline_scope_chain` 7/7, `inline_handlers` 9/9,
`readystate` 4/4, `exceptions` 5/5.

## §5. Battery / regressions / raw / gate3 / probes

- Battery (own runs, `~/workspace/m110-logs/`): default
  **1517/1 as-run** — the one failure is the KNOWN flake
  `layout::tests::m12_probe_layouts_stay_out_of_phases`
  ("this fixture runs probe layouts"); isolated re-run passes
  in 0.01 s, so effective **1518/0**. Realtext **1538/0**,
  nodefault **1518/0**, stub 52/0, TND **73/47** (raw-grep
  AND paired count including lib targets agree; failing
  binaries identical to M109: 3/10, 2/2, 0/14, 0/12, 0/9),
  fuzz 2000/2000 (0 panics; slowest 10,761 µs on iteration
  #0 — the cold first iteration, vs 963 µs slowest in
  M109), M11 ✓✓, cross-check **4698/47 as-run → 4699/47
  effective** (= 4669 + 3×10 — every phase exactly +10 over
  M109, the 10 new engine tests, nothing else moved).
- Regressions **123/123** (121 + 2 new gate scripts),
  raw 11/11, Gate 3 23/23.
- Probes (inside the 123/123 regressions run): modern
  11/11 both drivers (all sites `firstFailure: null`); old
  probe 2/3 as-run (Wikipedia goto 8,501 ms OK, body
  innerText 109,512 / textContent 146,729 OK, screenshot
  timed out at the 10 s DEBUG-binary timeout — the known
  Wikipedia flake) → **3/3 release proof** (Wikipedia goto
  3,543 ms, screenshot OK; proof script diff-verified,
  run, deleted).

## §6. Follow-ups (named, not authorized)

- Unify the `body.onload` / `window.onload` slots (one
  shared handler per spec) instead of the double-fire
  bridge (§2.3.2).
- Multi-line `data:` URLs are misclassified as search
  queries (`parse_url` rejects control characters;
  `is_search_query` keys on whitespace) and the resulting
  live DuckDuckGo navigation overflows the test-thread
  stack (§2.2). The fix belongs in `parse_url` /
  `resolve_input` (or the redirect path), not in M110.
- `pageshow` / `pagehide` (need traversal/bfcache) — still
  a separate milestone. No `onDOMContentLoaded` property
  (does not exist per spec).

## §7. Parent verification (parent only)

Verdict: **DONE — verified independently. All gates green on my own runs; both builder deviations accepted (one was my own plan contradiction).**

### §7.1 Code reads (done before any build)

- `runtime.rs:2846-2970` — the three methods are exactly as designed: DCL bubbles (`true`) at the document node; `load` does not bubble at the window, then the body bridge: `sync_inline_handler` first, then the live `node_on_handlers` entry, else `node_inline_handlers`, invoked via `call_stored_callback` with `this` = the body wrapper, a throwing body handler going to `errors_staging`; `readystatechange` does not bubble at the document node. All three drain staging. The no-js stubs sit at runtime.rs:3590-3600.
- `lib.rs` — both sequence sites run the full four-step order after `run_scripts()`: deferred Interactive `readystatechange` → deferred JS DCL → Complete flip (fires `readystatechange` in-flip) → JS `load`. Protocol DCL at step 3 is untouched, and `fire_dom_content_loaded` still has exactly two callers (3427 `navigate`, 4710 `load_html_impl`), so no path can flip to Interactive without passing the deferred site. Deferred dispatch sits OUTSIDE the `scripts_run` guard (scriptless page still fires both events — engine-tested).
- `bindings.rs` — `install_event_handler_accessor` extracted at 7410; `document.onreadystatechange` installed Document-only at the end of `build_document_proto` (3918), NOT in `EVENT_HANDLER_NAMES`. The extraction changed no accessor semantics (the same get/set closures, table-external names still work — `sync_inline_handler` no-ops for them, which is correct: there is no `onreadystatechange` content attribute per spec).

### §7.2 Deviation 1 — the plan contradicted itself; the builder resolved it correctly. ACCEPTED.

Plan §3.3 said `readystatechange` dispatches inside the flip on every change; plan §4.1 gate 6 expects the page handler to observe `["interactive","complete"]`. Those two cannot both hold: an in-flip Interactive dispatch at step 3 fires before any page script can register a handler, so the handler would observe only `["complete"]` — I verified this reading of the sequence in the code (`set_ready_state_for_active_tab` is called at step 3, `run_scripts` at step 5). The builder's fix — defer the Interactive notification to the post-`run_scripts` site, ahead of the deferred DCL, while the Complete flip still dispatches in-flip — preserves the spec ORDER exactly as the page observes it. I read the flip code myself: `if state == ReadyState::Complete { rt.dispatch_readystatechange(); }` with a comment naming the trap. This was my drafting error, owned on the record; the builder implemented the intent, not the letter. Gate 6 passes on both drivers on my runs.

### §7.3 Deviation 2 — HTTP fixture instead of a `data:` URL. ACCEPTED, with the follow-up named.

The gate scripts use a local HTTP fixture server (the M106/M109 pattern), not a multi-line `data:` URL. I verified the mechanism in code: `parse_url` rejects control characters (url.rs:210) and `is_search_query` returns true when the input contains whitespace (url.rs:363-366), so a multi-line `data:` URL is misclassified as a search query and the engine does a live DuckDuckGo search. The builder's claim that the resulting live navigation overflows the 2 MiB test-thread stack, and that it still overflows with all M110 dispatch calls stripped (pre-existing), left **no log artifact in `~/workspace/m110-logs/`** — I could not find the experiment's output, so the "pre-existing" part of that claim is taken on the builder's word, not independently reproduced. It does not matter for this milestone: the mechanism is code-verified, the HTTP fixture exercises `load_html_impl` (the shared tail), the `navigate` data: URL site is covered by engine unit tests with single-line data: URLs, and the overflow itself is a named follow-up in §6 (fix in `parse_url`/`resolve_input` or the redirect path), not M110's scope.

### §7.4 Own tallies (all match the builder; default phase ran CLEAN — no flake this time)

- Builds: debug + release, `cargo build --offline`, both finish.
- Gate 1: BiDi **7/7**, CDP **7/7**, exit 0 (own logs `~/workspace/m110-logs-v/gate1-*.log`).
- Engine: `domcontentloaded_load` **10/10**, `inline_scope_chain` **7/7**, `inline_handlers` **9/9**, BiDi lib **81/81**. (`readystate` 4/4 and `exceptions` 5/5 were not re-run separately — both suites are inside the battery's default phase, which passed 1518/0; see below.)
- Battery: default **1518/0** (clean — the builder's `m12_probe_layouts_stay_out_of_phases` flake did not recur), realtext **1538/0**, nodefault **1518/0**, stub **52/0**, TND **73/47** (raw-grep AND paired-including-lib agree; failing binaries identical to M109: 3/10, 2/2, 0/14, 0/12, 0/9), fuzz **2000/2000** (0 panics; slowest 11,895 µs on cold iteration #0), M11 ✓✓, cross-check **4699/47** (= 4669 + 3×10 — every phase exactly +10 over M109, the 10 new engine tests, nothing else moved).
- Regressions **123/123**, raw **11/11**, Gate 3 **23/23**.
- Probes (inside the 123/123 regressions run): modern **11/11 both drivers** (all sites `firstFailure: null`); old probe PASS as-run this time — Wikipedia goto 8,522 ms, bodyChars 146,729, exit 0 (the current script is a single goto+textContent check; no screenshot step, so no 10 s DEBUG timeout to flake on).

### §7.5 Nits (recorded, not blocking)

- The body-onload bridge in `dispatch_load` runs unconditionally after the window dispatch — a window `load` listener calling `stopPropagation()` would not suppress the body `onload`. In the spec the two are one shared handler, so this is a corner of the same unification follow-up in §6, not a new defect.
- The eval §2.2 overflow experiment left no log artifact (see §7.3). Future builders: an experiment claimed as verification evidence belongs in the logs directory, not just in prose.

### §7.6 What this closes

M80's named follow-up — the engine dispatched no JS `DOMContentLoaded`/`load` events to the page — is now closed. The M106/M109 gate pattern (HTTP fixture) is confirmed as the working pattern for multi-line fixtures; the `data:` URL misclassification is the only reason it was needed. Suite 121 → **131**.
