# M233 Evaluation — Element methods batch + document.cookie

Source: audit M231 tier-1 #3 (Element methods) + #6
(`document.cookie`). Baseline M232: battery
2105/2127/2105, regressions 416/416, TND 104/47 with the
known M227 rename delta, M11 hashes unmoved.

## What was built

- `Element.toggleAttribute(name, force?)` with
  `InvalidCharacterError` on invalid names, Attributes
  mutation record, canvas/style side effects mirroring
  `setAttribute`; `getAttributeNames()`.
- `insertAdjacentHTML/Text/Element` (four positions,
  case-insensitive; invalid position is a `SyntaxError`
  DOMException; beforebegin/afterend without a parent is
  a no-op / `null` return for the Element form).
- ChildNode `before`/`after`/`replaceWith`
  (Node-or-string arguments, viable-sibling handling).
- ParentNode `replaceChildren` on Element / Document /
  DocumentFragment, validated before mutating.
- Node `compareDocumentPosition` (+ the six
  `DOCUMENT_POSITION_*` constants on constructor and
  prototype), `normalize` (adjacent text merge, empty
  text removal, recursive; text node normalizes its own
  run), `isEqualNode`, `isSameNode`.
- `document.cookie` backed by the browser context's
  cookie jar through a new host hook: getter returns
  non-HttpOnly matching cookies only (attributes never
  leak, empty string initially), setter accumulates via
  the same cookie-string parser as `Set-Cookie` with the
  `HttpOnly` attribute ignored; expiry/`max-age=0`
  deletes; script-set cookies are sent on fetch.
  Secure cookies now also match potentially trustworthy
  loopback hosts over http (Chrome parity).
- New unit tests: compare positions, node equality,
  attribute-name validation (`element_methods.rs`).
- Pins updated: `dom-mutation-pins` checks 1–2 now assert
  `replaceChildren`/`before`/`after` exist (M233).

## Gate

`playwright-element-methods-cookie.mjs` (CDP) +
`puppeteer-element-methods-cookie-bidi.mjs` (BiDi),
8 checks each: toggle/names, insertAdjacentHTML,
insertAdjacentElement/Text, before/after/replaceWith,
replaceChildren, compareDocumentPosition,
normalize/isEqual/isSame, document.cookie jar
(server `Set-Cookie` visible, `HttpOnly` hidden,
accumulate/overwrite/delete, sent on fetch).
**8/8 + 8/8; negative control vs M232 binary 0/8 both
paths.**

## Suites

Battery **2108/2130/2108** (+3 new unit tests), stub
**89/0**, TND **104/47** (identity = canonical except
the known M227 rename), fuzz 2000/0, M11 hashes
unmoved. Regressions raw **417/418**, effective
**418/418** (`playwright-element` img-late timing
flake, green on isolated rerun; both modern-probes
passed). Raw **17/17**, Gate3 **23/23**, jscompat
**149+149+6**, capability matrix 221/136 (document
count, unchanged). Binary sha debug `27121f8c`,
release `566d080f` (debug sha moved during the battery
feature cycle; default rebuild restored it exactly,
gate re-run 8/8 + 8/8 after). Logs
`~/workspace/m233-logs/`.

## Honest remainders

- ChildNode methods live on the node proto with a kind
  guard (no CharacterData proto in Veyra): they are
  visible-but-throwing on Document/DocumentFragment.
- `compareDocumentPosition` treats shadow trees as
  separate trees (cross-shadow = disconnected).
- `document.cookie`: a bare name without `=` is ignored
  (parser requires `name=value`); no cookie access on
  opaque origins beyond the empty string; bare runtime
  without the hook reads `""` and ignores writes.
- `normalize` records CharacterData/ChildList per run;
  live Range boundary adjustment on merge is not done
  (same class as the existing Range-mutation pin).

## §7 Parent verdict

(parent fills after independent verification)

## §7 Parent verdict (2026-12-23)
DONE parent-verified. Sha 27121f8c; gate 8/8+8/8; battery 2108/0.
Builder negctl 0/8 regressions effective 418/418.
