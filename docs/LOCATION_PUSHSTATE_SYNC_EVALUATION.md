# M160 — `location.pathname` / `history.length` / `history.state` synchronous after `pushState` — Evaluation

Chain item 4 of 25. El ordered all gaps fixed after M156 (2026-12-01 00:47 WIB),
chain-style, no choice per milestone.

## §0. Plan

`docs/M160_PLAN.md`. M159 baseline (parent-verified): battery 1817/1837/1817/66,
TND 103/47, fuzz 2000/2000, M11 ✓✓, regressions 191/191, raw 16/16, Gate 3
23/23, probes modern 11/11 both + old 3/3, jscompat 80/0/0 both + 6/6,
`veyra-js --lib` 285/285.

## §1. What shipped

Three files (two in `veyra-js`, one in `veyra-engine-api`):

- `crates/veyra-js/src/runtime.rs` — new `history_index: Cell<usize>` cell on
  `SharedDocState` (next to `history_length`, init `Cell::new(0)` in
  `Default`), new setter `set_history_index`, and the pure fold helper
  `fold_history_action(len, index, push) -> (usize, usize)`: push →
  `(index + 2, index + 1)` (forward entries truncate, so the new length is
  `index + 2`, not `length + 1`); replace → `(len, index)` unchanged. The
  stale `set_history_length` doc comment ("the length only changes on a
  navigation") is corrected — the length now also changes synchronously
  inside `pushState` / `replaceState`.
- `crates/veyra-js/src/bindings.rs` — `push_or_replace_state` folds the
  action into the JS-visible cells synchronously, right after queueing it:
  `history_length` / `history_index` from the helper, `history_state` from
  the cloned state (push and replace alike), `document_url` from the
  resolved URL (only `if url.is_some()` — `replaceState` without a URL
  keeps the URL, per spec). `back()` / `forward()` / `go()` are NOT folded:
  traversal stays async. 4 new unit tests in `table_label_tests`
  (`fold_history_action_push_from_start`, `_push_from_middle`,
  `_push_twice`, `_replace_unchanged`).
- `crates/veyra-engine-api/src/lib.rs` — the index is maintained at every
  site that maintains `history_length`: threaded as a new `history_index`
  parameter through `install_runtime_hooks` (both call sites,
  `setup_js_for` and `ensure_sandbox_runtime`, compute it from
  `tab.history.current_index()`), the fragment-navigation site (~2398),
  the `PushState` drain arm (after the push), the `ReplaceState` arm
  (explicit write of the unchanged index), and the `Traverse` arm (after a
  successful traversal — the traversal rebuilds the runtime, so setup
  already set it; the arm writes the same value explicitly). No drain
  reordering, no `popstate` change, no traversal change.
- 2 new gate scripts (regressions 191 → 193):
  `crates/veyra-devtools/tests/client/playwright-location-pushstate-sync.mjs`
  (CDP) +
  `crates/veyra-bidi/tests/client/puppeteer-location-pushstate-sync-bidi.mjs`
  (BiDi). 10 checks each (see §3).

## §2. Verification (builder's own runs, logs `~/workspace/m160-logs/`)

- Builds: debug `3f9070e2714330dbb204f9122b3929e7992a1f758295a789d4205fe90e6160e1`,
  release `5332bcacd3c22e62da29f957729a4e88f4c9e27c4ed8b4eac92e5444100af0e2`,
  both preserved in `~/workspace/m160-logs/` (`veyra-m160-debug-preserved`,
  `veyra-m160-release-preserved`).
- Gates: **10/10 CDP + 10/10 BiDi** (each run 3× after the §4.4 fix, all
  green; see §3 for the oracles).
- Negctl vs the M159 binary (sha-verified `c7799bf9…` before the run,
  M160 binary restored + sha-verified after): **4/10 both drivers**,
  failing exactly the 6 synchronous checks {1, 2, 3, 4, 5, 9}; the 4
  legacy/async checks {6, 7, 8, 10} pass on the old binary by design
  (see §4.6). The gate discriminates exactly on the new behavior.
- Battery **ALL DONE 12:40:51**: default **1821/0** (exit 0), realtext
  **1841/0** (exit 0), nodefault **1821/0** (exit 0), stub **66/0**
  (exit 0), TND **103/47** (exit 101, expected; failed-test names
  byte-identical to M159 — diff of the 47 names empty), fuzz **2000/2000**
  (0 panics, slowest 13,376 µs), M11 style ✓ geometry ✓, cross-check
  **5652** (1821+1841+1821+66+103). The +4 vs M159 in default/realtext/
  nodefault is exactly the 4 new fold unit tests.
- Regressions **192/193 as-run → 193/193 effective**: the single as-run
  failure was the new CDP gate script itself (see §4.4); re-run alone,
  driver-style invocation, exit 0, 10/10. Wikipedia passed as-run
  (8,722 ms, bodyChars 146,853) — no flake, no release proof needed.
- Raw **16/16**, Gate 3 **23/23**.
- Probes (from the regression logs): modern **11/11 both** (wiki goto
  CDP 9,394 ms, BiDi 9,285 ms; zero non-null `firstFailure`) + old
  **3/3** (CDP `playwright-probe.mjs`, zero non-null; no BiDi old-probe
  script exists).
- jscompat **80/0/0 BiDi + 80/0/0 CDP + 6/6** cross-path.
- `veyra-js --lib` **289/289** (285 + 4 new fold tests). The binary sha
  was still `3f9070e2…` after the lib run (this time `cargo test` did not
  clobber it — verified by sha, not assumed).

## §3. Gate oracles (10 checks, identical both drivers)

Lengths are deltas against L0 (length read in Node right after goto —
fresh-tab length differs by driver, CDP 3 / BiDi 2 in the gate runs, so
no absolute length is pinned):

1. `1-pushstate-sync` — one evaluate, `pushState({x:1}, '', '/other?q=2#pushed')`
   then read: `'/other,?q=2,#pushed,true,1,{"x":1}'` (the discriminator).
2. `2-replacestate-url` — `replaceState({y:2}, '', '/replaced?a=1')`:
   `'/replaced,?a=1,,true,1,{"y":2}'` (length unchanged).
3. `3-replacestate-no-url` — `replaceState({z:3}, '')`:
   `'/replaced,?a=1,,true,1,{"z":3}'` (URL unchanged, state moved).
4. `4-pushstate-no-url` — `pushState({w:4}, '')`:
   `'/replaced,?a=1,,true,2,{"w":4}'` (new entry, same URL).
5. `5-pushstate-second` — `pushState({v:5}, '', '/second')`:
   `'/second,,,true,3,{"v":5}'` (second fold reads the first fold's cells).
6. `6-back-length-same-script` — `back()` then read `history.length` in
   the same script: before === after === `L0+3` (CDP run: `'6,6'`; BiDi
   run: `'5,5'`). Observed via a `localStorage` side channel — see §4.2.
7. `7-popstate-not-sync` — listener installed before any history call,
   counter at end of script: `'0'`.
8. `8-after-back` — after the drain applies the queued `back()`:
   `'/replaced,3,{"w":4}'`.
9. `9-push-after-back` — `pushState(null, '', '/third#frag')` after back
   (forward entry truncates): `'/third,#frag,3,null'`.
10. `10-after-third` — after 9's drain: `'/third,3'`.

## §4. Deviations and findings

### §4.1 Gate-draft typo: a broken comment left a bare `length` identifier

The first gate draft's c1 comment wrapped mid-token (`(pathname '/',`
newline `length`), leaving a bare `length` line as executable code inside
`COLLECT` — the gate died with `ReferenceError: length is not defined`
before any check ran. Fixed by joining the comment line (twice — the
rewrite re-introduced the same wrap once). Lesson: `node --check` a gate
script before its first run; a ReferenceError inside the evaluated
function kills the whole gate, not one check.

### §4.2 An evaluate that queues a traversal LOSES its return value (pre-existing, NOT M160 scope)

Bisected with probe scripts: an evaluate containing `history.back()`
resolves `undefined` on the M160 binary AND on the M159 binary
(verified against the preserved M159 binary, same result). Root cause
shape: the drain's traversal rebuilds the runtime before the CDP/BiDi
reply is delivered. The gate was restructured around it: the back()
readings are stored in `localStorage` (engine-side, survives the
traversal reload) by the back() evaluate and read back by the next
evaluate; the back() evaluate's return value is never asserted. This is
an engine follow-up (§5), not an M160 fix — the plan's scope is
pushState/replaceState only, and the traversal path is untouched.

### §4.3 Oracle miscount in the first gate draft (caught before any green run)

The first draft pinned c8/c9/c10 length deltas as 4; the correct value
is 3 (`replaceState` ×2 adds no entries: L0+3 after c1–c5, back() does
not change the length, push-after-back truncates `/second` so the
length stays L0+3). Caught by recounting the entry sequence and
confirmed by the C15 probe (deltas 1,1,1,2,3) before the gate ever ran
green.

### §4.4 As-run regression failure: the destroyed-execution-context race

Regressions ran 192/193 as-run; the single failure was the new CDP gate
script: after `BACK_PROBE`, the next evaluate threw `Execution context
was destroyed, most likely because of a navigation` — same root cause
as §4.2 (the traversal reload destroys the context; the next evaluate
can arrive before the new context exists). The gate now routes all four
post-back evaluates through `evalRetry`, which retries ONLY that exact
error (up to 20 × 500 ms) and rethrows anything else immediately — so a
genuinely-executed call is never repeated. The BiDi twin got the same
helper pre-emptively. After the fix: both gates 10/10 × 3 standalone
runs, and the single failed regression script re-run alone (driver-style
invocation) exit 0, 10/10 → **193/193 effective**. The fix is gate-harness
only; the engine binary is unchanged (sha `3f9070e2…` throughout).

### §4.5 Battery clobbered the binary (M159 lesson, applied)

After the battery, `target/debug/veyra` sha was `faace9d0…` (cargo test
builds the bin target differently). Restored from
`~/workspace/m160-logs/veyra-m160-debug-preserved` and sha-verified
(`3f9070e2…`) before the regressions — no suite ran on the clobbered
binary.

### §4.6 Negctl is 4/10, not 0/10 — by design

The plan §3 expected "0/N on the new checks". The actual negctl is
4/10 on both drivers: checks 6, 7, 8, 10 pass on the M159 binary
because they pin pre-existing async behavior (back() does not change
the length synchronously on the old binary either; popstate never fired
synchronously; cross-evaluate state was already correct since M100).
Only the 6 synchronous checks {1–5, 9} are new-behavior checks, and
all 6 fail on the old binary (check 9 reads the stale
`'/replaced,,3,{"w":4}'`). The gate discriminates exactly where the
plan intended; the plan's "0/N" phrasing covered the sync checks only.

### §4.7 Plan deviations documented, not fixed (per plan §2)

- Traverse-then-push in one script (`back(); pushState(...)`): the
  binding does not fold the queued Traverse; the sync fold applies
  against the pre-traversal cells, the drain keeps the order and
  overwrites with the engine's final values. The gate does not pin
  this case.
- `history.state` object identity across reads is not pinned (clone
  `IdbValue` per read; identity caching is a separate follow-up).

## §5. Follow-ups (not here)

- **Evaluate + traversal loses its return value** (§4.2): the drain's
  traversal rebuilds the runtime before the CDP/BiDi reply is
  delivered, so the driver resolves `undefined`. Engine-side
  investigation (reply before drain? re-attach the result?) — a real
  deviation from Chrome, visible to any Playwright script that calls
  `history.back()` / `forward()` / `go()` inside `evaluate` and uses
  its return value.
- Traverse-then-push interleaving (§4.7) — pin after the traversal
  semantics are decided.
- `history.state` identity caching (§4.7).
- Chain item 18: `location.hash` setter + `assign` / `replace` /
  `reload`.

## §6. Files and logs

- Implementation: `crates/veyra-js/src/runtime.rs` (`history_index` cell,
  `set_history_index`, `fold_history_action`), `crates/veyra-js/src/
  bindings.rs` (synchronous fold in `push_or_replace_state`),
  `crates/veyra-engine-api/src/lib.rs` (index threaded through
  `install_runtime_hooks`, maintained at the navigation site and the
  PushState / ReplaceState / Traverse drain arms).
- Gates: `crates/veyra-devtools/tests/client/playwright-location-pushstate-sync.mjs`,
  `crates/veyra-bidi/tests/client/puppeteer-location-pushstate-sync-bidi.mjs`.
- Plan: `docs/M160_PLAN.md`. This eval:
  `docs/LOCATION_PUSHSTATE_SYNC_EVALUATION.md`.
- Logs `~/workspace/m160-logs/`: `build-debug.log`, `build-release.log`,
  `check-default.log`, `check-stub.log`, `unit-fold.log`, `gate-cdp.log` /
  `.err`, `gate-bidi.log` / `.err`, `gate-cdp-rerun{1,2,3}.log` / `.err`,
  `gate-bidi-rerun{1,2,3}.log` / `.err`, `negctl-cdp.log` / `.err`,
  `negctl-bidi.log` / `.err`, `battery-driver.out`,
  `battery-progress.txt`, `battery-{default,realtext,nodefault,stub,
  true-nodefault,m11-style,m11-geometry}.log`, `fuzz.log`,
  `regressions-driver.out`, `reg-*.log` (193), `raw-driver.out`,
  `gate3-driver.out`, `jscompat-{bidi,both,cdp}.log` / `.err`,
  `veyra-js-lib.log`, `veyra-m160-debug-preserved`,
  `veyra-m160-release-preserved`, `run-{battery,regressions,raw,gate3}.sh`
  (copied from `m159-logs-v`, `L=` updated to `m160-logs`, diffed —
  only the `L=` line differs).

## §7. Parent verification — PASS

Parent re-verified from zero (logs `~/workspace/m160-logs-v/`). Every
number below is the parent's own run, not the builder's.

- **Builds reproduce both shas exactly.** Forced rebuild (touched
  `bindings.rs` / `runtime.rs` / `lib.rs`): debug
  `3f9070e2714330dbb204f9122b3929e7992a1f758295a789d4205fe90e6160e1`,
  release
  `5332bcacd3c22e62da29f957729a4e88f4c9e27c4ed8b4eac92e5444100af0e2`.
  Preserved copies in `m160-logs-v/` sha-verified; the binary was
  restored + re-verified after every clobbering step (battery, lib
  test) before any gate suite ran.
- **Gates 10/10 CDP + 10/10 BiDi** (`parent-gate-cdp.log/.err`,
  `parent-gate-bidi.log/.err`), run against the restored M160 binary.
- **Negctl vs the preserved M159 binary 4/10 both**,
  failing exactly {1, 2, 3, 4, 5, 9}
  (`parent-negctl-cdp.log/.err`, `parent-negctl-bidi.log/.err`). The
  M160 binary was restored to `target/` + both shas re-verified after
  the negctl. Adjudication of §4.6: ACCEPTED — the plan's "0/10"
  expectation is corrected on the record (same shape as M159's 0/12 →
  1/12). Checks 6, 7, 8, 10 pass on the old binary because they pin
  pre-existing async behavior; the gate discriminates exactly on the
  6 synchronous checks.
- **Battery ALL DONE 21:00:59** (`battery-progress.txt`):
  default **1821/0**, realtext **1840/1 raw → 1841/0 effective**,
  nodefault **1820/1 raw → 1821/0 effective**, stub **66/0**,
  TND **103/47** (exit 101, expected), fuzz **2000/2000** (0 panics,
  slowest 19,665 µs), M11 style ✓ geometry ✓, cross-check **5652**
  (1821+1841+1821+66+103). The single failure in realtext and in
  nodefault is the same known flake,
  `m12_probe_layouts_stay_out_of_phases`; the parent confirmed it
  with an isolated re-run (`cargo test -p veyra-layout --lib
  m12_probe_layouts_stay_out_of_phases` → **1/1 ok**). The TND failed
  set is byte-identical to M159 (52 extracted lines each; the only
  diff lines are `test result:` timing values).
- **Regressions 193/193** (`regressions-resume.out`:
  `pass=193 fail=0 skipped=34`). Incident: the first driver died
  mid-run during `playwright-modern-probe` (34/193 done, log partial
  at react.dev — the driver process was gone, no error output; most
  likely a VM restart). The parent resumed ONLY the missing scripts
  with `run-regressions-resume.sh` (skips logs whose last line is a
  pass marker; the partial modern-probe log was re-run in full).
  Wikipedia passed as-run in the resume (8,480 ms, bodyChars
  146,853) — no release proof needed. The new gate scripts are 10/10
  in the regression run on both drivers.
- **Raw 16/16** (`raw-driver.out`), **Gate 3 23/23**
  (`gate3-driver.out`).
- **Probes** (from the regression logs): modern **11/11 CDP +
  11/11 BiDi** (zero non-null `firstFailure` on either driver). Old
  probe **2/3 as-run → 3/3 effective**: the as-run wikipedia
  screenshot hit the known 10 s DEBUG-binary timeout flake; the
  parent's independent re-run (`probe-old-rerun.log`) is 3/3 with
  zero non-null failures (wiki goto 8,502 ms, screenshot 9,509 ms,
  bodyChars 146,853). Note: the builder's own old-probe run was 3/3
  as-run — the flake is timing-dependent, not a code difference.
- **jscompat 80/0/0 BiDi + 80/0/0 CDP + 6/6** cross-path
  (`parent-jscompat-bidi/cdp/both.log`: `{"ok":true,"passed":80,
  "failed":[],"deferred":[]}` / `{"passed":6,"failed":[]}`).
- **`veyra-js --lib` 289/289** (`parent-lib.log`:
  `test result: ok. 289 passed; 0 failed`).

### §7.1 Deviations adjudication

- §4.1 (gate-draft typo): harness-only fix, accepted.
- §4.2 (evaluate + traversal loses its return value): ACCEPTED as a
  pre-existing engine deviation, out of M160 scope. The builder
  bisected it on the preserved M159 binary; the parent corroborates
  the surrounding behavior from its own negctl run (check 6's
  `localStorage` side channel works on the M159 binary, i.e. the
  traversal reload it works around is real on the old binary too).
  It stays an engine follow-up (§5) — any Playwright script that
  uses the return value of `history.back()` / `forward()` / `go()`
  inside `evaluate` gets `undefined` today.
- §4.3 (oracle miscount): caught before any green run, accepted.
- §4.4 (`evalRetry` in the gate harness): harness-only, retries ONLY
  the exact `Execution context was destroyed` error, rethrows
  anything else — accepted. The parent's 193/193 run used the fixed
  scripts.
- §4.5 (battery clobbers the binary): the parent hit the same
  pattern and applied the same restore-before-gates rule; shas
  re-verified before the regressions, the raw/Gate 3 runs, jscompat,
  and after the lib test.
- §4.6 (negctl 4/10 by design): parent reproduced exactly —
  accepted, plan expectation corrected (see above).
- §4.7 (traverse-then-push unpinned, `history.state` identity
  unpinned): documented, not fixed — accepted, carried as
  follow-ups (§5).

### §7.2 Verdict

**PASS.** `location.pathname` / `history.length` / `history.state`
are synchronous within one script after `pushState` /
`replaceState` on both drivers, with the gate discriminating
exactly on the new behavior (6/6 sync checks fail on the M159
binary, 4/4 async pins pass on both). No regression anywhere:
battery, regressions, raw, Gate 3, probes, jscompat, and lib are
all at or above the M159 baseline (+4 unit tests, +2 regression
scripts, identical TND set). Next: M161 is PARKED by El until
2026-12-03 after the daily research; the three testings run in the
Testing Veyra chat vs this baseline, with new compatibility tests
reported to El first before any are added.
