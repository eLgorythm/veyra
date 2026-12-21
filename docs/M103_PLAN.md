# M103 — `document.evaluate` + `XPathResult` (XPath 1.0 Tier 1) + BiDi `locateNodes` xpath (Phase 5, modern websites)

El gassed M103 2026-11-20 10:16 WIB ("Gas lanjut ngikut lo aja"
— the pick is the parent's: XPath first). Reason: XPath unlocks
a whole selector engine both drivers already use (Playwright
`xpath=` / `//...`, Puppeteer `::-p-xpath()`), it is the
research-backed gap of the morning (daily research 2026-11-20),
and it retires the M53 honest rejection in `locateNodes`. The
fragment-push fix (M100 deviation) is smaller polish that also
churns the history-length models the M102 gates just stabilized
— it stays the next candidate after M103.

## §0. What is known (parent audit, 2026-11-20)

- **The contract (research log, verified from the driver
  source).** Playwright `xpath=` ≡ `document.evaluate(
  selector, root, null, XPathResult.ORDERED_NODE_ITERATOR_TYPE)`
  + `iterateNext()` — proven line-by-line from the
  playwright-core 1.65.0 bundle in the repo's own
  `node_modules` (`xpathSelectorEngine.ts`); the driver
  filters to `ELEMENT_NODE` itself, so `evaluate` may return
  all node kinds. `xpath` and `xpath:light` are the same
  engine. Puppeteer `::-p-xpath()` uses the browser's native
  `Document.evaluate` too (`page.$x` / `waitForXPath` were
  removed in Puppeteer 22). Browsers implement **XPath 1.0
  only**; `XPathEvaluator` / `createExpression` /
  `createNSResolver` are Tier 2.
- **No XPath engine exists in Rust code.** The only
  `xpath` hits: `BidiLocator::Xpath(String)` (parsed in
  dispatch.rs:2338), the rejection in
  `bidi_nodes.rs:485-487` (`"xpath locators are not
  supported (Veyra has no XPath engine)"`), and the test
  `bidi_locate_nodes.rs:224`
  (`xpath_and_accessibility_are_unsupported_operation`).
  `accessibility` must STAY rejected (needs an accessibility
  tree — a separate milestone); only `xpath` is un-rejected.
- **Tier 1 expression patterns (research §5).**
  `//tag[@attr='v']`, `//*[text()='...']`,
  `//button[contains(text(),'...')]`,
  `//div[contains(@class,'x')]`, `//*[@id='x']`, axes
  `child`, `descendant-or-self`, `following-sibling`,
  `ancestor`, predicates `position()` / `last()`,
  `and` / `or`, `=` / `!=`, `normalize-space()`,
  `starts-with()`.
- **Crate options (research §6, verified from docs.rs
  2026-11-20).** `xpath-eval` 0.4 — XPath 1.0 pure Rust,
  generic over the caller's own tree (trait `Node` /
  `Document`), lexer/parser + core §2 + all 27 core §4
  functions, 190 tests, CONFORMANCE.md, MIT; best shape
  (no DOM copying) BUT 0.x and young — **vetting required**
  (audit the code, run its conformance suite, check
  crates.io release/maintenance history) before adoption.
  `sxd-xpath` — wrong shape (tied to its own tree).
  `xrust` — too heavy (XPath 3.1 / XQuery / XSLT).
  Hand-written subset — the fallback if vetting fails.
  Build note: Veyra builds `--offline`, so a new crates.io
  dependency needs one registry fetch first.
- **Install sites.** `document.evaluate` lives on the
  document proto (`build_document_proto`, bindings.rs:3550).
  The `XPathResult` global + result proto are new
  (install with the other globals in `install_globals`).
  The `locateNodes` plumbing (locator parsing, `startNodes`,
  `maxNodeCount`, serialization) already exists for
  `css` / `innerText` — the xpath path plugs into the same
  evaluation flow in `bidi_nodes.rs`.

## §1. Design (pinned — do not re-litigate in the build)

1. **Vet first, then build.** The FIRST step is the
   `xpath-eval` vetting (code audit + its conformance suite
   run + crates.io history). The eval doc §0 records the
   decision and its reasons. If adopted, add
   `xpath-eval = "0.4"` (one-time registry fetch, then
   `--offline` builds work). If rejected, hand-write the
   Tier 1 subset over Veyra's DOM (the fallback — same
   gates either way).
2. **One Rust XPath core → two surfaces.** (a) The JS
   binding `document.evaluate(expression, contextNode,
   namespaceResolver, resultType, result)` + the
   `XPathResult` global (all 10 result-type constants:
   `ANY_TYPE` 0 … `FIRST_ORDERED_NODE_TYPE` 9) + the
   result object (`resultType`, `iterateNext()`,
   `snapshotLength` / `snapshotItem()`,
   `singleNodeValue`, `stringValue` / `numberValue` /
   `booleanValue`, `invalidIteratorState`). (b) BiDi
   `locateNodes {type: "xpath"}` over the same core
   (the M53 rejection is removed for `xpath` ONLY).
