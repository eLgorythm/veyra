# M158 — Live `HTMLCollection` / `NodeList` — Evaluation

Chain item 2 of 25. El ordered the whole gap list fixed after M156
(2026-12-01 00:47 WIB: "Perbaiki semua bug/gap tersebut dulu" +
"Setelah m156"), chain-style, no choice per milestone. M158 is the
second item: live collections. M157 made the staleness first
demoable from inside a page — `table.rows` held before
`insertRow()` stayed stale. The daily research 2026-12-01
prepared this milestone (note:
`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/research-2026-12-01-live-collections.md`).

## §0. Plan

`docs/M158_PLAN.md`. Baseline: M157 DONE & verified (gates 26/26
+ 25/25, battery 1790/1810/1790/66, regressions 187/187,
jscompat 80/0/0 both). CDP 91 methods / 16 domains, BiDi 39 arms
— M158 adds no protocol surface.

## §1. What shipped

New module `crates/veyra-js/src/collection_bindings.rs` (~1,050
lines incl. 11 unit tests) + wiring in `bindings.rs` + `lib.rs`
(zero engine changes outside `veyra-js` — the `returnByValue`
check needed no serializer touch):

- Global `NodeList` and `HTMLCollection` abstract constructors
  (`new` AND a plain call throw `TypeError("Illegal
  constructor")`, the `Node` shape, via
  `build_abstract_constructor`); `X.prototype` IS the proto
  object itself, stored in `__veyra_refs` as
  `__nodelist_proto` / `__htmlcollection_proto`.
- Live proxy objects (the M132 `classList` precedent — a
  `JsProxy` with the same six traps, trap data = `HostState`
  + root `NodeRef` + `CollectionFilter` + kind + an
  `iterable` flag; every trap / method re-runs the filter
  against the live tree at call time) for every §1.1 getter:
  `childNodes` → `NodeList`, `children` / `table.rows` /
  `tBodies` / `section.rows` / `row.cells` /
  `getElementsByTagName` / `getElementsByClassName` (Node +
  Document) → `HTMLCollection`, `.labels` → `NodeList`,
  `select.options` → live `HTMLCollection` Tier 1.
  `querySelectorAll` returns a `NodeList` with a `Static`
  filter — a frozen snapshot, correct per spec.
- `[SameObject]` caching per (node, accessor) in
  `__veyra_refs` (`__coll_<accessor>_<ptr>`) for the attribute
  getters; method calls return a fresh proxy per call
  (identity MAY, not MUST).
- `length` (getter-only accessor), `item(index)` (null when
  absent), indexed access, supported property indices,
  `namedItem(name)` on `HTMLCollection` (first element with
  that ID, else first with that `name`, tree order; also
  reachable as `coll[name]`), `NodeList` `@@iterator`
  (live re-read on every `next()`); `HTMLCollection` NOT
  iterable (`[...children]` throws `TypeError`) — **CORRECTED
  by the follow-up A (see §7.6): `HTMLCollection` IS
  iterable** (WebIDL §3.7.9 step 1 — an indexed property
  getter installs `@@iterator` with no `iterable<>`
  declaration); `entries` / `keys` / `values` / `forEach`
  are ABSENT on `HTMLCollection` and PRESENT on `NodeList`
  (the follow-up installed them on `NodeList` — they did
  not exist anywhere before it, §7.6 deviation 3);
  `Array.isArray(coll) === false`.
- `select.options` IS iterable (its Chrome type
  `HTMLOptionsCollection` is iterable, and Playwright's
  injected `selectOptions` needs indexable + `length` +
  iterable — the M66 comment). The Tier-1 cut is only the
  `length` setter / `add` / `remove` / `selectedIndex`
  extras, which stay Tier 2.
- The filters already existed as Rust helpers
  (`table_rows`, `section_rows`, `row_cells`, `labels_of`,
  `options_of`, `elements_by_classes`,
  `get_elements_by_tag_name`, element children); six of
  them went from private to `pub(crate)` in `bindings.rs`
  (one-word changes each) so the new module can use them.
  `wrap_node` keeps node identity (M29), so `rows[0] ===
  table.firstChild` comes free.
- Unchanged, as specified: `querySelectorAll` stays static
  (regression guard, check 11); MutationObserver records
  stay plain arrays; `elementsFromPoint` stays a fresh
  array.

