# `document.evaluate` + `XPathResult` — Evaluation (M103)

## §0. What shipped

M103 gives Veyra an XPath 1.0 engine (Tier 1) behind one Rust
core feeding two surfaces: the JS binding
`document.evaluate` + the `XPathResult` global, and BiDi
`locateNodes {type: "xpath"}`. The M53 honest rejection —
"Veyra has no XPath engine" — is retired for `xpath` only;
`accessibility` stays rejected (no accessibility tree).

**Vetting decision: ADOPT `xpath-eval` 0.4.** The first step
of the milestone was the vetting (code audit + conformance
suite + crates.io history), and it passed on every axis:

- **Release/maintenance (crates.io, queried 2026-11-20):**
  created 2026-08-21, 7 versions, latest 0.4.0 released
  2026-11-11; total downloads 7,676 (recent 7,611 — 0.2.2
  holds 5,443, 0.4.0 only 436); repository
  `https://github.com/casoon/barrierlab` (an e-invoice
  validation project: Peppol/XRechnung/Schematron); no
  homepage/documentation link in the API metadata.
- **License: MIT** (LICENSE file + Cargo.toml in the crate;
  the crates.io API's `license: None` is a metadata gap, not
  a license gap). Zero runtime dependencies. Edition 2024
  (Rust 1.99.1 supports it; Veyra's workspace is edition
  2021 — a dependency may use a newer edition).
- **Code audit (extracted `.crate`, sha256
  `a0e07c58bce5115b6c27a0d0096fe2d3ee728eca604d33626d06c8654d05173e`):**
  no `unsafe` anywhere; no statics/globals (only `&'static
  str` types); no `OnceLock`. The `xpath2/` module (~5k
  lines XPath 2.0) is always compiled, not feature-gated —
  dead weight for Veyra, zero-dep and inert.
- **Conformance reproduced on 0.4.0 (not just the crate's
  claims):** lib unit tests **169/169**;
  `xpath10_regression` 40/40; `xpath20` 43/43;
  `xpath20_regex` 25/25; doc-tests 2/2 → **279 passed, 0
  failed**. Jaxen corpus (fetched via
  `xtask/vendor-jaxen.sh` at pinned revision
  `e675b18efa486234ed364483184ae8ce493c48d1`,
  `tests.xml` sha256
  `46c5c8f4acf69f1d3ce5e4773fc91ad4901d64e5379ef152a8d8f7d37eef204b`):
  the harness test passes with the known-failures list
  checked both ways → **263/281**, exactly 18 entries in
  `tests/jaxen_known_failures.txt`, all out-of-scope
  functions (`evaluate()` ×6, `document()` ×4,
  `upper-case()`/`lower-case()` ×5, `ends-with()` ×2) + 1
  deliberate unbound-prefix policy (unbound prefix matches
  nothing instead of erroring, XPath 1.0 §2.3 deviation,
  documented on `EvaluationContext`).
- **Caveats recorded:** (1) the published `.crate`'s
  integration tests do NOT compile standalone —
  `tests/common/mod.rs` needs workspace-internal
  `xml-adapters` (path dev-dep dropped from the normalized
  Cargo.toml); worked around with `[patch.crates-io]
  xpath-eval = { path = "."}` + published `xml-adapters`
  0.2.0 as dev-dep (the first attempt failed because cargo
  created TWO xpath-eval 0.4.0 instances — local path +
  registry copy — so `XmlNode: Node` was unsatisfied; the
  patch fixed it). This affects only running the crate's own
  suite from the artifact, not the lib. (2) 0.x, 3 months
  old. (3) `id()` needs `is_id_attribute()` override —
  Veyra has no DTD info, so `id()` returns empty. (4)
  `following`/`preceding` are full document-order walks
  (cost note on large trees). (5) the `en16931` test is
  `#[ignore]` (needs its own corpus, not fetched).
- **Rejected alternatives:** `sxd-xpath` 0.4.2 (tied to its
  own tree — wrong shape), `xrust` 2.4.1 (XPath 3.1/XQuery/
  XSLT — too heavy). The hand-written subset was the fallback
  only if vetting had failed (it did not).

