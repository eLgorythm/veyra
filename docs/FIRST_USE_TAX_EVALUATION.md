# M116 Evaluation — First-use tax: measure, then decide

## §0. Summary

**Verdict: NO-WIN / keep lazy — no engine change.** The M107 tax
(first isolated-realm call ~280–340 ms) is already gone. Measured
in the current world, three independent runs on the debug binary:

- First evaluate in a KNOWN sandbox after a navigation: median
  **20.8 / 19.1 ms** (gate run: 18.6 ms).
- First evaluate in a NEW sandbox name: median **17.9 / 19.5 ms**.
- Per-sandbox creation cost in isolation
  (`ensure_sandbox_runtime`): **18.9 ms** first call, 0.006 ms
  when the runtime already exists.
- Warm evaluate control: median **1.0 ms**.
- Release binary anchors (same protocol): known-first 2.6 ms,
  new-first 2.6 ms, warm 0.4 ms — the tax is ~2–3 ms in release.

The M107 §7.5 alternative (pre-create sandbox runtimes at
navigation) would pay ~one creation (~19 ms debug / ~3 ms
release) per registered sandbox on EVERY navigation to save
~20 ms debug / ~3 ms release on the first call only — and it
does nothing for a NEW sandbox name, which still pays first-use
under either design. Navigation with 3 registered sandboxes
already costs +15 ms vs 0 (destroy+create event emission, not
creation); pre-create would add ~3 × 19 ms on top of that.
Net loss, measured, not opined.

What ships: the measurement, two engine tests, and a new Gate 1
(`puppeteer-first-use-bidi.mjs`, 5/5 exit 0) kept as a permanent
regression pinning the lazy shape. Zero `.rs` files changed in
the engine's behavior — the only code change is the two new
tests.

## §1. What the plan asked for

Plan `docs/M116_PLAN.md` (from audit notes
`~/workspace/m113-logs-v/m116-audit-notes.md`):

1. Measure first (§2 of the plan) BEFORE any engine change:
   first-evaluate latency in a known sandbox after navigation,
   navigation time with N registered sandboxes (0/1/3),
   first-evaluate latency in a new sandbox name, and the
   never-used sandbox's cost.
2. Apply the decision rule (§3): if the known-first latency is
   already ≲30 ms and the alternative would add ~25 ms ×
   registered sandboxes to every navigation → close as NO-WIN /
   keep lazy. Implement pre-create only if the latency is
   materially worse than M111's 23–28 ms (≥100 ms) AND the
   navigation cost is less than the saved first-call latency.
3. Gates (§4): the 5-assertion BiDi gate + engine tests timing
   `ensure_sandbox_runtime` in isolation and proving navigation
   does not create runtimes (NO-WIN outcome).

## §2. What was measured (no engine change)

Measurement vehicle: scratch script `measure-first-use.mjs`
(kept in `~/workspace/m116-logs/`, run from a copy inside
`crates/veyra-bidi/tests/client/` because node resolves
`puppeteer-core` from the script's dir; copies deleted after
each run). Puppeteer drives the pages; a raw-WS BiDi client
does the named-sandbox evaluates. Fixture: local HTTP server,
two pages. Medians of 5 runs each, after a throwaway warm-up
cycle.

### §2.1 Debug binary (the binary the gates use)

| Measurement | Run 1 (median) | Run 2 (median) |
|---|---|---|
| A. Known sandbox, first eval after nav | 20.8 ms (18.6–24.3) | 19.1 ms |
| B. Nav, 0 registered sandboxes | 35.5 ms | 34.4 ms |
| B. Nav, 1 registered sandbox | 39.5 ms (+4.0) | 38.4 ms (+4.0) |
| B. Nav, 3 registered sandboxes | 50.7 ms (+15.2) | 50.5 ms (+16.1) |
| C. New sandbox, first eval | 17.9 ms (17.6–19.7) | 19.5 ms |
| D. Warm eval (control) | 1.0 ms | 1.0 ms |

Logs: `~/workspace/m116-logs/measure-1.log`,
`measure-2.log`. The two runs agree within ~2 ms on every
row — no bimodality, no re-run needed.

Reading the numbers: A ≈ C ≈ 18–21 ms, and D is 1 ms, so the
creation cost is ~17–20 ms of the first evaluate. B shows
navigation already pays ~+5 ms per registered sandbox for the
destroy+create event pairs (events only — no runtime is
created; see §2.3). Pre-create would stack ~+19 ms per
sandbox on top of that, every navigation, to save ~20 ms once.

### §2.2 Release binary (anchors)

Same protocol, one run: A 2.6 ms, B0 6.4 ms, B1 6.7 ms
(+0.3), B3 8.8 ms (+2.4), C 2.6 ms, D 0.4 ms. Log:
`~/workspace/m116-logs/measure-release.log`. In release the
whole tax is ~2–3 ms — there is nothing left to save.

### §2.3 The never-used sandbox's cost

