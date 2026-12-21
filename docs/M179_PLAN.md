# M179 Plan — iframe Tier 1 same-origin (chain item 23a)

El picked 23a on 2026-12-09 12:27 WIB ("Gas 23a iframe Tier 1 dulu"),
splitting item 23: 23a iframe, 23b shadow DOM later. document.write
Tier 2 stays parked.

## §1 Audit basis (parent, 2026-12-09, repo @ e3520dc)

- iframe is parsed raw-text only (`veyra-html/src/tokenizer.rs:43`,
  `tree_builder.rs:1940`); `HTMLIFrameElement` is a name mapping only
  (`veyra-js/src/bindings.rs:2867`); no `src` IDL, no
  `contentWindow`/`contentDocument`, no `srcdoc`, no nested browsing
  context. Matrix: VERIFIED "Parsed only" (gates
  `playwright-iframe-nocontext.mjs` 3/3 + puppeteer equivalent — these
  pin the ABSENCE and must be updated to assert presence).
- Layout treats iframe as a replaced inline box
  (`veyra-layout/src/inline.rs:715`) — Tier 1 keeps that box; painting
  the child document inside it is OUT (see §3).
- Per-tab JS state lives in `TabJs` (engine-api lib.rs:179): main
  runtime + sandbox runtimes (M111) + worker runtimes (M120), all
  sharing `SharedDocState`. A child frame needs its OWN document state
  (own DOM, own URL) — the sandbox/worker shape is the precedent for
  "extra runtime per tab", but frames must NOT share the parent
  document.
- BiDi `browsingContext.getTree` hardcodes `"children": []`
  (dispatch.rs:925). Research 2026-12-09: BiDi Info is recursive,
  `parent` only at root, `contextCreated` replayed recursively, all
  commands already addressed by context id — zero new BiDi methods.
- CDP `Page.getFrameTree` hardcodes `"childFrames": []`
  (server.rs:3357); no `Page.frameAttached`/`frameDetached` emission.
  Research: getFrameTree alone does not make `frameLocator` live —
  Playwright needs `Runtime.executionContextCreated` per frame + node→
  frame mapping. That is the expensive half; scope it honestly (§2).

## §2 Scope IN

1. **Nested browsing context, same-origin Tier 1**: an `<iframe>` with
   `src` (same-origin http(s) or relative), `srcdoc`, or no src
   (`about:blank`) loads a child document: own DOM, own JS runtime/
   window, own URL/history entry minimal (no session-history traversal
   into frames). `srcdoc` wins over `src`. Scripts in the child run.
   Load event fires on the iframe element after child load.
2. **IDL**: `HTMLIFrameElement.src` get/set (reflect attribute; setting
   navigates the child), `srcdoc` get/set, `contentWindow`,
   `contentDocument` (same-origin only; cross-origin → `null` for
   contentDocument, contentWindow still an object per spec — minimal
   WindowProxy shape, adjudicate in eval §6), `name` reflect.
   `window.frames`/`window.length` minimal if trivial; adjudicate.
3. **Cross-origin**: child document loads (scripts run) but parent
   access is blocked (`contentDocument === null`); NO postMessage in
   Tier 1 (23c). Opaque-origin rules beyond that are out.
4. **Removal**: removing the iframe from the DOM discards the child
   context (runtime dropped, BiDi contextDestroyed / CDP frameDetached
   emitted). Re-insertion creates a fresh context.
5. **BiDi**: getTree children populated recursively; `contextCreated`/
   `contextDestroyed` for child contexts; commands addressed to the
   child context id work (evaluate, navigate, locateNodes at minimum —
   whatever falls out of context-id addressing; pin what works in the
   gate, record what does not in eval §6).
6. **CDP**: `Page.getFrameTree` childFrames populated;
   `Page.frameAttached`/`frameNavigated`/`frameDetached` emitted;
   `Runtime.executionContextCreated` for the child frame so Playwright
   `page.frames()` sees it. Full `frameLocator` interaction (click/fill
   inside frame) only if it falls out; otherwise record as follow-up,
   do not fake it.
7. **Matrix**: iframe row updated in BOTH md + JSON (no longer "Parsed
   only"); the two nocontext gates updated to assert presence.
8. **Gate** (twin scripts, loopback fixture): src same-origin load +
   contentDocument read + child script ran; srcdoc; about:blank;
   contentWindow identity/evaluate into child; cross-origin
   contentDocument null; load event; src setter navigates; removal
   discards (getTree/frames shrink); BiDi getTree children; CDP
   getFrameTree childFrames + page.frames() length. Negctl vs M178
   binary (`~/workspace/m178-logs-v/veyra-debug-m178`): discriminating
   fail, nondiscriminating pass.

## §3 Scope OUT

- Painting/compositing the child document into the iframe box (layout
  box stays replaced-inline; screenshot of frame content not claimed).
- postMessage, cross-origin WindowProxy full surface (23c).
- sandbox attribute, allow/permissions policy, referrerpolicy.
- Nested iframes deeper than one level IF the architecture makes depth
  expensive — adjudicate in eval §6; recursion is preferred if free.
- Session history traversal into frames, bfcache (item 24), shadow DOM
  (23b), document.write Tier 2.
- Frame-scoped input (click/fill inside frame via driver) unless free.

## §4 Verification

Standard 11-phase driver in `~/workspace/m179-logs/`: build (touch-
forced sha reproduce), gate, negctl, gates-prev, battery, regressions,
raw, Gate 3, jscompat, lib, tally. Builder fills eval §§3–6, leaves §7
to parent, updates Dashboard ACS live (milestone row + gap 23a), never
commits, never creates `builder-tally-verified`. Disk lesson: clean
`target/debug/deps` orphans keep-2-newest if quota hits, trust df.
