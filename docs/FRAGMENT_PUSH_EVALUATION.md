# M104 — Fragment-only anchor clicks PUSH a history entry — Evaluation

## §0. Plan vs. what shipped

Plan: `docs/M104_PLAN.md`. Goal: retire the M100 deviation —
fragment-only anchor clicks updated the CURRENT history entry
in place; browsers push a new entry. M104 replaces
`tab.history.replace_current(...)` with `tab.history.push(...)`
in `apply_fragment_only` (`crates/veyra-engine-api/src/lib.rs`),
with the state-slot carry and `set_history_length` from the
`PushState` arm, and nothing else.

Shipped (one function, `lib.rs:1780`):

- `apply_fragment_only` now PUSHES a `HistoryEntry { url:
  href, title/html carried from the current entry }` — the
  pushState shape, forward entries truncated by the reused
  `History::push` (M47 HTML cap untouched).
- State slot: the current entry's state is captured BEFORE the
  push via `history_state_for` and written into the NEW slot
  after `sync_history_states` — a fragment navigation carries
  `history.state`, like Chrome; a `None` slot would have
  silently cleared it.
- Length: `runtime.set_history_length(new_len)` after the push,
  same call the `PushState` arm makes.
- No popstate: the function never fired it, and still doesn't.
- Same-fragment click: early return BEFORE the push (fragment
  equality check) — pushes nothing, fires nothing. The M102
  hashchange rule is unchanged: the `dispatch_hashchange` call
  is now unconditional in the body (the early return guarantees
  the fragment actually changed), with `oldURL` = pre-update
  `current_url`, `newURL` = `href`, both full href forms.
- Doc comment on the function rewritten (the M100 deviation
  note is gone); the caller comment at the drain site updated
  ("pushes a new history entry (no refetch)").

No other production code changed. `History::push`, the
traversal landing site, `NavigatedWithinDocument` /
`historyUpdated` emission, `URL.href`/`toString`, `location.hash`
setter, `HashChangeEvent` — all untouched, per plan §2.2/§4.

### Deviations from the plan

1. **Plan §3.2 step 7 is internally inconsistent, and the
   gate scripts implement the explicit entry-list reading.**
   Step 7 says "`history.back()` twice → base (no fragment);
   click `#d` → forward entries dropped (length = baseline +
   2: base, `#a`, `#d`)". Back-twice-from-`#b` + click gives
   `[base, #d]` = baseline + 1, not `[base, #a, #d]` =
   baseline + 2. The scripts do one back (`#b` → `#a`), then
   click `#d` → `[base, #a, #d]`, length baseline + 2 — the
   reading the parenthetical's explicit entry list pins — and
   separately verify the back-twice-to-base walk from `#d`
   (`#d` → `#a` → base). Both clauses are therefore covered;
   the arithmetic in the plan's first clause is the error.
2. **Engine test file has 5 tests, not 4.** The plan's "at
   least" list is 4; a fifth test (`removing_the_fragment_pushes`)
   was added for the `Some` → `None` fragment change (push +
   hashchange on removing the fragment), the same shape as the
   M102 `removing_the_fragment_fires` test. Battery math uses
   N = 5 (cross-check +15).
3. **One engine test was fixed during the build, not the
   engine.** `back_across_fragment_entry_then_full_document`
   first asserted `hash_log == ""` after the full navigation,
   forgetting the fragment click itself had already logged one
   `hashchange` record (`hist-a` → `hist-a#x`). The test now
   captures that record after the click and asserts the log
   does not grow through the goto and the back. Engine behavior
   was correct throughout (4/5 passed on the first run).
