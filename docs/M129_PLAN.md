# M129 — A3: `page.content()` fails on both drivers (no `outerHTML`, no `XMLSerializer`) (2026-11-23)

## §0. Summary

Testing #2 finding A3 / Testing #3 finding N4: `page.content()`
fails on both drivers. Puppeteer (BiDi) throws an error named
`"Uncaught"` with an EMPTY message; Playwright (CDP) returns the
literal string `"undefined"`. Root cause, proven: the engine has
no `XMLSerializer` (zero occurrences in engine Rust) and no
`outerHTML` JS accessor (`document.documentElement.outerHTML`
is `undefined`) — while the serializer itself already exists
and works. Fix: bind `outerHTML` (getter-only this milestone),
implement `XMLSerializer` + `serializeToString(node)`, and add
`document.doctype` (same surface, cheap). This also closes 2
of the 8 JS-compat DEFERRED items (outerHTML, XMLSerializer).

## §1. Problem + evidence

- Puppeteer's `Frame.content()` (puppeteer-core 25.18.1,
  `lib/puppeteer/api/Frame.js:590-605`, read by the parent):
  iterates `document.childNodes`; for
  `document.documentElement` appends `.outerHTML`; for every
  other node appends `new XMLSerializer().serializeToString(node)`.
  With neither API present, the evaluate throws — and on the
  BiDi path the throw surfaces as error `"Uncaught"` with an
  EMPTY message.
- Playwright's `content()` reads `outerHTML` only and returns
  the literal string `"undefined"` (no throw — a silent wrong
  answer, worse in its own way).
- The BiDi empty message is BY DESIGN and is NOT part of this
  milestone: BiDi `exceptionDetails` carry no message
  (`dispatch.rs:1251-1273`, `let _ = &err.message;` — the
  comment explains the spec shape has nowhere honest for it).
  CDP preserves the message (`protocol.rs:382`). DO NOT "fix"
  the BiDi message here; the fix is making `content()` stop
  throwing.
- `XMLSerializer`: **0 occurrences** in engine Rust (parent
  grep). `outerHTML` / `outer_html`: **zero hits** in
  `bindings.rs` (parent grep). `document.doctype`: **zero
  hits** in `bindings.rs` (parent grep).

## §2. Design (as audited by the parent)

### §2.1 The serializer already exists — PROVEN from code

`crates/veyra-dom/src/serialize.rs` (`serialize_into`,
`:40-116`): handles `Document` (recurse children),
`DocumentType` (`<!DOCTYPE name` + `PUBLIC`/`SYSTEM`
ids), `Element` (attributes escaped, void elements,
raw-text elements `script|style|xmp|iframe|noembed|
noframes` serialized verbatim), `Text` (escaped),
`Comment` (`<!-- -->`). Depth capped at 512
(`MAX_SERIALIZE_DEPTH`). `pub fn outer_html(node)`
(:119) serializes a node including itself;
`pub fn inner_html(node)` (:126) serializes children
only. `Document::outer_html()` (`document.rs:81`);
engine `Engine::outer_html()` (`lib.rs:6846`).
`DocumentType` nodes EXIST (`node.rs:202`,
`Node::doctype`:271; tokenizer handles `<!doctype`
at `tokenizer.rs:148`).

### §2.2 The binding pattern to copy — `innerHTML` (PROVEN)

`bindings.rs:1914-1951`: getter is
`native_fn(ctx, "get innerHTML", 0, state, |this, ...| {
let node = this_node(this)?; Ok(js_str(&inner_html(&node)))
})`, installed with
`define_accessor(&proto, "innerHTML", Some(get), Some(set), ctx)?`.
The `outerHTML` getter is the same shape with
`outer_html(&node)` — **getter-only this milestone;
the setter is a follow-up** (it needs fragment parsing
+ child replacement, the `innerHTML` setter's
machinery at :1918-1949, and its own spec questions
about which nodes it applies to).
The builder must read the surrounding code to find
WHICH prototype `innerHTML` is defined on (Element
vs Node) and install `outerHTML` on the same one.

