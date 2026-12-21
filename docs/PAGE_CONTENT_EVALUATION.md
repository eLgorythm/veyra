# M129 — page.content() — Evaluation

**Milestone:** M129 — A3: `page.content()` fails on both drivers (no `outerHTML`, no `XMLSerializer`)
**Plan:** `docs/M129_PLAN.md`
**Status:** BUILDER DONE — all gates green, full battery + regressions + probes + jscompat green; awaiting parent verification (§7)
**Builder logs:** `~/workspace/m129-logs/` (drivers copied from `m128-logs-v/`, `L=` updated in all 4, diffs verified = only `L=`)

## §0. Summary

Testing #2 finding A3 / Testing #3 finding N4: `page.content()`
failed on both drivers — Puppeteer (BiDi) threw an error named
`"Uncaught"` with an EMPTY message, Playwright (CDP) returned the
literal string `"undefined"`. Root cause: the engine had no
`XMLSerializer` (zero occurrences in engine Rust) and no
`outerHTML` JS accessor, while the serializer itself already
existed and worked. This milestone binds `outerHTML`
(getter-only, on the Node prototype, same shape as `innerHTML`),
implements the global `XMLSerializer` constructor +
`serializeToString(node)` delegating to the existing
`outer_html` serializer, and adds `document.doctype`. No
serializer semantics changed — whatever `outer_html` produced
before is what `serializeToString` produces now. This also
closes 2 of the 8 JS-compat DEFERRED items (outerHTML,
XMLSerializer).

## §1. Problem and evidence

- Puppeteer's `Frame.content()` (puppeteer-core 25.18.1,
  `lib/puppeteer/api/Frame.js:590-605`): iterates
  `document.childNodes`; for `document.documentElement`
  appends `.outerHTML`; for every other node appends
  `new XMLSerializer().serializeToString(node)`.
- Playwright's `documentContent(includeShadow)`
  (playwright-core 1.65.0, `coreBundle.js`, read by the
  builder): `if (this.document.doctype) content = new
  XMLSerializer().serializeToString(this.document.doctype);`
  then `content + root.outerHTML`. So `page.content()` DOES
  include the doctype on the CDP path too — the plan's
  gate check 1 (starts with `<!DOCTYPE html>`) holds on
  both drivers.
- `XMLSerializer`: 0 occurrences in engine Rust;
  `outerHTML` / `outer_html`: zero hits in `bindings.rs`;
  `document.doctype`: zero hits in `bindings.rs` (all
  parent-verified in the plan audit).
- The BiDi empty message is BY DESIGN (BiDi
  `exceptionDetails` carry no message,
  `dispatch.rs:1251-1273`) and was NOT touched; the fix
  is making `content()` stop throwing.

## §2. Design

### §2.1 The serializer already existed (plan §2.1, confirmed)

`crates/veyra-dom/src/serialize.rs` (`serialize_into`,
`:40-116`): Document (recurse children), DocumentType
(`<!DOCTYPE name` + PUBLIC/SYSTEM ids), Element
(attributes escaped, void elements, raw-text elements
serialized verbatim), Text (escaped), Comment. Depth
capped at 512. `pub fn outer_html(node)` (:119)
serializes a node including itself; `pub fn inner_html(node)`
(:126) children only.

### §2.2 Which prototype — Node, not Element

`innerHTML` is defined in `build_node_proto`
(`bindings.rs:1413`, the `define_accessor` at :1951),
so `outerHTML` lands on the **Node prototype** — the
same proto `innerHTML` lives on. That means `outerHTML`
is readable on every node kind (Element, Text, Comment,
Document, DocumentType), exactly like `innerHTML` is
today; for a Document node `outer_html` serializes its
children (including the doctype), which is what makes
`serializeToString(document) === page.content()` true.
The spec puts `outerHTML` on Element only, but Veyra
already puts `innerHTML` on Node — following the local
pattern is the consistent choice, recorded here.

### §2.3 XMLSerializer — global constructor, URL pattern

