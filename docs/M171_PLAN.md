# M171 — Sibling family: lastElementChild / childElementCount / previousElementSibling / nextElementSibling (chain item 15)

Chain item 15 of 25. El picked item 15 on 2026-12-07 11:05 WIB over document.write Tier 2.
Parent audit 2026-12-07 ~11:0x WIB. Live DOM Standard text verified by the daily
research 2026-12-07 (dom.spec.whatwg.org §4.2.6/§4.2.7, read 02:14 UTC; note:
`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/research-2026-12-07-sibling-family-item15.md`).

## §1 Goal and scope

IN:
- `lastElementChild` (ParentNode): the last child that is an element, else null.
- `childElementCount` (ParentNode): the number of element children.
- `previousElementSibling` / `nextElementSibling` (NonDocumentTypeChildNode): the
  nearest element sibling in each direction, else null.
- All four are live reads (no cached state), identity via `wrap_node` (same as
  `firstElementChild`).
- Prototype placement: spec-faithful if the proto structure allows (Element proto +
  CharacterData proto for the sibling pair; the Node proto is fine for the ParentNode
  trio since Document / DocumentFragment / Element are all ParentNode). If the
  structure does not support it, Node-proto placement is acceptable ONLY with the
  deviation documented in §5 and pinned in the gate — the builder reports which
  placement landed in eval §3.
- Engine-level Rust tests mirroring
  `crates/veyra-engine-api/tests/element_first_element_child.rs` (M133 pattern).

OUT (follow-ups, do not build):
- No changes to `children` / `childNodes` / `firstElementChild` / `firstChild` /
  `lastChild` / `nextSibling` / `previousSibling`.
- No shadow DOM (item 23), no iframe/sub-frame (item 23), no `DocumentType`
  exposure beyond the placement decision above.
- `childElementCount` on DocumentFragment is IN scope (it IS a ParentNode) —
  verify it reads correctly.

## §2 Live DOM Standard text (parent's own read via the 2026-12-07 research)

- §4.2.6 ParentNode (Document, DocumentFragment, Element): `children` is a
  [SameObject] live HTMLCollection of element children only; `firstElementChild`
  is the first element child, else null; `lastElementChild` is the last element
  child, else null; `childElementCount` is the number of element children. Getter
  steps are trivial; no throw, no arguments.
- §4.2.7 NonDocumentTypeChildNode (Element + CharacterData ONLY):
  `previousElementSibling` is the first preceding element sibling, else null;
  `nextElementSibling` is the first following element sibling, else null. Spec note:
  "Web compatibility prevents the `previousElementSibling` and `nextElementSibling`
  attributes from being exposed on doctypes (and therefore on `ChildNode`)."
  DocumentType has NEITHER; Document has neither either (Document is not a
  ChildNode).

## §3 Audit findings (parent, code as of 2026-12-07)

1. **All four accessors verified ABSENT** (grep over crates/ + the docs matrix: 0
   hits; the 2026-12-07 research confirmed independently).
2. **`firstElementChild` (M133) at `bindings.rs:2391` is the pattern to mirror**:
   Node-proto accessor, fresh read of `children` on every get (live), filter
   `matches!(c.borrow().kind, NodeKind::Element(_))`, `wrap_node` so identity holds
   (`firstElementChild === children[0]` when the first child is an element). The
   comment there documents the placement.
3. **`children` accessor at `bindings.rs:2165`** (live HTMLCollection, [SameObject]
   via `cached_collection`, M158).
4. **All-node sibling primitives exist in `node.rs`**: `previous_sibling` (:536)
   and `next_sibling` (:547), position-based via the parent's `children` vec. The
   element-sibling getters walk these until an element is found (or the end).
   `lastChild` sits right below `firstElementChild` — `lastElementChild` is its
   element-filtered mirror.
5. **`nextSibling` / `previousSibling` (M29) at `bindings.rs:2420+`** use the same
   `node.rs` helpers and return null at the edges — the element pair follows the
   same edge behavior.
6. **Engine-level test pattern**: `crates/veyra-engine-api/tests/element_first_element_child.rs`
   (M133) — liveness checks (append / prepend / remove move the accessor), identity
   checks (`=== children[0]`), null edges, `document.firstElementChild ===
   documentElement`. Mirror it.
7. **Matrix**: no sibling-family row exists in `docs/TEST_CAPABILITY_MATRIX.md`
   (only the generic "Node traversal" row, IMPLEMENTED). The builder ADDS a row for
   this family; the parent file-verifies it by grep (M170 §7.2.1 rule — a §3 matrix
   claim without the row in the file is false).

## §4 Design (builder's call on file layout; constraints are normative)

- Four getters in `bindings.rs` next to `firstElementChild` (the change is ~40
  lines; no new file needed — unlike M170, do not create a new module for four
  accessors).
  - `lastElementChild`: `children.iter().rev().find(element)` → wrap or null.
  - `childElementCount`: `children.iter().filter(element).count()` → Boa number.
  - `previousElementSibling` / `nextElementSibling`: loop `previous_sibling` /
    `next_sibling` from the node until an element or None → wrap or null.
