# M115 PLAN — Pin the `run_scripts` main-vs-sandboxed order

## §0. Goal

Close the M111 §2.5 named follow-up: the relative order of
main-realm and sandboxed init scripts at navigation is
currently UNPINNED ("Main vs sandboxed relative order is NOT
pinned" — lib.rs:2294 comment). The order is OBSERVABLE
through the shared DOM (two realms writing `document.title`
— last writer wins; today main wins), so an unpinned order
is an untestable contract. After M115 the order is a pinned,
gated contract: **sandboxed init-script groups run first
(grouped by sandbox, first-seen order, registration order
within), then the main run (main init scripts prepended +
page scripts)** — i.e. pin the CURRENT order. No behavior
change.

## §1. Audit facts (parent-verified, 2026-11-21)

### §1.1 Current behavior (lib.rs:2294 `run_scripts`)

At navigation, init scripts are partitioned by sandbox:
- Sandboxed groups run EAGERLY in their sandbox runtimes
  (created here — a lazy runtime would miss navigation-time
  execution), grouped by sandbox in first-seen order, in
  registration order among themselves.
- THEN the main run carries the main init scripts
  (prepended) + the page's own scripts.
- Sandboxed outcomes merge into the returned outcome
  (ran/errors/module counts), sandboxed errors first.

### §1.2 Why pinning the current order is the defensible choice

- There is NO global registration order across realms to
  interleave by: scripts come from different BiDi sessions
  (and CDP), each with its own registration sequence, so
  "registration order across realms" is not even
  well-defined. Option (b) from the audit notes (interleave
  by registration order) would invent an ordering the
  inputs do not carry.
- The current order is the only order the engine has ever
  shipped, and no driver has ever observed another one
  from Veyra — pinning it changes nothing observable.
- **The builder MUST still verify the premise before
  building (§1.3):** if the WD or Chrome pins a DIFFERENT
  cross-realm order, the plan's choice is wrong and the
  builder implements what the spec/browser pins instead,
  recording the overturn in the eval §2. The check is a
  real audit step, not a formality.

### §1.3 What the builder checks first (before writing code)

- The WD text for `script.addPreloadScript`: does it pin
  cross-realm init-script order? (Expectation: no — each
  realm's scripts run before that realm's page scripts;
  cross-realm order is implementation-defined. Verify from
  the WD text, don't assume.)
- What real browsers observably do for Puppeteer
  `evaluateOnNewDocument` in an isolated realm vs the main
  realm. If Chrome's order is observable and consistent
  AND differs from Veyra's, matching Chrome is the honest
  target — the builder says so in the eval and implements
  THAT order. If it is not pinned anywhere, option (a)
  stands.
- M108's main-realm interleave rule: check that sandboxed
  groups preserve registration order among themselves
  (audit notes say yes) and that the main run still does
  (M108) — both become pinned assertions in §4.3.

## §2. Design

### §2.1 The pinned contract

At every navigation, in this exact order:
1. Sandboxed init-script groups, grouped by sandbox in
   first-seen order; within a group, registration order.
   Each group runs EAGERLY in its sandbox runtime (created
   on demand here).
2. The main run: main init scripts (registration order,
   prepended) + the page's own scripts.

Consequences, all pinned by tests (§4): with a main script
and a sandboxed script both writing `document.title`, the
title is the MAIN script's value (main runs last, wins);
with two sandboxes A (registered first) and B both writing
the title and no main script, the title is B's value (B's
group runs last among sandboxes); within one realm,
registration order decides the winner.

### §2.2 What changes, what does not

- The code change is the COMMENT plus the tests: the
  execution shape in `run_scripts` already does exactly
  this. If the code already matches the contract, the
  milestone is a pinning + gating milestone, and the eval
  says so honestly (no behavior change — the diff is a
  comment and tests). Do NOT refactor `run_scripts` to
  "look" like a change.
- The comment at lib.rs:2294 is rewritten to state the
  pinned contract (replacing "NOT pinned").
- CDP needs no measurement: CDP init scripts are
  main-realm only (`addScriptToEvaluateOnNewDocument`),
  so there is no cross-realm order question on the CDP
  path. State this in the eval §2; do not build a CDP
  gate for it.
- Out of scope: session-scoped preload storage (M117 —
  the ownership question is separate from the order
  question); module identity across realms; anything
  about WHEN scripts run relative to page scripts within
  a realm (already pinned by M108/M111).

## §3. Semantics (what the gates prove)

- After a navigation with a main preload writing title
  "main" and a sandboxed preload writing title "sbx",
  `document.title === "main"`.
- With sandboxes A then B (registration order) both
  writing the title and no main script,
  `document.title === "b"`.
- Within one realm, two scripts writing the title in
  registration order: the later-registered one wins
  (main realm — M108's rule, re-pinned here; sandboxed
  realm — same rule, newly pinned).
- Page scripts still run AFTER all init scripts in
  every realm (the M111 Tier 2 shape is unchanged).

## §4. Gates

### §4.1 Gate 1 — BiDi (new script)

New `crates/veyra-bidi/tests/client/puppeteer-run-scripts-order-bidi.mjs`
(Puppeteer main + raw-WS BiDi for the sandboxes; local HTTP
fixture). Assertions (5):
1. (main-wins) Main preload writes title "main", sandbox
   preload writes "sbx" → after navigation,
   `document.title === "main"`.
2. (sandbox-order) Sandboxes A then B write "a"/"b", no
   main preload → after navigation, `document.title === "b"`.
3. (main-interleave) Two main preloads write "m1"/"m2" →
   title is "m2" (registration order, M108 re-pinned).
4. (sandbox-interleave) Two preloads in the SAME sandbox
   write "s1"/"s2" → title is "s2".
5. (page-after) A page script writing the title after
   navigation beats every init script (title is the page
   script's value) — proves init scripts still run before
   page scripts in every realm.
Log: `~/workspace/m115-logs/gate1-bidi.log`.

### §4.2 Engine unit tests

The builder finds the existing `run_scripts` test home
(`crates/veyra-engine-api` tests) and adds order
assertions at that level: a main init script + a sandboxed
init script both writing the title, assert the main value
wins; two sandboxes, assert the later-registered group
wins. The exact test names and count go in the eval §4 —
the count must move the battery by exactly the number of
new tests added, and the eval §5 must reconcile the
battery delta against that number.

### §4.3 Regressions

No new regression script is required (the BiDi gate is a
milestone gate, not a regression — the M112 testcap
pattern applies only to testing-owned gates). Expected
regressions count stays **130**. If the builder judges
the gate stable enough to keep, name it
`puppeteer-*.mjs` so it joins the glob and record the
new count (131) in the eval §5.

## §5. Verification (parent, standard)

Own builds (debug + release) → Gate 1 BiDi (§4.1) →
engine unit tests (§4.2) → battery (must move by EXACTLY
the new-test count; M11 hashes must not move) →
regressions → raw → Gate 3 → probes (modern 11/11 both,
old probe).

## §6. Follow-ups (named, not authorized — the rest of the chain)

- First-use-tax alternative (audit notes in
  `~/workspace/m113-logs-v/m116-audit-notes.md`).
- Session-scoped preload-script storage (audit notes in
  `~/workspace/m113-logs-v/m117-audit-notes.md`).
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
