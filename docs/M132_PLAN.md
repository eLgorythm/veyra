# M132 — PLAN: `Element.classList` (DOMTokenList, Tier 1)

**Milestone:** M132 — first of the six-DEFERRED chain (El 2026-11-23 17:44 "Gas semua" on the parent's "Lanjut apa" pick)
**Chain (delegated order, no choice opens between milestones):** M132 classList → M133 firstElementChild → M134 navigator.userAgent/platform → M135 import.meta.resolve → M136 import maps → M137 cross-origin modules
**Status:** PLAN
**Eval doc:** `docs/CLASS_LIST_EVALUATION.md` (§§0–6 builder, §7 parent, §8 logs)
**Wrap-up numbers:** ED **§139**, ARCH **§3.135**
**Builder logs:** `~/workspace/m132-logs/`, parent `~/workspace/m132-logs-v/`, drivers copied from `m131-logs-v/`
**Baselines (parent-verified M131, final):** battery 1574/1594/1574/52, TND 73/47, fuzz 2000/2000, cross-check 4867/47; regressions 154; raw 16/16, Gate 3 23/23, probes 11/11 both, old probe 3/3 as-run; jscompat 72/0/6 both paths.

## §0. Summary

`classList` is DEFERRED in Testing #3: no symbol anywhere in `crates/veyra-js/src/`, `veyra-dom`, `veyra-engine-api` — `typeof document.body.classList === "undefined"`. It is the most-used of the six DEFERRED items (every modern framework touches it constantly) and it is self-contained: no loader, no policy. Ship Tier 1 of the DOMTokenList interface as a LIVE, identity-stable proxy on the Element prototype, following the M95 `Element.style` cached-proxy precedent — NOT the M29 `attributes` snapshot pattern. The `class` attribute is the source of truth, read fresh on every method call; mutations write through `set_attribute` + `mark_mutated` + a MutationEvent record like `setAttribute` does.

## §1. Evidence (parent-audited, 2026-11-23)

- **No symbol:** `grep -rn "classList\|DOMTokenList"` over `crates/` returns nothing (only `get_elements_by_class_name` in `veyra-dom/src/traversal.rs:47`, `document.rs:73` — the query API, not the token list).
- **`className` exists and is the reflection pattern** (`bindings.rs:3544-3560`): getter reads `node.borrow().get_attribute("class").unwrap_or("")`, setter writes `set_attribute("class", &value)` + `mark_mutated(state)`. `id` and `title` (:3502-3542) are the same shape.
- **The live-proxy precedent is M95 `Element.style`** (`bindings.rs:3568-3580` + `style_bindings::element_style`): one proxy per element, cached in `__veyra_refs` keyed by the node's address, shared proto cached as `__element_style_proto`. `el.style === el.style`. classList MUST have the same identity property: `el.classList === el.classList`.
- **The snapshot precedent is M29 `Element.attributes`** (`bindings.rs:3582+`): explicitly "snapshot, not live". Do NOT copy this for classList — a snapshot would go stale the moment `className` or `setAttribute('class', …)` runs, and the liveness gate (§4) would fail.
- **`childNodes`/`children`** (`bindings.rs:1881-1899`) use `wrap_node_list` — a fresh snapshot each get, no identity. Also NOT the pattern.
- **`setAttribute`** (`bindings.rs:3056-3100`) writes + `mark_mutated` + records `MutationEvent::Attributes` (with old_value, skipped when unchanged). The `className` setter does NOT record a mutation — a pre-existing gap, NOT to be fixed here (follow-up).
- **jscompat pins the absence in BOTH scripts** (`jscompat-bidi.mjs:185-187`, `jscompat-cdp.mjs:185-187`): probe string `'classList:undefined,outerHTML:string,XMLSerializer:function,firstElementChild:undefined'` + `deferred('(C) classList', …)`. Both scripts MUST be updated when classList ships (probe → `classList:object`, deferred entry dropped) — otherwise jscompat itself goes red. `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md:68,194` and the capability matrix (check for a classList row) likewise.

## §2. Design

### §2.1 Surface (Tier 1 — spec-faithful core, DOM Standard §DOMTokenList)

On the **Element prototype only** (like `className`/`style` — non-elements stay `undefined`): a getter-only `classList` accessor returning the cached live proxy.

Proxy members:
- `length` (number, the token count), `value` (getter: the `class` attribute verbatim; setter: set the attribute — the `value` IDL attribute), `item(index)` → token or `null`, `contains(token)` → boolean, `add(...tokens)`, `remove(...tokens)`, `toggle(token, force?)` → boolean (present-after), `replace(oldToken, newToken)` → boolean (false when old absent — does NOT add new), indexed access `list[i]`, `@@iterator` (values — so `for...of`, spread, `Array.from` work), `toString()` → `value`.
- **Tier 2 (defer, do NOT build):** `entries()`/`keys()`/`values()`/`forEach()`. Rarely used on classList; the gate does not pin them.

### §2.2 Liveness + identity

- ONE proxy per element, cached like `element_style` (`__veyra_refs`, keyed by node address); a second `el.classList` get returns the SAME object (`===`).
- Every method/property reads the `class` attribute FRESH from the node at call time (never a cached token vec): `className = "a b"` / `setAttribute('class', …)` / `removeAttribute('class')` are all visible immediately, and `classList.add('x')` is visible via `className` / `getAttribute('class')` immediately.
- Token parsing: split the attribute on ASCII whitespace (space, tab, LF, FF, CR); drop empties; dedup preserving first-seen order (ordered set).

### §2.3 Validation + serialization (prove from the live DOM Standard — do NOT guess)

- Token validation (spec): `add`/`remove`/`toggle`/`replace`/`contains` THROW `SyntaxError` when a token is empty or contains ASCII whitespace. `add()` with zero args is a no-op; `remove` of an absent token is a no-op; `add` of an existing token is a no-op (set semantics, no dup).
- `toggle(token)`: returns true when the token ends up present, false when removed. `toggle(token, force)`: force coerces to boolean; true → ensure present, false → ensure absent; return value is the present-after state. `replace(old, new)`: false + no change when old is absent; when old is present, new takes old's position (spec: replace in place — verify from the standard, don't append).
- Argument coercion: tokens coerce to string (the `arg_string` pattern).
- **Serialization on mutation — VERIFY from the live DOM Standard before implementing** (the "update steps" + ordered-set serialization): the builder must read the standard's exact rule for what the attribute becomes after a mutation (whether the whole attribute is re-serialized from the token set — normalizing whitespace — or the original text is preserved with the token appended) and record the citation + the chosen behavior in the eval doc, with a gate check pinning it. The parent's recollection is that the standard re-serializes (space-joined tokens), but the builder MUST prove it from the standard, not from the parent's memory.
- `item(i)`: out-of-range (including negative) → `null`. Indexed access out-of-range → `undefined` (ordinary property miss).

