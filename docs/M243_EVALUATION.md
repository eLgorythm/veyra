# M243 Evaluation — DOMParser 1b

Plan: `docs/M243_PLAN.md`. Baseline M242 (`45e05c7`):
battery 2160/0, regression effective 433/436 (2 external
modern-probe timeouts + 1 known-fast first-use 53.6/50 ms
accepted by El, threshold not moved), TND 104/47, gate
READY. Gassed by El 2026-12-25 21:08 WIB. Basis: Guin's
constructor/instanceof/DOMParser research, independently
verified (`research_notes/verifikasi-constructor-
instanceof-domparser-guin-2026-12-25.md` §6, workspace
root): exactly 5 enum types, new document with content
type = requested type, URL/origin inherited from the
relevant document, UTF-8, scripting disabled, no browsing
context, XML failure returns a parsererror document
(Mozilla namespace), never throws.

## 1. Baseline / what was wrong

- `DOMParser` absent entirely (`ReferenceError`), the
  last named hole from the M240 audit tier-1 queue (#4)
  after M242 shipped 1a registry/instanceof.
- No XML parser at all: XHR `responseXML` (M241) parsed
  through the HTML fragment parser with a recorded
  deviation (tagName uppercase, well-formedness loose).
- No CDATASection / ProcessingInstruction node kinds, so
  XML character data had nowhere honest to live.
- `document.contentType` / `characterSet` / `compatMode`
  / `origin` absent; `defaultView` returned the window
  for ANY document and `document.location` the window
  location singleton — both wrong for a document without
  a browsing context (visible on `new Document()`).
- `ownerDocument` always returned the realm document,
  wrong for nodes inside a second document.
- tagName/nodeName uppercased every HTML-namespace
  element, wrong inside an XHTML document (DOM rule:
  uppercase iff HTML namespace AND node document is an
  HTML document).
- `document.importNode` / `adoptNode` absent, so the
  adoption half of DOMParser had no API surface.
- XMLSerializer (M129) applied HTML void-element and
  raw-text rules to every namespace (`<link>` in XML
  lost its end tag, `<script>` text unescaped).

## 2. Scope

A) `DOMParser` constructible via the M242 registry (new
table rows: DOMParser + XMLSerializer constructible,
CDATASection illegal ← Text, ProcessingInstruction
illegal ← CharacterData), `parseFromString` brand-checked
(fake receiver incl. `Object.create(DOMParser.prototype)`
→ TypeError), type outside the 5-value enum → WebIDL
TypeError, missing arguments → TypeError.
B) `text/html`: own HTML parser into a new inert document
— scripts never executed, subresources never loaded (no
browsing context; loading is a separate engine step over
main/frame documents only), contentType `text/html`, URL
and origin inherited from the caller, characterSet
UTF-8, compatMode from the parse (no doctype →
BackCompat), `defaultView`/`location` null, M242
instanceof chain (HTMLDocument primary interface,
browser-observable), adoption into the main document via
appendChild / importNode / adoptNode.
C) Four XML types: hand-written honest XML subset parser
(`veyra-html/src/xml.rs`) — elements/attributes (single
+ double quotes), text, CDATA, comments, processing
instructions, XML declaration, DOCTYPE kept as a
DocumentType node with the internal subset skipped and
NO DTD entity expansion (custom entity reference =
unknown-entity error), basic namespaces (default xmlns,
xmlns:prefix, prefix/localName/namespaceURI, unbound
prefix = error, reserved-prefix rules), predefined +
numeric character references with Char-production
validation, well-formedness enforced (mismatched tags,
duplicate attributes qualified and expanded, junk outside
the root, multiple roots, illegal characters, `]]>` in
text, `--` in comments, reserved PI target). Failure does
NOT throw: parsererror document, root `parsererror` in
`http://www.mozilla.org/newlayout/xml/parsererror.xml`
with the error detail (line/column) as text, contentType
= requested type. tagName case-sensitive; xhtml/svg run
the same path (XHTML elements keep qualified case, SVG
root is an SVGElement).
D) XMLSerializer roundtrips a DOMParser XML result
(namespaces, CDATA, escaped attributes/text, XML
`<link>` keeps its end tag); serializer void/raw-text
rules are now HTML-namespace only.
Out of scope, unchanged: DTD internal subset / custom
entities, XSLT/XPath/schema, DOMParser in workers (absent
stays absent), Document/Element batch remainder, BiDi,
realm-install optimization.

