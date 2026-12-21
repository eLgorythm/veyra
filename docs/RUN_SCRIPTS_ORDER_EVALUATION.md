# M115 EVALUATION — Pin the `run_scripts` main-vs-sandboxed order

## §0. Summary

M115 closes the M111 §2.5 named follow-up — but NOT in the
shape the plan directed. The plan's §1.3 audit step (verify
from the WD text whether cross-realm init-script order is
pinned) OVERTURNED the plan's choice: the WD DOES pin an
order, and it is registration order across realms, not
"pinned current order" (option (a)). WD §7.6.2 ("run
WebDriver BiDi preload scripts") iterates the session's
preload script map in order and runs each script in its own
realm — so the last-registered script wins a shared-DOM
write. M111's partition-then-groups shape (sandboxed groups
first, then the main run) is retired and replaced by a true
registration-order interleave: each init script runs in its
own realm at its position in registration order, main-realm
scripts included. This is a REAL behavior change (not the
comment-plus-tests milestone the plan anticipated), gated by
8/8 BiDi assertions and 5 new engine tests. Battery
1540/1560/1540/52, TND 73/47, fuzz 2000/2000, M11 ✓✓,
cross-check 4765/47. Regressions 131/131 effective (130/131
as-run — the standing Wikipedia goto-timeout flake, proven:
proof goto 8,320 ms), raw 11/11, Gate 3 23/23, probes 11/11
both + old probe 2/3 as-run (same flake, same proof).
Suite 148 → 153.

## §1. What the plan asked for (and the audit it carried)

Plan `docs/M115_PLAN.md` §1 (parent-verified): at navigation,
init scripts were partitioned by sandbox — sandboxed groups
ran EAGERLY first (grouped by sandbox, first-seen order,
registration order within), then the main run (main init
scripts prepended + page scripts). The lib.rs:2294 comment
said the relative order was NOT pinned. The plan directed
pinning the CURRENT order (option (a)) — but §1.2/§1.3 made
the choice conditional: the builder MUST verify from the WD
text whether cross-realm order is pinned, and if the WD or
Chrome pins a DIFFERENT order, implement THAT order instead.
That condition fired (§2.1).

## §2. What shipped — and the §1.3 audit that overturned the plan

### §2.1 The WD check: registration order IS pinned

WD §7.6.2 "run WebDriver BiDi preload scripts" (living WD,
fetched 2026-11-21 — the page text as crawled that day):

> To *run WebDriver BiDi preload scripts* given *environment
> settings*: … 5. For each *session* in active BiDi sessions:
> 1. For each *preload script* in *session*’s preload script
> map’s values: … 3. If *preload script*’s `sandbox` is not
> null, let *realm* be get or create a sandbox realm with
> *preload script*’s `sandbox` and *navigable*. Otherwise let
> *realm* be *environment settings*’ realm execution
> context’s Realm component. … 16. Set *evaluation status* to
> Call(*function object*, null, *deserialized arguments*).

