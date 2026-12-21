# M92 — Fill redesign: lazy fill (b) primary, `CssValue` interning (c) fallback

## §0 — What this milestone is

M76 proved the 72-property eager fill's cost is **allocation-shaped,
not lookup-shaped** (resolve 51.7% / insert 31.2% / find 9.7% at the
B-2017 cell) and that no in-scope tweak reaches the gate: slot-indexed
winners ceiling 0.76 ms, static initial-value table ~0.1 ms, winner
move-through-`resolve_var` ~0.1 ms — all CLOSED, measured bounds.
The remaining movers are the two redesigns M76 §6 rec 3 named:

- **(b) lazy fill** — don't build the 72-entry map per miss at all;
  fill on read. Removes the resolve AND insert buckets together
  (~6.5 ms of 7.8 ms at B-2017).
- **(c) `CssValue` interning** — share the resolved values (most
  are `Keyword(String)`) so the ~60 allocations per build become
  pointer clones. Removes most of the resolve bucket (~3–4 ms).

This milestone builds **(b) first**. (c) is the fallback if (b)'s
reader audit finds a hard blocker (see §1.2). A measured no-win on
both is a live outcome: revert in full, report the measurement
(M76 plan §3.3 precedent — a recorded no-win, not a failed
milestone, and not a shipped no-op).

Two things changed since M76's numbers, and the plan accounts for
both:

1. **M78's sharing cache now skips the fill on hits.** The fill
   runs only on cache MISSES. M76's ~7.8 ms was pre-M78. The
   builder MUST re-baseline the fill's share on the current tree
   (§1.1) before choosing — the economics may have moved.
2. **M93 (harness) comes next, not now.** The bench formula is
   known to over-count by ~1.84 ms and reconcile is 79.3%
   (M77 §7.3). Do NOT fix the formula in M92 — that is M93's
   job. M92 compares with the SAME formula (M74–M77 corrected
   wall, comparability preserved) and gates on the direct
   `all_props` timer, not the corrected wall.

## §1 — Measure first, then build

### §1.1 — Re-baseline the fill on the current tree (before any redesign)

- Run the bench style sections on the current tree
  (`--features style-profiling`, same harness as M73–M77) and
  record the `all_props` bucket at the wiki fixture + the B-2017
  cell, and the shipped wiki goto→DCL via `goto-timing.mjs`
  (parent anchor M78: 59.11 ms; M74 shipped goto total 49.42 ms,
  style 18.77 ms). These are the §1 numbers in the eval doc, and
  Gate 1 (§4) is judged against them.
- Record the fill's share of style time: if the M78 cache has
  already shrunk the fill below ~2 ms of the wiki goto, say so
  plainly — the ceiling for (b) shrinks with it, and the gate
  (§4) is judged on the re-baselined share, not on M76's 7.8 ms.

### §1.2 — Reader audit (the (b) decision — do this BEFORE writing the redesign)

`ComputedStyle::get(prop)` reads `self.values.get(&prop)`
(`computed.rs:38-42`) — lazy fill intercepts at `get`. But the
eager map has OTHER readers, and each one decides whether (b) is
tractable. The builder must enumerate them in the eval (§1.2
table: reader, what it reads, verdict — routed through the
fill-on-read accessor, or hard blocker). The parent's audit found
these; the builder must confirm the list is complete
(`grep -rn "\.values\b"` across the crates, tests included):

