# M108 — `script.addPreloadScript` `contexts` scoping (BiDi) — `evaluateOnNewDocument` works

**Goal.** Close the M96 §2.8 pre-existing limitation: Puppeteer's
`page.evaluateOnNewDocument` can never succeed against Veyra
today, because it ALWAYS sends `contexts: [contextId]` and
Veyra rejects any `contexts` scoping. After M108, a preload
script registered for one tab runs on that tab's loads only —
and, critically, it RUNS at all (see §1.3: Puppeteer's
declaration is a non-invoked arrow function, which Veyra's
execute-as-script contract silently drops).

## §1. Audit facts (parent, code reads only)

### §1.1 Puppeteer 25.18.1 (pinned sources)

- `Page.evaluateOnNewDocument(pageFunction, ...args)`
  (`bidi/Page.js:563`) → `this.#frame.browsingContext
  .addPreloadScript(expression)` →
  `BrowsingContext.addPreloadScript`
  (`bidi/core/BrowsingContext.js:415`) → `Browser.addPreloadScript`
  (`bidi/core/Browser.js:238`) sends `script.addPreloadScript`
  with `{functionDeclaration, ...options, contexts: [this]}`
  — **exactly one context, the page's own tab id**. No
  `sandbox`, no `arguments`, no `userContext`.
- `evaluationExpression(fun, ...args)` (`bidi/Page.js:874`)
  returns `` `() => {${evaluationString(fun, ...args)}}` ``
  — a **non-invoked arrow function**. The args are baked
  into the arrow's body. The browser is expected to CALL it.
- `removeScriptToEvaluateOnNewDocument(id)` →
  `script.removePreloadScript`.

### §1.2 Veyra today

- `script.addPreloadScript` (`crates/veyra-bidi/src/dispatch.rs:2457`):
  rejects ANY `contexts` with `unsupported operation`
  ("preload scripts are global in Veyra (no per-context
  scoping)"); rejects non-`"default"` `userContext` with
  `no such browsing context`; otherwise registers globally
  via the actor. `script.removePreloadScript` (:2488):
  unknown id → `no such script`.
