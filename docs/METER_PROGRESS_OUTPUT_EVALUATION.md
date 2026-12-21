# M159 — `meter` / `progress` / `output` value IDL — Evaluation

Chain item 3 of 25. El ordered all gaps fixed after M156 (2026-12-01 00:47 WIB),
chain-style, no choice per milestone.

## §0. Plan

`docs/M159_PLAN.md`. M158 baseline (parent-verified): battery 1805/1825/1805/66,
TND 103/47, fuzz 2000/2000, M11 ✓✓, regressions 189/189, raw 16/16, Gate 3
23/23, probes modern 11/11 both + old 3/3, jscompat 80/0/0 both + 6/6,
`veyra-js --lib` 273/273.

Process note: the first builder did the implementation and the gates, then
ended WITHOUT a report-back and WITHOUT writing this eval doc, while its
battery was still running. The parent verified the implementation, gates and
negctl from the builder's logs (`~/workspace/m159-logs/`), waited for the
battery, and ran the remaining suites itself (regressions, raw, Gate 3,
probes, jscompat, `veyra-js --lib`). Nothing was re-built: the implementation
below is the builder's, verified from its logs and by code reading.

## §1. What shipped

Two files, both in `veyra-js` (zero engine changes outside `veyra-js`):

- `crates/veyra-js/src/bindings.rs` — the value IDL. The shared M154 install
  arm (`.labels` only, shared with `HTMLButtonElement`) is split: the
  constructor arm at ~2428/2433/2438 now dispatches `HTMLMeterElement` →
  `install_meter_members` (~4174), `HTMLProgressElement` →
  `install_progress_members` (~4195), `HTMLOutputElement` →
  `install_output_members` (~4292); each keeps the existing
  `install_labels_accessor` call. `HTMLButtonElement` keeps the old arm
  unchanged.
