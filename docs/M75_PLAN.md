# M75 — Single-pass winner selection, no sort (fix, M73 §6 rec 2)

## §0 — Scope & numbering

El picked this chain on 2026-11-12 17:36 WIB ("Ya kerjakan
semua sesuai rekomendasimu") — the M74 eval §6 ordered list,
in order: **M75 single-pass winners** → M76 shrink the
72-property fill → M77 lower-overhead profiling harness →
M78 style sharing cache (LRU 32, hit-rate measurement first)
→ M79 Playwright-protocol implementation (BiDi spec delta
June → November 2026 diffed first). This plan is M75 only;
each milestone in the chain gets its own plan, builder, and
parent verification, and the chain continues without a fresh
pick per step.

This is a FIX milestone: the engine changes, the behavior
must not. Target: kill the cascade-sort cost that M73 proved
order-sensitive (C vs D winners 115.84 vs 24.31 ms on the
same 2,000-rule multiset) and that M74's scaling table shows
is now the largest remaining style cost at high rule counts
(C-2017 winners 125.73 ms).

Recorded design note (daily research 2026-11-12): no big
engine does single-pass — they shrink the candidate list
before sorting. Veyra does single-pass anyway, as an internal
optimization: the cascade comparison is a total order and
the downstream only needs the winner SET (see §2.1). If the
tracker ever proves wrong, shrink-then-sort stays available.
The research note is background, not a blocker.

## §1 — Goal

`winning_declarations` today does a full `cascade_sort`
(stable driftsort, O(n log n), adaptive to input order) plus
a linear `winners.iter_mut().find()` dedup per declaration.
Replace both with ONE pass: a 72-slot best-tracker indexed
by `PropertyId`, keeping the best declaration per property.
O(n), order-insensitive by construction.

Expected: C-2017 and D-2017 winners collapse to the same
small number (the sort pathology disappears); the anchor
wall barely moves (winners is 4.11 ms at 7 rules — the win
is at high rule counts, where the sort dominates).

## §2 — Audit findings (parent, 2026-11-12)

1. `winning_declarations` (`cascade.rs:129`): `cascade_sort`
   then a `find()` dedup loop. `cascade_sort` (`:120`)
   sorts ascending by `(rank, specificity, order)`; the LAST
   declaration per property wins. `rank` (`:38`): UA 0,
   Author 1, Inline 2 (normal); Author 3, Inline 4, UA 5
   (`!important`). `sort_by` is stable, so on a full tie the
   LATER declaration in the stream wins.
2. The comparison is a TOTAL order for one element's
   declaration stream: `order` starts at `order_base` (0
   from `compute_winners`) and increments per pushed decl
   (`cascade.rs:76`); inline decls use `1_000_000 + order`
   (`:103-108`), a disjoint range. Therefore the single-pass
   rule is exact: keep the declaration that is GREATER by
   `(rank, specificity, order)`; on a full tie keep the
   LATER one in the stream (`>=`, not `>` — with strict `>`
   a tie would keep the EARLIER decl and diverge from
   stable-sort + last-wins). The tie rule is the subtle
   correctness point of this milestone; it gets its own unit
   test (see §3.3).
3. Downstream only needs the winner SET. `compute_winners`
   (`computed.rs:326`) partitions the winners into `regular`
   (sorted by `PropertyId` into canonical order) + `raw_custom`
   (a `HashMap`). The winners Vec's ORDER is irrelevant
   downstream — the M74 differential tests + M11 hashes pin
   the set. The tracker keeps the same signature
   (`Vec<MatchedDeclaration>` in → winners out, one per
   property) so `compute_winners` is untouched.
4. Blast radius is tiny: `cascade_sort` is exported in
   `lib.rs` but has NO callers outside `winning_declarations`
   (only `computed.rs:355` calls the latter). The change is
   contained in `cascade.rs` (+ tests). The (iii) winners
   bucket timer stays where it is — the M73/M74 bench
   measures the result directly.
5. Slot indexing must be O(1) WITHOUT a `HashMap` (a map
   lookup per decl would eat the win). `PropertyId` is an
   enum (`properties.rs:6`, 72 known variants + `Custom(String)`).
   There is no existing `PropertyId`→index helper; the builder
   adds one (e.g. a `match` returning a slot, or an index derived
   from the canonical 72 ordering). `Custom` declarations must
   NOT go through the 72-slot tracker — they route straight to
   the customs partition (a `Custom` in a slot lookup must never
   panic or collide with a known property).
6. The M74 differential tests are the tripwire: they compare
   new-path vs legacy no-sharing `StyleMap`s byte-identically
   on wiki / M11 / scaling A–D / 9 adversarial fixtures, and
   the legacy path uses the SAME `winning_declarations` — so a
   wrong winner shows up as a `StyleMap` diff AND as a moved
   M11 hash. They must keep passing UNMODIFIED.

## §3 — Deliverables

1. **Single-pass `winning_declarations`**: 72-slot
   best-tracker (see §2.2, §2.5), same signature, `cascade_sort`
   no longer called on the hot path (keep the function if it is
   still exported/used by tests, or remove it + the export if
   it becomes dead — builder's choice, but no dead public API
   left behind silently; say what happened in the eval doc).
2. **Unit tests for the tracker** (in `cascade.rs` tests):
   rank order (incl. `!important` ladder), specificity beats
   order, inline vs author, the full-tie rule (`>=` — later
   stream position wins), and an order-insensitivity test
   (the same declaration set in different stream orders →
   identical winner SET).
3. **Differential proof kept green**: the 4 M74 differential
   tests pass unmodified (they are the tripwire — if they
   need changing to pass, the fix is WRONG, stop and report).
4. **Eval doc `docs/WINNER_SELECTION_EVALUATION.md` §§1–6**:
   method, before/after numbers (M74 baseline vs M75), the
   tie-rule argument + unit-test evidence, ordered next steps
   (M76 fill, M77 harness, M78 sharing cache, M79 Playwright).
   §7 is the parent's.
5. One ROADMAP line.
6. All logs under `~/workspace/m75-logs/` (builder) — parent
   logs live in `~/workspace/m75-logs-v/`.

## §4 — Gates

- **Gate 1 (faster AND provably identical):**
  - Scaling (release, M73/M74 bench, run-2 numbers as
    baseline): C-2017 winners **≤ 15 ms** (from 125.73) AND
    D-2017 winners **≤ 15 ms** (from 23.69) AND the two
    within **2× of each other** (order-insensitivity proven
    by measurement, not just by unit test).
  - C-2017 wall **≤ 160 ms** (from 245.69).
  - Anchor wall (wiki-scale, corrected) does not regress vs
    M74 (builder 14.58 ms / parent ~28.4 ms loaded — the
    parent re-measures on its own run; the gate is "no
    regression beyond noise", not an absolute).
  - Unit tests (§3.2) all green; the 4 differential tests
    green unmodified.
- **Gate 2 (zero behavior drift):** full battery counts equal
  the M74 parent baselines (default 1213, real-text 1233,
  no-default 1213, stub 45, true-no-default 70/47 identical
  set, M11 style + geometry hashes unchanged, fuzz 2000/2000);
  regressions 73/73 effective, raw 9/9, Gate 3 23/23. Any
  moved M11 hash or changed battery count is a FAIL, not a
  re-baseline.
- **Gate 3 (eval doc):** method + before/after + tie-rule
  argument with unit-test evidence + ordered next steps,
  all present and consistent with the logs.

## §5 — Notes & traps (from M50–M74)

- Gate scripts do NOT rebuild the binary — `cargo build
  --offline` (debug + release) before gates. **Build the
  binary, not just the libraries.**
- Run suites SEQUENTIALLY; never start a second full cargo run
  beside a live one. Gate scripts must run on an IDLE VM.
- Battery driver: copy `run-battery.sh` from
  `~/workspace/m74-logs-v/` and update its hardcoded `L=` to
  the new log dir FIRST. All workspace runs MUST use
  `--no-fail-fast`. M11 hash tests live in `veyra-style` /
  `veyra-layout`, never `veyra-engine-api`.
- Each `muse.exec` call is a fresh shell: prefix
  `export PATH="$HOME/.cargo/bin:$PATH"` AND
  `cd ~/workspace/veyra` in the SAME command as every cargo
  invocation.
- Regression runner GLOBS `playwright-*.mjs` /
  `puppeteer-*.mjs`, so the 2 M71 probe scripts are IN the
  suite (73 runner + 9 raw = 82 scripts, ~20 min of live-site
  time). `goto-timing.mjs` is NOT globbed.
- Wikipedia gate flake (proven environmental M59–M74): if
  `playwright-wikipedia.mjs` fails, prove it with the release
  30 s copy (inside the client dir, only the four
  `10_000`→`30_000` strings + `target/debug`→`release`,
  diff-verified, deleted after) before counting it.
- Known flakes (confirm by isolated re-run, NOT regressions):
  `m12_probe_layouts_stay_out_of_phases`,
  `measurer_counters_add_up`,
  `probe_stats::tests::m18_microbenchmark_split_sane`
  (timing-sensitive M18 microbenchmark split test).
- Diag/mjs scripts importing `puppeteer-core` must be COPIED
  INTO the bidi client dir to run (node resolves packages from
  the script's own dir, not cwd) — delete the copy after.
- A runtime restart can kill a long runner mid-phase: the
  M71–M74 precedent is a FULL re-run from scratch (the
  runner is idempotent; partial tallies are never used).
- Parent re-measurements may run ~1.6× the builder's absolute
  numbers under VM load (M74 precedent) — verdicts rest on
  corrected figures, ratios, and the differential proof, not
  on matching the builder's absolutes.
