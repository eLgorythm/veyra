# M263 Evaluation — Fullscreen

## 1. Scope delivered

Plan `docs/M263_PLAN.md`, on the M262 top-layer substrate.
Headless-honest: no OS window exists, so a fullscreen element
fills the viewport in the top layer.

- `Element.requestFullscreen()` / `document.exitFullscreen()`
  return promises; `document.fullscreenElement` /
  `document.fullscreenEnabled` (true).
- Fullscreen state on the DOM node (`fullscreen_top_seq`),
  sharing the top-layer sequence with modal dialogs and
  popovers; UA style makes the element fixed, inset 0,
  full viewport; author `:fullscreen` rules apply (pseudo in
  selector parser + matching + style-sharing sensitivity).
- Stack semantics: requesting on a descendant pushes;
  `exitFullscreen` pops one level back to the ancestor;
  re-requesting the current element resolves as a no-op;
  exit with nothing fullscreen resolves.
- Requesting fullscreen hides auto popovers outside the
  fullscreen element (hide-popovers-until interaction).
- `fullscreenchange` / `fullscreenerror` are queued tasks
  (tick drain), bubbling to document; disconnected element
  rejects with TypeError and fires `fullscreenerror`.
- Esc exits fullscreen when it is the topmost top-layer
  element (popover/dialog ordering preserved).

## 2. Gate

Twins `playwright-m263-fullscreen.mjs` (CDP) /
`puppeteer-m263-fullscreen-bidi.mjs` (BiDi), 8 checks each:
defaults, request+fills-viewport, queued change event,
screenshot differs, Esc exit, disconnected reject+error,
popover-hide + stack pop, author `:fullscreen` style.
Both **8/8**. Negctl M262 binary (`848992bb`) **0/8**.
Prior gates M242–M262 all green in the same chain
(only negctl exits 1, as designed).

## 3. Battery

- default **2178/0** exit 0
- realtext 2198 ok + 1 timing flake
  (`microbenchmark_split_sane`, same class as M262);
  exact isolated rerun green → effective **2199/0**
- nodefault: first run died in the linker (bus error /
  disk quota, 0 tests ran); after cleanup rerun **2178/0**
- stub **89/0**; TND **104/47** exit 101 expected, failed
  set = canonical 47 with the known M227 rename
  (`tab_traverses_focus`)
- fuzz 2000/0; M11 style+geometry hashes unmoved
- binary shas stable pre/post battery and after rebuilds:
  debug `e8978148`, release `dac7050d`, release 69,148,632 B

## 4. Regressions

**472/472** (470 prior + 2 new gate scripts), raw 17/17,
Gate3 23/23, jscompat green (149/149), first-use
known-fast median **31.7 ms** vs unmoved 50 ms pin.

## 5. Incidents

Previous builder errored (DB lock); VM restart killed the
driver mid-regressions at 126/472 — resumed via exit
markers, no green script rerun. Nodefault linker death and
realtext timing flake handled above; one flake-rerun attempt
used a wrong crate name (`veyra-text`, exit 101, no tests)
before the correct `veyra-layout` rerun.

## 6. Honest remainders

No OS-level fullscreen (headless viewport fill only);
`requestFullscreen` options (navigationUI) ignored;
fullscreen in iframes / cross-origin delegation,
`fullscreenElement` shadow-DOM retargeting, and
`::backdrop` author styling for fullscreen not covered;
user-activation requirement not enforced (automation-first,
same stance as popover invokers).

## 7. Parent verification

(parent)

## 7. Parent verdict

Parent-verified 2026-12-29: gate CDP rerun 8/8 personally,
battery recount 2178/0, regressions 472/472, debug sha
e8978148 matches. DONE.
