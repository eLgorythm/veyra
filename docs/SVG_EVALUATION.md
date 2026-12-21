# M86 Evaluation — SVG `document.createElementNS` (DOM-level, Tier 1)

Milestone 7 of the finish-everything chain (El 2026-11-13 05:00; M79 PARKED, Bab IV EXCLUDED).
Plan: `docs/M86_PLAN.md`. Builder: subagent, 2026-11-16. §7: parent (independent verification).

## §1. §0 decisions — what was built, and what changed

### §0.1 Scope is DOM-level ONLY — kept

Zero `svg`/`Svg` in `veyra-layout`, `veyra-paint`, or
`veyra-style` (re-grepped at build time: the only hits are the
pre-existing `svg` fixture string in `veyra-js/tests/
inner_text.rs`, which asserts `namespaceURI` and is still
valid). No layout/paint/style file was touched. An `<svg>`
lays out exactly as before (unknown inline element, no
rasterization). Rendering SVG shapes is still a separate
milestone.

### §0.2 The M67 comment was STALE — corrected on the record

The comment (`bindings.rs:6886-6897`, was :6773-6782 at plan
time) now reads: "M86 correction of the M67 comment: the
parser DOES handle SVG foreign content (`tree_builder.rs`), so
parsed `<svg>` elements exist — and since M86 they ARE
instances, via `prototype_for`'s namespace dispatch." The
premise it replaced ("Veyra parses no SVG") was false, as the
plan audit showed; the parsed-element prototype fix (§0.3)
is real and gate-tested (group 5).

### §0.3 `prototype_for` dispatches on namespace first — built, with one refinement

`bindings.rs:972-1010`: `Svg` → the shared `SVGElement`
prototype; `MathMl` / `Other` / null-namespace → the plain
`Element` prototype; `Html` → the per-tag table. The
refinement (forced by WPT, see §2): the Html arm dispatches
on the **local name, case-preserved** (`split_qualified_name
(tag).1`), not on the stored tag and not lowercased. DOM
Standard, "create an element": the element interface is
looked up for *localName* + namespace — so
`createElementNS(HTMLNS, "html:span")` IS an
`HTMLSpanElement`, while `createElementNS(HTMLNS, "SPAN")` is
an `HTMLUnknownElement`. The old code lowercased the whole tag
(`tag_name_lower`) and would have answered both wrong. Parsed
HTML tags have no prefix and are lowercase, so the change is
identical to the old dispatch for every element the parser
produces. A side effect worth naming: a null-namespace
element now falls into the Element-prototype arm (previously
it shared the Html arm) — correct per WPT, since a null-ns
`span` is a plain `Element`, not an `HTMLElement`.

### §0.4 `tagName` uppercases ONLY for HTML — built as planned

`tagName` (`bindings.rs:3112`) and `nodeName` (`:1587`,
same bug class, adjacent accessor, bundled and flagged
here): uppercase iff `namespace() == Some(Namespace::Html)`,
else the stored qualified name as-is. `foreignObject` now
reports `foreignObject`, not `FOREIGNOBJECT`.

### §0.5 Namespaces — built with a CORRECTION to the plan's resolution rule

`Namespace` gained `Other(String)` AND `None`
(`veyra-dom/src/node.rs:56-62`). `Copy` is gone (heap
string), which forced `ns.clone()` at three moved-`ns`
sites in `tree_builder.rs` plus two non-exhaustive matches
there and one in `dump.rs` — all three are parser-only
paths where `None`/`Other` never arise, and each got a
defensive arm with that comment.

**The plan's resolution rule was wrong and is corrected
here (see §2 for the evidence):** `null` / `undefined` /
`""` is the DOM **null namespace** — `namespaceURI` null,
plain `Element` — NOT `Namespace::Html`. The plan's
`from_uri(None | Some("")) → Html` is replaced by
`from_uri(Option<&str>) -> Option<Namespace>` returning
`None` for null/empty, `Some(Html/Svg/MathMl)` for the
three known URIs, `Some(Other(uri))` otherwise; the
binding stores `ns.unwrap_or(Namespace::None)` and
`Node::namespace()` maps the `None` variant back to Rust
`None`, so every `namespace()` caller sees the DOM null.
**The plan's lowercasing rule was also wrong and is
removed:** `createElementNS` does NOT lowercase — the
internal createElementNS steps have no lowercasing step
(contrast `createElement`, which lowercases). The
qualified name is stored verbatim; `createElementNS(HTMLNS,
"SPAN")` has localName `"SPAN"` and is an
`HTMLUnknownElement`.

