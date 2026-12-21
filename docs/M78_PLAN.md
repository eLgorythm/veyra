# M78 — Style sharing cache (LRU 32): plan

Fourth step of the chain El approved 2026-11-12 17:36
("kerjakan semua sesuai rekomendasimu", M74 eval §6 order:
M75 single-pass winners → M76 fill → M77 harness →
**M78 sharing cache** → M79 Playwright). M77 is done (§7 in
`docs/HARNESS_EVALUATION.md`): a measured no-win, harness
kept as a simplification.

## §0 — The question this milestone answers

The per-pass winner table (M74) already shares 9,194/9,205
= **99.88% within one pass**. A cross-pass sharing cache
(Stylo pattern, LRU 32 — daily research 2026-11-12) can
only win where the winner table does not reach: across
DIFFERENT documents (navigation A → B, same stylesheets,
different DOM). Per hit element it would skip collect
(matching) + winners + identity + all_props-on-miss —
at the anchor ~12 ms of ~25 ms wall; at C-2017 (2,000
rules) it would skip matching too (81–103 ms, the largest
cost at high rule counts).

But the cross-document hit rate is UNKNOWN, and the
honest caveat stands (daily research): Blink REMOVED
sharing (Bugzilla 1370604) — Stylo keeps it, it is not a
universal pattern. So the rule for this milestone, stated
up front: **hit-rate measurement FIRST; build ONLY if the
measurement clears the bar (§3).** If it does not clear
the bar, the milestone delivers the measurement as a
measured no-win (M76/M77 precedent) and no cache ships.

## §1 — Audit: where sharing lives now, and the traps

- **Current sharing is per-pass only.** The M74 winner
  table lives inside `compute_map` (`computed.rs:792`) and
  dies with the pass. `StyleEngine::compute`
  (`computed.rs:1096`) already returns the cached whole
  `StyleMap` for the same document pointer when not dirty —
  a repeat `compute` on the SAME document never re-runs
  `compute_map`. So measuring hit rate on the same document
  repeated is MEANINGLESS: the whole-map cache already
  covers it. The probe must use DIFFERENT documents.
- **What determines a style (M74):** regular winners +
  raw_custom + parent winner identity. The sharing key
  must be computed from INPUTS, before matching: tag +
  ALL attributes (sorted — attribute selectors exist) +
  inline style + parent style identity + compiled-rules
  version + viewport. (Stylo's conditions, daily research:
  same inherited style, same matched rules, same inline
  style + presentation hints, same pseudo-element rules.)
- **The position trap — the correctness risk of this
  milestone.** Veyra supports tree-position-dependent
  matching: `:first-child`, `:last-child`, `:only-child`,
  `:first-of-type`, `:last-of-type`, `:nth-child`,
  `:nth-last-child`, `:nth-of-type`, `:not(...)`, `:root`,
  `:empty` (`matching.rs:206–231`) + sibling combinators
  (AdjacentSibling, GeneralSibling, `:316–320`) +
  descendant/child combinators. Two elements with identical
  tag/attrs/inline/parent can match DIFFERENT rules
  (`li:first-child`, `p + p`, `div > p`). The key must
  therefore include tree-position context (sibling index +
  type index, and whatever ancestry the combinators can
  observe) — or the cache must conservatively refuse to
  share when position-dependent matching is in play. The
  builder must enumerate these features and design the key
  accordingly. Tripwire: the M74 differential tests (4/4,
  unmodified) + a NEW adversarial test (same attrs,
  different sibling position → different matched rules).
- **A hit must populate BOTH maps.** `compute_map` keeps
  `by_ptr` (style) AND `by_ptr_snapshot` (winner snapshot,
  M74) — children's parent-identity hashes depend on the
  snapshot. A cache hit that stores only the style breaks
  children's identity computation. The cached entry must
  carry both `Rc<ComputedStyle>` and `Rc<WinnerSnapshot>`
  (or the winner identity).
- **Invalidation.** The key must include the compiled-rules
  version (`StyleEngine.version`, bumped on `compute`) +
  viewport (media queries) — or the cache clears on
  `mark_dirty`. Stylesheet changes must never serve stale
  styles.
- **Capacity.** LRU 32 (Stylo's `SHARING_CACHE_SIZE = 32`,
  chosen from measurements on real pages). With 441
  distinct styles on live Wikipedia (M69), 32 entries hold
  the 32 most recent distinct winner identities; locality
  (repeated `li`/`a` clustering) does the work. If the
  miss analysis shows capacity evictions dominating, that
  is a finding for the eval doc, not a scope expansion.
