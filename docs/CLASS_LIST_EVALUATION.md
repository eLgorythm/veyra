# M132 — EVALUATION: `Element.classList` (Tier 1 DOMTokenList, live proxy)

**Milestone:** M132 — Testing #3 JS-compat DEFERRED `classList`
**Status:** BUILT (El 2026-11-23 17:44 WIB: "Gas semua" on the parent's "Lanjut apa" pick — build ALL six DEFERRED JS-compat items chain-style, order delegated; M132 is the FIRST: classList → firstElementChild → navigator.userAgent/platform → import.meta.resolve → import maps → cross-origin modules)
**Plan:** `docs/M132_PLAN.md`
**Wrap-up numbers:** ED **§139**, ARCH **§3.135**
**Builder logs:** `~/workspace/m132-logs/`, parent `~/workspace/m132-logs-v/`
**Baselines (parent-verified M131, final):** battery 1574/1594/1574/52, TND 73/47, fuzz 2000/2000, cross-check 4867/47; regressions 154; raw 16/16, Gate 3 23/23, probes 11/11 both, old probe 3/3 as-run; jscompat 72/0/6 both paths.

## §0. Summary

Testing #3 left `classList` DEFERRED — the engine had no `classList`
accessor at all (`typeof document.body.classList === "undefined"`).
M132 binds a LIVE, identity-stable `DOMTokenList`-like object as a
`JsProxy` with six traps, following the M95 `Element.style`
cached-proxy precedent (one proxy per element, cached in
`__veyra_refs`, shared proto); the `class` attribute is the source
of truth, read fresh on every call, and mutations write via
`set_attribute` + `mark_mutated` + a `MutationEvent::Attributes`
record like `setAttribute` does. Surface: `length`, `value`
(getter + setter), `item`, `contains`, `add`, `remove`, `toggle`
(incl. force), `replace`, indexed access, `@@iterator`,
`toString`. Tier 2 (`entries`/`keys`/`values`/`forEach`) stays
DEFERRED — not built, not gated.

Two new permanent driver gates, 16 checks each, both **16/16** on
the fixed tree, with the required live negative control (**0/16**
both — after the gate itself was corrected for two vacuous passes,
see §4.3). The mutation-serialization rule was proven from the
live DOM Standard before implementing (§2.1), and that proof
overturned TWO plan premises (§2.2). Battery tallies move exactly
by the test delta: **1588/1608/1588/52** (+14/phase in the three
js phases: 4 unit + 10 engine tests), TND 73/47, fuzz 2000/2000,
M11 ✓✓, cross-check **4909/47**. Regressions 154 → **156**
(both new gates pass inside the run; the single failure is the
known Wikipedia goto-timeout flake, proven — see §6). Raw 16/16,
Gate 3 23/23, probes 11/11 both, old probe 2/3 as-run (same
Wikipedia flake, twice; release-binary proof passes — see §6).
jscompat **72/0/5 both** — classList leaves DEFERRED; the pass
count stays 72 because the (C) probe check was ALREADY a pass in
M131 (it asserted absence, now asserts presence) — the brief's
"73/0/5" expectation was a miscount (§5.6). No capability-matrix
row exists for classList (grep: nothing) — none added.

## §1. Problem and evidence

Testing #3 (2026-11-22) recorded `classList` as DEFERRED with the
evidence "No symbol anywhere in `crates/veyra-js/src/`,
`veyra-dom`, `veyra-engine-api`; probe: `typeof
document.body.classList === \"undefined\"`". It was the first of
the six remaining DEFERRED items (classList, firstElementChild,
navigator.userAgent/platform, import.meta.resolve, import maps,
cross-origin modules). Real pages and test suites use `classList`
constantly (`add`/`remove`/`toggle`/`contains` are the standard
way to manipulate classes); without it, any script touching
`el.classList.add(...)` throws `TypeError: cannot convert 'null'
or 'undefined' to object` — which is exactly what the negative
control shows (14 of 16 checks throw that TypeError on the
unmodified tree, §4.3).

## §2. Design

### §2.1 The spec proof (live DOM Standard, before implementing)

Per the plan §2.3 requirement, the mutation-serialization rule
was proven from the live standard (crawled 2026-11-23 ~10:47 UTC)
before any code was written:

- **DOM §7.1 (DOMTokenList), update steps** (dom.spec.whatwg.org,
  lines 8664–8920): "if attribute is null AND the token set is
  empty, return; otherwise set attribute value to the ordered set
  serializer of the token set" — i.e. **a mutation RE-SERIALIZES
  the whole attribute**, normalizing whitespace (`"a b"` +
  `add('c')` → `"a b c"`, gate check 14 pins this).
- **Ordered-set serializer (DOM §1.2, line 70):** "concatenation
  of set using U+0020 SPACE" (single space join).
- **Serialize steps** (`value` getter, `toString`): the attribute
  value VERBATIM — no normalization on read.
- **`value` setter:** sets the attribute value raw.
- **Validation** (prose L8765–8817 + formal steps): empty token →
  `SyntaxError`, ASCII-whitespace token →
  `InvalidCharacterError` (the standard distinguishes them).
- **`contains` does NOT validate** (formal steps L8846–8850 are a
  bare existence check) → `contains('')` / `contains('a b')` are
  `false`, never a throw.
- **`add`/`remove` validate ALL args before mutating** (atomic).
- **`toggle`:** update steps only when the set actually changes.
- **`replace` formal steps** (raw spec HTML via curl): validate
  both tokens, old absent → `false`, else Infra replace + update
  steps + `true`.
- **Infra ordered-set replace** (infra.spec.whatwg.org L1750):
  "if set contains item or replacement, then replace the first
  instance of either with replacement and remove all other
  instances" → the new token ends up at
  min(index(old), index(new)) (gate check 5 pins the
  `replace('a','c')` on `"a x c"` → `"c x"` case).
- **`item(index)`:** index ≥ size → `null`; supported property
  indices 0..size−1.
- **`supports()`** throws `TypeError` when no supported tokens
  are defined (class has none) — NOT in Tier 1, skipped.

### §2.2 Two plan corrections (proven live, §2.1)

1. **Plan §2.3 says SyntaxError for both empty AND whitespace
   tokens — wrong.** The standard distinguishes: empty →
   `SyntaxError`, whitespace → `InvalidCharacterError`. Implemented
   spec-faithfully (`throw_named` accepts any name).
2. **Plan §2.3 + gate check 12 list `contains('')` /
   `contains('a b')` as throwing — wrong.** The `contains` steps
   have no validation → they return `false`. Gate check 12 asserts
   `false` for `contains`, and SyntaxError vs InvalidCharacterError
   by token kind for the throwing methods.

### §2.3 Design deviation: methods live on the per-element TARGET, not the shared proto

The plan §3.1 says "the proto carries" the members, but methods
CANNOT live on the shared proto: Boa 0.22.0 exposes no public
proxy-target accessor (verified in vendored source: `JsProxy` has
only builder methods, no `target()`; `JsObject` has no
`as_proxy`), so a shared-proto method cannot recover the node
from `this` (the proxy). Methods + accessors therefore live on
the per-element TARGET (the M95 style shape), closing over the
node. Consequences, all pinned by tests/gates:

- `a.classList.add === b.classList.add` is **false** (per-element
  closures), unlike Chrome. Same-object identity holds
  (`el.classList === el.classList`, gate check 11).
- The iterator re-reads the live token list on every `next()`
  (unlike the USP/FormData snapshot iterators).
- Unknown-property assignment creates an expando on the target
  (Chrome parity); canonical-index assignment is a silent no-op
  (style parity).
- Missing required argument → `TypeError` (style's `item()`
  precedent); `add()`/`remove()` with zero args are no-ops.
- `className` setter's missing `MutationEvent` record is a
  recorded follow-up — NOT fixed inside M132 (out of scope).

### §2.4 Tests — count discipline (battery delta named explicitly)

- **4 unit tests** in `class_list_bindings::tests` (tokenize /
  serialize / replace positions / error-kind names).
- **10 engine tests** in the new
  `crates/veyra-engine-api/tests/element_class_list.rs` (the M95
  `element_style.rs` shape: `Engine::new` + `load_html` +
  `evaluate_js` helpers; no new harness — the existing
  `run_scripts`-level harness allowed it directly).
- **Battery delta: +14 per js phase** (default, realtext,
  nodefault): 1574→1588, 1594→1608, 1574→1588. Stub stays 52,
  TND stays 73/47. Cross-check 4867+42 = **4909/47**.

### §2.5 Non-goals (all held)

Tier 2 (`entries`/`keys`/`values`/`forEach`) — DEFERRED, not
built. No M133+ work. No `className`-setter mutation-record
fix. No capability-matrix row (none exists). No
ENGINE_DECISIONS / ARCHITECTURE / ROADMAP / COMPATIBILITY /
MEMORY.md / GOAL.md edits (wrap-up's job).

## §3. Implementation

- **New module `crates/veyra-js/src/class_list_bindings.rs`
  (1,014 lines):** `ClassListTrapData` (HostState + NodeRef);
  `element_class_list` (:323, cache key
  `__class_list_{:p}`, proto `__element_class_list_proto`);
  six traps — `class_list_trap_get` (:668), `set` (:699),
  `delete` (:728), `own_keys` (:756),
  `get_own_property_descriptor` (:775), `has` (:825); per-element
  target members in `install_class_list_members` (:390); live
  iterator `make_class_list_iterator` (:871, proto
  `__class_list_iterator_proto`, `next()` returning
  `{value, done}`, `[Symbol.iterator]` returning `this`);
  pure helpers `tokens_of` (:154, split_ascii_whitespace +
  dedup first-seen), `serialize_tokens` (:170, join `" "`),
  `token_error_kind` (:179), `validate_token` (:190),
  `replace_in_ordered_set` (:210, Infra literal),
  `write_tokens` (:232, update steps), `write_attribute_raw`
  (:262, value setter). `length`/`value` are accessors on the
  target; `item`/`contains`/`add`/`remove`/`toggle`/`replace`/
  `toString`/`@@iterator` are target methods. Mutations go
  through `set_attribute` + `mark_mutated` + a
  `MutationEvent::Attributes` record (old value captured, record
  only when changed) exactly like `setAttribute`.
- **`crates/veyra-js/src/lib.rs:188`:** `#[cfg(feature = "js")]
  mod class_list_bindings;` after `style_bindings`.
- **`crates/veyra-js/src/bindings.rs:3576–3589`:** `classList`
  getter-only accessor on the Element prototype, right after the
  `style` accessor, calling
  `crate::class_list_bindings::element_class_list`.
- **Engine tests
  `crates/veyra-engine-api/tests/element_class_list.rs` (412
  lines, 10 tests):** present/length/value; add/remove/contains;
  toggle/replace (incl. the Infra min-position case);
  item/indexed; iteration/toString/value setter; liveness both
  directions; identity + independence; invalid tokens (error
  names + list unchanged + atomicity); serialization pin +
  non-elements.
- **jscompat scripts (both):** probe
  `classList:object,outerHTML:string,XMLSerializer:function,firstElementChild:undefined`;
  check renamed to "(C) outerHTML + XMLSerializer + classList
  present, firstElementChild still absent (M132)"; the
  `deferred('(C) classList', …)` entry dropped.
- **`docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md`:** table row
  (line 68) `classList` → yes/✓/✓/PASS (M132); DEFERRED-list
  row removed. (The doc is otherwise the 2026-11-22 audit
  snapshot — see §5.8.)

## §4. Gates

Two NEW permanent driver gates, 16 checks each per plan §4,
every evaluate racing a 10 s watchdog, loopback fixture only.
Both run against the **debug** binary (gate scripts do not
rebuild; `cargo build --offline` debug + release first, exit 0).

### §4.1 Gate 1 — BiDi `crates/veyra-bidi/tests/client/puppeteer-class-list-bidi.mjs`

**16/16, exit 0** (`m132-logs/gate-bidi.log`). Checks: 1 present
object/non-null; 2 length+value (`"a b c"` → 3); 3 add
(one+several+dup) + contains + remove (present+absent); 4 toggle
returns + force; 5 replace present (true + position kept) /
absent (false + unchanged) / Infra min-position; 6 item(0/1/2),
item(3)/item(-1) → null, [0]/[2], [3] → undefined (top-level
form — see §4.4); 7 for...of, spread, Array.from; 8 toString()
=== value, value setter; 9 liveness A (className/setAttribute/
removeAttribute → list); 10 liveness B (list →
className/getAttribute); 11 identity `===` twice across a
className write; 12 invalid tokens throw + list UNCHANGED
(SyntaxError vs InvalidCharacterError by kind, `contains`
false-never-throws, `add` atomicity); 13 add()/remove() zero
args no-op; 14 serialization pin (`"a b"` + add('c') →
`"a b c"`); 15 non-elements (text node, document →
undefined); 16 two elements independent.

### §4.2 Gate 2 — CDP `crates/veyra-devtools/tests/client/playwright-class-list.mjs`

**16/16, exit 0** (`m132-logs/gate-cdp.log`). Same 16 checks,
same fixture, Playwright over CDP.

### §4.3 Negative control (REQUIRED, run live on the unmodified tree)

Method: modified files backed up to
`m132-logs/negctl-backup/`; the `mod` decl + accessor reverted
and both new `.rs` files moved aside; debug rebuilt (grep:
0 `class_list` refs in lib.rs/bindings.rs); both gates run;
files restored and verified byte-identical (`diff` clean),
debug + release rebuilt, both gates re-run 16/16
(`m132-logs/gate-bidi.log`, `gate-cdp.log` — overwritten with
the post-restore runs).

- **First negctl run: 2/16 both** (`gate-bidi-negctl.log`,
  `gate-cdp-negctl.log` — overwritten by the second run; the
  2/16 tallies are recorded here). The two passes were VACUOUS:
  check 11 (`undefined === undefined` is true) and check 15
  (absence on non-elements is trivially true when NOTHING has
  `classList`). Per the M112 precedent the GATE was corrected,
  not the engine: both checks gained a `present` guard
  (`typeof el.classList === 'object'` on an element) that must
  hold for the check to pass.
- **Second negctl run (corrected gates): 0/16 both, exit 1**
  (`m132-logs/gate-bidi-negctl.log`, `gate-cdp-negctl.log`).
  The 14 other checks fail with `TypeError: cannot convert
  'null' or 'undefined' to object` — the exact absence
  signature. Check 1's detail pins it:
  `{"type":"undefined","isNull":false,"isUndef":true}`.

### §4.4 The BiDi `undefined`-in-object finding (gate corrected, engine untouched)

First fixed-tree BiDi run was 13/16, then 15/16 after a gate
state-reset fix (§4.5). The remaining failure was check 6's
`idx3` (`l[3]`): CDP returned `undefined`, BiDi returned
`null`. Proven by a scratch probe (deleted after use;
`dispatch.rs:918–924` + `json_to_remote_value` read): a
TOP-LEVEL `undefined` survives BiDi (`JsValue::Undefined` →
`{"type": "undefined"}`), and a top-level `classList[3]` reads
`undefined` correctly — **the engine is right**. But an
`undefined`-valued property INSIDE an object result becomes
JSON `null` in the M23 inline serializer (`serialize_object`
produces a JSON tree; serde_json has no `undefined`) and
`json_to_remote_value` maps JSON null → `{"type":"null"}`.
That is a generic, pre-existing BiDi serialization limitation
(`({x: undefined})` → `{x: null}` over BiDi, probe-verified),
NOT a classList defect. Per El's rules the engine was NOT
changed to pass the test: check 6 now asserts `l[3]` via a
separate TOP-LEVEL evaluate (`el.classList[3] === undefined`,
a boolean — serializes fine), identically in both gates.
Recorded as a follow-up (§7.8, parent's call): BiDi inline
serialization of `undefined` object properties.

### §4.5 Gate-state fix (first fixed-tree run 13/16 → 15/16 → 16/16)

The first BiDi run failed checks 6, 7, 13 — NOT engine bugs:
the checks shared page state and assumed `#a` was still
`"a b c"`, but check 5 had replaced it to `"c x"` and check 12
to `"x y"`; the returned values were exactly right for those
states. Fixed in the gates only: checks 6, 7, 8, 13 reset
`el.className = 'a b c'` first (both files). CDP then passed
16/16 on its first run with the fixed gates; BiDi 15/16 until
the §4.4 fix, then 16/16.

## §5. Deviations

1. **Plan §2.3 error-kind split — corrected (§2.2.1):** empty →
   `SyntaxError`, whitespace → `InvalidCharacterError`, proven
   from the live standard. The plan's single-kind claim was wrong.
2. **Plan §2.3 / gate check 12 `contains` throws — corrected
   (§2.2.2):** `contains` never validates, returns `false`.
   Proven from the live standard's formal steps.
3. **Plan §3.1 "the proto carries" the members — deviated
   (§2.3):** methods + accessors live on the per-element TARGET,
   because Boa 0.22.0 exposes no public proxy-target accessor.
   Consequence: `a.classList.add === b.classList.add` is false
   (unlike Chrome); same-object identity holds. Pinned by gate
   check 11 + the module header.
4. **Iterator is live, not a snapshot (§2.3):** `next()` re-reads
   the token list every time (unlike USP/FormData snapshot
   iterators). Pinned by design + gate check 7 (which iterates
   after mutations in the same page session only via fresh reads
   — no dedicated mid-iteration mutation check; parent may add
   one).
5. **Gate check 6 shape (§4.4):** `l[3]` asserted top-level,
   not nested, because of the pre-existing BiDi inline-serializer
   `undefined`→`null` limitation. Engine untouched.
6. **jscompat tally is 72/0/5, not the brief's 73/0/5:** the (C)
   probe check was ALREADY one of the 72 passes in M131 (it
   asserted `classList:undefined`; now it asserts
   `classList:object`). Removing the deferred entry drops the
   total 78 → 77. The brief double-counted the check as a new
   pass. Both paths agree at 72/0/5.
7. **Cross-check is 4909/47, not the brief's 4881/47:** the
   brief's arithmetic was off; 1588+1608+1588+52+73 = 4909
   (M131 4867 + 42 = 4909). Battery phases themselves are
   exactly as expected.
8. **Results doc inconsistency (pre-existing, NOT fixed —
   out of scope):** `JAVASCRIPT_COMPATIBILITY_RESULTS.md` rows
   for `outerHTML` / `XMLSerializer` (lines 69–70) still read
   "no … DEFERRED" even though M129 closed them and the
   jscompat scripts have asserted them present since M129. The
   doc is otherwise the 2026-11-22 audit snapshot (headline
   still 68/4/8, §J narrative still says "classList absent"
   at line 256). Only the ordered M132 edits were made (row 68
   + DEFERRED-list row). Whether to re-baseline the doc is the
   parent's call.
9. **Battery attempt 1 killed by a VM restart (SIGTERM ~14 min
   in, 3 min into realtext):** partial discarded, re-run from
   scratch (progress file removed first). The killed run's
   completed default phase already read 1588/0 — the re-run
   reproduced it exactly. Never tallied the partial.

## §6. Tallies (builder)

- **Builds:** debug + release `cargo build --offline`, exit 0,
  3 pre-existing warnings each (`bindings.rs:918,939`,
  `observer.rs:215` — `let mut shared` unused-mut; none in new
  code). Post-restore rebuild: same.
- **Unit tests:** `class_list_bindings::tests` 4/4.
- **Engine tests:** `element_class_list.rs` 10/10.
- **Gates (own runs, fixed tree):** BiDi **16/16**, CDP **16/16**,
  exit 0. Negative control (unmodified tree): **0/16 both**
  (first run 2/16 vacuous — §4.3; corrected gates). Post-restore
  re-run: **16/16 both**.
- **Battery (attempt 2, full re-run after VM restart):**
  **1588/1608/1588/52** clean as-run (all exits 0 except TND
  101 expected), TND **73/47**, fuzz **2000/2000** (slowest
  15,772 µs #0), M11 style ✓ + geometry ✓, cross-check
  **4909/47**. The +14 delta is pinned in the logs
  (`tests/element_class_list.rs` binary runs;
  `class_list_bindings::tests` 4/4 in each js phase).
- **Regressions: 155/156 as-run** (`regressions-out.log`:
  `REGRESSIONS: pass=155 fail=1 failed:
  playwright-wikipedia.mjs`). Both new gates **16/16 inside
  the run**. The single failure is the KNOWN Wikipedia
  goto-timeout flake (debug binary, `page.goto: Timeout
  10000ms exceeded`): proven with the standing procedure —
  diff-verified copy with 10_000→30_000 + release binary via
  `VEYRA_BIN` passes, exit 0, goto 5,342 ms, bodyChars 146,804
  (`wiki-proof.log`; scratch copy deleted). Effective
  **156/156**.
- **Raw: 16/16** (`raw-out.log`, exit 0).
- **Gate 3: 23/23** (`gate3-out.log`, exit 0).
- **Probes: 11/11 both** (`probe-bidi.log`: 11 ×
  `firstFailure: null`; `probe-cdp.log`: 11 ×
  `"firstFailure":null`; both exit 0).
- **Old probe: 2/3 as-run, twice** (`probe-old.log`,
  `probe-old-rerun.log`): example + Hacker News pass;
  Wikipedia goto hits the same known 10 s timeout on the
  debug binary in both runs (VM under sustained load from
  back-to-back suites; goto hovered ~4–14 s through
  M124–M131). Flake proven by the same release-binary proof
  as the regression failure (5,342 ms, bodyChars 146,804 —
  inside the known ~146,73x–146,808 band).
- **jscompat: 72/0/5 both, exit 0** (`jscompat-bidi.log`,
  `jscompat-cdp.log`). Deferred remaining, in order:
  firstElementChild (M133), import.meta.resolve (M135),
  import maps (M136), cross-origin modules (M137),
  navigator.userAgent/platform (M134).

## §7. Parent verification

(parent-verified 2026-11-23 ~19:48 WIB; own builds, gates, battery, regressions, raw, Gate 3, probes, jscompat, code reads, live-standard read.)

### §7.1 The two plan corrections are real — proven from the live DOM Standard by the parent

The parent read the live DOM Standard (dom.spec.whatwg.org, crawled 2026-11-23 12:09 UTC) §7.1 and confirms the builder's §2.1 citations verbatim:
- Validation: empty → `SyntaxError`, ASCII whitespace → `InvalidCharacterError` (`add` steps L8852–8865, `remove` L8867–8880, `toggle` L8882–8903, `replace` summary L8811–8817). **The plan §2.3 was wrong; the builder is right.**
- `contains` steps (L8846–8850) are a bare existence check — no validation, returns `false` for `''` / `'a b'`. **The plan's gate-check-12 throw expectation was wrong; the builder is right.**
- Update steps (L8722–8727): null attribute + empty set → return; else set the attribute to the ordered-set serializer. `write_tokens` implements exactly this (absent + empty → no-op, skip when unchanged). Ordered-set serializer §1.2 L70: concatenation using U+0020 SPACE. Serialize steps (L8729–8731): the attribute value verbatim. `value` getter/setter (L8915–8920): getter = serialize steps, setter = set attribute raw. All match the code read in §7.2.

### §7.2 Code read (parent)

- `tokens_of` (:154): `split_ascii_whitespace` + dedup first-seen — the DOM ordered set. `serialize_tokens` (:170): single-space join. `token_error_kind` (:179) / `validate_token` (:190): the §7.1 split. `replace_in_ordered_set` (:210): Infra literal (first instance of old-or-new replaced, others removed → min-position). `write_tokens` (:232): update steps + `mark_mutated` + `MutationEvent::Attributes` (name `"class"`, old value) skipped when unchanged. Accessor `bindings.rs:3576–3589`: Element proto only, getter-only, next to `style`.
- The `add`/`remove` atomicity (validate ALL args before mutating) follows the standard's two-loop steps; gate check 12 pins it.
- No engine change outside the classList surface: `lib.rs:188` is a `mod` decl only; `bindings.rs` adds one accessor. The `className` setter is untouched (its missing mutation record stays a recorded follow-up).

### §7.3 Deviation 3 (methods on the per-element target) — ACCEPTED, parent-verified at the source

The parent checked the vendored Boa 0.22.0 source (`boa_engine-0.22.0/src/object/builtins/jsproxy.rs`): `JsProxy` exposes only `builder`, `from_object`, `revoke` — no `target()` accessor; `JsProxyBuilder` is builder-only; `JsObject` has no public `as_proxy`. The builder's claim is correct: a shared-proto method cannot recover the node from `this` (the proxy), so methods + accessors must live on the per-element target closing over the node. Consequence, honestly recorded and pinned by gate check 11 + the module header: `a.classList.add === b.classList.add` is **false** (unlike Chrome); same-object identity (`el.classList === el.classList`) holds. Real pages essentially never compare methods across elements — accepted as a documented Chrome deviation, not a gate failure.

### §7.4 Negative control — read in full by the parent (0/16 both)

`m132-logs/gate-bidi-negctl.log` + `gate-cdp-negctl.log`, both `{"passed":0,"total":16}`. Checks 2–10, 12–14, 16 fail with the exact absence signature `TypeError: cannot convert 'null' or 'undefined' to object`; checks 11 and 15 fail ONLY on the `present` guard (`present:false`, `elementPresent:false`) — the corrected gate correctly fails them on the unmodified tree instead of passing vacuously. The first-run 2/16 tallies survive only in the eval doc (§4.3; the logs were overwritten by the second run) — the parent accepts the record, since the mechanism (vacuous `undefined === undefined`) is visible in the second run's failure details.

### §7.5 The BiDi `undefined`-in-object finding (§4.4) — mechanism confirmed at the code layer

Parent read `dispatch.rs`: `js_value_to_remote_value` (:918–924) maps top-level `JsValue::Undefined` → `{"type": "undefined"}` (so a top-level `classList[3]` reads `undefined` correctly), while `json_to_remote_value` (:966–984) maps `Value::Null` → `{"type": "null"}` — and the M23 inline serializer produces a serde_json tree in which `undefined` cannot exist, so an `undefined`-valued property inside an object result arrives as JSON `null`. The mechanism is real and pre-existing (generic, not classList-specific). The parent did NOT re-run the builder's scratch probe (deleted after use); the code read plus the gate's own behavior (check 6 passes top-level on both drivers, fails nested only on BiDi) is sufficient. Engine untouched, gate shape corrected — correct call under El's rules. Follow-up recorded in §7.8.

### §7.6 Parent tallies (own runs)

- **Builds:** debug + release `cargo build --offline`, exit 0, 3 pre-existing warnings each (`bindings.rs:918,939`, `observer.rs:215` — none in new code).
- **Unit tests:** `class_list_bindings::tests` **4/4**. **Engine tests:** `element_class_list.rs` **10/10**.
- **Gates (own runs):** BiDi **16/16**, CDP **16/16**, exit 0 (`m132-logs-v/gate-bidi.log`, `gate-cdp.log`).
- **Battery (own run, attempt 1, clean as-run):** **1588/1608/1588/52**, TND **73/47** (failed names byte-identical to M131 AND to the builder's run — diff clean), fuzz **2000/2000** (slowest 13,011 µs #0 — builder: 15,772 µs, same run shape), M11 style ✓ + geometry ✓, cross-check **4909/47**. The +14/phase delta is exactly the 4 unit + 10 engine tests; no other movement.
- **Regressions (own run):** **155/156 as-run** (`REGRESSIONS: pass=155 fail=1 failed: playwright-wikipedia.mjs`); both new gates **16/16 inside the run**. The single failure is the known Wikipedia goto-timeout flake (`page.goto: Timeout 10000ms exceeded`, identical in the builder's log). **Parent's own proof:** diff-verified copy (only the 10_000 → 30_000 timeout) + release binary via `VEYRA_BIN`, exit 0, goto **10,836 ms**, bodyChars **146,828** (`m132-logs-v/wiki-proof.log`; scratch copy deleted). Effective **156/156**.
- **Raw: 16/16** (`RAW: pass=16 fail=0`). **Gate 3: 23/23** (`GATE3: pass=23 fail=0`).
- **Probes (own runs):** **11/11 both** (BiDi `firstFailure: null` × 11, CDP `"firstFailure":null` × 11). **Old probe: 2/3 as-run** — example + Hacker News pass, Wikipedia hits the same known 10 s goto timeout (proven by the same release-binary proof above).
- **jscompat (own runs): 72/0/5 both**, exit 0. Deferred remaining, in order: firstElementChild (M133), import.meta.resolve (M135), import maps (M136), cross-origin modules (M137), navigator.userAgent/platform (M134).

### §7.7 Wrap-up decisions (parent)

1. **jscompat 72/0/5 is correct; the plan's "73/0/5" was a miscount** (§5.6 confirmed): the (C) check was already one of the 72 passes in M131 (asserting absence); flipping it to assert presence keeps the count at 72, and the deferred total drops 78 → 77.
2. **Cross-check 4909/47 is correct; the plan's "+delta" phrasing was ambiguous** (§5.7): +14/phase applies to THREE js phases, so +42 total (4867 + 42 = 4909). The builder resolved it correctly.
3. **Results-doc re-baseline (§5.8) — parent's call: fix the two stale rows now.** During verification the parent updated `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md`: table §C rows `outerHTML` / `XMLSerializer` → `yes | ✓ | ✓ | PASS (M129)`, and removed both rows from the DEFERRED list (the builder had already fixed the classList row the same way). The §J audit narrative ("classList absent", "outerHTML/XMLSerializer DEFERRED") is left as the historical 2026-11-22 audit record — same treatment the builder gave the classList narrative line. The doc's headline (68/4/8) remains the audit snapshot; a full re-baseline is still open (follow-up).
4. **No engine-test delta beyond the named +14** — battery tallies match the builder exactly in all five phases.

### §7.8 Follow-ups (carried, NOT in this milestone)

- **BiDi inline serialization of `undefined` object properties** (§4.4/§7.5): `({x: undefined})` → `{x: null}` over BiDi (M23 inline serializer + `json_to_remote_value`). Generic, pre-existing; needs its own look.
- **`className`-setter mutation record** (pre-existing): the setter writes + `mark_mutated` but records no `MutationEvent::Attributes`, unlike `setAttribute` and the new classList mutations.
- **Cross-element method identity** (§7.3): `a.classList.add === b.classList.add` is false (Boa has no proxy-target accessor). Documented Chrome deviation.
- **Iterator mid-iteration mutation**: the iterator re-reads live on every `next()`; no dedicated gate check mutates the list mid-iteration. A later milestone may add one; not gating M132.
- **Results-doc headline re-baseline**: the doc is a 2026-11-22 audit snapshot with three rows now updated in place; its headline (68/4/8) and §J narrative are stale. Decide at the next Testing re-run.

### §7.9 Chain status

M132 closes the FIRST of the six DEFERRED items. Next, same workflow, no choice opens: **M133 firstElementChild**.

## §8. Logs

- `~/workspace/m132-logs/` (builder):
  - `negctl-backup/` — `lib.rs`, `bindings.rs`,
    `class_list_bindings.rs`, `element_class_list.rs` as built
    (negative-control source + restore verification source;
    `.moved` suffixes are the same files moved aside during
    the negctl).
  - `gate-bidi.log` — BiDi gate 16/16 (fixed tree,
    post-restore re-run).
  - `gate-cdp.log` — CDP gate 16/16 (fixed tree, post-restore
    re-run).
  - `gate-bidi-negctl.log` — BiDi gate 0/16 (unmodified tree,
    corrected gates).
  - `gate-cdp-negctl.log` — CDP gate 0/16 (unmodified tree,
    corrected gates).
  - `battery-run.log`, `battery-default.log`,
    `battery-realtext.log`, `battery-nodefault.log`,
    `battery-stub.log`, `battery-true-nodefault.log`,
    `battery-m11-style.log`, `battery-m11-geometry.log`,
    `battery-progress.txt`, `fuzz.log` — battery attempt 2
    (full re-run; attempt 1 killed by VM restart ~14 min in,
    partial discarded).
  - `regressions-out.log` + `reg-*.log` — regressions 155/156
    as-run (Wikipedia flake; both new gates 16/16 inside).
  - `wiki-proof.log` — Wikipedia flake proof (release binary,
    30 s timeout: goto 5,342 ms, bodyChars 146,804).
  - `raw-out.log` + `raw-*.log` — raw 16/16.
  - `gate3-out.log` + `gate3-*.log` — Gate 3 23/23.
  - `probe-bidi.log`, `probe-cdp.log` — probes 11/11 both.
  - `probe-old.log`, `probe-old-rerun.log` — old probe 2/3
    as-run, twice (Wikipedia goto timeout).
  - `jscompat-bidi.log`, `jscompat-cdp.log` — jscompat 72/0/5
    both.
  - `run-battery.sh`, `run-regressions.sh`, `run-raw.sh`,
    `run-gate3.sh` — suite drivers copied from
    `m131-logs-v/`, `L=` updated in all four (diff = only
    the `L=` line). No driver content changes: the new gates
    enter regressions via the existing `puppeteer-*.mjs` /
    `playwright-*.mjs` globs (154 → 156); raw stays 16 (no
    new named raw runs); Gate 3 stays 23 (fixed list, M132
    gates not in it).
- Final tallies (builder, own runs): builds debug + release
  exit 0, 3 pre-existing warnings each; unit tests 4/4;
  engine tests 10/10; gates BiDi **16/16** + CDP **16/16**
  (negctl **0/16 both**; post-restore re-run 16/16 both);
  battery **1588/1608/1588/52** clean as-run, TND 73/47,
  fuzz 2000/2000 (slowest 15,772 µs #0), M11 ✓✓, cross-check
  **4909/47**; regressions **155/156 as-run → 156/156
  effective** (Wikipedia flake proven); raw **16/16**; Gate 3
  **23/23**; probes **11/11 both**; old probe **2/3 as-run**
  (Wikipedia flake proven, same proof); jscompat **72/0/5
  both, exit 0**.
- **Parent verification tallies (own runs, see §7):** builds debug + release exit 0, 3 pre-existing warnings each; unit tests 4/4; engine tests 10/10; gates BiDi **16/16** + CDP **16/16** (negctl read in full, **0/16 both**); battery **1588/1608/1588/52** clean as-run, TND 73/47 (names byte-identical to M131 + builder), fuzz 2000/2000 (slowest 13,011 µs #0), M11 ✓✓, cross-check **4909/47**; regressions **155/156 as-run → 156/156 effective** (Wikipedia flake, parent's own release-binary proof: goto 10,836 ms, bodyChars 146,828); raw **16/16**; Gate 3 **23/23**; probes **11/11 both**; old probe **2/3 as-run** (same Wikipedia flake); jscompat **72/0/5 both, exit 0**.