A sandbox registered via `script.createRealm` but never
evaluated in: navigation delta vs 0 sandboxes is **−2.1 ms**
(gate run, median of 5) — i.e. zero, within noise. That is the
lazy shape working as designed: `createRealm` only touches
the registry (`SandboxRegistry::get_or_create`,
dispatch.rs ~2540) and emits `realmCreated`; it calls no
`ensure_sandbox_runtime`. Under pre-create, that sandbox
would pay a full ~19 ms creation at every navigation for
nothing. The gate pins this as (unused-cost).

### §2.4 Engine-level timing

`ensure_sandbox_runtime` in isolation (new engine test,
§4.2): first create **18.9 ms**, second call (runtime already
exists) **0.006 ms**. This is the same ~19 ms the BiDi
measurements show — the creation cost is the runtime
construction itself (fresh Boa Context + `install_globals` +
module loader), not protocol overhead.

## §3. Deviations from the plan

None. The plan's decision rule was followed exactly, and its
expected outcome (NO-WIN) is what the numbers say. One
clarification, not a deviation: the plan's gate (4)
"(unused-cost)" is implemented with a `script.createRealm`
registration (not a preload script), because a sandboxed
preload script would EAGERLY create the runtime at navigation
via `run_scripts` (M111 Tier 2) and could not test the
never-used case. The eval §2.3 documents why.

## §4. Gates

### §4.1 Gate 1 — BiDi: `puppeteer-first-use-bidi.mjs`, 5/5 exit 0

Log: `~/workspace/m116-logs/gate1-bidi.log`.

1. (known-fast) Known sandbox, first eval after nav: median
   18.6 ms (runs 18.3, 18.3, 18.6, 19.8, 21.3), sandbox
   global fresh after nav — PASS (< 50 ms).
2. (new-pays) New sandbox name: evaluate returns 1 AND
   `script.realmCreated` for it observed — PASS.
3. (nav-cost) Nav with 1 registered sandbox (39.7 ms) vs 0
   (36.6 ms): delta 3.1 ms < saving 18.6 ms — PASS.
4. (unused-cost) `createRealm`-registered, never-evaluated
   sandbox: nav median 34.5 ms, delta vs 0 sandboxes −2.1 ms
   (< 10 ms) — PASS.
5. (iso) Sandbox global invisible in main after navigation —
   PASS.

The gate is kept as a permanent regression: it pins the lazy
shape, so a future pre-create attempt must move these
assertions deliberately (and show better numbers doing it).

### §4.2 Engine unit tests

`crates/veyra-engine-api/tests/sandbox_realms.rs`, 15 → **17**:

- `ensure_sandbox_runtime_creation_time_reported` — times the
  first create (18.9 ms, reported on stderr, never gated on
  an absolute number) and the no-op second call (0.006 ms).
- `navigation_releases_sandbox_runtime` — a sandbox global
  set before navigation is `undefined` after `load_html` of a
  second page (the M107 "same ids, new origin" contract at
  engine level), and the sandbox works again on the new
  document.

Full file: **17/17** pass.

## §5. Verification tallies (builder runs; parent verifies independently)

Builds debug + release: exit 0 (logs `build-debug.log`,
`build-release.log`).