The algorithm does NOT partition by sandbox: it iterates
the map's values in order and runs each script in ITS realm.
Per the Infra Standard, map iteration is insertion order —
and a preload script enters the map when
`script.addPreloadScript` runs, so map order IS registration
order. The WD therefore pins registration order across
realms within a session (each realm's scripts still run
before that realm's page scripts, as MDN also states: "It
runs before the document's own scripts"). Option (a) — pin
"sandboxed groups first, then main" — would pin an order
the WD contradicts: under (a), a main script registered
AFTER a sandbox script still wins; under the WD, the
sandbox script (registered later) wins. So (a) is wrong and
option (b) (interleave by registration order) is what
shipped, exactly as the plan's §1.2/§1.3 contingency
required. The plan's §4.1 gate assertions were rewritten
accordingly (§4.1) — the old "(main-wins)" assertion is
FALSE under the WD and is replaced by two order-dependence
assertions.

### §2.2 The Chrome check: not verifiable from source here

Chrome's observable cross-world order for
`Page.addScriptToEvaluateOnNewDocument` with `worldName`
could NOT be pinned from source in this session: no Chrome
binary exists in the sandbox, and web search surfaced the
CDP reference ("evaluates given script in every frame upon
creation (before loading frame's scripts)") and the
`worldName` mechanism, but not the Blink evaluation loop
that decides main-world vs isolated-world order. Recorded
honestly: the WD algorithm is the deciding evidence, and
it is normative for BiDi — Chrome's BiDi preload scripts
go through the same algorithm. If a future Chrome probe
shows Chrome doing something else, that is a new finding,
not a reason to unpin the WD order.

### §2.3 The change (`Engine::run_scripts`, lib.rs:2294)

One function, `Engine::run_scripts` (crates/veyra-engine-api/src/lib.rs):

- The partition (`sandbox_groups` first-seen order +
  `main_scripts`) and the two-phase run are gone. The
  `matching` filter (M108 contexts, registration order)
  is unchanged; the loop now runs EACH init script in its
  own realm at its position in `matching` order: sandboxed
  → `ensure_sandbox_runtime` (still EAGER, here at
  navigation) + one `veyra_js::run_scripts(rt, &[entry])`
  call; main → one `veyra_js::run_scripts(main_runtime,
  &[entry])` call. Main init scripts NO LONGER prepend to
  the page entries — they run as separate executor calls
  before the page run.
- Why one-at-a-time is semantically identical for init
  entries: every init entry is classic-plain (group 0) with
  `invoke_if_callable` from `from_bidi`; the executor
  groups by kind and drains microtasks after each script,
  so a slice of N classic-plain entries and N single-entry
  calls run the same scripts in the same order with the
  same drains. The page run is unchanged (page entries only
  now, same grouping: classic plain → modules → defer →
  async), so page classic-plain scripts still run before
  page modules, and ALL init scripts still run before ALL
  page scripts.
- Error merge is now chronological: init errors in run
  (registration) order, then the page run's errors. The
  old merge ("sandboxed errors first, then main errors")
  is retired with the shape it described. Counts merge the
  same way (`ran`, `modules_loaded/failed` summed — init
  runs contribute 0 modules, as before).
- The lib.rs:2294 comment now states the pinned contract
  (WD §7.6.2) and the named deviation below.
- A `mut` on the page `entries` binding became unused
  when the prepend went away (new `unused mut` warning);
  removed at both `#[cfg]` sites (lib.rs:2313, 2325) —
  builds are back to the 3 pre-existing warnings only.

### §2.4 Deviation (named): cross-session order

The WD iterates sessions first, then each session's map
(session-major order). Veyra stores scripts in one
engine-global `Vec<InitScript>` with no session owner
(M117 audit notes), so cross-session order is GLOBAL
registration order — identical to the WD for the
single-session case (Puppeteer: one session per browser;
the overwhelmingly common case), and the closest
implementable approximation otherwise. Closing the gap
needs session-scoped storage (M117, next in the chain).

### §2.5 What did NOT change

- CDP needs no measurement: CDP init scripts are
  main-realm only, so there is no cross-realm order
  question on the CDP path (plan §2.2). No CDP gate.
- The M108 main-realm interleave rule (globals and scoped
  scripts in registration order) is preserved exactly —
  `matching` is still in Vec order.
- No other `run_scripts` caller or outcome consumer
  changed; no test pinned the old error order (grep-verified
  before the edit). The M111 eval §2.5 is a historical
  record of the state at M111 time and is left as-is.

## §3. Deviations from the plan (with reasons)

1. **The plan's choice (a) is overturned by its own §1.3
   audit (§2.1).** The WD pins registration order across
   realms. M115 ships option (b): true interleave. This is
   a real behavior change, not a comment-plus-tests
   milestone. The eval records the overturn, the exact WD
   text, and the reason (a) contradicts the WD.
2. **Gate rewritten: 8 assertions, not 5.** The plan's
   (1) "(main-wins)" is FALSE under the WD and is replaced
   by two order-dependence assertions (main-last /
   sandbox-last); the interleave assertion (main 'a',
   sandbox 'b', main 'c' → "tabc") is the core proof and
   is new; the remaining four (sandbox-order,
   main-interleave, sandbox-interleave, page-after) are
   the plan's (2)–(5) unchanged, plus (realm) — a sandbox
   preload's global must be invisible in main, proving
   the "sandbox" scripts really ran in a sandbox realm
   (without it, a silently-ignored `sandbox` param would
   still pass the title assertions).
3. **Gate kept as a permanent regression (§4.3).** The
   gate is named `puppeteer-run-scripts-order-bidi.mjs`, so
   it joins the `puppeteer-*.mjs` regression glob:
   regressions 130 → **131**. The gate is deterministic
   (local fixture, title assertions) — same judgment as
   M114.
4. **Harness note (mechanics, not semantics).** Main-realm
   preloads are registered via raw-WS `script.addPreloadScript`
   without `sandbox` (the same registration path Puppeteer
   uses under the hood), with an explicit `contexts: [ctx]`
   scope so each assertion's scripts run only on its own
   fresh page. Puppeteer drives navigation and reads titles.
   The `contexts` scoping is harness isolation, not a
   semantic difference — the scripts are ordinary main-realm
   preloads.

## §4. Gates

### §4.1 Gate 1 — BiDi: `puppeteer-run-scripts-order-bidi.mjs`, 8/8 exit 0

Log: `~/workspace/m115-logs/gate1-bidi.log` (first run).

| # | Assertion | Measured |
|---|-----------|----------|
| (1) | (order-main-last) main "main" then sandbox "sbx" → "sbx" | PASS, title "sbx" |
| (2) | (order-sandbox-last) sandbox "sbx" then main "main" → "main" | PASS, title "main" |
| (3) | (interleave) main 'a', sandbox 'b', main 'c' → "tabc" | PASS, title "tabc" |
| (4) | (sandbox-order) sandboxes A then B → "b" | PASS, title "b" |
| (5) | (main-interleave) two main preloads → "m2" | PASS, title "m2" |
| (6) | (sandbox-interleave) two preloads, one sandbox → "s2" | PASS, title "s2" |
| (7) | (page-after) page script beats every init script → "page" | PASS, title "page" |
| (8) | (realm) sandbox preload global invisible in main | PASS, title "sbx", marker "undefined" |

Assertions (1)+(2) together are the overturn proof: the
winner flips with registration order — under M111's retired
shape both would have read "main".

### §4.2 Engine unit tests

`crates/veyra-engine-api/tests/init_scripts.rs`, 9 → **14**
(5 new, all passing):

- `registration_order_interleaves_main_and_sandbox` — main
  'a', sandbox 'b', main 'c' via `document.title` appends
  → "tabc" (fixture title "t"). Under M111's shape this
  would be "tbac".
- `sandbox_registered_last_wins_title` — main "main" then
  sandbox "sbx" → "sbx".
- `main_registered_last_wins_title` — sandbox "sbx" then
  main "main" → "main".
- `two_sandboxes_run_in_registration_order` — sandboxes A
  then B → "tab".
- `page_script_runs_after_all_init_scripts` — init 'a'+'b',
  page script appends 'p' → "tabp".

Neighbours: full `init_scripts` file 14/14; the M108
registration-order test (`registration_order_preserved_across_global_and_scoped`)
passes unchanged.

## §5. Verification tallies (builder runs; parent verifies independently)

- Builds: debug + release exit 0, workspace-wide (binary
  fresh — the M59/M114 lesson). Warnings: 3, all
  pre-existing (`unused mut` bindings.rs:884/905,
  observer.rs:215). One NEW warning appeared mid-build
  (`unused mut` on the page `entries` binding, lib.rs:2313
  — the prepend removal made it unmutated); fixed at both
  `#[cfg]` sites before the gate run, rebuild clean.
- Gate 1 BiDi (§4.1): **8/8 exit 0** — first run.
- Engine tests: new 5/5; `init_scripts` **14/14**.
- Battery (`~/workspace/m115-logs/battery-*.log`, all
  `--no-fail-fast`): default **1540/0** (M114: 1535 → +5
  exactly, the new tests), realtext **1560/0** (1555 →
  +5), nodefault **1540/0** (1535 → +5), stub **52/0**,
  true-nodefault **73/47** (exit 101 expected — the 47
  pre-existing js-dependent failures), fuzz **2000/2000**
  (0 panics; slowest 18,646 µs #0), M11 style ✓✓
  geometry ✓✓ (hashes unmoved). Cross-check **4765/47**
  (1540+1560+1540+52+73; M114 4750/47 → +15 = 5 tests ×
  3 js-enabled phases).
- Regressions: **130/131 as-run**; the one failure is
  `playwright-wikipedia.mjs` — goto timeout 10 s on the
  DEBUG binary (log `reg-playwright-wikipedia.mjs.log`:
  `FAIL: goto failed: page.goto: Timeout 10000ms
  exceeded`). The STANDING Wikipedia flake. Proof per
  the standing rule (copy in client dir,
  `10_000`→`30_000` + release binary, diff-verified =
  only timeout + binary lines + the comment that names
  the timeout, run, delete): **exit 0, goto 8,320 ms,
  bodyChars 146,729** (log
  `~/workspace/m115-logs/old-probe-proof.log`);
  proof copy deleted. Effectively **131/131**. The old
  probe hit the SAME flake in this run (2/3 as-run —
  Wikipedia goto timeout 10 s; example + hackernews
  null); the one proof run covers both, same page, same
  timeout, same flake.
- Raw: **11/11**. Gate 3: **23/23**.
- Probes: modern **11/11 both drivers** (22 ×
  `firstFailure: null`); old probe 2/3 as-run, Wikipedia
  flake proven as above.
- Suite: 148 → **153** (+5 new engine tests).

[§5 filled by builder; parent verification pending.]

## §6. Follow-ups (named, not authorized — the rest of the chain)

- First-use-tax alternative (audit notes in
  `~/workspace/m113-logs-v/m116-audit-notes.md`).
- Session-scoped preload-script storage (audit notes in
  `~/workspace/m113-logs-v/m117-audit-notes.md`) — also the
  item that would close the §2.4 cross-session-order
  deviation.
- Module namespace identity across realms (unprobed).
- `window.onload` / `body.onload` unification (M110 §6).
- Dedicated-worker realms (`unsupported operation`).
- IDL-set node `on*` with no content attribute (no drain
  trigger).
- `stopPropagation` / `preventDefault` feedback (needs sync
  delivery).
- Synchronous cross-realm delivery (`Rc<RefCell<BoaRuntime>>`
  TabJs refactor).
- Combined CDP+BiDi server (M111 §2.3).
- Chrome cross-world order probe (see §2.2): if a future
  Chrome probe shows Chrome ordering main-world before
  isolated-world scripts regardless of registration, that
  contradicts the WD algorithm as read here and must be
  re-examined — not silently assumed either way.

## §7. Parent verification — DONE (2026-11-22 ~01:15 WIB)

**Verdict: DONE, independently verified.** The builder shipped option (b)
— registration-order interleave — overturning the plan's directed
option (a). The overturn is CORRECT, and the parent verified the
deciding evidence from the primary source, not from the builder's
word.

### 7.1 The overturn, re-verified from the WD

The plan directed option (a): pin the current run order (main init
scripts first, sandboxed after). The builder's §2 audit found the
WD says otherwise, and the parent re-checked the live spec
(`https://w3c.github.io/webdriver-bidi/`, crawled 2026-11-21
17:41 UTC, page id 2072916090027190817): §7.6.2 "Preload Scripts",
lines 11466–11564. The preamble (L11468–11470): a preload script
"runs on creation of a new Window, before any author-defined script
have run". The preload script map is an Infra map (L11474–11486);
algorithm step 5 (L11504) iterates "For each *session* in active
BiDi sessions"; step 5.1 (L11506) iterates "For each *preload
script* in *session*'s preload script map's *values*"; step 5.1.3
(L11518) runs it in the document realm or, when `sandbox` is not
null, in a get-or-create sandbox realm. There is NO partition by
sandbox: the map is iterated once, in insertion order, and each
script runs in its own realm. Infra maps iterate in insertion order,
so map order IS registration order. Option (a) contradicted the
normative algorithm; option (b) is what the WD pins. The plan's own
§1.2/§1.3 contingency ("verify the WD first; if it pins a different
order, implement THAT") is what authorized the flip — the builder
followed the plan's escape hatch, it did not freelance.

Chrome cross-world order was NOT verifiable from source in this
sandbox (no Chrome binary; search surfaced only CDP reference
text) — recorded honestly in eval §2.2, and the Chrome probe stays
a named follow-up (§6). The WD algorithm is normative for BiDi
and is the deciding evidence; if a future Chrome probe shows Chrome
ordering main-world before isolated-world regardless of
registration, that contradicts the WD as read here and must be
re-examined, not silently assumed either way.

### 7.2 Code audit (parent read, not builder-reported)

`run_scripts` (lib.rs ~2294): the old partition (`sandbox_groups` +
`main_scripts`) and the two-phase run are DELETED. One loop over
`matching` — init scripts filtered by M108 contexts, kept in Vec
(registration) order — each run in its own realm as its own
executor call; page `entries` run after, on the main runtime only.
The rewritten comment states the WD §7.6.2 contract and names the
cross-session deviation. The `entries` binding at lib.rs:2313/2325
has no `mut` at either `#[cfg]` site — the mid-build `unused mut`
warning the builder reported is fixed; parent builds show only the
3 pre-existing warnings. `init_scripts.rs` has exactly 14
`#[test]`s; the 5 new ones (lines 232/261/283/304/325) have the
names the eval claims.

The equivalence claim (eval §4.2) is VERIFIED by code read:
`veyra_js::run_scripts` (executor.rs:319) groups entries by kind
(classic-plain group 0, module 1, defer 2, async 3) and, inside the
per-group loop, calls `let _ = runtime.drain_jobs();` after EVERY
entry (executor.rs ~418). All init entries are classic-plain group
0, so N single-entry calls run the same scripts in the same order
with the same per-script microtask drain as one N-entry slice —
the one-at-a-time change is semantically identical. Error merge is
chronological (init errors in registration order, then page
errors), verified at lib.rs ~2425–2432.

The gate script (`puppeteer-run-scripts-order-bidi.mjs`) was read
in full: its 8 checks are exactly the eval §4.1 table
(order-main-last, order-sandbox-last, interleave "tabc",
sandbox-order, main-interleave, sandbox-interleave, page-after,
realm). Assertions (1)+(2) together are the overturn proof: under
the old shape both would read "main".

### 7.3 Parent runs (own builds, own logs, `~/workspace/m115-logs-v/`)

- Builds debug + release: exit 0, warnings = the same 3
  pre-existing (`bindings.rs:884/905`, `observer.rs:215`).
- Gate 1 BiDi `puppeteer-run-scripts-order-bidi.mjs`: **8/8,
  exit 0** on the parent run.
- Engine `cargo test -p veyra-engine-api --test init_scripts`:
  **14/14**.
- Battery: default **1540/0**, realtext **1559/0 + 1 flake**
  (1559 passed, 1 failed as-run — see below), nodefault **1540/0**,
  stub **52/0**, TND **73/47**, fuzz **2000/2000** (slowest
  27,624 µs #0), M11 ✓✓, cross-check **4765/47**. Deltas are
  exactly +5/+5/+5 = the 5 new tests.
- The realtext failure is the standing flake
  `layout::tests::m12_probe_layouts_stay_out_of_phases` —
  isolated re-run passes in 0.01 s. Realtext effective **1560/0**.
- Regressions: **130/131 as-run → 131/131 effective**. The one
  failure is `playwright-wikipedia.mjs`, the standing goto-timeout
  flake; proof (release binary, 30 s timeout copy, deleted after):
  exit 0, goto 8,956 ms, bodyChars 146,729.
- Raw **11/11**, Gate 3 **23/23**, probes **11/11 both drivers**,
  old probe **3/3 as-run** (example 1,058 ms, hackernews 1,716 ms,
  wikipedia 9,058 ms, innerText 109,512, textContent 146,729).
- Suite 148 → **153**.

### 7.4 Deviations accepted

(1) Cross-SESSION order is GLOBAL registration order, not WD
session-major (eval §2.4): the engine stores scripts in one
engine-global `Vec<InitScript>` with no session owner. Identical
to the WD for the single-session case (Puppeteer = one session
per browser). Closing it needs session-scoped storage — M117.
(2) Chrome cross-world order probe still open (eval §2.2/§6).
(3) The BiDi gate is kept as a permanent regression
(regressions 130 → 131).

### 7.5 Notes

- The builder's report mentions one unexplained failed exec
  (exit 2). Nothing in the parent runs reproduced it; all parent
  runs are clean. Most likely the ls-after-delete pattern seen in
  M114, but it is NOT established — recorded, not explained away.
- The parent's own driver-copy step: the probe driver
  `run-probe.sh` does not exist in `m114-logs-v` (the modern
  probes ride inside the regression glob; the old probe is a
  direct `node playwright-probe.mjs` run). A background command
  that referenced it failed silently on that step; the old probe
  was run separately afterwards, 3/3 as-run. No numbers were
  lost — the probe step was re-done properly.
- This is a REAL behavior change, not a refactor: under the old
  shape a main script registered AFTER a sandbox script still
  won; now the later-registered script wins regardless of realm.
  Any client that depended on main-first ordering must be told.
