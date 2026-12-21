# M164 EVALUATION — BiDi `accessibility` locator for `browsingContext.locateNodes`

Chain item 8 of 25. El picked "Gas item 8 dulu" 2026-12-05 06:51 WIB
(M163 DONE report choice: item 8 vs document.write Tier 2).
Tier 2 stays a separate follow-up, not cancelled. M79 / Bab IV parked.

Plan: `docs/M164_PLAN.md`. This doc is the builder's record (§§0–6);
§7 is the parent's — DO NOT write §7.

## §0. Outcome

DONE, all suites green on the M164 build. The `accessibility` locator —
the last `locateNodes` locator type still rejected — is implemented for
BiDi only: no new methods, no CDP change (CDP 92/16 unchanged), no new
BiDi module, no new event.

- Gate: Puppeteer `aria/` 2/2, raw-WS 12/12 (plan checks 1–16 all pass:
  raw checks 1–14 + Puppeteer checks 15–16).
- Negctl vs the M163 fix-2b binary: **1/16** — sole pass check 14, the
  pre-existing step-6 checks, which do not touch the accessibility arm
  (§4.1 — the plan's §3 warning applies; per-check record below).
- M153 gate 44/44; M163 gate 13/13 (no regression in the AX tree or
  its events — the D1 helper shares their code).
- Battery: default **1848/0**, realtext **1868/0**, nodefault **1847/1**
  (the 1 failure is the known `m12_probe_layouts_stay_out_of_phases`
  flake, isolated 1/1 — §4.4), stub **66/0**, TND **104/47 identical
  set**, fuzz **2000/2000, 0 panics, slowest 11,266 µs**, M11 ✓✓,
  cross-check **5733** (M163 was 5712; +21 = +7 tests in default,
  realtext, and nodefault-passed, +1 TND-passed — §4.5).
- Regressions **231/231** (230 + the new Puppeteer gate).
- Raw **17/17**; Gate 3 **23/23**; jscompat **80/0/0 + 80/0/0 + 6/6**.
- Lib: `veyra-js --lib` **309/309** (unchanged — no new tests there);
  workspace-wide `--lib` 947 passed with only the m12 flake failing.
  New unit tests live in `veyra-engine-api --lib` (40, was 39),
  `veyra-bidi --lib` (88, was 87), and `veyra-bidi` integration
  (22, was 21 — the new gate-flow test).
- Matrix **189 agree** (the locateNodes row flipped to VERIFIED;
  VERIFIED 78 → 79). CDP **92/16** unchanged.
- Binaries: debug `e6e21824ec9ebf311794a741c0c89ce6eab35cce506c8eaff8f395b9cd2bcd03`,
  release `23bc3e6e3978ac8f862ff00b906abdf4ea24773c7431a4a682e1ca7c7c4309b3`
  (`~/workspace/m164-logs/veyra-debug-m164`,
  `~/workspace/m164-logs/veyra-release-m164`,
  `~/workspace/m164-logs/binary-shas.txt`).
  Both shas verified before gating; binaries restored + sha-checked
  after every `cargo test` run (the test profile rebuilds the bin
  target with different bytes — M163 §4.11 trap).

## §1. Spec (as pinned in the plan §1 — live text, no changes)

- "Locate nodes using accessibility attributes": neither `role` nor
  `name` → error **`invalid selector`**; otherwise collect.
- "Collect nodes using accessibility attributes": per context node,
  in order; only Elements can match; `role` = the computed role,
  `name` = the accessible name; **exact, case-sensitive** equality
  (Infra "is not" — no substring, no case folding, no `ignoreCase` /
  `matchType` for this locator); the start node itself is checked;
  children = the **element** children; document order, depth-first
  pre-order; no visibility filter; unknown roles are NOT an error
  (the computed role simply never equals them → empty `nodes: []`).
- Computed role / accessible name = `ax.rs` `resolve_role` +
  `accessible_name` (M153) — the single source of truth (D1).
- Client reality (verified in the installed puppeteer-core 25.19.0):
  `bidi/ElementHandle.js:191-192` sends `{type: 'accessibility', …}`
  via `frame.locateNodes`; `common/AriaQueryHandler.js` parses
  `name[role="…"]` — so `page.$('aria/…')` drives this command.

## §2. Design as built (plan D1–D5, no deviations)

- **D1** — `ax.rs`: new `AxRoleName<'a>` wrapping a throwaway
  `AxBuilder` (built inline — the builder has no `new`). `::new`
  builds the `id_index` once per call (aria-labelledby resolution),
  plus `title`/`focused` exactly as `build_ax_tree` does (the name
  computation reads them); `role_and_name(node)` returns
  `(computed role, accessible name)` for an element, `("", "")`
  otherwise. It is the ONLY place outside the tree builder that
  invokes `resolve_role` / `accessible_name`. The locator never
  walks the built tree (the tree prunes `dropped` nodes and hides
  `display:none` ones; the locator must match ALL elements).
- **D2** — `bidi_nodes.rs`: the rejection at :522 (and its stale
  "no accessibility tree" message + doc comment) is DELETED. New
  `Accessibility` arm in `Engine::bidi_locate_nodes`: `walk_accessibility`
  (free fn, next to `select_descendants`) does depth-first pre-order
  — check the node when it is an Element, recurse into element
  children only. Match = (`role` absent OR `role == computed`) AND
  (`name` absent OR `name == computed`); `name: ""` matches nameless
  elements with no special case. The existing `seen` dedup,
  `max_node_count` capping, and `bidi_node_remote_value`
  serialization run unchanged. The matcher borrows `self` as the
  `AxContext` and is dropped at the end of the arm, before the
  serialization below needs `self` again. `layout_before_js()`
  still runs first (the name computation reads the style snapshot).
- **D3** — Errors: new `BidiNodeError::InvalidSelector` (engine),
  new `error_code::INVALID_SELECTOR` + `BidiError::invalid_selector`
  (`protocol.rs`), mapped in `dispatch.rs::bidi_node_error`. The
  neither-field check sits BEFORE any document/runtime use (right
  after the `Unknown` check), so the error is honest in every build
  — the stub build has no runtime to mint handles through, and the
  negctl test for it stays ungated (like the M103 test it replaces).
  `parse_bidi_locator` tightened: a present-but-non-string `name` /
  `role` is now `invalid argument` (was silently dropped to `None`,
  which could turn `{name: 5}` into a match-all); an explicit `null`
  counts as absent, like `maxDepth`.
- **D4** — Gates: `raw-bidi-locate-nodes.mjs` step 5 updated in place
  (fixture extended with the §3 elements AFTER the M53 ones, so the
  existing step order expectations hold; the xpath `//div` count
  went 3 → 8) + new step 12 (sharedId round-trip); new Puppeteer
  script `puppeteer-locate-nodes-accessibility-bidi.mjs` (verified
  `aria/` syntax against the installed 25.19.0 first — see §1).
  Gate-totality (M157): every `evaluate` in the new script is
  total (the script has no bare `evaluate` without a preceding
  null check; the raw script's `axTexts` helper uses the same
  `expectSuccess` guard as step 1).
- **D5** — Unchanged: CDP `Accessibility.queryAXTree` / the M153
  tree, `bidi_node_remote_value`, `maxDomDepth`, `disown`,
  `script.callFunction` node args. No new command, no new event.

## §3. Gates (checks 1–16, per-driver split)

Fixture (both gates): header `aria-label="Site header"` (implicit
`banner`), two `<div role="banner" aria-label="bar">`, `<button
id="save" aria-label="Save it">Save</button>`, `<button>Save
it</button>` (name from content), `<input type="checkbox"
aria-label="Remember me">`, `<div id="plain">`, `<div role="banner"
style="display:none" aria-label="hidden banner">`, `<div id="other">`
subtree (button `aria-label="Other save"` + span).

Raw-WS (`raw-bidi-locate-nodes.mjs`, 12 steps, `gate-ax-raw.log`):
1. `{role:"banner"}` → 4 nodes (header + 2 WPT divs + hidden),
   document order, texts `H,B1,B2,HB` — the hidden banner matching
   proves no visibility filter. 2. `{name:"Save it"}` → 2 buttons
   (aria-label AND name-from-content), first is `#save`.
   3. `{role:"button",name:"Save it"}` → 2. 4. `{role:"button",
   name:"Nope"}` → `[]`. 5. `{name:"bar"}` → 2 divs.
   6. `{name:"save it"}` → `[]`; `{role:"Button"}` → `[]`.
   7. `{}` → error `invalid selector`. 8. `{name:5,…}` and
   `{role:7}` → error `invalid argument`. 9. `{role:"banana"}` →
   `[]` (no error). 10. startNodes `#other`: `{role:"banner"}` →
   `[]` (outer banners excluded); `{name:"Other save"}` → the
   inner button; starting AT the button returns it (self-match).
   11. `maxNodeCount:1` → the header; `:10` → all 4.
   12. `{role:"generic"}` contains `#plain` (text nodes never
   match — the banner count is exactly 4 despite text nodes
   throughout). 13. (script step 12) `{role:"checkbox",
   name:"Remember me"}` → the input; `callFunction` arg reads
   `checked === false`.
   14. (existing step 6) unknown context → `no such browsing
   context`; unknown locator type → `invalid argument`.
   All 12 steps green, summary `{"ok":true,"steps":12}`.

Puppeteer (`puppeteer-locate-nodes-accessibility-bidi.mjs`,
`gate-ax-puppeteer.log`): 15. `page.$('aria/Save it[role="button"]')`
→ the labelled button (`id === "save"`, first in document order);
`page.$$('aria/bar')` → 2 handles, texts `B1,B2`;
`page.$('aria/Nonexistent')` → `null`. 16.
`page.$('aria/Site header[role="banner"]')` → the header
(`tagName === "HEADER"` — implicit role through the client path).
Summary `{"ok":true,"steps":2}`.

## §4. Defects and deviations

### §4.1 Negctl is 1/16, not 0/16 — the plan's §3 warning applies

The per-check probe (`negctl-ax-probe.mjs`, run against the M163
binary, then deleted; `negctl-probe.log/.err`) records **1/16**:
sole pass **check 14**. Check 14 is the pre-existing step-6 pair
(unknown context / unknown locator type) — it never sends an
accessibility locator, so it passes on ANY binary, old or new.
All 15 accessibility checks fail on the old binary, each with
`unsupported operation` (the stale M53 message verbatim) — checks
7–8 fail with the WRONG error code, exactly as the plan predicted
(`{}` → `unsupported operation`, not `invalid selector`;
`{name:5}` → `unsupported operation`, not `invalid argument`).
Checks 15–16 fail in Puppeteer as `Protocol error
(browsingContext.locateNodes): unsupported operation …`.
The plan's 0/16 expectation was wrong the same way the M163 plan's
was: it counted a check that does not exercise the feature. The
parent adjudicates in §7; it is not waved through.

### §4.2 Three more stale-rejection assertions the plan did not list

The plan named only `raw-bidi-locate-nodes.mjs` step 5. Three more
places asserted the old rejection, and all three had to change for
the suite to stay green:

1. `crates/veyra-bidi/tests/client/puppeteer-locate-nodes-bidi.mjs`
   step 7 asserted `queryAXTree` THROWS `unsupported operation`.
   Updated to the positive case: a non-matching `queryAXTree('x',
   'button')` resolves to an empty iterable (no throw), and
   `queryAXTree('', 'generic')` on `#x` yields `#x` itself plus
   its `<span>` child (both generic and nameless — the span is the
   second match in document order). Gate 7/7.
2. `crates/veyra-engine-api/tests/xpath.rs`
   `bidi_locate_nodes_xpath` (end of the test) asserted the
   rejection. Updated: `{role:"button"}` now locates the one
   button in that fixture (`#go`). **The battery caught this one**
   — the first full battery run failed exactly 1 test in each of
   default/realtext/nodefault (`bidi_locate_nodes_xpath`,
   `tests/xpath.rs:510`), and the three phases were re-run after
   the fix (§4.3).
3. `crates/veyra-bidi/tests/client/raw-locate-nodes-xpath-bidi.mjs`
   step (6) asserted the rejection. Updated: `{role:"button"}`
   now succeeds with `[]` (that fixture has no button). Named
   regression run, 6/6.

None of the three is an engine defect — all three are gate/test
assertions of the behaviour this milestone deliberately changes.
The lesson for the next locator-type change: grep the whole test
tree for the rejected string, not just the gate the plan names
(the first grep after the battery failure found all three;
`grep -rn "accessibility.*reject\|still rejects"` over
`crates/*/tests/**` is now clean except the new comments).

### §4.3 Battery re-runs (two interruptions, both recovered from logs)

- The first full battery run (00:08–00:41 UTC) ended with the
  §4.2 xpath failure: default 1847/1, realtext 1867/1, nodefault
  1847/1; stub 66/0, TND 104/47 identical set, fuzz 2000/2000,
  M11 ✓✓. After the xpath.rs fix, default/realtext/nodefault
  were re-run (`run-battery-rerun.sh`).
- A runtime restart killed the re-run mid-realtext (progress file
  showed `RERUN realtext` with no exit line; no cargo process
  alive; the partial realtext log was discarded by the re-run).
  Resumed with `run-battery-resume2.sh` (realtext + nodefault
  only — default re-run had finished exit=0 and was NOT repeated).
- Final battery tallies (§0) are from the completed logs:
  default `battery-default.log` (re-run, exit 0), realtext
  `battery-realtext.log` (resume, exit 0), nodefault
  `battery-nodefault.log` (resume, exit 101 — §4.4), stub/TND/
  fuzz/M11 from the first run (unaffected by the xpath fix:
  `xpath.rs` is `#![cfg(feature = "js")]`, so it does not run
  in TND at all).

### §4.4 Nodefault's 1 failure is the known m12 flake

`layout::tests::m12_probe_layouts_stay_out_of_phases` failed once
in the nodefault re-run (exit 101). It is the standing known flake
(summary: `m12_probe_layouts_stay_out_of_phases` (1/1) isolated
ok). Isolated re-run after the battery: **1/1 pass**. Not a
regression; no second identical failure. (The default/realtext
exit-101 pattern from the FIRST run was the xpath failure, not
this flake — the re-runs exit 0.)

### §4.5 Tally arithmetic (so the parent can re-add it)

Net new tests: +1 `ax::tests::role_and_name` (engine-api lib 39→40),
+1 `dispatch::tests::locate_nodes_accessibility_neither_field_is_invalid_selector`
(bidi lib 87→88), +1 `puppeteer_locate_nodes_accessibility_flow`
(bidi integration 21→22), +4 net in `bidi_locate_nodes.rs`
(14→18: the old rejection test replaced by 5). Total **+7**.
Cross-check: 1848 + 1868 + 1847 + 66 + 104 = **5733** (M163:
5712; +7 default, +7 realtext, +6 nodefault-passed, +1 TND-passed).
TND passed 104 (was 103 — the +1 is the new `ax::tests::
role_and_name` lib test, which runs stub-safe; the
neither-field engine test replaces the old ungated rejection
test 1-for-1 in the `bidi_locate_nodes` binary, net 0).
The failed set is byte-identical to the canonical 47
(`tnd-failures.txt`, `diff` empty).

### §4.6 Probe bug (mine, not the engine)

The negctl probe's first run reported 14/16 on the M164 binary
(checks 1 and 13 failing) because the probe read
`callFunction`'s result one wrap too shallow: the reply result
is `{type:'success', result: <LocalValue>}` (the raw gate unwraps
one level via `expectSuccess`; the probe did not). Fixed in the
probe only; re-run 16/16. The probe script is deleted; its logs
stay in `probe-m164.log/.err`.

### §4.7 No other deviations

- The `aria/` Puppeteer path needed no workaround: `page.$` with
  a document start node searches the whole document (the document
  node itself never matches — not an Element — its element
  children are searched, per spec).
- `display:none` name computation goes through the engine's real
  computed style (`AxContext::style_for`); the ax unit test
  installs the style through `TestCtx::with_style`, the engine
  tests and gates through the real layout pass.
- No `with_session_id`-style routing, no loader-counter, no
  event-ordering change: this milestone touches no event path.

## §5. Files and logs

Code (4 Rust files):
- `crates/veyra-engine-api/src/ax.rs` — `AxRoleName` (D1 helper) +
  1 unit test.
- `crates/veyra-engine-api/src/bidi_nodes.rs` — `BidiNodeError::
  InvalidSelector`, `walk_accessibility`, the `Accessibility` arm,
  doc comment; rejection + stale message deleted.
- `crates/veyra-bidi/src/protocol.rs` — `INVALID_SELECTOR` +
  `BidiError::invalid_selector`.
- `crates/veyra-bidi/src/dispatch.rs` — error mapping, parse
  tightening, 1 parse extension + 1 wire test.
Tests (3 files + 2 scripts):
- `crates/veyra-engine-api/tests/bidi_locate_nodes.rs` — old
  rejection test replaced by 5 tests (1 ungated error test + 4
  js-gated match tests) + `AX_FIXTURE` + `locate_ax` helper.
- `crates/veyra-engine-api/tests/xpath.rs` — stale rejection block
  → positive assertion (§4.2.2).
- `crates/veyra-bidi/tests/integration.rs` — raw steps 11→12, new
  `puppeteer_locate_nodes_accessibility_flow`.
- `crates/veyra-bidi/tests/client/raw-bidi-locate-nodes.mjs` —
  step 5 rewritten (checks 1–12), step 12 added, fixture extended.
- `crates/veyra-bidi/tests/client/puppeteer-locate-nodes-accessibility-bidi.mjs`
  — NEW (checks 15–16).
- `crates/veyra-bidi/tests/client/puppeteer-locate-nodes-bidi.mjs`
  — step 7 rewritten (§4.2.1).
- `crates/veyra-bidi/tests/client/raw-locate-nodes-xpath-bidi.mjs`
  — step (6) rewritten (§4.2.3).
Docs:
- `docs/TEST_CAPABILITY_MATRIX.md` + `TEST_CAPABILITY_STATE.json`
  — locateNodes row → VERIFIED (189 agree, §5 log
  `matrix-check.log`).
- This eval: `docs/BIDI_ACCESSIBILITY_EVALUATION.md` (§§0–6).

Logs `~/workspace/m164-logs/`: `binary-shas.txt`,
`gate-ax-puppeteer.log/.err`, `gate-ax-raw.log/.err`,
`gate-locate-pptr.log/.err`, `m153.log/.err`, `m163.log/.err`,
`probe-m164.log/.err`, `negctl-probe.log/.err`,
`battery-*.log`, `battery-progress.txt`, `tnd-failures.txt`,
`fuzz.log`, `lib.log` (workspace-wide), `lib-js.log` (309/309),
`run-regressions.out` (231/231), `run-raw.out` (17/17),
`run-gate3.out` (23/23), `jscompat-driver.out` +
`parent-jscompat-*.log`, `cdp-count.txt` (92/16),
`matrix-check.log`, `count-cdp-parent.py` (copied from M163),
`run-battery-rerun.sh`, `run-battery-resume2.sh`, drivers
(`run-*.sh`, `L=` updated, diffs L-only).

## §6. Acceptance (plan §6 — builder-measured)

- Puppeteer gate 2/2 (checks 15–16); raw gate 12/12 steps
  (checks 1–14) — per-driver split as above. ✓
- Raw gate `raw-bidi-locate-nodes.mjs` green end to end (all 12
  steps, incl. the updated step 5). ✓
- Negctl vs M163 binary: **1/16** (sole pass check 14 — §4.1,
  the plan's §3 warning applies; recorded per-check). ✓-with-note
- M153 gate 44/44; M163 gate 13/13. ✓
- Battery 1848/1868/1847/66 + TND 104/47 identical set + fuzz
  2000/2000 + M11 ✓✓ + cross-check 5733. ✓ (counts moved by
  exactly the +7 net new tests — §4.5)
- Regressions **231/231** effective. ✓
- Raw 17/17; Gate 3 23/23; jscompat 80/0/0 + 80/0/0 + 6/6. ✓
- Lib `veyra-js` 309/309; new unit tests counted: engine-api lib
  40, bidi lib 88, bidi integration 22. ✓
- Matrix 189 agree (accessibility row flipped to VERIFIED);
  CDP 92/16 unchanged. ✓
- Eval doc §§0–6 complete; §7 untouched. ✓
- Brevity guard: all long output in `~/workspace/m164-logs/`;
  the report-back to the parent is ONE concise message (shas,
  per-suite tallies, defects — nothing else).

## §7. Parent verification (2026-12-05) — verdict: PASS

The parent rebuilt from source, read the new code, ran the gates
itself, spot-checked the negative control against the M163 binary,
re-tallied the battery from the builder's raw logs, and ran the
remaining suites (regressions, raw, Gate 3, jscompat, lib, matrix,
CDP count) under the M164 watchdog (`m164-parent-watchdog`, deleted
itself after writing the tally). Everything the builder claimed
checks out; the two places the plan's expectations were wrong are
adjudicated below, not waved through.

### §7.1 What the parent ran itself

- **Rebuild**: `cargo build --offline` (debug + release) after
  `touch`ing `bidi_nodes.rs` to force a real rebuild. Shas MATCH
  the builder's exactly: debug
  `e6e21824ec9ebf311794a741c0c89ce6eab35cce506c8eaff8f395b9cd2bcd03`,
  release
  `23bc3e6e3978ac8f862ff00b906abdf4ea24773c7431a4a682e1ca7c7c4309b3`.
  The same shas were re-verified live after the lib runs (the
  watchdog restored the preserved cargo-build binaries first).
- **Code read**: `walk_accessibility` (`bidi_nodes.rs:188`) checks
  the node itself when it is an Element, recurses into element
  children only, exact case-sensitive equality, dedup via `seen`,
  no visibility filter — the spec's collect algorithm verbatim.
  `AxRoleName` (`ax.rs:500`) wraps a throwaway `AxBuilder` and
  calls the SAME `resolve_role` + `accessible_name` the M153 tree
  builder uses (D1 — no parallel implementation). The neither-field
  check sits before any document/runtime use. Parse tightening
  (`dispatch.rs`) returns `invalid argument` for present-but-
  non-string `name`/`role`, null counts as absent. `INVALID_SELECTOR`
  + mapping present (`protocol.rs:34`, `dispatch.rs:3173`). No
  stale "no accessibility tree" string remains anywhere in
  `crates/` (grep clean except unrelated M83 "still rejects"
  comments).
- **Gates, parent-run**: raw `raw-bidi-locate-nodes.mjs` 12/12
  steps (`{"ok":true,"steps":12}`); Puppeteer
  `puppeteer-locate-nodes-accessibility-bidi.mjs` 2/2;
  updated `puppeteer-locate-nodes-bidi.mjs` 7/7; M153 44/44;
  M163 13/13. Gate total 16/16 checks (raw 1–14 + Puppeteer
  15–16; the 7/7 is the updated pre-existing gate, not part
  of the 16 — the plan §6 wording blurred this; the count
  itself is correct).
- **Battery, re-tallied from the builder's raw logs**: default
  1848/0, realtext 1868/0, nodefault 1847/1, stub 66/0, TND
  104/47, fuzz 2000/2000 (slowest 11,266 µs), M11 ok/ok,
  cross-check 5733 (= 1848+1868+1847+66+104). TND failed set
  byte-identical to the canonical 47 (`diff` empty). The
  nodefault 1 failure is the known `m12_probe_layouts_stay_out_
  of_phases` flake — parent isolated re-run 1/1 in `veyra-layout`.
  The +7 net new tests are real and present in the logs
  (`locate_nodes_accessibility_neither_field_is_invalid_selector`,
  `role_and_name_reuses_the_tree_computation`, the 5
  `bidi_locate_nodes` tests). Minor naming drift: the ax test is
  called `role_and_name_reuses_the_tree_computation` in the log,
  not `role_and_name` as §4.5 says — cosmetic only.
- **Regressions, parent-run**: 231/231 (see §7.4 for the
  incident and the repair).
- **Raw 17/17; Gate 3 23/23; jscompat 80/0/0 + 80/0/0 + 6/6**
  (parent-run summaries read from the logs, not the tally).
- **Lib, parent-run**: `veyra-js --lib` 309/309; workspace
  `--lib` 948 passed / 0 failed (summed from the per-crate
  `test result:` lines). The builder's 947/1 differs ONLY by
  the m12 flake not firing in the parent run — the test total
  (948) agrees.
- **Matrix, parent-run**: 189 feature rows vs 189 state
  entries, identical sets, no duplicates; VERIFIED 79
  (was 78 — the locateNodes accessibility row flipped).
- **CDP count, parent-run**: 92 methods / 16 domains
  (109 strings − 17 events), unchanged.

### §7.2 Negctl 1/16 — ADJUDICATED, the plan's 0/16 was wrong

The builder's per-check log (`negctl-probe.log/.err`) shows
exactly one pass: check 14, the pre-existing step-6 pair
(unknown context → `no such browsing context`; unknown locator
type → `invalid argument`), which never sends an accessibility
locator and passes on ANY binary. All 15 accessibility checks
fail on the M163 binary with the stale `unsupported operation`
message verbatim — checks 7–8 with the WRONG error code, as
the plan predicted. The parent confirmed this independently
with its own probe (`parent-negctl-spot.mjs`, since deleted)
against the sha-verified M163 binary (`65fc9d2c…`): checks 1/7/8
→ `unsupported operation`, check 14a/b → the correct errors.
The plan's 0/16 expectation was wrong the same way the M163
plan's was: it counted a check that does not exercise the
feature. This is the correct negctl for the milestone; the
1/16 is not a defect.

### §7.3 The three stale-rejection assertions — test-only, correct

`xpath.rs` `bidi_locate_nodes_xpath`, `puppeteer-locate-nodes-
bidi.mjs` step 7, `raw-locate-nodes-xpath-bidi.mjs` step (6)
all asserted the old rejection and were updated to positive
assertions. The battery caught the `xpath.rs` one (1 failure
in each of default/realtext/nodefault on the first run; the
three phases were re-run after the fix — progress file and
logs confirm). All three are gate/test assertions of behaviour
this milestone deliberately changes, not engine defects.
Grep for the rejected string across `crates/*/tests/**` is
now clean (parent-verified).

### §7.4 Watchdog tick-1 incident — probe killed, repaired, lesson recorded

At ~09:05 WIB the first watchdog tick killed the healthy
`playwright-modern-probe.mjs` node process (pid 23404) and its
server mid-run, mistaking it for stale: the worker compared
`ps -ef` start times (UTC on this VM) against a WIB clock and
concluded the probe was ~7 hours old. The probe had completed
27/28 sites (all `firstFailure` null) and was on its last site;
the parent reg log ends mid-run at the httpbin header. The
driver continued and finished 230/231. Repair, per the
one-failure rule: the probe was re-run ALONE once after the
driver finished — PASS, all 28 sites `firstFailure` null —
and the tally is 231/231. The incident is recorded in
`~/workspace/m164-logs-v/parent-incident-probe-kill.txt` and
the durable lesson is in `AGENTS.md` (never kill a node/veyra
process mid-suite; the driver owns its children; `ps` times
are UTC, the parent shell's `date` is WIB). The stray
`"Terminated"` line at the top of `run-regressions.out` is the
kill's trace; the final marker line (`REGRESSIONS: pass=231
fail=0`) is what the tally reads.

### §7.5 Residual follow-ups

- None new from M164. The chain's next item (9, combined-mode
  pause arbitration) and document.write Tier 2 are both open;
  El picks after this report.
- The M162 follow-ups (form accessor refresh, the wrong
  `bindings.rs` comment) and the M163 follow-ups
  (`ChildNode.remove()`, `loader_id_for` smell, TND pattern,
  depth-limited `nodesUpdated`, AX-tree cost) are unchanged by
  this milestone and stay on their lists.

### §7.6 Final tallies (parent-verified)

Gate 16/16 (raw 12/12 steps + Puppeteer aria 2/2; updated
locate gate 7/7); negctl 1/16 (check 14 only, adjudicated);
M153 44/44; M163 13/13; battery 1848/1868/1847/66, TND 104/47
identical set, fuzz 2000/2000, M11 ✓✓, cross-check 5733;
regressions 231/231; raw 17/17; Gate 3 23/23; jscompat
80/0/0 + 80/0/0 + 6/6; lib 309/309, workspace 948/0; matrix
189, VERIFIED 79; CDP 92/16. Binaries debug `e6e21824…`,
release `23bc3e6e…` (`~/workspace/m164-logs/veyra-debug-m164`,
`veyra-release-m164`).
