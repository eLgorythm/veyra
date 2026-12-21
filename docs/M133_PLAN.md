# M133 — PLAN: `ParentNode.firstElementChild`

**Milestone:** M133 — second of the six-DEFERRED chain (El 2026-11-23 17:44 "Gas semua")
**Chain (delegated order, no choice opens between milestones):** M132 classList ✓ → M133 firstElementChild → M134 navigator.userAgent/platform → M135 import.meta.resolve → M136 import maps → M137 cross-origin modules
**Status:** PLAN
**Eval doc:** `docs/FIRST_ELEMENT_CHILD_EVALUATION.md` (§§0–6 builder, §7 parent, §8 logs)
**Wrap-up numbers:** ED **§140**, ARCH **§3.136**
**Builder logs:** `~/workspace/m133-logs/`, parent `~/workspace/m133-logs-v/`, drivers copied from `m132-logs-v/`
**Baselines (parent-verified M132, final):** battery 1588/1608/1588/52, TND 73/47, fuzz 2000/2000, cross-check 4909/47; regressions 156; raw 16/16, Gate 3 23/23, probes 11/11 both, old probe 2/3 as-run (Wikipedia flake, proven); jscompat 72/0/5 both paths.

## §0. Summary

`firstElementChild` is DEFERRED in Testing #3: no symbol in any Rust source (`typeof list.firstElementChild === "undefined"`). It is the smallest of the six DEFERRED items — a one-accessor read over machinery that already exists. The DOM Standard (ParentNode mixin) defines it as the first child that is an element, or `null`. Veyra already has both halves: `children` (Element proto, filters `NodeKind::Element`) and `firstChild` (Node proto, returns `children.first()` wrapped or `null`). Ship it as a getter-only accessor on the Node prototype, next to `firstChild` — the M129 `outerHTML` precedent (spec puts it on Element/Document via ParentNode; Veyra's Node proto already carries `firstChild`, and Document gets the accessor the same way, which matches the spec's ParentNode coverage).

## §1. Evidence (parent-audited, 2026-11-23)