The nullable-arg trap held as planned: the namespace arg
is checked with `is_null()` / `is_undefined()` before
`arg_string` (which would coerce `null` to `"null"`). The
qualifiedName arg is a non-nullable DOMString, so `null`
→ `"null"` there is correct WebIDL behaviour (WPT's own
data table relies on it: `createElementNS("http://
example.com/", null)` creates an element with localName
`"null"`).

### §0.6 Qualified-name validation — built, spec-full

`veyra-dom/src/names.rs` (new, 11 pure `#[test]`s):
`split_qualified_name` + `validate_qualified_name
(qualified_name, namespace: Option<&str>)`. The validator
implements DOM Standard "validate and extract" steps 1–5
for the `element` context: empty / forbidden chars
(`' ', '<', '>', '/', '=', '"', '\'', '\t', '\n', '\r'` —
the `createElement` set) / multiple `:` / empty parts →
`InvalidCharacterError`; prefix + null namespace → 
`NamespaceError`; `xml` prefix with wrong namespace →
`NamespaceError`; `xmlns` name/prefix rules →
`NamespaceError`. The plan's §0.6 shorthand ("`xmlns` →
`NamespaceError`") is refined to the spec-full steps 4–5:
`createElementNS(XMLNS_NS, "xmlns")` is VALID (WPT data
table row), as is `createElementNS(XML_NS, "xml:foo")`;
both are asserted no-throw in the unit tests and the
gates. Storage is as planned: `tag` holds the full
qualified name; `localName` / `prefix` are derived by
splitting. Errors are named `Error` objects via the
module-local `throw_named` (bindings.rs, crypto shape) —
the third module-local copy in the codebase (crypto +
canvas + bindings); unification with the older M81
`type_error("Name:...")` convention in XHR is still
churn-only and was NOT smuggled in.

**Documented deviation (plan's char set, not the spec's
full production):** the validator uses the plan's
forbidden-char set rather than the spec's full
valid-element-local-name production — e.g. a leading
digit or `\f` in a name is accepted where the spec's
`Name` production would reject it. No WPT case in the
`Document-createElementNS` data table exercises it.

### §0.7 The `SVGElement` prototype is stored in refs — confirmed

`bindings.rs:6897-6905`: `store_in_refs(state,
&proto_key_for_ctor("SVGElement"), ...)` — the proto is
built by `build_html_element_proto(&element_proto)`, so
its chain is `SVGElement` → `Element.prototype` (the
Chrome chain). The constructor stays abstract (`Illegal
constructor`). No per-tag SVG constructors.

## §2. Deviations from the plan (all spec/WPT-grounded, all found by direct reading)

The plan was written from a correct repo audit but two of
its §0.5/§2 expectations contradict the DOM Standard and
WPT. Each was verified by reading the primary sources
directly on 2026-11-16 (DOM Standard, crawled 03:43 UTC;
WPT `dom/nodes/Document-createElementNS.html`, crawled
03:48 UTC), not from memory:

