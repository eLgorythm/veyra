# M189 Range mutation evaluation

## §1 Finding
Range (M54)/Selection (M58) exist; mutation methods +
setBaseAndExtent absent (re-run 7).

## §2 Scope
See docs/M189_PLAN.md.

## §3 Implementation
range.rs: recursive contents() (clone/extract/delete share
contained/partially-contained classification over the common
ancestor's children; char-data partials sliced, element
partials shallow-cloned with recursive subrange); insertNode
(text split, fragment count, collapsed range expands);
surroundContents (InvalidStateError on partially contained
non-char node, InvalidNodeTypeError on Document/Doctype/
Fragment parent, extract+insert+append+selectNode).
selection.rs: setBaseAndExtent with direction preserved
(HostState.selection_backward; anchor/focus accessors report
given ends; other setters reset forward); IndexSizeError on
offset overflow, InvalidNodeTypeError on DocumentType.
Bug found+fixed: compare_points ancestor boundary ignored
offset vs child index (since M54; dashboard issue 145).

## §4 Gate
Twin gates playwright-range-mutation.mjs (CDP) +
puppeteer-range-mutation-bidi.mjs (BiDi), 12 checks
(10 discriminating + nd1/nd2): clone partial/across,
extract partial, delete contained, insertNode split,
surround text, surround invalid, setBaseAndExtent
forward/backward/index-error. Gate 12/12 both; negctl vs
M188 binary 2/12 both (only nd pass).

## §5 Verification
Builder 11-phase driver `~/workspace/m189-logs/` ALL PHASES
DONE: build sha-reproduced (debug `860cd726…`, release
`af526700…`), gate 12/12 both, negctl 2/12 both vs M188,
gates-prev green (incl. m188), battery clean 1963/1983/1963/83,
TND failed set identical 47, M11 unchanged, regressions
309/309 (307 + 2 new gates; first run 307/309 — stale
absent-pins in range-selection-treewalker both drivers,
flipped, rerun green), raw 17/17, Gate3 23/23, jscompat
green, lib green, CDP 93/16. Driver died once mid-regressions
(VM restart), resumed by phase markers.

## §6 Deviations
- Live-range boundary updates for OTHER ranges not tracked
  (independent boundary pairs; operated range collapses/
  expands per spec).
- MutationObserver records not emitted for range mutations
  (mark_mutated only).
- insertNode into Document/Doctype-adjacent positions:
  HierarchyRequestError only for Doctype start container.

## §7 Parent verdict
PASS (2026-12-12). Parent verification independent in
`~/workspace/m189-logs-v/`: gate 12/12 both, negctl 2/12 both
vs M188, regressions 309/309, raw 17/17, Gate3 23/23,
jscompat green, battery clean, TND 47 identical, CDP 93/16,
shas reproduced. compare_points ancestor-offset bug (since
M54, issue 145) fix stands. Deviations §6 accepted.
