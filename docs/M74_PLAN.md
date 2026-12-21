# M74 — Hash the winners, not the built style (fix, M73 §6 rec 1)

## §0 — Scope & numbering

El picked this on 2026-11-12 14:09 WIB ("Hash winners dulu"),
the first of the M73 §6 recommendations. **M74 = this fix.**
The Playwright-protocol implementation slides M74 → **M75**.

This is a FIX milestone, not a measurement milestone (unlike
M69/M72/M73): the engine changes, the behavior must not.
Target: kill the 53.16 ms interning tax M73 measured (42.8% of
the wiki-scale style wall) — hash the small winner list instead
of the built 72-entry style, and only build the full
`ComputedStyle` on a winner-identity miss.

Background reading (not a spec): the daily research note
`~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/research-2026-11-12-style-sharing-bidi.md`
— Stylo's rule tree + RuleCache is the proven pattern for exactly
this fix. The style sharing cache (LRU 32) from the same note is
explicitly OUT of scope for M74: it is a second step that needs a
hit-rate measurement first.

## §1 — Goal

Per element, today the engine builds the full 72-entry style,
hashes all of it (`style_identity`, 26.58 ms), compares it in full
against the stored style on a hit (11.82 ms), then throws the
fresh style away (14.76 ms of frees) — 53.16 ms total, for 9,196
hits out of 9,205 elements. After M74 the same element pays: hash
the winner list (~4 winners) + the parent identity, look the
result up, and on a hit clone the stored `Rc` and stop — no build,
no full hash, no full compare, no fresh-drop.

Expected (M73 §6 rec 1): identity + intern + fresh-drop collapse
from ~53 ms to low single digits on the wiki-scale release anchor.

## §2 — Audit findings (parent, 2026-11-12)

The equivalence is provable BY CONSTRUCTION — the audit below is
what the builder's differential proof must rest on:

1. The `all_props` fill loop (`computed.rs` ~464–560) resolves each
   of the 72 properties from ONLY: the winner `(property, value)`
   in `regular` (or its absence), `parent_style.values` (for
   `Inherit` / `Unset` / inherited fallback), `customs` (for
   `resolve_var`), and per-property constants
   (`initial_value()`, `is_inherited()`). `customs` itself is
   determined by the parent's customs (inside `parent_style`) +
   the element's own `raw_custom` (resolved against the parent's
   customs). Nothing else feeds in: the node's tag/class/id only
   matter via matching, and matching + inline parsing both flow
   into the winners.
2. Therefore the computed style is a pure function of
   **(regular winners, raw_custom, parent computed style)** — and
   transitively of the winner lists up the ancestor chain. The
   winner-identity hash inputs are exactly: regular winners as
   `(property, value)` pairs in canonical order, raw_custom as
   `(name, value)` pairs in canonical order, and the parent's
   winner-identity. `!important` / origin / specificity / order
   do NOT belong in the identity: the fill loop never reads them
   (the winner is the winner — how it won is irrelevant).
3. Split point: `compute_element` (`computed.rs:320`) does
   parse-inline → collect → winners → split customs/regular →
   resolve customs → 72-prop fill. Phase A (match + winners +
   customs inputs → winner identity) must separate from phase B
   (build the style from winners + customs + parent). The parent
   identity must be available in `compute_map` — either store it
   on the style or in a parallel map next to `by_ptr` (builder's
   choice; it must be the WINNER-identity, not the old style hash).
4. The M70 table is local to `compute_map` (`computed.rs:589`):
   `HashMap<u64, Rc<ComputedStyle>>` keyed by the style hash,
   hits resolved by full `ComputedStyle: PartialEq`. The new table
   is keyed by the winner-identity hash; a hit must be resolved by
   equality on the WINNER SNAPSHOT (regular winners + raw_custom +
   parent identity), stored per DISTINCT identity (441 on
   Wikipedia — cheap). A hash collision must behave like M70: keep
   the fresh style unshared, never overwrite the stored entry.
   Never trust the hash alone.
5. `style_identity` callers: `compute_map` (`computed.rs:677`)
   plus the audit harness (`audit.rs:520` distinct-style counting,
   `:1009–1010`, `:1035–1036` tests). The builder must keep the
   audit numbers comparable (stored accounting ~4.86 MB, distinct
   styles 441) — update the audit to the new identity or keep
   `style_identity` as a helper; either way the M69/M70 accounting
   must still be reproducible.
6. The tripwire is real: `m11_style_hashes_unchanged`
   (`computed.rs:1171`) hashes `dump_style_map` — the COMPUTED
   STYLE CONTENTS per element, not the interning mechanism. A
   wrong-sharing bug changes a dumped style and fails the test.
   It is necessary, not sufficient — hence the differential proof
   in Gate 1.
7. The M73 profile harness stays the measurement vehicle:
   buckets (v-a) identity / (v-b) intern / (v-c) fresh-drop keep
   reporting with their NEW meanings (winner-hash / table lookup +
   snapshot equality / ~0). `bench.rs` references to
   `intern_hits/misses/collisions` keep working. The M70
   `compute_timing_probe` (`audit.rs:1066`) is a secondary check.

