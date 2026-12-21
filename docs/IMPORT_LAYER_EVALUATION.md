# Import Layer Evaluation (M219)
## 1. Scope
Kandidat D per M219_PLAN.
## 2. Baseline
M218 4bfa180, regresi 388, jscompat 149, matrix 221/136, gate READY.
## 3. Implementation
- veyra-css: CssRule::Import gains supports/layer conditions; new CssRule::Layer + LayerStatement; parser accepts @layer block/statement and @import layer/layer(name)/supports(...) in either order before media.
- veyra-style: LayerOrder registry per compile_sheets pass (first-appearance order, anonymous unique, nested dotted paths); cascade total order (rank, layer_key, specificity, order): normal unlayered > layered, later layer > earlier; !important reversed.
- veyra-engine-api: @import supports evaluated before fetch (false = never fetched); imported rules wrapped in layer then media; leading @layer statements preserved and register order first.
- Dynamic style: inline expanded sheets keyed by source fingerprint; refresh_dynamic_style_imports re-expands changed inline @imports at entry points; LiveStyle synchronous recompute in style hook when style/link fingerprint moved (same-evaluate getComputedStyle/innerText restyle).
## 4. Gate
playwright-import-layer.mjs + puppeteer-import-layer-bidi.mjs, 8 checks each: import layer order, supports true/false (false never fetched), unlayered wins, important reversal, dynamic insertion same-evaluate, dynamic update+remove, dynamic @import layer+supports. Builder: 8/8 both paths; negctl M218 binary: 3/8 both.
## 5. Verification (builder)
Battery default 2095 / realtext 2117 / nodefault 2095, stub 88/0, TND 104/47 identical canonical, M11 hashes unmoved, fuzz 2000/0. Regresi 386/390 first pass; open-pins-depth both paths pin-flip (dynamic style now applied) updated + rerun green => 388/390; modern-probe both paths timed out at wikipedia after external TLS cert failures (acid3, uitestingplayground) - network/external, rerun owed. Raw 17/17, Gate3 23/23, jscompat 149+149+6 (dynamic-style pin flipped both paths), matrix 221/136 unchanged. Debug sha 083df91a, release dfbb3d42.
## 6. Honest remainders
Dynamic <link> insertion applies at next entry point, not same-evaluate. Shadow-DOM layer registry is separate per compile pass. insertRule/adoptedStyleSheets still absent (pin kept). @import supports with selector()/font-tech conditions use existing supports evaluator limits. Layer order across external sheets follows sheet compile order.

## 7. Parent verdict
DONE parent-verified 2026-12-21: gate 8/8 both, negctl 3/8 both, battery 2095/2117/2095, stub 88/0, TND identical, M11 unmoved, regresi 390/390 (modern-probe green parent), raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136.