- `build_xml_serializer_proto` (`bindings.rs`, next to
  `build_url_proto`): a plain object proto with one
  method, `serializeToString` (arity 1), resolving its
  argument with the existing `arg_node(args, 0)?` — a
  present non-node argument is a `TypeError`
  (`type_error("argument is not a DOM node")`, the same
  convention every DOM method uses) — then delegating
  to `outer_html`. The proto is stored in
  `__veyra_refs` under `__xml_serializer_proto`.
- `build_xml_serializer_constructor`: follows the `URL`
  constructor shape exactly (`make_native` +
  `FunctionObjectBuilder`, `.name("XMLSerializer")`,
  `.length(0)`, `.constructor(true)`). Instances are
  plain objects on the proto (no native data — the
  serializer is stateless). Like `URL` in Veyra, a
  plain call also returns an instance — Veyra does not
  distinguish constructed from plain calls here.
- Installed in `install_globals` next to `URL`:
  proto built alongside `url_proto`, stored in refs,
  constructor set on the global object.

### §2.4 document.doctype — no wrapping extension needed

`document.doctype` is a getter on the document proto
(`build_document_proto`, right after
`documentElement`): it scans the document root's
children for the first `NodeKind::DocumentType` and
returns `wrap_node(...)`, or `null` when absent. No
wrapping extension was needed: `prototype_for` maps
DocumentType nodes to `__node_proto` (whose `nodeName`
returns the doctype name and `nodeType` returns 10),
so a doctype node was already wrappable — it just had
no accessor reaching it.

## §3. Implementation

All in `crates/veyra-js/src/bindings.rs` except one engine test.

- Import `outer_html` alongside `inner_html` in the
  `veyra_dom::{...}` import (`bindings.rs:82`).
- `outerHTML` getter in `build_node_proto`, right
  after the `innerHTML` accessor: `this_node(this)?`
  → `js_str(&outer_html(&node))`, getter-only
  (`define_accessor(&proto, "outerHTML", Some(get), None, ctx)?`).
- `document.doctype` getter in `build_document_proto`,
  right after `documentElement`.
- `build_xml_serializer_proto` +
  `build_xml_serializer_constructor` + `install_globals`
  wiring (proto build, refs store, global set).
- One engine test, `run_scripts_outer_html_and_xml_serializer_round_trip`
  (`crates/veyra-js/src/executor.rs`, `#[cfg(feature = "js")]`,
  reusing the M128 executor harness: `doc(html)` +
  `BoaRuntime::new` + `run_scripts` + `rt.eval`):
  outerHTML starts with `<html` and contains the text
  + escaped attribute (`data-note="a&amp;b"`); `new
  XMLSerializer().serializeToString(document)` starts
  with `<!DOCTYPE html>` and contains the comment;
  `document.doctype.nodeName === "html"`;
  `serializeToString(document.doctype) === "<!DOCTYPE html>"`;
  non-node argument → `TypeError`. Executor 10/10
  (was 9/9 in M128).

## §4. Gates

`crates/veyra-bidi/tests/client/puppeteer-page-content-bidi.mjs` +
`crates/veyra-devtools/tests/client/playwright-page-content.mjs` (both in
the regressions globs), loopback fixture only, 7 checks each:
1. `page.content()` starts with `<!DOCTYPE html>` and contains
   the title text, body text, the comment, and the escaped
   attribute (`data-note="a&amp;b &quot;q&quot;"`);
2. `document.documentElement.outerHTML` starts with `<html`,
   contains the body text, is not `"undefined"`;
3. `serializeToString(document) === page.content()`;
4. `serializeToString(document.body)` starts with `<body`,
   contains the body text;
5. `serializeToString(document.doctype) === "<!DOCTYPE html>"`,
   `doctype` not null, `nodeName === "html"`, `nodeType === 10`;
6. `serializeToString` of a Text node (`"Hello "`) and a Comment
   node (`"<!-- a comment -->"`); non-node arguments (`42`,
   `null`) throw `TypeError`;
7. a page WITHOUT a doctype: `doctype` is `null`, `content()`
   still returns the serialized document (no `<!DOCTYPE` prefix).
