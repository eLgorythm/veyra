# M223 Plan — @container queries
Queue #61. Baseline M222 battery 2098/2120/2098 regression 394/396
jscompat 149+149+6 matrix 221/136 TND 104/47 exact M11 unmoved.
Scope: container-type inline-size/size, container-name, @container
(name) (min/max-width/height) rules applied by nearest ancestor container
size, style query tier if feasible honestly, CSSOM rule exposure.
Gate 8 checks Playwright CDP + Puppeteer BiDi, negctl M222 fails most.
No fake APIs; dashboard live; builder no commit; full suites.