- Engine: `init_scripts: Vec<(String, String)>` is
  per-ENGINE, not per-tab (documented M21 deviation,
  `crates/veyra-engine-api/src/lib.rs:497`: "a script
  registered for one target also runs on other targets'
  documents"). `run_scripts` (:2061) runs on the ACTIVE tab
  (`self.browser.active_tab()`) and prepends ALL init
  scripts to the document's script queue (:2101); it is
  called from both navigation paths (:3332, :4600) AFTER
  `setup_js_for(active_tab.id)` — so at the run site the
  active tab IS the tab being loaded. Filtering by active
  tab id is sound.
- `EngineCommand::AddInitScript { source, reply }`
  (`crates/veyra-devtools/src/actor.rs:716`, arm :2504).
  CDP's `Page.addScriptToEvaluateOnNewDocument` uses the
  SAME command — global by design, and it works today
  because Playwright wraps functions as INVOKED expressions
  (`evaluationScript` in playwright-core 1.65.0:
  `` `(${source})(${argString})` ``).
- The M96 raw gate (`puppeteer-exceptions-bidi.mjs` (d))
  sends a BARE STATEMENT as the declaration:
  `functionDeclaration: "throw new Error('init-boom')"` —
  executed as a classic script, it throws, and exactly one
  `log.entryAdded` is recorded. That shape MUST keep
  passing (it is in the regression suite).

### §1.3 The second gap: Veyra never INVOKES the declaration

Veyra executes init scripts as classic scripts. A bare
statement runs; a function expression does not. Puppeteer's
declaration is `() => {...}` — evaluating it as a classic
script creates a function object and discards it. NOTHING
RUNS. So scoping alone is not enough: **M108 must also make
BiDi-registered preload scripts get CALLED**. The CDP
execute-as-script contract must stay untouched (Playwright
sends self-invoking sources over CDP — the two contracts
are different, and conflating them would break CDP).

## §2. Design

### §2.1 Engine: per-context init scripts + call-if-function for BiDi

- `init_scripts` becomes a list of records
  `{id, source, contexts: Option<Vec<u64>>, from_bidi: bool}`
  (`None` = global). `add_init_script(source, contexts,
  from_bidi)`; `remove_init_script(id)` unchanged (by id).
- `run_scripts` filters by the active tab's id at the run
  site: global scripts always run; scoped scripts run only
  when the active tab's id is in their list. Order is
  registration order within each class (globals and scoped
  interleave by registration order, as today — do NOT
  reorder globals before scoped or vice versa).
- **Invocation:** at the run site, a BiDi-registered
  (`from_bidi`) init script is EVALUATED and, if the
  completion value is a callable, INVOKED with no arguments.
  A CDP-registered script is executed as a classic script,
  exactly as today. This handles all three declaration
  shapes correctly: bare statement → evaluation runs/throws
  it (M96 shape preserved); arrow/function expression →
  evaluated to a function, then called; function
  declaration statement → evaluates to `undefined`, not
  called (record this: the WD expects a function expression;
  Puppeteer sends one).
- Errors from the evaluation AND from the invocation carry
  the same attribution as today (`init-script:<identifier>`
  filename, M96 `errors_staging` / `log.entryAdded`
  `javascript` surfacing). A throw in a BiDi preload script
  must surface exactly once, same as the M96 raw case.
- A scoped script registered for a tab that later closes
  stays registered (harmless: it matches no live tab);
  `removePreloadScript` still removes it. Record as a note,
  not a fix.

### §2.2 Actor

`EngineCommand::AddInitScript` gains
`contexts: Option<Vec<u64>>` and `from_bidi: bool`. The
CDP call site passes `None` + `false` (global,
execute-as-script — untouched). The BiDi call site passes
the parsed contexts + `true`.

### §2.3 BiDi: parse and validate `contexts`

- `contexts`: a list of context-id STRINGS. Each must parse
  as a tab id AND be a live tab (check via
  `list_targets` / `require_target`): unknown tab → `no
  such browsing context`; non-string or non-numeric entry →
  `invalid argument`; `contexts: []` → `invalid argument`
  (an empty scope matches nothing — verify against the WD
  text; if the WD says empty means "all", follow the WD
  and record it).
- `userContext`: keep the existing behavior (only
  `"default"` accepted). Both `contexts` AND `userContext`
  present: verify against the WD text and record the rule
  (builder: the WD's "add a preload script" steps — if the
  WD forbids the combination, reject with `invalid
  argument`; if it defines a precedence, follow it).
- `sandbox`: Puppeteer never sends it. Default position:
  REJECT with `unsupported operation` — Veyra has no
  separate sandbox globals, and for a preload script the
  sandbox IS the isolation guarantee (unlike an evaluate
  target, where M107's named-alias model is acceptable).
  Verify against the WD text; if the WD makes acceptance
  clearly right, accept + record + run in the main global
  with the deviation documented. Either way, record the
  reasoning in the eval.
- `arguments`: Puppeteer never sends it (args are baked
  into the expression). Default position: a present,
  non-empty `arguments` list → `unsupported operation`
  (channel values need a conversion layer — named
  follow-up). Empty/absent → fine. Verify against the WD.
- `functionDeclaration`: missing → `invalid argument`
  (existing). Non-string → `invalid argument` (existing
  shape — check the current code errors the same way).

### §2.4 Non-goals

CDP behavior change (global, execute-as-script — the M96
CDP gate must keep passing untouched); `arguments` channel
support; preload-script `sandbox` isolation (see §2.3 —
rejected honestly); per-user-context script storage (Veyra
has one user context); script persistence across server
restarts (none today, none added).

## §3. Gates

### Gate 1 — Puppeteer BiDi (the headline)

New `crates/veyra-bidi/tests/client/puppeteer-preload-contexts-bidi.mjs`
(two tabs, one fixture server):

1. On page A: `page.evaluateOnNewDocument(() => {
   window.__injected = 42; })` → goto → `window.__injected
   === 42`.
2. Same registration does NOT leak to page B (different
   tab): goto B → `window.__injected === undefined`.
3. `removeScriptToEvaluateOnNewDocument(id)` → goto A
   again → `undefined`.
4. Script persists across loads of the same context: goto A
   twice → still 42 both times (before the removal in (3)
   — order the steps so (4) precedes (3)).
5. Args: `page.evaluateOnNewDocument((x) => {
   window.__arg = x; }, 7)` → goto → `window.__arg === 7`
   (proves the arrow is CALLED — the args live inside the
   arrow body and only run on invocation).
6. A second `evaluateOnNewDocument` on page B with a
   different value → B gets its own, A keeps its own.
7. Throwing preload script via Puppeteer:
   `evaluateOnNewDocument(() => { throw new Error('pptr-boom'); })`
   → next load → exactly one `javascript` `log.entryAdded`
   for it (M96 surfacing, now drivable from Puppeteer —
   closes the M96 §2.8 limitation). First choice of
   assertion: `page.on('pageerror')`; if that route does
   not deliver, assert via the BiDi log events and record
   which route the gate uses.

### Gate 1 — raw BiDi (the command + the scoping)

New `crates/veyra-bidi/tests/client/raw-preload-contexts-bidi.mjs`
(raw WebSocket client):

1. `addPreloadScript` with `contexts: [tab1]` (bare
   statement `window.__raw1 = 1;`) → runs on tab1's loads,
   not tab2's.
2. `addPreloadScript` without `contexts` → runs everywhere
   (global — the existing behavior, preserved).
3. `addPreloadScript` with a function-expression declaration
   (`() => { window.__fn = 2; }`) → runs (invocation path).
4. Unknown context in `contexts` → `no such browsing
   context`.
5. `contexts` with a non-string entry → `invalid argument`.
6. `sandbox` present → `unsupported operation` (per §2.3
   default; if the builder's WD check overturns this, the
   step asserts the overturned behavior instead and the
   eval says why).
7. Non-empty `arguments` → `unsupported operation` (per
   §2.3 default; same overturn rule).
8. `userContext: "default"` → accepted (global);
   `userContext: "other"` → `no such browsing context`
   (existing behavior).
9. `removePreloadScript` → stops running; unknown id →
   `no such script` (existing behavior).

### Gate 2 — unit tests + battery + fuzz + M11

- Engine unit tests for the scoping filter + the
  call-if-function rule (register global + scoped scripts,
  run on tab A vs tab B; arrow-expression invoked, bare
  statement executed, function-declaration statement not
  re-invoked). Put them where the engine's init-script
  tests live — if there is no existing seam, add a focused
  test module and record where.
- BiDi-crate unit tests for the `contexts` parsing
  (unknown tab, non-string entry, empty list, both
  `contexts` + `userContext` per the WD rule found).
- Battery: +N new tests, TND **73/47** must not move (the
  M106 "68" was a miscount — M107 §7.2, the true baseline
  is 73), fuzz 2000/2000, cross-check 4612 + 3N, M11 ✓✓.
- Regressions 119/119, raw 11/11 (raw-preload-contexts
  joins the named raw runs), Gate 3 23/23, probes 11/11
  both, old probe 3/3. Suite 117 → **119**.

## §4. Deviations / open questions for the builder to settle in the eval

1. The WD's "add a preload script" steps — exact wording
   for: empty `contexts`, `contexts` + `userContext`
   together, `sandbox`, `arguments`. Record the section.
2. The invocation seam: where evaluate-then-call lives
   (engine `run_scripts` vs a new init-script runner) and
   how the `from_bidi` flag flows. If the builder finds a
   cleaner seam than §2.1 (e.g. wrapping at registration
   with a parse check), it must show the M96 bare-statement
   shape still passes and record the choice.
3. Whether a `function` DECLARATION statement (not
   expression) should be invoked — the plan says no
   (evaluates to `undefined`); if the WD says otherwise,
   follow the WD.
4. Interleaving: if the builder's filter changes the
   relative order of global vs scoped scripts, that is a
   behavior change — record it; the plan requires
   registration order preserved.

## §5. Deliverables

- Code + engine unit tests + BiDi unit tests + the two
  Gate 1 scripts above.
- `docs/PRELOAD_CONTEXTS_EVALUATION.md` §§0–6 (§7
  placeholder untouched, parent only).
- Logs in `~/workspace/m108-logs/` (copy ALL four drivers
  from `~/workspace/m107-logs-v/`, update the hardcoded `L=`
  in EVERY one FIRST, then diff all of them against the
  previous milestone's).
- No edits to GOAL.md / ENGINE_DECISIONS.md / ARCHITECTURE.md /
  ROADMAP.md / COMPATIBILITY.md / MEMORY.md (parent wrap-up).