### §2.3 `XMLSerializer` — new global constructor

- Install a global `XMLSerializer` constructor (the
  builder must find where globals like `Document` are
  installed and follow that pattern).
- `new XMLSerializer().serializeToString(node)`:
  resolve the argument (a JS node wrapper) to a
  `NodeRef` the way `this_node` resolves `this`
  (the builder must find/extend the argument-node
  resolution — `serializeToString` takes a node as an
  ARGUMENT, not as `this`), then delegate to the
  existing `outer_html` serializer. It must handle
  DocumentType / Text / Comment / Element — all of
  which `serialize_into` already handles — and
  `Document` (serialize its children, same as the
  `Document` arm). Non-node arguments throw a
  `TypeError` (spec shape; the builder must confirm
  what error Veyra throws for a wrong-type argument
  elsewhere and match it — do NOT invent a new error
  convention).
- `serializeToString` returns a string. No other
  `XMLSerializer` method is in scope.

### §2.4 `document.doctype` — same surface, cheap

- Bind a `document.doctype` getter returning the
  document's `DocumentType` node (as a JS node wrapper)
  or `null` when absent. The builder must check
  whether DocumentType nodes are wrappable today
  (can JS hold one — e.g. via `document.childNodes`?)
  and whether the node-wrapping helper handles the
  `DocumentType` kind; if wrapping needs a small
  extension, that extension is in scope. If the
  document has no doctype, return `null` (spec).

### §2.5 Non-goals

- The `outerHTML` SETTER (follow-up).
- The BiDi empty-message shape (by design, §1).
- Any change to the M96 automation path.
- `XMLSerializer` on anything but the existing
  serializer (no new serialization semantics —
  whatever `outer_html` produces today is what
  `serializeToString` produces; if the output differs
  from a browser's for some input, that is a
  serializer follow-up, not this milestone).
- `document.write` / `document.open` (M129 gates use
  `page.setContent` / `page.goto` with a fixture, NOT
  `document.write`).

## §3. Implementation steps

1. Read the `innerHTML` definition site to find its
   prototype, and the global-constructor installation
   site for `XMLSerializer`.
2. `outerHTML` getter (same shape as `innerHTML`
   getter, §2.2) + `document.doctype` getter (§2.4).
3. `XMLSerializer` constructor + `serializeToString`
   (§2.3).
4. Gates (§4.1): two small driver scripts (BiDi + CDP,
   in the regressions globs), green on the fixed tree;
   negative control recorded. M96 gates must stay
   green (covered by the full regression run).
5. Engine test if the seam is trivial (e.g. an
   `outer_html` round-trip through the existing
   serializer tests, or a `run_scripts` test reading
   `outerHTML`/`XMLSerializer` output). The builder
   decides; if no trivial seam exists, the driver
   gates are the proof, recorded explicitly in the
   eval doc. Do NOT invent a new harness for this
   milestone.
6. Full verification battery (§4.2) on the final tree.
   **Never edit sources while the battery runs** (M121
   lesson).

## §4. Gates

### §4.1 Gate 1 — page.content(), permanent regressions (driver)

- `crates/veyra-bidi/tests/client/puppeteer-page-content-bidi.mjs`
  (in the `puppeteer-*.mjs` glob) and
  `crates/veyra-devtools/tests/client/playwright-page-content.mjs`
  (in the `playwright-*.mjs` glob). Local loopback
  fixture only (no live network): a page with a
  doctype (`<!DOCTYPE html>`), `<html>`, head with a
  `<title>`, body with text, a comment node, and
  nested elements with attributes (including one
  attribute needing escaping, e.g. `&` or `"`).
  Assert, on each driver —
  1. `page.content()` returns a string starting with
     `<!DOCTYPE html>` and containing the full
     serialized document (title text, body text, the
     comment `<!-- ... -->`, the escaped attribute).
  2. Direct JS: `document.documentElement.outerHTML`
     starts with `<html` and contains the body text;
     it is NOT `"undefined"`.
  3. Direct JS: `new XMLSerializer().serializeToString(document)`
     equals `page.content()` (same serializer, same
     output — the Puppeteer shape).
  4. Direct JS: `new XMLSerializer().serializeToString(document.body)`
     starts with `<body` and contains the body text.
  5. Direct JS: `new XMLSerializer().serializeToString(document.doctype)`
     is `<!DOCTYPE html>`; `document.doctype` is not
     `null` and its `nodeName` is `"html"`.
  6. Direct JS: `serializeToString` of a Text node
     returns the escaped text; of a Comment node
     returns `<!-- ... -->`.
  7. A page WITHOUT a doctype: `document.doctype`
     is `null`, and `page.content()` still returns
     the serialized document (no `<!DOCTYPE` prefix).