- `crates/veyra-js/src/runtime.rs` — the per-node output state:
  `OutputState` (:696, `{ value_mode: bool, default_value: String }`) and the
  `output_state: HashMap<usize, OutputState>` field on `SharedDocState`
  (:1100, init :1299), keyed by node `Rc` pointer. (Scope correction vs the
  plan's "one file" — see §4.6.)

Helpers (all `bindings.rs`):

- `parse_html_float` (:3913) — the HTML "rules for parsing floating-point
  number values": ASCII-whitespace trim, `Infinity`/`-Infinity` accepted,
  `NaN`/`inf` spellings rejected, Rust `f64` parse otherwise (`NaN` result
  rejected).
- `format_js_number` (:3940) — ECMAScript `Number::toString` spelling
  (shortest round-trip digits; exponential form for |v| >= 1e21 or
  0 < |v| < 1e-6, exponent with explicit sign, `-0` → `"0"`).
- `attr_float` (:3970) — content attribute → `Option<f64>`.
- `meter_values` (:3989) — the six gauge points, evaluated in the live HTML
  Standard §4.10.14 "user agent requirements" order: `minimum` = `min` else
  0; `maximum` = `max` else 1, and IS the minimum when the candidate is
  below it; `actual` = `value` else 0, clamped into [minimum, maximum];
  `low` = `low` else minimum, clamped; `high` = `high` else maximum, IS the
  low boundary when below it, clamped at the maximum; `optimum` = `optimum`
  else the midpoint, clamped.
- `progress_values` (:4065) — live §4.10.13: `maximum` = parsed `max` when
  > 0 else 1.0; determinate = a `value` attribute exists at all;
  `current` = 0 when indeterminate, else parsed `value` when > 0 else 0,
  capped at the maximum.
- `arg_double` (:4095) — WebIDL `double`: a missing argument is a
  `TypeError` (required argument — the M158 `item()` precedent); a present
  value converts with `ToNumber` (`NaN` stays `NaN`, Symbol/BigInt throws).
- `set_double_attr` (:4108) / `install_double_attr` (:4140) — the shared
  reflection installer for the eight meter/progress doubles: the getter
  returns the computed point, the setter stores `format_js_number(value)`
  in the content attribute (see §4.4).
- `ensure_output_state` (:4243) / `set_output_state` (:4262) /
  `output_default_value` (:4281) — live §4.10.12: `defaultValue` is the
  frozen default-value override when in value mode, else the descendant
  text content; `value` returns the dirty value when set, else the default
  value; setting `value` flips value mode on and freezes the then-current
  default value; setting `defaultValue` replaces the descendant text.

Spec ground: the code comments cite the live HTML Standard §4.10.12
(output), §4.10.13 (progress), §4.10.14 (meter) "user agent requirements"
steps, and the gate scripts cite "HTML §4.10.12-14". The plan's expected
defaults and clamp rules were all confirmed by the live text — no plan
expectation was overturned (see §4.4 for the one open question the live
text + code answered).

Unit tests: 12 new, all in `bindings.rs` test module
`table_label_tests` (lines ~11461–11816): `parse_html_float_cases`,
`format_js_number_cases`, `meter_defaults`,
`meter_reflection_and_clamping`, `progress_values_cases`,
`progress_max_edges`, `meter_js_members`, `progress_js_members`,
`output_js_value_default_value_type`,
`output_js_value_mode_freezes_default`,
`output_js_default_value_set_replaces_text`,
`output_js_noop_value_set_flips_mode`.

## §2. Audit (parent)

Parent code-reads (no re-implementation):

- The three install fns exist at the plan's positions and are wired from the
  split constructor arm; `.labels` is kept in every arm (lines
  2431/2436/2441); `HTMLButtonElement` untouched.
- `meter_values` follows the §4.10.14 evaluation order literally, including
  the two non-obvious rules the plan only sketched: maximum IS the minimum
  when the `max` candidate is below it, and high IS the low boundary when
  below it. The gate oracles pin both (c4 `'60,0,5,5'`).
- `progress_values` implements the max ≤ 0 edge the plan asked to verify:
  max ≤ 0 (or missing/invalid) → 1.0; value ≤ 0 → 0; indeterminate is
  purely "no `value` attribute", so an empty `value=""` attribute is
  determinate with current 0.
- The output dirty-flag machinery is per-node state in `SharedDocState`,
  not a DOM attribute: `value` set freezes the current default value and
  flips value mode; `defaultValue` set replaces descendant text (and, in
  value mode, the frozen default). Gate c11 `'7,42,7,9,7'` pins the mode
  transitions.
- The BiDi gate script is derived from the CDP script by the one-off
  derivation `~/workspace/m159-logs/derive-bidi.py` (fixture + COLLECT
  verbatim, only harness/check-list differ) — the M158 derivation pattern.
- Gate oracles (CDP script lines 201–212) match the plan §3 checks exactly:
  c1 `'0,0,1,0,1,0.5'`, c2 `'23.2,0,60,10,50,40'`, c3 `'7.5,7.5,5,10'`,
  c4 `'60,0,5,5'`, c5 `'0,0,1,0,1,0.5'`, c6 `'0,-1,1'`,
  c7 `'30,100,0.3,1,1,1'`, c8 `'0.5,0.5,0.5'`, c9 `'output,output'`,
  c10 `'hi,hi,hi,yo,yo'`, c11 `'7,42,7,9,7'`, c12 `'true,true,true,1'`.

## §3. Verification

Log dir `~/workspace/m159-logs/` (builder) — the parent's own runs are in the
same dir (battery, regressions, raw, gate3, jscompat, lib). All tallies below
are the parent's own runs unless marked "builder".

### §3.1 Unit tests (`veyra-js --lib`, module `table_label_tests`)

12 new tests, all passing in the battery and in the parent's direct
`cargo test -p veyra-js --lib` run (see §3.8). Test-name set diff vs the
M158-followup default log: exactly the 12 new tests, zero other changes.

### §3.2 Gates

Builder's logs (verified by the parent from `gate-cdp.log` /
`gate-bidi.log`, summary JSON tails):

- CDP `playwright-meter-progress-output.mjs`: **12/12**,
  `{"ok":true,"passed":12,"failed":[],"total":12}`.
- BiDi `puppeteer-meter-progress-output-bidi.mjs`: **12/12**,
  `{"ok":true,"passed":12,"failed":[],"total":12}`.

The parent did NOT re-run the gates (the builder's logs are complete and the
same scripts re-ran green inside the regressions, §3.5, with
`"passed":12` on both drivers).

### §3.3 Negative control

Builder's logs (verified by the parent from `negctl-cdp.log` /
`negctl-bidi.log`, against the M158 binary debug `a3d799a7…`):

