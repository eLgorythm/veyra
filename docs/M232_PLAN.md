# M232 Plan — sync layout flush + matchMedia + IDL batch
Source: docs/API_GAP_AUDIT_M231.md tier-1 #5+#1+#2.
Baseline M231 battery 2105/2127/2105 regression 412/414.
Scope: getBoundingClientRect/offset/client flush layout synchronously
after DOM mutation; window.matchMedia + MediaQueryList (matches, media,
addEventListener change on viewport resize); IDL reflection batch
(hidden/tabIndex/lang/dir/contentEditable/inert/role/aria*, input
disabled/required/min/max/pattern/valueAsNumber, select selectedIndex,
option text/index, button type/form, img alt/width/height, anchor URL
parts, details.open, template.content).
Gate 8 CDP+BiDi negctl M231. Full suites dashboard live no commit.