- Live reads on every get; no cached state; no new Rust state on Node.
- Placement: attempt Element-proto + CharacterData-proto for the sibling pair
  (spec-faithful, §2); the ParentNode trio may stay on the Node proto
  (Document / DocumentFragment / Element are all ParentNode). Report the landed
  placement in eval §3. Fallback (Node proto for all four) is acceptable ONLY if
  the proto structure does not support the split — document the Document /
  DocumentType over-exposure as a deviation in §5 and pin the actual behavior in
  the gate (what `document.previousElementSibling` and
  `doctype.previousElementSibling` actually return).
- `childElementCount` returns a plain number; follow the existing count / length
  pattern for the Boa conversion.
- No `make_native` closures capturing JsObjects (M169 rule) — these are plain
  accessors, no closures needed; keep it that way.

## §5 Deviations and approximations to document in the eval

- D1. Prototype placement (see §4): if the sibling pair lands on the shared Node
  proto, Document and DocumentType wrongly expose `previousElementSibling` /
  `nextElementSibling` (spec: neither implements NonDocumentTypeChildNode).
  Gate-pinned, documented — not silently accepted.
- D2. `previousElementSibling` / `nextElementSibling` on a detached node (no
  parent): null — matches the all-node helpers' behavior; the spec agrees (no
  parent → no siblings).
- D3. None expected beyond D1 — the four getters are pure tree reads; if the
  builder finds any other deviation, it goes here, not in a comment.

## §6 Eval doc, gate, and verification

- Eval doc: `docs/SIBLING_FAMILY_EVALUATION.md`, §§1–7. **The builder fills §§3
  and 6 itself from its own logs before reporting done** (M168 rule; M170
  complied).
- Gate: new `puppeteer-sibling-family-bidi.mjs` in
  `crates/veyra-bidi/tests/client/`, run on BOTH drivers (BiDi + CDP/Playwright).
  Checks (builder sets the final count; aim ~16–20, every evaluate total):
  - lastElementChild: mixed children (text + comment + elements) → last element;
    all-text children → null; no children → null;
    `document.lastElementChild === document.documentElement`; identity
    `=== children[children.length - 1]`.
  - childElementCount: counts elements only (text / comments excluded); 0 for a
    text-only parent; `document.childElementCount === 1`.
  - previous / nextElementSibling: a middle element with text / comment siblings
    between → skips to the element; first element → previous null; last element →
    next null; a text node between two elements reads both siblings (CharacterData
    has the pair); a comment node likewise.
  - Liveness: appendChild a new element → lastElementChild + childElementCount
    move; removeChild → move back; insertBefore → sibling pointers change.
  - Placement pin: `Object.getOwnPropertyDescriptor` — where the four getters
    actually live (Node.prototype vs Element.prototype vs CharacterData.prototype);
    plus the actual values of `document.previousElementSibling` and
    `doctype.previousElementSibling` (undefined = spec-faithful, null / element =
    D1 deviation).
  - Getters are accessors (get-only, no setter).
- Negctl: run the gate against the **M170 binaries** (debug
  `cc0fdf7b0f443e62b5b3f9af81c514055ff7221201afbc1692893c67585a0492`, release
  `195b9d048e150e027898d19e244c91544eaa1fd1971e86a53d5c34f6244071de`, saved in
  `~/workspace/m170-logs/` AND `~/workspace/m170-logs-v/`). Target **0/N** — every
  check touches the new accessors, so all must fail on the old binary. Any check
  passing on M170 is a vacuous check: rewrite it.
- Battery / regressions / raw / Gate 3 / jscompat / lib / matrix / CDP: same
  11-phase parent-verification shape as M166–M170. New regression script = the
  gate file (237 → 238 expected). Engine-level tests (new
  `element_sibling_family.rs` mirroring M133's file) run in the battery lib phase
  — they are NOT js-gated (they test the engine API directly), so battery counts
  move by the added tests; record the new totals, do not force them to match
  M170's. Matrix: the builder adds the sibling-family row (VERIFIED); the parent
  counts independently by grep (M170 §7.2.1). CDP: no new methods expected
  (92/16).
- Gates-prev: re-run the M170 gate (28/28) and M169 gate (17/17) — the
  `bindings.rs` Node-proto area changed, so the last two gates must stay green.

## §7 Verification drivers and logs

- Builder log dir: `~/workspace/m171-logs/` (created by the parent 2026-12-07).
  Parent log dir: `~/workspace/m171-logs-v/` (parent copies all drivers + the
  builder's saved binaries there before its own verification, per the M166–M170
  pattern — `L=` updated in EVERY copied driver, diffed against M170's).
- Builder writes its own `run-verification.sh` + per-suite drivers in `m171-logs/`
  (copy M170's and update `L=`; the parent does the same for `-v`). **Watchdog
  hold-off (M170 lesson): if the driver on disk is a stale copy from a previous
  milestone (wrong gate / binary names / tally header), the watchdog tick must NOT
  run it — hold off and report; the builder adapts it before running.**
- The builder watchdog (`m171-builder-watchdog`, 15m, goal-owned) guards the
  builder driver; the parent watchdog (`m171-parent-watchdog`) guards the parent
  driver — both use the M166 post-tally design (stay alive until the
  `builder-tally-verified` / `done-report-sent` marker exists; foreground runs
  only, never background launches from a tick; never kill node/veyra mid-suite;
  never compare ps UTC start times against the WIB clock).
- Binaries: save `veyra-debug-m171` + `veyra-release-m171` in the builder log dir
  at the boundary; the parent's touch-forced rebuild must reproduce BOTH shas
  exactly before gates (M166–M170: debug rebuilds ARE byte-stable here).
