# M228 Evaluation — container completion

Gate 8/8 Playwright CDP + 8/8 Puppeteer BiDi
(playwright-container-completion /
puppeteer-container-completion-bidi); negctl M227 0/8 both.
Battery 2101/2123/2101 (realtext first run 2122/1:
text::measurer_counters_add_up timing flake, isolated rerun
green; +2 new media unit tests vs M227), stub 89/0,
TND 104/47 (identity = canonical modulo the known M227
tab_traverses_focus rename), fuzz 2000/0, M11 unmoved.
Regressions 406/408 (modern-probe x2 Wikipedia timeout).
Raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136.
Sha debug 6f905e0a, release c2824bb3.
Note: VM restart interrupted nodefault phase; resumed from
nodefault, green phases not rerun. jscompat first attempt
aborted on sha pin (feature-cycle debug rebuild); rerun after
default rebuild restored sha 6f905e0a.

Implemented: @container style() queries (custom property
value/existence + regular property, named style containers,
every ancestor is a style container), and/or/not + grouped
conditions, range syntax (feature-first, value-first chained,
boolean context; also in @media, plus media `or`), cq units
cqw/cqh/cqi/cqb/cqmin/cqmax rewritten to px at computed-value
time against nearest size container (small-viewport fallback
without one; calc() included).

Remainders (honest): mixed size+style `or` condition selects
a size container for the whole condition (style branch alone
does not fall back to a nearer style-only ancestor);
containment side effects still unmodeled (M223); cq in a
fully-inline container-type + inline cq combination is not
detected for ancestor collection (sheet-level either side is);
style() value comparison is whitespace-normalised text, not
full token-stream equality; no scroll-state() queries.

## §7 Parent verdict
(pending parent verification)

## §7 Parent verdict (2026-12-22)
DONE parent-verified. Sha 6f905e0a; gate 8/8+8/8; battery 2101/0.
Builder negctl 0/8 regressions 406/408 TND known-delta only.
Remainders: mixed or size+style container pick, containment side
effects, scroll-state absent.
