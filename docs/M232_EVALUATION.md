# M232 Evaluation — sync layout flush + matchMedia + IDL batch

Source: `docs/API_GAP_AUDIT_M231.md` tier-1 #5 (layout tidak
flush sinkron) + #1 (`matchMedia` absen) + #2 (batch refleksi
IDL) + #4 (`offset*`/`clientTop`/`clientLeft`).

## What landed

- **Synchronous layout flush (forced reflow)**: `mark_mutated`
  bumps a shared mutation generation; the engine layout hook
  recomputes style + layout from the live DOM (M219 live-style
  precedent) and merges fresh geometry/scroll info before
  answering `getBoundingClientRect`/`getClientRects`/
  `clientWidth`/`clientHeight`/`offset*`/`scroll*` reads after
  a DOM mutation in the same script. The style hook cache key
  carries the generation too, so `getComputedStyle` restyles
  after class/style/attribute mutations, not only `<style>`
  edits. Main document only; frame realms keep the merged map.
- **`window.matchMedia` + `MediaQueryList`**: evaluated via
  `veyra_css::media_query_applies` against live viewport +
  emulated color-scheme/reduced-motion (now forwarded to
  runtimes). `matches`/`media`, `addEventListener`/
  `removeEventListener`, legacy `addListener`/`removeListener`,
  `onchange`, `dispatchEvent`; `change` fires on viewport /
  preference change with `matches`/`media`/target set.
  `MediaQueryList`/`MediaQueryListEvent` globals (abstract).
- **IDL reflection batch**: HTMLElement `hidden`, `inert`,
  `tabIndex` (focusable defaults), `lang`, `dir`,
  `contentEditable` (enumerated + SyntaxError), `spellcheck`,
  `translate`, `accessKey`, `draggable`, `nonce`,
  `autocapitalize`, `inputMode`, `enterKeyHint`; Element
  `role` + full `aria*` nullable reflection; input/textarea
  `disabled`, `required`, `readOnly`, `name`, `placeholder`,
  `min`, `max`, `step`, `pattern`, `valueAsNumber`, `form`;
  select `selectedIndex`, `length`, `name`, `disabled`,
  `required`, `form`; option `text`, `index`,
  `defaultSelected`, `disabled`; button `type` (enumerated,
  default submit), `form`, `disabled`, `name`, `value`; img
  `alt`, `width`, `height`; anchor `protocol`, `host`,
  `hostname`, `port`, `pathname`, `search`, `hash`, `origin`,
  `text`; details `open`; template `content` (cached
  DocumentFragment of cloned children) +
  `HTMLDetailsElement`/`HTMLTemplateElement` constructors.
- **`offsetWidth/Height/Top/Left/Parent`, `clientTop/Left`**:
  from the (flushing) layout hook + computed border widths /
  position for offsetParent selection.
- `getComputedStyle` camelCase surface widened (width/height/
  color/backgroundColor/font*/position/top/left/right/bottom/
  margin/overflow).

## Honest remainders

- Flush merge (not replace) preserves frame geometry; entries
  for removed main-document nodes linger until the next engine
  layout replaces the map wholesale.
- Flush layout uses no intrinsic image sizes (img boxes may
  differ from the engine pass until it runs).
- Frame-realm mutations do not flush (main document only,
  same boundary as the M219 style hook).
- `template.content` is a cached clone fragment; mutations do
  not write back into the template, and later template child
  changes are not reflected.
- Anchor URL part setters are read-only (getters only);
  `draggable` is boolean reflection, not the enumerated
  "true"/"false"/"auto" IDL; `hidden` is boolean, not the
  enumerated until-found form.
- `matchMedia` change dispatch is synchronous from the
  viewport setter (spec queues a task); listener-less lists
  are pruned from the registry (object stays live-readable).
- `valueAsDate` not included.

## Gate

`playwright-flush-matchmedia-idl.mjs` (CDP) +
`puppeteer-flush-matchmedia-idl-bidi.mjs` (BiDi), 8 checks
each; negative control = M231 binary.

## §7 Parent verdict

(parent fills)

## Builder numbers (logs ~/workspace/m232-logs/)

- Gate 8/8 CDP + 8/8 BiDi; negctl M231 0/8 both.
- Battery: default 2104/1 (m12 timing flake, green isolated
  rerun → effective 2105), realtext 2127/0, nodefault 2104/1
  (timings_recorded flake, green isolated), stub 89/0,
  TND 104/47 identity = canonical except known M227 rename,
  fuzz/M11 ok.
- Regressions 410/416 raw; 6 fails were PINs flipped by M232
  (document-forms empty-attr reflection now spec, legacy
  innerText/computed/offset/display, open-pins anchor.hash,
  template.content) — pins updated, all 6 green on rerun →
  effective 416/416. BiDi open-pins/template pins updated
  before their run and passed first time.
- Raw 17/17, Gate3 23/23, jscompat 149+149+6.
- debug c931a80a, release 3f17e9b4. Not committed.

## §7 Parent verdict (2026-12-23)
DONE parent-verified. Sha c931a80a; gate 8/8+8/8; battery 2105/0.
Builder negctl 0/8 regressions effective 416/416. Remainders: flush
main document only, template.content no write-back, anchor URL
setters absent, matchMedia change dispatch synchronous.