Out of scope (unchanged): `document.forms` / `images` /
`links` / `scripts` / `anchors` / `embeds` / `plugins`
(new getters — separate follow-up); `HTMLOptionsCollection`
extras and `HTMLFormControlsCollection` (`form.elements`)
— Tier 2.

## §2. Audit (parent)

The plan §1 audit stands; the builder made no audit changes.
Two audit facts were confirmed in the code before writing
anything, both recorded here because they shaped the design:

- Boa 0.22.0's `JsProxy` exposes NO public target accessor
  (`boa_engine-0.22.0/src/object/builtins/jsproxy.rs`:
  only `builder`, `from_object`, `revoke` and the trap
  setters are public). So a shared-proto method cannot
  recover the root + filter from `this` — the methods MUST
  live on the per-collection target, the classList
  precedent. Consequence, inherited (plan §7):
  `a.rows.item === b.rows.item` is FALSE.
- `serialize_object_value` (`runtime.rs:2921`) only accepts
  arrays and plain objects (prototype must be
  `Object.prototype`); a collection proxy's prototype is the
  collection proto, so `returnByValue` on a collection
  yields no `value` — handle-only, no error, no crash.
  The gate pins exactly that (check 20); no serializer
  change was needed.

## §3. Verification

### §3.1 Unit tests (`veyra-js --lib`, module `collection_bindings`)

`cargo test -p veyra-js --lib collection_bindings`: **11/11**
(all new, plan §5, all passing — the pure layer:
filter evaluation, named-item ID-before-name order,
`coerce_item_index`, the per-(node, accessor) cache key,
static-filter freezing, tag/class/options/labels liveness).
`veyra-js --lib` total: **269/269** (258 + 11).

The JS-level surface (SameObject identity, iterability,
`instanceof`, `Object.keys` shape) is gate-pinned, not
unit-tested: there is no precedent in `veyra-js` for
hosting a Boa `Context` in a unit test (the classList
module tests pure helpers only, same shape).

### §3.2 Gates

Own runs on the restored cargo-build binary (`cmp` + sha
verified, §6):

- CDP `playwright-live-collections.mjs`: **20/20**
  (`m158-logs/gate-cdp.log`).
- BiDi `puppeteer-live-collections-bidi.mjs`: **19/19**
  (`m158-logs/gate-bidi.log`).

The BiDi script's FIXTURE + COLLECT are derived verbatim
from the CDP script by a one-off python derivation
(`/tmp/derive-bidi.py`, deleted after — the script itself
records the derivation in its header), so the two cannot
drift apart silently; only the harness (spawn/connect) and
the check list (no returnByValue) differ. Both gates ran
green on the first run, with no gate-script fix needed.

### §3.3 Negative control

Both gates against the preserved M157 parent binary
(`m157-logs-v/veyra-m157-debug`, sha `934d9147…` verified
pre-swap, `pgrep -x veyra` clean, M158 binary restored
cmp-identical after): **2/20 CDP, 1/19 BiDi**
(`m158-logs/negctl-cdp.log`, `negctl-bidi.log`) — NOT 0/N
as the plan expected. The two passes are explained, not
hidden (see §4.2); the other 18 checks fail for exactly
the right reasons (held references stale: `3,false,true`
on check 1, `3,true` on check 2; `HTMLCollection is not
defined` on check 6; `not a callable function` on checks
7/9/12/13; `Array.isArray` true on checks 5/11;
`no-throw` on the spread / for-of checks 10/18 — arrays
ARE iterable).

**Follow-up negctl (final binary): 4/20 CDP, 3/19 BiDi**
(parent, `m158-followup-logs-v/parent-negctl-cdp.log`,
`parent-negctl-bidi.log`; builder's failed sets
byte-identical). Passing: CDP {8, 10, 18, 20}, BiDi
{8, 10, 18}. Checks 10/18 pass on the M157 binary
vacuously — pre-M158 collections ARE plain JS arrays,
and arrays are iterable — the follow-up plan forgot the
M157 binary predates live collections (see §7.6
deviation 1). The other 16 checks fail for exactly the
right reasons, so the gate still discriminates.

### §3.4 Battery

`run-battery.sh --no-fail-fast`, parent follow-up run
(`m158-followup-logs-v/`, drivers copied from
`m158-followup-logs/`, `L=` updated, diff = only `L=`
lines; ALL DONE 21:29:56 WIB 2026-12-01, no interruptions):

