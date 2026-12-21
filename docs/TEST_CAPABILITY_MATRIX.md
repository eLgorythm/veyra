# TEST CAPABILITY MATRIX — Veyra

Capability-aware audit of the Veyra browser engine. Every row comes from READING
SOURCE CODE in `~/workspace/veyra` (file + symbol cited); documentation and the
roadmap were consulted only as pointers, never as evidence.

- Audit date: 2026-11-21 (run 1); header refreshed 2026-12-15 at M200.
  Tree state: M199 (`a159d65`). Matrix: 221 features / VERIFIED 136.
- Drivers pinned: CDP `playwright-core 1.66.0` (M192), BiDi `puppeteer-core 25.19.0`.
- Build under test: `target/debug/veyra` + `target/release/veyra`
  (M199 baseline; see builder tally).
- Statuses: `IMPLEMENTED` | `PARTIAL` | `NOT_IMPLEMENTED` | `BLOCKED` | `DEFERRED`
  | `VERIFIED`. **VERIFIED is applied only after the §3.5 runs in
  `docs/TEST_RESULTS.md` pass for that row's runnable test — no row is VERIFIED
  from source alone.** Pre-run statuses in this document are therefore
  `IMPLEMENTED` / `PARTIAL` at most.
- `DEFERRED` is neither PASS nor FAIL and never fails CI.
- Post-run update (filled after the runs, 2026-11-21): see "§8. Post-run status
  updates" at the end of this file.
- Konvensi nama fitur (H9-04, re-run 9): nama boleh memakai backtick
  di matrix (mis. `fetch()`); `gate-capability.py check`
  menormalisasi backtick sebelum membandingkan dengan state
  (T9-09.4) — beda backtick saja bukan MISSING/STALE.
- Konvensi sitasi VERIFIED (H9-06, re-run 9): `last_run` baris
  VERIFIED boleh menunjuk log milestone lama — itu evidence
  historis yang sah, bukan tanda tidak teruji; gate-nya jalan
  tiap regresi penuh. Hanya baris yang flip/refresh di run
  berjalan yang last_run-nya diperbarui.
- Binary deps korup (H9-05, re-run 9): `Exec format error` dari
  file `target/debug/deps/*` = file korup, bukan regresi (tally
  fase bisa turun 1). Pemulihan: hapus file deps itu, relink via
  rerun target sekali — guard `tests/smoke/battery-corrupt-deps-guard.sh`
  (T9-09.3); tally wajib menandai rerun.
- Dashboard issue numbering (H8-03, re-run 8): issue 109/110/111 are
  pinned in the error-surface gates; 112 is the deliberate M176 N1
  exception (M176_PLAN). Issue 113 exists only on Dashboard ACS —
  no repo doc describes it (audited 2026-12-12, not found in docs/);
  recorded here so future audits do not re-search the repo for it.
  Its content must be read from the dashboard, not inferred.

## Status legend

| Status | Meaning |
|---|---|
| IMPLEMENTED | Feature exists in source and its Tier-1 behavior is present |
| PARTIAL | Feature exists but only a subset of the behavior is supported |
| NOT_IMPLEMENTED | No symbol / no code path for it |
| BLOCKED | A dependency outside the feature blocks testing it |
| DEFERRED | Deliberately postponed until its milestone lands |
| VERIFIED | The row's runnable test ran and passed (see TEST_RESULTS.md) |

## §1. HTML & DOM (`veyra-html`, `veyra-dom`, `veyra-js`)

