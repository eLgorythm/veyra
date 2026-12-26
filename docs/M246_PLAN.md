# M246 Plan — Document/Element batch remainder + responseXML

Gassed by El 2026-12-26 15:08 WIB (recommendation accepted:
batch while Guin emulation research is verified). Gate READY,
Critical/High zero. Baseline M245 local 7e8961b, public
1f1306d, battery 2166/0, regressions effective 440/440,
known-fast 24.0 ms parent.

## Scope (audit M240 queue #5 + #6 remainder, + responseXML)

Already closed by M241-M243, do not redo: compatMode,
characterSet, contentType, origin, adoptNode, importNode.

Document remainder, honest values only:
- `domain` (getter; setter same-site registrable-domain rule
  or honest no-op documented), `lastModified` (real value or
  spec epoch form, never fabricated), `currentScript`
  (element during script execution, null otherwise),
  `designMode` on/off with editing behavior as far as the
  existing contenteditable model honestly supports,
  `dir` reflection.
- `implementation` DOMImplementation: `hasFeature` (true for
  XML/HTML per spec legacy), `createDocumentType`,
  `createDocument`, `createHTMLDocument` — documents inert
  like DOMParser output where spec says so.
- `fonts` FontFaceSet basic: `check()` honest for loaded/
  system faces as far as the font stack knows, `ready`
  promise, `status`, `size`, iteration over registered
  faces; no fake loading claims. If the font stack cannot
  answer check() honestly, record remainder, do not fake.
- fullscreenElement / pointerLockElement /
  pictureInPictureElement: null honest, exitFullscreen /
  exitPointerLock / exitPictureInPicture resolve honestly.
- `getElementsByName` live collection, `createEvent`
  (legacy interface names), `createNodeIterator`,
  `createAttribute` / `createAttributeNS`,
  `caretRangeFromPoint` (real hit test or null honest),
  `execCommand` + `queryCommandEnabled/Supported/State/Value`
  honest subset over existing selection/contenteditable
  (copy/cut/paste/selectAll/delete/bold etc. only where
  behavior is real; unsupported returns false, never fake
  true).
- `document.all` ONLY if spec legacy exotic behavior can be
  done honestly (typeof undefined quirk); otherwise leave
  absent and record — a plain object named all is worse
  than absent.

Element/Node remainder:
- `hasAttributes`, `hasChildNodes`.
- Attribute-node family: `getAttributeNode`,
  `setAttributeNode`, `removeAttributeNode`, NS variants
  `getAttributeNodeNS/setAttributeNodeNS`, `getAttributeNS`,
  `setAttributeNS`, `hasAttributeNS`, `removeAttributeNS`,
  `getElementsByTagNameNS` (live), `createElementNS`
  namespace correctness check, `lookupNamespaceURI`,
  `lookupPrefix`, `isDefaultNamespace`.
- `outerText` get/set (rendered-text semantics as far as
  layout honestly knows; setter replaces node with text
  nodes split on newlines per spec).
- `slot`, `part`, `popover` reflected props (part DOMTokenList
  real; popover show/hide/toggle only if behavior real,
  else reflection + honest remainder).
- `classList.supports()` honest, NamedNodeMap
  `item/setNamedItem/removeNamedItem` + NS variants.

responseXML: XHR `responseXML` wired to the M243 XML parser
for XML content types (document returned, parsererror doc on
failure per spec null rules — check spec: responseXML is null
on parse failure for XHR, unlike DOMParser), HTML content
type keeps HTML document behavior; `overrideMimeType`
honored for the responseXML decision. Record exact spec
behavior implemented.

## Rules

- Registry M242: new interfaces (DOMImplementation,
  FontFaceSet, NodeIterator if absent) go through the
  registry table, instanceof correct. Known-fast must stay
  under the 50 ms pin; report median.
- Honest values, absent over fake. Live collections live.
- Gate: 8-check script CDP + BiDi equivalent covering
  Document batch, Element/Node batch, NS family, outerText,
  execCommand honesty, responseXML XML + parse-failure,
  fonts check, old surface intact. Negctl M245 majority
  fail. M242/M243/M244/M245 gates stay green.
- Full suites sequential, drivers copied with every L=
  updated first: battery default/realtext/nodefault/stub/
  TND (104/47 canonical set), fuzz, M11, regressions, raw,
  Gate3, jscompat. Resume via exit markers only.
- Evaluation §1-6, §7 parent. README/ROADMAP/COMPATIBILITY
  only with measured claims. No commit/push/dashboard.