- Negative control: on the unmodified tree, checks
  1–6 FAIL (`page.content()` throws on BiDi /
  returns `"undefined"` on CDP; `outerHTML` is
  `undefined`; `XMLSerializer` is not defined);
  check 7's `page.content()` half fails the same way.
  Record the exact failure in the eval doc.

### §4.2 Gate 2 — full parent verification suite (parent runs these)

Builds debug + release exit 0 (warnings = the 3 pre-existing
only); battery default/realtext/nodefault/stub/TND/fuzz/M11;
regressions; raw; Gate 3; modern probes 11/11 both drivers;
old probe 3/3 as-run. **Battery tallies:** if the builder adds
engine tests, the tallies move by exactly that count × 3 phases
(same discipline as M122–M128) — report the exact numbers; if
the delta differs, stop and investigate. If no engine tests
are added, tallies must match M128 exactly
(1573/1593/1573/52, cross-check 4864/47). Regressions move
149 → **151** (the two new scripts: +1 bidi glob, +1 devtools
glob) — verify the count, do not wave it through.
**JS-compat cross-check:** expect 72 pass / 0 fail / **6
deferred** — outerHTML + XMLSerializer leave the DEFERRED
list (the remaining 6: classList, firstElementChild,
import.meta.resolve, import maps, cross-origin modules,
navigator.userAgent/platform). If the count differs, stop
and investigate — do not wave it through.

## §5. Risks

- **The serializer's output is the contract now.**
  Whatever `outer_html` produces becomes visible to
  every `page.content()` caller. If the gates find a
  serialization bug (e.g. an attribute not escaped, a
  void element closed), the builder must decide: fix
  the serializer (in scope if the fix is small and
  the battery's M11 hashes still pass — the hashes
  guard layout, not serialization, but a serializer
  change can move other tests) or record it as a
  follow-up with the gate asserting the CURRENT
  output. Do NOT silently weaken a gate assertion to
  pass.
- **Node wrapping for `document.doctype`.** If
  DocumentType nodes are not wrappable today, the
  wrapping extension is in scope — but it must not
  change how other node kinds wrap. Keep the diff
  minimal.
- **`serializeToString` argument resolution.** A
  non-node argument must throw `TypeError`, not
  panic and not return `undefined`. The builder must
  test the non-node case in the engine test or a gate
  check (add it to check 6's script if trivial).

## §6. Wrap-up numbers

Next free: ENGINE_DECISIONS **§136**, ARCHITECTURE **§3.132**.
Eval doc: `docs/PAGE_CONTENT_EVALUATION.md` (§§0–6 builder,
§7 parent, §8 logs). Builder logs `~/workspace/m129-logs/`;
parent logs `~/workspace/m129-logs-v/`. **Builder logs live in
`m129-logs/`, NEVER in `m129-logs-v/`.** Copy ALL drivers from
`~/workspace/m128-logs-v/` and update the hardcoded `L=` in
EVERY one FIRST, then diff all of them against the previous
milestone's. The `L=` line is `L=$HOME/workspace/m129-logs` —
read the `grep ^L=` output itself before running suites
(M119/M120/M121/M122 lesson).

## §7. [PARENT — to be written by the parent agent]

## §8. [LOGS — builder fills in paths + commands]
