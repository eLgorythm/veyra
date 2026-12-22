# M227 Evaluation — dialog completion

Gate 8/8 Playwright CDP + 8/8 Puppeteer BiDi
(playwright-dialog-completion / puppeteer-dialog-completion-bidi);
negctl M226 0/8 both.
Battery effective 2099/2121/2099 (default first run 2098/1: stale
tab_dispatches_keydown_only pin updated to tab_traverses_focus,
rerun green; realtext/nodefault clean), stub 89/0,
TND 104/47 (identity differs from canonical only by that test
rename), fuzz 2000/0, M11 unmoved.
Regressions raw 402/406, effective 404/406: dialog pins updated
for async close (rerun 8/8 both), modern-probe x2 Wikipedia timeout.
Raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136.
Sha debug d437f80f, release 76c0097d.

Implemented: :modal selector (parse/match/specificity/sharing-key
bit), sequential Tab/Shift+Tab navigation trapped in topmost
modal, inert background for programmatic focus and hit-test
(backdrop point hits dialog), close event queued task drained on
tick, nested modal stack (trap + Esc inner only).
Pins updated: M222 dialog gate check3/5 async close, keyboard
tab test.

Honest remainders: cancel event still synchronous (spec queues
it), no inert attribute/property, focus trap does not handle
shadow DOM/iframe content, sequential order ignores visibility/
rendering (display:none descendants of closed dialog excluded,
other hidden elements not), removing open attribute fires no
close (unchanged).

## §7 Parent verdict (2026-12-22)
DONE parent-verified. Sha d437f80f; gate 8/8+8/8; battery 2099/0.
TND identity delta investigated: single test rename, not behavior.
Regressions effective 404/406. Remainders: cancel sync, no inert attr,
trap shadow/iframe unhandled.
