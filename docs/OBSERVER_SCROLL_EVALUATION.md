# Observer/Scroll Evaluation (M216)
## 1. Scope
Kandidat C per M216_PLAN.
## 2. Baseline
M215 e8cb13f, regresi 382, jscompat 149, matrix 221/136, gate READY.

## 3. Implementation
- IO element root: `root` Element (border box rootMargin-dilated, % vs root width) or Document (=viewport, reads back); non-Element/Document TypeError. Target outside root subtree never intersects. `root` property returns element/document/null.
- Ancestor clipping: intersection clipped by every clipping ancestor (`overflow:hidden|scroll|auto`, new `ScrollInfo.clips` from layout clip, independent of scrollability) between target and root; clip rect viewport-converted via adjust+doc offset.
- `takeRecords()` real: shared `queue_changed_entries` + per-observer queue; takeRecords computes owed entries synchronously, drains, callback does not refire. Tick delivery drains same queue. `disconnect()` clears queue.
- `scrollend`: owed 120ms after last scroll dispatch per target (document bubbles, element no-bubble, `onscrollend` works); re-scroll refreshes deadline.
- Pin flips: playwright/puppeteer intersection-observer #3 root TypeError -> element root accepted.
- Gate `playwright-observer-scroll.mjs` + `puppeteer-observer-scroll-bidi.mjs` 8 checks: element root bounds, rootMargin dilation, takeRecords sync drain, takeRecords after root scroll, ancestor clipping ratio 0.5, document scrollend, element scrollend once, root validation+document root.
## 4. Results (builder)
- Gate 8/8 both paths, negctl M215 0/8 both.
- Battery default 2089/0, realtext 2111/0, nodefault 2089/0, stub 85/0, TND 104/47 set identical canonical, fuzz 2000/0, M11 style+geometry ok.
- Regresi 384/384, raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136 unchanged.
- Sha debug e266a0c1…, release d2d882c0….
## 5. Deviations / notes
- Gate fixture first cut used margin-top on clipped child; margin collapsed through clip container so child was fully inside — engine was right, fixture fixed with spacer.
- scrollend deadline is a fixed 120ms quiet period (spec leaves timing to UA gesture/scroll end).
## 6. Remainders (honest)
- Root rect is border box (spec root intersection rectangle is content box; differs with border/padding on root).
- `overflow: clip` ancestors do not clip (layout gives no clip rect).
- Root in another document/frame not special-cased; shadow-tree ancestors not clipped.
- IO delivery still defers while mutation pending; takeRecords computes with current geometry regardless.
- scrollend: no `scrollend` for scrolls that never dispatch `scroll` (no offset change); smooth-scroll animation end not modeled (no smooth scrolling).

## 7. Parent verdict (2026-12-20)
PASS. Sha identik builder. Gate 8/8 dua jalur negctl 0/8. Battery 2089/2111/2089 stub 85 TND identik fuzz 2000 hash M11 utuh. Regresi 384/384. Raw 17/17 Gate3 23/23 jscompat 149+149+6 matrix 221/136.
