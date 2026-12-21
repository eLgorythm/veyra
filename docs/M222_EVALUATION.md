# M222 Evaluation — dialog showModal

Builder tally (parent verification pending, §7 parent):
- Gate dialog 8/8 Playwright CDP + 8/8 Puppeteer BiDi; negctl M221 0/8 both.
- Battery 2098/2120/2098 (+1 dialog unit test), stub 89/0,
  TND 104/47 exact canonical, fuzz 2000/0, M11 hashes unmoved.
- Regressions 394/396 (modern-probe x2 Wikipedia timeout, M220 remainder).
- Raw 17/17, Gate3 23/23, jscompat 149+149+6 (CDP context-destroyed
  flake at 70 on some runs, 149 green on rerun), matrix 221/136.
- Sha debug e3644d12, release 9125ad08.

Implemented: HTMLDialogElement show/showModal/close(returnValue),
open/returnValue, UA dialog[open] block/absolute, modal top-layer
paint + hit-test above z-index, ::backdrop (author background via
internal custom property tier 1, default rgba(0,0,0,0.1)), Esc
cancel->close, form method=dialog, focus into dialog (autofocus >
first focusable > dialog), InvalidStateError cases, close event,
abs auto-margin centering, modal vertical centering.

Honest remainders: close event synchronous (spec queues task);
no focus trap / inert background; ::backdrop only background,
via internal --veyra-backdrop custom property (inherits, settable);
removing open attribute fires no close event; :modal pseudo-class
not in selector engine; dialog in shadow DOM / iframe top layer
untested; getComputedStyle in same task after showModal may read
stale display until next entry point.

## §7 Parent verdict (2026-12-22)
DONE parent-verified. Sha debug e3644d12 matches builder; parent gate
8/8 CDP + 8/8 BiDi; parent battery default 2098/0. Builder tally accepted
after log check: 2098/2120/2098, negctl 0/8, TND 104/47 exact,
regressions 394/396 (modern-probe Wikipedia), raw 17/17, Gate3 23/23,
jscompat 149+149+6, matrix 221/136. Remainders: synchronous close event,
no focus trap/inert, ::backdrop background-only tier-1, :modal absent.