## 3. Implementation

- `veyra-dom`: new `NodeKind::CdataSection` (nodeType 4)
  and `NodeKind::ProcessingInstruction{target,data}`
  (nodeType 7); Document-root fields `document_content_type`
  and `quirks_mode`; serializer CDATA/PI arms + void/raw
  rules HTML-namespace only; textContent includes CDATA,
  excludes PI/comment/doctype; live-range boundary length
  covers both kinds.
- `veyra-html/src/xml.rs` (new, ~800 lines incl. 5 unit
  tests): recursive-descent XML parser over the input
  string. Line-ending normalization (CRLF/CR → LF, char
  ref `&#13;` still yields CR), BOM stripped, declaration
  only at start (encoding pseudo-attribute inert — input
  is already a UTF-8 string per spec), misc before/after
  root (whitespace/comments/PIs/one DOCTYPE), exactly one
  root, attribute-value normalization (literal tab/LF →
  space, char refs preserved), namespace scope stack
  (default-namespace undeclaration, xmlns binding rules,
  `xml` prefix rules; default namespace never applies to
  attributes; xmlns attributes stored verbatim so
  getAttribute/serializer work), names are
  namespace-well-formed NCName[:NCName], depth cap 512,
  errors carry 1-based line/column.
- `veyra-js/src/dom_parser_bindings.rs` (new): brand
  native data, enum check, text/html via `parse_document`
  (inert by construction), XML via `parse_xml_document`,
  parsererror document builder; installed in the window
  realm only.
- `veyra-js` bindings: CDATA/PI prototypes + illegal
  constructors + globals, `prototype_for` arms, nodeType/
  nodeName arms, CharacterData data/nodeValue/length and
  substring/append/insert/delete/replaceData generalized
  to CDATA/PI, PI `target` accessor, tagName/nodeName
  uppercase rule (HTML namespace AND HTML document),
  `ownerDocument` tree-root walk, `defaultView`/`location`
  null without a browsing context, `document.contentType`
  / `characterSet` / `compatMode` / `origin` accessors,
  `document.importNode`/`adoptNode` (Document/ShadowRoot
  argument → NotSupportedError). Exhaustive-match arms in
  inner_text (CDATA renders, PI nothing), xpath (CDATA =
  text node; PI reports as comment, doctype precedent),
  treewalker whatToShow bits (0x8/0x40), engine-api CDP
  DOM + BiDi node serialization (types 4/7).
- Tests: 5 XML parser unit tests (namespaces/CDATA/
  entities/PI; xhtml/svg/null namespaces; doctype kept +
  internal subset skipped + custom entity errors; 17
  well-formedness error cases; attribute normalization +
  char refs), 1 binding-level DOMParser test in
  executor.rs, registry table test updated.

## 4. Gate

`playwright-m243-domparser.mjs` (CDP) +
`puppeteer-m243-domparser-bidi.mjs` (BiDi), 8 checks:
1 ctor/brand/enum TypeErrors (plain call, fake this,
prototype-object this, bad type, case-mismatched type,
missing args; descriptor + name/length), 2 text/html
inert (script flag unset, `/hit.png` resource hit count
0 after 400 ms) + contentType/characterSet/compatMode/
URL/origin/defaultView/location + main-document meta
unchanged, 3 adoption (appendChild moves node,
ownerDocument flips, importNode clones XML node into
main), 4 XML namespaces/CDATA/PI/entities/case +
illegal CDATASection/ProcessingInstruction constructors,
5 parsererror no-throw for 6 failure classes (mismatched
tag, undefined entity, junk after root, unbound prefix,
empty input, DOCTYPE custom entity) + DOCTYPE-without-
entity-use parses, 6 xhtml (tagName `html` lowercase,
not HTMLDocument) + svg (SVGElement, foreignObject
case), 7 XMLSerializer roundtrip (reparse serialized
output, structure + CDATA + escapes + `</link>`),
8 M242 instanceof regression + `new Document()` meta
(application/xml, null defaultView/location) + worker
`typeof DOMParser === "undefined"`.
Result: 8/8 CDP, 8/8 BiDi. Negctl on the M242 binary
(sha `22cf7156`): 0/8 (`DOMParser is not defined` on
checks 1–7; check 8 shows the old wrong meta:
contentType undefined, defaultView window, location
object).

