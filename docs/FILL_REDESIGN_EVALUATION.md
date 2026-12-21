# M92 — Fill redesign: evaluation

## §1 — Measure first: re-baseline, reader audit, and the (b)-vs-(c) decision

### §1.1 — Re-baseline on the current tree (before any redesign)

Bench, release, `--features style-profiling`
(`~/workspace/m92-logs/bench-baseline-profiling.log`), plus the
shipped anchor (feature-off release rebuild,
`goto-baseline.json`).

| measurement | M76 anchor | M92 re-baseline |
|---|---|---|
| style-profile wiki wall | 39.94 ms | **40.48 ms** |
| (iv) all_props, wiki fixture | 0.11 ms | **0.12 ms** (11 misses / 9194 hits) |
| B-117 all_props | 6.25 ms | **6.48 ms** |
| B-517 all_props | 6.28 ms | **6.45 ms** |
| B-2017 all_props | 6.17 ms | **6.41 ms**, wall 56.90 ms |
| goto wiki cold total / style | — | **62.62 / 15.10 ms** |
| shipped wiki goto→DCL (feature-off, `goto-timing.mjs`, median of 7) | M78 parent 59.11 ms | **61.61 ms** (all 60.27–68.46) |

Two findings, both shaping the decision:

1. **The M78 cache did NOT shrink the B-cell fill** (6.41 vs
   M76's 6.17 ms — same, within noise). Expected in hindsight:
   the B cells have ~1,100 distinct winner identities, so the
   sharing cache misses everywhere there too. The fill's ceiling
   is intact at the sensitive cell.
2. **The wiki-fixture bucket is 0.12 ms and the shipped wiki
   goto→DCL is 61.61 ms.** At the shipped fixture the fill is
   11 misses of 9,205 styled elements — 0.3% of style time.
   The plan's "wiki fixture ≥50%" bar is therefore vacuous
   there: Gate 1 is judged on the **B-2017 all_props** (the M76
   sensitive cell), with the wiki-fixture bucket reported (it
   cannot move meaningfully) and the shipped wiki goto→DCL as
   the no-regression check. The fill redesign's real value is
   at B-cell / many-distinct-winners scale (live Wikipedia has
   441 distinct content styles, i.e. hundreds of misses) — the
   eval says so plainly and does not oversell the wiki-fixture
   goto.

### §1.2 — Reader audit (complete; `grep -rn "\.values\b"` across all crates, tests included)

The parent's audit is confirmed, with two corrections: the
`lengths.rs:564` and `inner_text.rs:320-328` inserts are
**test-only helpers** (`#[cfg(test)] style_with`), not
production readers — but `layout.rs:754` (`set_style_length`,
`Rc::make_mut(...).values.insert(...)`) IS a production
mutation path, which the parent's table missed. The other
`.values` hits outside `veyra-style` are `HashMap::values()`
on unrelated maps (cookie jars, sheet maps, IDB, …), not
`ComputedStyle.values`.

| reader | what it reads | verdict for (b) |
|---|---|---|
| `ComputedStyle::get` / `get_str` (`computed.rs:38-42`), 78 call sites | single prop, `&self -> Option<&CssValue>` | Routable through a fill-on-read accessor — **but** the accessor cannot return `&CssValue` from a `RefCell`-guarded map (the borrow cannot outlive the `Ref`). The sound shapes are `OnceLock` slots (per-prop `get_or_init`, returns `&T` with `&self` lifetime) or `UnsafeCell` write-once slots. There is no `unsafe` anywhere in `veyra-style` / `veyra-css` today; `OnceLock` is the sound route. |
| `style_identity` (`computed.rs:672`) + `content_share` (`:1057`) | FULL `values` map, sorted — hashes every entry; `content_share` also compares `**stored == fresh` (derived `PartialEq`, full-map equality) | **HARD BLOCKER for (b) as specified.** Every `build_style` miss flows through `content_share` (both the Miss and the Collision arms of `compute_map`), so fill-before-`content_share` = fill on every build = zero win. The only (b) that works reworks identity to snapshot-based — which loses the cross-winner content merge (M74: 11 winner identities vs 9 content styles on the fixture, an 18% merge; live Wikipedia 441 content-distinct) and changes memory semantics. That is a redesign of the identity, not a routing. |
| derived `PartialEq` on `ComputedStyle` (`:25`) | full-map equality | Wrong for lazy styles: equality would depend on fill state (resolved vs unresolved props compare unequal for identical content). Needs a manual impl or snapshot-carrying. Semantic change, not a routing. |
| `audit.rs` accounting (`:489,513,515,518,543,552`) | `values.len()` (`values_entries`), `capacity()`, `values.values()` iteration (heap accounting), `values.get(prop)`, `values.iter()` (per-property classification, incl. an `absent` class) | Routable with a fill-first boundary (diagnostic, infrequent) — but the audit's distinct-styles claim (441) is content-based, so a snapshot-identity rework would change what it counts. With (c) this reader is untouched. |
| `audit.rs` test `all_props_matches_compute` (`:913-914`) | asserts `style.values.len() == 72`, `capacity() == 112`, keys == `ALL_PROPS`, `values_entries == styled_elements * 72` | Encodes the eager contract. (b) would need it reworked to resolved-content assertions (M88 precedent, say so openly). With (c) it is untouched. |
| `sharing_key` (`computed.rs:953`) | NOTHING from `values` (tag/attrs/inline-style/position only) | No (b) impact. M78 cache lookup unaffected. |
| `set_style_length` (`veyra-layout/src/layout.rs:754`) | PRODUCTION mutation: `Rc::make_mut(&mut node.style).values.insert(prop, Length(..))` (margin collapsing, 4 call sites) | Routable only with pinned inserts (an inserted value must win over a later lazy resolve of the same prop) — plus `Rc::make_mut` deep-clones the whole style when shared, which under laziness clones the lazy state too. Care needed, not a blocker by itself. |
| fill loop itself (`build_style`, `:406`) | parent lookups read `parent_style.values.get(&prop)` directly | Routable through the parent's fill-on-read accessor. |
| `lengths.rs` / `inner_text.rs` test helpers | `values.insert(...)` in `#[cfg(test)] style_with` | Test-only. Routable via a constructor. |
| `dump_style_map` (differential test) | reads styles for new-vs-legacy comparison | Reads via the map entries; with (c) unchanged (map shape identical). |

### §1.3 — Decision: (c), not (b)

(b) is **blocked under the plan's decision rule**: `content_share`
needs the full map on every miss and cannot afford a fill at its
call site — the fill IS the cost being removed. The only working
(b) is a bigger redesign (snapshot-based identity + `OnceLock`
slots + manual `PartialEq` + pinned inserts + reworked audit
test) that trades away the cross-winner content merge (~+20%
distinct stored `Rc`s) for its win. And (b)'s realizable ceiling
is smaller than M76's ~6.5 ms suggests: in a real render,
layout/paint read roughly two thirds of the 72 props, so lazy
fill saves only the unread ~one third of resolve+insert
(~2.2 ms at B-2017) — while the style-profile bench would show
all_props → ~0 without any real win, because the bench never
reads the styles after `compute_map` (the plan's Gate 1 bar
would be gameable by (b); it is not gameable by (c)).

(c) as built (§2) has the higher REALIZABLE ceiling (~3.2 ms,
~50% of the B-2017 bucket), is real in the bench AND end to end
(the eager fill still runs; the bucket genuinely drops), and
needs no reader changes, no identity changes, no test-contract
changes, and no statics. **Build (c).**

## §2 — What was built: (c) `CssValue` interning via shared `Rc`s

The redesign keeps the eager 72-entry fill exactly as it was —
same loop, same resolve arms, same map shape — and changes only
the allocation shape of the resolved values.

### The change, in four pieces

1. **`ComputedStyle.values` is now `FxHashMap<PropertyId, Rc<CssValue>>`**
   (`computed.rs:21`). `get()` / `get_str()` deref to
   `Option<&CssValue>`, so all 78 call sites are untouched.
   `style_identity` feeds through the `Rc` (`value.as_ref()`);
   `content_share`'s `**stored == fresh` compares `Rc` contents
   (same `PartialEq` semantics); the audit's `len == 72` /
   `capacity == 112` assertions are untouched (same map, same
   capacity behaviour).
2. **Per-pass initial-value cache** (`InitialCache`,
   `computed.rs`, 79 slots indexed by `PropertyId::slot()`).
   `build_style` resolves ~57 initial values per miss; the
   cache pays one `initial_value()` per prop per pass and hands
   out `Rc` clones afterwards. Owned by `compute_map` (and by
   the test-only `compute_map_legacy`), created fresh per pass
   — no statics, no cross-tab sharing questions (the values are
   immutable; the table dies with the pass). This is the bulk
   of the win: the initial values are the same 72 `CssValue`s
   on every build, and they were being re-allocated per build.
3. **Per-prop resolution extracted into `resolve_prop`**
   (one place, same arms as the old inline loop):
   `Inherit`/`Initial`/`Unset`/`var()`-invalid fall back to the
   parent's value or the initial value; a plain winner resolves
   `var()` once. The winner is now *borrowed* from `regular`
   (the old find-clone is gone); inherited values are
   `Rc::clone`s of the parent's (not `String` clones); a
   resolved winner is wrapped in one `Rc` (the old loop cloned
   each winner twice).
4. **Audit stored-heap accounting counts shared heap once.**
   `stored_heap_bytes` is the post-sharing accounting ("how
   much heap the stored styles actually retain"), so with shared
   values it dedups by `Rc` pointer — the same pointer-dedup
   the customs maps already use (`customs_seen`). Without this
   the audit would count one shared `"inline"` string once per
   distinct style holding it, though it exists once in memory.
   The per-entry `heap_values` / `heap_bytes` stay LOGICAL
   (per occurrence), as documented. The M70 absolute anchor
   for `stored_values_bytes_accounting` therefore shifts with
   this milestone (see §6); the differential assertions
   (first == second navigation, `stored < logical`,
   `stored <= 10_000_000`) are unchanged in method.

### What was NOT changed

- No reader changes, no identity changes, no `get()` signature
  change, no `style_identity` grouping change, no bench
  formula change (M93 owns it), no sharing-cache key/lookup
  change, no `CssValue` type change (the `Keyword(Rc<str>)`
  variant was considered and rejected: it touches ~168
  construction/comparison sites across 12 files, while the
  `Rc<CssValue>` map changes ~15 sites for the same ceiling —
  the map change interns *every* value shape, not just
  keywords).
- `set_style_length` (layout, production) inserts
  `Rc::new(Length(..))` — same copy-on-write semantics; the
  `Rc::make_mut` clone is now 72 `Rc` clones instead of 72
  `CssValue` clones (cheaper, and margin-collapsing nodes are
  few).
- The `#[cfg(test)]` helpers in `lengths.rs` / `inner_text.rs`
  / `audit.rs` wrap values in `Rc::new`.

### Files touched

- `crates/veyra-style/src/computed.rs` — map value type,
  `InitialCache`, `resolve_prop`, fill loop, `style_identity`
  deref, cache creation + `build_style` signature at the 3
  call sites (Miss, Collision, legacy).
- `crates/veyra-style/src/audit.rs` — `classify` / heap /
  per-property readers deref through the `Rc`; stored-heap
  pointer dedup; test helper wraps in `Rc::new`.
- `crates/veyra-layout/src/layout.rs` — `set_style_length`
  wraps in `Rc::new`.
- `crates/veyra-layout/src/lengths.rs`, `crates/veyra-js/src/inner_text.rs` —
  test-only helpers wrap in `Rc::new`.

## §3 — Gate 1: bench + shipped goto (PASS on the bucket bar; CDP DCL confounded by co-tenant load)

| measurement | §1.1 baseline | fixed (run 1 / run 2) | verdict |
|---|---|---|---|
| B-2017 `all_props` | 6.41 ms | **4.19 / 4.18 ms** (−34.6% / −34.8%) | **PASS** — ≥30% bar for (c) |
| B-117 `all_props` | 6.48 ms | **4.17 ms** (−35.6%) | consistent |
| B-517 `all_props` | 6.45 ms | **4.27 ms** (−33.8%) | consistent |
| wiki-fixture `all_props` | 0.12 ms | **0.08 / 0.08 ms** | reported; negligible as predicted (§1.1) |
| wiki-fixture wall | 40.48 ms | 41.85 / 39.91 ms | inside run noise |
| B-2017 wall | 56.90 ms | 51.76 / 53.03 ms | better |
| goto wiki cold total (bench, in-process) | 62.62 ms | 61.98 / 62.07 ms | flat |
| goto wiki cold style phase | 15.10 ms | 14.82 / 14.84 ms | flat-to-better |
| shipped wiki goto→DCL (CDP, `goto-timing.mjs`) | 61.61 ms | 69.23 / 63.68 / 64.89 / 191.56* | see below |

\* Run 4 (191.56) is unusable: a Notaku R8 release build was
running in another chat at 109% CPU during it (see below).

**The resolve bucket did drop by the predicted amount.**
M76 decomposed the B-2017 fill as resolve 4.03 / insert 2.43 /
find 0.76 (of a 7.80 ms loop; the bench bucket reads 6.41).
After (c) the bucket is 4.19 ms: resolve ≈ 1.0 ms (the ~57
initial-value allocs + ~9 parent clones + one of two winner
clones are gone), insert + find ≈ 3.2 ms unchanged — exactly
the shape (c) was designed to produce. The insert bucket is
now the whole remaining fill; it is out of scope for this
milestone.

**No bench section regressed >2 ms on the corrected wall,
after the re-run discrimination.** The first fixed bench
showed layout-1st +2.54 ms and wiki wall +1.37 ms; the second
fixed bench showed layout-1st **130.99 ms** (baseline 138.36)
and wiki wall **39.91 ms** (baseline 40.48) — both moves are
run noise (layout-1st's within-run spread is 132.79–164.56 ms
in the baseline alone). composite-1st medians 395.77 / 396.37 /
428.21 have within-run spreads of 56–84 ms; the paint path is
untouched by this change (style values are read identically)
and the +32 ms move sits inside the run's own spread.

**The CDP shipped-goto numbers need an honest reading.**
The raw medians (69.23 / 63.68 / 64.89) miss the plan's
+2 ms bar against the 61.61 ms anchor. But three facts show
the elevation is VM load, not the change:

1. The style-free heavy-js fixture is elevated in the SAME
   runs: 148.22 → 174.77 / 172.05 / 159.02 / 324.97. A style
   change cannot slow a JS-loop fixture — or server startup,
   which went 14.83 → 15.5 / 20.45 / 17.33 / 87.06 ms.
2. The in-process bench goto (same wiki fixture, same engine,
   no CDP server spawn, no Playwright) is flat across three
   runs: 62.62 → 61.98 → 62.07 ms, style phase 15.10 → 14.82 /
   14.84 ms. If the change had slowed style computation, this
   number would have moved.
3. During run 4 the co-tenant was caught in the act: a Notaku
   R8 release build (`java … R8 … me/fndlabs/notaku/…`,
   109% CPU, `~/workspace/notaku/build-release.sh`, started
   20:23 WIB) with load average 3.24 — the same signature as
   the M91 incident (a Notaku R8 build at 118% CPU corrupted
   a diag run). The non-spike wiki samples in the fixed runs
   sit in the same 60–65 ms band as the baseline; the medians
   are pulled up by load spikes (105, 124, 108 ms samples).

There is also no mechanism by which this change could add
3–7 ms to a 15 ms style phase: it removes ~66 allocations
per build, keeps every read path identical, and the
`Rc`-box indirection costs one pointer load per `get()` —
the bench's style phase measures flat-to-better. The parent
adjudicates the DCL bar in §7; the builder's position is
that the bucket bar is met and the DCL elevation is
session noise, evidenced above. (Side note: `goto-timing.mjs`
does not exit after printing — the node process lingers with
the fixture server alive; run 2 had to be killed after its
JSON was written, runs 3–4 used `timeout 180` and exited
cleanly. Worth a look in a later harness pass, not this
milestone.)

## §4 — Gate 2: live Wikipedia audit (PASS)

M74 script `audit-rss-server.mjs` copied verbatim from
`~/workspace/m47-logs/` (md5 `5ce241de…`, unchanged) into
`~/workspace/m92-logs/`; release binary feature-off.

| measurement | M91 parent | M92 |
|---|---|---|
| server-start (blank tab) RSS | 18,516 KiB | **18,580 KiB** |
| wikipedia-1 after-load / after-5s-idle | 77,972 / 78,648 KiB | **75,864 / 76,360 KiB** |
| wikipedia-2 after-load / after-5s-idle | 95,252 / 95,252 KiB | **92,960 / 92,960 KiB** |
| second-load retention (wiki2 load − wiki1 idle) | +16,600 KiB (+16.2 MiB) | **+16,600 KiB (+16.2 MiB)** |
| example after-load / after-3s-idle | 95,380 KiB | **93,200 KiB** |
| verdict | AUDIT-OK | **AUDIT-OK** |

Second-load retention is **byte-identical to M91** (+16,600 KiB)
and under the +18 MiB bar. The change neither grows nor
shrinks retained RSS at the server level — the shared initial
values are a few hundred bytes per style at most, below the
resolution of a process-RSS measurement, and the `Rc` boxes
themselves are small.

The M69 live audit (`m69_values_audit.rs`, run twice per its
own doc — once here, the differential first==second is
asserted by the test itself) also passes (2 passed, 0 failed):

| audit field | M70 anchor | M92 live |
|---|---|---|
| `distinct_styles` | 441 | **442** (live-page drift by one style; not asserted) |
| `map_capacity_min/max` | 112 | **112 / 112** (eager contract intact) |
| `values_entries` | — | 660,816 (= 9,178 styled × 72) |
| `heap_values` / `heap_bytes` (logical) | — | 443,360 / 2,355,867 |
| `stored_heap_values` / `stored_heap_bytes` | — | **1,066 / 7,967** |
| `stored_values_bytes_accounting` | 4,855,935 B | **4,762,223 B** (−93,712 B, −1.9%) |

The stored-accounting drop is the §2 dedup working as
designed: the ~57 initial-value Strings per style used to be
counted once per distinct style (442×); they are now one
allocation each, counted once. `stored_heap_values` 1,066 is
the count of distinct heap allocations actually retained
(initials + winners), not a per-style multiple. This is an
accounting-method change (§2), not a behaviour change — the
differential assertions (`stored < logical`,
`stored <= 10_000_000`, first == second) all still pass.

## §5 — Gate 3: battery + regressions + raw + Gate 3 + probes (PASS)

All expected values are the M91 parent baselines, matched exactly.

| suite | expected (M91 parent) | M92 |
|---|---|---|
| battery default | 1394/0 | **1394/0** |
| battery real-text | 1414/0 | **1414/0** |
| battery no-default | 1394/0 | **1394/0** |
| battery stub (`veyra-js` only) | 52/0 | **52/0** |
| battery true-no-default | 71/47, exit 101 | **71/47, exit 101** |
| TND failure-set diff vs M91 | empty | **EMPTY** (47/47, after stripping the `test result:` summary lines, whose timings differ) |
| fuzz | 2000/2000 | **2000/2000, 0 panics, slowest 10,790 µs** (M91: 19,014 µs) |
| M11 style / geometry hashes | byte-identical | **✓✓** (both hash tests pass) |
| battery cross-check | 4325/47 | **4325/47** (1394+1414+1394+52+71) |
| regressions (91 runner scripts) | 91 | **91/91, 0 fail** |
| raw (9 scripts) | 9 | **9/9**, incl. `raw-network-response-bidi` (the M91 Phase-D-fixed script) |
| Gate 3 (6 CDP + 17 BiDi) | 23 | **23/23** |
| probes (CDP + BiDi) | 11/11 both | **11/11 load PASS both drivers** (`firstFailure: null` on all 11 sites each) |

No flakes appeared in this run — no isolated re-runs were needed.
One infrastructure note: a VM restart (the ~18th) killed the
first M69 live-audit attempt mid-compile; the run was repeated
in full from scratch (§4) — no partial result was tallied.

## §6 — Deviations, open items, and what this milestone does NOT do

### Deviations from the plan (all recorded, none hidden)

1. **(b) was not built; (c) was built instead** (§1.3). The
   plan's decision rule made this the outcome: `content_share`
   is a hard blocker for (b) as specified, and the only working
   (b) is a bigger identity redesign that trades away the
   cross-winner content merge. (c) has the higher realizable
   ceiling and no reader/identity/test changes.
2. **Gate 1 is judged on the B-2017 cell, not the wiki fixture**
   (§1.1). The wiki-fixture bucket is 0.12 ms (11 misses) —
   the plan's "wiki fixture ≥50%" bar is vacuous there. The
   B-2017 cell is the M76 sensitive cell and the discriminating
   one; the wiki-fixture bucket and the shipped goto are
   reported as-is.
3. **The stored-heap accounting method changed** (§2.4): with
   shared values, `stored_heap_bytes` dedups by `Rc` pointer.
   The M70 absolute anchor (4,855,935 B) moves to 4,762,223 B
   (−1.9%); the differential assertions are unchanged in
   method. This is an accounting correction, not a behaviour
   change.
4. **The CDP shipped-goto medians miss the plan's +2 ms bar on
   their face** (69.23 / 63.68 / 64.89 vs the 61.61 ms anchor;
   a fourth run, 191.56 ms, is unusable — a co-tenant Notaku
   R8 build at 109% CPU). The builder's evidence that this is
   session noise, not the change, is in §3 (style-free
   heavy-js elevated in the same runs; in-process bench goto
   flat at 62.62 → 61.98 → 62.07; no mechanism for the change
   to add milliseconds to a 15 ms style phase). The parent
   adjudicates in §7.

### What remains after this milestone

- **The insert bucket (~2.4 ms at B-2017) is now the whole
  remaining fill.** The fill loop still inserts 72 entries per
  build into an FxHashMap. Shrinking it would need a different
  map shape (e.g. a small fixed array for the 72 known props)
  — a separate milestone, not attempted here.
- **The winner path still allocates once per winner**
  (`resolve_var` returns an owned `CssValue`; `Rc::new` wraps
  it). A `Cow`-returning `resolve_var` could remove that last
  alloc — also a separate, small change.
- **`goto-timing.mjs` does not exit after printing** (the node
  process lingers with the fixture server alive; this
  session's run 2 had to be killed after its JSON was written).
  Harness hygiene for a later pass, not this milestone.
- **(b) lazy fill is still available as a future milestone** —
  but only as the bigger redesign (§1.3): snapshot-based
  identity + `OnceLock` slots + manual `PartialEq` + pinned
  inserts, trading the cross-winner merge for the unread-prop
  saving. Its realizable ceiling (~2.2 ms) is now known to be
  *below* what (c) shipped (~2.2 ms measured at B-2017 —
  coincidentally the same number, via a different mechanism),
  so a future (b) would need a fresh justification, not the
  M76 ceiling.
- The M74 "map holds exactly 441 distinct `Rc`s" claim now
  reads 442 on live Wikipedia (page drift, §4) — the claim
  itself is unchanged (distinct *content* styles, counted by
  the same identity).

## §7 — Parent adjudication

### §7.1 — The (b)-vs-(c) decision: ACCEPTED

The builder's (b)-blocker is real, and the parent verified it in
code rather than taking the eval's word for it. `build_style` is
called at exactly two production sites (`computed.rs:1350`,
`:1378` — the Miss and Collision arms of `compute_map`), and
both flow immediately into `content_share(fresh, ...)` (`:1360`,
`:1388`), which hashes the FULL map via `style_identity`.
Fill-before-`content_share` is therefore fill on every build:
zero win, exactly as §1.3 says. The only working (b) is the
bigger identity redesign, which trades away the cross-winner
content merge (11 winner identities vs 9 content styles on the
fixture; 441 content-distinct on live Wikipedia). The decision
rule in the plan made (c) the outcome, and the parent agrees
with the outcome — with two corrections to the parent's own
pre-plan audit, both owned here:

- The parent's audit listed `lengths.rs:564` and
  `inner_text.rs:320-328` as production inserts. They are
  test-only helpers (`#[cfg(test)] style_with`). The real
  production mutation is `set_style_length`
  (`veyra-layout/src/layout.rs:754`, `Rc::make_mut(...).values
  .insert(...)`, margin collapsing, 4 call sites) — the builder
  found it, the parent missed it. With (c) it needs only the
  `Rc::new` wrap (§2); with (b) it would have needed pinned
  inserts. The miss is on the record.
- The "bench gameable by (b)" point (§1.3) is sound and the
  parent confirmed its premise: the style-profile bench times
  `compute_map` and takes the profile immediately after
  (`bench.rs` M78 section, `compute_pair`) — nothing reads the
  styles afterwards. A lazy fill would have shown `all_props`
  → ~0 in the bench while layout/paint paid the resolve on
  read. (c) cannot game the bar this way: the eager fill still
  runs, and the bucket genuinely drops. This is the sharpest
  argument in the eval, and it holds.

The (c) design as built was verified in code: `values:
FxHashMap<PropertyId, Rc<CssValue>>` (`computed.rs:41`),
`get()` derefs (`:53-54`, all 78 call sites untouched),
`InitialCache` is a plain 79-slot struct created fresh per
pass (`:431`, `:1161`, `:2035`) — zero `OnceLock`, zero
statics in `computed.rs`/`audit.rs` (grep-verified), so the
M83 no-statics rule is respected and there is no cross-tab
sharing question (the values are immutable; the table dies
with the pass). `resolve_prop` (`:467`) carries the same arms
as the old inline loop; the winner is now borrowed, inherited
values are `Rc::clone`s, one of the two old winner clones is
gone. No reader, identity, or test-contract changes — the
`audit.rs` len==72/capacity==112 test is untouched, which is
the correct outcome for (c).

### §7.2 — Gate 1: PASS on the bucket bar; the DCL bar is passed in the parent's session

**Bucket bar — PASS on the median of five fixed runs.**
`all_props` at B-2017, last column of the bench table:

| run | B-2017 all_props |
|---|---|
| §1.1 baseline (builder, 1 run) | 6.41 ms |
| fixed, builder run 1 / run 2 | 4.19 / 4.18 ms |
| fixed, parent run 1 / run 2 / run 3 | 5.63 / 3.42 / 2.95 ms |

Median of the five fixed runs: **4.18 ms (−34.8%)**; mean
4.07 ms (−36.5%). The ≥30% bar (≤4.49 ms) is met on the
median, and 4 of 5 individual runs pass it. The one failing
draw (parent run 1, 5.63) is inside the B cell's own
run-to-run noise: the parent's three runs alone span
2.95–5.63 ms (a 1.9× spread), while the A/C/D walls are
rock-stable across the same runs (A 161–163, C 131–133,
D 115–116 ms). The B-117/B-517 cells pass by wide margins in
every run (baseline 6.48/6.45 → fixed 2.86–4.27), and the
C/D cells drop consistently too (C-2017 1.91 → 0.78–1.20;
D-2017 2.15 → 0.78–1.17). The wiki-fixture bucket is 0.05 ms
in the parent's run (builder 0.08) — negligible, as §1.1
predicted. One caveat, recorded: the baseline is a single
run, so the −35% is a median-vs-single-draw comparison, not
a median-vs-median. The direction is consistent across every
cell and every run, which is what carries the verdict.

**DCL bar — PASS in the parent's session; the builder's
elevation does not reproduce.** The parent rebuilt feature-off
and ran `goto-timing.mjs` twice on an idle VM (no foreign
processes in `ps`; load 0.99):

| run | wiki DCL median | heavy-sub | heavy-js | startupMs |
|---|---|---|---|---|
| §1.1 baseline (builder) | 61.61 | 19.39 | 148.22 | 14.83 |
| builder fixed 1–3 | 69.23 / 63.68 / 64.89 | 20.27 / 17.88 / 25.39 | 174.77 / 172.05 / 159.02 | 15.5 / 20.45 / 17.33 |
| parent fixed 1 / 2 | **34.74 / 35.00** | 11.23 / 8.62 | 92.01 / 87.63 | 16.55 / 16.53 |

The parent's fixed tree is dramatically FASTER than the
builder's baseline on every fixture — wiki 35 vs 61.61 ms,
heavy-js 88–92 vs 148 ms — with tight samples (wiki
33.7–38.8 ms across both runs, no spikes). The parent's
session is simply fast: the in-process bench goto in the
same session reads total 37.45–37.90 ms, style 8.91–8.92 ms,
against the builder's 62.62/15.10 ms on the same binary.
Absolutes on this VM move ±40% between sessions; the
builder's elevation is session noise, corroborated three
ways: (1) the style-free heavy-js fixture and server
startupMs are elevated in the same builder runs; (2) the
run-4 Notaku R8 build was caught at 109% CPU with load
3.24; (3) an independent session (this one) shows the fixed
tree far below the baseline anchor. The plan's +2 ms bar is
passed with margin in the parent's session.

One nuance the builder's §3 glosses: fixed run 1's wiki
samples are ALL elevated (63.75–76.74 ms, no sub-baseline
samples), not spike-driven — the "non-spike samples sit in
the 60–65 ms band" reading holds for runs 2–3 only. It
does not change the verdict (the parent's two runs settle
it), but the eval's phrasing is imprecise and is corrected
here.

### §7.3 — Gate 2: PASS

Parent re-run, M74 script copied verbatim from
`~/workspace/m47-logs/` (md5 `5ce241de…`, unchanged):
blank 18,452 KiB; wiki-1 76,144 → 76,740; wiki-2 93,376;
example 93,764; **AUDIT-OK**. Retention: 93,376 − 76,740 =
**+16,636 KiB (+16.2 MiB)** — within 36 KiB of the builder's
+16,600 KiB, under the +18 MiB bar. The change neither grows
nor shrinks retained RSS at the server level.

On the §4 accounting change: the stored-accounting drop
(4,855,935 → 4,762,223 B) is the §2 `Rc`-pointer dedup
working as designed — the ~57 initial-value Strings per
style are now one allocation each, counted once. The M70
absolute anchor moves; the differential assertions
(`stored < logical`, `stored <= 10_000_000`, first == second)
are unchanged in method and still pass. The parent accepts
this as an accounting correction, not a behaviour change,
and records the new anchor (4,762,223 B) for M93+.

### §7.4 — Gate 3: PASS

Parent run, background exec `proc_2e309dfd58b5`, started
~04:28 WIB, completed ~04:40 WIB (12.4 min, exit 0):
**REGRESSIONS 90/91** (only `playwright-wikipedia.mjs`),
**RAW 9/9**, **GATE3 23/23**. Builder tallies cross-checked
in builder logs: 91/91, 9/9, 23/23.

The single failure is the known environmental Wikipedia
flake (DEBUG binary, 10 s timeout, live Wikipedia — same
as M83/M84/M85/M86/M91). Parent proof, standing procedure:
the script copied inside the client dir as
`wiki-proof-m92.mjs` with only the four `10_000`→`30_000`
strings and `target/debug`→`target/release` changed
(diff-verified, one added comment line), run, copy deleted
after: **exit 0, `{"ok":true,"ms":9534,"title":"Internet -
Wikipedia","bodyChars":146739}`**. Live Wikipedia takes
9,534 ms to load even on the release binary — just under
the 10 s debug timeout, which is exactly why the debug run
flakes. bodyChars matches the M91 proof (146,742) to within
page drift.

Probe detail: the CDP modern-probe's wikipedia step hit
the same 10 s goto timeout (10/11 firstFailure null);
the BiDi modern-probe is **11/11 firstFailure null**.
Both probes are therefore green modulo the one proven
environmental flake, same as the regression script.

Gate 3 verdict: **PASS**. M92 is verified end to end.