- CDP: **1/12**, BiDi: **1/12**. Failed sets byte-identical on both drivers:
  checks 1–11; the sole pass is check 12
  (`12-instanceof-labels: v=true,true,true,1`).
- Adjudication: check 12 passes BY DESIGN — it is the M154 regression
  guard (`instanceof` + `.labels` already existed in M154), not M159
  behavior. The plan's 0/12 expectation was wrong in exactly that check
  (see §4.1). The other 11 checks fail for exactly the right reason (no
  value IDL exists on the M158 binary), so the gate still discriminates.

### §3.4 Battery

Parent's own run, log dir `~/workspace/m159-logs/`, driver copied from
`m158-followup-logs-v` with only the `L=` line changed (diff verified).
Started 01:30:41 UTC by the first builder, ALL DONE 02:14:59 UTC. Slow VM
this run (default phase 15.5 min vs ~3 min in the M158 follow-up; load
17.39 at start) — no interruption, no restart, no resume needed.

- default: **1817/0** (= 1805 + 12)
- realtext: **1837/0** (= 1825 + 12)
- nodefault: **1817/0** (= 1805 + 12)
- stub: **66/0**
- true-nodefault: **103/47** (exit 101, expected baseline; failed set
  byte-identical to the M158-followup TND set — diff empty)
- fuzz: **2000/2000**, 0 panics, slowest iteration 10991 µs (#0)
- M11: style ✓ (`m11_style_hashes_unchanged`), geometry ✓
  (`m11_geometry_hashes_unchanged`)
- Cross-check: **5640** (= 5604 + 36 = 12 new tests × 3 phases)

### §3.5 Regressions / raw / Gate 3

Parent's own runs, drivers copied from `m158-followup-logs-v` with only the
`L=` line changed (diff verified), binary restored from the preserved
`cargo build` copy before the run (sha `c7799bf9…`, cmp identical — the
battery's `cargo test` had clobbered `target/debug/veyra` with a different
build, sha `a01465af…`).

- Regressions: **190/191 as-run**, failed: `playwright-wikipedia.mjs`
  only. The failure is the known DEBUG-binary 10 s goto flake (see §4.3):
  `page.goto: Timeout 10000ms exceeded` on
  `https://en.wikipedia.org/wiki/Internet`. Standing proof (M153
  precedent): the same script against the release binary
  (`cd714ed4…`) passes in **5,353 ms**, bodyChars **146,853** (in the
  standing 146,73x–146,863 range), exit 0, log `wiki-proof.log`; the proof
  copy was deleted after the run. **191/191 effective.**
- The two new gate scripts pass inside the regressions:
  `reg-playwright-meter-progress-output.mjs.log` `"passed":12`,
  `reg-bidi-puppeteer-meter-progress-output-bidi.mjs.log` `"passed":12`.
- Raw: **16/16** (`RAW: pass=16 fail=0`).
- Gate 3: **23/23** (`GATE3: pass=23 fail=0`).

### §3.6 Probes

Counted from the parent's regression logs:

- Modern probe: **11/11 BiDi, 11/11 CDP** — 22 `firstFailure` hits per log,
  **zero non-null**. Wikipedia goto: CDP 13,987 ms, BiDi 16,025 ms (slow
  VM, but the probe's own limits pass — and both exceed 10 s, which
  corroborates the §4.3 flake diagnosis).
- Old probe: **2/3 as-run** (example + hackernews pass); wikipedia fails
  with the same 10 s goto timeout. Same release-binary proof as §3.5
  covers it. **3/3 effective.**

### §3.7 jscompat

Parent's own runs (`jscompat-bidi.log`, `jscompat-both.log`,
`jscompat-cdp.log`):

- BiDi `jscompat-bidi.mjs`: **80/0/0**
  (`{"ok":true,"passed":80,"failed":[],"deferred":[]}`).
- CDP `jscompat-cdp.mjs`: **80/0/0** (identical JSON).
- Cross-path `jscompat-both.mjs`: **6/6**
  (`{"ok":true,"passed":6,"failed":[]}`).

### §3.8 `veyra-js --lib`

Parent's direct run (`cargo test --offline -p veyra-js --lib`, log
`veyra-js-lib.log`): **285/285**
(`test result: ok. 285 passed; 0 failed`). Binary restored from the
preserved copy after the run (sha `c7799bf9…`, cmp identical).

## §4. Deviations from the plan