## 5. Suites

Sequential driver (`~/workspace/m243-logs/run-all-m243.sh`,
copied from M242 with `L=` updated in every driver and
diffed; VM restart killed it during regressions at
344/438 markers, resumed with `run-resume-m243.sh` —
green phases not rerun, binary shas verified unchanged).
Build debug+release before gates; rebuild after battery
variants; binary shas stable pre/post battery (debug
`abceffbb`, release `c7476b30`).

- Battery default **2166/0** (2160 + 5 XML parser + 1
  DOMParser binding test), realtext **2188/0**, nodefault
  **2166/0**, stub **89/0**.
- TND **104/47**, exit 101 expected; failed set equals
  the canonical 47 except the known M227 rename
  (`tab_traverses_focus` vs `tab_dispatches_keydown_only`).
- Fuzz 2000 iterations, 0 panics. M11 style + geometry
  hashes unmoved.
- Gate final 8/8 CDP + 8/8 BiDi (post-battery rebuild).
- Regressions **436/438**. The 2 failures are the known
  recorded classes, reported as-is, nothing waived:
  `playwright-modern-probe` external timeout (exit 124,
  stuck after freek.dev at github; its BiDi twin passed
  this run) and `puppeteer-first-use-bidi` known-fast
  median **55.0 ms** vs the 50 ms threshold (M242:
  53.6 ms; four more interfaces installed per realm —
  DOMParser/XMLSerializer/CDATASection/
  ProcessingInstruction; threshold NOT moved, realm-
  install optimization remains the recorded follow-up).
  Both new M243 gates pass inside the regression set.
- Raw **17/17**, Gate3 **23/23**, jscompat **149 + 149
  + 6**, all ok.

## 6. Remainders / deviations (honest)

- DTD internal subset is skipped, never expanded: a
  custom entity reference is a parsererror (recorded
  plan scope, not faked).
- XML subset limits: names accept alphabetic/`_` start
  and alphanumeric/`_-.` continue (full XML NameChar
  ranges not modeled); attribute namespaceURI/prefix
  reflection stays at the M242 level (prefixed attributes
  readable by qualified name via getAttribute); no
  xml:space/xml:lang semantics; depth cap 512.
- CSS type-selector local-name matching for prefixed XML
  elements is not implemented (`querySelector('c')` does
  not match `<p:c>`; qualified-name matching only) —
  found by the binding unit test, recorded, not widened.
- `adoptNode` into a non-main document: an adopted but
  unappended node's ownerDocument reports the realm
  document until appended (ownerDocument is a tree-root
  walk; no per-node document field).
- XHR `responseXML` still parses via the HTML fragment
  parser (M241 recorded deviation) — switching it to the
  new XML parser was not in M243 scope.
- `XMLSerializer` exists in the worker realm
  (pre-existing; spec exposes it on Window only).
  DOMParser itself is correctly absent there.
- `document.head`/`body` search any descendant by tag, so
  an XML document containing `<body>` returns it (spec:
  HTML documents only) — pre-existing shape, untouched.
- text/html primary interface is HTMLDocument
  (browser-observable); the spec algorithm text says
  "new Document" — verification §6 noted Document for
  all types, gate pins HTMLDocument for text/html and
  Document-not-HTMLDocument for the XML types.

## 7. Parent verdict

DONE, parent-verified 2026-12-25. Parent recount matches
builder tally: battery 2166/2188/2166/89, TND 104/47
canonical except M227 rename, tree binary debug abceffbb.
Parent re-ran both gates: 8/8 CDP + 8/8 BiDi; negctl M242
0/8. Regressions 436/438: playwright-modern-probe external
timeout (BiDi twin passed this run) and
puppeteer-first-use-bidi known-fast median 55.0 ms vs 50 ms
threshold (+4 interfaces/realm; threshold not moved, class
accepted by El at M242, install-optimization follow-up
stands). Raw 17/17, Gate3 23/23, jscompat 149+149+6.
Remainders in §6 accepted, incl. DTD custom entities as
parsererror, CSS type selectors not local-name matching
prefixed XML elements, XHR responseXML still HTML-parsed
(M241 deviation, next XML candidate). DOMParser 1b closes
Guin research split; BiDi surface remainder next candidate.