### §2.4 Mutation plumbing

- classList mutations write via `node.borrow_mut().set_attribute("class", &new_value)` + `mark_mutated(state)` + a `MutationEvent::Attributes` record (name `"class"`, old_value) exactly like `setAttribute` — skipped when the value did not change (spec: no record when unchanged).
- Do NOT "fix" the `className` setter's missing mutation record here — pre-existing gap, follow-up.

### §2.5 Non-goals

- No `entries`/`keys`/`values`/`forEach` (Tier 2).
- No `classList` on non-elements (text nodes, document → `undefined`).
- No change to `className`, `getElementsByClassName`, or the style proxy.
- No SVG special-casing (Element proto covers all elements; `class` is a plain attribute here, as everywhere in Veyra).

## §3. Implementation

1. New module or in `bindings.rs` following the `style_bindings` shape: a `class_list(state, &node, ctx)` returning the cached proxy + a shared `DOMTokenList` proto (cached in `__veyra_refs`, same pattern as `__element_style_proto`). The proto carries `length` (live getter), `value` (getter + setter), `item`, `contains`, `add`, `remove`, `toggle`, `replace`, indexed properties, `@@iterator`, `toString`.
2. `classList` getter-only accessor on the Element proto (next to `className`/`style`).
3. Engine tests: add a `run_scripts`-level test in the existing harness asserting the core (add/contains/length/liveness both directions/identity) IF the harness allows without a new harness — follow the M95 precedent; check what M95 did first. If no natural seam exists, the driver gates are the proof — say so explicitly in the eval doc. Do NOT invent a new harness.
4. Gates (§4). Battery / regressions / raw / Gate 3 / probes / jscompat (§5).
5. Update BOTH jscompat scripts (§1) + `JAVASCRIPT_COMPATIBILITY_RESULTS.md` + the capability matrix row if one exists for classList.

## §4. Gates

Two permanent driver gates (the M129 page-content pattern), both drivers, N checks each. Negative control REQUIRED (0/N on the unmodified tree — `classList` is `undefined` there).