### §4.1 Negctl is 1/12 + 1/12, not 0/12 (plan correction)

The plan §4 expected 0/12 on the M158 binary ("no value IDL exists there
at all, so every check must fail"). Check 12 is not value IDL: it pins
`instanceof HTMLMeterElement/HTMLProgressElement/HTMLOutputElement` and
`meter.labels` — both shipped in M154, both present on the M158 binary.
It passes on the old binary by design (the M158 §4.2 shape: a regression
guard that pins pre-existing behavior). The plan was wrong in exactly that
check; the gate still discriminates (the 11 value-IDL checks all fail on
the old binary). No code change, no gate change — the expectation is
corrected here.

### §4.2 N = 12 new unit tests

The plan §2 asked the builder to state N; the builder left no report, so
the parent counted from the code and the logs: 12 (the 11 named in §1 plus
`format_js_number_cases`, the canonical-number-formatting helper test,
which the parent initially missed in a grep — the test-name set diff
against the M158-followup default log proves exactly 12, zero other
changes). Battery tallies follow: 1817/1837/1817 (1805/1825/1805 + 12);
`veyra-js --lib` 285 = 273 + 12.

### §4.3 Wikipedia 10 s flake — regressions + old probe (release-binary proof)

Same flake, two places: `playwright-wikipedia.mjs` in the regressions and
the wikipedia leg of the old probe both fail with
`page.goto: Timeout 10000ms exceeded` on the DEBUG binary. It is the known
M153 flake, not a Veyra failure: this run's VM was heavily loaded (default
battery phase 15.5 min vs ~3 min normally; load 17.39), and the modern
probes' own wikipedia goto took 13,987 ms (CDP) and 16,025 ms (BiDi) —
both past 10 s yet passing under the probe's limits. The standing proof
(M153 precedent, release binary, same script): goto **5,353 ms**,
bodyChars **146,853**, exit 0. Effective tallies: regressions 191/191,
old probe 3/3. Note the script carries no `10000` literal — the 10 s is
Playwright's default goto timeout — so the proof used the release binary
only, no timeout edit.

### §4.4 Setter stores the canonical JS-number form (plan question answered)

Plan §2 left open whether the double setters store the raw JS number
string or a normalized form, to be confirmed from live text. The builder
chose the normalized form: setters store `format_js_number(value)` — the
ECMAScript `Number::toString` spelling — in the content attribute. Gate
c3 pins it (`'7.5,7.5,5,10'`). This matches the HTML Standard's
"best representation of the number as a floating-point number" wording
for the reflection setters, and the unit test `format_js_number_cases`
pins the spelling (including `-0` → `"0"` and the `e+21` exponent form).
Not a deviation — the open question, answered.

### §4.5 `arg_double`: missing argument is a TypeError (M158 precedent)

The plan did not specify the missing-argument behavior for the double
setters. The builder made a missing argument a `TypeError` (required
argument), following the M158 `item()` precedent. Consistent with the
WebIDL required-argument rule; no gate pins it (the gates always pass an
argument). Recorded here so the choice is on the record.

### §4.6 Scope: two files, not one (plan correction)

Plan §2 said "One file: `bindings.rs`". The output dirty flag needs
per-node state that outlives a single call, and it lives in `runtime.rs`
(`OutputState` + the `SharedDocState.output_state` map) — the minimal
place for shared per-node state. The change is still confined to
`veyra-js`, and `bindings.rs` holds all the IDL logic. Justified; the
plan's file count was wrong, not the design.

## §5. Follow-ups

- Rendering of `<meter>` / `<progress>` (paint): unchanged — the values
  are IDL-only. A gauge paint would be a separate milestone.
- `form` / `name` on `output` (form association) — chain item 6, with
  `document.forms` + `input.name` / `input.placeholder`.
- `valueAsNumber` / `valueAsDate` (inputs only), constraint validation
  (`checkValidity` etc. — M66 Tier 2 family).
- Unpinned edge: setting a double to `NaN` stores the attribute `"NaN"`,
  which `parse_html_float` rejects as missing, so the getter falls back to
  the member default (0 for meter value). Spec-plausible (the HTML float
  rules reject `NaN`), but no gate pins it — a future gate could pin the
  `NaN`-setter round-trip explicitly.