1. **Null namespace is NOT the HTML namespace (plan
   §0.5, §2 group 2).** WPT "null namespace" / "undefined
   namespace" / "empty string namespace" tests
   (`createElementNS(null, "span")` etc.) assert
   `namespaceURI` **null**, `tagName` `"span"`, `instanceof
   HTMLElement` **false**, `instanceof HTMLSpanElement`
   **false**. The plan's "`null`/`undefined`/`""` →
   `Namespace::Html"`, and group 2's "`createElementNS
   (null, 'div')` → HTML div, `instanceof HTMLDivElement`"
   and "`createElementNS('', 'span')` → HTML", are all
   wrong. Implemented: `Namespace::None` + `namespace()`
   → Rust `None` (§1 §0.5). The gates assert the WPT
   behaviour (group 2, `nullDiv` / `emptySpan` entries).
2. **`tagName` for SVG elements is lowercase (plan §2
   group 2).** DOM Standard: `tagName` returns the
   *HTML-uppercased qualified name* — uppercased iff the
   element is in the HTML namespace AND its node document
   is an HTML document, else the qualified name as-is
   (§4.10, L5855–5864; `tagName` getter steps L6218).
   So `createElementNS(svgNS, 'svg').tagName` is `'svg'`,
   not `'SVG'`, and `'rect'` not `'RECT'`. The plan's
   group 6 ("the probe's exact check returns
   `'created:svg'`") and group 3 ("`x:rect` → tagName
   `'x:rect'`, `foreignObject` kept") are spec-correct
   and CONTRADICT group 2 — group 2 is the error. The
   gates assert `'svg'` / `'rect'`.
3. **`createElementNS` does not lowercase (plan §0.5).**
   The internal createElementNS steps (DOM Standard
   L4987–4993) have no lowercasing step; only
   `createElement` lowercases (L4976). WPT "Upper-case
   HTML element": `createElementNS(HTMLNS, "SPAN")` →
   localName `"SPAN"`, `instanceof HTMLElement` true,
   `instanceof HTMLUnknownElement` true, `instanceof
   HTMLSpanElement` **false**. The plan's "lowercased
   ONLY when the resolved namespace is Html" would have
   made it an `HTMLSpanElement`. Implemented: store the
   qualified name verbatim (§1 §0.5). Unit test
   `uppercase_html_is_unknown_element` + gate group 2
   assert the WPT behaviour.
4. **Prototype dispatch is by local name (plan §0.3
   refinement).** WPT "Lower-case HTML element with a
   prefix": `createElementNS(HTMLNS, "html:span")` →
   `instanceof HTMLSpanElement` **true**. A tag-table
   lookup on the full qualified name (`"html:span"`)
   would miss; the DOM Standard looks the interface up
   for localName + namespace. Implemented in
   `prototype_for` (§1 §0.3). The case is asserted by
   the unit test `html_namespace_via_xhtml_uri`, not by
   the gates — see §6 item 2.

## §3. Tests

### Pure-Rust `#[test]`s — `veyra-dom/src/names.rs`, 11 tests

`split_qualified_name` (plain / prefixed / first-colon
split), `validate_qualified_name` (empty → Invalid;
forbidden chars ×10; two colons / empty parts; prefix +
null ns → NamespaceError; `xml` prefix wrong ns;
`xmlns` rules incl. the spec-full `x:xmlns` + SVG ns =
Ok case that caught a wrong first test expectation —
the implementation was right, the expectation was
wrong, settled by reading DOM Standard §1.4 step 10),
`from_uri` (null/"" → None; three known URIs; Other).
`veyra-dom` **24/24**, `veyra-html` **22/22**.

### Boa-runtime tests — `crates/veyra-js/tests/svg.rs`, 11 tests

`create_element_ns_present`, `svg_element_creation`
(tagName `'svg'`, instanceof chain), 
`html_namespace_via_xhtml_uri` (`span` → `SPAN` /
`HTMLSpanElement`; `html:span` → `HTML:SPAN` /
`HTMLSpanElement`), `uppercase_html_is_unknown_element`
(WPT case), `null_namespace_is_plain_element` (null /
undefined / `''` → null namespaceURI, plain Element),
`qualified_names` (`x:rect`, `foreignObject`, HTML
`div` localName/prefix), `qualified_name_errors` (7
throw cases + 2 spec-full no-throw cases),
`parsed_svg_elements` (fixture: svg/rect
`instanceof SVGElement`, `foreignObject` case,
math/mi plain Elements), `m71_payoff_check` (exact
probe expression → `'created:svg'`), `other_namespace`
(`urn:example:foo`), `mathml_namespace`. **11/11**;
`veyra-js --lib` **139/139** (unchanged count: no new
lib tests — the validator tests live in `veyra-dom`).

