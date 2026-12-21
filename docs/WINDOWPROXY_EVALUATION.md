# WindowProxy Evaluation (M217)
## 1. Scope
Kandidat E tier whitelist per M217_PLAN.
## 2. Baseline
M216 fc070f9, regresi 384, jscompat 149, matrix 221/136, gate READY.

## 3. Implementation (builder)
- New `crates/veyra-js/src/window_registry.rs`: pure-data cross-tab
  `WindowRegistry` (ungated, stub/TND-safe). Entries carry only
  name/url/effective-origin/closed/opener/context/tab — never a
  document root or another realm's runtime handle. Caps: 1024
  entries (oldest closed pruned), 1024 pending messages.
- `window.open` (bindings -> `frame_bindings::window_open`) mints the
  entry synchronously, queues the popup navigation with its window
  id, and returns a whitelist `WindowProxy` (Boa `JsProxy` in the
  accessing realm, cached per realm so identity holds). The engine
  binds the entry to the popup tab before navigating, so the popup's
  first scripts already read `window.opener` / `window.name`.
  Named targets reuse the live entry (context-scoped); `_self` /
  `_parent` / `_top` return the corresponding window; invalid URL
  and sandbox-without-`allow-popups` return `null` without queuing.
- Whitelist surface: `window`/`self`/`frames`/`parent`/`top`,
  `opener`, `closed`, `length` (0), `frameElement` (null),
  origin-gated `name` and `location.href` read, `location`
  set/`assign`/`replace`, `postMessage`, `close`, `focus`, `blur`.
  Everything else — including `document`, same-origin included —
  throws `SecurityError` (tier boundary; `w.document` is a separate
  tier because it touches context isolation, thesis angle 7).
- `noopener`/`noreferrer` (features string, anchor/form `rel`):
  popup still opens and the automation popup event still fires,
  but `window.open` returns `null`, the popup's `window.opener` is
  `null`, and no CDP `openerId` / BiDi `originalOpener` is recorded.
- Cross-tab `postMessage`: structured-clone payload, targetOrigin
  validation against the entry's effective origin, queued in the
  registry, drained by the target tab's top realm on tick;
  `MessageEvent` carries data/origin/source (source identity holds
  via the per-realm proxy cache)/ports.
- `close()` flips `closed` synchronously and queues an engine
  close request; `focus()` queues a switch-to-tab; `location`
  writes queue popup navigation. Engine drains requests at the end
  of `after_js_for_in_realm` and `tick_js`. A popup that never
  materializes (64-tab cap, opener gone, sandbox block) closes its
  entry, so the returned proxy reads `closed === true`.
- Global surface added: `window.opener` (get/set-null severs),
  `window.closed`, `window.close()` (top window, script-closable
  when an opener exists or history length <= 1), `window.focus()`,
  `window.blur()` (no-op), `window.name` synced with the registry.
- Navigation-queue dedup now keys on window id too: two
  `window.open` calls in one task no longer coalesce.

## 4. Gate (builder)
- `playwright-windowproxy.mjs` (CDP) + `puppeteer-windowproxy-bidi.mjs`
  (BiDi), 8 checks each: open returns proxy (closed/name/identity/
  focus/blur), named reuse, popup `opener`+`name`, opener->popup
  postMessage (data/origin/source===opener), popup->opener
  postMessage (source===stored proxy), noopener (null return,
  opener null), whitelist boundary (`document`/`alert` throw
  SecurityError, same-origin `location.href` read), `close()` flips
  `closed`.
- Builder: Playwright 8/8, Puppeteer BiDi 8/8; negctl (M216 binary)
  0/8 on both paths.
- Note: on BiDi, Puppeteer emits no `popup` event for a noopener
  window (no opener linkage); the BiDi gate finds it via
  `browser.pages()`.

## 5. Honest remainders (builder)
- `w.document` throws `SecurityError` even same-origin — deliberate
  tier boundary, separate milestone decision.
- Opener opened from an iframe resolves to the opener tab's top
  window, not the iframe window.
- Proxy `length` is always 0 and indexed child windows are
  `undefined`; cross-tab child-frame count is not modelled.
- Cross-tab transferred MessagePorts detach but do not materialize
  in the other tab (port state is per-tab).
- `window.close()` on the last tab is refused by the browser guard;
  the entry's `closed` flips back honestly.
- Bare runtime without a registry (no engine install) queues the
  navigation and returns `null`.

## 6. Builder verification numbers
- Gate: Playwright 8/8, Puppeteer BiDi 8/8; negctl M216 0/8 both.
- Battery: default 2092/0, realtext 2114/0, nodefault 2092/0
  (M216 2089/2111/2089 + 3 registry unit tests), stub 88/0,
  true-nodefault 104/47 with the failed set identical to the
  canonical 47, fuzz 2000 iterations 0 panics, M11 style +
  geometry hash tests pass (hashes unmoved).
- Regresi 386/386 (384 + 2 new gate scripts), raw 17/17,
  Gate3 23/23, jscompat 149 + 149 + 6, matrix 221/136 unchanged.
- Binaries: debug `ae1f547b...`, release `9171df98...`
  (debug sha restored after battery relink, byte-stable).
- VM restarted once mid-battery (nodefault); resumed per phase
  without re-running green phases.

## 7. Parent verdict
DONE parent-verified 2026-12-20: gate 8/8 both, negctl 0/8 both, battery 2092/2113+1 flake (timings_recorded_for_simple_page green isolated rerun)/2092, stub 88/0, TND identical, M11 unmoved, regresi 386/386, raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136. w.document SecurityError per scope.