- `OutputState` entries are keyed by node `Rc` pointer and never evicted
  when a node is dropped — bounded by page lifetime, but a long-lived page
  that creates and discards many `<output>` elements accumulates entries.
  Same shape as other per-node shared state; eviction (if ever needed) is
  a cleanup task, not a milestone.

## §6. Binaries

Preserved in `~/workspace/m159-logs/` (builder) and restored into
`target/` (parent, cmp-identical after every `cargo test`):

- debug: `c7799bf91e95228a6256be436fd60b1f9af2caff1592e520feb5004f3b51507a`
- release: `cd714ed4f85ca70e849280678ce85024526595722689f488d9a611e5f4768b1b`

Parent's own `cargo build --offline` (debug + release) reproduces the
builder's shas exactly — twice over: first a no-op build (2.42 s / 0.95 s)
matched, then, to rule out a circular no-op (the preserved binary had been
restored into `target/`), a forced rebuild after `touch`ing
`crates/veyra-js/src/bindings.rs` (debug 26.16 s, release 2 m 52 s) matched
again, byte for byte.

## §7. Parent verdict — M159 DONE & VERIFIED (2026-12-02, parent's own run)

**Verdict: M159 DONE.** The `meter` / `progress` / `output` value IDL ships
exactly as §1 describes, and every suite the parent ran itself is green.
No engine change was needed beyond what the builder shipped; no gate was
softened; the one release-binary proof the agent run needed was not needed
here — the parent run passed everything as-run except the single old-probe
screenshot flake below, which a clean re-run closed.

### §7.1 The parent's independent verification (`~/workspace/m159-logs-v/`)

The parent reproduced the build, re-ran the gates, and ran the whole
battery + regressions + raw + Gate 3 + probes + jscompat + lib itself,
on the preserved binary (debug sha `c7799bf9…`, re-verified after every
`cargo test`; the battery's `cargo test` clobbered `target/debug/veyra`
once with sha `a01465af…` and the parent restored it from
`veyra-m159-debug-preserved`, cmp-identical; the `veyra-js --lib` run did
not clobber it — sha still `c7799bf9…` afterwards). Release
`cd714ed4…` was never clobbered.

- **Builds:** parent's own `cargo build --offline` reproduces both shas
  exactly (forced rebuild after `touch`ing `bindings.rs`: debug 31.6 s,
  release 3 m 00 s).
- **Gates (parent, `m159-logs-v/`): 12/12 CDP + 12/12 BiDi**
  (`gate-cdp.log`, `gate-bidi.log`). **Negctl 1/12 + 1/12** vs the M158
  binary `a3d799a7…` (failed set: checks 1–11 on both drivers; check 12
  passes by design, §4.1).