Two test-authoring bugs were the builder's own, not
engine bugs: (a) five expectations wrote `"null"` for a
null `prefix`/`namespaceURI` inside a JS `[…].join('|')`
— JS stringifies `null` as `""` in a join, the engine
was right; (b) a "missing namespace argument" assert
called `createElementNS('span')` with one argument,
which passes `'span'` as the *namespace* and leaves the
qualified name missing (`InvalidCharacterError`) — the
`undefined` loop case already covers the null namespace,
so the assert was deleted.

Stale-absence greps (M81 lesson): no absence tests for
`createElementNS` / SVG existed in `resources.rs` or
`veyra-js/tests` before or after the build (only the
`inner_text.rs` svg fixture, still valid, and the M71
probe diagnostic lines, NOT edited — they flip inside
the regression run).

## §4. Verification (builder runs, `~/workspace/m86-logs/`)

Builds: `cargo build --offline` debug (49.56 s) + release
(2 m 47 s), both exit 0. Unit: `veyra-dom` **24/24**,
`veyra-html` **22/22**, `veyra-js --test svg` **11/11**,
`veyra-js --lib` **139/139**.

Gate 1: `cdp-svg.mjs` **39/39 + ALL OK** (40 OK lines),
`puppeteer-svg-bidi.mjs` **39/39 + ALL OK** (40 OK lines).
Assertion bodies are identical modulo indentation (39
`eq(` calls each, 8 `evaluate` payloads each). The BiDi
gate's first run failed on `page.evaluate(fn, {...})`
object arguments (see §6 item 1); both gates were
restructured to inline the namespace URIs as literals,
and both re-ran green.

Battery (03:58:57–04:26:40 UTC, ~28 min): default
**1360/0**, real-text **1380/0**, no-default **1360/0**,
stub **45/0**, true-no-default **70/47** (exit 101,
expected), M11 ✓✓ (`m11_style_hashes_unchanged` +
`m11_geometry_hashes_unchanged`), fuzz **2000/2000**, 0
panics, slowest 10,523 µs. Cross-check:
1360+1380+1360+45+70 = **4215/47** = M85 4149/47 + 66
(22 new tests × 3 phases: 11 `svg.rs` + 11 `names.rs`
— exactly as expected). The TND failure set is
byte-identical to M85 (diff empty, 47 lines).

Regressions: **86/87, fail=1** — the only failure is the
known environmental Wikipedia flake
(`reg-playwright-wikipedia.mjs.log`: `page.goto: Timeout
10000ms exceeded`, DEBUG binary + 10 s timeout against
live Wikipedia). Proven environmental by the standing
procedure: a diff-verified copy with only release binary
+ 30 s timeout passed in **5,944 ms**,
`{"ok":true,"title":"Internet - Wikipedia","bodyChars":
146698}` (log `wiki-proof-30s.log`; the copy was deleted
after the run). The suite grew 85 → 87 as planned (the
two new SVG gates are in the glob and both print ALL OK
in-run). No other script failed.

Raw: **9/9** (`RAW: pass=9 fail=0`). Gate 3: **23/23**
(`GATE3: pass=23 fail=0`).

Probes: **11/11** `firstFailure: null` both drivers (11
site lines each); checklist `"svg element":"created:svg"`
both drivers (was `"threw:not a callable function"`).

## §5. What was NOT done (plan §1, explicit)

No SVG rendering / layout / paint of any kind; no
per-tag SVG constructors (`SVGSVGElement`,
`SVGRectElement`, …); no `SVGSVGElement` IDL
(`width`/`height`/`viewBox`); no `MathMLElement`
global (gate group 1 asserts `typeof MathMLElement ===
'undefined'`); no `innerHTML` SVG changes; no
XML-namespace special-casing beyond the §0.6 error
checks. `getContext('webgl')` still returns `null`
(M85); `attachShadow` / `serviceWorker` / `scrollTo`
still absent (M71 checklist, unchanged).

## §6. Open items / follow-ups

