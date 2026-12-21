# M133 — EVALUATION: `ParentNode.firstElementChild`

**Milestone:** M133 — Testing #3 JS-compat DEFERRED `firstElementChild`
**Status:** BUILT (El 2026-11-23 17:44 WIB: "Gas semua" on the parent's "Lanjut apa" pick — build ALL six DEFERRED JS-compat items chain-style, order delegated; M133 is the SECOND: classList ✓ → firstElementChild → navigator.userAgent/platform → import.meta.resolve → import maps → cross-origin modules)
**Plan:** `docs/M133_PLAN.md`
**Wrap-up numbers:** ED **§140**, ARCH **§3.136**
**Builder logs:** `~/workspace/m133-logs/`, parent `~/workspace/m133-logs-v/`
**Baselines (parent-verified M132, final):** battery 1588/1608/1588/52, TND 73/47, fuzz 2000/2000, cross-check 4909/47; regressions 156; raw 16/16, Gate 3 23/23, probes 11/11 both, old probe 2/3 as-run (Wikipedia flake, proven); jscompat 72/0/5 both paths.

## §0. Summary

Testing #3 left `firstElementChild` DEFERRED — the engine had no
such accessor at all (`typeof list.firstElementChild ===
"undefined"`). M133 binds ONE getter-only accessor on the Node
prototype, next to `firstChild` (M29): the first child whose kind
is `NodeKind::Element`, wrapped via `wrap_node`, else `null`. A
fresh read of `children` on every get (live, like `firstChild`);
Document gets it too (Node proto covers Document — Document is a
ParentNode per spec). No `lastElementChild` /
`nextElementSibling` / `previousElementSibling` — same one-liner
family, NOT this milestone (follow-up, §5.3).

Two new permanent driver gates, 10 checks each, both **10/10** on
the fixed tree, with the required live negative control (**0/10**
both, first run — no gate correction needed, §4.3). Battery
tallies move exactly by the test delta: **1595/1615/1595/52
effective** (as-run 1594/1615/1594/52 — default + nodefault each
lost exactly one test to the KNOWN `m12_probe_layouts_stay_out_of_phases`
flake, isolated re-run 1/1, §6), TND 73/47, fuzz 2000/2000, M11
✓✓, cross-check **4930/47**. Regressions 156 → **158 effective**
(157/158 as-run — the single failure is the known Wikipedia
goto-timeout flake, proven, §6). Raw 16/16, Gate 3 23/23, probes
11/11 both, old probe 2/3 as-run (same Wikipedia flake, same
proof). jscompat **72/0/4 both** — firstElementChild leaves
DEFERRED; the pass count stays 72 because the (C) probe check was
ALREADY a pass in M132 (it asserted absence, now asserts
presence) — the same miscount shape as M132 §5.6. No
capability-matrix row exists for firstElementChild (grep:
nothing) — none added.

## §1. Problem and evidence

Testing #3 (2026-11-22) recorded `firstElementChild` as DEFERRED
with the evidence "Not bound; `children` / `childNodes` /
`firstChild` exist (`diag.log`)". It was the second of the six
remaining DEFERRED items. Real pages and test suites walk
`firstElementChild` constantly (including Playwright's own
accessible-name computation in `coreBundle.js`, which iterates
`element.firstElementChild` — the repo's only `firstElementChild`
hits outside the jscompat scripts were inside that vendored driver
library). Without it, any script touching the accessor reads
`undefined` and throws on the first property access.

## §2. Design

### §2.1 Placement (Node proto, not Element proto)

The spec puts `firstElementChild` on ParentNode (Element +
Document). Veyra has no mixin machinery; the local pattern is the
Node prototype, which already carries `firstChild` (M29) and
covers Document the same way — the M129 `outerHTML` precedent
(Node proto, like `innerHTML`). No concrete reason to do
otherwise turned up during the build: no harness asserts the
accessor's owner, and the gates pin the observable behavior
(Document → `<html>`, text node → `null`) rather than the owner.
Text/comment nodes get the accessor too (they have no children →
`null`), same as `firstChild` today.

### §2.2 Liveness + identity

The accessor reads `node.borrow().children` fresh on every get —
no caching, no snapshot. `appendChild` / `insertBefore` /
`removeChild` / `innerHTML` rewrites are visible immediately
(gate checks 8–9 pin this). Identity holds through `wrap_node`:
`el.firstElementChild === el.children[0]` whenever the first
child is an element (gate check 6, engine test
`identity_with_children_zero`) — the same guarantee `firstChild`
carries (`firstChild === childNodes[0]`).

### §2.3 Tests — count discipline (battery delta named explicitly)

- **0 unit tests** (no pure helpers — the accessor is one
  iterator call over existing machinery; nothing to unit-test
  outside a Boa `Context`).
- **7 engine tests** in the new
  `crates/veyra-engine-api/tests/element_first_element_child.rs`
  (the M132 `element_class_list.rs` shape: `Engine::new` +
  `load_html` + `evaluate_js` helpers; no new harness):
  element-first, text-skipped, text-only + empty → null,
  identity with `children[0]`, document → `<html>`, text node →
  null, liveness (append/insertBefore/remove).
- **Battery delta: +7 per js phase** (default, realtext,
  nodefault): 1588→1595, 1608→1615, 1588→1595. Stub stays 52,
  TND stays 73/47. Cross-check 4909+21 = **4930/47**.

### §2.4 Non-goals (all held)

No `lastElementChild` / `nextElementSibling` /
`previousElementSibling` (verified absent in the Rust sources —
grep over `crates/veyra-js/src`, `veyra-dom/src`,
`veyra-engine-api/src` returns nothing; recorded as a follow-up,
§5.3). No change to `children`, `childNodes`, `firstChild`, or
any other traversal accessor. No ParentNode mixin object. No
ENGINE_DECISIONS / ARCHITECTURE / ROADMAP / COMPATIBILITY /
MEMORY.md / GOAL.md edits (wrap-up's job).

## §3. Implementation

- **`crates/veyra-js/src/bindings.rs` (one accessor, next to
  `firstChild`):** `define_accessor(&proto,
  "firstElementChild", Some(get), None, ctx)` — getter-only.
  The getter clones `node.borrow().children`, `.iter().find(|c|
  matches!(c.borrow().kind, NodeKind::Element(_)))`, wraps via
  `wrap_node` or returns `null`. Follows the `firstChild` code
  shape exactly (named borrow, same comment style).
- **Engine tests
  `crates/veyra-engine-api/tests/element_first_element_child.rs`
  (7 tests, ~150 lines):** see §2.3.
- **jscompat scripts (both):** probe
  `classList:object,outerHTML:string,XMLSerializer:function,firstElementChild:object`;
  check renamed to "(C) outerHTML + XMLSerializer + classList +
  firstElementChild present (M133)"; the
  `deferred('(C) firstElementChild', …)` entry dropped.
- **`docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md`:** table row
  (line 71) `firstElementChild` → yes/✓/✓/PASS (M133);
  DEFERRED-list row removed. (The doc is otherwise the
  2026-11-22 audit snapshot — see M132 §5.8.)

## §4. Gates

Two NEW permanent driver gates, 10 checks each per plan §4,
every evaluate racing a 10 s watchdog, loopback fixture only.
Both run against the **debug** binary (gate scripts do not
rebuild; `cargo build --offline` debug + release first, exit 0).

### §4.1 Gate 1 — BiDi `crates/veyra-bidi/tests/client/puppeteer-first-element-child-bidi.mjs`

**10/10, exit 0** (`m133-logs/gate-bidi.log`). Checks: 1 present
object/non-null; 2 mixed content (text skipped, `<span>` wins);
3 text-only → null; 4 no children → null; 5 nested
(outer → inner → deep); 6 identity `=== children[0]`;
7 `document.firstElementChild` is `<html>` (and `===
document.documentElement`); 8 liveness A (prepend moves it);
9 liveness B (remove falls through, then null — resets `#live`
via `innerHTML` first, since check 8 prepended `#pre`); 10 text
node → null.

### §4.2 Gate 2 — CDP `crates/veyra-devtools/tests/client/playwright-first-element-child.mjs`

**10/10, exit 0** (`m133-logs/gate-cdp.log`). Same 10 checks,
same fixture, Playwright over CDP.

### §4.3 Negative control (REQUIRED, run live on the unmodified tree)

Method: modified files backed up to
`m133-logs/negctl-backup/`; the accessor block reverted from
`bindings.rs` (python exact-string removal, asserted count 1)
and the new test file moved aside; debug rebuilt (grep: 0
`firstElementChild` refs in `bindings.rs`); both gates run;
files restored and verified byte-identical (`diff` clean),
debug + release rebuilt, both gates re-run 10/10
(`m133-logs/gate-bidi.log`, `gate-cdp.log` — overwritten with
the post-restore runs).

- **First negctl run: 0/10 both, exit 1**
  (`m133-logs/gate-bidi-negctl.log`,
  `m133-logs/gate-cdp-negctl.log`). NO gate correction was
  needed — unlike M132, every check fails on the unmodified
  tree WITHOUT a `present` guard: checks 3, 4, 6, 10 fail with
  `false` (`undefined === null` is false, `undefined ===
  children[0]` is false), and checks 2, 5, 7, 8, 9 throw the
  exact absence signature `TypeError: cannot convert 'null' or
  'undefined' to object`. Check 1's detail pins it:
  `{"type":"undefined","isNull":false,"isUndef":true}`.

## §5. Deviations

1. **First engine-test run was 6/7 — the TEST was wrong, not
   the engine.** `liveness_append_and_remove` declared `const
   d` in each of its four `evaluate_js` steps; Boa rejects a
   duplicate lexical declaration across evaluates in the same
   realm (`SyntaxError: invalid scope analysis: duplicate
   lexical declaration (native)`). Fixed in the test only:
   `var` instead of `const` (redeclaration legal), with a
   comment recording why. No engine change. Post-fix: 7/7.
2. **jscompat tally is 72/0/4, not 73/0/4:** the (C) probe
   check was ALREADY one of the 72 passes in M132 (it asserted
   `firstElementChild:undefined`; now it asserts
   `firstElementChild:object`). Removing the deferred entry
   drops the total 77 → 76. Same miscount shape as M132 §5.6
   (the plan's "72/0/4" pass count was right; only the
   arithmetic behind it needed the note).
3. **Sibling family recorded, not built:** `lastElementChild`,
   `nextElementSibling`, `previousElementSibling` are all
   absent from the Rust sources (grep: nothing). Per plan §2.3
   they are follow-ups, not this milestone.
4. **Battery attempt 1 killed by a VM restart (~20 min in,
   mid-realtext):** partial discarded, full re-run from scratch
   (progress file removed first). The killed run's completed
   default phase had already exited 0 — never tallied, per the
   rule. Attempt 2 is the tallied run.
5. **Battery as-run is NOT clean — known m12 flake, twice:**
   `layout::tests::m12_probe_layouts_stay_out_of_phases`
   failed in default AND nodefault (realtext clean). It is a
   standing known flake ("isolated passes"), unrelated to this
   change (layout phase fixture; M133 touches only
   `bindings.rs` + one engine-test file). Isolated re-run
   after the battery: **1/1 pass**. Effective battery
   1595/1615/1595/52; the plan's "clean as-run" expectation
   does not hold for this run, and the eval doc records as-run
   vs effective honestly instead of hiding the flake.

## §6. Tallies (builder)

- **Builds:** debug + release `cargo build --offline`, exit 0
  (3 pre-existing warnings each — `bindings.rs:918,939`,
  `observer.rs:215`; none in new code). Post-restore rebuild:
  same.
- **Engine tests:** `element_first_element_child.rs` 7/7
  (first run 6/7 — test bug, §5.1, fixed in the test only).
- **Gates (own runs, fixed tree):** BiDi **10/10**, CDP
  **10/10**, exit 0. Negative control (unmodified tree):
  **0/10 both** (first run, no gate correction — §4.3).
  Post-restore re-run: **10/10 both**.
- **Battery (attempt 2 — full re-run after a VM restart killed
  attempt 1 mid-realtext, partial discarded):**
  **1594/1615/1594/52 as-run**, TND **73/47**, fuzz **2000/2000**
  (slowest 19,344 µs #0), M11 style ✓ + geometry ✓, cross-check
  **4930/47 effective**. The two as-run failures are the SAME
  single test, `layout::tests::m12_probe_layouts_stay_out_of_phases`
  (panicked at `layout.rs:2752` — "this fixture runs probe
  layouts"), once in default (124 passed / 1 failed in
  `veyra-layout --lib`) and once in nodefault; realtext is clean
  (1615/0). It is a KNOWN flake (standing record: "isolated
  passes") and is unrelated to this change (a layout phase
  fixture test; M133 touches only `bindings.rs` + one new
  engine-test file). Isolated re-run after the battery: **1/1
  pass**. Effective battery: **1595/1615/1595/52**. The +7 delta
  is pinned in the logs (`tests/element_first_element_child.rs`
  binary runs 7/7 in each js phase). Attempt 1 (killed by the
  restart ~20 min in, mid-realtext) had already finished default
  clean exit 0 — never tallied, per the rule.
- **Regressions: 157/158 as-run** (`regressions-out.log`:
  `REGRESSIONS: pass=157 fail=1 failed:
  playwright-wikipedia.mjs`). Both new gates **10/10 inside
  the run**. The single failure is the KNOWN Wikipedia
  goto-timeout flake (`page.goto: Timeout 10000ms exceeded`,
  debug binary): proven with the standing procedure —
  diff-verified copy with 10_000→30_000 (4 changed lines, only
  the timeout) + release binary via `VEYRA_BIN` passes, exit 0,
  goto 15,344 ms, bodyChars 146,828 (`wiki-proof.log`; scratch
  copy deleted). Effective **158/158**.
- **Raw: 16/16** (`raw-out.log`, exit 0).
- **Gate 3: 23/23** (`gate3-out.log`, exit 0).
- **Probes: 11/11 both** (`probe-bidi.log`: 11 ×
  `firstFailure: null`; `probe-cdp.log`: 11 ×
  `"firstFailure":null`; both exit 0).
- **Old probe: 2/3 as-run** (`probe-old.log`): example + Hacker
  News pass; Wikipedia goto hits the same known 10 s timeout
  on the debug binary (proven by the same release-binary proof
  as the regression failure: 15,344 ms, bodyChars 146,828).
- **jscompat: 72/0/4 both, exit 0** (`jscompat-bidi.log`,
  `jscompat-cdp.log`). Deferred remaining, in order:
  import.meta.resolve (M135), import maps (M136),
  cross-origin modules (M137), navigator.userAgent/platform
  (M134).

## §7. Parent verification

**Verified 2026-11-23 ~22:15 WIB. All tallies below are the parent's own runs.**

### §7.1 Code read

- `bindings.rs:2072–2096`: exactly as planned — one getter-only accessor on the Node proto next to `firstChild`, same code shape (named borrow, `wrap_node`, `null`). Fresh `children` read on every get. No other source touched (`git`-less tree; the only new Rust file is the engine test file).
- Engine test file: the `const d` → `var` fix is in place (lines 133–140); the comment records the Boa duplicate-lexical reason. The parent reproduces the builder's §5.1 claim independently: Boa rejects duplicate lexical declarations across evaluates in the same realm — the test was wrong, not the engine.
- Negctl logs read in full by the parent (`gate-bidi-negctl.log`): 0/10, checks 3/4/6/10 fail with `false` (`undefined === null`), the rest throw the absence TypeError. No vacuous passes — unlike M132, no `present` guard was needed. The restore was byte-identical per the builder's diff; the parent's post-restore gate runs (10/10 both) corroborate it.

### §7.2 Own runs

- **Builds:** debug + release `cargo build --offline`, exit 0 (binary was already built; `Finished` in 0.37 s / 0.47 s).
- **Gates (own runs):** BiDi **10/10**, CDP **10/10**, exit 0 (`m133-logs-v/gate-bidi.log`, `gate-cdp.log`).
- **Engine tests (own run):** `element_first_element_child` **7/7**.
- **Battery (own run, attempt 1, CLEAN as-run):** **1595/1615/1595/52**, TND **73/47**, fuzz **2000/2000** (slowest 15,867 µs #0), M11 ✓✓ (both phases exit 0, 0 failed), cross-check **4930/47**. TND failed names diffed byte-identical to M131 (and therefore M132). Notably the builder's m12 flake did NOT recur in the parent's run — the parent's battery is clean as-run, which is stronger than the builder's effective tally. The parent's own isolated re-run of `m12_probe_layouts_stay_out_of_phases` also passes 1/1 (confirms the builder's flake call independently).
- **Regressions (own run):** **157/158 as-run → 158/158 effective**. Both new gates **10/10 inside the run**. The single failure is the known Wikipedia goto-timeout flake (`playwright-wikipedia.mjs`); the parent's own proof (diff-verified copy, 4 changed lines, 10_000→30_000, release binary via `VEYRA_BIN`): exit 0, goto **12,079 ms**, bodyChars **146,828** (`m133-logs-v/wiki-proof.log`; scratch copy deleted). Same bodyChars as the builder's proof (146,828) — the page loads fine, just slow.
- **Raw (own run):** **15/16 as-run → 16/16 effective**. The one failure is `raw-worker-realms-bidi.mjs` — the **worker-realms listing flake, recurred** (first observed in M129 parent regressions; did NOT recur in M130/M131/M132 parent runs; now back in the M133 parent raw run). Isolated re-run: exit 0, PASS (`raw-worker-realms-isolated.log`). Still a flake, not a regression (M133 touches only `bindings.rs` + one engine-test file), but this is the SECOND occurrence — the M129 §7.5 follow-up ("if it recurs, the 5 s poll / realmCreated delivery under load deserves its own look") now has two data points. Not this milestone's scope; recorded again as a follow-up (§7.4).
- **Gate 3 (own run):** **23/23**.
- **Probes (own runs):** **11/11 both**, exit 0. Old probe **2/3 as-run** (example + Hacker News pass; Wikipedia goto timeout — same known flake, same proof as the regression failure). (Parent-side slip, corrected mid-verification: the probe scripts are `puppeteer-modern-probe-bidi.mjs` / `playwright-modern-probe.mjs` / `playwright-probe.mjs` — there is no `probe.mjs`; the first attempt failed MODULE_NOT_FOUND and was re-run with the right names.)
- **jscompat (own runs):** **72/0/4 both**, exit 0. Deferred remaining, in order: import.meta.resolve (M135), import maps (M136), cross-origin modules (M137), navigator.userAgent/platform (M134). The (C) check now asserts `firstElementChild:object` on both paths.

### §7.3 Adjudication

- The builder's §5.2 arithmetic is correct: jscompat stays 72/0/4 (the (C) check was already a pass in M132). The plan's "72/0/4" was right.
- The builder's §5.5 flake call (m12, default + nodefault) is corroborated: the parent's own isolated re-run passes 1/1, and the parent's own battery run is clean — the flake is load-dependent, not code-dependent.
- No plan premise was overturned. No gate correction was needed (unlike M132). No deviation from the plan beyond the §5 items, all of which are recorded honestly.
- **M133 is DONE.**

### §7.4 Follow-ups (carried)

- Sibling family `lastElementChild` / `nextElementSibling` / `previousElementSibling` — all absent from the Rust sources (builder-verified grep). Same one-liner family as M133; a natural next small milestone, but NOT authorized by this chain (the chain's next item is M134 navigator.userAgent/platform).
- Worker-realms listing flake — SECOND occurrence (M129, M133). The 5 s poll / realmCreated delivery under load deserves its own look if it recurs a third time.
- Results-doc headline re-baseline (M132 §7.7, still open): `JAVASCRIPT_COMPATIBILITY_RESULTS.md` headline 68/4/8 + §J narrative are the 2026-11-22 snapshot; the firstElementChild row is now updated in place like classList before it.

## §7.5 Parent tallies (own runs)

Builds debug + release exit 0; engine tests 7/7; gates BiDi **10/10** + CDP **10/10** (negctl **0/10 both**, builder's logs, read in full by parent); battery **1595/1615/1595/52 CLEAN as-run**, TND 73/47 (names byte-identical to M131), fuzz 2000/2000 (slowest 15,867 µs #0), M11 ✓✓, cross-check **4930/47**; regressions **157/158 as-run → 158/158 effective** (Wikipedia flake proven: goto 12,079 ms, bodyChars 146,828); raw **15/16 as-run → 16/16 effective** (worker-realms listing flake recurred, isolated PASS); Gate 3 **23/23**; probes **11/11 both**; old probe **2/3 as-run** (same Wikipedia flake proven); jscompat **72/0/4 both, exit 0**.

## §8. Logs

- `~/workspace/m133-logs/` (builder):
  - `negctl-backup/` — `bindings.rs`,
    `element_first_element_child.rs` as built
    (negative-control source + restore verification source;
    `.moved` suffix is the same file moved aside during the
    negctl).
  - `gate-bidi.log` — BiDi gate 10/10 (fixed tree,
    post-restore re-run).
  - `gate-cdp.log` — CDP gate 10/10 (fixed tree, post-restore
    re-run).
  - `gate-bidi-negctl.log` — BiDi gate 0/10 (unmodified tree).
  - `gate-cdp-negctl.log` — CDP gate 0/10 (unmodified tree).
  - `battery-run.log`, `battery-default.log`,
    `battery-realtext.log`, `battery-nodefault.log`,
    `battery-stub.log`, `battery-true-nodefault.log`,
    `battery-m11-style.log`, `battery-m11-geometry.log`,
    `battery-progress.txt`, `fuzz.log` — battery attempt 2
    (full re-run; attempt 1 killed by a VM restart ~20 min in,
    mid-realtext, partial discarded — its completed default
    phase had already exited 0 and was never tallied).
  - `regressions-out.log` + `reg-*.log` — regressions 157/158
    as-run (Wikipedia flake; both new gates 10/10 inside).
  - `wiki-proof.log` — Wikipedia flake proof (release binary,
    30 s timeout: goto 15,344 ms, bodyChars 146,828).
  - `raw-out.log` + `raw-*.log` — raw 16/16.
  - `gate3-out.log` + `gate3-*.log` — Gate 3 23/23.
  - `probe-bidi.log`, `probe-cdp.log` — probes 11/11 both.
  - `probe-old.log` — old probe 2/3 as-run (Wikipedia goto
    timeout; same proof as the regression failure).
  - `jscompat-bidi.log`, `jscompat-cdp.log` — jscompat 72/0/4
    both.
  - `run-battery.sh`, `run-regressions.sh`, `run-raw.sh`,
    `run-gate3.sh` — suite drivers copied from
    `m132-logs-v/`, `L=` updated in all four (diff = only
    the `L=` line). No driver content changes: the new gates
    enter regressions via the existing `puppeteer-*.mjs` /
    `playwright-*.mjs` globs (156 → 158); raw stays 16 (no
    new named raw runs); Gate 3 stays 23 (fixed list, M133
    gates not in it).
- Final tallies (builder, own runs): builds debug + release
  exit 0, 3 pre-existing warnings each; engine tests 7/7;
  gates BiDi **10/10** + CDP **10/10** (negctl **0/10 both**;
  post-restore re-run 10/10 both); battery
  **1594/1615/1594/52 as-run → 1595/1615/1595/52 effective**
  (known m12 flake, isolated 1/1), TND 73/47,
  fuzz 2000/2000 (slowest 19,344 µs #0), M11 ✓✓, cross-check
  **4930/47**; regressions **157/158 as-run → 158/158
  effective** (Wikipedia flake proven); raw **16/16**; Gate 3
  **23/23**; probes **11/11 both**; old probe **2/3 as-run**
  (same Wikipedia flake proven); jscompat **72/0/4 both,
  exit 0**.
- **Parent verification tallies (own runs, see §7):** builds debug + release exit 0; engine tests 7/7; gates BiDi **10/10** + CDP **10/10** (negctl **0/10 both**, builder's logs, read in full by parent); battery **1595/1615/1595/52 CLEAN as-run**, TND 73/47 (names byte-identical to M131), fuzz 2000/2000 (slowest 15,867 µs #0), M11 ✓✓, cross-check **4930/47**; regressions **157/158 as-run → 158/158 effective** (Wikipedia flake proven: goto 12,079 ms, bodyChars 146,828); raw **15/16 as-run → 16/16 effective** (worker-realms listing flake recurred, isolated PASS); Gate 3 **23/23**; probes **11/11 both**; old probe **2/3 as-run** (same Wikipedia flake proven); jscompat **72/0/4 both, exit 0**.
