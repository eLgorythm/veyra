# M248 Plan — Audit small-fix batch (queue #1, API_GAP_AUDIT_M246)

Gassed by El 2026-12-26 17:54 WIB. Gate READY. Baseline
M246 b633ba9 + audit M247 756d5fa (public 22bd9e1),
battery 2166/0, regressions 440/442 as-run, known-fast
26.1 ms parent. Audit round 1: 893/291/19 of 1203.

## Scope (all measured in the audit, no new design)

Fix wrong behavior found in M241-M246 surface:
- `select.remove(index)` actually removes (and remove()
  no-arg / out-of-range per spec).
- `initEvent` / `initMouseEvent` (and sibling legacy init*
  for event interfaces that exist) on createEvent products.
- `outerText` setter replaces node with text/br per spec.
- `a.relList` (and area/link relList) real DOMTokenList
  with supports() registry.
- MouseEvent `view` init retained; audit other UIEvent
  init fields the same way.

Cheap remainder from the same queue entry:
- `document.charset` (alias characterSet), 
  `createCDATASection`, `createProcessingInstruction`,
  `caretPositionFromPoint` (real hit test or null honest),
  `Storage` / `TreeWalker` constructors via registry with
  correct instanceof, remaining `on*` handler properties
  the audit lists.
- Isolate the audit's scrollTo-after-dynamic-spacer finding
  (scrollY=0; static tall correct): fix if root cause is
  small, else record with isolated evidence.

## Rules

- Honest values, absent over fake; registry for new ctors;
  known-fast under unmoved 50 ms pin, report median.
- Gate 8-check CDP + BiDi: each fix above + old surface.
  Negctl M246 binary majority fail. M242-M246 gates green.
- Full suites sequential, drivers copied, every L= updated
  first: battery x4 + TND 104/47 canonical, fuzz, M11,
  regressions, raw, Gate3, jscompat. Resume via exit
  markers, never rerun green, never two suites at once.
- Re-run audit round 1 probe after fixes and report the
  new count in evaluation (delta is the point).
- Evaluation §1-6, §7 parent. README/ROADMAP/COMPATIBILITY
  measured claims only. No commit/push/dashboard.