**The core** (`crates/veyra-js/src/xpath.rs`, 615 lines,
ungated like `inner_text` — Boa-free, so the stub build
links it too): an `XNode` `Copy` handle (raw
`*const RefCell<Node>` + attribute index + a reference to a
per-evaluation document-order map) implementing the crate's
`Node` trait, an `XpathDoc` owning the root `Rc` + order map
implementing `Document`, `parse_xpath` (AST + distinct
prefixes for pre-resolution), and `evaluate_xpath` (parse →
`EvaluationContext` with the `namespaces` hook →
`evaluate` → `XpathOutcome`: node-set sorted into document
order + all three XPath §3.3–§3.5 conversions
pre-computed from the crate's `Value::to_xpath_string` /
`to_number` / `to_boolean` while the value is alive).

**Data-model decisions (XPath 1.0 §5, adapted to Veyra):**
HTML-namespace elements report `namespace_uri = None` (so
unprefixed `//div` matches — the crate's unprefixed name
test requires a null namespace, and browsers match `//div`
against HTML divs); SVG/MathML report their real URIs.
Attributes report `None`. The doctype is invisible to every
axis (`children()` skips it); it can only be observed as a
context node, where `kind()` reports it as `Comment`
(no doctype kind in the crate). No namespace nodes.
`id()` returns empty (no DTD info).

