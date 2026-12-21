# M171 — Sibling family evaluation: lastElementChild / childElementCount / previousElementSibling / nextElementSibling (chain item 15)

Plan: `docs/M171_PLAN.md`. Builder: subagent (parent audit 2026-12-07 ~11:0x WIB).

## §1 Goal and scope (from the plan)

IN: `lastElementChild` (ParentNode), `childElementCount` (ParentNode),
`previousElementSibling` / `nextElementSibling` (NonDocumentTypeChildNode) —
all four live reads, identity via `wrap_node`, same as `firstElementChild`
(M133). OUT: no changes to `children` / `childNodes` / `firstElementChild` /
`firstChild` / `lastChild` / `nextSibling` / `previousSibling`; no shadow DOM
(item 23); no iframe/sub-frame (item 23); `childElementCount` on
DocumentFragment is IN scope (it IS a ParentNode).

## §2 Live DOM Standard text (parent's read, via the 2026-12-07 research)

- §4.2.6 ParentNode (Document, DocumentFragment, Element): `children` is a
  [SameObject] live HTMLCollection of element children only;
  `firstElementChild` is the first element child, else null;
  `lastElementChild` is the last element child, else null;
  `childElementCount` is the number of element children. Getter steps are
  trivial; no throw, no arguments.
- §4.2.7 NonDocumentTypeChildNode (Element + CharacterData ONLY):
  `previousElementSibling` is the first preceding element sibling, else null;
  `nextElementSibling` is the first following element sibling, else null.
  Spec note: "Web compatibility prevents the `previousElementSibling` and
  `nextElementSibling` attributes from being exposed on doctypes (and
  therefore on `ChildNode`)." DocumentType has NEITHER; Document has
  neither either (Document is not a ChildNode).

## §3 Builder verification results

Driver: `~/workspace/m171-logs/run-verification.sh` (copied from M170's,
`L=` updated in EVERY driver, diffed against the M170 originals before
the first run). All 11 phases DONE; tally
`~/workspace/m171-logs/builder-verification-tally.txt`. Binaries saved at
the boundary in `~/workspace/m171-logs/`
(`veyra-debug-m171` 338,793,768 B, `veyra-release-m171` 40,114,024 B).

- **Build:** touch-forced rebuild reproduced BOTH saved shas EXACTLY —
  debug `17034d155dfb38ace677da6a3357a324764af09ee2165b638ad01d62780f8dbc`,
  release `12d205c96b1905ce6cea28b3882452015d09b971f6259137e0fac089e7766428`
  (debug rebuilds byte-stable here, M166–M170).
- **Gate** `puppeteer-sibling-family-bidi.mjs`: **18/18** on BOTH drivers
  (BiDi + CDP/Playwright, same tab). Smoke run before the driver: 18/18.
- **Negctl** vs the M170 binary (debug
  `cc0fdf7b…`, `~/workspace/m170-logs-v/veyra-debug-m170`, sha verified
  before the run): **0/18** — the expected shape, every check fails on
  the unpatched build (`undefined === null` is false; property reads on
  `undefined` throw inside the total snippets). No vacuous check.
- **Gates-prev** all green: M153 44/44, M163 13/13, M164 raw 12 + Puppeteer
  2, M165 10/10, M166 14/14, M167 14/14, M168 17/17, M169 17/17, M170
  28/28, cors-fetch 32/32.
