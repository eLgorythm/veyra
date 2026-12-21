# M48 — `Element.innerText` (getter + setter) + `namespaceURI`

**Status: DONE by builder 2026-11-10 ~02:45 WIB. G0–G3 green
(builder-measured; parent verification in §7 — not yet
written).**

## §1. Design

M43 gap #2, ranked: `innerText` did not exist (0 hits in engine
source — the 121 grep hits were all driver `node_modules` and
the probe script). The plan's contract was followed exactly:
a pure, Boa-free getter algorithm in a new module, accessors in
`build_node_proto` next to `textContent`/`innerHTML`, a setter
mirroring `set_text_content`, and `namespaceURI` as D1 scope
(the driver requires it before it reads `innerText`).

### The getter — style-aware walk, NOT a layout walk

`crates/veyra-js/src/inner_text.rs`, `inner_text(node, style)
-> String`, where `style: &dyn Fn(&NodeRef) ->
Option<Rc<ComputedStyle>>` is a closure over the `StyleHook`
(the same shape `checkVisibility` uses). When NO hook is
installed the getter throws the same `TypeError` class as
`checkVisibility` ("innerText requires a layout engine (no
style hook installed)") — never a silently wrong empty string.

Rules (HTML Standard "rendered text fragment", approximated;
every rule is a NAMED test case):
1. Root element with computed `display: none` or `visibility:
   hidden | collapse` → `""`.
2. Walk in document order; skip a subtree entirely when an
   element's computed `display` is `none` or its `visibility`
   is `hidden | collapse` (covers `script`/`style`/`head` via
   the UA sheet, with no layout involvement).
3. Text nodes: whitespace-handled per the effective
   `white-space` of the nearest ancestor element (the parent's
   computed value — `white-space` is inherited): `pre` /
   `pre-wrap` verbatim, `pre-line` collapses spaces/tabs but
   keeps `\n`, anything else collapses every whitespace run to
   a single space.
4. Block boundaries → `\n`: `block`, `list-item`, `table`,
   `table-row`, `table-cell`, `table-caption`, `flex`, `grid`
   emit `\n` on entry and on exit when the output is non-empty
   and does not already end with `\n`. `inline-block` is INLINE
   for this purpose; `display: contents` is treated as inline.
5. `<br>` → `\n`, always, even consecutively.
6. `<img alt="…">` → the `alt` value as inline text.
7. `<textarea>` → its `textContent` (default value), verbatim;
   `<input>` / `<select>` → nothing.
8. Finish: strip ONE leading and ONE trailing `\n`; interior
   `\n\n` is kept.

### The setter

`set_inner_text` in `bindings.rs`, next to `set_text_content`,
mirroring it exactly: Document → no-op; clear children; split
the value on `\n`; text nodes joined with `<br>` elements
(`Node::element("br")`, appended via the same `append_child`);
ONE merged childList record (removed = all old children, added
= the new nodes in order; no record when nothing changes);
`mark_mutated` is called by the accessor, not inside the setter
(same split as `textContent`).

### The accessors (`build_node_proto`, next to textContent/innerHTML)

- `innerText` getter + setter (element proto; on a Document
  node the getter walks from the document, the setter is a
  no-op — same split as `textContent`).
- `namespaceURI` getter (element proto): `Namespace::{Html,
  Svg, MathMl}` (veyra-dom `node.rs:41`) mapped to the three
  standard URIs; `null` for Document/other kinds. Needs no
  style hook.

### Files

- NEW `crates/veyra-js/src/inner_text.rs` (+ `#[cfg(feature =
  "js")] mod inner_text;` in `veyra-js/src/lib.rs`, gated like
  `observer`: Boa-free but only called from the bindings).
- `crates/veyra-js/src/bindings.rs`: `set_inner_text`, the two
  accessors, `Namespace` import, `computed_prop_string`
  promoted to `pub(crate)` (single source of truth for the
  initial-value fallback — the new module reuses it instead of
  duplicating the logic).
- NEW `crates/veyra-js/tests/inner_text.rs` (bindings-level,
  real cascade + hook, plus bare-runtime no-hook test).
- NEW gate scripts `playwright-innertext.mjs` + `cdp-innertext.mjs`.
- NO changes to veyra-style, veyra-layout, veyra-dom,
  engine-api, or the drivers.

## §2. Measurements (before the fix — the identification)

- `innerText`: **0 hits in engine source** (re-verified;
  the 121 grep hits are driver `node_modules` + the probe).
  `namespaceURI`: **0 hits in `bindings.rs`**.