**The JS binding** (`crates/veyra-js/src/xpath_bindings.rs`,
513 lines, js-gated): `document.evaluate` on the document
proto + the `XPathResult` global (abstract constructor,
all 10 constants on the constructor, the `Node` pattern)
+ the result proto (`resultType`, `iterateNext()`,
`snapshotLength` / `snapshotItem()`, `singleNodeValue`,
`stringValue` / `numberValue` / `booleanValue`,
`invalidIteratorState`). State lives as native data on the
JS object itself (`XPathResultNative { inner:
Rc<RefCell<XPathResultInner>> }` — the `EventData` pattern;
the `Rc` is what lets `this_xpath_result` hand out the
LIVE state so `iterateNext` mutates the object's own index).
Result-type contract: `ANY_TYPE` → natural type (scalar
type, or `UNORDERED_NODE_ITERATOR_TYPE` for node-sets);
node-set + scalar type requested converts via the first node
in document order; scalar + node type requested throws
`TypeError`; out-of-range `resultType` throws `TypeError`
(WebIDL unsigned-short: ToNumber, truncate, 0..=9);
malformed/evaluation errors throw `SyntaxError` with the
core's message; wrong-type accessors throw `TypeError`;
the 5th argument reuses the passed `XPathResult` when its
type matches, else a new object. Namespace prefixes are
pre-resolved (one JS call per distinct prefix, before
evaluation — the crate's hook is a plain `Fn` and cannot
call back into JS): a function resolver is called as
`resolver(prefix)`; an object resolver via its
`lookupNamespaceURI` method; **an unbound prefix throws
`NamespaceError`** — the binding is stricter than the
crate's match-nothing policy, per the DOM Standard
(deviation from the plan's wording, §0.1).

**BiDi** (`crates/veyra-engine-api/src/bidi_nodes.rs`):
the M53 xpath rejection is removed (only `accessibility`
stays). `BidiLocator::Xpath(expr)` evaluates once per start
node (context = start node, order map from the document
root); node-set results only (a scalar result is
`invalid argument`), deduped by pointer, capped by
`max_node_count` after matching.

### Deviations from the plan

- **NamespaceError for unbound prefixes.** The plan says
  the crate's unbound-prefix policy is inherited. The core
  does inherit it (a prefix with no map entry matches
  nothing) — but the binding checks pre-resolution results
  and throws `NamespaceError` naming the prefix when the
  resolver answers null or is absent, which is what the DOM
  Standard requires and what Chrome does. `locateNodes`
  (no resolver) keeps the match-nothing policy.
- **`raw-bidi-locate-nodes.mjs` step 5 updated.** The plan's
  no-change audit names the engine tests and the M100–M102
  gate scripts, but the existing raw script asserted xpath
  → `unsupported operation` — the exact behavior M103
  retires. Step 5 now asserts xpath `//div` locates the 3
  divs in order and `accessibility` still rejects. Same
  class of change as the planned engine-test split.
- **Gate fixtures use `addEventListener`, not inline
  `onclick="..."`.** The first CDP run failed at step 1:
  the click landed (Playwright found the button through
  xpath) but `window.__clicked` stayed `undefined`. A diag
  proved inline `onclick` attributes are NOT wired in
  Veyra (pre-existing gap — real click on an inline-onclick
  button leaves the flag undefined, `addEventListener`
  fires; also `el.click()`). Both fixtures register the
  handler with `addEventListener`. Recorded in §4.
- **BiDi `waitForSelector` on a late node dropped.**
  Puppeteer's WaitTask poller returns a promise that only
  settles on a later frame/mutation, and Veyra's BiDi
  `script.callFunction` answers `invalid argument: promise
  did not settle after draining jobs`. A diag proved the
  same failure for a CSS `#late` selector — pre-existing
  BiDi gap, not XPath. The BiDi script now waits on an
  existing node; the CDP gate covers the late-node wait
  (it works over CDP). Recorded in §4.
- **StartNodes scoping checks use `.//li`, not `//li`.**
  The first engine test and raw script expected `//li`
  from #list2 to find only 'three' — wrong: `//li` is an
  absolute path and matches document-wide from any context
  node (correct XPath). The relative form `.//li` is the
  scoping check. Both fixed, no engine change.
- **Split-test div count.** The first split of
  `bidi_locate_nodes.rs:224` expected `//div` to find 1
  node — the M53 fixture has 3 divs (#a, #hidden,
  #nested). Corrected to 3, in document order.
- **TND gating (Gate 2 fix).** The first battery run came
  back 72/54 in true-no-default (M102: 73/47) — 7 new
  failures: all 6 `xpath.rs` tests (they need `evaluate_js`
  / `call_function_on`) plus the split test (its xpath
  locate reaches `bidi_node_remote_value` →
  `object_id_for_node`, which errors in the stub build —
  the same reason the css locate tests are in the 47
  pre-existing TND failures). Fix, no engine change:
  `xpath.rs` got a file-level `#![cfg(feature = "js")]`
  (the `hashchange.rs` `#![cfg(feature = "network")]`
  precedent), and the split test became two — the xpath
  half `#[cfg(feature = "js")]`, the accessibility half
  ungated. The battery was re-run from scratch on the
  final tree (see §2).

## §1. Code map

| Area | File | What changed |
| --- | --- | --- |
| Core | `crates/veyra-js/src/xpath.rs` (new, 615 lines, ungated) | `XNode` handle + `Node` impl, `XpathDoc` + `Document` impl, `parse_xpath` / `evaluate_xpath` / `evaluate_xpath_simple`, `XpathOutcome`, result-type constants |
| Dep | `crates/veyra-js/Cargo.toml` (+ `Cargo.lock`) | `xpath-eval = "0.4"` (non-optional; locked 0.4.0, checksum `a0e07c58…05173e`) |
| Binding | `crates/veyra-js/src/xpath_bindings.rs` (new, 513 lines, js-gated) | `document_evaluate`, `XPathResultNative` + proto + abstract constructor with 10 constants, `install_xpath_result` |
| Wiring | `crates/veyra-js/src/bindings.rs` | `evaluate` method on the document proto (:3570); `install_xpath_result` call in `install_globals`; `arg_node_or_null` + `throw_named` widened to `pub(crate)` for the new module |
| Wiring | `crates/veyra-js/src/lib.rs` | `pub mod xpath;` (ungated) + `mod xpath_bindings;` (js-gated) |
| BiDi | `crates/veyra-engine-api/src/bidi_nodes.rs` | Xpath rejection removed (:487–492); `BidiLocator::Xpath` arm (:561) — evaluate per start node, node-set only, dedupe + cap; `vec![root.clone()]` so the arm still sees the document root |
| Engine test | `crates/veyra-engine-api/tests/bidi_locate_nodes.rs` | `xpath_and_accessibility_are_unsupported_operation` → two tests: `xpath_locates` (`#[cfg(feature = "js")]` — `bidi_locate_nodes` mints handles through the runtime, so it errors in the stub build) and `accessibility_is_still_unsupported_operation` (ungated — the rejection precedes any runtime use, passes in TND as before) |
| Engine tests | `crates/veyra-engine-api/tests/xpath.rs` (new, 503 lines, 6 tests, file-level `#![cfg(feature = "js")]` — every test needs the runtime; without the gate the file would add 6 failures to the TND set) | See below |

### Engine tests (new, 6)

- `tier1_patterns_match_in_document_order` — `//li[@class='item']`
  through snapshot / iterator (walk + null terminator) /
  single-node / `ANY_TYPE` (4) / `ANY_UNORDERED_NODE_TYPE`.
- `tier1_expression_patterns` — attribute/text equality,
  `contains()` on text and `@class`, id lookup, axes
  (`following-sibling`, `ancestor`, `child`,
  `descendant-or-self`), `position()` / `last()`, `and` /
  `or`, `!=`, `normalize-space()`, `starts-with()`; context
  node other than the document (`./li` from #list1); empty
  result is not an error.
- `scalar_results_and_conversions` — `string()` / `count()` /
  `boolean()`, `ANY_TYPE` natural types (1/2/3), node-set →
  scalar conversions (string "one", number NaN, boolean
  true), XPath number→string ("3", "Infinity", "NaN").
- `xpath_result_surface` — all 10 constants, `new
  XPathResult()` throws, `invalidIteratorState` false, 5th-arg
  reuse (same type → same object, iterator reset; different
  type → new object), wrong-type accessors throw `TypeError`.
- `evaluate_throws` — malformed → `SyntaxError`, bad
  `resultType` (10, -1) → `TypeError`, scalar + node type →
  `TypeError`, unknown function → `SyntaxError`, unbound
  prefix → `NamespaceError`, function resolver binds `svg:`,
  object resolver with `lookupNamespaceURI` works, resolver
  answering null → `NamespaceError`.
- `bidi_locate_nodes_xpath` — xpath locates 3 items in
  document order (via `callFunction` round-trip of
  `textContent`), `maxNodeCount` caps after matching,
  startNodes `.//li` from #list2 finds 1, scalar →
  `InvalidArgument`, malformed → `InvalidArgument`,
  `accessibility` still `UnsupportedOperation`.

### Gate scripts (new, 2 glob + 1 raw → suite 106 → 109)

- CDP (`crates/veyra-devtools/tests/client/`):
  `cdp-xpath.mjs` (39 assertions) — `xpath=` click/fill,
  `//` shorthand, `>>` chaining, `$eval`, `waitForSelector`
  on a late node, the full direct-`evaluate` matrix, all 10
  constants, 5th-arg reuse, function resolver, all throws.
- BiDi (`crates/veyra-bidi/tests/client/`):
  `puppeteer-xpath-bidi.mjs` (35 assertions) — `::-p-xpath()`
  in `$` / `$$` / `$eval` / `waitForSelector` (existing node;
  late-node case dropped, see §0) / locator fill, the same
  direct-`evaluate` matrix, all throws.
- Raw (named run in `run-regressions.sh`, M98 precedent —
  `run-raw.sh` stays 9):
  `raw-locate-nodes-xpath-bidi.mjs` (6 steps) — raw-WS
  `locateNodes` xpath in document order, `maxNodeCount`,
  `startNodes` (sharedId), scalar → `invalid argument`,
  malformed → `invalid argument`, `accessibility` still
  `unsupported operation`.
- Updated (gate-found, §0): `raw-bidi-locate-nodes.mjs`
  step 5 — xpath now locates, accessibility still rejects.

## §2. Gates

### Gate 1 — 2/2 new scripts + raw + engine tests — green

- CDP `cdp-xpath.mjs`: **exit 0, 39/39 OK**
  (`~/workspace/m103-logs/gate1-cdp-xpath.log`).
- BiDi `puppeteer-xpath-bidi.mjs`: **exit 0, 35/35 OK**
  (`~/workspace/m103-logs/gate1-puppeteer-xpath-bidi.log`).
- Raw `raw-locate-nodes-xpath-bidi.mjs`: **exit 0,
  `{"ok":true,"steps":6}`**
  (`~/workspace/m103-logs/gate1-raw-locate-nodes-xpath-bidi.log`).
- Engine tests: `xpath.rs` **6/6**, `bidi_locate_nodes.rs`
  **14/14** (13 + 1 net from the split into two tests)
  (`~/workspace/m103-logs/engine-xpath.log` — re-run after
  the split; the battery's default phase confirms the same
  8 xpath-related tests pass on the final tree).

### No-change audit

- `bidi_locate_nodes.rs` `css` / `innerText` tests pass
  unmodified (12/14 in the same run are the untouched
  tests; the other 2 are the planned split).
- M100/M101/M102 gate scripts pass unmodified — proven by
  the Gate 3 regressions run below (they are in the glob).

### Gate 2 — battery — GREEN (two runs; first killed, second on the final tree)

- The first battery run was SIGTERM'd at ~3.4 min (VM
  restart suspected — died mid-compile in the default
  phase; nothing tallied). The second run started from
  scratch and completed in ~11 min.
- **default 1458/0, realtext 1478/0, nodefault 1458/0,
  stub 52/0** — each +7 vs M102 (1451/1471/1451/52): the
  6 `xpath.rs` tests + 1 net from the split test.
- **True-no-default 73/47, failure-set diff vs M102 EMPTY
  by test name** (47 names, identical). The first battery
  run had exposed the gating problem (72/54 — see §0);
  the fix is test-only, the battery was re-run from scratch
  on the final tree.
- **Fuzz 2000/2000, 0 panics, slowest 14,603 µs.**
- **M11 ✓✓** — style hash `0x6a9085a8656cf962`,
  geometry hashes unchanged.
- **Cross-check 4519** (1458+1478+1458+52+73) = M102 4498
  + 21 (7 new tests × 3 js phases; TND unchanged because
  the new tests are `cfg(feature = "js")`).

### Gate 3 — regressions / raw / Gate 3 / probes — GREEN

- **Regressions 109/109** (suite 106 → 109: the 2 new glob
  scripts + the new named raw run; the Wikipedia flake
  passed this run, so no proof file was needed).
- **Raw 9/9, Gate 3 23/23, probes 11/11 both drivers, old
  probe 3/3.**

## §3. The Playwright/Puppeteer contract proofs

- **Playwright `xpath=` ≡ `document.evaluate` + iterator.**
  The CDP gate drives Playwright's own `xpath=` engine
  (click, fill, `//` shorthand, `>>` chaining, `$eval`,
  `waitForSelector`) — Playwright 1.65.0's
  `xpathSelectorEngine.ts` calls `document.evaluate(selector,
  root, null, XPathResult.ORDERED_NODE_ITERATOR_TYPE)` +
  `iterateNext()`; every one of those driver calls landing
  proves the binding serves the exact call shape the driver
  uses, not just a hand-rolled matrix.
- **Puppeteer `::-p-xpath()` ≡ native `Document.evaluate`.**
  The BiDi gate drives `$` / `$$` / `$eval` /
  `waitForSelector` / locator fill through Puppeteer's
  pseudo-class, which evaluates natively in the page
  (`page.$x` / `waitForXPath` were removed in Puppeteer 22).
- **BiDi `locateNodes` xpath on the wire.** The raw script
  speaks raw WebSocket BiDi with no client library:
  `browsingContext.locateNodes {type: "xpath", value: {value:
  "//li[@class='item']"}}` returns 3 node RemoteValues in
  document order; `maxNodeCount` and `startNodes` behave
  per spec; scalar/malformed are `invalid argument`;
  `accessibility` is still `unsupported operation`.
- **Direct-`evaluate` matrix, both drivers.** The same
  Tier 1 patterns, result-type conversions, constants,
  5th-arg reuse, function resolver, and throws run through
  `page.evaluate` on CDP and on BiDi — identical results
  (the binding is driver-independent; only the transport
  differs).

## §4. Open items

- **`invalidIteratorState` is always `false` (Tier 1).**
  Veyra does not track DOM mutations against live
  iterators. A mutation-invalidated iterator per spec is a
  Tier 2 item.
- **No `XPathEvaluator` / `createExpression` /
  `createNSResolver`** (Tier 2, per plan §3).
- **No shadow-DOM piercing** (Tier 1; Veyra has no shadow
  DOM at all — `attachShadow` is a named follow-up).
- **`id()` returns an empty node-set** — Veyra has no DTD /
  schema info, so no attribute is an ID attribute (the
  crate's default `is_id_attribute()` is `false`).
- **Unbound-prefix policy differs by surface.** The JS
  binding throws `NamespaceError` (spec); the core and
  `locateNodes` match nothing (crate policy). A BiDi
  `locateNodes` xpath with an unbound prefix silently
  returns no nodes.
- **Doctype-as-`Comment`.** A doctype is only observable as
  a context node, where the adapter reports it as a comment
  kind (no doctype kind exists in the crate). Unobservable
  through any axis.
- **`following` / `preceding` are full document-order
  walks** in the crate — a cost note on large trees, not a
  correctness issue.
- **Inline `onclick="..."` attributes are not wired**
  (pre-existing gap, found by the Gate 1 diag in §0:
  `addEventListener` works, inline attributes never fire —
  also via `el.click()`). Not M103 scope; a follow-up
  milestone would need to compile inline handler attributes
  at parse time.
- **BiDi `waitForSelector` on a not-yet-present node fails
  for ALL selectors** (pre-existing gap, found by the Gate 1
  diag in §0 — CSS `#late` fails identically):
  `script.callFunction` answers `invalid argument: promise
  did not settle after draining jobs` because Puppeteer's
  WaitTask poller promise settles only on a later
  frame/mutation. The CDP path works. Named follow-up:
  BiDi `script.callFunction` awaitPromise / promise
  settling.
- **`xpath-eval` is 0.x, 3 months old** (0.4.0, 2026-11-11),
  and its `xpath2/` module (~5k lines) compiles
  ungated. Re-vet on the next upgrade; a 1.0 release or a
  `default-features`-style split would retire both notes.
- **The crate's `.crate` integration tests do not compile
  standalone** (missing workspace-internal `xml-adapters`
  path dev-dep) — affects only re-running the crate's own
  suite from the artifact, not the lib.
- **Next candidate (unchanged):** fragment-only anchor
  clicks pushing a history entry (M100 §4).

## §5. Log index

- Builder logs: `~/workspace/m103-logs/` — `engine-xpath.log`
  (Gate 0), `gate1-cdp-xpath.log`, `gate1-puppeteer-xpath-bidi.log`,
  `gate1-raw-locate-nodes-xpath-bidi.log`, battery logs
  (`battery-*.log`, `battery-progress.txt`), `regressions.log`,
  `raw.log`, `gate3.log`, `probe-*.log`, `wiki-proof.log`
  (when needed); vetting: `vetting/` (crate JSON, `.crate` +
  sha256, extracted source under `src/`, cargo test logs,
  Jaxen corpus + `jaxen_known_failures.txt`).
- Drivers: `run-battery.sh`, `run-regressions.sh`,
  `run-raw.sh`, `run-gate3.sh` — copied from `m102-logs`,
  `L=` updated in all four, diff-verified to differ only
  in `L=` (1 line each) before the first run; the
  regressions driver gained the M103 named raw run
  (suite 108 → 109).
- Parent logs: `~/workspace/m103-logs-v/`.

## §7. Parent verification (parent only)

### §7.1 Vetting — reproduced, not trusted

- `.crate` sha256 recomputed by parent:
  `a0e07c58bce5115b6c27a0d0096fe2d3ee728eca604d33626d06c8654d05173e`
  — matches the eval's claim exactly.
- No `unsafe` in the vendored `xpath-eval` 0.4.0 source (parent grep
  over `m103-logs/vetting/src/` — zero hits).
- Conformance numbers reproduced from the vetting logs
  (`cargo-test-full-results.txt`, `cargo-test-jaxen.log`): lib
  169/169, `xpath10_regression` 40/40, `xpath20` 43/43,
  `xpath20_regex` 25/25, doc-tests 2/2 → 279 passed, 0 failed.
  Jaxen harness test `jaxen_xpath_corpus ... ok` with the
  known-failures list checked both ways; the file holds exactly
  18 non-comment entries (6 `evaluate()` + 4 `document()` +
  5 `upper-case()`/`lower-case()` + 2 `ends-with()` + 1 unbound
  prefix). The 263/281 figure is case-RUNS, not raw elements:
  the harness expands each `<test>`/`<valueOf>` once per context
  node the `<context>` selects (parent read `jaxen.rs`) — 281
  runs, 18 known-failing, 263 passing. Consistent.
- `xpath-eval = "0.4"` is in `crates/veyra-js/Cargo.toml` (:28)
  and locked in `Cargo.lock` (0.4.0). The dependency is real,
  not vendored-in.

### §7.2 Code audit — read by parent

- `crates/veyra-js/src/xpath.rs` (615 lines, ungated): the `Node`
  impl reports HTML-namespace elements with `namespace_uri =
  None` (so unprefixed `//div` matches), SVG/MathML with real
  URIs; `children()` skips the doctype on every axis; `kind()`
  reports a doctype context node as `Comment` (no doctype kind
  in the crate). Matches eval §0.
- `crates/veyra-js/src/xpath_bindings.rs` (513 lines, js-gated):
  `NamespaceError` thrown at :227–244 for unbound prefixes;
  `arg_result_type` (:141) implements the WebIDL unsigned-short
  contract (null/undefined → `ANY_TYPE`, truncate to 0..=9,
  else `TypeError`); the module docs state the full
  result-type contract.
- `crates/veyra-engine-api/src/bidi_nodes.rs`: the M53 xpath
  rejection is gone — only `BidiLocator::Accessibility` rejects
  now (:487–492); the `Xpath` arm (:561) evaluates once per
  start node, node-set only (scalar → `InvalidArgument`),
  deduped by pointer, capped by `max_node_count`.
- Test split verified: `bidi_locate_nodes.rs:224` is now
  `xpath_locates` (:234, `#[cfg(feature = "js")]`) and
  `accessibility_is_still_unsupported_operation` (:252,
  ungated). `raw-bidi-locate-nodes.mjs` step 5 now asserts
  xpath locates the 3 divs and accessibility still rejects.
- Regressions driver gained the M103 named raw run
  (`run-regressions.sh:24`, suite 108 → 109, M98 precedent).

### §7.3 Gate 1 — re-run by parent on the final tree

- CDP `cdp-xpath.mjs`: exit 0, **39/39 OK** (parent log
  `parent-gate1-cdp-xpath.log`).
- BiDi `puppeteer-xpath-bidi.mjs`: exit 0, **35/35 OK**
  (`parent-gate1-puppeteer-xpath-bidi.log`).
- Raw `raw-locate-nodes-xpath-bidi.mjs`: exit 0,
  `{"ok":true,"steps":6}`.
- Engine tests re-run by parent: `xpath.rs` **6/6**,
  `bidi_locate_nodes.rs` **14/14** (the split confirmed —
  13 → 14).

### §7.4 Parent's own probes (different fixtures than the gates)

- CDP `parent-xpath-verify.mjs` (own fixture: table + list,
  11 assertions, ALL OK): `following-sibling`,
  `ancestor`, `preceding-sibling` axes; `count(//td)` = 4;
  `string(//li[2])` = "beta"; `normalize-space(//td[1])` =
  "one"; snapshotLength 3; `singleNode` `//ul/li[last()]` =
  "gamma"; `ANY_TYPE` node-set → resultType 4; all 10
  constants 0..9.
- Inline-onclick diag (builder §0 deviation 3) CONFIRMED by
  parent: after real driver clicks, `window.__inlineClicked`
  is `undefined` while the `addEventListener` button's flag
  is 1. Inline `onclick="..."` attributes are never wired in
  Veyra — a pre-existing gap, now with parent evidence, and
  a named follow-up (compile inline handler attributes at
  parse time).
- BiDi late-node diag `parent-bidi-late-verify.mjs` (builder
  §0 deviation 4) — substance CONFIRMED: existing `#early`
  resolves via `waitForSelector`, late `#late` FAILS for
  BOTH the CSS selector and `::-p-xpath(//div[@id="late"])`.
  Note: at the Puppeteer API level the error is the wrapped
  "Waiting for selector ... failed", not the raw
  `script.callFunction` "promise did not settle after
  draining jobs" text the builder's diag saw — Puppeteer
  wraps the wire error. The failure mode (late wait fails
  for all selectors over BiDi, works over CDP) is the same.
  Named follow-up: BiDi `script.callFunction` awaitPromise /
  promise settling.

### §7.5 Gate 2 — parent battery (own run, `m103-logs-v/`)

- **default 1458/0, realtext 1478/0, nodefault 1458/0
  (effective), stub 52/0** — each +7 vs M102, matching the
  builder exactly. One wrinkle in the parent run: the
  nodefault phase logged 1457 passed + 1 failed —
  `probe_stats::tests::m18_microbenchmark_split_sane`
  (timing-sensitive, known flake; panicked at
  probe_stats.rs:1308 "seg buckets partition segmentation
  within probe noise"). Isolated re-run by parent: PASS.
  Flake confirmed, not a regression.
- **TND 73/47, failure-set diff vs M102 EMPTY by test name**
  (47 names, verified by parent with a sorted diff).
- **Fuzz 2000/2000, 0 panics, slowest 16,628 µs** (builder:
  14,603 µs — loaded-VM spread, same order).
- **M11 ✓✓** (both hash tests pass; the hashes are
  asserted inside the tests, so "ok" = unchanged).
- **Cross-check 4519** (1458+1478+1458+52+73) = M102 4498 +
  21 (7 new tests × 3 js phases; TND unchanged because the
  new tests are `cfg(feature = "js")`).

### §7.6 Gate 3 — parent runs

- Regressions **109/109** (parent run, `regressions-stdout.log`;
  the driver echoes the summary to stdout — the parent run
  redirected it to `regressions-stdout.log`, not
  `regressions.log`; same content). Wikipedia passed this
  run (8,168 ms / 146,726 chars — inside the proof band,
  no proof file needed).
- Raw **9/9**, Gate 3 **23/23**.
- Probes: CDP modern probe **11/11** (firstFailure null on
  all 11 sites), BiDi modern probe **11/11** + DONE, old
  probe **3/3** (example, hackernews, wikipedia — all
  firstFailure null).

### §7.7 Verdict — DONE (GREEN)

All builder claims reproduce under independent parent
verification. The vetting is real (crate hash, zero unsafe,
279 + Jaxen 263/281 reproduced from the logs). The two
gate-found deviations are both confirmed pre-existing gaps
with parent evidence (inline onclick, BiDi late
`waitForSelector`), and both are named follow-ups, not
M103 scope. The `NamespaceError` deviation is the
spec-correct choice (DOM Standard, what Chrome does) and
is accepted. Suite 106 → 109. Next: fragment-only anchor
clicks pushing a history entry (M100 §4 deviation, still
open).
