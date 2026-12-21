# M90 Plan — Warm-goto teardown deferral

## §0. What this milestone is

M72 §6 rec 2, the biggest lever for the Playwright use case: **defer or
soften the per-navigation JS-runtime teardown**. On a warm same-tab
re-navigation, the old runtime's teardown dominates the goto — M72
measured it as the #1 cause on repeat goto (46.30 ms release, 90.4% of
warm heavy-sub goto; see §0.1 for the number discrepancy). The teardown
is paid on EVERY same-tab re-navigation, so scripts that do many gotos
pay it every time.

**Measure first. A measured no-win is a live outcome** (M76/M77
precedent): if no deferral variant moves warm goto, revert to the
baseline tree and report MEASURED NO-WIN with the numbers. Do not ship
a change that only moves the cost somewhere unmeasured.

## §0.1 The number discrepancy (parent audit)

Two figures circulate for the same M72 finding and they disagree:

- `docs/GOTO_LATENCY_EVALUATION.md:172` (the eval's own table):
  **46.30 ms, 90.4%** of warm heavy-sub goto.
- The project summary's M72 line: **43.28 ms, 90.8%**.

Both may be honest cuts of different samples (the eval's table vs a
warm−cold subtraction). **Do not trust either as the gate.** The
builder re-baselines with the current harness (§2.1) and the gate is a
relative improvement on the re-measured warm-goto teardown, not on
either absolute.

## §0.2 The teardown path (parent audit, verified from the repo)

`Engine::setup_js_for` (`crates/veyra-engine-api/src/lib.rs:1069`),
Phase 2:

1. `self.js_runtimes.remove(&tab_id)` — takes the old `TabJs` out.
2. `old.runtime.release_document()` (`veyra-js/src/runtime.rs:1426`) —
   cheap: resets `HostState` to default, clears console logs and
   script errors. Breaks the Rust-side cycle.
3. The old runtime drops at the end of the match arm.
4. `veyra_js::force_collect()` (lib.rs:1161) — **full Boa heap
   collection, synchronous, on the navigation path.** This is the
   expensive step.

There is a SECOND `force_collect()` call site, `Engine::drop_tab_js`
(lib.rs:835, tab close) — same M47 Phase 4 rationale, same bug class.
**It is out of scope** unless the fix is genuinely shared code; the
tab-close release behaviour must not change as a side effect.

### Why the collection exists (M47 Phase 4 — do not "just delete it")

`release_document()` breaks the Rust-side cycle, but the dead realm's
`document` wrapper (native data holding the old root) is a Boa heap
object and **only a collection frees it** — that wrapper was the 1
remaining old-root holder (lib.rs:1121-1161 comment). A plain drop
leaves the old DOM tree alive through the rebuild peak. Any deferral
must preserve this invariant: the dead realm's wrapper must still be
freed, just not necessarily during the navigation. A fix that leaks the
old tree (even "only until idle") and never proves the memory anchors
(§2.2) is a regression, not a win.

### What is measured

`EngineMetrics.setup_js` (`NavigationTimings`, lib.rs:683-685) times
`setup_js_for` as a whole: new `BoaRuntime` + old-runtime release +
`force_collect`. The harness cannot separate the three today — the
builder adds that split ONLY as profiling instrumentation (§2.1),
never as a shipped metric change.

## §1. Design decisions (for the builder to evaluate, in order)

### §1.1 Variants to measure (cheapest first)

(a) **Defer the collection to the actor idle loop.** The CDP actor
    already pumps timers on its idle loop (`actor.rs:2410`, M32);
    BiDi shares the same `EngineActor`. Run `force_collect()` there
    after the navigation completes (after DCL, before the next
    command's work) instead of inside `setup_js_for`. The collection
    still happens on every navigation, just off the timed path.
(b) **Collect on memory pressure / count, not on every navigation.**
    Skip the collection when the previous collection freed little,
    or collect every Nth navigation. Needs a cheap signal — measure
    whether Boa exposes one; do NOT invent a heuristic that silently
    grows RSS.
(c) **A cheaper release.** Check whether `boa_gc` exposes a
    realm-scoped teardown cheaper than a full heap collection. If the
    API does not exist, record that and stop — do not vendor a GC.

Measure (a) first; it is the M72 recommendation verbatim ("idle
collection, memory-pressure collection, or a cheaper release").
Only move to (b)/(c) if (a) shows no win or is unsafe.

### §1.2 Safety invariants (non-negotiable)

- The dead realm's `document` wrapper MUST still be freed. A deferred
  collection must run before any point where the old tree could be
  observed alive (next navigation's style computation, tab close,
  engine drop). The tab-close path (`drop_tab_js`) keeps its own
  collection unless the deferred mechanism provably covers it too.
- Memory anchors (§2.2) must not regress: live-Wikipedia server
  steady-state RSS and second-load retention. The second-load
  retention (+17 MiB, M74/M78) is M93's item — M90 must not make it
  worse.
- No behaviour change to any JS-visible surface. `setup_js` still
  measures the same phase; the only intended delta is its duration.
- No new crates. No Boa version change. No change to what
  `NavigationTimings` records (the split in §2.1 is profiling-only,
  reverted or kept as M77-style profiling-only code — never shipped
  as a metric change).

## §2. Work

### §2.1 Re-baseline (do this FIRST, before touching the teardown)

1. Run the M72 harness as-is on the current tree (release):
   `crates/veyra-devtools/tests/client/goto-timing.mjs` (NOT in the
   regression glob — do not rename it into the glob) + the engine
   `NavigationTimings` phases via `goto_timings.rs`. Median of 7,
   wiki-scale + heavy-sub warm, same fixture set M72 used.
2. Split `setup_js` into its three parts with temporary profiling
   instrumentation (new-runtime build / release_document+drop /
   force_collect): the split tells the builder which part the 46 ms
   actually is. If `force_collect` is NOT the dominant part, say so
   in the eval and re-scope before building anything — the milestone
   may be a no-win on its own premise.
3. Record the baseline warm-goto total, warm−cold teardown, and the
   three-way split in the eval (§4). These numbers are the gate
   denominator.

### §2.2 Gates

**Gate 1 (timing):** the re-baselined harness, same fixtures, median
of 7, release: warm heavy-sub goto total down AND the teardown part
down. The gate is the relative improvement on the §2.1 baseline;
absolute thresholds from M72 (46.30 ms) do NOT apply (see §0.1).
Report the numbers; the parent adjudicates whether the win is real
or VM-load noise (M73–M78 loaded-VM lesson: re-run + shape/ratio
consistency, never the first absolute).

**Gate 2 (memory):** the M70/M74 live-Wikipedia anchors, same probe
shape: server steady-state RSS ≈ 75.6–76.0 MiB (M70 75,644 KiB, M74
76,016 KiB) and second-load retention NOT worse than the M74/M78
+17 MiB. A timing win that buys RSS is a no-win.

**Gate 3 (no behaviour change):** battery + regressions + raw +
Gate 3 + probes as usual (§3). The teardown change touches every
navigation, so the full suite is the behaviour gate — any regression
failure is a stop, not a flake to explain away (Wikipedia flake
excepted, with the standard proof procedure).

### §2.3 Branch rule

- If a variant wins on Gate 1 AND passes Gate 2 AND Gate 3: ship it.
  The eval records which variant and why the others lost.
- If no variant wins: **revert the tree to the §2.1 baseline and
  report MEASURED NO-WIN** (M76 precedent). The eval records the
  measured split (which part dominates, and why deferral cannot move
  it) — that measurement IS the deliverable.
- If a variant wins on timing but fails Gate 2 (memory): do NOT ship
  it. Report the trade-off with both numbers; the memory invariant
  wins.

## §3. Verification (builder runs, then parent re-runs independently)

- Builds debug + release, exit 0.
- Battery: M89 baselines + new tests × phases; TND failure-set diff
  vs M89 must be empty. (M89 parent: default 1394, real-text
  1414/1413+flake, no-default 1394, stub 52, TND 71/47, fuzz
  2000/2000, M11 ✓✓; cross-check 4325/47.)
- Regressions 91/91 (no new gate scripts join the glob unless a new
  permanent gate is added — the goto-timing harness stays OUT of the
  glob, as M72 left it), raw 9/9, Gate 3 23/23, probes 11/11 both
  drivers.
- Eval: `docs/TEARDOWN_DEFERRAL_EVALUATION.md` (§§1–6 builder, §7
  "[Parent fills in.]").

## §4. Out of scope

- `drop_tab_js` behaviour changes (unless the fix is provably shared).
- Boa version changes; vendoring a GC; new crates.
- Changing `NavigationTimings` semantics or the goto-timing fixture set.
- M91 (fill redesign), M92 (harness), M93 (small-fixes bundle).
- Never probe Shopee/Tokopedia/TikTok/banks.

## §5. Brevity guard (builder: read this)

All long output goes to log files under `~/workspace/m90-logs/`
(drivers copied from `~/workspace/m89-logs-v/` — update the hardcoded
`L=` in EVERY driver FIRST, then diff all four against M89's before
the first run). Report back to the parent in ONE concise message:
what changed (files + lines), the §2.1 baseline numbers, the variant
measured, the Gate 1/2/3 results, and the branch taken (§2.3). No
long pastes in the report.
