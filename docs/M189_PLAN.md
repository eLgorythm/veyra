# M189 Plan — Range mutation methods + Selection.setBaseAndExtent

Finding (re-run 7, corrected 2026-12-11): Range exists since
M54, Selection since M58, gates green. Absent: Range
extractContents/cloneContents/deleteContents/insertNode/
surroundContents, Selection.setBaseAndExtent.

Scope: implement per DOM Standard (partial-node splitting,
live-range boundary updates, surroundContents validity
errors, setBaseAndExtent direction/collapse rules). Twin gates
both drivers, negctl vs M188 binary
(~/workspace/m189-logs/veyra-debug-m188), standard 11-phase
driver ~/workspace/m189-logs/ (copy M188 parent driver, update
L= everywhere, per-script timeout 240s modern-probe 900s,
regressions expectation 307+2=309), eval
docs/RANGE_MUTATION_EVALUATION.md §§3-6 builder §7 parent,
dashboard live-update, never commit, never
builder-tally-verified. document.write Tier 2 parked, M79/Bab
IV excluded.
