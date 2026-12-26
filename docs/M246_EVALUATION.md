# M246 Evaluation — Document/Element batch remainder + responseXML

## 1. Scope delivered

Plan scope in full (audit M240 #5 + #6 remainder +
responseXML). `document.all` left absent per the plan's
honesty clause (see §6).

Document: `domain` (getter + registrable-suffix setter,
SecurityError otherwise; no origin relaxation),
`lastModified` (load instant, spec format), `currentScript`
(classic script element during execution incl. dynamic
scripts; null for modules/evaluate), `designMode` on/off,
`dir` reflection, `implementation` DOMImplementation
(`hasFeature` true, `createDocumentType`, `createDocument`,
`createHTMLDocument` inert), `fonts` FontFaceSet (below),
fullscreen/pointerLock/pictureInPicture elements null +
exit* resolve, `getElementsByName` live NodeList,
`createEvent` legacy names (unknown = NotSupportedError),
`createNodeIterator`, `createAttribute(NS)`,
`caretRangeFromPoint` (real hit test, collapsed at hit
element), `execCommand` + `queryCommand*` honest subset.

Element/Node: `hasAttributes`, `hasChildNodes`,
attribute-node family (get/set/remove + NS), NS attribute
family (get/set/has/removeAttributeNS), `getElementsByTagNameNS`
live (Document + Element), `lookupNamespaceURI` /
`lookupPrefix` / `isDefaultNamespace`, `outerText` get/set,
`slot`/`part` reflection (part real DOMTokenList), `popover`
reflection + show/hide/toggle with beforetoggle/toggle
events and spec InvalidStateError cases,
`DOMTokenList.supports()` (TypeError for class/part per
spec, rel registry answers).

Model change underneath: attributes are now
`veyra_dom::Attr { name, value, namespace }` instead of
`(name, value)` pairs — the NS family and the XML parser
store real namespace URIs; `Attr` wrappers expose real
`localName`/`prefix`/`namespaceURI`; NamedNodeMap NS
methods are real. Style hash feeding unchanged (name+value
only), M11 hashes unmoved.

New registry interfaces: DOMImplementation, FontFaceSet
(→ EventTarget), FontFace (constructible), NodeIterator —
all through the M242 table, instanceof correct.

responseXML: XML mime types parse with the M243 XML parser
(well-formedness failure = null, XHR spec — unlike
DOMParser's parsererror document); text/html parses as an
inert HTML document; `overrideMimeType` honored; identity
cached. The M241 HTML-parser deviation is closed.

## 2. Fonts honesty

`document.fonts.check()` answers from the real system font
stack (`veyra_paint::system_font_available`: fontdb query
under real-text, well-known paths otherwise; generic
families always resolve). @font-face faces from document
sheets are registered with status `unloaded` — the engine
does not fetch webfonts, so they never make check() true
and `load()` resolves empty. `ready` resolves with the
set, `status` is `loaded` (nothing pending), size/
iteration/add/delete/clear/has/forEach real over
registered + added faces.

## 3. execCommand honesty

Real: copy/cut (context clipboard store + origin),
paste/insertText/delete (selection in editable region or
designMode), selectAll, bold/italic/underline (wrap
selection in b/i/u). Everything else returns false;
`queryCommandSupported` true only for the nine;
`queryCommandEnabled` reflects selection/editable state;
`queryCommandState` from ancestor/subtree tags;
`queryCommandValue` "".

## 4. Gate

`playwright-m246-document-batch.mjs` (CDP) +
`puppeteer-m246-document-batch-bidi.mjs` (BiDi), 8 checks:
Document batch, Element/Node batch, NS family, outerText,
execCommand, responseXML (XML + failure + HTML + override),
fonts, old surface. **8/8 both.** Negctl M245
(`7f2c5661`): **1/8** (old surface only). M242/M243/M244/
M245 gates all exit 0 on the final binary. Known-fast
median **25.1 ms** (pin 50 unmoved).

## 5. Suites (sequential, drivers copied from M245, L= updated)

Battery default **2166/0**, realtext **2188/0**, nodefault
**2166/0**, stub **89/0**, TND **104/47** exit 101 with the
failed set identical to M245's. Fuzz 2000/0. M11 style +
geometry hashes ok. Regressions **440/442** as-run — both
failures are the modern-probe external timeouts (CDP +
BiDi, 900 s cap at wikipedia/badssl); no other failure.
Raw **17/17**, Gate3 **23/23**, jscompat **149+149+6**.
Binary shas stable pre/post battery: debug `3791e243…`,
release `f66fb093…`. No stale test pins were updated; no
test was weakened.

## 6. Honest remainders

- `document.all` absent: [[IsHTMLDDA]] exotic
  (typeof undefined, == null, falsy) cannot be done
  honestly on Boa; a plain object would be worse.
- No webfont fetch: @font-face faces stay `unloaded`,
  `FontFace.load()`/`loaded` resolve without loading,
  `fonts.load()` resolves empty.
- Popover: no light-dismiss, no top-layer stacking;
  toggle event fired synchronously (spec queues it).
- `caretRangeFromPoint`: collapsed at hit element start,
  no text-position mapping.
- `lastModified`: load instant (UTC), no HTTP
  Last-Modified tracking. `domain` setter records nothing
  (no origin relaxation).
- NodeIterator FILTER_REJECT does not prune descendants.
- execCommand: no undo/redo, no formatBlock/styleWithCSS;
  insertText offset is char-based.
- designMode editing rides the contenteditable model
  only (no beforeinput/input events — pre-existing).

## 7. Parent verdict

(Parent fills this in.)
DONE, parent-verified 2026-12-26. Parent recount matches:
battery 2166/2188/2166/89, TND 104/47 set identical to
M245, tree binary debug 3791e243. Parent re-ran both M246
gates: CDP 8/8, BiDi 8/8; negctl M245 1/8. Parent
first-use median 26.1 ms, ok:true, pin unmoved.
Regressions 440/442 as-run, both failures modern-probe
external timeouts; raw 17/17, Gate3 23/23, jscompat
149+149+6. document.all absent per plan clause accepted.
Remainders in §6 accepted. Emulation next pending Guin
research verification.