1. **BiDi `script.callFunction` rejects object
   arguments.** The BiDi gate's first draft passed the
   namespace URIs as a `page.evaluate(fn, {...})`
   argument object; Puppeteer over BiDi serializes that
   as a `script.callFunction` object argument and
   Veyra's BiDi server throws `Protocol error
   (script.callFunction): invalid argument object value
   needs a value`. The CDP path accepts the same call.
   This is a pre-existing BiDi gap, NOT an SVG gap: both
   gates were restructured to inline the URIs as
   literals (their assertion bodies stay identical),
   and the gates pass. A future milestone should
   support object (and array) arguments in
   `script.callFunction` — `page.evaluate(fn, obj)` is
   a common Puppeteer shape and the current failure is
   a protocol error, not a script error.
2. **Gate group 2 does not assert the prefixed-HTML
   prototype case.** `createElementNS(HTMLNS,
   "html:span") instanceof HTMLSpanElement` is covered
   only by the unit test, not by either gate (the gate
   asserts the unprefixed `div` case). If a later
   milestone touches `prototype_for`, port that unit
   case into the gates.
3. **`throw_named` is now a third module-local copy**
   (crypto + canvas + bindings). Unification with the
   older M81 `type_error("Name:...")` convention in XHR
   is churn-only; do it once, if ever, as its own
   cleanup — not smuggled into a feature milestone.
4. **Validator char set is the plan's, not the spec's
   full `Name` production** (§1 §0.6 deviation):
   leading digits / `\f` etc. are accepted. No WPT
   case in the `Document-createElementNS` data table
   exercises it; a WPT-driven hardening pass could
   tighten it.
5. **No DOMException constructor yet** (standing since
   M83/M84): crypto errors and these SVG errors are
   real `Error` objects with an own `name`, not
   `DOMException`s. If a later milestone builds
   `DOMException`, re-point the abort reason (M83),
   crypto errors (M84), and these (M86) together.

## §7. [Parent fills in.]

### §7.1 Parent verification (own runs, `~/workspace/m86-logs-v/`)

Builds: `cargo build --offline` debug + release, both exit 0.
Unit: `veyra-dom` **24/24**, `veyra-html` **22/22**, `veyra-js
--test svg` **11/11**, `veyra-js --lib` **139/139**.
Gate 1: CDP **39/39 + ALL OK**, BiDi **39/39 + ALL OK**.
Battery (04:43:06–04:52:36 UTC, ~9.5 min — the builder's 28 min
was VM load, not a code difference): default **1360/0**,
real-text **1380/0**, no-default **1360/0**, stub **45/0**,
true-no-default **70/47** (exit 101, expected), M11 ✓✓
(style + geometry hash tests green), fuzz **2000/2000**, 0
panics, slowest 10,316 µs. Cross-check: 1360+1380+1360+45+70 =
**4215/47** = M85 4149/47 + 66 (22 new tests × 3 phases —
exactly as expected). The TND failure set is byte-identical
to M85 (diff empty, 47 lines).
Regressions: **87/87, fail=0** on the parent's FULL re-run
(§7.4). Raw **9/9**. Gate 3 **23/23**. Probes **11/11**
`firstFailure: null` both drivers (11 site lines each, read
from the parent's own regression logs); checklist
`"svg element":"created:svg"` on BOTH drivers (was
`"threw:not a callable function"`).

### §7.2 The plan was wrong in three places — owned, with primary sources

The parent wrote `M86_PLAN.md` §0.5/§2 from a (wrong) memory
of the DOM Standard; the builder corrected it by reading the
spec + WPT directly. The parent re-verified each correction
against the DOM Standard itself (crawled 2026-11-16 04:41
UTC) — all four hold:

1. **Null namespace is NOT the HTML namespace.**
   `createElement` sets the namespace to HTML itself
   (L4980–4983). `createElementNS` does not: its internal
   steps (L4989–4993) pass the validated namespace
   straight to "create an element", and "create an
   element" (L6015–6018) looks the interface up for
   `localName` + `namespace` and creates the element
   internal with that same namespace — there is NO
   null→HTML step anywhere in the chain. L4966: "The
   element interface for any name and namespace is
   `Element`, unless stated otherwise" — null namespace
   → plain `Element`. The builder's `Namespace::None`
   is exactly right; the plan's `from_uri(None |
   Some("")) → Html` was wrong.
2. **`tagName` for SVG is lowercase.** `tagName` returns
   the *HTML-uppercased qualified name* (L6218), which
   uppercases only "if this is in the HTML namespace
   and its node document is an HTML document"
   (L5855–5864). `createElementNS(svgNS, 'svg').tagName`
   is `'svg'`. The plan's group 2 (`'SVG'`/`'RECT'`)
   was wrong — and it contradicted the plan's own
   group 6 (`created:svg`), which was right.
3. **`createElementNS` does not lowercase.** Only
   `createElement` lowercases (L4976); the internal
   createElementNS steps (L4987–4993) have no
   lowercasing step. `createElementNS(HTMLNS, "SPAN")`
   → localName `"SPAN"`, `HTMLUnknownElement`. The
   plan's "lowercased ONLY when the resolved namespace
   is Html" was wrong.
4. **Interface lookup is by local name + namespace**
   (L6015): `createElementNS(HTMLNS, "html:span")` IS
   an `HTMLSpanElement`. The builder's `prototype_for`
   Html arm dispatches on the case-preserved local name
   — verified in code at `bindings.rs:972-1010`.

### §7.3 Adjudications

- **Gate "diff-identical" holds.** The 39 `eq(` bodies
  are identical between the two gates under a
  balanced-paren, whitespace-normalized comparison
  (the parent's first regex miscounted; the eval's "8
  evaluate payloads each" also checks out — presence,
  creation, qnames, errors, parsed, one inline, other,
  mathml). Driver scaffolding differs as it must.
- **The validator deviation is bidirectional, not
  just the documented loose direction.** The eval §1
  §0.6 documents the loose side (leading digits / `\f`
  accepted where the spec's `Name` production rejects
  them). The other side is unrecorded: the plan's
  forbidden-char set also REJECTS `=` and `"` where
  the spec ALLOWS them — §1.4 L86–96: a local name
  whose first code point is ASCII alpha is valid
  unless it contains ASCII whitespace, NUL, `/`, or
  `>` — so `a=b` and `a"b` are valid element local
  names per spec but throw `InvalidCharacterError` in
  Veyra. This is the same set `createElement` uses,
  so it is a shared over-strictness, not an M86-only
  bug, and no WPT case in the
  `Document-createElementNS` table exercises it. Not
  a blocker; record it as a §6 follow-up (tighten the
  validator to the §1.4 production, for `createElement`
  and `createElementNS` together).
- **`Some(Namespace::None)` in `prototype_for` is
  unreachable** — `namespace()` maps the `None`
  variant to Rust `None`, so the arm can never match.
  Defensive dead code, harmless; the match must
  cover it.
- **`nodeName` bundled fix verified** (`bindings.rs
  :1603`): same HTML-only uppercase rule as `tagName`.
- **Third `throw_named` copy** (crypto + canvas +
  bindings): churn-only, agreed — unification is its
  own cleanup, never smuggled into a feature milestone.
- **Gate group 2 gap stands** (§6 item 2): the
  `html:span → HTMLSpanElement` case is unit-tested
  only. Port it into the gates if `prototype_for` is
  ever touched.

### §7.4 VM restart #14 killed the parent's first regressions attempt

The first full regressions run was interrupted by a
runtime restart at ~86/87 per-script logs with NO
`REGRESSIONS:` line written. Per the standing rule the
parent did a FULL re-run from scratch and did NOT tally
the partial: the re-run gave **87/87, fail=0** — better
than the builder's 86/87, because the known Wikipedia
flake passed in the re-run. The restart count stands at
14.

### §7.5 The BiDi `script.callFunction` object-arg gap is real and pre-existing

§6 item 1: `page.evaluate(fn, {...})` over BiDi fails
with a protocol error (`object value needs a value`)
while CDP accepts it. The gates work around it by
inlining the URIs as literals. This is a named
follow-up for its own milestone — `page.evaluate(fn,
obj)` is a common Puppeteer shape — NOT part of the
current queue (M87 next).

### §7.6 Verdict

**M86 DONE.** `document.createElementNS` is real,
spec-correct per the DOM Standard + WPT (with the one
documented validator over-strictness above), parsed
`<svg>` elements finally get the `SVGElement`
prototype, the M67 comment is corrected on the record,
and every suite the parent ran is green.