- **No symbol:** `grep -rn "firstElementChild" crates/veyra-js/src crates/veyra-dom/src crates/veyra-engine-api/src` returns nothing. (The only `firstElementChild` hits in the repo are inside Playwright's vendored `coreBundle.js` — driver-library code, not Veyra.)
- **`children`** (`bindings.rs:1890-1899`, Element proto): filters `node.borrow().children` by `matches!(c.borrow().kind, NodeKind::Element(_))`, wraps via `wrap_node_list`.
- **`firstChild`** (`bindings.rs:2060-2070`, Node proto, M29 "Traversal accessors"): `node.borrow().children.first().cloned()` → `wrap_node` or `null`; wrapper identity preserved (`firstChild === childNodes[0]`).
- **jscompat pins the absence in BOTH scripts** (`jscompat-bidi.mjs:185-187`, `jscompat-cdp.mjs:185-187`): probe string `'classList:object,outerHTML:string,XMLSerializer:function,firstElementChild:undefined'` + `deferred('(C) firstElementChild', 'not bound (diag: typeof list.firstElementChild === "undefined"; children/childNodes/firstChild exist)')`. Both scripts MUST be updated when it ships (probe → `firstElementChild:object`, deferred entry dropped). `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md:71` (table row DEFERRED) + the DEFERRED list likewise. No capability-matrix row exists for firstElementChild (grep: nothing) — none to add.

## §2. Design

### §2.1 Surface

One getter-only accessor `firstElementChild` on the **Node prototype**, next to `firstChild`:
- Returns the first child whose kind is `NodeKind::Element`, wrapped via `wrap_node` (so identity holds: `el.firstElementChild === el.children[0]` whenever the first child is an element), else `null`.
- No setter (readonly in the IDL — assigning is a silent no-op in sloppy code, same as `firstChild`).
- Document gets it too (Node proto covers Document — matches the ParentNode spec, where Document is a ParentNode). Text/comment nodes get it as well (they have no children → `null`), same as `firstChild` today.

### §2.2 Liveness

The accessor reads `node.borrow().children` fresh on every get — no caching, no snapshot. `appendChild` / `removeChild` / `innerHTML` rewrites are visible immediately (gate checks 8–9 pin this). This is the `firstChild` behavior, not a new mechanism.

### §2.3 Non-goals (do NOT build — record as follow-ups if absent)

- `lastElementChild`, `nextElementSibling`, `previousElementSibling` — the same one-liner family, but NOT the DEFERRED item. The builder checks whether they exist and records the answer in the eval doc; building them is a separate decision, not this milestone.
- No change to `children`, `childNodes`, `firstChild`, or any other traversal accessor.
- No `ParentNode` mixin object (Veyra has no mixin machinery; the Node-proto placement is the established local pattern).

## §3. Implementation

1. One accessor in `bindings.rs` next to `firstChild` (:2060-2070): clone `node.borrow().children`, `.iter().find(|c| matches!(c.borrow().kind, NodeKind::Element(_)))`, wrap or `null`. Follow the `firstChild` code shape exactly (named borrow, same comment style).
2. Engine tests: new `crates/veyra-engine-api/tests/element_first_element_child.rs` following the M132 `element_class_list.rs` shape (`Engine::new` + `load_html` + `evaluate_js` helpers, no new harness): element-first, text-first-then-element, no element child → null, empty → null, identity with `children[0]`, document root → `<html>`, liveness (append/remove). Name the test count explicitly — it drives the battery delta.
3. Gates (§4). Battery / regressions / raw / Gate 3 / probes / jscompat (§5).
4. Update BOTH jscompat scripts (§1) + `JAVASCRIPT_COMPATIBILITY_RESULTS.md` (table row 71 → PASS (M133), DEFERRED-list row removed).

## §4. Gates

Two permanent driver gates (the M132 pattern), both drivers, 10 checks each. Negative control REQUIRED (0/10 on the unmodified tree).

### Gate 1 — Puppeteer BiDi `crates/veyra-bidi/tests/client/puppeteer-first-element-child-bidi.mjs`

### Gate 2 — Playwright CDP `crates/veyra-devtools/tests/client/playwright-first-element-child.mjs`

Checks (same list both drivers, loopback fixture only, every evaluate races a 10 s watchdog):
1. Present: `typeof el.firstElementChild === 'object'`, non-null on an element with element children.
2. Mixed content: `<div>text<span id=s></span>tail</div>` → `firstElementChild` is the `<span>` (not the text node).
3. Text-only children → `null`.
4. No children → `null`.
5. Nested: `outer.firstElementChild` is the first element child; its own `firstElementChild` descends one more level.
6. Identity: `el.firstElementChild === el.children[0]` (when the first child is an element).
7. `document.firstElementChild` is the `<html>` element (`tagName === 'HTML'`).
8. Liveness A: `appendChild` a new element BEFORE the current first → `firstElementChild` changes to it.
9. Liveness B: `removeChild` the first element child → `firstElementChild` moves to the next element child (or `null` when none left).
10. Non-element / text node: `textNode.firstElementChild === null` (accessor present on the Node proto, no children → null).

## §5. Expected tallies

- Battery **1588/1608/1588/52 + (engine-test delta × 3 phases if any)**, TND **73/47**, fuzz **2000/2000**, M11 ✓✓, cross-check **4909/47 + (delta × 3)** — the builder must name any engine-test delta explicitly in the eval doc; if no engine test is added, tallies match M132 exactly.
- Regressions **156 → 158** (the two new gate scripts join via the `puppeteer-*.mjs` / `playwright-*.mjs` globs); raw **16/16**; Gate 3 **23/23**; probes **11/11 both**; old probe **3/3** modulo the known Wikipedia goto-timeout flake (prove it with the standing release-binary procedure if it appears); jscompat **72/0/4 both paths** (firstElementChild leaves DEFERRED; remaining 4: import.meta.resolve, import maps, cross-origin modules, navigator.userAgent/platform).
- If any tally differs from the above (other than the named engine-test delta), stop and investigate.

## §6. Risks

1. **Scope creep into the sibling family.** `lastElementChild` / `nextElementSibling` / `previousElementSibling` are tempting one-liners. They are NOT this milestone. Record their absence as a follow-up; do not build them.
2. **The jscompat check update.** Both scripts assert the absence TODAY; forgetting one leaves jscompat red on one path. The builder updates both + the results doc, and the parent re-runs jscompat on both paths.
3. **Placement debate (Node proto vs Element proto).** The spec puts it on ParentNode (Element + Document). Veyra's Node proto already carries `firstChild` and covers Document the same way — the plan's placement is the consistent local choice. If the builder finds a concrete reason the Node proto is wrong (e.g. a test harness that asserts the accessor's owner), it must say so in the eval doc with the exact evidence — do not silently move it.