| reader | what it reads | (b) consequence |
|---|---|---|
| `style_identity` (`computed.rs:672`) | FULL `values` map, sorted — hashes every entry + customs | **Sharpest constraint.** `content_share` (:1057) hashes the fresh style to dedup by content (M70). A lazy style must be FULLY filled before `content_share`, or `style_identity` must hash from the `WinnerSnapshot` instead. Fill-then-hash is the straightforward route; hashing from the snapshot is a redesign of the identity itself — say which one the build takes and why. |
| `PartialEq` on `ComputedStyle` (derived, :25) | full map equality — `content_share` compares `**stored == fresh` | A lazy style's equality must compare RESOLVED contents, not the sparse map. Either fill before compare, or implement `PartialEq` manually over resolved values. |
| `audit.rs` | `values.len()` (:513, the `values_entries` count), `values.capacity()`, `values.values()` iteration, `values.get(prop)`, `values.iter()` | The M69/M70 stored accounting (4,855,935 B) counts `len()`; a lazy map changes those counts unless the audit fills first. The audit is diagnostic — filling there is legitimate — but the numbers must be reported as filled-map numbers, not sparse ones. |
| `audit.rs` test (:913-914) | asserts `style.values.len() == 72` and `capacity() == 112` | **Encodes the eager contract in a test.** If (b) lands, this test must be updated to assert the resolved contents (via the accessor), not the map shape — and the eval must say so openly (M88 stale-assertion precedent). If the builder would rather not touch it, that is a vote for (c). |
| `sharing_key` (`computed.rs:953`) | NOTHING from `values` — tag/attrs/inline-style/position only | No (b) impact. The M78 cache lookup is unaffected; the cache stores `Rc<ComputedStyle>`, and a lazy cached style resolves identically for every element sharing the snapshot (the style is a pure function of the snapshot + parent). State this in the eval. |
| `lengths.rs:564` (`veyra-layout`) | `s.values.insert(prop, value)` — layout MUTATES a style's map | Inserts must keep working on a lazy map: either fill first, or write into the sparse map (and the filled view must then include the inserted value). |
| `inner_text.rs:320-328` (`veyra-js`) | `style.values.insert(...)` ×3 — synthetic styles | Same as above. |
| Fill loop itself (`build_style`, :406) | parent lookups read `parent_style.values.get(&prop)` directly | Parent reads must go through the parent's fill-on-read accessor — the parent's map may be sparse by the time the child fills. |

**Decision rule.** If every reader routes through the accessor (or a
fill-first boundary) with no semantic change, build (b). If any
reader is a hard blocker — a reader that needs the full map AND
cannot afford a fill at its call site, or a test/contract the
builder judges must not move — build (c) instead and say which
reader blocked (b). Do not build both in one milestone.

## §2 — The (b) design (lazy fill)

- `ComputedStyle` keeps the winners + the parent snapshot instead
  of the filled map at build time. `build_style` (:406) becomes:
  compute winners (unchanged), resolve customs (unchanged — the
  customs map is already shared `Rc`), store the winners +
  parent reference, return WITHOUT the 72-property loop.
- `get(prop)` / `get_str(name)` resolve on read: winner → resolve
  (`var()` / Inherit / Initial / Unset, same arms as the current
  loop) → cache the resolved value in the sparse map → return it.
  The resolve arms MUST be the same code as the current loop
  (extract the per-prop resolution into one shared fn used by both
  the lazy path and — if any eager path remains — the eager path;
  do not fork the semantics).