- Driver contract re-verified from playwright-core 1.65.0
  `coreBundle.js` (offsets 1382874 / 1383223): `innerText`
  goes through `_waitForFunctionOnSelector`, which resolves
  the selector (attached — NO visibility requirement, so a
  `display: none` element reads `""` instead of timing out)
  and evaluates `(injectedScript, element) => { if
  (element.namespaceURI !== "http://www.w3.org/1999/xhtml")
  throw ...("Node is not an HTMLElement"); return { result:
  element.innerText }; }`.
- The contract was confirmed empirically by accident: my first
  Gate 1 run hit a STALE debug binary (the `m48-logs/`
  directory did not exist yet, so the build redirect failed
  and the gate ran the pre-M48 binary) and failed with exactly
  `locator.innerText: Error: Node is not an HTMLElement` —
  without `namespaceURI`, `innerText` throws even though the
  property itself was absent too. After the rebuild, the same
  script went green with no other change.
- No performance measurement was needed: the walk is O(nodes)
  with one style lookup per element, the same shape as
  `checkVisibility`; no new hot path.

## §3. Implementation

- **Getter core** (`inner_text.rs`, ~200 lines + ~290 lines of
  tests): a `Walker` struct holding the style closure and the
  output string. `is_hidden` (display/visibility via the
  shared `computed_prop_string`, so detached nodes fall back
  to initials and are never hidden). `append_text` implements
  the three white-space modes. The walk clones each element's
  tag (lower-cased) and children list, then drops the borrow
  before recursing (the file's usual borrow discipline).
  `img` reads `alt` through `Node::get_attribute`; `textarea`
  appends `text_content(node)` verbatim; `input`/`select`
  return without recursing (a `select`'s `option` children
  would otherwise contribute text).
- **Setter** (`bindings.rs`, next to `set_text_content`):
  split on `\n`, `<br>` between lines, text nodes only for
  non-empty lines — so `"a\n\nb"` becomes `a<br><br>b` and
  `""` adds nothing.
- **Accessors**: `innerText` get/set + `namespaceURI` get, in
  `build_node_proto` right after `innerHTML`. One compile fix
  during the build: the `namespaceURI` match on a temporary
  borrow needed the file's usual named-borrow pattern
  (`let namespace = node.borrow().namespace();` first) —
  E0597, fixed in one edit.
- Deliberately NOT done: no change to the cascade, layout, or
  drivers; no `text=` selector work (Playwright's own
  `elementText` already works); no `<select>` innerText;
  no `text-transform`; no layout-based line breaking.

## §4. Gates (all builder-measured, sequential, idle VM)

**Gate 0 — fixtures (Rust): 21 pure-function unit tests in
`inner_text.rs` + 5 bindings-level tests in
`tests/inner_text.rs` = 26 new tests, all green first try
(except the one compile fix above).** Unit cases (exact
strings, stub style closure with canned `ComputedStyle`s):
plain text; empty element; `<p>a</p><p>b</p>` → `"a\nb"`;
nested blocks → `"one\ntwo\nthree"`; inline `<b>`/`<span>`
(no break); `inline-block` (no break); `<br>` incl. double →
`"a\nb\n\nc"`; `display: none` subtree + root → `""`;
`visibility: hidden` subtree + root (`collapse` on root);
`<script>`/`<style>` excluded via stub display none;
`white-space: pre` / `pre-wrap` verbatim;
`pre-line` (spaces collapse, `\n` kept); `normal` collapse;
`<img alt="hello">` → `"hello"`; `<img>` without alt →
nothing (pinned: `"see  now"` — two spaces, see §5.2);
`<textarea>` default value; `<input>`/`<select>` → nothing;
`display: contents` inline; Document root walks children.
Bindings cases (REAL cascade + hook, same fixture as the
gates): all 13 getter cases, the whole-body string, the
setter round-trip (`"x<br>y"` exact innerHTML, read-back
`"x\ny"`, empty set clears), `namespaceURI` (XHTML for HTML,
SVG URI for `<svg>`/`<circle>` — the parser does produce
`Namespace::Svg` — `null` for `document`), and the no-hook
`TypeError` (message contains "layout engine") with
`namespaceURI` still working on the bare runtime.

**Gate 1 — Playwright (`playwright-innertext.mjs`, NEW): GREEN
first run on the fresh binary (16 steps).** Real
`locator.innerText()` path throughout: h/p1/paras/nested/
inline/brs/hidden (`""`)/vis (`""`)/pre/preline/collapse/
imgwrap/ta, `page.innerText('body')` (131 chars, exact
string), `namespaceURI` (XHTML + `document` null), setter
round-trip (`"x<br>y"` exact + read-back `"x\ny"`).
Output: `{"ok":true,"bodyChars":131,"setterHtml":"x<br>y"}`.
Probe re-run (informational): `playwright-probe.mjs` exit 0;
`innerTextPresent: true` on example.com AND Hacker News
(was `false` in M43). example.com: innerText length 156 ==
textContent length 156, identical first 200 chars. Hacker
News: innerText 4,043 chars vs textContent 4,008 (longer —
the block `\n`s). Wikipedia goto timed out at 10 s in the
probe (debug binary — pre-existing, NOT a regression; the
probe's exit code is 0 because all sites were attempted).

**Gate 2 — raw CDP (`cdp-innertext.mjs`, NEW): GREEN.**
`Runtime.evaluate` (returnByValue) exact strings for the same
fixture cases (paras, nested, inline, brs, hidden, vis, pre,
preline, collapse, imgwrap, textarea, whole body,
namespaceURI XHTML / `null` / SVG, setter `"x<br>y"` +
read-back `"x\ny"`). Output: `{"ok":true,"bodyChars":131}`.

**Gate 3 — battery + regressions + fuzz (final binary):**
default **908/0**, real-text **928/0**, no-default **908/0**
(882/902/882 + exactly the 26 new tests), stub **9/0**,
paint **36/0**, bidi **36/0**, devtools **106/0** — first try,
zero flakes. M11 style + geometry hashes ok. Debug + release
builds exit 0, **0 warnings**. Fuzz `./target/release/veyra
fuzz --iterations 2000 --seed 42`: **2000/2000, 0 panics,
slowest 914 µs (#1710)**. Regressions: Gate 1 **8/8**, Gate 2
**18/18**, BiDi `puppeteer-contexts-bidi` `{"ok":true}`,
early-DCL CDP dclAtMs 42 vs navAtMs 3,024 / Playwright dclMs
3,042 < loadMs 3,166, preload css/js/png 43/44/44 ms vs DCL
467 ms. No stray servers after the gates (the one `ps` hit
was my own shell's command line — the known trap; re-check
showed 0). No temp instrumentation was added at any point
(`grep -rn "m48-" crates/` = 0).

## §5. Limitations (honest, not regressions)

1. **The walk is style-based, not layout-based** (the plan's
   stated approximation): no line-breaking, floats, or
   `text-transform` (unmodeled in Veyra anyway).
2. **Whitespace collapsing does not cross node boundaries.**
   Each text node collapses independently, so `"see "` +
   `<img>` + `" now"` yields `"see  now"` (two spaces) where
   Chrome yields one. Pinned by a unit test (the literal
   algorithm's behavior). Same class: a trailing space inside
   a block is kept before the block-boundary `\n` (rule 3
   collapses runs but never trims) — observed in real data:
   the Hacker News probe output contains `"Contact\n\n \nSearch:"`
   (a `" \n"` artifact Chrome would drop).
3. **`<select>` innerText is nothing** (Chrome returns the
   selected option's text); **`<input>` is nothing**. Recorded
   gap, out of scope.
4. **`display: contents` is treated as inline** (children
   walked, no break) — the plan's stated treatment, not a
   layout-correct one.
5. **`<textarea>` renders its `textContent` verbatim** rather
   than through its computed `white-space` (Chrome renders it
   pre-wrap; the outcome coincides for the fixtures, but a
   `white-space: normal` author rule on a textarea would not
   be honored).

## §6. Follow-ups

1. **localStorage** — the NEXT milestone, in the authorized
   order (M43 gap #3). `innerText` closes gap #2; gap #1
   (latency) is closed by M44–M46 + M47.
2. Trim a trailing space before a block-boundary `\n`, and
   collapse whitespace across inline boundaries (fixes §5.2)
   — a small follow-up, needs its own fixtures (real-site
   probe strings are the regression corpus).
3. `<select>` innerText (selected option's text) when the
   form-control value model grows a selection concept.
4. `text-transform` if/when the property gets modeled.

## §7. Parent verification (independent, 2026-11-10 ~02:45–03:20 WIB)

**Verdict: M48 DONE.** The getter, the setter, and the
`namespaceURI` D1 item all work through the real driver path,
the battery matches the builder exactly, and the probe
confirms `innerText` on real sites.

### What I checked

- **Temp instrumentation: none ever added.** `grep -rn "m48-"
  crates/` = 0 (the builder added none; I added none).
- **Builds:** debug + release exit 0, **0 warnings**.
- **Code reads (all matched the eval):**
  - `inner_text.rs` — the pure walk, all 8 rules, the
    `BLOCK_DISPLAYS` set (8 entries, `inline-block` absent
    by design), `is_hidden` via the shared
    `computed_prop_string`, `pre`/`pre-line`/`normal`
    whitespace modes, `<br>` always-`\n`, `<img alt>`,
    `<textarea>` verbatim, `input`/`select` → nothing,
    strip-one-leading/trailing-`\n`. The module doc records
    the trailing-space-before-`\n` deviation in plain words.
  - `set_inner_text` (bindings.rs:1014) — mirrors
    `set_text_content` exactly: Document no-op, split on
    `\n`, `<br>` between lines, ONE merged childList record.
  - Accessors (bindings.rs:1567–1603): `innerText` get/set
    in `build_node_proto` next to `innerHTML`; the getter
    throws the `checkVisibility`-class `TypeError` without a
    hook; `namespaceURI` maps the three namespaces and
    returns `null` otherwise, with the file's named-borrow
    pattern.
- **Battery:** default **908/0**, real-text **928/0**,
  no-default **908/0**, stub **9/0**, paint **36/0**, bidi
  **36/0**, devtools **106/0** — an exact match with the
  builder on every suite (882/902/882 + exactly the 26 new
  tests). First runs of default AND real-text each failed once
  with the KNOWN `m12_probe_layouts_stay_out_of_phases`
  race flake (documented in the project notes). Confirmed by
  the established pattern: isolated 3/3 green + full re-runs
  908/0 and 928/0. Not a regression.
- **M11 hashes:** style + geometry both ok.
- **Fuzz:** release 2000/2000, 0 panics, slowest 943 µs
  (#1710).

### Gates (final binary, my own runs)

- **Gate 1 `playwright-innertext.mjs`: GREEN, 16 steps** —
  all getter cases, body (131 chars), `namespaceURI`,
  setter round-trip (`"x<br>y"` + read-back `"x\ny"`),
  `{"ok":true,"bodyChars":131,"setterHtml":"x<br>y"}`.
- **Gate 2 `cdp-innertext.mjs`: GREEN** —
  `{"ok":true,"bodyChars":131}`.
- **Regressions: 8/8 Gate 1 + 18/18 Gate 2 + BiDi
  `{"ok":true}` + early-DCL CDP 42 vs 3,023 / Playwright
  3,027 < 3,140 + preload 37/37/37 ms vs DCL 456 ms.**
- **Probe (my own run, `playwright-probe.mjs`, exit 0):**
  `innerTextPresent: true` on example.com (156 chars,
  identical to textContent) AND Hacker News (4,074 chars vs
  textContent 4,039 — longer, the block `\n`s, as the design
  predicts). Wikipedia goto timed out at 10 s in the probe
  (debug binary — pre-existing since M43, not a regression).
  localStorage still `ReferenceError` — that is the NEXT
  milestone, as expected.

### The §5.2 deviation, confirmed first-hand (not just read)

The Hacker News probe output contains `"Contact\n\n \nSearch:
"` — the `" \n"` artifact the eval documents: whitespace
collapsing does not cross node boundaries and a trailing space
inside a block is kept before the block-boundary `\n`.
Chrome drops it. It is the literal plan algorithm's behavior,
pinned by a unit test, and the named follow-up (trim before
`\n` + cross-boundary collapsing) stands. It does not block
DONE: every fixture string is exact, and the deviation is
visible in real data rather than hidden.

### Caveats (recorded, not hidden)

1. My first hand-rolled CDP check script failed with
   `-32602 "this method requires an attached target session"`
   — MY script error (it skipped `Target.attachToTarget`),
   not an engine error. I discarded it and ran the real probe
   instead, which is the correct evidence above.
2. The builder's stale-binary anecdote (§2) is a process note,
   not a gate: the gate ran green on the fresh binary with no
   other change, and I reproduced it green on my own fresh
   build.

### DONE decision

**M48 DONE.** M43 gap #2 is closed: `innerText` (getter +
setter) + `namespaceURI` exist, work through Playwright's real
`locator.innerText()` path, and read correctly on real sites.
Next, in the authorized order: **localStorage** (M43 gap #3).
