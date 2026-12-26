# M248 Evaluation — Audit small-fix batch (queue #1)

Baseline M246 `b633ba9` + audit M247 `756d5fa`, gate READY.
Plan: `docs/M248_PLAN.md`. Logs: `~/workspace/m248-logs/`.

## 1. What was built

- `HTMLSelectElement.remove(index?)` on the select proto,
  overriding ChildNode.remove (the audit no-op root cause:
  the index argument was ignored). Omitted / negative /
  out-of-range is a spec no-op. Selectedness indices are
  adjusted so removing an earlier unselected option keeps
  `value` on the same option (gate caught `value === ""`
  before this adjustment).
- Legacy init family: `initEvent` (Event proto),
  `initUIEvent` (UIEvent), `initMouseEvent` (MouseEvent,
  full 15-arg shape incl. relatedTarget),
  `initCustomEvent`, `initKeyboardEvent`,
  `initCompositionEvent`. Re-initializes type/bubbles/
  cancelable + family fields; no-op while dispatching.
- `relList` live DOMTokenList on anchor (M241 mechanism),
  link, and area — area also gained the `HTMLAreaElement`
  constructor + `rel` reflection (tag was
  HTMLUnknownElement before).
- UIEventInit `view` retained: MouseEvent / KeyboardEvent /
  InputEvent / TouchEvent constructors now store `__view`;
  mouse-family classes in event_ctors (Pointer/Wheel/Drag)
  too (condition was UI-parent only).
- `document.charset` legacy alias of characterSet.
- `createCDATASection` (NotSupportedError in HTML
  documents, InvalidCharacterError on `]]>`) and
  `createProcessingInstruction` (validated target,
  InvalidCharacterError on `?>`).
- `caretPositionFromPoint` + `CaretPosition` interface
  (illegal ctor via registry; offsetNode = hit element,
  offset 0, getClientRect collapsed at the point — same
  no-text-position remainder as caretRangeFromPoint).
- `Storage` and `TreeWalker` constructors via the M242
  registry (illegal). Storage: one shared parent proto both
  per-kind protos chain to, so both instances are
  `instanceof Storage`; methods stay per-kind.
- Remaining `on*` handlers from the audit list:
  search, orientationchange, open, loadend,
  pointerrawupdate, compositionstart/update/end — in the
  shared EVENT_HANDLER_NAMES table (window/document/element).
- Window `scrollTo`/`scrollBy` now flush layout first
  (M241 element flush): the audit scrollTo-after-dynamic-
  spacer finding isolated to exactly this — root cause
  small, fixed; gate check 7 pins 500/600/0.

## 2. outerText setter — audit probe correction

The M246 audit called the outerText setter a no-op. It is
not: the negctl M246 binary passes the spec shape (parent
innerHTML becomes `x<br>y`, node detached). The audit probe
read the detached node's own innerHTML, which spec leaves
unchanged. No engine change needed; gate check 3 pins the
spec shape. Recorded as a probe correction, like
classList.supports in the audit itself.

## 3. Gate

`playwright-m248-audit-fixes.mjs` (CDP) +
`puppeteer-m248-audit-fixes-bidi.mjs` (BiDi), 8 checks:
select.remove+relList, legacy init, outerText+view,
charset/CDATA/PI/caretPosition, Storage/TreeWalker,
on* remainder, scrollTo spacer, old surface.
Result: 8/8 both. Negctl M246 binary (`3791e243`): 1/8
(old surface only) — majority fail as required.

## 4. Suites

Battery default 2166/0, realtext 2188/0, nodefault
2166/0, stub 89/0, TND 104/47 exit 101 (canonical set),
fuzz 2000/0, M11 style+geometry ok. Binary shas stable
pre/post battery: debug f6046aa7, release 5feee392.
Gates on final binary: M248 CDP 8/8 + BiDi 8/8; M242,
M243, M244, M246 CDP+BiDi and M245 raw all exit 0.
Negctl M246 re-run by resume builder: 1/8.
Regressions 442/444 as-run (both failures modern-probe
external timeouts, CDP + BiDi), raw 17/17, Gate3 23/23,
jscompat 149+149+6. Known-fast median 26.0 ms in the
regression first-use run, pin 50 ms unmoved.

## 5. Audit round 1 re-run

Round 1 probe re-run on final binary f6046aa7
(~/workspace/m248-logs/audit-results.json): **905 ok /
280 absent / 18 wrong of 1,203 = 75.2%**, vs audit M246
893/291/19 (74.2%). Transitions: 11 absent->ok
(TreeWalker, charset, createCDATASection,
createProcessingInstruction, caretPositionFromPoint,
onsearch/onorientationchange/onopen/onloadend/
onpointerrawupdate, Storage ctor), 1 wrong->ok
(select add/remove), zero ok->anything. Fixes not in
round 1's check list (init* family, relList, view,
scroll flush) are pinned by the gate instead.

## 6. Honest remainders

- caretPositionFromPoint offset is element-start (0), no
  text-position mapping (same as caretRangeFromPoint).
- initKeyboardEvent legacy modifiersList shape only;
  charCode/keyCode not set by it (spec legacy shape).
- Storage methods remain per-kind protos under the shared
  Storage proto; `Object.getPrototypeOf(localStorage)`
  is not `Storage.prototype` itself.
- select.remove() no-arg is a no-op per spec, so a select
  cannot detach itself via remove() (Chrome parity).

## 7. Parent verdict

(Parent fills this in.)
DONE, parent-verified 2026-12-26. Parent recount matches:
battery 2166/2188/2166/89, TND 104/47, audit round 1
905/280/18 of 1203 from raw audit-results.json, tree
binary debug f6046aa7. Parent re-ran both M248 gates
CDP 8/8 BiDi 8/8; negctl M246 1/8. Parent first-use
median 25.6 ms ok:true pin unmoved. Regressions 442/444
as-run, both modern-probe external timeouts; raw 17/17,
Gate3 23/23, jscompat 149+149+6. outerText probe
correction accepted. Remainders in §6 accepted.