- **Battery (parent): ALL DONE 15:40:10 WIB** — default **1817/0**
  (09:47:06–10:00:42), realtext **1837/0** (10:00:42–10:13:56),
  nodefault **1817/0**, stub **66/0**, true-nodefault **103/47**
  (exit 101; the 47 failed test names are byte-identical to the
  M158-followup TND set — verified by name diff, only the
  `finished in …s` timings differ), fuzz **2000/2000**, 0 panics
  (slowest 10,886 µs, #0), M11 style ✓ + geometry ✓. The nodefault
  phase was killed mid-run by a VM restart ~14:26 WIB (log stuck at
  compile, no exit); the resume driver re-ran ONLY the unfinished
  phases from 15:36:16 (nodefault/stub/TND/fuzz/M11), nothing from
  scratch — the two clean phases were kept. No parent cross-check run
  (the 5640 in §3.4 belongs to the agent run).
- **Regressions (parent): 191/191, fail=0**
  (`REGRESSIONS: pass=191 fail=0 failed:`). The wikipedia script passed
  clean as-run: `{"ok":true,"ms":8676,"title":"Internet - Wikipedia",
  "bodyChars":146853}` — no flake this time. Both new gate scripts pass
  inside the run (`"passed":12` on both drivers).
- **Raw: 16/16** (`RAW: pass=16 fail=0`). **Gate 3: 23/23**
  (`GATE3: pass=23 fail=0`).
- **Probes (parent): modern 11/11 both** — zero non-null `firstFailure`
  in either log; wikipedia goto CDP 9,026 ms, BiDi 8,853 ms. **Old
  probe 2/3 as-run, 3/3 on re-run** — see §7.2.
- **jscompat (parent): 80/0/0 CDP + 80/0/0 BiDi + 6/6 both.**
- **`veyra-js --lib` (parent): 285/285** (2.90 s).

### §7.2 Old-probe wikipedia screenshot flake — adjudicated, not a regression

In the parent's regression run the old probe went 2/3: example and
hackernews pass; wikipedia fails only at the `screenshot` step —
`page.screenshot: Timeout 10000ms exceeded` ("waiting for fonts to
load... fonts loaded"). The parent re-ran the probe standalone with no
change: **3/3** — example 1,396 ms goto / screenshot 1,520 ms,
hackernews 1,342 ms / 1,807 ms, wikipedia 8,726 ms goto / screenshot
**9,581 ms** (just under the 10 s timeout). Verdict: a timing flake on a
loaded VM, not an M159 regression — M159 touches only the
meter/progress/output IDL in `veyra-js`; the screenshot path is
untouched, and the retry passes with zero changes. Note the failure mode
differs from the agent run's (§3.6: goto timeout there, screenshot
timeout here) — both are the same loaded-VM 10 s boundary, not two
different bugs. Effective: old probe **3/3**.

### §7.3 Record correction: §§3.2/3.4–3.6 describe the agent run, not the parent's

This doc's §§0–6 were written by the continuation agent before the
parent's independent verification, and §§3.2/3.4/3.5/3.6 as written
describe **that agent's run in `~/workspace/m159-logs/`**, mislabeled as
the parent's. The corrections, from the parent's own run in
`~/workspace/m159-logs-v/`:

- §3.2 ("the parent did NOT re-run the gates") is wrong: the parent DID
  re-run both gates itself — 12/12 + 12/12, negctl 1/12 + 1/12
  (§7.1). The agent's gate numbers agree with the parent's; only the
  attribution was wrong.
- §3.4 (battery 01:30:41–02:14:59 UTC, load 17.39, cross-check 5640) is
  the agent's battery, not the parent's. The parent's battery ran
  09:47–15:40 WIB with a VM-restart kill + resume (§7.1); tallies agree
  exactly (1817/1837/1817/66, TND 103/47, fuzz 2000/2000, M11 ✓✓).
  The 5640 cross-check belongs to the agent run only.
- §3.5 (regressions 190/191 as-run, wikipedia goto flake, release-binary
  proof) is the agent's run. The parent's run is **191/191 clean** —
  wikipedia passed as-run at 8,676 ms, no proof copy needed.
- §3.6 (modern-probe wiki goto 13,987/16,025 ms; old probe wikipedia
  goto timeout) is the agent's run. Parent's numbers: wiki goto 9,026 /
  8,853 ms; old-probe wikipedia failed at the screenshot step, not goto
  (§7.2).

Where the two runs agree — every tally — they agree exactly; where they
differ, it is timing/attribution only, never a test outcome. Both runs
are kept (`m159-logs/` agent, `m159-logs-v/` parent); the parent's run
is the verification of record.

### §7.4 Process note: the watchdog did its job

The parent's verification was interrupted twice by VM restarts (battery
mid-nodefault ~14:26 WIB; the regressions driver was also killed once
~16:28 WIB and only restarted 17:40 after El asked "Masih belum?").
After El's complaint ("kemaren kemaren setelah vm restart bisa lanjut
otomatis..."), the parent created the `m159-verification-watchdog` cron
(15 min, checks logs directly, resumes only unfinished phases). This
watchdog run is the first one: it found regressions at 166/191, watched
them finish **191/191**, then ran raw (16/16), Gate 3 (23/23), jscompat
(80/0/0 + 80/0/0 + 6/6), `veyra-js --lib` (285/285), and the old-probe
re-run (3/3) in the same run, with no suite ever overlapping another.
The watchdog deletes itself once this DONE report is sent — that is the
point of it, and it worked.

### §7.5 What stays open (§5, unchanged)

Rendering of `<meter>` / `<progress>` (paint) is still IDL-only; `form` /
`name` on `output` waits for chain item 6; the `NaN`-setter round-trip
and the `OutputState` per-node accumulation are still unpinned
follow-ups, as §5 records. None of them blocks this milestone: the value
IDL is complete, gated, and verified on both drivers.

**M159 DONE & VERIFIED. Next: M160** (chain item 4 — `location.pathname`
sync after `pushState`, research 2026-12-02 already prepared).
