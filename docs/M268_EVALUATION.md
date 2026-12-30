# M268 Evaluation — Small-fix batch + hash-filter

## 1. Audit (each item probed at HEAD 64923ae before fixing)

1. **React hash-filter**: anchors are plain `<a href="#/active">`;
   React Router hash history listens to `popstate` only.
   Fragment navigation fired only `hashchange` — no popstate —
   so location updated but the app never re-rendered
   (filter 100 vs 0). Second layer: script `element.click()`
   dispatched a plain `Event` (`button`/`metaKey` undefined),
   and queued page tasks (MessageChannel scheduler work) only
   ran on the 10 ms idle tick, so an evaluate right after a
   click read pre-update DOM.
2. **Pointer capture**: absent entirely.
3. **getHTML/setHTMLUnsafe**: absent.
4. **Selection/Range**: core correct (setBaseAndExtent,
   collapse, extend, selectAllChildren, deleteFromDocument,
   containsNode, surround/insert/clone/compare, rects);
   `Selection.modify` missing.
5. **Blob/FileReader**: Blob/File/slice/text/arrayBuffer and
   readAsText/DataURL/ArrayBuffer/abort correct; FileReader
   events were plain Events and `progress` never fired.
6. **IntersectionObserver**: correct (callback, ratio,
   rootMargin/thresholds, rootBounds, takeRecords) — dropped
   with evidence, no change.
7. **cookieStore / CompressionStream**: both absent.

## 2. Fixes (class, not fixture)

- Fragment navigation (`apply_fragment_only`) fires
  `popstate` before `hashchange`, spec order.
- Fresh dispatched events carry their spec interface
  prototype (`wrap_event` by type: click/mouse → MouseEvent
  button 0 modifiers false, pointer → PointerEvent, keyboard,
  input, focus, hashchange → HashChangeEvent, popstate,
  touch, wheel).
- Automation actor ticks JS before each command so queued
  page tasks run before the next CDP/BiDi command.
- Pointer capture: set/release/has + got/lost events,
  NotFoundError on unheld release, engine retargeting for
  pointer + compat mouse events, implicit release after
  pointerup/pointercancel.
- `getHTML()` (light-DOM serialization tier) +
  `setHTMLUnsafe()` (innerHTML fragment parse + mutation
  record).
- `Selection.modify` character/word/line/paragraph/
  documentboundary over document text, move + extend.
- FileReader events are ProgressEvents; `progress` fires
  loaded=total=size between loadstart and load.
- `cookieStore` get/getAll/set/delete over the context
  cookie jar hook (same backing as document.cookie).
- `CompressionStream`/`DecompressionStream`
  gzip/deflate/deflate-raw via flate2 (already locked),
  buffered transform, TypeError on unknown format.

## 3. Gate

Twins `playwright-m268-smallfix.mjs` +
`puppeteer-m268-smallfix-bidi.mjs`, 8 checks: hash popstate
order, MouseEvent click, pointer capture, getHTML roundtrip,
Selection.modify, FileReader progress sequence, cookieStore
roundtrip, compression roundtrip + bad format.
**8/8 both paths; negctl M267 (985d931c) 0/8.**
React bench (release, final binary): clean, no
filter/clear errors; mount ~298 ms, add100 ~2.94 s,
toggleAll ~75 ms, filter ~155 ms, clearCompleted
~10.5 ms (medians of 5; earlier run filter ~127 ms).

## 4. Full chain

Logs `~/workspace/m268-logs/`. Gate twins 8/8 both paths
(rerun on final binary), negctl M267 0/8. Prior gates
M242-M267 green except M251/M253 first pass (below),
both rerun green. Battery default **2190/0**, realtext
**2212/0**, nodefault **2189/1** (m12 timing probe flake;
isolated rerun green — effective 2190/0), stub **89/0**,
TND **104/47** exit 101 expected; failed set = canonical
47 except one pre-M268 rename (`tab_traverses_focus` vs
canonical `tab_dispatches_keydown_only`). Fuzz 2000/0,
M11 style+geometry green. Regressions **471/482** first
pass, 11 fails all diagnosed (below) and rerun green —
effective **482/482**. Raw **17/17**, Gate3 **23/23**,
jscompat **149+149+6**. Known-fast median **32.5 ms**
(final; pin 50, negctl 32.1). Binaries: debug
`7205f517`, release `01d0dbd8`.

Diagnosed first-pass fails, all fixed at class or pin:
battery default first run 2173/17 — HashChange/PopState
payload shadowed by spec-proto accessors (dispatch now
sets `__oldURL/__newURL/__state`), `new Event('click')`
must stay plain Event (constructor path split), fragment
popstate pins in `fragment_push.rs` corrected 0→1, and
`m47_phase4` root leak: CompressionStream ctor closure
captured its proto JsObject (untraced cycle to HostState);
proto now via refs. Regressions: M251 `:defined` style
stale after define (define now bumps style generation —
real bug exposed by tick-before-command), M253 pin
CompressionStream undefined→function, selectionchange
count 1→2 (queued event now delivered before next
command, as in Chrome), cdp-element late img completes
once tasks run, fragment/hashchange popstate counts
updated both paths.

## 5. Honest remainders

- getHTML serializable shadow-root serialization absent.
- cookieStore: domain/path/expires/sameSite report defaults,
  no `change` events; only name/value authoritative.
- Compression buffers all chunks, one output chunk at flush.
- Selection.modify line/paragraph = text-node boundaries,
  no layout line breaking.
- Pointer capture: single mouse pointerId 1 retargeting;
  setPointerCapture does not validate an active pointer.
- `Response(stream)` body still rejected (pre-existing).

## 6. Incidents

Chain killed once by builder to fix battery-default
17 fails (diagnosed §4), restarted clean. VM restart
killed regressions at 452/482; resumed via exit markers
(skip-done), no phase rerun. A `pgrep -f` self-match
hung one wait loop (killed, no work lost).

## 7. Parent verification (2026-12-30)

Parent rebuilt debug, sha 7205f517 identical to builder, reran
CDP gate personally: 8/8. Chain accepted. Verdict: DONE.
