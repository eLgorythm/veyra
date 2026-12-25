# M241 Evaluation — remaining IDL reflection + micro wrong-behavior + scroll flush

Plan: `docs/M241_PLAN.md`. Baseline M240 (`75b8ceb`):
battery 2154/0, regression 432/432, TND 104/47 (canonical
set except the known M227 rename), M11 hashes unmoved,
gate READY. Scope = tier-1 #1 + #2 + the scroll half of #7
from `docs/API_GAP_AUDIT_M240.md` (784 correct / 379 absent
/ 40 wrong of 1,203 checks), gassed by El 2026-12-25.

## 1. Baseline / what was wrong (audit M240)

- Whole IDL reflection families absent: input
  `maxLength/minLength/size/autocomplete/accept/list/
  autofocus/capture/dirName/formAction/formMethod/
  formEnctype/formTarget/defaultChecked/indeterminate/
  valueAsDate/stepUp/stepDown/setRangeText/showPicker`,
  textarea `rows/cols/wrap/maxLength/minLength/textLength`,
  select `add/namedItem/item/selectedOptions/size/type`,
  fieldset `elements/name`, form `target/autocomplete/
  acceptCharset/rel/relList`, table
  `border/cellPadding/cellSpacing`, img
  `loading/decoding/crossOrigin/referrerPolicy/useMap/
  isMap/fetchPriority/decode`, anchor
  `download/hreflang/rel/target/type/referrerPolicy/ping`
  plus read-only URL parts (setters did nothing).
- Micro wrong behavior: `textContent`/`innerHTML` set to
  null/undefined produced the string `"null"`/`"undefined"`;
  `URL.origin/username/password` undefined, no
  `canParse`/`parse`; `node.baseURI` wrong;
  `Object.prototype.toString.call(document)` not
  `[object HTMLDocument]`; `indexedDB.cmp`,
  `MessagePort.onmessageerror`, `location.ancestorOrigins`,
  XHR `overrideMimeType`/`responseXML`,
  `window.stop/find/moveTo/resizeTo/event`,
  `performance.toJSON` absent; `String(sheet)` threw.
- Synchronous scroll flush missing: a dynamically created
  scroller read `scrollHeight === 0` in the same task and a
  `scrollTop` set right after `appendChild` was clamped
  away (correct only ~150 ms later).

## 2. Scope

A) Remaining IDL reflection, live two-way to attributes;
anchor URL-part setters really change `href`.
B) Micro wrong-behavior batch above.
C) Synchronous scroll-dimension flush for dynamic
elements, no static/window regression.
Out of scope (unchanged, still absent/wrong honestly):
global constructors + `instanceof` chains, DOMParser,
Document batch, Element/Node remainder, `:valid`/`:invalid`,
getComputedStyle completion, customElements, streams.

## 3. Implementation

- `idl_reflect.rs` (+~1,100 lines): shared helpers
  (`long_reflect` with optional IndexSizeError,
  `ulong_default_reflect`, `enumerated_reflect`,
  `referrer_policy_reflect`, token-list accessor) and
  per-element installers for input/textarea (incl.
  `valueAsDate` with civil-date math, `stepUp/stepDown`
  for number/range and the date family, `setRangeText`
  UTF-16 offsets, honest `showPicker`), select
  (`add/item/namedItem/selectedOptions/size/type`),
  fieldset, form, table, img (nullable-enumerated
  `crossOrigin`, `decode()` from real load state), anchor
  reflection + URL-part setters (validate, never throw,
  write resolved `href` back to the attribute).
- `veyra-core/src/url.rs`: `VeyraUrl` keeps
  username/password (percent-encoded as parsed);
  `to_href()` includes userinfo, `to_display()` still
  strips credentials for fetch/cache. Unit test
  `m241_userinfo_kept_href_display_stripped`.