4. **The M100 `location_anchor_clicks` test pinned the old
   in-place behavior and had to be updated (test-only).** The
   first full battery came back default 1462/1, realtext
   1481/2, nodefault 1462/1 — the single js-phase failure in
   all three was `location_anchor_clicks` (`location.rs:179`:
   length 3 vs the asserted 2; its comment said "no new
   history entry (length stays 2)"). That assertion IS the
   M100 deviation M104 retires, so the test was updated to
   the new expectation (length 2 → 3, comment rewritten) plus
   the file header comment; the battery was then re-run from
   scratch on the final tree. The realtext second failure in
   that first battery was the known flake
   `m12_probe_layouts_stay_out_of_phases` (it passed in the
   clean re-run). No production code changed between the two
   batteries.

## §1. Design

One function, three additions, all following the `PushState`
arm (`apply_history_action`, `lib.rs:1907-1960`) line by line —
exactly the plan §2.1 design:

- **State slot.** `history_state_for(tab_id)` before the push
  (it syncs the state vector first, so the current slot is
  visible), then `sync_history_states(tab_id)` after the push
  (resizes the vector to the new history length — the push
  truncated the forward entries, and the resize drops their
  state slots too), then the new slot is set to the captured
  state. Same shape as the `PushState` arm's slot write.
- **Length.** `runtime.set_history_length(...)` inside the
  existing runtime block, after `set_document_url`.
- **No popstate.** Nothing added.

The same-fragment early return sits after the `to_display()`
same-document check and before the state capture: a
same-fragment click returns `true` (it IS a fragment-only
navigation — the caller must not fall through to a full
navigation) with zero side effects. `None` vs `Some("")`
still counts as a fragment change (the M102 rule), so
removing the fragment pushes and fires.

What the push costs: each pushed fragment entry carries a
clone of the document HTML (the pushState shape). The M47 cap
bounds retained HTML to 20 entries, so a long fragment-click
session costs no more than a long pushState session — no new
memory behavior.

## §2. Chrome-behavior claims checked

The plan's behavioral claims are all directly asserted by the
gates (no external Chrome probing was done from here — the
claims are the spec-shaped ones the plan states, verified
against Veyra's own behavior):

- Fragment click pushes an entry: Gate 1 step 2 (length +1),
  engine test 1.
- `history.state` is carried: Gate 1 step 8 (state checked
  after every step), engine test 1 (pushState `{n: 7}` then
  click → still `{n: 7}`).
- Forward entries dropped: Gate 1 step 7 (length baseline +
  2, `forward()` no-op, later `back()` lands on `#a` not
  `#c`), engine test 2.
- No refetch: Gate 1 step 2 (`window.__loads` still 1),
  engine test 1 (`window.__alive` still 42).
- No popstate on a fragment push: Gate 1 step 2 (`ps-log`
  empty), engine tests 1 and 4 (`window.__ps` 0).
- `hashchange` still fires with full-href old/new: Gate 1
  steps 2–3, 5, 7; engine tests 1, 4.
- Traversals walk fragment entries firing popstate +
  hashchange: Gate 1 steps 5–7, engine test 2.
- Traversal to a different document with the SAME fragment
  fires popstate but NO hashchange (M102 rule): engine test 5.
- Same-fragment click: no push, no hashchange: Gate 1 step 4,
  engine test 3.

Open spec question (plan §4, unchanged): whether Chrome
pushes an entry on a same-fragment click. No evidence turned
up during this milestone; the rule stays no-push.

## §3. Gate 1 — new scripts

- `crates/veyra-devtools/tests/client/cdp-fragment-push.mjs`
  (CDP): **41/41 OK-lines**, exit 0.
- `crates/veyra-bidi/tests/client/puppeteer-fragment-push-bidi.mjs`
  (BiDi): **41/41 OK-lines**, exit 0.

Same step list both drivers (plan §3.2): load + baseline +
replaceState `{tag: 'keep'}`; click `#a` (+1, `page.url()` and
`location.href` end `#a`, state kept, hashchange fired, load
counter 1, no popstate); `#b`, `#c` (+3 total); same-fragment
`#c` (unchanged, nothing fires); `back()` → `#b` (popstate +
hashchange `#c` → `#b`); `back()` → `#a`, `forward()` →
`#b`; `back()` → `#a`, click `#d` (forward dropped, length
baseline + 2, `forward()` no-op); two `back()`s → base;
state `{tag: 'keep'}` after every step; 6 popstates total.
Both scripts use the M102 harness patterns (poll `waitFor`,
`evalNav` swallowing exactly "Execution context was
destroyed", relative length deltas, localStorage logs for
traversal assertions).

## §4. Engine tests

New file `crates/veyra-engine-api/tests/fragment_push.rs`
(5 tests, `#![cfg(feature = "network")]`, each test
`#[cfg(feature = "js")]` like `hashchange.rs`):

1. `fragment_click_pushes_entry_preserves_state_and_js`
2. `three_clicks_back_forward_and_forward_drop`
3. `same_fragment_click_pushes_nothing`
4. `removing_the_fragment_pushes`
5. `back_across_fragment_entry_then_full_document`

**5/5 pass** on the final tree (first run 4/5 — see §0
deviation 3, a test bug, not an engine bug).

## §5. Code changed

- `crates/veyra-engine-api/src/lib.rs` — `apply_fragment_only`
  (~1780): `replace_current` → `push` + state capture/carry +
  `set_history_length` + same-fragment early return + doc
  comment rewrite; caller comment at the drain site (~1760).
  Net lib.rs: +13 lines (function block 58 → 72 lines,
  caller comment 3 → 2 lines).
- `crates/veyra-engine-api/tests/fragment_push.rs` — new,
  5 tests (281 lines).
- `crates/veyra-engine-api/tests/location.rs` — test-only
  update (§0 deviation 4): `location_anchor_clicks` asserts
  length 2 → 3 after the fragment click, header comment
  rewritten (2 lines changed).
- `crates/veyra-devtools/tests/client/cdp-fragment-push.mjs` —
  new (319 lines).
- `crates/veyra-bidi/tests/client/puppeteer-fragment-push-bidi.mjs` —
  new (285 lines).

## §6. Gate tallies (builder)

Logs in `~/workspace/m104-logs/` (drivers copied from
`m103-logs-v/`, differing by exactly the `L=` line).

- **Gate 1:** CDP `cdp-fragment-push.mjs` **41/41 OK-lines**,
  exit 0 (`gate1-cdp-fragment-push.log`); BiDi
  `puppeteer-fragment-push-bidi.mjs` **41/41 OK-lines**, exit 0
  (`gate1-bidi-fragment-push.log`). Engine tests
  `fragment_push.rs` **5/5**; `location.rs` (updated, §0
  deviation 4) **5/5** including `location_anchor_clicks`.
- **Battery** (second run, final tree — the first run is
  superseded by the test-only update in §0 deviation 4):
  **default 1463/0, realtext 1483/0, nodefault 1463/0, stub
  52/0** (each js phase +5 vs M103: the 5 new tests),
  **TND 73/47** with the failure-name set diff vs M103 EMPTY
  (`tnd-names.txt`), **fuzz 2000/2000, 0 panics, slowest
  9,666 µs**, **M11 ✓✓** (both hash tests pass),
  **cross-check 4534/47** (1463+1483+1463+52+73 = M103 4519 +
  3×5).
- **Regressions 110/111 as-run**, the one failure the known
  Wikipedia flake (`playwright-wikipedia.mjs`, DEBUG binary,
  10 s timeout). Proof (release binary, 30 s timeout,
  `wikipedia-proof.log`): exit 0, **5,914 ms / 146,726 chars**
  — inside the standing proof band, bodyChars exact → 
  effectively **111/111**. The M102 hashchange gates and M100
  location gates stayed green.
- **Raw 9/9, Gate 3 23/23** (`raw-stdout.log`,
  `gate3-stdout.log`).
- **Probes:** CDP modern probe **11/11** (`probe-cdp.log`),
  BiDi modern probe **11/11 + DONE** (`probe-bidi.log`). Old
  probe: **2/3 twice** on the DEBUG binary, both times the
  Wikipedia leg timing out on `goto` at 10 s — the same known
  flake: the modern probe's own Wikipedia goto took 9,600 ms
  that same hour (400 ms from the edge), and the release-binary
  proof of the old probe (`probe-old-proof.log`, 30 s timeout)
  is **3/3** (example, hackernews, wikipedia — all
  firstFailure null). Not a Veyra regression.

## §7. Parent verification (parent only)

### §7.1 Code audit — read by parent

- `apply_fragment_only` (`crates/veyra-engine-api/src/lib.rs`,
  ~1780): the change is exactly the plan §2.1 shape. Same-fragment
  early return BEFORE any mutation (returns `true` so the drain
  does not fall through to a full navigation); state captured
  BEFORE the push via `history_state_for` (which syncs the vector
  first); `tab.history.push` (same entry shape — url = href,
  title/html carried); `sync_history_states` after the push
  (resize drops the forward entries' state slots, matching the
  `History::push` truncate); the new slot is set to the captured
  state; `set_document_url` + `set_history_length` in the runtime
  block; `dispatch_hashchange` unconditional (the early return
  guarantees the fragment changed). No `popstate` anywhere in
  the path. `History::push`, the traversal landing site, and the
  event emission are untouched — verified by grep + read.
- The M100 `location_anchor_clicks` update (`location.rs:179`)
  is test-only and is the retired deviation itself: the test
  asserted length stays 2 after a fragment click with the
  comment "no new history entry (length stays 2)" — that IS the
  M100 deviation M104 retires. Updating it to 2 → 3 is correct,
  not a weakening. Parent re-ran `location.rs` 5/5 including it.
- Gate-script step 7 (both drivers): implements the corrected
  reading — one back (`#b` → `#a`), click `#d` → `[base, #a,
  #d]`, length baseline + 2 — and separately verifies the
  back-twice-to-base walk from `#d`. The plan's first clause was
  the error (see §7.4).

### §7.2 Gate 1 — re-run by parent on the final tree

- CDP `cdp-fragment-push.mjs`: exit 0, **41/41 OK**
  (`parent-gate1-cdp.log`).
- BiDi `puppeteer-fragment-push-bidi.mjs`: exit 0, **41/41 OK**
  (`parent-gate1-bidi.log`).
- Engine tests re-run by parent: `fragment_push.rs` **5/5**,
  `location.rs` **5/5**, `hashchange.rs` **6/6**.

### §7.3 Builder-log verification (read from the files, not the report)

- Regressions: `REGRESSIONS: pass=110 fail=1 failed:
  playwright-wikipedia.mjs` — the one failure is the known
  Wikipedia flake. Proof file `wikipedia-proof.log`: exit 0,
  5,914 ms / 146,726 chars — inside the standing proof band,
  bodyChars exact → effectively 111/111.
- Raw **9/9**, Gate 3 **23/23** (builder `raw-stdout.log`,
  `gate3-stdout.log`).
- Probes: CDP **11/11** (`probe-cdp.log`), BiDi **11/11**
  (`probe-bidi.log`).
- Old probe: `probe-old.log` and `probe-old-rerun.log` each
  show 2 firstFailure-null values for 3 sites (the Wikipedia
  leg produced no result — timed out on `goto` at 10 s, the
  known flake); release-binary proof `probe-old-proof.log` is
  **3/3** (example, hackernews, wikipedia — all firstFailure
  null).

### §7.4 Parent's plan error — owned

Plan §3.2 step 7 was internally inconsistent, as the builder
reported: "back() twice → base; click `#d` → length =
baseline + 2: base, `#a`, `#d`" cannot both be true — from
`#b`, back twice lands on base, and clicking `#d` there gives
`[base, #d]` = baseline + 1, not baseline + 2. The entry list
`[base, #a, #d]` requires ONE back (to `#a`) before the click.
The builder implemented the entry-list reading and covered the
back-twice walk separately. The error was mine (the plan
author), not the builder's, and the correction is accepted.

### §7.5 Gate 2 — parent battery (own run, `m104-logs-v/`)

- **default 1463/0, realtext 1483/0, nodefault 1463/0, stub
  52/0** — each js phase +5 vs M103, matching the builder
  exactly.
- **TND 73/47, failure-set diff vs M103 EMPTY by test name**
  (47 names, verified by parent with a sorted diff).
- **Fuzz 2000/2000, 0 panics, slowest 10,340 µs** (builder:
  9,666 µs — loaded-VM spread, same order).
- **M11 ✓✓** (both hash tests pass; the hashes are
  asserted inside the tests, so "ok" = unchanged).
- **Cross-check 4534** (1463+1483+1463+52+73) = M103 4519 +
  15 (5 new tests × 3 js phases; TND unchanged because the
  new tests are js-gated).

### §7.6 Gate 3 — parent runs

- Regressions **110/111 as-run**, the one failure the known
  Wikipedia flake (`playwright-wikipedia.mjs`: `page.goto:
  Timeout 10000ms exceeded` on the DEBUG binary, confirmed
  in `reg-playwright-wikipedia.mjs.log`). Proof (release
  binary, 30 s timeout, `wikipedia-proof.log`, diff-verified
  copy, deleted after): exit 0, **5,970 ms / 146,726 chars**
  — inside the standing proof band, bodyChars exact →
  effectively **111/111**.
- Raw **9/9**, Gate 3 **23/23**.
- Probes: CDP modern probe **11/11** (firstFailure null on
  all 11 sites), BiDi modern probe **11/11** + DONE. Old
  probe **2/3 as-run** (Wikipedia leg timed out again, the
  same known flake — the parent's own run, not just the
  builder's) with release-binary proof **3/3**
  (`parent-probe-old-proof.log`: example, hackernews,
  wikipedia — all firstFailure null).

### §7.7 Verdict — DONE (GREEN)

All builder claims reproduce under independent parent
verification. The one plan error was the parent's own
(§3.2 step 7 arithmetic) and is corrected on the record in
§7.4; the builder's reading was right. The M100
`location_anchor_clicks` update is test-only and is the
retired deviation itself, not a weakening. Suite 109 → 111.
The M100 deviation is closed: fragment-only anchor clicks
push a history entry, `back()`/`forward()` walk fragment
entries, `history.state` survives, forward entries drop on a
new click after going back. Next candidate: the BiDi late
`waitForSelector` gap (M103 §7.4) or inline `onclick` wiring
(M103 §7.4) — either needs El's pick.