3. **Tier 1 contract (what the gates assert).** The
   Playwright contract (`evaluate` + 
   `ORDERED_NODE_ITERATOR_TYPE` + `iterateNext()`), the
   Tier 1 expression patterns (§0), scalar results
   (`stringValue` / `numberValue` / `booleanValue`) for
   `string()` / `count()` / `boolean()` expressions,
   snapshot + single-node results for direct JS use.
   The `namespaceResolver` argument: the Playwright /
   Puppeteer contract passes `null` — Tier 1 requires
   `null` to work; a non-null function resolver is invoked
   for prefix resolution when the chosen core supports it,
   otherwise the call throws a clear error naming the gap
   (recorded in the eval). The 5th (`result`) argument:
   reuse the passed `XPathResult` when its type matches,
   otherwise create a new one. A malformed expression
   throws (error name recorded in the eval); an
   out-of-range `resultType` throws `TypeError`.
4. **Test split.** `bidi_locate_nodes.rs:224` is split:
   xpath now succeeds, `accessibility` still rejects with
   `unsupported operation` (its own test keeps the name
   for the accessibility half).
5. **No shadow-DOM piercing** (XPath does not cross shadow
   roots — per the Playwright docs, and Veyra has no shadow
   DOM anyway). No `XPathEvaluator` / `createExpression` /
   `createNSResolver` (Tier 2).

## §2. Gates

- **Gate 1 — the selectors work, both drivers + raw BiDi.**
  - (a) Two NEW gate scripts in the suite glob (suite
    106 → 108): CDP `cdp-xpath.mjs` (Playwright):
    `xpath=` click / fill / `waitForSelector`, the `//`
    shorthand, `>>` chaining, and a direct
    `document.evaluate` matrix (Tier 1 patterns §0,
    `ORDERED_NODE_ITERATOR_TYPE` + `iterateNext()`,
    snapshot + single-node + scalar results, malformed
    expression throws). BiDi
    `puppeteer-xpath-bidi.mjs` (Puppeteer): `::-p-xpath()`
    in `$` / `$$` / `$eval` / `waitForSelector`, plus the
    same direct-`evaluate` matrix on the BiDi driver.
  - (b) One NEW raw script via a NAMED run in the
    regressions driver (the M98 precedent — the glob does
    not cover `raw-*.mjs`; `run-raw.sh` stays 9 named
    scripts; suite 108 → **109**): 
    `raw-locate-nodes-xpath-bidi.mjs` — raw-WS BiDi
    `locateNodes {type: "xpath"}` returns the nodes
    (with `startNodes` + `maxNodeCount` exercised), and
    `locateNodes {type: "accessibility"}` still rejects
    with `unsupported operation`.
  - (c) Engine tests: new
    `crates/veyra-engine-api/tests/xpath.rs` — the Tier 1
    expression patterns, the `XPathResult` surface
    (constants + accessors), the malformed-expression and
    bad-`resultType` throws, `locateNodes` xpath success,
    `accessibility` still rejected.
  - (d) No-change audit: the `bidi_locate_nodes.rs`
    `css` / `innerText` tests still pass unmodified; the
    M100/M101/M102 gate scripts still pass unmodified.
- **Gate 2 — battery.** Suite grows by the new tests (count
  them in the report). TND failure-set diff vs M102 must be
  EMPTY. Fuzz 2000/2000, M11 ✓✓, cross-check = M102 +
  3×(new tests). No other tally moves except the named
  additions.
- **Gate 3 — regressions unchanged except the suite growth.**
  Regressions 109/109 (106 + 2 glob scripts + 1 named raw
  run; only the known Wikipedia flake may fail, proof as
  usual), raw 9/9, Gate 3 23/23, probes 11/11 both drivers,
  old probe 3/3.

## §3. Non-goals

- No `accessibility` locator (needs an accessibility tree —
  separate milestone). No shadow-DOM piercing. No
  `XPathEvaluator` / `createExpression` / `createNSResolver`.
  No XPath 2.0/3.1 features (XPath 1.0 only — what browsers
  implement). No changes to the `css` / `innerText`
  locators or to any existing gate script.
- No changes to gate scripts other than the two new ones +
  the one named raw run, no changes to any doc except the
  M103 eval doc.

## §4. Deliverables

- Eval doc `docs/XPATH_EVALUATION.md` §§0–6 (builder): §0
  what shipped (INCLUDING the `xpath-eval` vetting decision
  + its reasons + conformance numbers, or the hand-written
  fallback and why), §1 code map, §2 gates, §3 the
  Playwright/Puppeteer contract proofs, §4 open items, §5
  log index. Parent writes §7.
- Logs in `~/workspace/m103-logs/` (builder) and
  `~/workspace/m103-logs-v/` (parent verification). Drivers
  copied from `~/workspace/m102-logs/`, `L=` updated in ALL
  four, diff-verified to differ only in `L=`.