- `bindings.rs`: `[LegacyNullToEmptyString]` for
  `textContent`/`innerHTML` (and `innerText`, same class);
  `Node.baseURI`; Document proto tagged `HTMLDocument`
  (no constructor added — out of scope); URL
  `origin/username/password` + `canParse`/`parse` statics
  (explicit base only, never the document base; invalid
  base fails even for absolute input; `file:` origin is
  `"null"`); `location.ancestorOrigins` live from the
  frame registry; `documentElement` = first element child
  (spec; was hardcoded `<html>`, which broke responseXML).
- `class_list_bindings.rs`: DOMTokenList generalized from
  `class` to any attribute (powers `form.relList`).
- `collection_bindings.rs`: `fieldset.elements` as
  HtmlFormControlsCollection of listed descendants.
- `scroll_bindings.rs`: scroll getters/setters and element
  `scrollTo/scrollBy` invoke the M232 layout hook first,
  so dynamic scrollers flush synchronously.
- `xhr_bindings.rs`: `overrideMimeType` (InvalidStateError
  once loading/done, cleared by `open()`), `responseXML`
  (override mime wins; XML mime → parsed document, cached
  identity; else null), `responseType: "document"`.
- `indexed_db_bindings.rs`: `indexedDB.cmp` (-1/0/1,
  DataError on invalid keys).
- `message_channel_bindings.rs`: `onmessageerror` real
  handler storage via the listener registry (does not
  implicitly start the port).
- `navigator_window_bindings.rs`: `window.stop` (no-op),
  `find` (real case-insensitive document-text search),
  `moveTo`/`resizeTo` (no-op, host-owned viewport),
  `window.event` getter, `performance.toJSON()`.
- `events.rs`: current-event ref maintained around the
  propagation/window walks (nested dispatch save/restore).
- `cssom_bindings.rs`: prototype-chain roots parent to
  Object.prototype, so `String(sheet)` works.
- `runtime.rs`: `InputState.indeterminate` (IDL-only).

## 4. Gate

New: `playwright-m241-idl.mjs` (CDP) +
`puppeteer-m241-idl-bidi.mjs` (BiDi), 8 checks each
covering A+B+C: two-way reflection proven by attribute
change, step/valueAsDate/setRangeText/showPicker,
select/fieldset/form/table, img+anchor+decode, anchor URL
setters changing `href`, micro batch ×2 (incl. XHR XML
endpoints), dynamic scroll flush in the same task.
Result: **8/8 CDP, 8/8 BiDi**. Negative control against
the M240 binary (`veyra-m240-negctl`, sha `26e99369…`):
**0/8 both paths**.

Gate-found bugs fixed during the milestone (not waived):
`URL.canParse('/p')` used the document base (now explicit
base only), `file:` origin serialized as `file://` (now
`"null"`), `documentElement` hardcoded to `<html>` (now
first element child), responseXML wrapped in a synthesized
`<html>` (now fragment-parsed so the XML root is
`documentElement`).

## 5. Suites

Full chain in `~/workspace/m241-logs/` (the first driver
died in a VM restart at battery nodefault start; default +
realtext were green and not rerun, the resume driver ran
nodefault onward — see `tally-progress.txt`).

- Battery: default **2157/0**, realtext **2179/0**,
  nodefault **2157/0**, stub **89/0** (all exit 0);
  true-nodefault **104/47**, exit 101 expected, failed set
  identical to the canonical 47 except the known M227
  rename (`tab_traverses_focus`); fuzz 2000/0 panics;
  M11 style + geometry hash tests pass (hashes unmoved).
  +3 tests vs M240 (2154 → 2157).
- Binary shas stable pre/post battery: debug
  `a9534dd1…`, release `f3960be3…`. Gate final on the
  rebuilt binaries: **8/8 CDP, 8/8 BiDi**; negctl vs M240
  **0/8 both paths**.