**Results (own runs, debug binary): BiDi 7/7, CDP 7/7** (logs
`gate-bidi2.log`, `gate-cdp2.log` — the hardened scripts; see §5.2).
**Negative control (REQUIRED, both drivers):** with the three
install points disabled (the two `define_accessor` lines
commented out + the global renamed to
`__XMLSerializer_disabled`, 3 one-line seds; the fixed file
was backed up to `~/workspace/m129-logs/bindings-fixed.rs`
first), rebuilt debug, **0/7 both** — BiDi checks 1, 3–6 fail
with `threw: ""` (the empty-message "Uncaught" error — the
exact A3 symptom), check 2 fails (`outerHTML` undefined),
check 7 fails (`{"isNull":false,"content":"undefined"}` —
on the unmodified tree `document.doctype` is `undefined`,
not `null`); CDP check 1 fails with literal `"undefined"`,
check 2 fails, checks 3–6 fail with `ReferenceError:
XMLSerializer is not defined`, check 7 fails the same way
as BiDi. Logs `gate-bidi-negctl2.log`,
`gate-cdp-negctl2.log`. The fixed file was restored
(byte-identical, verified by `diff`), the debug binary
rebuilt, and the BiDi gate re-run: **7/7** again
(`gate-bidi-restore.log`).

## §5. Deviations

1. **The first gate scripts aborted on a throwing
   evaluate.** The original scripts called
   `page.content()` / `page.evaluate(...)` directly, so
   on the unmodified tree the BiDi run died at check 1
   (FATAL, 0 checks recorded) and the CDP run died at
   check 3 (`ReferenceError: XMLSerializer is not
   defined`, 2 checks recorded) — the failure modes
   were the exact A3 symptoms, but the record was
   incomplete. The scripts were hardened with
   `evalSafe` / `contentSafe` try/catch wrappers (a
   throwing call fails its check instead of aborting
   the script) and re-run: 7/7 both on the fixed tree,
   0/7 both on the unmodified tree with per-check
   details. The hardening changes no fixed-tree
   behavior (nothing throws there).
2. **No serializer change was needed.** The gates
   found no serialization bug: attributes escape,
   void elements, raw-text elements, comments, and
   the doctype all serialize as the fixture requires.
   The plan's §5 risk did not materialize.
3. **Engine test: the plan's "only if trivial"
   condition was met**, so one engine test exists
   (§3). Battery tallies therefore move +1 in each of
   the default / realtext / nodefault phases (expected
   1574/1594/1574/52, cross-check 4867/47).
4. **The jscompat scripts carried the stale DEFERRED
   list.** After the fix both jscompat runs reported
   71/1/8: the only failure was the `(C) ... absent
   (DEFERRED evidence)` check, which asserted all four
   probes `undefined` — now false for `outerHTML`
   (`string`) and `XMLSerializer` (`function`). The
   scripts were updated in both client dirs (the
   expected M129 step from the plan): the check became
   a positive M129 assertion (`classList:undefined,
   outerHTML:string,XMLSerializer:function,
   firstElementChild:undefined`) and the two
   `deferred('(C) outerHTML' / '(C) XMLSerializer')`
   lines were removed. Re-runs: **72/0/6 both paths,
   exit 0**. The fixture (`tests/jscompat-fixtures/
   dom-manipulation.html`) needed no change — it
   computes the probes from `typeof` live.
5. **`XMLSerializer` is NOT installed in worker
   scope.** Workers have their own globals
   (`worker_bindings.rs` installs `URL` / `Event` but
   no DOM); `XMLSerializer` follows the main-scope
   `install_globals` only. Follow-up, not Tier 1.

## §6. Follow-ups