- default: **1805/0**
- realtext: **1825/0**
- nodefault: **1805/0**
- stub: **66/0**
- true-nodefault: **103/47** (failed set byte-identical to
  M158's — see below)
- fuzz: **2000/2000**, 0 panics, slowest 854 µs (#775)
- m11-style ✓, m11-geometry ✓ (hash names only, per the M11
  guardrail).
- Cross-check: **5604** (1805 + 1825 + 1805 + 66 + 103)

The builder's follow-up battery
(`m158-followup-logs/`) reports the same tallies
(1805/1825/1805/66, TND 103/47, fuzz 2000/2000, slowest
2353 µs #833, M11 ✓✓) — its realtext phase was cut by a
VM restart ~13:26 UTC and only the remaining phases were
resumed (`run-battery-resume.sh`, the M157 precedent), not
restarted from zero. The pre-follow-up parent battery
(`m158-logs-v/`) was 1801/1821/1801/66, TND 103/47
identical set, fuzz 2000/2000, cross-check 5592; the +4
is the follow-up's 4 new unit tests (§7.6 deviation 6).

### §3.5 Regressions / raw / Gate 3

Parent follow-up run (`m158-followup-logs-v/`, drivers
copied from `m158-followup-logs/`, `L=` updated, diff =
only `L=` lines; binary sha `a3d799a7…` re-verified
before the run):

- Regressions: **189/189** — `REGRESSIONS: pass=189
  fail=0` (finished 23:09 WIB 2026-12-01; the 7 scripts
  that failed pre-follow-up — nested-tr, table-label-idl
  CDP + BiDi, table-mutation CDP + BiDi, get-properties —
  all pass now). Builder's run: same 189/189.
- Raw: **16/16** (`RAW: pass=16 fail=0`).
- Gate 3: **23/23** (`GATE3: pass=23 fail=0`).

### §3.6 Probes

From the parent regression logs (per-site, both grep forms;
zero non-null `firstFailure` in either modern log):

- Modern probe: **11/11** BiDi (wiki goto 8,887 ms) and
  **11/11** CDP (wiki goto 8,808 ms).
- Old probe: **3/3** (example, hackernews, wikipedia;
  wiki goto 8,506 ms).

### §3.7 jscompat

Parent follow-up run (`m158-followup-logs-v/`):

- BiDi `jscompat-bidi.mjs`: **80/0/0**
  (`{"ok":true,"passed":80,"failed":[],"deferred":[]}`).
- CDP `jscompat-cdp.mjs`: **80/0/0** (same shape).
- Cross-path `jscompat-both.mjs`: **6/6**.

### §3.8 `veyra-js --lib`

**273/273** (269 + 4 — the follow-up's JS-level tests,
`html_collection_is_iterable`,
`html_collection_iterator_is_live`,
`html_collection_has_no_value_iterator_methods`,
`node_list_has_value_iterator_methods`, all hosted on a
`BoaRuntime` harness; see §7.6 deviation 3 — this also
retires §3.1's "no precedent for hosting a Boa `Context`
in a unit test").

## §4. Deviations from the plan

### §4.1 `item()` with a missing argument throws TypeError (plan correction)

The plan §4 check 7 guessed "`item()` (missing arg) → 0
(WebIDL `unsigned long` default)". That guess is wrong:
`item(unsigned long index)` takes a REQUIRED argument,
and WebIDL throws `TypeError` for a missing required
argument — the same rule Chrome applies (`new URL()`,
`querySelector()` with no args) and the same rule the
classList `item()` already follows in this codebase.
`item(undefined)` — an explicitly provided `undefined` —
DOES convert to 0 (ToNumber(undefined) is NaN → 0), and
the gate pins both halves: `item()` → `TypeError`,
`item(undefined)` → the first node. The gate's expected
string for check 7 is therefore
`true,true,true,true,TypeError,true,true`, not the plan's
implied `…,0,…`.

### §4.2 Negctl is 2/20 + 1/19, not 0/N (explained, not hidden)

Two checks pass on the M157 binary by design — they pin
behavior SHARED with plain arrays, not the new mechanism:

- Check 8 (indexed access): `children[0] ===
  firstElementChild` and `children[99] === undefined`
  hold for a plain JS array exactly as for a collection.
  It is a positive behavior pin, not a discriminator.
- Check 20 (CDP returnByValue): on the old binary
  `document.body.children` is a plain array whose elements
  are DOM-node wrappers — and node wrappers fail the
  serializer walk too (`serialize_object_value` only
  accepts arrays and plain objects), so the walk returns
  `None` and the result is handle-only there as well
  (`result={"description":"Object","objectId":"40","type":"object"}`,
  no `value` field). The check pins the DOCUMENTED
  behavior (handle-only, no crash), which is the same on
  both binaries for different reasons; the Chrome-faithful
  indexed serialization stays a follow-up either way.

The other 18 checks all fail on the old binary for the
right reasons (§3.3).

### §4.3 `select.options` is iterable (documented extra)

The plan §2 lists `select.options` as "live
`HTMLCollection` Tier 1 (length / item / indexed access /
`namedItem`)" without mentioning iteration. The
implementation installs `@@iterator` on the options
collection anyway: Chrome's `HTMLOptionsCollection` IS
iterable, and Playwright's injected `selectOptions` needs
indexable + `length` + iterable (the M66 comment) — a
non-iterable options object would have regressed form
handling. Gate check 16 pins `[...sel1.options].length
=== 2`. The Tier-1 cut (no `length` setter / `add` /
`remove` / `selectedIndex`) is unchanged.

### §4.5 Two integration tests encoded array behavior (test correction, not an engine change)

The first full battery run (default phase) failed **2** tests
— `runtime_get_properties_array` and
`get_properties_enumerable_node_properties`, both in
`crates/veyra-devtools/tests/integration.rs` — with
1799 passed / 2 failed (total 1801 = 1790 + 11, so the new
tests were all in). Both call `Runtime.getProperties` on
`document.querySelectorAll('li')` and assert ARRAY behavior:
an own `length` (value 3, non-enumerable) and an inherited
`Array.prototype.map`. Since M158 the handle is a static
`NodeList`, and per live WebIDL text (fetched 2026-12-01)
a `NodeList` has NO own `length`: §3.9.1
`LegacyPlatformObjectGetOwnProperty` handles indices, then
named properties, then falls through to
`OrdinaryGetOwnProperty` — `length` lives on
`NodeList.prototype`, not the instance — and §3.9.6
`[[OwnPropertyKeys]]` lists indices, visible named names,
then real own keys, never `length`. (The 2011 WebKit
`hasOwnProperty("length") === true` quirk in the mailing
lists predates the standardized legacy-platform-object
rules.) The proxy was already spec-correct — gate check 19
pins `getOwnPropertyDescriptor(coll, 'length') ===
undefined` and passes — so the fix is in the TESTS, the
M112/M127 precedent (correct the gate when the gate is
wrong):

- `runtime_get_properties_array` → renamed
  `runtime_get_properties_nodelist`; index assertions kept
  verbatim (the M27/M31 baseline Playwright's `page.$$`
  needs); the `length` value + non-enumerable assertions
  replaced by an absence pin (`by_name("length").is_none()`).
- `get_properties_enumerable_node_properties`: index-0
  node + enumerable kept; the `length` and `map`
  assertions replaced by one inherited-member assertion
  (`hasOwnProperty`, `Object.prototype`, non-enumerable).
  `length` is deliberately NOT asserted in this test at
  all: in Chrome it lives on `NodeList.prototype` and would
  appear via the `ownProperties: false` chain walk, but
  Veyra installs `length` / `item` on the per-collection
  target, not the proto — see §5.

The battery was killed mid-realtext (a run on test files
with a known real failure produces no usable numbers) and
restarted from zero after the fix; the pre-fix default log
is preserved as `battery-default-PREFIX.log`
(1799 passed / 2 failed, the two named tests). Isolated
re-run of the `get_properties` filter after the fix:
**8/8** (both corrected tests + 6 neighbors).

### §4.6 No gate-script fix needed

Unlike M157 §4.1, the gates ran green on the first run
and the negctl printed cleanly — every evaluate was total
from the start (the M157 lesson applied, not re-learned).

## §5. Follow-ups

- Collection-prototype members are invisible to the
  `Runtime.getProperties` chain walk: `length` / `item` /
  `namedItem` / `@@iterator` live on the per-collection
  TARGET (Boa 0.22.0 exposes no proxy-target accessor, so
  proto methods cannot recover root + filter from `this`),
  while `nodelist_proto` / `htmlcollection_proto` are
  empty plain objects — so with `ownProperties: false` the
  walk yields indices + `Object.prototype` members only,
  where Chrome yields `NodeList.prototype` / 
  `HTMLCollection.prototype` members too (`length`,
  `item`, …). Fixing it means installing the members on
  the protos with a way to recover the trap data — a
  redesign of the binding, not a patch; the empty-proto
  shape is NOT pinned by any test (see §4.5).
- Named properties are absent from `ownKeys`: per WebIDL
  §3.9.6 step 2, visible supported named names belong in
  `[[OwnPropertyKeys]]` (so `Object.getOwnPropertyNames`
  on an `HTMLCollection` should list them); Veyra's trap
  returns indices only. `Object.keys` is unaffected
  (named props are non-enumerable either way).
- `document.forms` / `images` / `links` / `scripts` /
  `anchors` / `embeds` / `plugins`: new getters, not
  liveness — separate follow-up, needs El's decision as
  new surface (plan §2).
- `HTMLOptionsCollection` extras (`options.length`
  setter, `add` / `remove`, `selectedIndex`) and
  `HTMLFormControlsCollection` (`form.elements`) — Tier 2.
- Chrome-faithful indexed `returnByValue` serialization
  of collections (check 20 pins handle-only today).
- `Symbol.toStringTag` (`"HTMLCollection"` /
  `"NodeList"` on `Object.prototype.toString`) — not
  added; the classList precedent skips it too.
- Per-collection target methods (`a.rows.item ===
  b.rows.item` is FALSE) — the M132 deviation, inherited
  because Boa 0.22.0 exposes no proxy-target accessor
  (§2). Dies if a future Boa upgrade exposes one.

## §6. Binaries

- Debug: `veyra-m158-debug`,
  `98297a69f0d2caeddb3c183a0ff2a8c02abdaa824537f4a0912eabfeed7342f5`
- Release: `veyra-m158-release`,
  `f84e132a062bd5b4ef401b1e1e94a3d61b578dd8a8f5e6ca49cad1ead2693f03`

Both preserved in `~/workspace/m158-logs/`. Own `cargo build
--offline` (debug + release) produced these shas; the
debug binary in `target/debug/veyra` was restored from the
preserved copy (`cmp` + sha) after every `cargo test` run
before gate suites. The M157 parent binary used for the
negctl is `~/workspace/m157-logs-v/veyra-m157-debug`
(`934d9147…`).

**Follow-up binary (the shipping binary):**

- Debug: `veyra-m158-debug`,
  `a3d799a7059393c0293bcb1718b3f41c79f3df712548c007982a536d6facf3e9`
- Release: `veyra-m158-release`,
  `ea035f4cb06529fe44abf35b7672f79e7783d8ae767c2d097a9c77c97bc9eb58`

Both preserved in `~/workspace/m158-followup-logs/` (builder)
and `~/workspace/m158-followup-logs-v/` (parent — debug
preserved as `veyra-m158-debug-preserved`, release copied
from the builder's). Parent `cargo build --offline` (debug
25.72 s + release 2 m 27 s) reproduced both shas exactly.
The M159 negctl baseline is this binary.

## §7. Parent verdict

**PASS.** M158 is DONE. Live `HTMLCollection` / `NodeList`
ship on the follow-up binary (`a3d799a7…` / `ea035f4c…`),
parent-verified end to end: own builds reproduce the
builder's shas exactly; own gates 20/20 CDP + 19/19 BiDi;
own negctl 4/20 + 3/19 with the passing sets explained
below; own battery 1805/1825/1805/66, TND 103/47
(byte-identical failed set), fuzz 2000/2000, M11 ✓✓,
cross-check 5604; regressions 189/189; raw 16/16; Gate 3
23/23; probes modern 11/11 both + old 3/3; jscompat
80/0/0 both + 6/6; `veyra-js --lib` 273/273.

### §7.1 Original deviations — all accepted

- §4.1 `item()` missing-arg `TypeError`: WebIDL required
  argument — spec-correct, and the gate pins both halves
  (`item()` throws, `item(undefined)` → 0).
- §4.2 Negctl 2/20 + 1/19: checks 8 and 20 pin behavior
  shared with plain arrays, not the new mechanism.
- §4.3 `select.options` iterable: Chrome's
  `HTMLOptionsCollection` is iterable; Playwright's
  `selectOptions` needs it.
- §4.5 Two integration tests corrected: the gate was
  wrong (a `NodeList` has no own `length` per live WebIDL
  §3.9.1/§3.9.6), the engine was right — M112/M127
  precedent. Parent isolated re-run 8/8.
- §4.6 Gates green on the first run; every evaluate total
  from the start (the M157 lesson applied).

### §7.2 The M158 deviation that the follow-up reversed

The one real engine deviation in the original M158 was
`HTMLCollection` shipping NON-iterable on a misread of
the IDL ("NO `iterable`" module doc). The follow-up
proved from live WebIDL §3.7.9 step 1 that an indexed
property getter installs `@@iterator` with no
`iterable<>` declaration — `item` IS an indexed property
getter — and the declaration only adds
`entries`/`keys`/`values`/`forEach` (step 1.2). The
follow-up flipped the flag at all 11 `HTMLCollection`
construction sites (parent spot-checked each by accessor
+ kind in `bindings.rs`), corrected the module doc, and
recomputed the gate oracles from the fixture (c10
`'5,true,6,5'`, c18 `'true,true,true'`). Parent's own
gates pass both checks on both drivers. The deviation is
closed, not parked.

### §7.3 Follow-up deviations — all accepted

1. **Negctl 4/20 + 3/19, not 2/20 + 1/19.** Checks 10/18
   pass on the M157 binary vacuously: pre-M158
   collections ARE plain JS arrays, and arrays are
   iterable. The follow-up plan forgot the M157 binary
   predates live collections. The other 16 checks fail
   for exactly the right reasons, so the gate still
   discriminates — this is a plan miscount, not a gate
   weakness.
2. **Plan §3.4 correction.** The `enumerable(…, 'length')
   === false` assertion could not be kept literally:
   `length` is absent from the own-property list, and the
   helper asserts presence first, so keeping it would
   throw. Replaced by an absence assertion
   (`byName(…) === undefined`) pinning the same fact.
3. **NodeList `values`/`keys`/`entries`/`forEach` did not
   exist anywhere.** The plan assumed `NodeList` kept
   them; the builder found they were never installed and
   installed them per §3.7.9 step 1.2 (spec-correct —
   `NodeList` declares `iterable<Node>`). The 4 new
   JS-level unit tests (hosted on a `BoaRuntime` harness)
   pin the split: `HTMLCollection` has `@@iterator` only,
   `NodeList` has all four methods. This also retires
   §3.1's "no precedent for hosting a Boa `Context` in a
   unit test" — the precedent now exists.
4. **`tBodiesEmpty` (check 7) had the same stale
   `Array.isArray` conjunct as check 3.** Removed in both
   twins, same reasoning.
5. **Battery interrupted by a VM restart mid-realtext.**
   Only the remaining phases were resumed, not from zero
   (M157 precedent); the default phase had already
   finished clean.
6. **Battery +4 (1805 vs 1801).** The 4 new unit tests
   count in default/realtext/nodefault; stub stays 66
   (tests are `js`-gated).
7. **Test-only compile fix** (`BoaValue::Boolean` /
   `as_boolean()` → match on `JsValue::Bool(b)`). No
   engine behavior change.

### §7.4 B scope — stale demands retired, correct behavior pinned

Check 1 oracle `true` → `false`; check 14 rewritten as
a liveness pin (`'1,2,true'` — before, held-after-append,
`[SameObject]` identity); check 24 `'0,true'` →
`'0,false'`; `get-properties-enumerable` 4 → 3 own
properties with `length` absence pinned. The spread-based
checks (nested-tr 4/5, table-label 7/9/12/15,
table-mutation 14/16/18) were NOT rewritten — A fixed
them in the engine and they pass as-is. Nothing was
weakened to pass: every retired demand was replaced by a
pin of the spec-correct behavior.

### §7.5 What stays open

§5 stands unchanged (proto members invisible to the
`Runtime.getProperties` chain walk; named properties
absent from `ownKeys`; `document.forms` etc. — also
chain item 6; `HTMLOptionsCollection` Tier 2;
Chrome-faithful indexed `returnByValue`; `Symbol.toStringTag`;
per-collection target method identity). None of it blocks
this verdict. Chain item 3 (`meter`/`progress`/`output`
value IDL) is next.
