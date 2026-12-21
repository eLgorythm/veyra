# M116 PLAN — First-use tax: measure, then decide (lazy vs pre-create)

Chain item after M115 (El: "Lanjut selesaikan sisa m111/m112",
2026-11-21 20:48 WIB — one milestone at a time, parent verifies
each). Audit notes: `~/workspace/m113-logs-v/m116-audit-notes.md`
(parent, during M113 regressions). Eval doc to write:
`docs/FIRST_USE_TAX_EVALUATION.md`.

## §1. The question

M107 measured the first isolated-realm call at ~280–340 ms
(later calls ~20 ms): the first `ensure_sandbox_runtime` (fresh
Boa Context + `install_globals` + module loader) happens INSIDE
the first evaluate/callFunction command path. M107 §7.5 named an
alternative, not taken: pre-create sandbox runtimes at navigation
so the first evaluate is cheap — at the cost of paying creation
upfront for every registered sandbox on every navigation, even
ones the client never uses again.

**What changed since M107: M111 measured sandbox first-use at
only 23–28 ms** — the runtime-per-sandbox split already shrank
the tax ~10x. The alternative may now be worth ~25 ms per
sandbox. This milestone is a MEASUREMENT FIRST, then a decision
with numbers, not opinions. The likely outcome is NO-WIN /
keep-lazy — and that is a legitimate, complete outcome for this
milestone, with the measurement as the deliverable.

## §1.1 Mechanism (per audit notes — verify line numbers against current source)

- `learn_sandbox_event` (dispatch.rs:678): on first sight of a
  `{context, sandbox}` pair, the sandbox is registered and a
  `script.realmCreated` event rides along with the command's
  response. A known sandbox returns `None` (no second event).
- Navigation RELEASES main + ALL sandbox runtimes, then
  `force_collect` (M111). `ContextsRecreated`
  (dispatch.rs:3645) emits one destroy+create pair per
  registered sandbox (stable realm ids, registration order) —
  but these are EVENTS only; no runtime is created there.
  Runtimes are re-created lazily on first use
  (`ensure_sandbox_runtime`, lib.rs:1671) or eagerly by
  `run_scripts` for sandboxed init scripts (M111 Tier 2, now
  registration-order interleave per M115).
- So the alternative's implementation, IF it wins, is: at
  navigation (ContextsRecreated handling / the navigation path),
  call `ensure_sandbox_runtime` for every sandbox registered
  for that tab — NOT just emitting the events (they already
  fire).

## §2. Measurement protocol (DO THIS FIRST, before any engine change)

Measure in the current world, on the debug binary the gates use
and the release binary for the anchor numbers — same-session A/B
where it matters, and report both:

1. **First-evaluate latency in a KNOWN sandbox after a
   navigation** (sandbox learned before the navigation, e.g.
   via a preload script or a pre-navigation evaluate; then
   navigate; then evaluate in the same sandbox). Expect ~25 ms
   per M111. Measure the median of ≥5 runs.
2. **Navigation time with N registered sandboxes** (N = 0, 1,
   3) — the cost the alternative would pay upfront on EVERY
   navigation. Use the same goto shape as the M93 harness
   (chained timestamps) so the number is comparable.
3. **First-evaluate latency in a NEW sandbox name** (never
   seen before): this still pays first-use under EITHER design
   — measure it so the gate below is honest about what the
   alternative does NOT fix.
4. **A never-used sandbox's cost**: a sandbox with no preload
   script and no evaluate — under the alternative it still pays
   creation at navigation. Quantify per-sandbox creation cost
   (one `ensure_sandbox_runtime` call, timed in isolation).

## §3. Decision rule (numbers, not opinions)

- If measurement (1) is already ≲30 ms AND measurement (2)
  shows the alternative would add ~25 ms × registered
  sandboxes to every navigation: **close as NO-WIN / keep
  lazy**. No engine change. The milestone is DONE when the
  measurement + the reasoning are written in the eval doc, the
  gate scripts below exist and pass on the CURRENT (unchanged)
  engine, and the docs are wrapped up (ED/ARCH/ROADMAP/
  COMPATIBILITY + MEMORY + goal entry) exactly like a shipped
  milestone.
- If measurement (1) is materially worse than M111's 23–28 ms
  (say ≥100 ms) AND the alternative's navigation cost is less
  than the saved first-call latency for the common case (1–2
  registered sandboxes): **implement pre-create at navigation**
  (§1.1), then re-run the whole gate suite below.

## §4. Gates (both outcomes)

Gate 1 (BiDi, Puppeteer, new
`crates/veyra-bidi/tests/client/puppeteer-first-use-bidi.mjs`,
kept as a permanent regression either way):

1. (known-fast) Known sandbox, first evaluate after navigation:
   report the ms; PASS iff <50 ms.
2. (new-pays) New sandbox name, first evaluate: report the ms;
   PASS iff a `realmCreated` for it is observed AND the evaluate
   succeeds (it pays first-use — the assertion is that it WORKS
   and the realm event rides along, not that it is fast).
3. (nav-cost) Navigation with 1 registered sandbox vs 0:
   report both goto ms; PASS iff the delta is < the
   first-evaluate saving from (1) — or, on the NO-WIN outcome,
   PASS iff the delta is ~0 (no pre-create happening).
4. (unused-cost) A sandbox registered but never evaluated:
   after navigation, no runtime creation cost is observable in
   the navigation time (NO-WIN outcome) — or, on the
   pre-create outcome, the cost is measured and reported.
5. (iso) Sandbox global still invisible in main after the
   navigation (M111 isolation holds).

Engine tests (new, in `crates/veyra-engine-api/tests/` or the
appropriate crate): a test that times `ensure_sandbox_runtime`
creation in isolation (assert it completes; report the ms in
the eval — do NOT gate on an absolute number in the unit test,
the machine varies), plus a test that `ContextsRecreated`
emits destroy+create per registered sandbox WITHOUT creating a
runtime (NO-WIN outcome) — or WITH creating one (pre-create
outcome).

## §5. Non-goals

- No change to `learn_sandbox_event` / realm-id stability.
- No change to `run_scripts` eager creation for sandboxed init
  scripts (M111 Tier 2 / M115 order).
- No fault isolation, no per-tab processes (parked).
- No change to the M107 `createRealm` extension semantics.

## §6. Risks / deviations to record

- Timing numbers are load-sensitive on this VM (other chats
  share it; ~1.5 shared CPU). Same-session A/B is the gold
  standard; a single absolute number proves nothing — report
  medians + the spread, and re-run if the numbers look
  bimodal.
- If the NO-WIN outcome holds, say so plainly in the eval §7:
  "M116 closes as NO-WIN — the tax M107 measured is already
  gone (23–28 ms), and pre-creating would cost more than it
  saves." Do NOT invent a win.
- The builder's first gate run must be on a FRESH workspace
  build (debug + release) — the M59/M114 stale-binary lesson.

## §7. Files

- Plan: this file. Eval: `docs/FIRST_USE_TAX_EVALUATION.md`
  (§§0–6 builder, §7 parent).
- Gate: `crates/veyra-bidi/tests/client/puppeteer-first-use-bidi.mjs`.
- Logs: `~/workspace/m116-logs/` (builder), parent verifies
  with own runs in `~/workspace/m116-logs-v/`.