### Gate 1 — Puppeteer BiDi `crates/veyra-bidi/tests/client/puppeteer-class-list-bidi.mjs`

### Gate 2 — Playwright CDP `crates/veyra-devtools/tests/client/playwright-class-list.mjs`

Checks (same list both drivers, each check asserts one behavior; every evaluate races a 10 s watchdog):
1. Present: `typeof el.classList === 'object'`, `el.classList !== null`.
2. `length` + `value` on `<div class="a b c">` → 3 / `"a b c"`; empty class → 0 / `""`.
3. `add` (one + several, incl. duplicate → no dup) + `contains` true/false; `remove` (present + absent no-op) + `contains` after.
4. `toggle` return values (absent→true, present→false) + `toggle(t, true/false)` force semantics + return values.
5. `replace` present → true + position kept; absent → false + unchanged.
6. `item(0/1/2)` → tokens, `item(3)`/`item(-1)` → `null`; indexed `[0]`/`[2]` → tokens, `[3]` → `undefined`.
7. Iteration: `for...of` collects tokens in order; `[...list]`; `Array.from(list)`.
8. `toString()` === `value`; `value` setter (`list.value = "x y"` → className `"x y"`, length 2).
9. Liveness A (attribute → list): `el.className = "p q"` then `list.length === 2 && list.contains('q')`; `el.setAttribute('class', 'm')` then `list.value === 'm' && list.length === 1`; `el.removeAttribute('class')` then `length === 0`.
10. Liveness B (list → attribute): `list.add('z')` then `el.className` contains `z` and `getAttribute('class')` agrees; `list.remove('z')` then gone.
11. Identity: `el.classList === el.classList` (twice, across an intervening `className` write).
12. Invalid tokens → `SyntaxError`: `add('')`, `add('a b')`, `remove('')`, `toggle('a b')`, `replace('a', 'b c')`, `contains('')`, `contains('a b')` — each throws, and the list is UNCHANGED after each throw.
13. `add()` zero args → no-op, no throw. `remove()` zero args → no-op.
14. Serialization pin (§2.3): `el.className = "a  b"` (double space) then `list.add('c')` — assert the attribute value the standard prescribes (builder proves the rule first; the check pins the proven rule).
15. Non-elements: text node `.classList === undefined`, `document.classList === undefined`.
16. Two elements independent: mutating one's list never touches the other's.

## §5. Expected tallies

- Battery **1574/1594/1574/52 + (engine-test delta × 3 phases if any)**, TND **73/47**, fuzz **2000/2000**, M11 ✓✓, cross-check **4867/47 + delta** — the builder must name any engine-test delta explicitly in the eval doc; if no engine test is added, tallies match M131 exactly.
- Regressions **154 → 156** (the two new gate scripts join via the `puppeteer-*.mjs` / `playwright-*.mjs` globs); raw **16/16**; Gate 3 **23/23**; probes **11/11 both**; old probe **3/3**; jscompat **72 → 73 pass, 0 fail, 6 → 5 deferred both paths** (classList leaves DEFERRED; remaining 5: firstElementChild, import.meta.resolve, import maps, cross-origin modules, navigator.userAgent/platform).
- If any tally differs from the above (other than the named engine-test delta), stop and investigate.

## §6. Risks

1. **The serialization rule (§2.3).** The one place the parent is NOT sure from memory. The builder must read the live DOM Standard's DOMTokenList update steps + ordered-set serialization and cite it. A wrong guess here is a spec deviation the gate would pin as correct — the worst kind.
2. **The `@@iterator` + indexed-access mechanics in Boa 0.22.0.** The style proxy proves cached host objects work; indexed properties + iteration on a host object are the new mechanics here. If Boa's object model fights back (e.g. no clean indexed-property trap), the builder must say so in the eval doc with the exact failure — do NOT fake iteration with a snapshot array (that would break liveness check 9).
3. **The jscompat check update.** Both scripts assert the absence TODAY; forgetting one leaves jscompat red on one path. The builder updates both + the results doc + the matrix row, and the parent re-runs jscompat on both paths.
4. **MutationObserver interplay.** classList mutations record `MutationEvent::Attributes` like `setAttribute` — but the M23 observer's attribute-filter behavior for `class` changes is pre-existing machinery; the gate does NOT need an observer check (out of scope), but if the record call is wrong the observer tests would catch it in the battery — watch the battery for observer regressions.