- **Battery** (all `--no-fail-fast`; exits 0 except TND 101, expected):
  default **1898/0**, realtext **1918/0**, nodefault **1898/0**, stub
  **75/0**, TND **104/47** (failed set diffed vs
  `~/workspace/m160-logs-v/tnd-expected-failures.txt` — IDENTICAL),
  fuzz **2000/2000** slowest **1804 µs** (#1710), m11-style + m11-geometry
  exit 0 (1 passed each, hashes unchanged). The +13 vs M170 in
  default/realtext/nodefault is exactly the 13 new engine tests
  (`element_sibling_family.rs`); stub/TND are unaffected (the tests are
  js-gated).
- **Cross-check:** 1898 + 1918 + 1898 + 75 + 104 = **5893**.
- **Regressions:** **238/238** (new gate file joins via the
  `puppeteer-*.mjs` glob; the sibling gate itself reads 18/18 inside
  the run). First-use PASSED (nav-cost delta 7.1 ms).
- **Raw 17/17. Gate 3 23/23. jscompat 80/0/0** BiDi + **80/0/0** CDP +
  **6/6** both.
- **Lib:** veyra-js **342/342**; workspace **984 + the known m12 flake**
  (`layout::tests::m12_probe_layouts_stay_out_of_phases`, isolated
  re-run history 1/1 ok every time) → effective **985/0**, accepted by
  the driver.
- **Matrix:** **196 rows / VERIFIED 86** — the .md and
  `TEST_CAPABILITY_STATE.json` AGREE (composition: VERIFIED 86,
  IMPLEMENTED 90, PARTIAL 3, NOT_IMPLEMENTED 15, BLOCKED 2, DEFERRED 0).
  The M171 row was added to BOTH files. The M170 §7.2.1 one-row gap is
  CLOSED in this milestone: the .md was missing the M169
  `XMLHttpRequestUpload` row the JSON already had, so the builder added
  that row to the .md too (grep-verified after the edit: the sibling row
  and the upload row are each present exactly once in the .md).
- **CDP: 92 methods / 16 domains**, 17 events (no new methods).
- **Probes:** modern 34/36 BOTH drivers (`acid3` +
  `uitestingplayground` — site-side TLS cert errors, correct rejection,
  same as M166/M170); old probe 3/3 (Wikipedia goto passed).
- **Engine tests** `crates/veyra-engine-api/tests/element_sibling_family.rs`:
  **13/13**. One correction during the build: the first version of the
  D1 pin asserted `document.doctype.nextElementSibling === null` and
  FAILED — the tree was right and the assertion was wrong (the
  doctype's next sibling really is `<html>`); the assertion was
  corrected to `=== document.documentElement` and the test went green.
  The gate pins the same corrected values (check 17).
- **Placement landed:** Node proto for all four (the plan's fallback).
  The spec-faithful split was attempted and rejected on evidence:
  Veyra has no CharacterData proto or global (`bindings.rs:2328`),
  and `cdp-node-global.mjs:162` pins a text node's prototype to
  `Node.prototype` — a CharacterData proto would break that pinned
  regression check. Element-proto-only was rejected: text / comment
  nodes are the pair's main users and would lose it entirely. D1 is
  the only deviation (see §5).
- **VM restart:** the driver was killed mid-regressions (progress stops
  at `START regressions 05:20:39`, 179 reg logs written, no driver
  process after the restart). Relaunched from the live session
  (`setsid nohup`, PPID 1 verified); it resumed at the regressions
  phase via the markers and ran to the tally. No phase was re-run
  except regressions itself (the glob re-runs all scripts by design).

## §4 Design as built

Four getters in `crates/veyra-js/src/bindings.rs`, on the Node prototype,
next to `firstElementChild` (M133) / `nextSibling` / `previousSibling` (M29).
No new file, no new Rust state on Node, no `make_native` closures (M169
rule — plain accessors only).

- `lastElementChild`: `children.iter().rev().find(element)` → `wrap_node`
  or null.
- `childElementCount`: `children.iter().filter(element).count()` →
  `BoaValue::from(n as f64)` (the `rowIndex` / `cellIndex` pattern).
- `previousElementSibling` / `nextElementSibling`: loop the all-node
  `previous_sibling` / `next_sibling` helpers (`node.rs:536` / `:547`)
  from the node until an element is found or the walk ends → `wrap_node`
  or null. A detached node (no parent) reads null.

Placement landed: **Node proto for all four** (the plan's fallback, not
the spec-faithful split). The split was attempted and rejected on
evidence: Veyra has no CharacterData proto or global (`bindings.rs:2328`
— "there is no `CharacterData` for them in Veyra"), and
`cdp-node-global.mjs:162` pins a text node's prototype to
`Node.prototype` — inserting a CharacterData proto between text nodes
and `Node.prototype` would break that pinned regression check. An
Element-proto-only install was rejected too: text / comment nodes are
the sibling pair's main users and would lose it entirely. See §5 D1.

## §5 Deviations and approximations

- **D1. Prototype placement.** The sibling pair lives on the shared Node
  proto, so Document and DocumentType over-expose
  `previousElementSibling` / `nextElementSibling` (spec: neither
  implements NonDocumentTypeChildNode). The VALUES follow the tree and
  are pinned in the gate (check 17) and the engine tests
  (`document_and_doctype_sibling_pair_read_null`): Document reads null
  both ways (no parent); the doctype reads null for
  `previousElementSibling` and `documentElement` for
  `nextElementSibling` (`<html>` follows it). The deviation is the
  property's existence, not its value. The ParentNode trio on the Node
  proto is the same over-exposure `firstElementChild` already has
  (M133 comment — text / comment nodes read null / 0); that is the
  established pattern, not a new deviation.
- **D2. Detached node reads null** for both siblings — matches the
  all-node helpers' behavior; the spec agrees (no parent → no
  siblings).
- **D3. None found beyond D1/D2** — the four getters are pure tree
  reads.

## §6 Follow-ups

- **D1 (placement):** a spec-faithful CharacterData proto for the sibling
  pair — blocked on two pre-existing facts, not on this milestone: (a)
  `cdp-node-global.mjs:162` pins a text node's prototype to
  `Node.prototype`; (b) there is no `CharacterData` global at all. Fixing
  it means introducing the proto + the global and re-pinning that gate —
  a proto-chain milestone, not a 4-getter one.
- **`childElementCount` on DocumentFragment — UNVERIFIABLE, pre-existing
  gap:** the plan asked to verify the trio reads correctly on a
  DocumentFragment, but no DocumentFragment is reachable: there is no
  `document.createDocumentFragment` (`typeof` → `"undefined"`, probed
  live on the M171 debug binary) and no `DocumentFragment` symbol
  anywhere in `veyra-js` / `veyra-dom` (only the comment at
  `bindings.rs:11717` noting there is no DocumentFragment to chain to).
  The trio is a pure `children` read, so it would work on any ParentNode
  node if one were reachable — but fragment creation itself is the
  missing feature. Not built here (out of scope); needs its own
  milestone if El wants it.
- Nothing else: no new deviations were found; the four getters are pure
  tree reads.

## §7 Parent verification

Parent driver: `~/workspace/m171-logs-v/run-verification.sh` (copied from the
builder's, `L=` updated in EVERY driver, diffed — only `L=` + the tally
header/filename differ). All 11 phases DONE 2026-12-07 14:36:43 WIB; tally
`~/workspace/m171-logs-v/parent-verification-tally.txt`. No VM restart
during the parent run (the builder's driver died once mid-regressions and
resumed via markers — see §3).

### §7.1 Parent numbers (own logs, own builds)

- Build: touch-forced rebuild reproduced BOTH builder shas EXACTLY — debug
  `17034d155dfb38ace677da6a3357a324764af09ee2165b638ad01d62780f8dbc`,
  release `12d205c96b1905ce6cea28b3882452015d09b971f6259137e0fac089e7766428`
  (binaries saved as `veyra-debug-m171` / `veyra-release-m171` in
  `m171-logs-v/`).
- Gate 18/18; negctl vs M170 binary 0/18 (`ok:false` + all 18 named — the
  expected negative-control shape, plan §3 target met exactly).
- Gates-prev: M153 44/44, M163 13/13, M164 raw 12 + Puppeteer 2, M165 10/10,
  M166 14/14, M167 14/14, M168 17/17, M169 17/17, M170 28/28, cors-fetch
  32/32.
- Battery: default 1898/0, realtext 1918/0, nodefault 1898/0, stub 75/0,
  TND 104/47 (failed set diffed vs canonical — IDENTICAL), fuzz 2000/2000
  slowest 970 µs (#1710, parent-measured), m11-style + m11-geometry exit 0.
  Cross-check 1898+1918+1898+75+104 = 5893.
- Regressions 238/238 (first-use PASSED as one of the 238); raw 17/17;
  Gate 3 23/23; jscompat 80/0/0 BiDi + 80/0/0 CDP + 6/6 both.
- Lib: veyra-js 342/342; workspace 984 + the known m12 flake (sole FAILED
  `layout::tests::m12_probe_layouts_stay_out_of_phases`) → effective 985/0.
- Matrix: 196 rows / VERIFIED 86 (.md and JSON agree — see §7.2.1).
- CDP: 92 methods / 16 domains, 17 events.
- Probes: modern 34/36 BOTH drivers (acid3 + uitestingplayground — site-side
  TLS cert errors, correct rejection, same as M166/M170); old probe 3/3
  (Wikipedia goto passed this time).
- Engine tests `element_sibling_family.rs`: 13/13 in the parent's battery
  log.

### §7.2 Adjudications

#### §7.2.1 Matrix — builder's claim TRUE; the M170 §7.2.1 gap is CLOSED.

Parent's independent count: JSON 196 rows / VERIFIED 86; .md main table 196
rows / VERIFIED 86 (composition VERIFIED 86, IMPLEMENTED 90, PARTIAL 3,
NOT_IMPLEMENTED 15, BLOCKED 2, DEFERRED 0). Counting note: the .md carries a
6-row legend table whose rows mimic status cells — excluding those, the main
table is 196. Both the M169 upload row and the M171 row are present exactly
once in each file (grep-verified). Cosmetic only: the feature-name wording
differs between the two files for the M168–M171 rows (backticks /
punctuation), so a name-join across files fails — no action, recorded so
the next count does not trip on it.

#### §7.2.2 D1 placement — ACCEPTED (the plan's fallback, not the spec-faithful split).

Parent confirmed the builder's evidence by code read: `bindings.rs:2328`
("there is no `CharacterData` for them in Veyra") and
`cdp-node-global.mjs:162`, which pins a text node's prototype to
`Node.prototype`
(`Object.getPrototypeOf(document.createTextNode('x')) === Node.prototype`).
Inserting a CharacterData proto would break that pinned regression check;
Element-proto-only would strip the pair from text / comment nodes, its main
users. The deviation is the property's existence on Document / DocumentType,
not its values — the values follow the tree and are pinned (gate check 17 +
engine test `document_and_doctype_sibling_pair_read_null`).

#### §7.2.3 Fragment — CONFIRMED as a new follow-up, by the parent's own live probe.

`typeof document.createDocumentFragment` is `"undefined"` on the M171 debug
binary (parent probe, `veyra js-eval`), and grep finds no
`createDocumentFragment` / `DocumentFragment` symbol anywhere in `veyra-js` /
`veyra-dom` (only the `bindings.rs:11717` comment noting there is no
DocumentFragment to chain to). The plan asked to verify the trio on a
fragment; it is unverifiable because the factory itself is missing. New
follow-up: `document.createDocumentFragment` + `DocumentFragment` (own
milestone if El wants it). Not a builder miss — the feature was never built.

#### §7.2.4 The doctype assertion correction — investigated, not waved through.

The builder's first engine test asserted
`document.doctype.nextElementSibling === null` and FAILED; the tree was right
and the assertion was wrong (`<html>` really does follow the doctype). The
assertion was corrected to `=== document.documentElement` and the gate pins
the same corrected values (check 17). No gate file was flipped to hide a
failure.

#### §7.2.5 Negctl shape — expected, not a phase failure.

`ok:false` with all 18 checks named in `failed` is the negative-control
shape (same as M170): every check fails on the unpatched M170 binary, which
is exactly the plan §3 target (0/18).

#### §7.2.6 m12 flake — fired in BOTH runs, still a flake.

Workspace lib summed 984 in the builder run and 984 in the parent run, the
sole failure `m12_probe_layouts_stay_out_of_phases` both times; isolated
re-run history is 1/1 ok every time. Effective 985/0. Not a regression.

#### §7.2.7 Cross-check — parent and builder agree.

Parent computes 5893 from its own battery logs; the builder reported 5893.
The +13 per phase vs M170 is exactly the 13 new engine tests.

### §7.3 Live-text confirmation

The parent did NOT re-crawl dom.spec.whatwg.org this milestone: the live
text (§4.2.6/§4.2.7) was verified by the 2026-12-07 daily research (read
02:14 UTC, same day) and the plan's §2 rests on it. The parent verified the
implementation-side evidence itself (§7.2.2 code reads, §7.2.3 live probe).
The spec surface here is four trivial getters; a same-day live read stands.

### §7.4 Follow-ups

- D1 (CharacterData proto for the sibling pair) — blocked on the
  `cdp-node-global` pin + no `CharacterData` global; a proto-chain
  milestone, not a 4-getter one.
- `document.createDocumentFragment` + `DocumentFragment` — NEW (§7.2.3).
  Fragment creation itself is missing; needs its own milestone if El
  wants it.
- Carried: all previous follow-ups (see MEMORY.md / the plan's §1 OUT and
  §5 lists).

### §7.5 Verdict: PASS

M171 ships the sibling family as specified, with the single documented D1
deviation and the new fragment follow-up. All gates green, no regressions,
matrix verified from the files.