- **Fixtures.** The bench's `wiki_markup(1150)` (7-rule
  sheet, identical repeated articles — text differs only
  in "Heading {i}") and `wiki_markup_classed` (100 article
  classes, 50 p classes, id every 100th) are the base. A
  second document for the probe is cheap: the same
  generator with different text (different headings /
  class offset) but the IDENTICAL stylesheet.

## §2 — Deliverables

1. **Hit-rate probe FIRST (temporary instrumentation).**
   Two DIFFERENT wiki-scale documents, same stylesheet:
   run `compute` on doc A (cold, cache empty), then doc B
   (cache warm), and count would-be hits under the proposed
   key + the projected saving (hit elements × per-element
   saved cost, minus all elements × key cost). Report the
   hit rate, the projection, and the miss breakdown (key
   mismatch vs capacity eviction vs cold identities) in the
   eval doc. **Decision point:** if the probe does not
   clear the Gate 1 bar (§3), STOP — deliver the
   measurement as a measured no-win, no cache ships.
2. **If the bar clears: the cache.** LRU 32 on
   `StyleEngine`, keyed as in §1, storing
   (`Rc<ComputedStyle>`, `Rc<WinnerSnapshot>`); lookup
   before `compute_winners` in `compute_map`'s loop; on a
   hit, populate both maps and skip collect/winners/
   identity/all_props for that element; on a miss, compute
   normally and insert. Invalidation per §1. The probe
   instrumentation is removed before shipping (no permanent
   `Instant` pairs in the hot path — M77 exists precisely
   because timer overhead is now visible).
3. **Tests.** The M74 differential tests (4/4) + cascade
   tests (11/11) + reconcile test (1/1) pass UNMODIFIED.
   New adversarial tests: same attrs different sibling
   position (`:first-child` / `+` combinator), same attrs
   different parent style, stylesheet change after cache
   warm (invalidation), LRU eviction (33rd distinct
   identity evicts the 1st — the evicted element still
   computes correctly).
4. **Eval doc** `docs/SHARING_CACHE_EVALUATION.md` §§1–6
   with the probe numbers and the before/after numbers,
   and one ROADMAP line.
5. **Nothing else.** No change to the per-pass winner
   table, no rule-tree work, no bucket redefinition.

## §3 — Gates

### Gate 1 — the cache earns its keep

- **Probe bar (before any cache is built):** cross-document
  hit rate **≥ 50% of elements** on doc B AND projected
  wall saving **≥ 20%** on doc B. Below either, measured
  no-win, no cache ships.
- **After implementation (if built):** second-document
  profile wall cut **≥ 20%** vs the same document computed
  cold (same bench, same fixtures); collect + winners +
  identity buckets reduced accordingly on doc B; first
  (cold) document wall within noise of the M77 baseline
  (the cache must not tax the cold path — key cost
  measured separately and reported).
- Shipped goto on a second navigation (same site, new
  document) improved or within noise — measure it if the
  bench supports it, otherwise say so plainly.

### Gate 2 — zero drift

Battery vs M77 parent baselines (default 1221, real-text
1241, no-default 1221, stub 45, true-no-default 70/47
failure set byte-identical, M11 ✓✓, fuzz 2000/2000),
regressions 73/73 effective, raw 9/9, Gate 3 23/23.
Differential tests (M74) 4/4 UNMODIFIED, cascade 11/11,
reconcile 1/1, new adversarial tests green.

### Gate 3 — the eval doc is consistent with the logs

Every number in the eval doc traceable to a log file in
`~/workspace/m78-logs/`; the probe numbers and the
before/after numbers from the same bench and fixtures.

## §4 — Method (builder)

1. Write the probe, run it, report the hit rate +
   projection in the eval doc draft FIRST. Decision point
   (§2.1) — do not build the cache on a hunch.
2. If the bar clears: implement §2.2, then bench
   before/after (cold doc A + warm doc B), shipped goto.
3. Battery + regressions + raw + Gate 3 (drivers copied
   from `~/workspace/m77-logs-v/`, `L=` updated first).
4. Eval doc §§1–6 + ROADMAP line. If Gate 1 is not met,
   say so plainly with the numbers — do not tune the
   thresholds to fit the result.

## §5 — Out of scope

- Rule tree / RuleCache (the M73 §6 rec 2 follow-on that
  M75 already covered a different way — do not reopen).
- Changing the per-pass winner table. (b) lazy fill /
  (c) `CssValue` interning (M76 §6 rec 3 — El's decision,
  not a chain step). Reducing the `Instant` pair count
  (M77 §6 rec 3 — a design decision, not this milestone).
  M79.
