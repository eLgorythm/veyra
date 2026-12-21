# M76 — Shrink the 72-property fill (fix, M73 §6 rec 3)

## §0 — Scope & numbering

Second step of the chain El approved on 2026-11-12 17:36 WIB
("kerjakan semua sesuai rekomendasimu" — the M74 eval §6 ordered
list: M75 single-pass winners → **M76 shrink fill** → M77
lower-overhead profiling harness → M78 style sharing cache
(LRU 32, hit-rate measurement first) → M79 Playwright-protocol
implementation). M75 is DONE (see `docs/WINNER_SELECTION_EVALUATION.md`
§7). This plan is M76 only; the chain continues without a fresh
pick per step.

This is a FIX milestone with a measurement-first discipline: the
fill only runs on winner-identity misses (11 at the anchor, ~1.100
at B-2017), and the M73 §6 rec 3 variants are (a) index winners
once into a property→value array, (b) lazy fill (redesign — changes
`ComputedStyle`'s eager contract, needs a reader audit), (c) intern
`CssValue`s (many resolved values are `Keyword(String)`). Measure
(a) first; (b)/(c) are redesigns, NOT this milestone.

## §1 — Goal

Cut the per-build cost of `build_style` (`computed.rs:385`), the
72-property fill loop. The sensitive cell is B-2017 (class-scoped,
many distinct winner identities → many builds): all_props
**6.25–6.49 ms** (parent runs 1–2) / 6.38 ms (builder M75 run 3).
The anchor is already ~0.11 ms (fill runs on 11 misses only) and
must NOT regress.

## §2 — Audit findings (parent, 2026-11-12)

1. `build_style` (`computed.rs:385–527`) per build: customs block
   (bucket vi, usually 0), then the `all_props` loop — 72
   iterations over a hardcoded property list. Per iteration:
   `regular.iter().find(|(p, _)| *p == prop)` (linear scan over
   the winners slice, sorted by `PropertyId`), `.map(clone)` of
   the winning `CssValue`, `resolve_var` / Inherit / Initial /
   Unset resolution, `parent_style.values.get(&prop).cloned()`
   for inherited fallback, `prop.initial_value()`, and
   `out.values.insert(prop, resolved)` into a pre-sized (80)
   `FxHashMap`.
2. **Honest expectation (parent): (a) may measure ~0.** At
   B-2017 `regular` holds only ~4 entries (matched/elem 4.0),
   so the find is 72 × ~4 cheap enum compares per build —
   already nearly free. The likely per-build costs are the 72
   map inserts, the value clones, and `initial_value()` /
   parent lookups. The builder must NOT assume (a) wins: it
   measures the breakdown FIRST (see §3.1) and implements the
   variant the breakdown points at.
3. `regular` is borrowed (`&[(PropertyId, CssValue)]`) and the
   winner identity is hashed from it in `compute_map` — any
   variant that MOVES values out of `regular` (instead of
   cloning) must hash the identity FIRST, or prove the move
   safe. That ordering is the builder's to verify, not assume.
4. The (a) slot array can reuse `PropertyId::slot()` (M75,
   `properties.rs:223`, 79 slots) — but note the M75 lesson:
   a 79-slot array init per BUILD is a fixed cost. At B-2017
   (~1.100 builds) it is 87k writes — negligible next to the
   ~300k compares it replaces; at the anchor (11 builds) it
   is invisible. The init must be measured, not assumed free.
5. `compute_winners` sorts `regular` by `PropertyId`
   (`computed.rs:375`) — after M75 the tracker outputs in
   arbitrary order, so the sort stays. It is O(n log n) on
   ~4 elements: negligible, NOT the target.
6. The M74 differential tests are the tripwire (they compare
   new-path vs legacy `StyleMap`s byte-identically). A fill
   change that alters ANY resolved value shows up there AND
   as a moved M11 hash. They must keep passing UNMODIFIED.

## §3 — Deliverables

1. **Breakdown measurement FIRST (temporary, removed before
   shipping):** cfg-gated sub-timers inside `build_style`
   splitting the per-build cost into find vs clone/resolve vs
   map-insert (+ customs, already bucketed). Run the bench,
   record the shares in the eval doc, then REMOVE the
   sub-timers — the M77 harness milestone exists precisely
   because timer overhead is now a visible cost; do not add
   permanent `Instant` pairs to the fill in this milestone.
2. **The winning variant, implemented from the breakdown:**
   (a) slot-indexed winners if the find dominates, otherwise
   the cheapest effective change the breakdown points at
   (e.g. avoiding winner clones by moving values out of
   `regular` after the identity hash, or a static initial-value
   table — builder's choice, with the before/after numbers to
   prove it). (b) and (c) are OUT of scope — if the breakdown
   points at them, the milestone reports that with numbers
   and recommends, it does not redesign.
3. **Ship only what wins.** If no variant reaches Gate 1, the
   code is REVERTED to baseline and the milestone delivers
   the measurement + the (b)/(c) recommendation instead. A
   measured no-win is a legitimate outcome, recorded in the
   eval doc — it is not a failed milestone and it is not
   shipped as a no-op change.
4. **Eval doc `docs/FILL_SHRINK_EVALUATION.md` §§1–6**: the
   breakdown shares, before/after numbers (anchor + B-2017 +
   the full scaling table), the variant argument, ordered next
   steps (M77 harness, M78 sharing cache, M79 Playwright).
   §7 is the parent's.
5. One ROADMAP line.
6. All logs under `~/workspace/m76-logs/` (builder) — parent
   logs live in `~/workspace/m76-logs-v/`.

## §4 — Gates

- **Gate 1 (faster AND provably identical):**
  - B-2017 all_props **≤ 5.0 ms** (from 6.25–6.49 ms parent
    / 6.38 ms builder M75) — a ≥ 20% cut on the sensitive
    cell. Anchor all_props **≤ 0.15 ms** (from 0.11–0.12 ms
    — no regression).
  - The breakdown (§3.1) is present in the eval doc with the
    find / clone-resolve / insert shares, so the variant
    choice is evidence, not a guess.
  - If no variant reaches the B-2017 gate, the code is
    reverted and the eval records the breakdown + the
    (b)/(c) recommendation instead (see §3.3) — the parent
    adjudicates in §7.
  - Differential tests 4/4 green unmodified; any new unit
    tests for the variant green.
- **Gate 2 (zero behavior drift):** full battery counts equal
  the M75 parent baselines (default 1221, real-text 1241,
  no-default 1221, stub 45, true-no-default 70/47 identical
  set, M11 style + geometry hashes unchanged, fuzz 2000/2000);
  regressions 73/73 effective, raw 9/9, Gate 3 23/23. Any
  moved M11 hash or changed battery count (beyond new tests
  added by this milestone) is a FAIL, not a re-baseline.
- **Gate 3 (eval doc):** breakdown + before/after + variant
  argument + ordered next steps, all present and consistent
  with the logs.

## §5 — Notes & traps (from M50–M75)

- Gate scripts do NOT rebuild the binary — `cargo build
  --offline` (debug + release) before gates. **Build the
  binary, not just the libraries.**
- Run suites SEQUENTIALLY; never start a second full cargo run
  beside a live one. Gate scripts must run on an IDLE VM.
- Battery driver: copy `run-battery.sh` from
  `~/workspace/m75-logs-v/` and update its hardcoded `L=` to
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
- Wikipedia gate flake (proven environmental M59–M75): if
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
  M71–M75 precedent is a FULL re-run from scratch (the
  runner is idempotent; partial tallies are never used).
- Parent re-measurements may run ~1.6–1.7× the builder's
  absolute numbers under VM load (M74/M75 precedent) —
  verdicts rest on corrected figures, ratios, and the
  differential proof, not on matching the builder's absolutes.
- After building with `--features style-profiling`,
  `target/release/veyra` IS the profiling binary — rebuild
  feature-off before measuring the shipped anchor.
