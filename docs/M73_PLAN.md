# M73 — Profile style compute (measurement, no fixes)

## §0 — Scope & numbering

El picked this on 2026-11-12 03:14 WIB ("Profiling style compute
dulu"), after M72's report. **M73 = this profiling milestone.**
The Playwright-protocol implementation slides M73 → **M74**.

Measurement only, like M69 and M72. No engine behavior change,
no fix, no rewrite. Fixes follow from the profile in a later
milestone El picks.

The question: where do the ~115 ms (release, wiki-scale, M72)
of style compute actually go — per phase inside `compute_map`,
per element, and per rule?

## §1 — Goal

1. Decompose `StyleEngine::compute` on wiki-scale into named,
   measured buckets that sum to the M72 anchor within 10%.
2. Separate **per-element fixed costs** from **per-rule
   matching costs**. The wiki fixture's stylesheet has only
   7 rules — it cannot answer the matching question alone.
3. Produce an ordered fix list with measured sizes
   (recommendations only, none executed).

Non-goals: no rewrite, no optimization, no API change, no
Boa-vs-V8 decision, no composite/layout profiling (M72 §6
item 4 stays a separate step), no teardown work (M72 §6
item 2 stays a separate step).

## §2 — Audit findings (parent, 2026-11-12)

Anchor: the `Style` phase in `navigate_network_impl`
(`crates/veyra-engine-api/src/lib.rs:4489`) is
`computed_styles()` = `StyleEngine::compute`
(`crates/veyra-style/src/computed.rs:728`) →
`compute_map` (`computed.rs:589`). M72 release wiki-scale
(9,205 styled): **115.59 ms builder / 112.59 ms parent**.

Cost centers, all per element, in call order:

a. `collect_matched_declarations` (`cascade.rs:67`):
   `index.candidates(node)` pre-filter, then a full
   `matches_selector_list_ctx` per candidate rule, then
   cloning every matched declaration (property + value)
   into a fresh `Vec`. Per-element `Vec` alloc + clones.
b. `winning_declarations` (`cascade.rs:129`): full
   `cascade_sort` (rank, specificity, order) + a linear
   `winners.iter_mut().find()` dedup per declaration.
c. The `all_props` loop (`computed.rs` ~430–500): **72
   properties × `regular.iter().find()`** — a linear scan
   per property — plus `var()` resolution per property.
d. `style_identity` (`computed.rs` ~560, M70): per element
   — collect the 72 values into a `Vec` + sort + hash,
   then customs collect + sort + hash. Runs on EVERY fresh
   style, before the interning lookup (hit or miss).
e. Customs resolution: clone the parent map when the
   element defines customs, then resolve each one.
f. `parse_inline_style_for` (`computed.rs:171`): cheap
   `None` when no `style` attribute (borrow +
   `get_attribute`); parses only when present.

Already done, do not re-litigate:

- `RuleIndex` exists (`compiled.rs:153`: by_id / by_class /
  by_tag pre-filter). M9's "no rule indexing" is fixed.
- M45 rewrote matching allocation-free (−31% on
  `computed_styles`).

The trap: the wiki fixture's stylesheet is 7 rules
(`article h2 p a ul li b`, `bench.rs:1448–1451`). The M72
115.59 ms is therefore dominated by per-element FIXED
costs, not rule matching. A profile on the wiki fixture
alone would mislead about matching cost on real pages.

Existing measurement vehicles:

- `run_goto_bench` (M72, `bench.rs:1440`): the outer
  anchor — whole-goto phases, wiki fixture, median of 7.
- `bench_css("style-compute")` (`bench.rs:507`): 200
  elements, ~30 KB CSS — too small to be wiki-scale.
- `audit.rs::compute_timing_probe` (M69/M70 harness):
  times `compute_node` on a 2,005-div fixture — an
  extendable pattern for per-call timing.
- No timing counters exist inside `veyra-style`.

## §3 — Deliverables

1. **Profiling harness** decomposing one wiki-scale
   `compute_map` pass into buckets:
   (i) candidates + selector matching,
   (ii) declaration clone/push,
   (iii) cascade sort + winners,
   (iv) `all_props` fill + `var()` resolution,
   (v) `style_identity` + interning (hit/miss split),
   (vi) customs,
   (vii) inline parse,
   (viii) remainder / overhead.
   Median of 7, **release profile** (timing gates are
   release-profile gates, M70 rule); debug ratio for
   context only.
   Mechanism is the builder's choice, with a hard
   constraint: the shipped hot path must stay
   behavior-identical AND within noise in timing — or the
   instrumentation is compile-time gated and OFF by
   default. A profiling harness that slows the engine it
   measures fails Gate 2.
2. **Large-stylesheet fixture + scaling curve**: matching
   cost vs rule count (e.g. 7 / 100 / 500 / 2,000 rules,
   mixed tag/class/id selectors), per-element matching
   cost. Either replay Wikipedia's real CSS locally or a
   generated large sheet — the builder picks, and states
   which. This bucket is what answers "does matching
   matter on real pages".
3. **Live cross-check**: one live Wikipedia run
   (reference only, like M72's single live run) confirming
   the local decomposition generalizes — or explaining why
   it does not.
4. **Eval doc `docs/STYLE_COMPUTE_EVALUATION.md` §§1–6**:
   method, numbers, a breakdown table reconciled to the
   M72 anchor, per-rule / per-element analysis, ordered
   fix recommendations. §7 is the parent's.
5. One ROADMAP line.
6. All logs under `~/workspace/m73-logs/` (builder) —
   parent logs live in `~/workspace/m73-logs-v/`.

## §4 — Gates

- **Gate 1 (profile sound):** the harness reproduces the
  M72 anchor (wiki-scale release style ≈115 ms, within
  noise); buckets sum to the total within 10% or the gap
  is explained; the scaling curve is present; the live
  cross-check is present.
- **Gate 2 (zero drift — measurement only):** full battery
  counts equal the M72 parent baselines (default 1209,
  real-text 1229, no-default 1209 effective, stub 45,
  true-no-default 70/47 identical set, M11 style +
  geometry hashes unchanged, fuzz 2000/2000);
  regressions 73/73 effective, raw 9/9, Gate 3 23/23.
  Any moved M11 hash or changed battery count is a FAIL,
  not a re-baseline.
- **Gate 3 (eval doc):** method + numbers + reconciliation
  + ordered fix recommendations, all present and
  consistent with the harness logs.

## §5 — Notes & traps (from M50–M72)

- Gate scripts do NOT rebuild the binary — `cargo build
  --offline` (debug + release) before gates. **Build the
  binary, not just the libraries.**
- Run suites SEQUENTIALLY; never start a second full cargo
  run beside a live one. Gate scripts must run on an IDLE
  VM.
- Battery driver: copy `run-battery.sh` from
  `~/workspace/m72-logs-v/` and update its hardcoded `L=`
  to the new log dir FIRST. All workspace runs MUST use
  `--no-fail-fast`. M11 hash tests live in `veyra-style` /
  `veyra-layout`, never `veyra-engine-api`.
- Each `muse.exec` call is a fresh shell: prefix
  `export PATH="$HOME/.cargo/bin:$PATH"` AND
  `cd ~/workspace/veyra` in the SAME command as every cargo
  invocation.
- Regression runner GLOBS `playwright-*.mjs` /
  `puppeteer-*.mjs`, so the 2 M71 probe scripts are IN the
  suite (73 runner + 9 raw = 82 scripts, ~20 min of
  live-site time). `goto-timing.mjs` is NOT globbed.
- Wikipedia gate flake (proven environmental M59–M72):
  if `playwright-wikipedia.mjs` fails, prove it with the
  release 30 s copy (inside the client dir, only the four
  `10_000`→`30_000` strings + `target/debug`→`release`,
  diff-verified, deleted after) before counting it.
- Known flakes (confirm by isolated re-run, NOT
  regressions): `measurer_counters_add_up`,
  `probe_stats::tests::m18_microbenchmark_split_sane`
  (timing-sensitive M18 microbenchmark split test).
- Diag/mjs scripts importing `puppeteer-core` must be
  COPIED INTO the bidi client dir to run (node resolves
  packages from the script's own dir, not cwd) — delete
  the copy after.