- `outerHTML` SETTER (fragment parsing + child
  replacement, the `innerHTML` setter's machinery).
- `XMLSerializer` in worker scope.
- A real `ErrorEvent` constructor (M128 follow-up),
  timer / inline-handler `window.onerror` reporting
  (M128 follow-ups), M96 `exceptionDetails`
  line/column (0, 0) → `JsError.line` / `column`
  (M128 follow-up, proven live there).
- `location.hash` setter, `location.assign` /
  `replace` / `reload` — unrelated, carried from M125.

## §7. Parent verification

**Verdict: M129 DONE and verified. The parent re-ran everything
that matters from its own shell and read the builder's logs in
full; every number below is the parent's own, unless marked
"builder".**

### §7.1 Code read (parent)

- `outerHTML` getter (`bindings.rs:1952-1960`): `this_node(this)?`
  → `outer_html` → `js_str`, getter-only, on the Node proto
  right after `innerHTML` — exactly the plan's pattern. The
  Node-proto placement (not Element) is deliberate and
  recorded in eval §2.2: it follows the local `innerHTML`
  precedent, and it is what makes
  `serializeToString(document) === page.content()` true
  (a Document serializes its children, doctype included).
  The spec puts `outerHTML` on Element only — a
  spec-faithfulness note, not a defect: Veyra's `innerHTML`
  already lives on Node, and narrowing `outerHTML` to
  Element alone would be a separate, breaking change.
- `document.doctype` getter (`:3898-3915`): scans the root's
  children for the first `NodeKind::DocumentType`,
  `wrap_node(...)` or `null`. No wrapping extension was
  needed — verified: `prototype_for` maps DocumentType to
  `__node_proto` (its `nodeName` is the doctype name,
  `nodeType` 10).
- `XMLSerializer` (`:4366-4430`, install `:8241-8245`):
  proto with `serializeToString` (arity 1, `arg_node(args, 0)?`
  → `outer_html`), constructor on the URL pattern
  (`.name("XMLSerializer")`, `.length(0)`,
  `.constructor(true)`, plain call also returns an instance
  — same as `URL`); the proto is built at :7925 and stored
  in `__veyra_refs` at :8157, and the constructor resolves
  it from refs at :4403 — the parent traced the full chain,
  it is complete. Non-node argument → `TypeError("argument
  is not a DOM node")` via the shared `arg_node` convention.
- Engine test (`executor.rs:571`,
  `run_scripts_outer_html_and_xml_serializer_round_trip`):
  outerHTML starts with `<html` + escaped attribute,
  `serializeToString(document)` starts with
  `<!DOCTYPE html>` + comment, `doctype.nodeName === "html"`,
  `serializeToString(doctype) === "<!DOCTYPE html>"`,
  non-node → `TypeError`. Thorough; the plan's "only if
  trivial" condition was met.
- **Playwright claim verified from the vendored source
  (parent, not taken from the builder):** Playwright 1.65.0
  `documentContent` (`coreBundle.js`) is
  `if (this.document.doctype) content = new
  XMLSerializer().serializeToString(this.document.doctype);`
  then `content + root.outerHTML`. So the CDP path needs
  doctype + XMLSerializer + outerHTML just like the BiDi
  path — the plan audit only cited Puppeteer's `Frame.js`;
  the builder's §1 finding closes that gap. Both drivers'
  gate check 1 (starts with `<!DOCTYPE html>`) rests on
  this.

### §7.2 Gates (parent's own runs)

- BiDi `puppeteer-page-content-bidi.mjs`: **7/7**, exit 0
  (`gate-bidi.log`). CDP `playwright-page-content.mjs`:
  **7/7**, exit 0 (`gate-cdp.log`). All seven checks each,
  including the escaped-attribute check
  (`data-note="a&amp;b &quot;q&quot;"`) and the non-node
  `TypeError` check.
- Negative control (builder's logs, read in full by the
  parent): **0/7 both** (`gate-bidi-negctl2.log`,
  `gate-cdp-negctl2.log`) with the EXACT A3 symptoms —
  BiDi checks 1, 3–6 `threw: ""` (empty-message "Uncaught"),
  CDP check 1 literal `"undefined"`, checks 3–6
  `ReferenceError: XMLSerializer is not defined`, check 7
  `{"isNull":false,"content":"undefined"}` on both
  (on the unmodified tree `document.doctype` is `undefined`,
  not `null`). The fixed file was restored byte-identical
  (parent re-diffed `bindings-fixed.rs` against the tree:
  identical) and the BiDi gate re-run 7/7
  (`gate-bidi-restore.log`).
- Engine test: `cargo test -p veyra-js --lib executor`
  **10/10** (parent; the M128 lesson holds — there is no
  `--test executor` target).

### §7.3 Builds

Debug + release exit 0, 3 warnings each — all
"variable does not need to be mutable", identical to the
builder's `build-debug3.log` (parent re-ran the build
with a touched `bindings.rs` and compared the warning
list). Pre-existing.

### §7.4 Battery (parent, attempt 3 — attempts 1–2 were killed by VM restarts)