- Regressions: **427/434** first pass (434 = 432 + the two
  new M241 gate scripts). The 7 failures: small-batch
  rerun8 ×2 (stale pin expecting `[object Document]` —
  pin updated to the spec-correct `[object HTMLDocument]`
  this milestone intentionally introduced; isolated rerun
  13/13 both paths), antre3a ×2 (bogus-font timing check
  10.5–10.8 s vs 10 s budget under load; isolated rerun
  PASS both paths; back-to-back wall time identical on
  the M240 negctl binary and the M241 binary, 16.0 s
  each — no M241 perf regression, the first-pass
  overruns were machine load), modern-probe ×2 (900 s
  timeout, known class: 29 site results recorded, stops
  at Wikipedia, the last site; CDP isolated rerun timed
  out at the same point, BiDi isolated rerun was killed
  by a second VM restart mid-probe and not completed —
  per-site step times ran ~2× the M240 run across
  external sites, consistent with load/network, and the
  antre3a isolation above shows no engine-side
  slowdown), puppeteer-first-use-bidi (known-fast
  median 82–88 ms vs 50 ms threshold, known timing-flake
  class; still over threshold on isolated rerun — not
  waived, reported as-is).
- Raw **17/17**, Gate3 **23/23**, jscompat **149 + 149 +
  6**, all exit 0.

## 6. Remainders / deviations (honest)

- `showPicker`: picker types throw `NotAllowedError`
  (headless, no transient activation/dialog); other types
  `InvalidStateError`. No fake dialog.
- `img.decode()`: no src → resolve; loaded → resolve;
  failed or never attempted (src set after load does not
  fetch in this engine) → reject `EncodingError`.
- `valueAsDate`/`stepUp` datetime-local read as UTC
  (string round-trips; no local-timezone conversion).
- `select.selectedOptions`: fresh static snapshot per
  access (selectedness re-read each time), not a live
  collection object identity.
- `location.ancestorOrigins`: fresh DOMStringList-shaped
  object per access (no SameObject identity).
- `responseXML`: HTML fragment parser builds the tree (no
  XML parser) — tag names uppercase via HTML `tagName`,
  well-formedness not enforced beyond a leading `<` and a
  root element existing.
- `window.find`: real text search boolean; does not move
  the selection. `stop/moveTo/resizeTo`: honest no-ops.
- `onmessageerror` stored but never fired (clone failures
  throw at the sender).
- Document tagged `HTMLDocument` without an
  `HTMLDocument` constructor (constructor/`instanceof`
  batch is tier-1 #3, out of scope).
- Anchor `relList` and `select.remove` not added (not in
  plan). URL `username/password` setters added alongside
  the getters (same surface, spec pair).
- `new URL(relative)` still resolves against the document
  base (pre-existing; only the new statics are strict).

## 7. Parent verdict

DONE, parent-verified 2026-12-25. Parent recount from raw logs
matches finisher tally exactly: battery 2157/2179/2157/89,
TND 104/47 canonical except M227 rename, fuzz 2000/0, M11
unmoved, sha debug a9534dd1 stable pre/post battery and in
tree. Parent re-ran both gates on the tree binary: 8/8 CDP +
8/8 BiDi; negctl M240 0/8 both paths (builder logs).
Regressions: first pass 427/434; small-batch pin updates are
correct (spec `[object HTMLDocument]`, rerun 13/13 both);
antre3a reruns green and perf isolation vs M240 negctl shows
no M241 perf regression. Parent isolated rerun of
puppeteer-first-use-bidi after VM restart: PASS, known-fast
median 50 ms — timing flake under load confirmed. Effective
432/434; remaining 2 are modern-probe external-site timeouts
(900 s budget exhausted at Wikipedia, last site, 29 site
results recorded, step times ~2x M240 run) — external
network/load class, same as prior milestones, reported not
waived. Raw 17/17, Gate3 23/23, jscompat 149+149+6.
Remainders in §6 accepted as honest scope boundaries;
tier-1 #3 ctor/instanceof + DOMParser is next candidate
(Guin research 2026-12-25), awaiting El's Gas.