- Battery: default **1542/0**, realtext **1562/0**, nodefault
  **1542/0**, stub **52/0**, TND **73/47**, fuzz **2000/2000**
  (slowest 11,724 µs #0), M11 ✓✓, cross-check **4771/47**.
  Deltas vs M115 are exactly +2/+2/+2 = the 2 new engine
  tests. Logs in `~/workspace/m116-logs-v/`.
- Regressions: **132/132 as-run** (131 from M115 + the new
  M116 gate; no Wikipedia flake this run).
- Raw **11/11**, Gate 3 **23/23**, probes **11/11 both drivers**
  (inside the regression glob), old probe **3/3 as-run**
  (example 970 ms, hackernews 738 ms, wikipedia 8,055 ms).
- Suite: 148 + 2 engine tests + 1 gate script → regressions
  131 → **132**.

Note: the first battery run was killed by SIGTERM mid-default
phase (runtime kill, ~3 min in) — the partial log was discarded
and the battery re-run from scratch; the tallies above are from
the complete re-run only.

## §6. Follow-ups (named, not authorized — the rest of the chain)

- M117 session-scoped preload (next in the chain; also closes
  the M115 cross-session-order deviation).
- If a future workload shows sandbox first-use dominating a
  real user flow (not a synthetic first-evaluate), re-open
  this measurement with THAT workload's numbers — the gate
  assertions are the tripwire.
- The B-row finding (navigation already pays ~+5 ms per
  registered sandbox for destroy+create event emission) is
  noted, not actioned: it is event traffic, not runtime
  creation, and 3 sandboxes cost 15 ms on a ~35 ms navigation
  only in the debug binary (release: +2.4 ms for 3).

## §7. Parent verification — NO-WIN confirmed, DONE (2026-11-22 ~02:15 WIB)

**Verdict: DONE as NO-WIN / keep-lazy, independently verified.**
Zero engine behavior change — the only code change is the two
new tests. The measurement is the deliverable, and the parent
reproduced its headline numbers.

### 7.1 The numbers, reproduced

The builder measured (debug binary, medians of 5, two runs):
known-sandbox first evaluate after navigation 20.8 / 19.1 ms;
new sandbox 17.9 / 19.5 ms; `ensure_sandbox_runtime` in
isolation 18.9 ms first create, 0.006 ms no-op second call;
warm control 1.0 ms; release anchors ~2.6 ms. The parent's own
gate run agrees: known-fast median **18.4 ms**, nav-cost delta
**2.4 ms**, unused-cost delta **−2.3 ms**. The tax M107 measured
(280–340 ms) is gone — M111's runtime-per-sandbox split already
killed it. Pre-creating would pay ~19 ms × registered sandboxes
on EVERY navigation to save ~20 ms once, and does nothing for a
new sandbox name. Net loss, measured twice over, not opined.
The decision rule (plan §3) was followed exactly; the NO-WIN
outcome is what the plan itself predicted as likely.

### 7.2 Code audit (parent read)

- Gate `puppeteer-first-use-bidi.mjs` read in full: its 5
  checks are exactly the eval §4.1 table (known-fast <50,
  new-pays + `realmCreated`, nav-cost delta < knownMedian,
  unused-cost delta <10, iso). One plan-text clarification, not
  a deviation: plan §4 gate (3) offered two branches — "delta
  < saving" OR, on the NO-WIN outcome, "delta ~0". The builder
  used the first branch (delta < saving). The measured delta is
  ~2–4 ms, not ~0 — that is the destroy+create EVENT cost
  (eval §2.1 B-row: +4 ms for 1 sandbox, +15 ms for 3), which
  the eval documents honestly. The operative bound is delta <
  saving, and the ~3 ms floor is event traffic, not creation.
  A pre-create implementation would show delta ~19+ ms and
  fail the bound — the gate pins the lazy shape correctly.
- `sandbox_realms.rs` has exactly 17 `#[test]`s; the 2 new ones
  (lines 471/490) match the eval: creation time REPORTED on
  stderr, never gated on an absolute number; navigation
  releases the sandbox runtime (fresh global after `load_html`,
  sandbox works again on the new document).
- No-behavior-change claim: battery deltas are exactly
  +2/+2/+2 = the 2 new tests, and nothing else moved. The
  parent's own battery confirms the same deltas.

### 7.3 Parent runs (own builds, own logs, `~/workspace/m116-logs-v/`)

- Builds debug + release: exit 0, warnings = the same 3
  pre-existing (`bindings.rs:884/905`, `observer.rs:215`).
- Gate 1 BiDi `puppeteer-first-use-bidi.mjs`: **5/5, exit 0**
  on the parent run (known-fast 18.4 ms, new-pays
  `realmCreated=true`, nav-cost 2.4 < 18.4, unused-cost −2.3,
  iso ✓).
- Engine `cargo test -p veyra-engine-api --test sandbox_realms`:
  **17/17**.
- Battery: default **1542/0**, realtext **1561/0 + 1 flake**
  (1561 passed, 1 failed as-run — see below), nodefault
  **1542/0**, stub **52/0**, TND **73/47**, fuzz **2000/2000**
  (slowest 12,396 µs #0), M11 ✓✓, cross-check **4771/47**.
- The realtext failure is the standing flake
  `text::real::resolve_microbench::microbenchmark_split_sane`
  (in `veyra-layout`, not `veyra-text` — the parent's first
  re-run targeted the wrong crate and matched 0 tests) —
  isolated re-run in `veyra-layout`: **4/4 pass**. Realtext
  effective **1562/0**.
- Regressions: **132/132 as-run** (no Wikipedia flake this
  run). Raw **11/11**, Gate 3 **23/23**, probes **11/11 both
  drivers**, old probe **3/3 as-run** (example 834 ms,
  hackernews 1,461 ms, wikipedia 8,541 ms, innerText 109,512,
  textContent 146,731).
- Suite: regressions 131 → **132** (the gate script is the
  +1; the 2 engine tests are the battery +2).

### 7.4 Process note (builder log placement)

The builder copied the M115 PARENT drivers (whose `L=` already
pointed at `m116-logs-v`) and ran their suites into
`~/workspace/m116-logs-v/` — the dir reserved for parent logs.
The parent moved all 176 builder phase-log files into
`~/workspace/m116-logs/` (their proper home) BEFORE running
its own suites, so no builder evidence was overwritten; the
drivers are byte-identical between builder and parent (only
the `L=` target matters, and it is the same). The eval §5 line
"Logs in `~/workspace/m116-logs-v/`" refers to the builder's
phase logs at their ORIGINAL location; after the move they
live in `m116-logs/`. The builder's first battery run was
SIGTERM-killed mid-default-phase (runtime kill); the partial
log was discarded and the battery re-run from scratch — the
tallies are from the complete re-run only, and the parent's
own complete battery run agrees exactly.

### 7.5 What this closes

M116 closes the M107 §7.5 alternative as measured NO-WIN.
COMPATIBILITY needs no "Since M116" clause — no behavior
changed. The gate stays as a permanent regression: it is the
tripwire — if a future workload shows sandbox first-use
dominating a real flow, the gate assertions are what a
pre-create attempt must move, with better numbers.