- Attempt 1: killed mid-default (~10:18). Attempt 2:
  default finished exit 0, killed mid-realtext (~10:28).
  Both partial runs discarded per the no-partial-tally
  rule; attempt 3 re-run from scratch. (The discarded
  attempt-2 default tally was 1574/0 — a reference-only
  cross-check that matches attempt 3.)
- Attempt 3, complete, exit 0: **default 1574/0**,
  **realtext 1593/1 as-run → 1594/0 effective**,
  **nodefault 1574/0**, **stub 52/0**, **TND 73/47**,
  **fuzz 2000/2000** (slowest 14,679 µs #0), **M11 ✓✓**,
  **cross-check 4867/47** = M128 + 3 (exactly 1 engine
  test × 3 phases).
- The one realtext failure is the KNOWN flake
  `microbenchmark_split_sane` (veyra-layout, timing
  attribution: components + probe pairs 2775.4 ns <
  half of full resolve 5988.2 ns). Isolated re-run by
  the parent with the same features: **4/4 pass**. Not
  a regression; effective realtext is 1594/0.
- TND failure NAMES are byte-identical to M128 (47/47;
  the only diffs are `finished in 0.0Xs` timings in the
  summary lines).

### §7.5 Regressions / raw / Gate 3 (parent)

- Regressions: **149/151 as-run → 151/151 effective**.
  The two as-run failures are both proven flakes:
  1. `playwright-wikipedia.mjs`: `page.goto: Timeout
     10000ms exceeded` — the known DEBUG-binary flake.
     Standing proof by the parent (release binary +
     30 s timeout, diff-verified copy, deleted after):
     **OK in 4,489 ms, bodyChars 146,808**.
  2. `puppeteer-worker-realms-bidi.mjs`: 4/6 failed
     (`workers-listed` count=0, `worker-created` 0 —
     `page.workers()` stayed empty through the 5 s poll
     AND no `workercreated` event fired) while
     `worker-error-pageerror` and `postmessage-roundtrip`
     PASSED on other pages in the SAME run — the worker
     machinery worked; the first page's realm
     registration was missed under the sequential-run
     load. Isolated re-run by the parent on the same
     tree: **6/6 PASS** (`gate-worker-realms-isolated.log`).
     First observation of this flake (it is NOT in the
     known-flake list); recorded here, not waved
     through. No causal path from M129's diff: M129
     touches `bindings.rs` accessors/constructors only
     (plus gate + jscompat scripts) — nothing in the
     worker/realm/BiDi-dispatch path — and the isolated
     re-run passes on the identical tree.
- Raw: **14/14**, exit 0. Gate 3: **23/23**, exit 0.

### §7.6 Probes + jscompat (parent)

- Modern probes **11/11 both drivers**
  (`probe-bidi.log`, `probe-cdp.log`). Old probe **3/3
  as-run** (wiki goto 9,215 ms, innerText 109,512,
  textContent 146,808 — live drift vs the builder's
  9,219 ms / 146,802, same shape as M128's +6).
- JS-compat **72/0/6 both paths, exit 0** — outerHTML +
  XMLSerializer left the DEFERRED list, as the plan
  required. Remaining 6: classList, firstElementChild,
  import.meta.resolve, import maps, cross-origin
  modules, navigator.userAgent/platform.

### §7.7 Deviations adjudicated

1. **Gate hardening (eval §5.1) — accepted.** The
   unhardened scripts aborted on a throwing evaluate
   (BiDi FATAL at check 1, CDP at check 3) — the
   failure modes were the exact A3 symptoms, but the
   record was incomplete. The `evalSafe`/`contentSafe`
   wrappers change no fixed-tree behavior (nothing
   throws there) and produced the complete 7/7 + 0/7
   record. The parent's own runs used the hardened
   scripts.
2. **No serializer change — accepted.** The gates found
   no serialization bug; the plan's §5 risk did not
   materialize.
3. **Engine test added — accepted** (plan's "only if
   trivial" condition met; tallies moved by exactly
   +1 × 3 phases).
4. **jscompat script update — accepted, and verified.**
   The stale 8-item DEFERRED list made both runs
   report 71/1/8; the check became a positive M129
   assertion (`classList:undefined, outerHTML:string,
   XMLSerializer:function, firstElementChild:undefined`)
   with the two deferred lines removed in both client
   dirs. The parent's own runs confirm 72/0/6 both.
5. **`XMLSerializer` not in worker scope — accepted
   as a follow-up** (workers have their own globals;
   no DOM there). It is NOT the cause of the
   worker-realms regression-run flake (§7.5): that
   failure is a missed realm registration, and the
   isolated re-run passes.

### §7.8 Follow-ups (carried)

- `outerHTML` SETTER (fragment parsing + child
  replacement, the `innerHTML` setter's machinery).
- `XMLSerializer` in worker scope.
- `outerHTML` on the Node prototype vs the spec's
  Element-only placement (§7.1) — a spec-faithfulness
  note; narrowing it is a separate, breaking change.
- The worker-realms listing flake (§7.5): first
  observed here; if it recurs, the 5 s poll / the
  realmCreated delivery under load deserves its own
  look — it is adjacent to M130's event-delivery
  territory (missed events on attach), but a different
  mechanism (subscribe-time backfill vs
  `Runtime.enable` replay).
- M128 follow-ups carried: real `ErrorEvent`
  constructor; timer/inline-handler `window.onerror`;
  M96 `exceptionDetails` line/column (0,0) →
  `JsError.line`/`column`; `location.hash` setter,
  `location.assign`/`replace`/`reload`.

## §8. Logs

- Builder logs: `~/workspace/m129-logs/` (builds, gates, battery, regressions,
  raw, gate3, probes, jscompat).
- Builds: debug + release exit 0, 3 pre-existing warnings each
  (`build-debug.log`, `build-release.log` — first build;
  `build-debug3.log`, `build-release2.log` — final build after
  the engine test was added).
- Gates: BiDi 7/7 (`gate-bidi.log`), CDP 7/7 (`gate-cdp.log`)
  — first (unhardened) scripts; hardened re-runs BiDi 7/7
  (`gate-bidi2.log`), CDP 7/7 (`gate-cdp2.log`); negative
  control 0/7 both (`gate-bidi-negctl2.log`,
  `gate-cdp-negctl2.log`); restore re-run BiDi 7/7
  (`gate-bidi-restore.log`).
- Engine test: `run_scripts_outer_html_and_xml_serializer_round_trip`
  passes, executor 10/10 (`test-executor.log`).
- **Final tallies (all own runs):** battery **1574/1594/1574/52**, TND 73/47
  (failure list byte-identical to M128), fuzz 2000/2000 (slowest
  13,214 µs #0), M11 ✓✓, cross-check **4867/47** = M128 + 3
  (1 engine test × 3 phases); regressions **151/151**, raw **14/14**,
  Gate 3 **23/23**; probes **11/11 both**, old probe **3/3 as-run**
  (Wikipedia goto 9,219 ms, innerText 109,512, textContent 146,802);
  jscompat **72/0/6 both paths, exit 0**. All as-run, no flakes.
- **Parent verification tallies (own runs, see §7):**
  battery attempt 3 **1574/1594/1574/52** (realtext 1593/1
  as-run → 1594/0 effective; `microbenchmark_split_sane`
  known flake, isolated 4/4), TND 73/47 (failure names
  identical to M128), fuzz 2000/2000 (slowest 14,679 µs #0),
  M11 ✓✓, cross-check **4867/47**; regressions **149/151
  as-run → 151/151 effective** (Wikipedia flake proven
  4,489 ms release + 30 s, 146,808 chars;
  worker-realms flake, isolated re-run 6/6); raw **14/14**;
  Gate 3 **23/23**; probes **11/11 both**; old probe **3/3
  as-run** (wiki goto 9,215 ms, innerText 109,512,
  textContent 146,808); jscompat **72/0/6 both, exit 0**.
  Parent logs: `~/workspace/m129-logs-v/` (battery attempt 3
  + isolated flake proofs + wiki proof + worker-realms
  isolated re-run; attempts 1–2 killed by VM restarts).
  Battery attempts: 1 killed mid-default (~10:18), 2
  default exit 0 then killed mid-realtext (~10:28) —
  both partial runs discarded, attempt 3 from scratch.