## §3 — Deliverables

1. **Refactored `compute_map`**: winner-identity table with
   winner-snapshot equality (see §2.4); full style built only on
   a miss; hit path clones the stored `Rc` and skips the build.
2. **Profile harness updated** to the new flow (bucket meanings
   documented in `profile.rs` + the eval doc); the M73 bench
   (anchor + scaling curve) keeps running unchanged as the
   measurement.
3. **Differential proof**: a test/harness comparing new-path vs
   old-path `StyleMap`s byte-identically on the wiki fixture, the
   M11 fixtures, scaling series A–D at all levels, plus
   adversarial fixtures (same winners / different parents; same
   parents / different winners; `var()` incl. cycles; customs
   defined vs undefined; `inherit` / `initial` / `unset`; inline
   styles; deep nesting). The old path must stay runnable for the
   comparison (cfg/test hook or a test-local reimplementation —
   builder's choice, but the EVIDENCE must be produced, not
   asserted).
4. **Eval doc `docs/WINNER_HASH_EVALUATION.md` §§1–6**: method,
   before/after numbers (M73 baseline vs M74), the equivalence
   argument + differential evidence, memory numbers, ordered next
   steps (M73 §6 rec 2/3, sharing cache as step 2). §7 is the
   parent's.
5. One ROADMAP line.
6. All logs under `~/workspace/m74-logs/` (builder) — parent logs
   live in `~/workspace/m74-logs-v/`.

## §4 — Gates

- **Gate 1 (faster AND provably identical):**
  - Wiki-scale release corrected wall **≤ 80 ms** (from the M73
    corrected 115.50 ms — ≥30% faster), buckets reconcile ≥90%.
  - Winner-identity + intern buckets combined **≤ 5 ms**;
    fresh-drop **≈ 0 (≤ 0.5 ms)**.
  - `all_props` within noise of M73's 48.26 ms — the fill is
    untouched by this fix; a slower fill is a FAIL.
  - Differential proof (§3.3) green on every fixture named
    there — byte-identical `StyleMap`s, no exceptions.
  - Memory: audit stored accounting stays ~4.86 MB (±5%),
    distinct styles stay 441; live Wikipedia server RSS reported
    and within +10% of M70's 75,644 KiB.
- **Gate 2 (zero behavior drift):** full battery counts equal the
  M73 parent baselines (default 1209, real-text 1229, no-default
  1209, stub 45, true-no-default 70/47 identical set, M11 style +
  geometry hashes unchanged, fuzz 2000/2000); regressions 73/73
  effective, raw 9/9, Gate 3 23/23. Any moved M11 hash or changed
  battery count is a FAIL, not a re-baseline.
- **Gate 3 (eval doc):** method + before/after + equivalence
  argument with the differential evidence + memory numbers +
  ordered next steps, all present and consistent with the logs.

## §5 — Notes & traps (from M50–M73)

- Gate scripts do NOT rebuild the binary — `cargo build
  --offline` (debug + release) before gates. **Build the
  binary, not just the libraries.**
- Run suites SEQUENTIALLY; never start a second full cargo run
  beside a live one. Gate scripts must run on an IDLE VM.
- Battery driver: copy `run-battery.sh` from
  `~/workspace/m73-logs-v/` and update its hardcoded `L=` to the
  new log dir FIRST. All workspace runs MUST use `--no-fail-fast`.
  M11 hash tests live in `veyra-style` / `veyra-layout`, never
  `veyra-engine-api`.
- Each `muse.exec` call is a fresh shell: prefix
  `export PATH="$HOME/.cargo/bin:$PATH"` AND
  `cd ~/workspace/veyra` in the SAME command as every cargo
  invocation.
- Regression runner GLOBS `playwright-*.mjs` /
  `puppeteer-*.mjs`, so the 2 M71 probe scripts are IN the suite
  (73 runner + 9 raw = 82 scripts, ~20 min of live-site time).
  `goto-timing.mjs` is NOT globbed.
- Wikipedia gate flake (proven environmental M59–M73): if
  `playwright-wikipedia.mjs` fails, prove it with the release
  30 s copy (inside the client dir, only the four
  `10_000`→`30_000` strings + `target/debug`→`release`,
  diff-verified, deleted after) before counting it.
- Known flakes (confirm by isolated re-run, NOT regressions):
  `measurer_counters_add_up`,
  `probe_stats::tests::m18_microbenchmark_split_sane`
  (timing-sensitive M18 microbenchmark split test).
- Diag/mjs scripts importing `puppeteer-core` must be COPIED
  INTO the bidi client dir to run (node resolves packages from
  the script's own dir, not cwd) — delete the copy after.
- A runtime restart can kill a long runner mid-phase: the
  M71/M72/M73 precedent is a FULL re-run from scratch (the
  runner is idempotent; partial tallies are never used).