- Interior mutability: `get` takes `&self` today and every caller
  relies on that. The sparse cache needs `RefCell` (or the
  resolution stays uncached — resolve on every read, no cache).
  The builder chooses and justifies: `RefCell` + cache (one
  resolve per prop per style, same as eager) vs uncached resolve
  (simpler, but every `get` re-pays the resolve — measure it;
  layout reads the same props repeatedly, so uncached is likely
  a loss — prove it with the §1.1 numbers, don't assert it).
  Whichever is chosen, `ComputedStyle` stays `Clone` + `PartialEq`
  with resolved-content semantics (§1.2).
- Fill-first boundaries (where a full map is genuinely needed):
  `content_share` (before `style_identity`), the audit's
  accounting paths, and any reader from §1.2 that cannot route
  through the accessor. Each boundary is named in the eval with
  its reason — a boundary that fires on every element defeats
  the redesign; the eval must show the boundary fire rate.
- `build_style`'s pre-sized map (`fx_map_with_capacity(80)`)
  goes away with the eager loop; the sparse map grows only with
  what is actually read. The M12 comment about rehashing stays
  relevant only if the sparse map is pre-sized — say what the
  build does.
- **Out of scope:** (c) interning (unless (b) is blocked, §1.2);
  changing the sharing cache's key or lookup; changing `get`'s
  signature (it stays `&self -> Option<&CssValue>` — callers
  must not change); the bench formula (M93).

## §3 — The (c) fallback (only if (b) is blocked)

- Share resolved `CssValue`s so the ~60 allocations per build
  become pointer clones. The representation change is the
  builder's choice — `Rc<CssValue>` in the map, or a global
  intern table — but the choice must answer, in the eval:
  lifetime/ownership (a global table is process-wide state;
  the no-statics rule from M83/El's directive — zero `OnceLock`
  in `veyra-js` — applies by analogy: any process-wide table
  needs its lifetime and cross-tab isolation argued, not
  assumed), and the interaction with M70/M74's sharing layers
  (the sharing cache keys on values; interning must not change
  `style_identity` groupings or `PartialEq` outcomes).
- The eager contract stays: no reader audit needed, no test
  changes expected. That is (c)'s whole advantage — if (c)
  needs reader changes too, it has lost its reason to exist
  over (b); say so and revert to (b) or to no-win.
- Ceiling ~3–4 ms (resolve bucket only); the insert bucket
  (~31%) stays.

## §4 — Gates

### Gate 1 — the fill moves, nothing else regresses

- **Primary (the redesign's claim):** the `all_props` bucket at
  the wiki fixture drops by **≥ 50%** vs the §1.1 re-baseline
  (the (b) ceiling removes resolve + insert ≈ 83% of the fill;
  50% is the conservative bar that still proves the redesign
  works — if (c) is built instead, the bar is ≥ 30% of the
  bucket, matching its ~3–4 ms ceiling on the re-baselined
  share). Report the bucket + the B-2017 cell + the shipped
  wiki goto→DCL, all three, before/after.
- **No regression:** shipped wiki goto→DCL must not regress vs
  the §1.1 anchor by more than 2 ms (noise band from M74–M78);
  no bench section regresses by more than 2 ms on the corrected
  wall. The bench runs on an idle VM; the M73–M78 loaded-VM
  lesson applies (re-run + shape, never the first absolute).
- **M11 hashes byte-identical** (style `0x6a9085a8656cf962`,
  flex-grid `0xcb0928bc735737b3`; geometry layout-1000
  `0x4ce347036db9a169`, layout-10000 `0x4b8561e050956a0d`,
  layout-block `0x8c6fc9f7a14434c7`, layout-flex100
  `0xbe223f555cf2551a`, layout-grid10x10 `0xd91d7e71817466e3`,
  layout-flex-in-grid `0x096f805fbe8b3dbc`). If one moves, the
  change is WRONG — revert, never update the hash.

### Gate 2 — memory (live Wikipedia audit, M74 script unmodified)

Blank + wiki-1 + wiki-2 + example, `AUDIT-OK`. Second-load
retention ≤ +18 MiB (M74 anchor +16.9–17.1 MiB; M91 parent
re-measured +16.2 MiB). A lazy map that holds winners + parent
references must not retain MORE than the eager map did — the
audit is the check.

### Gate 3 — full suite on the final tree

Battery + regressions + raw + Gate 3 + probes, expected = the M91
parent baselines exactly (default 1394, real-text 1414,
no-default 1394, stub 52, TND 71/47, fuzz 2000/2000, M11 ✓✓,
regressions 91, raw 9, Gate 3 23, probes 11/11 both drivers).
Known flakes confirmed by the standing procedures (isolated
re-run / release+30 s proof), never by re-running until green.
Any deviation is diagnosed in the eval with its mechanism, not
averaged away. The `audit.rs` len==72 test (§1.2) is the one
expected test change — it must be updated openly if (b) lands,
never silently deleted.

## §5 — Eval doc

`docs/FILL_REDESIGN_EVALUATION.md`, §§1–6 by the builder
(§1 re-baseline + reader-audit table, §2 the design as built,
§3 Gate 1 numbers, §4 Gate 2, §5 Gate 3, §6 what remains open),
§7 left for the parent. State the (b)-vs-(c) decision and its
reason first, before the numbers. If the outcome is no-win on
both, the eval says so with the measured ceilings and the tree
is reverted in full (grep proof, as M76 §5 did).

## §6 — Notes for the builder

- Logs in `~/workspace/m92-logs/`; parent logs in
  `~/workspace/m92-logs-v/`. All long output to log files;
  report back concise.
- Run suites SEQUENTIALLY; never start a second full cargo run
  beside a live one. Each `muse.exec` is a fresh shell: prefix
  `export PATH="$HOME/.cargo/bin:$PATH"` AND
  `cd ~/workspace/veyra` in the SAME command as every cargo
  invocation. `cargo build --offline` (debug + release) before
  gates — gate scripts do NOT rebuild the binary.
- After building with `--features style-profiling`,
  `target/release/veyra` IS the profiling binary — rebuild
  feature-off before measuring the shipped anchor.
- The M77 harness lesson: the bench's overhead formula
  over-counts by ~1.84 ms — do not "fix" it here; compare
  with the same formula (M93 owns it).