| Feature | Component / crate | Implementation evidence (file + symbol) | Limits | Runnable test | Status | Reason if deferred |
|---|---|---|---|---|---|---|
| HTML tokenization | veyra-html | `tokenizer.rs:52` `Tokenizer`, `:80` `tokenize()` | — | `cargo test -p veyra-html` | IMPLEMENTED | |
| Tree construction | veyra-html | `tree_builder.rs` `parse_document()` / `parse_fragment()`; InFrameset + InColumnGroup modes (M182) | No template insertion modes, no `document.write` Tier 2; WPT html5lib 1344/1692 (M182, was 1319) | `cargo test -p veyra-html`; `tests/wpt/tree-construction` | IMPLEMENTED | |
| Document creation | veyra-dom | `document.rs:12` `Document` | — | `cargo test -p veyra-dom` | IMPLEMENTED | |
| Element creation | veyra-dom | `document.rs:35` `create_element()` | — | `cargo test -p veyra-dom` | IMPLEMENTED | |
| `document.createDocumentFragment` | veyra-js | `bindings.rs:6218` (M180) | `cloneNode`/`append`/`prepend` landed M186 (own row §5) | Gates `playwright-document-fragment.mjs` + `puppeteer-document-fragment-bidi.mjs` (re-run 7 T-02) | VERIFIED | |
| `createElementNS` + namespace validation | veyra-dom | `names.rs:1` (M86), `node.rs:45` `Node::namespace()` | Namespace round-trips; HTML-parser foreign-content (SVG/MathML integration points) not audited | `cargo test -p veyra-dom` | IMPLEMENTED | |
| Node traversal (parent/child/sibling, `querySelector`) | veyra-dom | `node.rs:213` `Node`, `traversal.rs:23` `get_element_by_id`, `:99` `query_selector_all_simple` | `querySelectorAll` simple-selector engine (see CSS matching) | `cargo test -p veyra-dom` | IMPLEMENTED | |
| DOM serialization (`outerHTML`/`innerHTML`) | veyra-dom | `serialize.rs:119` `outer_html()`, `:126` `inner_html()` | M139: `outerHTML` setter replaces the node with the parsed fragment (parent-tag context; no-parent no-op; Document parent throws `NoModificationAllowedError`) | `cargo test -p veyra-dom`; gates `playwright-outer-html.mjs` + twin (re-run 7 T-12) | VERIFIED | |
| Event propagation (capture/target/bubble) | veyra-dom | `event.rs:28` `Event`, `:99` `add_event_listener`, `:109` `add_event_listener_capture`, `stop_propagation`, `preventDefault`, `once` | M187: `eventPhase`+constants, `stopImmediatePropagation`, spec `stopPropagation` (same-object listeners run), passive preventDefault no-op, composedPath window/non-node, `isTrusted`/`timeStamp`, legacy srcElement/cancelBubble/returnValue — gate `playwright-event-deviations.mjs` + twin 14/14, T-13 pins flipped | `cargo test -p veyra-dom`; gates `cdp-dispatch-event.mjs`, `playwright-event-propagation.mjs` + twin (re-run 7 T-13) | VERIFIED | |
| `Event` / `CustomEvent` constructors + `dispatchEvent` | veyra-js | `events.rs` (M24/M28), `bindings.rs` install | — | Gates `cdp-dispatch-event.mjs`, `playwright-event-propagation.mjs` + twin | VERIFIED | |
| `MutationObserver` | veyra-js | `observer.rs:1` registry + record merge; delivery via `GenericJob` in `bindings.rs` | Merge rule simplification: LAST registration wins when several match (pinned re-run 7 T-11; module doc said first) | Gates `puppeteer-mutation-observer-bidi.mjs`, `testcap-sandbox-observer-bidi.mjs`, `playwright-mutation-observer-merge.mjs` + twin (re-run 7 T-11) | VERIFIED | |
| `innerText` (style-aware) | veyra-js | `inner_text.rs:142` `inner_text()` (M48) | — | `cargo test -p veyra-js`; `cdp-innertext.mjs` + `playwright-innertext.mjs` | VERIFIED | |
| `Range` / `Selection` / `TreeWalker` | veyra-js | `range.rs`, `selection.rs`, `treewalker.rs` (M58) | Range mutation + `setBaseAndExtent` landed M189 (own row §5); Range since M54, Selection since M58 | Gates `cdp-selection.mjs`, `puppeteer-selection-bidi.mjs`, `playwright-range-selection-treewalker.mjs` + twin (re-run 7 T-15) | VERIFIED | |
| `getSelection` / `createRange` / `createTreeWalker` | veyra-js | `selection.rs`, `range.rs`, `treewalker.rs` | — | Gates `cdp-selection.mjs`, `puppeteer-selection-bidi.mjs` | IMPLEMENTED | |
| XPath 1.0 | veyra-js | `xpath.rs:131` `parse_xpath()`, `:541` `evaluate_xpath()`; `xpath-eval 0.4` dep (M103) | Tier 1 subset by design; full XPath 1.0 not implemented | `cargo test -p veyra-js`; gate `raw-locate-nodes-xpath-bidi`; `playwright-xpath-boundary.mjs` (3/3) + `puppeteer-xpath-boundary-bidi.mjs` (3/3); `playwright-xpath-evaluate.mjs` (8/8) + twin (re-run 8 T8-08) | PARTIAL | Tier 1 only |
| `Element.matches` / `closest` | veyra-js | `bindings.rs:3298` `"matches"`, `:3313` `"closest"` (M36) | — | Gates `cdp-matches-closest.mjs`, `playwright-legacy-surface-batch.mjs` + twin (re-run 7 T-19) | VERIFIED | |
| `Element.style` (live `CSSStyleDeclaration`-like) | veyra-js | `style_bindings.rs:1` `JsProxy`, 6 traps; 79 `PropertyId` names + `cssFloat` alias (M95) | Custom properties (`--*`) via methods only, never bracket access (Chrome parity) | Gate `puppeteer-element-style-bidi` | IMPLEMENTED | |
| `getBoundingClientRect` | veyra-layout / veyra-js | `geometry.rs:48` `DOMRect`, M35 surface | — | Gates `cdp-raf-rect.mjs`, `playwright-timing-paint-batch.mjs` + twin (re-run 7 T-20) | VERIFIED | |
| GlobalEventHandlers (`on*` IDL attributes) | veyra-js | `events.rs` (M101) | Inline handlers from a sandbox dispatch via the M112 drain (both dispatch paths); M119: `window.onload` + body `onload` one slot (see row below) | Gates `puppeteer-event-handlers-bidi.mjs`, `testcap-sandbox-deferred-handlers-bidi.mjs` | IMPLEMENTED | |
| `window.onload` + body `onload` unification (M119) | veyra-js | `bindings.rs:7548` window slot; `EVENT_HANDLER_NAMES` table (`bindings.rs:7327`); engine tests `domcontentloaded_load` 14/14 | ONE window slot, last writer wins, `this` = Window; generalizes to 24 window-reflecting names; sandbox gets `load` via direct per-runtime delivery (not drain); `onload` set after load does not retro-fire | `puppeteer-onload-unification-bidi.mjs` (9/9) | VERIFIED | |
| `document.write` | veyra-js / veyra-engine-api | `bindings.rs` `open` / `write` / `writeln` / `close` (M161); `runtime.rs` `DocumentWriteState`; drain rewrite di `after_js_for_in_realm` (engine-api); CDP `Page.setDocumentContent` (M161) | Tier 1 saja (write sesudah load): rewrite di-drain sesudah script, tanpa history push, URL tetap. Tier 2 (write selama parse) TIDAK ADA — butuh parse ↔ eksekusi skrip diselang-seling | `playwright-document-write.mjs` (10/10) + `puppeteer-document-write-bidi.mjs` (10/10) + `cdp-set-document-content.mjs` (4/4) | PARTIAL | Tier 1 gate-verified M161; Tier 2 gap |
| Shadow DOM | veyra-dom / veyra-js | `shadow_bindings.rs` attachShadow open/closed + ShadowRoot/DocumentFragment protos (M180); `veyra-dom` NodeKind::ShadowRoot encapsulated tree, slot assignment, declarative `<template shadowrootmode>` | Tier 1: retargeting + composedPath, slots assignedNodes/Elements + fallback, selector piercing open roots; NO CSS scoping/:host/::slotted, adoptedStyleSheets, delegatesFocus, slotchange, shadow layout/paint composition | `playwright-shadow.mjs` (15/15) + `puppeteer-shadow-bidi.mjs` (15/15) | PARTIAL | Tier 1 gate-verified M180; styling + layout composition gap |
| `<iframe>` (sub-frame loading) | veyra-engine-api / veyra-js | `frames.rs` nested browsing context per iframe (own runtime + document, M179); `frame_bindings.rs` WindowProxy + `HTMLIFrameElement` IDL | Tier 1: same-origin `src`/`srcdoc`/`about:blank` load + child scripts + `load` event; cross-origin loads, `contentDocument === null`, `postMessage` since M191 (own row); child NOT painted into the box; no sandbox/allow | `playwright-iframe.mjs` (16/16) + `puppeteer-iframe-bidi.mjs` (16/16) + nocontext twins flipped to presence (3/3 + 3/3) | PARTIAL | Tier 1 gate-verified M179; frameLocator M184 (own row §5); re-verified in re-run 8 regression (`testgaps8-build-logs-v/reg-playwright-iframe.mjs.log`); painting gap; postMessage M191 |
| `<frameset>` / `<frame>` | veyra-html / veyra-engine-api / veyra-js / veyra-layout | InFrameset parser mode + frameset-ok body replacement (M182); `<frame src>` via M179 FrameRegistry; `HTMLFrameSetElement` cols/rows + `HTMLFrameElement` src/name/contentWindow/contentDocument; cols/rows cell layout (px/%/*) | Tier 1: same-origin load + child scripts; cross-origin `contentDocument === null`, `postMessage` since M191 (own row); child NOT painted into the cell; border/scrolling/margin reflection only; no `target` navigation | `playwright-frameset.mjs` (14/14) + `puppeteer-frameset-bidi.mjs` (14/14) | PARTIAL | Tier 1 gate-verified M182; re-verified in re-run 8 regression (`testgaps8-build-logs-v/reg-playwright-frameset.mjs.log`); painting gap; postMessage M191 |
| `<template>` insertion modes | veyra-html | `tree_builder.rs:10` header: "no template insertion modes" | Element parses; template content model not implemented | `playwright-template.mjs` (4/4) + `puppeteer-template-bidi.mjs` (4/4) | VERIFIED | No insertion modes |
| `input.name` / `placeholder` | veyra-js | `bindings.rs` `install_input_members` (M162: `name`/`placeholder` reflections + readonly `form`), `install_form_members` (`form.name`), `install_output_members` (`output.name`/`form`); `form.rs` `owner_form` (M162, incl. `form="id"`) | Placeholder IDL only — no grey hint painting (paint, out of scope M162); reflection setter with empty value removes the attribute | `playwright-document-forms.mjs` (14/14) + `puppeteer-document-forms-bidi.mjs` (14/14) | VERIFIED | |
| `document.forms` | veyra-js | `bindings.rs` `build_document_proto` accessor `forms` (M162: `cached_collection`, `ByTagName("form")`, `[SameObject]`) | — | `playwright-document-forms.mjs` (14/14) + `puppeteer-document-forms-bidi.mjs` (14/14) | VERIFIED | |
| `form.elements` (+ `form.length`, index/named getters, `RadioNodeList`, past names map) | veyra-js | `bindings.rs` `install_form_members` (`elements`, `length`), `form_named_value` + `install_form_index_and_named_accessors` (M162); `collection_bindings.rs` `HtmlFormControlsCollection` / `RadioNodeList` + `FormElements` filter; `form.rs` `listed_elements`, `resolve_form_named`, `radio_list_value` | Indexed/named getters are a wrap-time snapshot (D2): names/indices added after the first wrap are not visible via `form[i]`/`form[name]` (live via `form.elements`); DOM clobbering via own accessors, not a named-properties object (D1); `input type=image` excluded from `elements` | `playwright-document-forms.mjs` (14/14) + `puppeteer-document-forms-bidi.mjs` (14/14) | VERIFIED | |
| `input.labels` / `label.control` / `label.htmlFor` (M153 follow-up) | veyra-dom / veyra-js | `bindings.rs:3880` `htmlFor`, `:3889` `control`, `:4388` `labels` (M154) | `htmlFor` get/set; `control` explicit/implicit/null, prefers descendant; `labels` on 7 constructors; hidden labels `undefined` | `playwright-table-label-idl.mjs` (30/30, checks 16–27 + oracles 28–30), `puppeteer-table-label-idl.mjs` (27/27, checks 16–27) | VERIFIED | |
| Accessibility tree (M153) | veyra-engine-api | `ax.rs:457` `build_ax_tree()`; `:101` `AxNode`; `:444` `AxBuilder`; `server.rs:3449` Accessibility arms | Tier 1: no geometry; events since M163 (see row below); stateless rebuild, deterministic per-build ids in document order; `<th>` table-structure IDL now present (M154, oracle checks 28–30 pass; the M153 distiller crash is closed); `input.labels` API now present (M154, see row above) | `playwright-ax-tree.mjs` (44/44) | VERIFIED | |
| CDP Accessibility events `loadComplete` / `nodesUpdated` (M163) | veyra-devtools | `server.rs` post-command `nodesUpdated` diff + `loadComplete` emit on navigation (M163); requested-node tracking from `getPartialAXTree`/`queryAXTree` | CDP-only (BiDi has no AX events); events only after `Accessibility.enable`; `nodesUpdated` only for requested nodes | `playwright-ax-events.mjs` (13/13) | VERIFIED | |
| Table IDL (`table.rows` / `caption` / `tHead` / `tFoot` / `tBodies`, row & cell indices) (M154) | veyra-dom / veyra-js | `bindings.rs:3624` `rows`, `:3626` caption/tHead/tFoot, `:3656` `tBodies` (M154) | `rows` counts a `tr` only when its nearest table is that table; nested-table rows scoped correctly; `cellIndex` `-1` when detached | `playwright-table-label-idl.mjs` (30/30, checks 1–15), `puppeteer-table-label-idl.mjs` (27/27, checks 1–15) | VERIFIED | |
| Table mutation methods (`insertRow` / `deleteRow` / `insertCell` / `deleteCell` / `createCaption` / `createTHead` / `createTFoot` / `createTBody` + `delete*`) (M157) | veyra-js | `bindings.rs:3661` `createCaption`, `:3674` `createTHead`, `:3687` `createTFoot`, `:3707` `insertRow`, `:3715` `deleteRow`, `:3810` `insertCell` (M157) | 12 methods (table + section + row); mutation-observer + getters track the mutation | `playwright-table-mutation.mjs` (26/26), `puppeteer-table-mutation-bidi.mjs` (25/25) | VERIFIED | |
| Live `HTMLCollection` / `NodeList` (M158) | veyra-js | `collection_bindings.rs:344` `build_collection_proxy`; `bindings.rs:3013` live per DOM §4.2.10 (M158) | `[SameObject]` on the §1.1 getters; `select.options` live Tier 1; collections iterable (`...` spread works) | `playwright-live-collections.mjs` (20/20), `puppeteer-live-collections-bidi.mjs` (19/19) | VERIFIED | |
| Meter / progress / output value IDL (M159) | veyra-js | `bindings.rs:3989` `meter_values`, `:4065` `progress_values`, `:4174` `install_meter_members` (M159) | Value IDL only; meter six gauge points, progress determinate/indeterminate, output `value`/`defaultValue` modes | `playwright-meter-progress-output.mjs` (12/12), `puppeteer-meter-progress-output-bidi.mjs` (12/12) | VERIFIED | |

## §2. CSS (`veyra-css`, `veyra-style`)

| Feature | Component / crate | Implementation evidence (file + symbol) | Limits | Runnable test | Status | Reason if deferred |
|---|---|---|---|---|---|---|
| CSS tokenizer | veyra-css | `tokenizer.rs:104` `Tokenizer`, `:594` `tokenize()` | — | `cargo test -p veyra-css` | IMPLEMENTED | |
| CSS parser (stylesheet + declaration list) | veyra-css | `parser.rs:430` `parse_stylesheet()`, `:437` `parse_declaration_list()`; `stylesheet.rs:109` `Stylesheet::parse`, `:138` `parse_inline_style()` | `@import` parsed but never fetched (see row below) | `cargo test -p veyra-css` | IMPLEMENTED | |
| Selector parsing | veyra-css | `selector.rs:25` `PseudoClass`, `:62` `Combinator`, `:75` `SelectorList` | — | `cargo test -p veyra-css` | IMPLEMENTED | |
| Selector matching | veyra-style | `matching.rs:275` `matches_selector()`, `:385` `matches_selector_str()` | Positional matching via `MatchContext`; style-sharing LRU-32 cache (M78) is a perf layer, not a behavior change | `cargo test -p veyra-style`; M11 hash tripwire | IMPLEMENTED | |
| Cascade | veyra-style | `cascade.rs`, `computed.rs` (M11–M16, M70 hash-consing, M92 interning) | — | `cargo test -p veyra-style`; `playwright-css-cascade.mjs` (5/5) + `puppeteer-css-cascade-bidi.mjs` (5/5) | VERIFIED | |
| Inheritance | veyra-style | `computed.rs` inherited-value propagation | — | `cargo test -p veyra-style`; `playwright-css-cascade.mjs` (5/5) + `puppeteer-css-cascade-bidi.mjs` (5/5) | VERIFIED | |
| Custom properties (`--*`) | veyra-style | `computed.rs:49` `custom_properties: Rc<HashMap<…>>` | Shared per-pass (M47/M70) | `cargo test -p veyra-style`; `playwright-css-var.mjs` (5/5) + `puppeteer-css-var-bidi.mjs` (5/5) | VERIFIED | |
| `var()` resolution | veyra-style | `computed.rs:201` `resolve_var()` (fallback + cycle guard, depth-limited) | — | `cargo test -p veyra-style`; `playwright-css-var.mjs` (5/5) + `puppeteer-css-var-bidi.mjs` (5/5) | VERIFIED | |
| Inline style (`style` attribute) | veyra-css / veyra-js | `stylesheet.rs:138` `parse_inline_style()`; `style_bindings.rs` live proxy (M95) | — | Gate `puppeteer-element-style-bidi` | IMPLEMENTED | |
| Stylesheet collection (`<link>` / `<style>`, external fetch) | veyra-engine-api | `lib.rs:74` `collect_author_stylesheets_ordered()`, `:3452` application order; external sheets fetched per context | Sheets do not block initial HTML parse (by design, `lib.rs:260`) | Battery + probe runs; `playwright-css-cascade.mjs` (5/5) + `puppeteer-css-cascade-bidi.mjs` (5/5) | IMPLEMENTED | |
| `@media` | veyra-css | `media.rs` (M12); `media_applies` in engine-api | — | `cargo test -p veyra-css`; `cdp-media-query.mjs` (6/6) | VERIFIED | |
| `calc()` | veyra-css | `calc.rs:111` `eval_calc()` (M87) | Tier 1 | Gate `puppeteer-calc-bidi` | IMPLEMENTED | |
| `CSS.supports()` | veyra-js | `css_bindings.rs:1` (M87; full condition grammar M147) | CSS.escape since M194; `@supports` at-rules evaluated since M147 (see row below) | `cargo test -p veyra-js`; gate `puppeteer-five-gaps-bidi` (48/48) | VERIFIED | |
| `@supports` at-rule evaluation (M147) | veyra-css / veyra-js | `css_bindings.rs` `css_supports_condition` + `@supports` rule compiler (M147); `stylesheet.rs:92` serializes `@supports` | Applies / not-applies / and / or / not / `selector()` conditions evaluated against the live style engine | `puppeteer-five-gaps-bidi.mjs` (48/48), `playwright-five-gaps-cdp.mjs` (48/48) | VERIFIED | |
| `@import` | veyra-css | `parser.rs:166` → `CssRule::Import { url, media }` | Parsed only: no fetch/apply path exists in `veyra-engine-api` or `veyra-resource` (grep: zero handlers) | `playwright-css-import.mjs` (3/3) + `puppeteer-css-import-bidi.mjs` (3/3) | VERIFIED | Parsed, never loaded |
| `position: sticky` | veyra-layout | `build.rs:59` — "accepted by validation but not positioned in M3", mapped to `Position::Relative` | Behaves as `relative`, never sticks | `playwright-position-sticky.mjs` (3/3) + `puppeteer-position-sticky-bidi.mjs` (3/3) | VERIFIED | Relative fallback |
| `overflow-wrap` / `break-word` | — | No symbol in `veyra-style` / `veyra-layout` | — | — | NOT_IMPLEMENTED | |
| `<base>` element | — | No `"base"` handling in `veyra-resource/src/scan.rs` or `loader.rs`; `resolve_url()` takes the document URL, not `<base>` | Base URL never applied | — | NOT_IMPLEMENTED | |
| `srcset` | — | `loader.rs:1242` — "`srcset` is not collected in M8" | — | — | NOT_IMPLEMENTED | |
| RTL / bidi text | — | No `writing-mode` / RTL symbols in `veyra-layout` / `veyra-style` | — | — | NOT_IMPLEMENTED | |

## §3. JavaScript runtime — Boa 0.22.0 (`veyra-js`)

Boa itself: `boa_engine 0.22.0` (`Cargo.lock:222`). Boa's own Test262 figure
(95.60%) is Boa's, not Veyra's — Veyra's measured subset is Test262 module-code
581/582 (M10, one failure is a Boa 0.22 bug, not a Veyra bug).

| Feature | Component / crate | Implementation evidence (file + symbol) | Limits | Runnable test | Status | Reason if deferred |
|---|---|---|---|---|---|---|
| Script parsing + execution | veyra-js | `runtime.rs:1364` `BoaRuntime`, `:1859` `eval()`, `:1885` `eval_awaited()` | — | `cargo test -p veyra-js` (463 `#[test]`) | IMPLEMENTED | |
| DOM integration (`install_globals`) | veyra-js | `bindings.rs:7291` `install_globals` | — | Battery | IMPLEMENTED | |
| `addEventListener` / dispatch from JS | veyra-js | `events.rs`; `bindings.rs` | M112: silent in sandbox walk, fires deferred in drain replay; M113: window dispatch reaches main listeners; M121: merged walk — main listeners fire IN the same walk for sandbox dispatch (M111–M113 drain deleted) | Gate `puppeteer-event-handlers-bidi` | VERIFIED | |
| Promise | veyra-js | Boa native; `runtime.rs:438` `await_promise_value()` | — | `cargo test -p veyra-js` | IMPLEMENTED | |
| async / await (+ top-level await) | veyra-js | `eval_awaited`, `call_function_on_start` (`runtime.rs:2061,2189`) | — | `cargo test -p veyra-js` | IMPLEMENTED | |
| ES modules | veyra-js | `loader.rs` `VeyraModuleLoader` (URL-based, cross-origin since M137, CORS-enforced since M142: mode from `crossorigin` / inherited from the importing module, `cors_check_module_fetch` per-hop sticky-taint in `cors.rs`); `runtime.rs` `eval_module()` | Cross-origin modules since M137; M142: CORS-enforced (Fetch §4.10 per-hop, sticky taint; mode `same-origin` default / `include` via `use-credentials`; `anonymous` → `same-origin`; `Origin` sent cross-origin; CORS-before-MIME; failure is `TypeError` with the check message verbatim); M136: import maps (Tier 1 `imports`); M118: module identity per realm (see row below) | `cargo test -p veyra-js` (12 M142 tests); M10 Test262 subset 581/582; gates `puppeteer-cross-origin-modules-bidi.mjs` (19/19), `playwright-cross-origin-modules.mjs` (18/18) | IMPLEMENTED | |
| ES module identity per realm (M118) | veyra-js | `runtime.rs:1815/1840` fresh `VeyraModuleLoader` per runtime (`new`/`new_sandbox`); probes `runtime.rs:5567/5638` | Namespace identity per realm; module body runs once per realm; mutations isolated per realm; cross-realm `===` on namespaces not directly observable | `puppeteer-module-identity-bidi.mjs` (5/5) | VERIFIED | |
| `import.meta.url` | veyra-js | `runtime.rs:3161` — reads back the module URL (test `:6835` `module_import_meta_url_and_resolve`) | `import.meta.resolve` present since M135; import maps since M136 | `cargo test -p veyra-js` | IMPLEMENTED | |
| Timers (`setTimeout` / `setInterval`) | veyra-js | `bindings.rs:8298` `setTimeout`, `:8301` `setInterval`; engine-loop tick (M32); M114 `refresh_now` (`runtime.rs:2965`), `refresh_js_clocks` (`lib.rs:2563`) | M114 CLOSED clock staleness: JS clock refreshed at engine command start; 50 ms timer resolves ~50 ms (main + sandbox) | `puppeteer-timer-clock-bidi.mjs` (5/5) | VERIFIED | |
| `requestAnimationFrame` + `performance.now` | veyra-js | `bindings.rs:8319` `requestAnimationFrame`, `:8337` `performance`; `build_performance` (`:5439`) | — | Gates `cdp-raf-rect.mjs`, `playwright-timing-paint-batch.mjs` + twin (re-run 7 T-20) | VERIFIED | |
| Import maps | veyra-js | `import_map.rs` parse (Tier 1 `imports`: exact + longest-prefix, `null` blocks, per-entry validation); `loader.rs` `resolve_specifier` consults the map; `executor.rs` `collect_import_map` registers the first valid map before any module element | Inline only; `"scopes"` parsed + honored for documents (M173); second/late/external maps ignored + recorded; M139: null-valued PREFIX keys block when the longest match (M136 follow-up) | `puppeteer-import-maps-bidi.mjs` (8/8), `playwright-import-maps.mjs` (8/8); scopes (M173): `puppeteer-import-map-scopes-bidi.mjs` (15/15 discriminating, 18/18 total); `puppeteer-followup-m139-bidi.mjs` (12/12), `playwright-followup-m139.mjs` (12/12) | IMPLEMENTED | |
| `import.meta.resolve` (M135) | veyra-js | `runtime.rs:5824` resolve closure; `loader.rs:30-32` (M135) | Resolves relative/bare specifiers against the module base URL; throws `TypeError` for unresolvable/bare/`data:`/`javascript:` specifiers | `puppeteer-import-meta-resolve-bidi.mjs` (8/8), `playwright-import-meta-resolve.mjs` (8/8) | VERIFIED | |
| `window.onerror` (M128) | veyra-js | `bindings.rs:182` `call_window_onerror` (WHATWG 5-arg report) (M128) | Script errors invoke `window.onerror` + the `error` event on `window`; `pageerror` still fires at the automation level | `puppeteer-window-onerror-bidi.mjs` (7/7), `playwright-window-onerror.mjs` (7/7) | VERIFIED | |
| Mouse click moves focus to the clicked element (M126) | veyra-js | `BoaRuntime::focus_node` (`runtime.rs`); `focus_element` (`bindings.rs:794`) (M126) | `page.click` / JS `.click()` on an input moves `document.activeElement` to it, so keyboard input lands there | `puppeteer-click-focus-bidi.mjs` (9/9), `playwright-click-focus.mjs` (9/9) | VERIFIED | |
| `classList` (M132) | veyra-js | `class_list_bindings.rs` (new module, M132) | Live `DOMTokenList`: add/remove/toggle/contains/replace, `value`, indexed access; same object per element | `puppeteer-class-list-bidi.mjs` (16/16), `playwright-class-list.mjs` (16/16) | VERIFIED | |
| `firstElementChild` (M133) | veyra-js | `bindings.rs` accessor next to `firstChild` (M133) | Returns the first child Element or `null`; `children`/`childNodes`/`firstChild` already existed | `puppeteer-first-element-child-bidi.mjs` (10/10), `playwright-first-element-child.mjs` (10/10) | VERIFIED | |
| DOM serialization via `page.content()` (M129) | veyra-js / veyra-dom | `serialize.rs` `serialize_into`; `bindings.rs` `outerHTML` accessor + `XMLSerializer` (M129) | `page.content()` returns the serialized document on both paths (was: BiDi throw `Uncaught`, CDP literal `"undefined"`) | `puppeteer-page-content-bidi.mjs` (7/7), `playwright-page-content.mjs` (7/7) | VERIFIED | |
| WebAssembly | — | No `WebAssembly` / `WASM` symbol in any crate | — | — | NOT_IMPLEMENTED | |
| `ShadowRealm` | — | No `ShadowRealm` surface in `veyra-js` | — | — | NOT_IMPLEMENTED | |
| `TextEncoder` / `TextDecoder` (M177) | veyra-js | `text_encoding_bindings.rs` new module (M177) over `encoding_rs` 0.8.44: `install_text_encoding` in window + worker scope (`[Exposed=*]`), USVString via `JsString::code_points` (lone surrogate -> U+FFFD), `encodeInto` read in UTF-16 units stopping at code-point boundaries, label via `Encoding::for_label_no_replacement`, `new_decoder_with_bom_removal` / `new_decoder_without_bom_handling` for ignoreBOM | TextEncoder UTF-8 only (`encoding`, `encode`, `encodeInto`); TextDecoder full WHATWG label table + legacy decoders (windows-1252 WHATWG table, shift_jis, utf-16le/be), unknown/replacement label -> RangeError, fatal -> TypeError + reset, BOM stripped unless ignoreBOM, stream:true state across calls, ArrayBuffer/typed-array/DataView inputs with byteOffset; throws are plain JS RangeError/TypeError, never DOMExceptions | `puppeteer-text-encoding-bidi.mjs` (17/17 discriminating, 18/18 total), `playwright-text-encoding.mjs` (17/17 discriminating, 18/18 total) | VERIFIED | Follow-up: TextDecoderStream/TextEncoderStream out (Streams API Tier 2); document charset decoding (M147) not rewired |
| `ResizeObserver` | veyra-js | `resize.rs` registry + ctor + tick delivery after rAF; entry contentRect DOMRectReadOnly + frozen border/content/devicePixel box sizes; engine `tick_js` layouts before tick | Initial async; box options content/border/device-pixel; loop undelivered error event; %-em padding reads 0; no Entry/Size ctors | `playwright-resize-blob.mjs` (14/14), `puppeteer-resize-blob-bidi.mjs` (14/14) | VERIFIED | |

## §4. Resource loading & navigation (`veyra-net`, `veyra-resource`, `veyra-core`, `veyra-engine-api`)

| Feature | Component / crate | Implementation evidence (file + symbol) | Limits | Runnable test | Status | Reason if deferred |
|---|---|---|---|---|---|---|
| URL parsing | veyra-core | `url.rs:21` `VeyraUrl` (scheme/host/port/path/query; `join` for relative resolution) | http(s) only; fragment is part of `VeyraUrl` (M100) and `location.hash` is live (M174); fragment never reaches the loader | `cargo test -p veyra-core` | IMPLEMENTED | |
| HTTP(S) requests (hyper + rustls) | veyra-net | `client.rs:709` `HyperClient`; `HttpsConnector` rustls + webpki-roots, verification on (`:531`) | TLS verification always on (self-signed → verify code 18, by design); redirect handling in `redirect.rs` | `cargo test -p veyra-net` | VERIFIED |  |
| Response handling + caps | veyra-resource | `loader.rs:95` `LoadedResource`, `:145` `ResourceError`, `:298` `ResourceLoader`, `:339` `set_max_resources`, `:343`/`347` byte caps | Body cap 10 MB; resource-count / per-resource / total caps enforced | `cargo test -p veyra-resource`; `raw-network-response-bidi.mjs` | IMPLEMENTED | |
| windows-1252 decoding (M147) | veyra-net | `decode.rs:10` — bytes that are not valid UTF-8 fall back to windows-1252 (WHATWG table); charset labels `windows-1252`/`iso-8859-1`/`utf-8`/`us-ascii`; HTML with no charset defaults to windows-1252 | Fallback decoding only; no `TextDecoder` API (see §3) | `playwright-windows1252-cdp.mjs` (6/6) | VERIFIED | |
| Document loading | veyra-engine-api | `lib.rs:719` `load_html_in_active` | Synchronous loading (no streaming parser) | Battery + probe runs | VERIFIED |  |
| Stylesheet loading (external) | veyra-resource | Batch-1 subresource fetch (`engine-api lib.rs:726`); `@import` excluded (see §2) | Sheets do not block parse | Battery + probe runs | IMPLEMENTED | |
| Script loading (classic + module) | veyra-resource / veyra-js | `loader.rs` + `VeyraModuleLoader` | Synchronous; no `async`/`defer` semantics audited | Battery | IMPLEMENTED | |
| Concurrent subresource fetch (cap 6) | veyra-resource | M44 (batch fetch) | — | Probe runs (Wikipedia goto); `playwright-fetch-cap.mjs` (2/2; maxActive 6 observed) | VERIFIED | |
| Preload scanning (byte-level HTML) | veyra-resource | `scan.rs` (M46) | — | Battery | IMPLEMENTED | |
| Preload scripts run in registration order across realms (M115) | veyra-engine-api / veyra-bidi | `lib.rs:2475` `run_scripts()`; WD §7.6.2 (live spec, parent-verified) | Registration order across realms, each script in its own realm; cross-SESSION order still global (named follow-up → M117) | `puppeteer-run-scripts-order-bidi.mjs` (8/8) | VERIFIED | |
| Session-scoped preload scripts (M117) | veyra-engine-api / veyra-bidi | `lib.rs:525` `InitScriptOwner` (`Global`/`Session`); `:2970` `add_init_script`; `:3007`/`:3023` prune | Session scripts pruned on session end/close; cross-session order still global (named follow-up) | `raw-session-preload-bidi.mjs` (6 assertions) | VERIFIED | |
| HTTP cache (memory) + `setCacheBehavior` | veyra-net / veyra-bidi | `cache.rs`; BiDi `network.setCacheBehavior` (`dispatch.rs:179`); CDP `Network.setCacheDisabled` (`server.rs:4212`) | ImageCache 32 MiB cap (M47); `network.setCacheDisabled` is deliberately NOT a BiDi command (spec has none — `dispatch.rs:176`) | Gates `puppeteer-network-cache-bidi.mjs`, `raw-network-cache-bidi.mjs` | IMPLEMENTED | |
| Cookies (jar, partitioned per context) | veyra-net | `cookies.rs:140` `CookieJar`, `:251` `store()`, `:274` `header_for()` | 1,024 cookies/jar cap (M47) | Gates `puppeteer-network-auth-bidi.mjs`, `raw-network-auth-bidi.mjs` | IMPLEMENTED | |
| Request interception (continue/fulfill/abort) | veyra-resource | `intercept.rs:41` `InterceptPhase`, `:106` `InterceptDecision`; BiDi `network.addIntercept` etc. | Pause is a consumption gate, not streaming (body already downloaded at pause — M61) | Gates `cdp-intercept.mjs`, `puppeteer-network-intercept-bidi.mjs` | IMPLEMENTED | |
| Auth (Basic + Digest) | veyra-resource | `intercept.rs:342` `parse_auth_challenges()`; `digest_auth.rs` (M68, md-5 + sha2) | — | Gates `puppeteer-network-auth-bidi.mjs`, `raw-network-auth-bidi.mjs` | IMPLEMENTED | |
| Navigation + history (back/forward/go/pushState/replaceState) | veyra-engine-api / veyra-core | `core/history.rs`; `lib.rs:306` history entries; JS `history` object (`bindings.rs:5102`, M52/M57); fragment-only push (M104) | Engine-level history + bfcache Tier 1 (M181) live here; JS History API surface is the §5 row; bfcache claim itself is the dedicated row below. Reload always fresh; full spec eligibility not implemented (pinned re-run 7 T-08) | Gates `cdp-history.mjs`, `puppeteer-traverse-history-bidi.mjs`, `playwright-bfcache.mjs` + twin (13/13 both drivers) | IMPLEMENTED | |
| bfcache (back/forward cache) Tier 1 (M181) | veyra-engine-api | `bfcache.rs` park (Document, TabJs) per history entry, cap 2/tab LRU (M181) | Restore without re-parse/re-run; pagehide/pageshow + PageTransitionEvent; timers frozen while parked; reload always fresh; popstate unchanged; full spec eligibility not implemented (documented deviation) | `playwright-bfcache.mjs` (13/13), `puppeteer-bfcache-bidi.mjs` (13/13) | PARTIAL | Tier 1 only |
| CORS | — | `cors.rs` — safelist predicates, §4.10 check, preflight build/validate + cache (`SharedDocState.preflight_cache`), response-header filter; `bindings.rs` `fetch_binding()`; `veyra-net` credentials channel (M140): `CredentialsMode` (`veyra-core/src/credentials.rs`), `FetchCredentials` + `cookies_allowed` (`client.rs`), `FetchHook` 5th param, `fetch_api` threading | CORS Tier 1 (M138) for `fetch()` ONLY: `mode`/`credentials`, `Origin`, preflight (+ cache, 5 s default), CORS check, `Response.type` basic/cors, header filtering. M139: the preflight response itself is CORS-checked (`Allow-Origin` + credentials — M138 §7.4 follow-up). M140: credentials are now REAL for `fetch()` — `omit` never attaches, `same-origin` (default) attaches only while the fetch is untainted (sticky taint per the live Fetch Standard §4.1 step 12 + §4.6 step 3: a cross-origin hop never re-attaches, even redirecting back to the document origin), `include` always attaches, preflights always `omit`; XHR `withCredentials` → `Include` cross-origin (M151, Tier 3); module loader CORS built (M142, Tier 2); `no-cors`/opaque built (M151, Tier 3); M152 follow-up: `Response.redirected` + `Response.clone()` built, XHR `setRequestHeader` forbidden names silently dropped, M144 §5.3 CLOSED as a non-gap (no code; pinned by cors-fetch gate check 32/31, DEFAULT credentials — the plan's `include`-mode R6 expectation was wrong, engine right) | Gates M138 + M140 + M142 + M151 + M152 (`puppeteer-credentials-bidi.mjs` 9/9, `playwright-credentials.mjs` 9/9; `puppeteer-cross-origin-modules-bidi.mjs` 19/19, `playwright-cross-origin-modules.mjs` 18/18; `puppeteer-cors-fetch-bidi.mjs` 32/32, `playwright-cors-fetch.mjs` 31/31; `puppeteer-xhr-bidi.mjs` 92 assertions, `cdp-xhr.mjs` 92 assertions, all OK) | IMPLEMENTED | |
| Keep-alive pool reuse after idle (M123) | veyra-net | `client.rs` pool hygiene (idle timeout) + retry on send (M123) | First navigation to the same host after idle no longer fails with `SendRequest` on a dead pooled connection; retry succeeds | `puppeteer-stale-keepalive-bidi.mjs` (8/8); audit repro `autocompat-stale-keepalive.mjs` (7/7 both paths) | VERIFIED | |
| Credentials channel for `fetch()` / XHR (M140) | veyra-net / veyra-core | `CredentialsMode` (`veyra-core/src/credentials.rs`); `ClientState::fetch_async` (`client.rs:848`); `CookieJar::header_for` (`cookies.rs:274`) (M140) | `omit` never attaches cookies; `same-origin` (default) attaches only while untainted (sticky taint, redirect-back never re-attaches); `include` always attaches; preflights always `omit`; XHR `withCredentials` → `Include` (same-origin-only) | `puppeteer-credentials-bidi.mjs` (9/9), `playwright-credentials.mjs` (9/9) | VERIFIED | |
| Redirect header hygiene, Fetch §4.5 steps 12+13 (M145) | veyra-net / veyra-js | `client.rs` redirect handling; `cors.rs` `is_cors_safelisted_header` (M145) | Non-safelist headers (e.g. `Authorization`) stripped on cross-origin redirect hops; 303 (and 301/302 with POST bodies) becomes GET | `puppeteer-cors-fetch-bidi.mjs` (18/18), `playwright-cors-fetch.mjs` (17/17) | VERIFIED | |
| HTTP/3, proxy | — | No proxy/HTTP-3 symbols in `veyra-net` (plain `HttpConnector` + rustls) | — | — | NOT_IMPLEMENTED | |
| Service worker | — | Only `Network.setBypassServiceWorker` no-op (`server.rs:4255`, M42 F1) | — | — | NOT_IMPLEMENTED | |
| `blob:` URLs / `URL.createObjectURL` | veyra-js | `blob_bindings.rs` registry in SharedDocState (per-tab, worker-shared); URL statics window+worker; fetch/XHR intercept | fetch/XHR GET/HEAD only, MIME from blob type, revoke/unknown honest failure; dynamic img/script/link loading does not exist (any scheme) — pinned no-load; worker fetch absent (pre-M198) | `playwright-resize-blob.mjs` (14/14), `puppeteer-resize-blob-bidi.mjs` (14/14) | VERIFIED | |

## §5. Browser APIs (`veyra-js`)

| Feature | Component / crate | Implementation evidence (file + symbol) | Limits | Runnable test | Status | Reason if deferred |
|---|---|---|---|---|---|---|
| `URL` | veyra-js | `bindings.rs:4442` `URL` ctor, `:7929` install | — | Gates `cdp-fetch-companions.mjs` + `puppeteer-fetch-companions-bidi.mjs` | VERIFIED | |
| `URL.href` includes the fragment (M124) | veyra-js | `bindings.rs` `build_url_proto`, `to_display()` (`veyra-core/src/url.rs:36`) (M124) | `new URL('https://example.com/p?q=1#frag').href` keeps `#frag`; `.hash` already correct | `puppeteer-url-href-bidi.mjs` (9/9), `playwright-url-href.mjs` (9/9) | VERIFIED | |
| `URLSearchParams` | veyra-js | `url_search_params.rs:1` (M83) | — | Gates `cdp-fetch-companions.mjs` + `puppeteer-fetch-companions-bidi.mjs` | VERIFIED | |
| History API (`back/forward/go/pushState/replaceState`) | veyra-js | `bindings.rs:27` header; `:5218` `pushState`, `:5237` shared body (M57) | State survives per-tab; fragment preserved (M100/M174); hash setter is async (pinned re-run 7 T-04) | Gates `cdp-history-js.mjs`, `puppeteer-traverse-history-bidi.mjs` | VERIFIED | |
| `location.pathname` / `history.length` / `history.state` sync after `pushState` (M160) | veyra-js / veyra-engine-api | `runtime.rs:957` `fold_history_action`, `:1198` `history_index` cell (M160) | Sync fold in `push_or_replace_state`; negctl 4/10 — the 6 failing checks are exactly the new sync behaviour, 6/7/8/10 pass by design (old async behaviour pinned) | `playwright-location-pushstate-sync.mjs` (10/10), `puppeteer-location-pushstate-sync-bidi.mjs` (10/10) | VERIFIED | |
| `fetch()` (+ POST) | veyra-js | `bindings.rs:4753` `fetch_binding()`; POST via `FetchHook` (M65); CORS Tier 1 (M138) + credentials channel (M140); no-cors opaque (M151); `redirected`/`clone()` (M152, see rows below) | Cross-origin via CORS (Tier 1); `mode: 'no-cors'` → opaque filtered response (M151, see row below); default content-type `text/plain;charset=UTF-8`; body cap 10 MB | Gates M65, M138, M140, M151, M152 (`puppeteer-cors-fetch-bidi.mjs` 32/32, `playwright-cors-fetch.mjs` 31/31) | VERIFIED | |
| `fetch()` mode `no-cors` → opaque (M151) | veyra-js | `bindings.rs:4787` `Opaque` filtered response (Fetch §2.2.6); `cors.rs:475` `maybe_preflight` shared helper (M151) | Cross-origin no-cors resolves `opaque` (type `"opaque"`, status 0, `ok` false, `url` `""`, empty headers, null body, no CORS check on the response); same-origin no-cors resolves `basic` with body+headers intact; non-safelisted method / `redirect: "manual"` → TypeError; `request-no-cors` header guard (name, VALUE) | `puppeteer-cors-fetch-bidi.mjs` (32/32), `playwright-cors-fetch.mjs` (31/31) | VERIFIED | |
| `Response.redirected` (M152) | veyra-js | `bindings.rs:388` `FetchResult.redirected: bool` (Fetch §5.5); `:4869` `build_response_object` | `false` for direct fetches; `true` after a redirect chain (url is the final URL); opaque responses always `false` | `puppeteer-cors-fetch-bidi.mjs` (32/32), `playwright-cors-fetch.mjs` (31/31) | VERIFIED | |
| `Response.clone()` (M152) | veyra-js | `bindings.rs:4807` `set_method "clone"`; `:4822` shared `build_response_object`; `:4797` clone copies body/status/url/type/redirected/headers | Fresh `Headers` object per clone; clone of clone works; opaque clone stays opaque (`type` opaque, status 0, `url` `''`, `redirected` false) | `puppeteer-cors-fetch-bidi.mjs` (32/32), `playwright-cors-fetch.mjs` (31/31) | VERIFIED | |
| `Headers` — `set`/`append`/`delete` + constructor (M166) | veyra-js | `headers.rs:1` new module (M166): pure core `append_to_list`/:186, `set_in_list`/:207, `delete_from_list`/:229, `get_from_list`/:250, `sort_and_combine`/:293; Boa surface `make_headers_object`/:400, `build_headers_proto`/:430, ctor/:787; `bindings.rs:6640` `make_headers` delegate (Immutable), `:10581` proto, `:11059` install; `is_valid_token` moved `xhr_bindings.rs:186` → `headers.rs:67` (D1) | Ctor from record / sequence of 2-pairs / Headers instance (copy via iteration view); `set` replaces all values; `append` combines with `", "`; `delete` removes all; invalid name/value → `TypeError`; response headers guard `immutable` (all three mutators throw); `get` combines ALL values incl. `set-cookie` (live Fetch §2.2 — plan §0.1.1 premise corrected); iteration = sort-and-combine, `set-cookie` one entry per value; `getSetCookie()` raw values; `fetch()` init accepts a Headers instance (verbatim copy) | `puppeteer-headers-bidi.mjs` (14/14) | VERIFIED | |
| `Response.bodyUsed` (M167) | veyra-js | `bindings.rs:6432` `try_consume` (pure Rust, no Boa) + `try_consume_this`/:6412; `bodyUsed` get-only accessor `build_response_proto`/:6696; `build_response_object`/:6820 (`used: Cell::new(false)`); `make_response` Opaque arm/:6940 -> `None` | `bodyUsed` false fresh; `text()`/`json()` consume (second consume rejects `TypeError` "already used"); invalid-JSON `json()` rejects `SyntaxError` AND marks used (consume before parse, Fetch §5.3); `clone()` after consume throws `TypeError` sync (Fetch §5.5 step 1 — closes the M152 eval §5.2 deviation); clone-before-consume works, clone stays unused, original stays readable; opaque `text()` resolves `""` + stays unused (null-body rule, Fetch §5.3 consume-body step 5) | `puppeteer-bodyused-bidi.mjs` (14/14) | VERIFIED | |
| Conditional `X-HTTP-Method*` forbidden rule + cache-hit `redirected === false` (M168) | veyra-js | `cors.rs:209` `is_forbidden_method` (CONNECT/TRACE/TRACK, byte-case-insensitive, Fetch §2.2.1); `:228` `get_decode_split` (quote-aware comma split, quotes kept, empties kept — Fetch §2.2.2); `:275` `is_forbidden_request_header` (name, VALUE) pair predicate; `:299` value-aware `strip_forbidden_headers`; `xhr_bindings.rs:610` set-time check (value-aware, after the SyntaxError checks); `bindings.rs:7283` fetch + `xhr_bindings.rs:747` XHR send paths unchanged (same strip signature) | `X-HTTP-Method(-Override)` / `X-Method-Override` with a forbidden method value (TRACE/CONNECT/TRACK, any case, any item of a comma list) is silently dropped at XHR set-time AND at fetch/XHR send-time; non-forbidden values (DELETE/GET/FOO) survive; a quoted `"TRACE"` is SENT (get/decode/split keeps the quotes — live .bs text, plan check 10 corrected); cache-hit `redirected === false` (fresh hit + 304 revalidation, Fetch §4.6 step 12); redirect-then-304 cannot occur (engine never revalidates a redirect target — documented follow-up, check 18 dropped) | `puppeteer-xhttp-method-bidi.mjs` (17/17) | VERIFIED | |
| `Request` / `Response` constructors + statics, `fetch(Request)` (M170) | veyra-js | `request_bindings.rs` new module (M170): `construct_request`, `build_request_object`, `build_request_constructor` (proto looked up from refs at call time — M169 rule, no `JsObject` captured in a `make_native` closure); `bindings.rs:7206` `build_response_constructor`, `:7354` `install_response` (defined M166, first called M170 at :11867), `:11868` `install_request`; `headers.rs:304–305` guard arms call the single `cors.rs` `is_forbidden_request_header` predicate (M166 D3 closed); `shared_body.rs:36` `extract_request_body` reused | Request ctor: string/Request input, init validation (window non-null → TypeError, mode `navigate` → TypeError, forbidden methods → TypeError, GET/HEAD + body → TypeError, no-cors + non-safelisted method → TypeError, init.headers REPLACE input headers, signal is the same object — D3 approximation, no dependent-signal composition); Response ctor + `error()` / `redirect()` / `json()` statics + `blob()` / `arrayBuffer()`; `fetch(Request)` + init overrides; `redirect: "error"/"manual"` stored, not honored (D1); USP Content-Type has no `;charset=UTF-8` (D5, shared with shipped `fetch()`); URL parser accepts a space in the host (pre-existing, §5.14) | `puppeteer-request-response-bidi.mjs` (28/28) | VERIFIED | Follow-ups: D1/D2/D5, §5.14 parser |
| `lastElementChild` / `childElementCount` / `previousElementSibling` / `nextElementSibling` (M171) | veyra-js | `bindings.rs` Node-proto accessors next to `firstElementChild` (M133): `lastElementChild` rev-find element, `childElementCount` filter-count (`BoaValue::from(n as f64)`), sibling pair loops the all-node `previous_sibling` / `next_sibling` helpers (`node.rs:536` / `:547`) until an element | Live reads, identity via `wrap_node`; text / comment siblings skipped; null at the edges; detached node reads null; text / comment nodes read the pair (CharacterData, DOM §4.2.7); `document.lastElementChild === documentElement`, `document.childElementCount === 1`; D1: sibling pair on the Node proto over-exposes Document / DocumentType (values pinned: document null both ways, doctype prev null / next `documentElement`) — a CharacterData-proto split would break the pinned `cdp-node-global` text-proto check | `puppeteer-sibling-family-bidi.mjs` (18/18) | VERIFIED | Follow-up: D1 (CharacterData proto) |
| `navigator` in dedicated workers (`WorkerNavigator`) + `Headers` in workers (M172) | veyra-js | `worker_bindings.rs` `build_worker_navigator` (M172): plain object, getter-only accessors — `userAgent` the ONE shared `VEYRA_USER_AGENT`, `platform` host-derived `navigator_platform()` (now `pub(crate)`), `appVersion` `""` per the spec getter steps, legacy constants `appCodeName` / `appName` / `product`, `hardwareConcurrency` `available_parallelism` fallback 1, `onLine` true; `install_headers` in `install_worker_globals` (proto built + stored in `__veyra_refs` first, the M139 pattern) | Live reads, UA byte-identical to the page UA; `language` / `languages` / `userAgentData` / `maxTouchPoints` / `clipboard` / `productSub` / `vendor` / `vendorSub` absent (gate-pinned); `Headers` standalone get/set/append/delete + iteration; D1: no `WorkerNavigator` constructor/prototype | `puppeteer-worker-navigator-bidi.mjs` (18/18) | VERIFIED | Follow-up: main-realm `onLine` + legacy `NavigatorID` members missing; `WorkerLocation` unqueued |
| Import-map `"scopes"` + worker import maps (M173) | veyra-js | `import_map.rs` `scopes` field (scope-prefix URL -> specifier map, longest-prefix first); `lookup(specifier, referrer)` most-specific matching scope first, then top-level `"imports"`; `null` in a scope blocks with NO fallback; `loader.rs` `VeyraModuleLoader::new_worker` returns `None` from `import_map()` (the M136 section 5.5 correction - workers never see the document map); scopes-only maps valid | Scoped resolution is referrer-dependent (same specifier, different referrer, different URL); exact scope-prefix match; invalid scope keys / non-object scope values skipped; `import.meta.resolve` scope-aware; worker bare imports throw `TypeError` "bare specifier not supported (no import maps)"; worker relative imports still resolve; D1: the M172 binary leaked the document map into workers via shared `SharedDocState` (fixed by the worker-loader gate, not by touching shared state) | `puppeteer-import-map-scopes-bidi.mjs` (15/15 discriminating, 18/18 total) | VERIFIED | Follow-up: worker import maps are a deliberate non-gap (HTML section 8.1.5.1 step 5 Window gate); multiple maps / URL-like keys / "integrity" still out |
| `location.hash` setter + `assign` / `replace` / `reload` (M174) | veyra-js / veyra-engine-api | `url.rs` `encode_fragment` (URL fragment percent-encode set); `bindings.rs` `set_hash` (strip one `#`, step-8 bailout when unchanged, empty not special-cased), `location_navigate` helper, `assign` / `replace` / `reload` methods; `runtime.rs` `NavigateAction.replace`, `ReloadAction`, `queue_reload`; `lib.rs` `apply_fragment_only(tab, href, replace)` + `navigate_with_body_replace` + reload drain via `reload_with_loader` | hash set pushes + fires hashchange; replace fragment-only swaps entry in place + hashchange; replace full document keeps length, back() lands before replaced entry; reload re-runs document, no push, no hashchange, fragment preserved; assign byte-identical href is a no-op (M125 deviation carried); `http://` throws SyntaxError; javascript: never queues | `puppeteer-location-hash-reload-bidi.mjs` (15/15 discriminating, 16/16 total), `playwright-location-hash-reload.mjs` (15/15 discriminating, 16/16 total) | VERIFIED | Follow-up: URL parser accepts space in host (`http://bad url` parses instead of throwing — M170 open item); fragment scrolling not implemented |
| `ErrorEvent` + `DOMException` constructors, `window.onerror` real ErrorEvent, `window.reportError`, worker `onerror` (M175) | veyra-js / veyra-engine-api | `bindings.rs` `dom_exception_code` (25-name legacy table), `construct_dom_exception` / `throw_dom_exception` / `named_error` route DOMException names to real DOMExceptions, `build_error_event_proto` / `build_dom_exception_proto` (NOT chained to Error.prototype; brand-checked getters; `code` computed from name), `reportError` global; `events.rs` `dispatch_error_event` (shared core), `exception_message` (bare message per §8.1.4.6), `report_error_event`; `worker_bindings.rs` worker ErrorEvent + DOMException; `lib.rs` `bare_worker_error_message` (strip Boa formatted display to bare message) | ErrorEvent defaults + init round-trip, readonly attrs, bubbles/cancelable; DOMException defaults (name "Error", code 0), 25-name table + constants, instanceof DOMException true / Error false; uncaught load throw dispatches real ErrorEvent (message bare, filename page URL, lineno/colno, error identity, cancelable); onerror return true cancels; reportError fires with message + same object, positions 0; converted throws keep message text verbatim (insertCell IndexSizeError, classList InvalidCharacterError, outerHTML NoModificationAllowedError, xpath NamespaceError, abort AbortError); worker throw dispatches ErrorEvent with message only | `puppeteer-error-event-dom-exception-bidi.mjs` (20/20 discriminating, 21/21 total), `playwright-error-event-dom-exception.mjs` (20/20 discriminating, 21/21 total) | VERIFIED | Follow-up: timer/inline-handler throws never reach `report_window_error` (gap-chain item 20); DOMException stack out of scope; structured-clone since M197 |
| Timer / inline-handler / listener throws via `window.onerror` (M176) | veyra-js | `bindings.rs` `call_stored_callback_thrown` (thrown Boa value preserved at the callback seam, `as_opaque` pattern); `events.rs` `record_and_report_callback_error` (one helper: record script error exactly once, worker realms record-only, else report through `call_window_onerror`/`dispatch_error_event`) | Uncaught throws from setTimeout/setInterval, rAF, queueMicrotask, element/body inline handlers, addEventListener listeners (node/window/merged walks), and the other stored-callback dispatchers (XHR/WebSocket/IndexedDB/FileReader/AbortSignal/Worker-object/IntersectionObserver/MutationObserver) fire the window `error` event: real ErrorEvent, bare message, identical thrown object, cancelable, 5-arg onerror, return-true cancels; interval keeps firing; dispatch continues after a listener throw; throwing onerror/error listener never re-dispatches; worker timer throws surface exactly once inside the worker (record-only + `report_worker_errors` diff); exactly one driver pageerror per throw | `puppeteer-timer-handler-error-bidi.mjs` (12/12 discriminating, 16/16 total), `playwright-timer-handler-error.mjs` (12/12 discriminating, 16/16 total) | VERIFIED | Follow-up: promise job throws / unhandledrejection out (D3); per-callback filenames out (D2: filename is document URL) |
| Fragment percent-encode set (M183) | veyra-core | `url.rs` `encode_fragment` WHATWG fragment set (M183 fix of M174 A1 over-encode) | `#` and sub-delims stay literal in `location.hash` | `playwright-encode-fragment.mjs` (6/6), `puppeteer-encode-fragment-bidi.mjs` (6/6) | VERIFIED | |
| `frameLocator` resolve + click/fill (M184) | veyra-devtools / veyra-bidi | CDP `DOM.getFrameOwner` (CDP 92→93) + frame-routed input (M184) | Child external CSS not applied; touch/wheel not frame-routed; child paint not composited | `playwright-framelocator.mjs` (6/6), `puppeteer-framelocator-bidi.mjs` (4/4); nested frameLocator CDP fixed M190: `playwright-framelocator-depth.mjs` (9/9) + `puppeteer-framelocator-depth-bidi.mjs` (6/6) | VERIFIED | M184 + M190 nested |
| `window.postMessage` antar frame (M191) | veyra-js | `frame_bindings.rs` `do_post_message` + `FrameRegistry::pending_messages` drain di tick target realm | Tier 1: parent/child/top/nested/sibling, same+cross origin, targetOrigin `*`/`/`/persis (mismatch drop), async task setelah microtask, MessageEvent data/origin/source identity; clone spek penuh sejak M196 (dulu subset IDB), transfer diabaikan; MessageChannel since M193 (own row) | `playwright-postmessage.mjs` (16/16) + `puppeteer-postmessage-bidi.mjs` (16/16), negctl M190 0 lolos | VERIFIED | Gate-verified M191 |
| Playwright 1.66 background page (M192) | veyra-devtools / veyra-core / veyra-js | `Target.createTarget background` + `Browser::foreground_tab_id` + `document.visibilityState`/`hidden` engine-synced; `Target.activateTarget` baru | `newPage({background:true})` tidak mencuri foreground (hidden sejak load), bringToFront/activateTarget flip; tanpa `visibilitychange` event | `playwright-background-page.mjs` (8/8), negctl M191 2/8 | VERIFIED | Gate-verified M192; pin playwright-core 1.66.0 |
| `structuredClone` + `MessageChannel`/`MessagePort` (M193) | veyra-js | `message_channel_bindings.rs` + `FrameRegistry::ports` (owner host_id + generation), transfer via window/port postMessage, drain di tick owner realm | Tier 1: clone spek penuh sejak M196 (dulu subset IDB), transfer ArrayBuffer neuter, port transfer antar frame + reply, queue-disabled sampai start/onmessage, close disentangle, sender neutered (generation); structuredClone transfer port DataCloneError; tanpa BroadcastChannel/onmessageerror | `playwright-structured-clone-message-channel.mjs` (13/13) + `puppeteer-structured-clone-message-channel-bidi.mjs` (13/13), negctl M192 0 lolos | VERIFIED | Gate-verified M193 |
| `CSS.escape` + `unhandledrejection`/`rejectionhandled` + `Symbol.toStringTag` sweep + `reportError` filename (M194) | veyra-js | `css_bindings.rs` css_escape; `rejection_bindings.rs` + Boa HostHooks tracker + tick pump; `bindings.rs` install_to_string_tags; `events.rs` stack_position | CSS.escape serialize-identifier window+worker, arity TypeError; PromiseRejectionEvent promise/reason, handler-before-notify cancels, rejectionhandled late, worker realm; tag host family (text node [object Node] pin); reportError filename dari stack frame pertama | `playwright-small-batch-rerun8.mjs` (13/13) + `puppeteer-small-batch-rerun8-bidi.mjs` (13/13), negctl M193 0 lolos | VERIFIED | Gate-verified M194 |
| Worker throw isolation (M185) | veyra-js | Worker uncaught throw / `reportError` dispatch cancelable `ErrorEvent`, parent context survives (M185, issue 111 closed) | — | `playwright-error-surface.mjs` (8/8), `puppeteer-error-surface-bidi.mjs` (8/8) | VERIFIED | |
| `cloneNode` / `append` / `prepend` (M186) | veyra-js | Node clone (shallow/deep) + ParentNode append/prepend (M186) | — | `playwright-clonenode.mjs` (10/10), `puppeteer-clonenode-bidi.mjs` (10/10) | VERIFIED | |
| Event deviations bundle (M187) | veyra-js / veyra-dom | `eventPhase`+constants, `stopImmediatePropagation`, spec `stopPropagation`, passive `preventDefault` no-op, `composedPath` window/non-node, `isTrusted`/`timeStamp`, legacy `srcElement`/`cancelBubble`/`returnValue` (M187) | `timeStamp` origin = first event; passive IndexedDB not enforced; subclass phase constants absent | `playwright-event-deviations.mjs` (14/14), `puppeteer-event-deviations-bidi.mjs` (14/14) | VERIFIED | |
| `isSecureContext` + `document.timeline` (M188) | veyra-js | `isSecureContext` window+worker, `document.timeline.currentTime` (M188); `@supports` evaluated since M147, `innerText` hidden since M48 (pinned, not gaps) | — | `playwright-small-batch.mjs` (10/10), `puppeteer-small-batch-bidi.mjs` (10/10) | VERIFIED | |
| Range mutation + `Selection.setBaseAndExtent` (M189) | veyra-js | `cloneContents`/`extractContents`/`deleteContents`/`insertNode`/`surroundContents` + `setBaseAndExtent`; `compare_points` ancestor-offset bug since M54 fixed (M189) | Range since M54, Selection since M58 — mutation surface new M189 | `playwright-range-mutation.mjs` (12/12), `puppeteer-range-mutation-bidi.mjs` (12/12) | VERIFIED | |
| `XMLHttpRequest` (async) | veyra-js | `xhr_bindings.rs:1294` `install_xml_http_request()` (M81); cross-origin via real CORS (M151): `xhr_bindings.rs:722` mode `"cors"`, `:748` `maybe_preflight`; M152 `setRequestHeader` forbidden rejection (`:611` XHR §3.5.2 step 5) | Async Tier 1 + cross-origin over real CORS (M151): preflight iff unsafe method/headers (shared cache with `fetch()`), `Origin` on the tainted hop, credentials `Include` iff `withCredentials`, response headers CORS-filtered; failure shape identical to same-origin rejection (`error` + `loadend`, status 0); sync `send()` always throws (deliberate); M152: forbidden `setRequestHeader` names are silently dropped (Cookie/Origin/DNT never sent), other names sent | `puppeteer-xhr-bidi.mjs` (92 assertions, all OK), `cdp-xhr.mjs` (92 assertions, all OK) | VERIFIED | |
| `XMLHttpRequestUpload` + `ProgressEvent` (M169) | veyra-js | `xhr_bindings.rs` upload object (lazy, same object every access, refs `__xhr_upload_<id>`, 7 `on*` handlers, `new` throws Illegal constructor); `ProgressEvent` global (ctor + read-only `loaded`/`total`/`lengthComputable`); upload sequence in the delivery job; `force_preflight = upload_has_listeners` in the XHR cross-origin arm | Upload `progress`/`load`/`error`/`abort`/`timeout`/`loadend` fire in the delivery job; one `progress` per send (no ~50 ms chunk throttle, live-text L1460 unimplemented); loadstart fires in the delivery job, not synchronously in `send()` (spec deviation, gate-pinned); post-transmission errors fire upload `error`+`loadend` for every error outcome (live text fires them only while upload-complete is false — follow-up); no download `progress`, no `initProgressEvent`, no XHR `timeout` enforcement | `puppeteer-xhr-upload-bidi.mjs` (17/17) | VERIFIED | Follow-ups: loadstart-synchronous-in-send, post-transmission error stage, download progress, initProgressEvent, timeout |
| `localStorage` | veyra-js | `storage.rs:46` `Store`, `:135` `StorageMaps`, Proxy binding (M49) | Per (context, origin); 5 MiB quota | Gates `cdp-storage.mjs`, `playwright-storage-quota.mjs` + twin (re-run 7 T-16) | VERIFIED | |
| `sessionStorage` | veyra-js | `storage.rs:147` `local_store` / session store | Per (tab, origin); 5 MiB quota | Gates `cdp-storage.mjs`, `playwright-storage-quota.mjs` + twin (re-run 7 T-16) | VERIFIED | |
| `IndexedDB` | veyra-js | `indexed_db.rs`, `indexed_db_bindings.rs:1358` factory (M51) | Real per-context+origin store; cursor `advance()`/`delete()`/`update()`, `onversionchange`, `deleteObjectStore` scope not audited in this task; no `DOMException` — errors are `TypeError` with the spec name in the message (M24 precedent) | Gates M51; `playwright-indexeddb-data-plane.mjs` (10/10) + `puppeteer-indexeddb-data-plane-bidi.mjs` (10/10) | VERIFIED | Cursor edges unaudited |
| `WebSocket` | veyra-js | `ws_bindings.rs` `install_web_socket()` (M82, `ws_client.rs`); binary frames M178 (`WsInbound::Binary(Vec<u8>)` / `WsOutbound::Binary`) | Text + binary: incoming binary delivered as `Blob`/`ArrayBuffer` per `binaryType`, `send()` accepts Blob/ArrayBuffer/typed arrays/DataView, `bufferedAmount` shared byte counter; no extensions/permessage-deflate; no worker-scope WebSocket | `puppeteer-websocket-bidi.mjs` + `cdp-websocket.mjs` (M82, binary delivery since M178); `puppeteer-websocket-binary-bidi.mjs` (12/12 discriminating, 13/13 total), `playwright-websocket-binary.mjs` (12/12 discriminating, 13/13 total) | VERIFIED | Extensions + worker WebSocket out |
| `Worker` (`new Worker()`, worker realms) (M120) | veyra-js / veyra-bidi | `bindings.rs:8160` `Worker`; `dispatch.rs:582` `realm-worker-<n>` | Same-thread (Boa `Context` `!Send`); `postMessage` structured clone sejak M197; `fetch`/`importScripts`/nested worker out of Tier 1; M139: `XMLSerializer` constructor in worker scope (constructs; `serializeToString` can only see non-nodes — no DOM in workers, real node serialization needs DOM in workers) | `puppeteer-worker-realms-bidi.mjs` (6/6) + `raw-worker-realms-bidi.mjs` (6/6) + `playwright-worker-cdp.mjs` (4/4); `puppeteer-followup-m139-bidi.mjs` (12/12), `playwright-followup-m139.mjs` (12/12) | VERIFIED | |
| `crypto.getRandomValues` / `randomUUID` | veyra-js | `crypto_bindings.rs:1` (M84) | `subtle` + `randomUUID` gated on secure context (https or loopback); `getRandomValues` ungated | Gate `puppeteer-crypto-bidi` | VERIFIED | |
| `crypto.subtle.digest` | veyra-js | `crypto_bindings.rs` (M84 Tier 2) | sha2-based; same SecureContext gating | Gate `puppeteer-crypto-bidi` | IMPLEMENTED | |
| Canvas 2D | veyra-js | `canvas_bindings.rs:1` (M85); `getContext('2d')` (`:544`) | Tier 1; `getContext('webgl')` returns `null` (no WebGL) | Gate `puppeteer-canvas-bidi` | IMPLEMENTED | |
| SVG element creation (`createElementNS`) | veyra-js | `bindings.rs:1054` (M86); `names.rs` validation | Creation + namespace validation only; SVG layout/paint not audited | `cargo test -p veyra-js`; `puppeteer-svg-bidi.mjs` / `cdp-svg.mjs` | IMPLEMENTED | |
| `FormData` | veyra-js | `form_data.rs:535` `install_form_data()` (M83) | — | Gates `cdp-fetch-companions.mjs` + `puppeteer-fetch-companions-bidi.mjs` | VERIFIED | |
| `Blob` | veyra-js | `blob_bindings.rs:329` `install_blob()` (M83); `arrayBuffer()` supported | `blob:` URLs since M198 (own row) | Gates `cdp-fetch-companions.mjs` + `puppeteer-fetch-companions-bidi.mjs` | VERIFIED | |
| `File` / `FileList` / `input.files` (M195) | veyra-js | `blob_bindings.rs` `install_file()` + `make_file_object`/`make_file_list_object`; `bindings.rs` `files`/`value`/`multiple` accessors; `runtime.rs` `SelectedFile` + `InputState.files` | Window+worker File (Blob subclass); fakepath value; value setter only `""` else InvalidStateError; FileList snapshot (identity not preserved); FormData(form) File entries; multipart POST submit real | `playwright-file-upload.mjs` (12/12), `puppeteer-file-upload-cdp.mjs` (4/4), `puppeteer-file-upload-bidi.mjs` (3/3) | VERIFIED | File chooser intercept / showOpenFilePicker / drag-drop out |
| `DataTransfer` + `atob`/`btoa` (M195) | veyra-js | `data_transfer_bindings.rs` `install_data_transfer()` / `install_atob_btoa()` | Programmatic store only (items.add file/string, files, types, get/set/clearData); Playwright setInputFiles runs in-page over this (issue 159); getAsString callback synchronous (spec: task) | `playwright-file-upload.mjs` (12/12) | VERIFIED | Drag events out |
| Structured clone spek penuh (M196) | veyra-js | `indexed_db_bindings.rs` `clone_js_value`/`idb_value_to_boa` memo identitas + `Shared`/`Ref` dua fase; `indexed_db.rs` `IdbValue` BigInt/Map/Set/RegExp/TypedArray/DataView/Blob | Satu converter empat permukaan (IDB, history.state, postMessage, structuredClone/MessagePort): circular+diamond identity, Map key object, Set, RegExp lastIndex 0, semua TypedArray incl BigInt64 (view berbagi buffer), DataView, bigint eksak, Blob/File; function/symbol tetap DataCloneError; Error/DOMException sejak M197 | `playwright-clone-full.mjs` (15/15), `puppeteer-clone-full-bidi.mjs` (15/15), negctl M195 0/15 dua jalur | VERIFIED | Gate-verified M196 |
| Error/DOMException clone + worker postMessage clone (M197) | veyra-js | `indexed_db.rs` `IdbValue::Error`/`DomException`; `worker_bindings.rs` antrean `IdbValue` dua arah | Error name/message/stack (subclass native dipertahankan, custom→Error), DOMException name/message/code; empat permukaan; worker postMessage structured clone (Date/Map/circular/bigint/undefined), function DataCloneError; tanpa transfer list worker | `playwright-clone-batch.mjs` (11/11), `puppeteer-clone-batch-bidi.mjs` (11/11), negctl M196 0/11 dua jalur | VERIFIED | Gate-verified M197 |
| `AbortController` | veyra-js | `abort_bindings.rs:595` `install_abort_controller()` (M83) | — | Gates `cdp-fetch-companions.mjs` + `puppeteer-fetch-companions-bidi.mjs` | VERIFIED | |
| `FileReader` | veyra-js | `file_reader_bindings.rs:682` `install_file_reader()` (M83) | — | Gates `cdp-fetch-companions.mjs` + `puppeteer-fetch-companions-bidi.mjs` | IMPLEMENTED | |
| `IntersectionObserver` | veyra-js | `intersection.rs:1` "Minimal `IntersectionObserver` (M67)" | Initial entry delivered synchronously in `observe()`; no re-delivery on scroll/layout change; `rootMargin`/`threshold` accepted but ignored; `takeRecords()` empty; non-null `root` throws TypeError | Gate `puppeteer-*` click scripts; `playwright-intersection-observer.mjs` (9/9) + `puppeteer-intersection-observer-bidi.mjs` (8/8) | VERIFIED | Pinned subset (T-05) |
| `window.location` | veyra-js | `bindings.rs:3833` singleton; `:4991` getters (M100); `href` setter (M125) | `href` navigation on assignment (M125); fragment handling per M100 | Gates `cdp-location.mjs`, `puppeteer-location-bidi.mjs` | VERIFIED | |
| `location.href` setter navigates (M125) | veyra-js | `bindings.rs` location `href` setter (M125) | Assigning `location.href` navigates the tab to the new URL | `puppeteer-location-href-bidi.mjs` (8/8), `playwright-location-href.mjs` (8/8) | VERIFIED | |
| Scrolling (`scrollTo`/`scrollBy`/`scrollIntoView`, `scrollTop/Left`) | veyra-js | `scroll.rs:197` `apply_scroll()`; `scroll_bindings.rs:1` (M88) | — | Gates M88 (CDP 28/28 + BiDi 22/22) | IMPLEMENTED | |
| Form submission (GET/POST, `submit` event, Enter) | veyra-js | `form.rs:1` (M66); `is_submit_control` (`:67`); `input.checked` (`:143`) | Multipart POST real since M195; `text/plain` still urlencoded (pinned) | Gates `playwright-form.mjs`, `puppeteer-form-bidi.mjs`, `playwright-file-upload.mjs` | IMPLEMENTED | |
| `input[type=image]` | veyra-js | M56 (fetched/measured/painted like `<img>`) | — | Gate `cdp-image-input.mjs` | IMPLEMENTED | |
| `page.select` + inline `onchange` | veyra-js / veyra-bidi | M111 fix (split runtimes broke it; restored) | — | NEW `testcap-select-onchange-bidi.mjs` (§3.5.9) | VERIFIED |  |
| `waitForSelector` (mutation + interval polling) | veyra-js / veyra-bidi | M111 fix (split broke it; restored) | — | `puppeteer-sandbox-realms-bidi.mjs` §(7); NEW `testcap-select-onchange-bidi.mjs` | VERIFIED |  |
| `document.evaluate` + `XPathResult` | veyra-js | `xpath.rs` (see §1 XPath row) | Tier 1 subset | `playwright-xpath-evaluate.mjs` (8/8) + `puppeteer-xpath-evaluate-bidi.mjs` (8/8) (re-run 8 T8-08); gate M103 scripts | PARTIAL | Tier 1 only; driver evidence re-run 8 |
| `navigator.userAgentData` | veyra-js | `bindings.rs` `build_user_agent_data` (M139); `build_navigator` getter | Low-entropy `brands`/`mobile`/`platform` + `getHighEntropyValues` (known hints only; `formFactors`/`wow64` ignored — follow-up); `userAgent`/`platform` since M134; worker `navigator` since M172 (see the M172 row) | Gate `puppeteer-followup-m139-bidi` / `playwright-followup-m139` (12/12) | VERIFIED | |
| `navigator.userAgent` / `platform` (M134) | veyra-js | `config.rs` (const + default); `bindings.rs` `build_navigator` (M134) | `navigator.userAgent` returns the Veyra UA string; `platform` returns the platform string; worker `navigator` since M172 (see the M172 row) | `puppeteer-navigator-user-agent-bidi.mjs` (8/8), `playwright-navigator-user-agent.mjs` (8/8) | VERIFIED | |
| `navigator.clipboard` (M147) | veyra-js | `bindings.rs:7516` `build_clipboard` (fresh object per access, like `userAgentData`) (M147) | Clipboard-shaped object; write→read round-trip in the gate; no real OS clipboard (headless engine) | `puppeteer-five-gaps-bidi.mjs` (48/48), `playwright-five-gaps-cdp.mjs` (48/48) | VERIFIED | |
| `HTMLMediaElement` surface (M147) | veyra-js | `bindings.rs:2294` prototype chain; `:2298` `("HTMLMediaElement", &[])` — no tags, interface exists so `instanceof` works (M147) | Interface + honest values only; no media playback (no `<audio>`/`<video>` decoding) | `puppeteer-five-gaps-bidi.mjs` (48/48), `playwright-five-gaps-cdp.mjs` (48/48) | VERIFIED | |

## §6. Automation & WebDriver BiDi (`veyra-devtools`, `veyra-bidi`)

CDP server: `127.0.0.1:9222`, loopback-only, opt-in (`veyra devtools`).
BiDi server: `127.0.0.1:9223`, loopback-only, opt-in (`veyra bidi`).
Two separate processes, each with its own `EngineActor` + broadcast channel —
no shared state between them (see §6.3). EXCEPTION: `veyra both` (M122)
runs both servers in ONE process over one shared `EngineActor` (see the
Combined row in §6.2).

### §6.1 CDP methods (from `server.rs` dispatch arms — 70 arms at run 2)

Re-counted 2026-11-22 (run 2): 70 match arms; ~78 method names counting
grouped alternates (e.g. `Browser.getTargets` shares an arm with
`Target.getTargets`). No CDP method added by M113–M122 (M120 workers and
M122 combined server reuse existing domains). M146 added one arm
(`Fetch.continueWithAuth`); M147 added `Emulation.setTimezoneOverride`;
M148 added `Target.attachToBrowserTarget` (CDP 84 methods at M151 per
the M148 eval). M153 added the Accessibility domain (8 methods; CDP 92
methods, 16 domains at M153 per the M153 eval — corrected to 91 by the
run-5 recount (testing #2 §13.7, parent's second correction: 106 strings −
15 events; three of the old "14 events" don't exist in the code, and three
real events were missed in the first correction). Full recount
belongs to testing #2 (automation audit),
which counts 81 → 82 distinct methods at run 2 and 84 at M151.

| Domain | Methods (live arms in `crates/veyra-devtools/src/server.rs`) |
|---|---|
| Target (12) | `getBrowserContexts`, `createBrowserContext`, `disposeBrowserContext`, `setDiscoverTargets`, `setAutoAttach`, `createTarget`, `getTargets`, `getTargetInfo`, `attachToTarget`, `detachFromTarget`, `closeTarget`, `attachToBrowserTarget` (M148), (+ `Target.*` events) |
| Browser (4) | `getVersion`, `getTargets`, `close`, `setDownloadBehavior` |
| Runtime (7) | `enable`, `disable`, `evaluate`, `callFunctionOn`, `getProperties`, `releaseObject`, `runIfWaitingForDebugger` |
| Page (16) | `enable`, `disable`, `setLifecycleEventsEnabled`, `getFrameTree`, `navigate`, `reload`, `getNavigationHistory`, `navigateToHistoryEntry`, `goBack`, `goForward`, `captureScreenshot`, `getLayoutMetrics`, `addScriptToEvaluateOnNewDocument`, `removeScriptToEvaluateOnNewDocument`, `createIsolatedWorld`, `bringToFront` |
| DOM (9) | `enable`, `disable`, `getDocument`, `describeNode`, `resolveNode`, `requestNode`, `getContentQuads`, `getBoxModel`, `scrollIntoViewIfNeeded` |
| Network (6) | `enable`, `disable`, `setCacheDisabled`, `clearBrowserCache`, `getResponseBody`, `setBypassServiceWorker` (no-op) |
| Input (4) | `dispatchMouseEvent`, `dispatchTouchEvent`, `dispatchKeyEvent`, `insertText` |
| Storage (3) | `getCookies`, `setCookies`, `clearCookies` |
| Emulation (6) | `setDeviceMetricsOverride`, `clearDeviceMetricsOverride`, `setEmulatedMedia`, `setFocusEmulationEnabled`, `setTouchEmulationEnabled`, `setTimezoneOverride` (M147) |
| Fetch (6) | `enable`, `disable`, `continueRequest`, `fulfillRequest`, `failRequest`, `continueWithAuth` (M146) |
| Accessibility (8) | `enable`, `disable`, `getPartialAXTree`, `getFullAXTree`, `getRootAXNode`, `getAXNodeAndAncestors`, `getChildAXNodes`, `queryAXTree` (M153) |
| Log (2) | `enable`, `disable` |
| Performance (2) | `enable`, `disable` |

CDP events emitted: `Page.frameNavigated`, `Page.loadEventFired`,
`Page.domContentEventFired`, `Page.lifecycleEvent`, `Page.navigatedWithinDocument`,
`Runtime.executionContextCreated/Destroyed`, `Runtime.consoleAPICalled`,
`Runtime.exceptionThrown`, `Network.*` (request/response), `Target.*`,
`DOM.setChildNodes`, `Fetch.requestPaused`.

| Feature | Component / crate | Implementation evidence (file + symbol) | Limits | Runnable test | Status | Reason if deferred |
|---|---|---|---|---|---|---|
| CDP server + session/target management | veyra-devtools | `server.rs:1975` `dispatch()`; `actor.rs` `EngineActor` | Loopback-only, opt-in; no daemon/auto-start | Gate 1 CDP scripts | IMPLEMENTED | |
| CDP navigation + history | veyra-devtools | `server.rs:2453` `Page.navigate`, `:2555` `getNavigationHistory` | — | Gate 1 CDP scripts | IMPLEMENTED | |
| CDP DOM domain | veyra-devtools | `server.rs:2806` `DOM.getDocument` etc. (M27) | — | Gate 1 CDP DOM scripts | IMPLEMENTED | |
| CDP `DOM.setFileInputFiles` (M195) | veyra-devtools | `server.rs` arm; `actor.rs` `read_selected_files`; engine `dom_set_file_input_files` (owner realm) | Paths read server-side; extension MIME table small (unknown = ""); errors honest (non-file-input, missing file) | `puppeteer-file-upload-cdp.mjs` (4/4), `playwright-file-upload.mjs` raw check | VERIFIED | CDP 94 -> 95 methods |
| CDP `Runtime.evaluate` / `callFunctionOn` (+ `returnByValue`) | veyra-devtools | `server.rs` Runtime arms (M30) | Object results serialized by value | Gate 1 CDP scripts | IMPLEMENTED | |
| CDP input (mouse/touch/keyboard) | veyra-devtools | `actor.rs:1388` `dispatch_mouse_event`, `:1432` `dispatch_touch_event`, `:1466` `dispatch_key_event` | — | Gate 3 CDP input scripts | IMPLEMENTED | |
| CDP network events + `Network.getResponseBody` | veyra-devtools | `server.rs:4133` Network arms (M39) | 404/5xx load as documents (Chrome-like) | Gate 1 M39 scripts | IMPLEMENTED | |
| CDP `Page.captureScreenshot` (+ clip) | veyra-devtools | `server.rs:449` clip validation, `:2660` arm (M26) | PNG; clip is a real pixmap-level clip | Gate 1 screenshot scripts | IMPLEMENTED | |
| CDP `Page.getLayoutMetrics` | veyra-devtools | `server.rs` arm (M25) | — | Gate 1 M25 scripts | IMPLEMENTED | |
| CDP `Page.addScriptToEvaluateOnNewDocument` | veyra-devtools | `server.rs` arm | — | Gate 1 scripts | IMPLEMENTED | |
| CDP `Page.createIsolatedWorld` | veyra-devtools | `server.rs` arm | Returns the MAIN context id (no isolation — documented deviation); creation event fires with name + `auxData {isDefault:false, type:"isolated"}`; evaluate with the id shares the main global | Gate 1 scripts; `cdp-create-isolated-world.mjs` (4/4) | VERIFIED | |
| CDP `Storage.*` cookies | veyra-devtools | `server.rs` Storage arms (M42) | — | Gate 1 M42 scripts | IMPLEMENTED | |
| CDP `Emulation.*` | veyra-devtools | `server.rs` Emulation arms | Metric/media overrides only; no device emulation beyond that | `cdp-media-query.mjs` (6/6) + `cdp-metrics-override.mjs` (5/5) + `cdp-emulation-media.mjs` (17/17) | VERIFIED | Overrides only |
| CDP Accessibility domain (M153) | veyra-devtools | `server.rs:3449` Accessibility arms (8 methods); `ax.rs:457` `build_ax_tree()` | Tier 1: no geometry; AX events since M163 (see §1 row); `enable` required first (3 methods gate on it); stateless rebuild, deterministic per-build ids | `playwright-ax-tree.mjs` (44/44) | IMPLEMENTED | |

### §6.2 BiDi commands — 39 total (38 spec-shaped + 1 Veyra extension)

Counted from live dispatch arms in `crates/veyra-bidi/src/dispatch.rs:87–228`.
`script.createRealm` is the Veyra extension (M107) — it does NOT exist in the
W3C WebDriver BiDi spec; it is not claimed as spec behavior. Re-counted
2026-11-22 (run 2): still 39 arms — M113–M122 added no BiDi commands
(M120 workers surface via `realmCreated` events + `realm-worker-<n>`
targets; M122 combined server is a server/CLI change).

| Module | Commands (live arms) |
|---|---|
| session (5) | `new`, `status`, `subscribe`, `unsubscribe`, `end` |
| browser (4) | `close`, `createUserContext`, `getUserContexts`, `removeUserContext` |
| browsingContext (9) | `activate`, `captureScreenshot`, `close`, `create`, `getTree`, `locateNodes`, `navigate`, `reload`, `traverseHistory` |
| network (9) | `addIntercept`, `continueRequest`, `continueResponse`, `continueWithAuth`, `failRequest`, `getData`, `provideResponse`, `removeIntercept`, `setCacheBehavior` |
| script (7) | `addPreloadScript`, `callFunction`, `createRealm` *(extension)*, `disown`, `evaluate`, `getRealms`, `removePreloadScript` |
| storage (3) | `deleteCookies`, `getCookies`, `setCookie` |
| input (2) | `performActions`, `releaseActions` |

BiDi events emitted: `browsingContext.contextCreated/Destroyed`,
`navigationStarted`, `navigationCommitted`, `domContentLoaded`, `historyUpdated`,
`load`, `network.beforeRequestSent`, `network.responseStarted`,
`network.responseCompleted`, `network.authRequired`, `network.fetchError`,
`script.realmCreated`, `script.realmDestroyed`, `log.entryAdded`.

| Feature | Component / crate | Implementation evidence (file + symbol) | Limits | Runnable test | Status | Reason if deferred |
|---|---|---|---|---|---|---|
| BiDi server + session management | veyra-bidi | `server.rs`, `session.rs`; `dispatch.rs:87` `session.new` | Loopback-only, opt-in | Gate 1 BiDi scripts | IMPLEMENTED | |
| BiDi navigation + `traverseHistory` | veyra-bidi | `dispatch.rs:143` `navigate`, `:159` `traverseHistory` | — | Gate 1 BiDi scripts | IMPLEMENTED | |
| BiDi `browsingContext.locateNodes` (CSS + innerText + XPath + accessibility) | veyra-bidi | `dispatch.rs:166`; M53 (CSS/innerText), M103 (XPath), M164 (accessibility — exact case-sensitive role/name match via `ax.rs` `AxRoleName`, `invalid selector` when neither field) | — | Gates M53/M103/M164 (`raw-bidi-locate-nodes.mjs` 12/12, `puppeteer-locate-nodes-accessibility-bidi.mjs` 2/2) | VERIFIED | |
| BiDi `script.evaluate` / `callFunction` (+ `awaitPromise`) | veyra-bidi | `dispatch.rs:213–214`; `awaitPromise` waits in real time (M105) | — | Gate 1 BiDi scripts | IMPLEMENTED | |
| BiDi `script.getRealms` / `script.createRealm` | veyra-bidi | `dispatch.rs:221` `getRealms`, `:228` `createRealm` (M107) | `createRealm` is a Veyra extension, not spec | `raw-create-realm-bidi.mjs` | VERIFIED |  |
| BiDi sandbox realms (runtime-per-sandbox) | veyra-bidi / veyra-js | `runtime.rs:1830` `BoaRuntime::new_sandbox` (M111) | See §6.3 | `puppeteer-sandbox-realms-bidi.mjs` | VERIFIED |  |
| BiDi `script.addPreloadScript` (+ `sandbox`) | veyra-bidi | `dispatch.rs:215`; M108 (contexts), M111 Tier 2 (sandbox); M115 registration order, M117 session scope | — | `puppeteer-preload-contexts-bidi.mjs` | VERIFIED |  |
| Window dispatch from sandbox (M113) | veyra-js | `events.rs:250` `dispatch_event_at_window`; `runtime.rs:3144` `dispatch_event_at_window_for_drain`; `DispatchTarget` (`runtime.rs:1133`) | `window.dispatchEvent` from a sandbox reaches main listeners via the drain; no body-onload bridge | `puppeteer-window-dispatch-bidi.mjs` (6/6) | VERIFIED | |
| Sync delivery — merged walk (M121) | veyra-js | `events.rs:93` `merged_peer_for` / `run_phase_merged_main` | Sandbox dispatch runs main listeners for the same (node, type, phase) INSIDE the same walk, sandbox-first per node/phase; `stopPropagation`/`preventDefault` flow back; M111–M113 drain DELETED | `puppeteer-sync-delivery-bidi.mjs` (14/14) + `raw-sync-delivery-bidi.mjs` (14/14) | VERIFIED | |
| Combined CDP+BiDi server (`veyra both`) (M122) | veyra-devtools / veyra-bidi | `main.rs:1301` `both`; `server.rs:409` combined handle; one `EngineActor`, two loopback listeners | One process, one blank tab at start; cross-protocol visibility + evaluate + events; close from either side kills the process; Playwright `page.evaluate` HANGS on late-attached tabs (named CDP gap — see TEST_RESULTS §10) | `puppeteer-combined-bidi-cdp.mjs` (13/13) | VERIFIED | |
| Combined-mode pause arbitration (M165) | veyra-devtools / veyra-bidi | `actor.rs` `PauseMatcherRegistry` + `PauseDecision` (first decision wins); CDP A1/A2 + BiDi B1/B2/B3 auto-continue only when no side would emit; registry rides the CDP refcount (7 sites) + BiDi rearm/removeIntercept | In `veyra both`, a network/auth pause is decided by the side actually armed for it — never silently pre-empted by the other side's auto-continue, never answered twice (loser gets an honest "already resolved" error). CDP-only non-matching `FetchPaused` still has no fail-open fallback (pre-existing M50 shape) | `puppeteer-combined-pause-arbitration-bidi.mjs` (10/10) | VERIFIED | |
| awaitPromise evaluate after `goto` (G2 race, M127) | veyra-devtools / veyra-engine-api | `drive_await` (`lib.rs:3030`); navigate/evaluate path (`server.rs`) (M127) | An `awaitPromise` evaluate issued immediately after `goto` resolves instead of throwing "Execution context was destroyed" | `puppeteer-g2-race-bidi.mjs` (5/5), `playwright-g2-race.mjs` (5/5) | VERIFIED | |
| Playwright `page.evaluate` on pre-existing tabs (M130) | veyra-devtools | `server.rs` CDP attach / event replay (M130) | `page.evaluate` works on tabs whose navigation Playwright never saw (startup blank tab, BiDi-navigated tab) | `playwright-evaluate-preexisting.mjs` (8/8) | VERIFIED | |
| `exceptionDetails` line/column (M131) | veyra-devtools / veyra-bidi | CDP `protocol.rs:385`; BiDi `dispatch.rs:1255` (M131) | Thrown JS errors carry the real line/column (was (0,0)); BiDi still carries no message (by design — see testing #2 §5) | `raw-exception-line-col-bidi.mjs` (6/6), `raw-exception-line-col-cdp.mjs` (6/6) | VERIFIED | |
| CDP auth stage: `Fetch.authRequired` + `Fetch.continueWithAuth` (M146, CDP-surface) | veyra-devtools | `server.rs:1445` `Fetch.continueWithAuth` arm; `ServerState::auth_enabled` refcount (M146) | CDP-only: auth challenges surface as `Fetch.authRequired`; `continueWithAuth` answers per-connection; no engine/BiDi change | `playwright-network-auth.mjs` (8/8) | IMPLEMENTED | |
| CDP `Emulation.setTimezoneOverride` (M147, CDP-surface) | veyra-devtools | `server.rs:119` `timezone_overrides` per target; `:173` `set_timezone_override`; `timezone.rs` (M147) | CDP-only: sets the per-tab timezone override (mirrors engine `TabJs.timezone_override`); page `Date` follows the override; empty string clears | `playwright-timezone-cdp.mjs` (15/15) | VERIFIED | |
| CDP `Target.attachToBrowserTarget` (M148, CDP-surface) | veyra-devtools | `server.rs:2653` arm (M148) | CDP-only: attaches to the browser target; no engine change | `playwright-target-attach-browser.mjs` (9/9) | IMPLEMENTED | |
| BiDi `input.performActions` / `releaseActions` | veyra-bidi | `dispatch.rs` input arms; `input.rs` (M67) | — | Gate 1 M67 scripts | IMPLEMENTED | |
| BiDi `input.setFiles` | veyra-bidi | `dispatch.rs` `input_set_files` (M195); engine `bidi_set_files` | sharedId resolution; `no such element` / `invalid argument` per spec; BiDi arms 39 -> 40 | `puppeteer-file-upload-bidi.mjs` (3/3) | VERIFIED | |
| BiDi network events + `network.getData` | veyra-bidi | `dispatch.rs:170`; M59/M65 | `request.fetchPostData()` only after fetch completes; sync `postData()` throws `UnsupportedOperation` (deliberate, matches Puppeteer deprecation) | Gates M59/M65 | IMPLEMENTED | |
| BiDi network interception (both phases) | veyra-bidi | `dispatch.rs:200` (M60/M61) | Puppeteer 25.19.0 has no API for `continueResponse` — raw-BiDi gate only | Gates `raw-network-intercept-bidi.mjs`, `puppeteer-network-intercept-bidi.mjs` | IMPLEMENTED | |
| BiDi `network.addDataCollector` | — | No symbol in `dispatch.rs` | Spec exists (Firefox M17); Veyra has no implementation | — | NOT_IMPLEMENTED | |
| BiDi `browser.createUserContext` (context isolation) | veyra-bidi | `dispatch.rs:115` (M42) | Cookie/storage partitioned per context; `Browser.new_context` equivalent works (unlike Lightpanda) | Gates M42 | IMPLEMENTED | |
| BiDi `userContext` on create / navigation / network / realm payloads (M155) | veyra-bidi | `dispatch.rs:864` `userContext` (create result), `:1534`/`:1562` (M155) | Rides on every BiDi payload carrying context (create result, 5 navigation events, 4 network events + blocked variants, `WindowRealmInfo`); `DedicatedWorkerRealmInfo` deliberately has none (spec gives it none) | `puppeteer-user-context.mjs` (12/12, raw WebSocket) | VERIFIED | |
| BiDi `storage.*` cookies | veyra-bidi | `dispatch.rs:124,127,130` | — | Gates M42 | IMPLEMENTED | |
| `network.setCacheDisabled` (BiDi) | — | `dispatch.rs:176` — deliberately NO such command (spec has none; CDP-only) | `unknown method` by design | — | NOT_IMPLEMENTED | By design (not a gap) |
| Playwright attaching to an arbitrary BiDi endpoint | — | Playwright 1.66.0 limitation (no `connectOverBiDi`); not a Veyra code path | — | — | BLOCKED | Playwright-side gap |

### §6.3 M111 sandbox model (verified in `docs/SANDBOX_RUNTIMES_EVALUATION.md` §7)

- Each sandbox has its own Boa global (`BoaRuntime::new_sandbox`) over one
  shared document (`SharedDocState`).
- Globals isolated both directions between realms; DOM shared (title mutation
  from a sandbox is visible in main; same node, same `sharedId`); cross-realm
  handle use fails honestly with `no such handle`.
- `script.addPreloadScript` with `sandbox` runs in its realm on navigation.
- `MutationObserver` works cross-realm (shared mutation log); `awaitPromise` in
  a sandbox ticks all runtimes; inline `on*` handlers dispatched from a sandbox
  run in main but DEFERRED (end of the BiDi command) — M112 fix.
- Main `addEventListener`: silent in the sandbox walk, fires deferred in the
  drain replay (M112 correction of the M111 wording); window dispatch reaches
  main listeners (M113); M121 merged walk runs main listeners IN the same walk
  for sandbox dispatch — the M111–M113 drain is deleted.
- Accepted deviations (updated run 2): timer staleness CLOSED by M114 (50 ms
  timer now resolves ~50 ms); the separate-processes block on cross-driver
  reads is gone under `veyra both` (M122) — see the updated BLOCKED row below.

| Feature | Component / crate | Implementation evidence (file + symbol) | Limits | Runnable test | Status | Reason if deferred |
|---|---|---|---|---|---|---|
| Sandbox global isolation (both directions) | veyra-js | `runtime.rs:1830` `new_sandbox` | — | `puppeteer-sandbox-realms-bidi.mjs` §(1)(2)(4) | VERIFIED |  |
| Shared DOM across realms | veyra-js | `SharedDocState` (`runtime.rs`) | — | `puppeteer-sandbox-realms-bidi.mjs` §(3) | VERIFIED |  |
| Cross-realm handle honesty | veyra-bidi | `dispatch.rs` handle resolution → `no such handle` | — | `puppeteer-sandbox-realms-bidi.mjs` §(5) | VERIFIED |  |
| Preload script in sandbox realm | veyra-bidi | `dispatch.rs:215` + M111 Tier 2 | — | `puppeteer-preload-contexts-bidi.mjs` | VERIFIED |  |
| `MutationObserver` cross-realm | veyra-js | Shared mutation log (M111) | — | NEW `testcap-sandbox-observer-bidi.mjs` (§3.5.5) | VERIFIED |  |
| `awaitPromise` ticks all runtimes | veyra-js | M111 (`await_promise_value` + tick-all) | Timer clock staleness (see §3) | `puppeteer-sandbox-realms-bidi.mjs` §(6) | VERIFIED |  |
| Inline `on*` from sandbox → main, SYNC (merged walk, M121) | veyra-js | M121 merged walk (`events.rs:93` `merged_peer_for`); M111–M113 drain DELETED | Fires synchronously inside the sandbox evaluate, sandbox-first per node/phase | NEW `testcap-sandbox-deferred-handlers-bidi.mjs` (§3.5.7, rewritten M121) | VERIFIED | |
| Main `addEventListener` on sandbox dispatch: fires synchronously in merged walk (M121) | veyra-js | M121 merged walk (`events.rs:93`); M111–M113 drain DELETED | Fires synchronously inside the sandbox evaluate, exactly once per dispatch | NEW `testcap-sandbox-deferred-handlers-bidi.mjs` (§3.5.8a-sync/8a-deferred, rewritten M121) | VERIFIED |  |
| CDP cross-driver sandbox read (BiDi sandbox → CDP read) | — | No CDP addressing for BiDi sandbox realms; document-realm cross-protocol reads work under `veyra both` (M122 gate 13/13) | Sandbox-realm read via CDP ungated | — | BLOCKED | No sandbox-realm addressing via CDP |

## §7. Layout, paint, screenshot pipeline, CLI

| Feature | Component / crate | Implementation evidence (file + symbol) | Limits | Runnable test | Status | Reason if deferred |
|---|---|---|---|---|---|---|
| Layout (block/inline/flex/grid) | veyra-layout | `layout.rs` + `flex.rs` (M9), `grid.rs` (M9), `inline.rs` | `sticky` = `relative` (§2); no RTL; intrinsic form-control sizes (M55) | `cargo test -p veyra-layout`; M11 geometry hash; `playwright-flex-grid.mjs` (5/5) + `puppeteer-flex-grid-bidi.mjs` (5/5) | VERIFIED | |
| Style computation (incl. sharing cache, hash-consing) | veyra-style | `computed.rs`, `matching.rs`, `cascade.rs` (M70/M78/M92) | — | `cargo test -p veyra-style`; M11 style hash | IMPLEMENTED | |
| Text measurement / shaping | veyra-layout | `text.rs` | No `overflow-wrap`/`break-word`; no RTL | `cargo test -p veyra-layout`; `playwright-text-fallback.mjs` (3/3) + `puppeteer-text-fallback-bidi.mjs` (3/3) | VERIFIED | No wrap/RTL |
| Paint (software raster, tiny-skia) | veyra-paint | `paint.rs`, `raster.rs`, `canvas.rs` | — | `cargo test -p veyra-paint`; `playwright-paint-pixels.mjs` (3/3) + `puppeteer-paint-pixels-bidi.mjs` (3/3) | VERIFIED | |
| Image decoding (PNG/JPEG/GIF/WebP) | veyra-resource | `image.rs` | GIF first frame only; no SVG image decoding | `cargo test -p veyra-resource`; `playwright-img-decode.mjs` (6/6) + `puppeteer-img-decode-bidi.mjs` (6/6) | VERIFIED | GIF 1st frame |
| Compositor (software) | veyra-compositor | `compositor.rs`, `layer.rs`, `damage.rs` | No GPU path | `cargo test -p veyra-compositor`; `playwright-paint-pixels.mjs` (3/3) + `puppeteer-paint-pixels-bidi.mjs` (3/3) | IMPLEMENTED | |
| Screenshot (PNG, viewport; CDP clip) | veyra-devtools / veyra-bidi | CDP `server.rs:2660`; BiDi `dispatch.rs:1992` ("PNG only, viewport only") | A successful screenshot is NOT a claim of correct rendering | Gate 1 screenshot scripts | VERIFIED |  |
| CLI (`veyra devtools` / `bidi` / `both` / `fuzz` / `bench`) | veyra-cli | `main.rs` subcommands; `bench.rs:62` `run_bench()`; fuzzers (`fuzz.rs` + 8 `*_fuzz.rs`) | Servers loopback-only, opt-in; no daemon; M122: `veyra both` serves CDP+BiDi from one process | `veyra fuzz --iterations 2000 --seed 42` | IMPLEMENTED | |
| Fuzzing (HTML/CSS/layout/paint/JS/net/resource/image/composite) | veyra-cli | `fuzz.rs` + per-area fuzzers | 2000 iterations / seed 42 in battery | Battery `fuzz.log` | IMPLEMENTED | |

## §8. Post-run status updates

(Filled after the §3.5 runs — rows flipped to VERIFIED only where the runnable
test passed; see `docs/TEST_RESULTS.md` for the evidence and log paths.)

- **2026-11-21 run (log dir `~/workspace/testcap-logs-v/`): 15 rows flipped
  IMPLEMENTED → VERIFIED, each with a passing test log as evidence
  (never from source alone). All other rows keep their audit status.**

| Feature | Test that passed | Log | Evidence |
|---|---|---|---|
| Sandbox global isolation (both directions) | `puppeteer-sandbox-realms-bidi.mjs` (7 assertions) | `testcap-sandbox-realms.log` | `{"ok":true}` |
| Shared DOM across realms | `puppeteer-sandbox-realms-bidi.mjs` §(3) | `testcap-sandbox-realms.log` | `{"ok":true}` |
| Cross-realm handle honesty | `puppeteer-sandbox-realms-bidi.mjs` §(5) | `testcap-sandbox-realms.log` | `{"ok":true}` |
| Preload script in sandbox realm | `raw-preload-contexts-bidi.mjs` (raw suite 11/11) | `raw.log` | `PASS raw/raw-preload-contexts-bidi.mjs` |
| MutationObserver cross-realm | `testcap-sandbox-observer-bidi.mjs` (4 assertions) | `testcap-sandbox-observer.log` | `{"ok":true}` |
| `awaitPromise` ticks all runtimes | `puppeteer-sandbox-realms-bidi.mjs` §(6) | `testcap-sandbox-realms.log` | `{"ok":true}` |
| Main `addEventListener` does NOT fire on sandbox dispatch | `testcap-sandbox-deferred-handlers-bidi.mjs` (8a) | `testcap-sandbox-deferred-handlers.log` | `PASS (8a)` |
| `page.select` + inline `onchange` | `testcap-select-onchange-bidi.mjs` (1a–1c) | `testcap-select-onchange.log` | `{"ok":true}` |
| `waitForSelector` (mutation + interval polling) | `testcap-select-onchange-bidi.mjs` (2, 3, 5) | `testcap-select-onchange.log` | `{"ok":true}` |
| BiDi `script.getRealms` / `script.createRealm` | `raw-create-realm-bidi.mjs` (raw suite 11/11) | `raw.log` | `PASS raw/raw-create-realm-bidi.mjs` |
| BiDi sandbox realms (runtime-per-sandbox) | `puppeteer-sandbox-realms-bidi.mjs` | `testcap-sandbox-realms.log` | `{"ok":true}` |
| BiDi `script.addPreloadScript` (+ `sandbox`) | `raw-preload-contexts-bidi.mjs` (raw suite 11/11) | `raw.log` | `PASS raw/raw-preload-contexts-bidi.mjs` |
| Document loading | Smoke 11 sites × 2 drivers, 22/22 | `smoke-table.md` | `Totals: 22 PASS` |
| HTTP(S) requests (hyper + rustls) | Smoke 11 sites × 2 drivers, 22/22 | `smoke-table.md` | `Totals: 22 PASS` |
| Screenshot (PNG, viewport; CDP clip) | Regressions 125/125 (incl. Gate 1 screenshot scripts) | `regressions.log` | `REGRESSIONS: pass=125 fail=0` |

- **NOT flipped — FAIL found (see `TEST_RESULTS.md` §8):** "Inline `on*` from
  sandbox → main, DEFERRED" stays IMPLEMENTED. The gate
  `testcap-sandbox-deferred-handlers-bidi.mjs` passed 4/5: (7a) the handler
  does NOT run synchronously inside the sandbox evaluate ✓, (8a) main
  `addEventListener` silent on sandbox dispatch ✓, (8b) control ✓,
  (iso) ✓ — but (7b) FAILED: the deferred handler never ran (title stayed
  "Defer Fixture" after 5 s of polling, and after 3 throwaway diagnostics:
  no run on raw-session commands, timer ticks, idle, navigation, or sandbox
  re-ticks). The M111 claim "inline `on*` from a sandbox runs in main but
  DEFERRED" does not hold for JS `.click()` dispatch. Open question for the
  parent: whether the deferred drain exists on the engine-level input path
  (Puppeteer `page.click` → `input.performActions`), which this gate does
  not cover.
- **M112 CLOSED the FAIL above (2026-11-21, confirmed from the testing side):**
  the fix calls `queue_inline_dispatch` from BOTH dispatch paths
  (`dispatch_js_event` + `dispatch_event_at_node`, `events.rs:42`); the
  corrected gate re-run here gives **6/6, exit 0**
  (log `~/workspace/testcap-verify-v/m112-rerun.log`). "Inline `on*` from
  sandbox → main, DEFERRED" flipped IMPLEMENTED → VERIFIED (state via
  `gate-capability.py flip`, matrix by hand). The (8a) row was REWORDED,
  not just re-flipped: the old expectation ("main listener stays silent")
  only ever held because the drain never ran — the drain replay runs the
  FULL main walk by design (M111 §2.9.1; `dispatch_event_for_drain` doc
  comment: "the main realm's listeners AND inline handlers fire"), so the
  listener is silent inside the sandbox walk and fires exactly once in
  the deferred replay (8a-sync + 8a-deferred). Mechanism refinement
  (M112 eval §2.3): pre-M112 the JS path never QUEUED the handler — the
  drain itself did run (incl. after engine input), on an empty queue; the
  testing side's earlier "drain does not fire on engine input" inference
  is corrected accordingly. The §8 table row above ("Main
  `addEventListener` does NOT fire...") is the run-1 historical record
  and is left as-is; the corrected row lives in §6. The broad
  "GlobalEventHandlers (`on*` IDL attributes)" row stays IMPLEMENTED —
  only the sandbox-deferred sub-behaviour is gated here, not the whole
  M101 surface.
- **Battery aggregates (not per-feature flips):** default 1526, realtext
  1546, nodefault 1526, stub 52, TND 73/47 (known baseline, JS-dependent
  no-default tests), fuzz 2000/2000 0 panics, M11 style + geometry hashes
  unchanged — see `TEST_RESULTS.md` §2. These aggregates do not flip
  individual §1–§5 rows; those rows stay IMPLEMENTED (audit-only) until a
  named per-feature test passes.

- **2026-11-22 run 2 (log dir `~/workspace/testcap2-logs-v/`, after the
  M113–M122 chain; see `TEST_RESULTS.md` §10): 9 rows flipped
  IMPLEMENTED → VERIFIED, each with a passing test log as evidence
  (never from source alone). Matrix grew 144 → 152 features (8 new
  rows for the M113–M122 delta); VERIFIED 16 → 25.**

| Feature | Test that passed | Log | Evidence |
|---|---|---|---|
| Timers (`setTimeout` / `setInterval`) | `puppeteer-timer-clock-bidi.mjs` (5/5) | `reg-bidi-puppeteer-timer-clock-bidi.mjs.log` | `PASS (1) main timer after block resolves in >= 40 ms` |
| Window dispatch from sandbox (M113) | `puppeteer-window-dispatch-bidi.mjs` (6/6) | `reg-bidi-puppeteer-window-dispatch-bidi.mjs.log` | `{"ok":true}` |
| Preload scripts run in registration order across realms (M115) | `puppeteer-run-scripts-order-bidi.mjs` (8/8) | `reg-bidi-puppeteer-run-scripts-order-bidi.mjs.log` | `{"ok":true}` |
| Session-scoped preload scripts (M117) | `raw-session-preload-bidi.mjs` (6 assertions) | `reg-raw-raw-session-preload-bidi.mjs.log` | `ALL 6 PASS` |
| ES module identity per realm (M118) | `puppeteer-module-identity-bidi.mjs` (5/5) | `reg-bidi-puppeteer-module-identity-bidi.mjs.log` | `{"ok":true}` |
| `window.onload` + body `onload` unification (M119) | `puppeteer-onload-unification-bidi.mjs` (9/9) | `reg-bidi-puppeteer-onload-unification-bidi.mjs.log` | `{"ok":true}` |
| `Worker` (`new Worker()`, worker realms) (M120) | `puppeteer-worker-realms-bidi.mjs` (6/6) + raw (6/6) + CDP (4/4) | `reg-bidi-puppeteer-worker-realms-bidi.mjs.log` | `{"ok":true}` |
| Sync delivery — merged walk (M121) | `puppeteer-sync-delivery-bidi.mjs` (14/14) + raw (14/14) | `reg-bidi-puppeteer-sync-delivery-bidi.mjs.log` | `{"ok":true}` |
| Combined CDP+BiDi server (`veyra both`) (M122) | `puppeteer-combined-bidi-cdp.mjs` (13/13) | `reg-bidi-puppeteer-combined-bidi-cdp.mjs.log` | `{"passed":13}` |
| Combined-mode pause arbitration (M165) | `puppeteer-combined-pause-arbitration-bidi.mjs` (10/10) | `reg-bidi-puppeteer-combined-pause-arbitration-bidi.mjs.log` | `{"ok":true,"passed":10,"failed":[]}` |
| `Headers` set/append/delete + constructor (M166) | `puppeteer-headers-bidi.mjs` (14/14) | `reg-bidi-puppeteer-headers-bidi.mjs.log` | `{"ok":true,"passed":14,"failed":[]}` |
| `Response.bodyUsed` (M167) | `puppeteer-bodyused-bidi.mjs` (14/14) | `reg-bidi-puppeteer-bodyused-bidi.mjs.log` | `{"ok":true,"passed":14,"failed":[]}` |
| Conditional `X-HTTP-Method*` forbidden rule + cache-hit `redirected === false` (M168) | `puppeteer-xhttp-method-bidi.mjs` (17/17) | `reg-bidi-puppeteer-xhttp-method-bidi.mjs.log` | `{"ok":true,"passed":17,"failed":[]}` |

- **REWORDED, not just re-flipped (M121 merged walk replaces the
  DEFERRED model):** "Inline `on*` from sandbox → main, DEFERRED" is
  now "Inline `on*` from sandbox → main, SYNC (merged walk, M121)",
  and "Main `addEventListener` … silent in sandbox walk, fires deferred
  in drain replay" is now "… fires synchronously in merged walk (M121)".
  Both keep VERIFIED, re-earned by the M121-rewritten
  `testcap-sandbox-deferred-handlers-bidi.mjs` (6/6 — (7a)/(8a-sync)
  now assert synchronous firing inside the sandbox evaluate, per the
  M121 parent's own gate rewrite, `SYNC_DELIVERY_EVALUATION.md` §7).
  Renames applied consistently in matrix + state file; `check` OK.
- **M116 NO-WIN:** no capability change, no row added (plan §3.1);
  the tripwire gate `puppeteer-first-use-bidi.mjs` (5/5) rides the
  regressions glob.
- **Battery aggregates run 2:** default 1564, realtext 1584, nodefault
  1564, stub 52, TND 73/47, fuzz 2000/2000 0 panics, M11 style +
  geometry hashes unchanged — see `TEST_RESULTS.md` §10.2.
- **Wikipedia probe run 2: FAIL (see `TEST_RESULTS.md` §10.4)** — the
  standalone probe's 10 s goto gate failed twice (same timeout);
  the page itself loads fine in smoke (goto 12,707 ms CDP /
  13,985 ms BiDi), so the cause is external network slowness, not an
  engine regression. Baseline NOT changed.

- **2026-11-29 run 3 (log dir `~/workspace/testcap3-logs-v/`, after the
  M123–M146 arc; see `TEST_RESULTS.md` §11): 15 rows flipped
  IMPLEMENTED → VERIFIED, each with a passing test log as evidence
  (never from source alone). Matrix grew 152 → 169 features (16 new
  rows for the M123–M146 delta + the missing `navigator.userAgentData`
  entry restored); VERIFIED 25 → 40. The §3.0 reconciliation corrected
  4 stale state entries first (CORS NOT_IMPLEMENTED → PARTIAL, Import
  maps NOT_IMPLEMENTED → IMPLEMENTED, `import.meta.url` PARTIAL →
  IMPLEMENTED, `navigator.userAgentData` entry added as IMPLEMENTED)
  — the matrix was right in all four cases; the state file was seeded
  at run 1 and never updated as the features landed.**

| Feature | Test that passed | Log | Evidence |
|---|---|---|---|
| `import.meta.resolve` (M135) | `puppeteer-import-meta-resolve-bidi.mjs` (8/8), `playwright-import-meta-resolve.mjs` (8/8) | `reg-bidi-puppeteer-import-meta-resolve-bidi.mjs.log` | `"passed":8,"total":8` |
| `window.onerror` (M128) | `puppeteer-window-onerror-bidi.mjs` (7/7), `playwright-window-onerror.mjs` (7/7) | `reg-bidi-puppeteer-window-onerror-bidi.mjs.log` | `{"ok":true,"passed":7` |
| Mouse click moves focus to the clicked element (M126) | `puppeteer-click-focus-bidi.mjs` (9/9), `playwright-click-focus.mjs` (9/9) | `reg-bidi-puppeteer-click-focus-bidi.mjs.log` | `{"ok":true,"passed":9` |
| `classList` (M132) | `puppeteer-class-list-bidi.mjs` (16/16), `playwright-class-list.mjs` (16/16) | `reg-bidi-puppeteer-class-list-bidi.mjs.log` | `"passed":16,"total":16` |
| `firstElementChild` (M133) | `puppeteer-first-element-child-bidi.mjs` (10/10), `playwright-first-element-child.mjs` (10/10) | `reg-bidi-puppeteer-first-element-child-bidi.mjs.log` | `"passed":10,"total":10` |
| DOM serialization via `page.content()` (M129) | `puppeteer-page-content-bidi.mjs` (7/7), `playwright-page-content.mjs` (7/7) | `reg-bidi-puppeteer-page-content-bidi.mjs.log` | `"passed":7,"total":7` |
| Keep-alive pool reuse after idle (M123) | `puppeteer-stale-keepalive-bidi.mjs` (8/8) | `reg-bidi-puppeteer-stale-keepalive-bidi.mjs.log` | `{"ok":true,"passed":8` |
| Credentials channel for `fetch()` / XHR (M140) | `puppeteer-credentials-bidi.mjs` (9/9), `playwright-credentials.mjs` (9/9) | `reg-bidi-puppeteer-credentials-bidi.mjs.log` | `"passed":9,"total":9` |
| Redirect header hygiene, Fetch §4.5 steps 12+13 (M145) | `puppeteer-cors-fetch-bidi.mjs` (18/18), `playwright-cors-fetch.mjs` (17/17) | `reg-bidi-puppeteer-cors-fetch-bidi.mjs.log` | `"passed":18,"total":18` |
| `URL.href` includes the fragment (M124) | `puppeteer-url-href-bidi.mjs` (9/9), `playwright-url-href.mjs` (9/9) | `reg-bidi-puppeteer-url-href-bidi.mjs.log` | `{"ok":true,"passed":9` |
| `location.href` setter navigates (M125) | `puppeteer-location-href-bidi.mjs` (8/8), `playwright-location-href.mjs` (8/8) | `reg-bidi-puppeteer-location-href-bidi.mjs.log` | `{"ok":true,"passed":8` |
| `navigator.userAgent` / `platform` (M134) | `puppeteer-navigator-user-agent-bidi.mjs` (8/8), `playwright-navigator-user-agent.mjs` (8/8) | `reg-bidi-puppeteer-navigator-user-agent-bidi.mjs.log` | `"passed":8,"total":8` |
| awaitPromise evaluate after `goto` (G2 race, M127) | `puppeteer-g2-race-bidi.mjs` (5/5), `playwright-g2-race.mjs` (5/5) | `reg-bidi-puppeteer-g2-race-bidi.mjs.log` | `"passed":5,"total":5` |
| Playwright `page.evaluate` on pre-existing tabs (M130) | `playwright-evaluate-preexisting.mjs` (8/8, CDP) | `reg-playwright-evaluate-preexisting.mjs.log` | `"passed":8,"total":8` |
| `exceptionDetails` line/column (M131) | `raw-exception-line-col-bidi.mjs` (6/6), `raw-exception-line-col-cdp.mjs` (6/6) | `reg-bidi-raw-exception-line-col-bidi.mjs.log` | `6/6 checks passed` |

- **NOT flipped — CDP-surface (see `TEST_RESULTS.md` §11.6):** "CDP auth
  stage: `Fetch.authRequired` + `Fetch.continueWithAuth` (M146,
  CDP-surface)" stays IMPLEMENTED. Its gate
  `playwright-network-auth.mjs` passed 8/8 in this run, but it is a
  CDP-server feature, not an engine capability — same rule as run 1's
  "GlobalEventHandlers" row (only gated engine sub-behaviour counts).
- **Battery aggregates run 3:** default 1706/1 as-run (1707/1707
  effective — one `m12_probe_layouts_stay_out_of_phases` flake, proven
  isolated by a 125/125 package re-run), realtext 1727/0, nodefault
  1707/0, stub 66/0, TND 73/47, fuzz 2000/2000 0 panics, M11 style +
  geometry hashes unchanged — see `TEST_RESULTS.md` §11.3/§11.8.
- **Wikipedia probe run 3: FAIL at 10 s, PASS at 30 s (see
  `TEST_RESULTS.md` §11.5)** — the standalone probe's 10 s goto gate
  failed twice (same timeout as run 1/run 2); the 30 s confirmation
  passed in 13,797 ms with `bodyChars` 146,854. Smoke Wikipedia rows
  pass on both drivers (goto ~14.9 s, `innerText` ~109.5k). Baseline
  NOT changed.

- **2026-11-30 run 4 (log dir `~/workspace/testcap4-logs-v/`, after the
  M147–M151 arc; see `TEST_RESULTS.md` §12): 7 rows flipped
  IMPLEMENTED → VERIFIED, each with a passing test log as evidence
  (never from source alone). Matrix grew 169 → 176 features (7 new
  rows for the M147–M151 delta); VERIFIED 40 → 47. The CORS row went
  PARTIAL → IMPLEMENTED (Tier 3 complete: XHR cross-origin + no-cors/
  opaque built; gates cited, not flipped — no single comprehensive
  gate log covers it).**

| Feature | Test that passed | Log | Evidence |
|---|---|---|---|
| `@supports` at-rule evaluation (M147) | `puppeteer-five-gaps-bidi.mjs` (48/48), `playwright-five-gaps-cdp.mjs` (48/48) | `reg-bidi-puppeteer-five-gaps-bidi.mjs.log` | `{"ok":true,"passed":48,"failed":[],"total":48}` |
| windows-1252 decoding (M147) | `playwright-windows1252-cdp.mjs` (6/6, CDP) | `reg-playwright-windows1252-cdp.mjs.log` | `{"ok":true,"passed":6,"failed":[],"total":6}` |
| `fetch()` mode `no-cors` → opaque (M151) | `puppeteer-cors-fetch-bidi.mjs` (26/26), `playwright-cors-fetch.mjs` (25/25) | `reg-bidi-puppeteer-cors-fetch-bidi.mjs.log` | `"passed":26,"total":26` |
| `navigator.clipboard` (M147) | `puppeteer-five-gaps-bidi.mjs` (48/48), `playwright-five-gaps-cdp.mjs` (48/48) | `reg-bidi-puppeteer-five-gaps-bidi.mjs.log` | `{"ok":true,"passed":48,"failed":[],"total":48}` |
| `HTMLMediaElement` surface (M147) | `puppeteer-five-gaps-bidi.mjs` (48/48), `playwright-five-gaps-cdp.mjs` (48/48) | `reg-bidi-puppeteer-five-gaps-bidi.mjs.log` | `{"ok":true,"passed":48,"failed":[],"total":48}` |
| CDP `Emulation.setTimezoneOverride` (M147, CDP-surface) | `playwright-timezone-cdp.mjs` (15/15, CDP — 12 via `newCDPSession`, 3 error checks raw-WS) | `reg-playwright-timezone-cdp.mjs.log` | `{"ok":true,"passed":15,"failed":[],"total":15}` |
| `XMLHttpRequest` (async) | `puppeteer-xhr-bidi.mjs` (85 assertions, all OK), `cdp-xhr.mjs` (85 assertions, all OK) | `reg-bidi-puppeteer-xhr-bidi.mjs.log` | `[puppeteer-xhr-bidi] ALL OK` |

- **NOT flipped — CDP-surface (see `TEST_RESULTS.md` §12.6):** "CDP
  `Target.attachToBrowserTarget` (M148, CDP-surface)" stays IMPLEMENTED.
  Its gate `playwright-target-attach-browser.mjs` passed 9/9 in this
  run, but it is pure protocol plumbing, not an engine capability —
  same rule as M146's CDP auth stage (run 3 §8). The M149 Puppeteer pin
  (25.19.0) is a client version, not a capability — nothing to flip.
- **NOT flipped — claim broader than the gate:** "`fetch()` (+ POST)"
  stays IMPLEMENTED. The cors-fetch gate passed 26/26 BiDi + 25/25 CDP,
  but it covers CORS behaviours, not the row's POST-body / 10 MB cap
  claims. Same call as run 3 (gate was 18/18 then).
- **NOT flipped — no single comprehensive gate:** the CORS row stays
  IMPLEMENTED (was PARTIAL). Tier 3 is built and its four gate logs
  pass (cors-fetch 26/26 + 25/25, XHR 18/18 both), but no one log
  covers the whole row's claim.
- **Battery aggregates run 4:** default 1728/0, realtext 1748/0,
  nodefault 1728/0, stub 66/0, TND 73/47, fuzz 2000/2000 0 panics,
  M11 style + geometry ✓✓ — see `TEST_RESULTS.md` §12.3/§12.8. No
  `m12_probe_layouts_stay_out_of_phases` flake this run; no stale
  `xhr_cross_origin_fires_error` — both watch items from the plan
  stayed quiet.
- **Wikipedia probe run 4: PASS at 10 s (see `TEST_RESULTS.md`
  §12.5)** — the standalone gate resolved in 9,420 ms with
  `bodyChars` 146,863. First 10 s pass since run 1 (run 2 and run 3
  both needed the 30 s confirmation). Smoke Wikipedia rows pass on
  both drivers (goto 13,134 ms CDP / 8,370 ms BiDi, `innerText`
  ~109.5k). Baseline NOT changed.

- **2026-11-30 run 5 (log dir `~/workspace/testcap5-logs-v/`, after the
  M152–M153 arc; see `TEST_RESULTS.md` §13): 3 rows flipped
  IMPLEMENTED → VERIFIED, each with a passing test log as evidence
  (never from source alone). Matrix grew 176 → 181 features (5 new
  rows for the M152–M153 delta); VERIFIED 47 → 50. The M152
  follow-ups are now CLOSED (`Response.redirected`, `Response.clone()`,
  XHR `setRequestHeader` forbidden rejection, M144 §5.3 as a non-gap);
  the M153 DOM gaps stay OPEN (`<th>` vs the ariaSnapshot distiller,
  `input.labels` API).**

| Feature | Test that passed | Log | Evidence |
|---|---|---|---|
| `Response.redirected` (M152) | `puppeteer-cors-fetch-bidi.mjs` (32/32), `playwright-cors-fetch.mjs` (31/31) | `reg-bidi-puppeteer-cors-fetch-bidi.mjs.log` | checks 27–29 (direct `redirected` false, redirect chain `redirected` true, no-cors cross-origin redirect still opaque `redirected` false), check 32 §5.3 pin |
| `Response.clone()` (M152) | `puppeteer-cors-fetch-bidi.mjs` (32/32), `playwright-cors-fetch.mjs` (31/31) | `reg-bidi-puppeteer-cors-fetch-bidi.mjs.log` | checks 30–31 (clone basic: identical status/statusText/url/type/redirected/headers/text, fresh headers object; clone opaque + clone of clone) |
| Accessibility tree (M153) | `playwright-ax-tree.mjs` (44/44) | `reg-playwright-ax-tree.mjs.log` | `{"ok":true,"passed":44,"failed":[],"total":44}` — 37 named checks (roles/names/properties/pruning 1–32, method surface 28–35, query 36, ariaSnapshot oracle 37); CDP-only evidence, same precedent as windows-1252 (run 4) |

- **NOT flipped — CDP-surface (see `TEST_RESULTS.md` §13.6):** "CDP
  Accessibility domain (M153)" stays IMPLEMENTED. Its gate
  `playwright-ax-tree.mjs` passed 44/44 in this run, but the row is
  pure protocol plumbing, not an engine capability — same rule as
  M146's CDP auth stage (run 3 §8) and M148's `Target.attachToBrowserTarget`
  (run 4 §8). The tree capability itself flipped (see table above)
  because the gate covers the tree's claim end-to-end.
- **NOT flipped — claim broader than the gate:** "`fetch()` (+ POST)"
  stays IMPLEMENTED. The cors-fetch gate passed 32/32 BiDi + 31/31 CDP,
  but it covers CORS behaviours, not the row's POST-body / 10 MB cap
  claims. Same call as runs 3–4.
- **NOT flipped — no single comprehensive gate:** the CORS row stays
  IMPLEMENTED. Tier 3 + the M152 follow-up are built and their gate
  logs pass (cors-fetch 32/32 + 31/31, XHR 92 assertions both), but
  no one log covers the whole row's claim.
- **Battery aggregates run 5:** default 1761/0, realtext 1781/0,
  nodefault 1761/0, stub 66/0, TND 103/47, fuzz 2000/2000 0 panics,
  M11 style + geometry ✓✓ — see `TEST_RESULTS.md` §13.3/§13.8. No
  `m12_probe_layouts_stay_out_of_phases` flake this run; no stale
  `xhr_cross_origin_fires_error` — both watch items from the plan
  stayed quiet.
- **TND 103/47 vs 103/52 — resolved (see `TEST_RESULTS.md` §13.8):**
  103/47 is right (handoff + MEMORY); the M153 eval's 103/52 is a
  counting error — 52 counts failing-test name lines (with
  cross-binary duplicates), the failed-sum from the `test result:`
  lines is 47 in both the m152 and m153 TND logs, and this run's own
  TND log confirms 103/47 independently.
- **Wikipedia probe run 5: PASS at 10 s (see `TEST_RESULTS.md`
  §13.5)** — the standalone gate resolved in 9,897 ms with
  `bodyChars` 146,858. Second consecutive 10 s pass (run 4: 9,420 ms).
  Smoke Wikipedia rows pass on both drivers (goto 11,606 ms CDP /
  10,074 ms BiDi, `innerText` ~109.5k). Baseline NOT changed.

- **2026-12-02 run 6 (log dir `~/workspace/testcap6-logs-v/`, after the
  M154–M160 arc; see `TEST_RESULTS.md` §14): 1 row flipped
  NOT_IMPLEMENTED → VERIFIED + 6 new rows, each with a passing test
  log as evidence (never from source alone). Matrix grew 181 → 187
  features; VERIFIED 50 → 57. The M154–M160 delta is now CLOSED:
  `input.labels` API, table IDL, table mutation methods, live
  collections, meter/progress/output value IDL, `location.pathname`
  sync after `pushState`, and the BiDi `userContext` payload field.**

| Feature | Test that passed | Log | Evidence |
|---|---|---|---|
| `input.labels` / `label.control` / `label.htmlFor` (M154) | `playwright-table-label-idl.mjs` (30/30), `puppeteer-table-label-idl.mjs` (27/27) | `reg-playwright-table-label-idl.mjs.log` | checks 16–27 (htmlFor get/set, control explicit/implicit/null/prefers-descendant, labels explicit/implicit/empty, hidden-labels, labels-other-tags, instanceof) + CDP oracles 28–30 (ariaSnapshot th columnheader, labelled textboxes, M153 pin) |
| Table IDL (M154) | same two gate scripts | `reg-playwright-table-label-idl.mjs.log` | checks 1–15 (rows length/order, td-only, empty, caption, tHead, tFoot, tBodies, section rows, cells, rowIndex, sectionRowIndex, cellIndex detached, direct-tr, snapshot, nested-table rows) |
| Table mutation methods (M157) | `playwright-table-mutation.mjs` (26/26), `puppeteer-table-mutation-bidi.mjs` (25/25) | `reg-playwright-table-mutation.mjs.log` | `{"ok":true,"passed":26,"failed":[],"total":26}` — insertRow/deleteRow (incl. ranges + empty), create/delete THead/TFoot/Caption/TBody, insertCell/deleteCell, mutation-observer + getters track the mutation, outerHTML oracle |
| Live `HTMLCollection` / `NodeList` (M158) | `playwright-live-collections.mjs` (20/20), `puppeteer-live-collections-bidi.mjs` (19/19) | `reg-playwright-live-collections.mjs.log` | `{"ok":true,"passed":20,"failed":[],"total":20}` |
| Meter / progress / output value IDL (M159) | `playwright-meter-progress-output.mjs` (12/12), `puppeteer-meter-progress-output-bidi.mjs` (12/12) | `reg-playwright-meter-progress-output.mjs.log` | `{"ok":true,"passed":12,"failed":[],"total":12}` — meter defaults/reflection/setters/clamping/invalid, progress indeterminate/determinate/setter, output type/defaultValue/value-mode, instanceof-labels |
| `location.pathname` / `history.length` / `history.state` sync after `pushState` (M160) | `playwright-location-pushstate-sync.mjs` (10/10), `puppeteer-location-pushstate-sync-bidi.mjs` (10/10) | `reg-playwright-location-pushstate-sync.mjs.log` | `{"ok":true,"passed":10,"failed":[],"total":10}` — pushState sync, replaceState url/no-url, pushState no-url/second, popstate-not-sync, back-length, after-back, push-after-back, after-third |
| BiDi `userContext` on payloads (M155) | `puppeteer-user-context.mjs` (12/12, raw WebSocket) | `reg-bidi-puppeteer-user-context.mjs.log` | `{"ok":true,"passed":12,"failed":[],"total":12}` — create default/named, nav default/named, history-named, net ok/fail-named, realms default/named, realm-created, discrimination |

- **NOT flipped — claim broader than the gate:** the History API row
  stays IMPLEMENTED. The M160 gate proves `location.pathname` /
  `history.length` / `history.state` sync after `pushState` (10/10),
  but the row also covers `back`/`forward`/`go` navigation, which the
  gate does not drive. The sync behaviour has its own new VERIFIED row
  (see table above). Same call as the `fetch()` row in runs 3–5.
- **Battery aggregates run 6:** default 1821/0, realtext 1841/0,
  nodefault 1696 as-run + m12 isolated 1/1 → 1821 effective, stub 66/0,
  TND 103/47, fuzz 2000/2000 0 panics, M11 style + geometry ✓✓,
  `veyra-js --lib` 289/289 — see `TEST_RESULTS.md` §14.3/§14.8. The
  `m12_probe_layouts_stay_out_of_phases` flake returned (as-run
  nodefault 1696/1, same test, same panic site `layout.rs:2752:9`);
  isolated re-run 1/1, same pattern as M153/M160 — not a regression.
- **Wikipedia probe run 6: FAIL at 10 s ×3, PASS at 30 s (see
  `TEST_RESULTS.md` §14.5)** — the standalone gate and both regression
  copies all timed out on `goto` (`waitUntil: "load"`, 10 s cap);
  the 30 s probe resolved in 12,606 ms with `bodyChars` 146,853
  (baseline exactly). Smoke Wikipedia rows pass on both drivers (goto
  9,589 ms CDP / 10,847 ms BiDi — `domcontentloaded` alone already
  ~10 s, so a 10 s `load` gate cannot pass right now). External
  slowness, not an engine failure; baseline NOT changed.
- **Regression as-run 191/193, effective 193/193:** the two as-run
  failures were both one-off/timeout, not engine regressions —
  `playwright-network-auth.mjs` 7/8 (check 4: `page.evaluate` raced a
  navigation, "Execution context was destroyed") re-ran 8/8, and
  `playwright-wikipedia.mjs` is the 10 s timeout above. See
  `TEST_RESULTS.md` §14.4.

- **2026-12-10 re-run 7 fase 1 (log dir `~/workspace/testcap7-logs-v/`,
  baseline M182; see `TEST_CAPABILITY_RESULTS_RERUN7.md`): matrix
  202 → 204 features (2 new rows: CDP Accessibility events M163,
  bfcache Tier 1 M181 PARTIAL); VERIFIED 92 → 93 (AX events flipped
  with `playwright-ax-events.mjs` 13/13 evidence from this run).
  Hygiene: 5 state-file names (M168–M173) realigned to matrix names
  (`check` was failing 10 problems before the fix, OK after); stale
  "no events" AX text updated. Suite vs baseline exact: battery
  1963/1983/1963/83, TND 104/47 (failed set identical to canonical
  47), fuzz 2000/2000, M11 ✓✓, WPT 1344/1692, regressions 258/258,
  raw 17/17, Gate 3 23/23, Wikipedia gate PASS 10,027 ms /
  bodyChars 146,909 (30 s budget). Modern probe 33/36 CDP + 34/36
  BiDi — external failures only (acid3 + uitestingplayground bad
  certs, html5test screenshot font timeout CDP-only; youtube passed
  both drivers this run). DEFERRED 0.**

- **2026-12-10 build 20 tes re-run 7** (log dir
  `~/workspace/testgaps7-build-logs-v/`, regresi **301/301** —
  258 baseline + 41 gate baru T-01–T-20 + 2 gate encode-fragment
  M183; binary debug `8614ab71…` sesudah fix M183 mendarat di
  tengah build): 6 baris flip IMPLEMENTED → VERIFIED ber-evidence
  log run ini — `document.createDocumentFragment` (baris baru
  H-02), DOM serialization outerHTML/innerHTML, `localStorage`,
  `sessionStorage`, `navigator.userAgentData`,
  `crypto.getRandomValues`/`randomUUID`. Matrix 205 fitur /
  VERIFIED 99. Deviasi yang di-pin gate baru (frameLocator tidak
  resolve, worker error membunuh context, composedPath [],
  cloneNode/append/prepend absen, dll.) dicatat di
  `docs/TESTING_GAPS_BUILD_RESULTS_RERUN7.md` + findings log dir.

- **2026-12-12 re-run 8 fase 1** (log dir
  `~/workspace/testcap8-logs-v/`, baseline M189 `73b7d57`):
  7 baris baru M183–M189 (encode_fragment, frameLocator,
  worker-throw, cloneNode/append/prepend, event deviations,
  isSecureContext+timeline, Range mutation) flip VERIFIED
  ber-evidence gate regresi run ini; teks basi cloneNode/Range
  "absent" diperbaiki. Matrix 212 fitur / VERIFIED 106.
  Suite: battery 1963/1982+1 flake timing realtext (rerun
  tunggal ok)/1963/83, TND 104/47 set identik, fuzz 2000/2000,
  WPT 1344/1692, regresi 309/309, raw 17/17, Gate 3 23/23,
  probe 34/36 dua driver (gagal sertifikat cacat saja).
  DEFERRED 0.
