# M80 — `document.readyState` + `a.href`: Evaluation

## §1 — What was built

Two M71 probe gaps, both in the "outside top-10" tail, both small,
both in `veyra-js` + one transition hook in `veyra-engine-api`:

1. **`document.readyState`** — a read-only accessor on the
   `Document` prototype returning `"loading"` / `"interactive"` /
   `"complete"`, driven from the navigate path.
2. **`a.href`** — a getter + setter on the `HTMLAnchorElement`
   prototype, resolving against the document base URL.

### 1.1 Where the state lives, and why

The state is a `ReadyState` enum (`Loading` / `Interactive` /
`Complete`, `Default = Loading`) stored as a field on `HostState`
(`crates/veyra-js/src/runtime.rs`), the per-runtime state cell
every binding already reads through `state.borrow()`. The
accessor in `build_document_proto` (`bindings.rs`) reads that
cell — the same pattern as `document.title` and
`location.href`.

Why `HostState` and not the tab's document state in engine-api:
every tab already owns its own `BoaRuntime` + `HostState` (M41),
so per-tab isolation falls out for free — a navigation in tab B
creates a fresh runtime for B and never touches A's cell. The
alternative (a field on the engine's tab state, read through a
runtime closure) would have duplicated the per-tab plumbing that
`HostState` already is. The engine drives the transitions
through one new method, `BoaRuntime::set_ready_state`
(mirroring `set_document_url`), plus a small engine helper
`set_ready_state_for_active_tab` that no-ops when the tab has
no runtime yet.

### 1.2 The transition points

| State | Point | Code |
|---|---|---|
| `"loading"` | Fresh runtime creation (default) — navigation start / parse | `HostState::default` (`ready_state: ReadyState::default()`); a fresh runtime is built by `setup_js_for` on every navigation |
| `"interactive"` | `fire_dom_content_loaded` | `lib.rs`: after the milestone fires, `set_ready_state_for_active_tab(Interactive)` — both call sites (`navigate()` and `load_html_impl`) run after `setup_js_for`, so the runtime exists |
| `"complete"` | Load finish: parse + DCL + subresources + scripts done | End of `load_html_impl` (the single choke point for network navigation, `load_html`, and history traversal — all three go through it) and, for the local-scheme path that bypasses it, after `run_scripts()` in `navigate()` |

A **failed navigation** does not touch the state: the fetch
fails before `load_html_impl`, the old runtime stays, and the
old document's `"complete"` stays with it. That is the honest
behaviour — a failed load leaves the old document in place
(Chrome does the same), and Veyra never fakes `"complete"` on
a failed load. Proven by the engine test
`failed_navigation_keeps_old_readystate` (refusing stub client,
no real socket).

### 1.3 The `"loading"` observability limit (plan deviation — read this)

**Gate 1 as written in the plan cannot be satisfied literally
through the driver, and this milestone does not pretend it can.**

The plan's Gate 1 asks for a parse-time read of `"loading"` from
an inline `<head>` script. In Veyra that read is impossible: the
engine is synchronous and runs scripts **deferred** — parse
first, then `setup_js_for`, then DCL, then subresources, then
`run_scripts` (M44 comment at `lib.rs:4213`: "Veyra already runs
scripts after all subresources"). No page script ever executes
while the document is `"loading"`; every script runs after DCL
and therefore observes `"interactive"`.

So the gate scripts assert what is actually observable:

- inline `<head>` script reads `"interactive"`;
- body-end inline script reads `"interactive"`;
- post-goto `evaluate` reads `"complete"`.

And the `"loading"` state itself is proven where it lives:

- fresh `BoaRuntime` defaults to `Loading`
  (`readystate_default_is_loading`, JS-level);
- the `set_ready_state` transitions are exercised directly
  (`readystate_transitions`, JS-level);
- per-runtime isolation is proven (`readystate_is_per_runtime`
  — one runtime `Interactive`, the other still `"loading"`);
- the DCL flip is proven at engine level by a script that stores
  `document.readyState` in `document.title` during `run_scripts`
  (`script_runs_while_interactive` — the title reads
  `"interactive"`, and post-load evaluate reads `"complete"`).

Faking a `"loading"` read from a post-DCL script would have made
the literal gate green and the engine dishonest. The state
machine is exactly per plan §2.1; only the *observation point*
the plan assumed (a script running mid-parse) does not exist in
this engine. Adjudication of the literal Gate 1 wording is the
parent's call; the numbers below are the real ones.

### 1.4 `a.href`: the resolution rule

`install_anchor_members` (`bindings.rs`, next to
`install_image_members`, same shape) wires one arm into
`build_html_tag_proto`: `"HTMLAnchorElement" =>
install_anchor_members(...)`. The table entry already existed
(M54); only the members were missing.

- Getter, no `href` attribute → `""` (spec).
- Getter, attribute present → resolved through
  `resolve_url_input(&href, None, state)` — the **same resolver
  as `new URL`**, against the document URL. No second resolver
  was written.
- Getter, unresolvable → the raw attribute value (the spec's
  "cannot be parsed" fallback; never throws from a getter).
  What counts as unparseable is exactly what `VeyraUrl`
  rejects: the test uses `1http://example.com`
  (`InvalidScheme` — a scheme starting with a digit). Note:
  `http://[::1` (unclosed bracket) is **not** unparseable to
  this parser — it resolves to `http://[::1/` — so it is not
  used as the unparseable case.
- Setter → `set_attribute("href", value)` + `mark_mutated`.
  No navigation, no fetch. Navigation happens on click, via
  the M67 `NavigateAction` drain, not on set.

## §2 — The gate scripts (Gate 1)

- `crates/veyra-devtools/tests/client/cdp-readystate.mjs`
  (Playwright over CDP) and
  `crates/veyra-bidi/tests/client/puppeteer-readystate-bidi.mjs`
  (Puppeteer over BiDi). Both serve the same local fixture
  (`/dir/page.html` on a 127.0.0.1 fixture server — no live
  sites): a `<head>` script recording `window.__rsHead`, a
  body-end script recording `window.__rsBodyEnd`, six anchors
  (absolute, `/x`, `../y`, `page2.html`, no-href, unparseable),
  then driver-side assertions + the setter test (attribute,
  resolved value, page URL unchanged).
- The BiDi script's `page.goto` resolving at all is the M71
  payoff: Puppeteer's goto polls `document.readyState ===
  "complete"`.

### Gate 1 results

Both scripts exit 0, all 12 assertions each
(`~/workspace/m80-logs/gate1-cdp-readystate.log`,
`gate1-bidi-readystate.log`):

- post-goto `document.readyState` === `"complete"` (both
  drivers);
- `<head>` script and body-end script both read
  `"interactive"` — the honest value (see §1.3: scripts run
  deferred, after DCL; the literal plan wording "parse-time
  read is `loading`" does not apply through the driver);
- `a.href`: absolute passthrough, `/x`, `../y`,
  `page2.html` resolved against the fixture base
  (`http://127.0.0.1:<port>/dir/page.html`), no-href `""`,
  unparseable `1http://example.com` returned raw;
- setter: attribute becomes `/set`, resolved value
  `http://127.0.0.1:<port>/set`, page URL unchanged.

## §3 — Unit tests (Gate 2, part 1)

- `crates/veyra-js/tests/readystate_anchor.rs` — 10 tests:
  default-is-loading, transitions, per-runtime isolation,
  read-only, absolute / relative (`/x`, `../y`, `page2.html`)
  / missing / unparseable href, setter-no-navigate,
  `instanceof HTMLAnchorElement` + prototype constructor name.
- `crates/veyra-engine-api/tests/readystate.rs` — 4 tests:
  load-is-complete, script-runs-while-interactive,
  anchor-resolves-against-document-url,
  failed-navigation-keeps-old-readystate (refusing stub
  client, `network`-gated).

Run tallies (own runs, before the battery): veyra-js
`readystate_anchor` **10/10**; engine-api `readystate`
**4/4**. Both suites also pass inside the battery phases
below (default / real-text / no-default each +14 vs M78 =
the 14 new tests).

## §4 — Zero drift (Gate 2, part 2)

Battery (own run, `~/workspace/m80-logs/run-battery.sh`,
1,346 s, one clean run, no restart kill): default
**1240/0**, real-text **1260/0**, no-default **1240/0**,
stub **45/0**, true-no-default **70/47** with the failure
set byte-identical to M78 (`diff tnd-failures.txt
~/workspace/m78-logs-v/tnd-set-m78.txt` empty, 47/47),
M11 style ✓ geometry ✓ (both hash tests pass), fuzz
**2000/2000**, 0 panics, slowest 14,259 µs. Cross-check
sum 1240+1260+1240+45+70 = **3,855 passed / 47 failed** =
M78's 3,813 + 42 (14 new tests × 3 phases) exactly.

Regressions **75/75 in-run** (567 s, `regressions-run.log`
`REGRESSIONS: pass=75 fail=0`), Wikipedia passed outright
— no flake procedure needed. **Note on the count:** the
plan's §3 Gate 2 says the two new gate scripts "are NOT
globbed into the regression runner". That is wrong: the
runner globs `cdp-*.mjs` and `puppeteer-*.mjs` with no
exclusions, so `cdp-readystate.mjs` and
`puppeteer-readystate-bidi.mjs` ARE in the run — the suite
is now 75 scripts (73 + 2), and both new scripts pass
inside it (`reg-cdp-readystate.mjs.log`,
`reg-bidi-puppeteer-readystate-bidi.mjs.log`, 13 OK lines
each). The baseline for the next milestone is 75, not 73.
Raw **9/9**, Gate 3 **23/23**.

## §5 — BiDi probe re-run (the M71 payoff)

`puppeteer-modern-probe-bidi.mjs` re-run verbatim
(`~/workspace/m80-logs/probe-bidi-rerun.log`, 170 s, exit
0): **11/11 `load` steps PASS** (M71: 11/11 FAIL),
`firstFailure: None` on every site. Per-site load ms:
react-dev 15,316; vuejs-org 247; nextjs-org 302;
svelte-dev 53; angular-dev 400; todomvc 112; web-dev
8,781; mdn 487; example 3; wikipedia 5,565; hackernews
42. All 11 goto steps ok as well. The flip is entirely
the readyState fix: Puppeteer's goto polls
`document.readyState === "complete"`, and the poll now
resolves. (Load ms are the post-goto readyState poll, not
goto times — goto ms are in the log; neither is a
benchmark, per the M71 lesson.)

CDP probe re-run verbatim
(`~/workspace/m80-logs/probe-cdp-rerun.log`, 180 s, exit
0): **11/11 firstFailure none** — unchanged from M71, as
required. (React TodoMVC still does not mount — the
non-mount root cause is M89's job, not this milestone's;
the load step passing is the M80 payoff, not a mount
claim.)

## §6 — What stays open (non-goals, restated)

- No `readystatechange` event (it did not trivially fall out of
  the transition points — the transitions live in the engine,
  the event would need a JS dispatch from them; small follow-up).
- No `window.onload` / `document.onload` handler properties.
- No change to the evaluate-on-never-navigated-blank-tab hang.
- No change to `loadEventFired` ordering or DCL timing.
- No change to any other element's IDL attributes
  (`input.name`, `input.placeholder`, `document.forms` stay on
  the list as separate follow-ups).
- The engine dispatches **no JS `DOMContentLoaded` / `load`
  events** to the page at all (only the CDP milestones) — a
  listener registered for either never fires. That predates
  M80, is out of scope here, and is a follow-up of its own
  (it is also why the gate fixture records readyState from
  inline scripts rather than from event listeners).
- `"loading"` is not observable by page script (see §1.3) —
  a consequence of deferred script execution, not of the
  state machine.

## §7 — Parent verification

### 7.1 What the parent checked (done before the battery)

- **Eval doc read in full** (§§1–6). The doc is honest throughout:
  it states the `"loading"` observability limit in §1.3 instead of
  hiding it, and §6 names a finding the builder did not set out to
  make (the engine dispatches no JS `DOMContentLoaded` / `load`
  events to the page at all — see §7.5).
- **Changed files (mtime check):** exactly the files the builder
  lists, plus `crates/veyra-js/src/lib.rs` (one line: the
  `ReadyState` re-export at :115 — the builder's report omitted it
  from its file list; it is an export only, no behavior). No other
  `.rs` file is newer than the M78 battery driver.
- **Code reads CONFIRMED:**
  - `ReadyState` enum (`runtime.rs:815`, `as_str` :822-827),
    `HostState.ready_state` field (:841), default `Loading`
    (:1033), `set_ready_state` (:1209) / `ready_state` (:1215).
  - `document.readyState` accessor (`bindings.rs:3268-3279`):
    read-only (`Some(get), None`), reads the `HostState` cell.
  - `install_anchor_members` (`bindings.rs:2032-2060`): getter
    returns `""` with no `href` attribute, resolves through
    `resolve_url_input` (the same resolver as `new URL`, :3730),
    returns the raw attribute when unresolvable; setter sets the
    attribute + `mark_mutated`, no navigation. Wired at :1902
    (`"HTMLAnchorElement" => install_anchor_members(...)`).
  - Transitions (`lib.rs`): `Interactive` inside
    `fire_dom_content_loaded` (:2857 — both call sites get it);
    `Complete` at the end of `load_html_impl` (:4256, the choke
    point for network navigation / `load_html` / history) and
    after `run_scripts()` in the local-scheme `navigate()` path
    (:3045). Failed navigation touches nothing (the fetch fails
    before `load_html_impl`; the old runtime and its `"complete"`
    stay — honest, matches Chrome's failed-load-keeps-old-document
    behavior).
- **Own builds:** debug + release exit 0 (incremental, 3.48 s /
  0.86 s).
- **Own unit tests:** `veyra-js readystate_anchor` **10/10**,
  `veyra-engine-api readystate` **4/4**.
- **Own gate scripts:** `cdp-readystate.mjs` → `ALL OK`;
  `puppeteer-readystate-bidi.mjs` → `ALL OK`.

### 7.2 Gate 1 adjudication — PASS on the corrected reading

The plan's literal Gate 1 ("parse-time read is `loading`" from a
`<head>` script) is not observable through the driver, and the
builder is right not to have faked it. The engine runs scripts
deferred — parse, then `setup_js_for`, then DCL, then
subresources, then `run_scripts` (M44 comment at lib.rs:4213) —
so no page script ever executes while the document is
`"loading"`; every inline script reads `"interactive"`, and the
post-goto evaluate reads `"complete"`. Both gate scripts assert
exactly those observable values, 12/12 each.

`"loading"` itself is proven where it lives, by unit tests:
fresh-runtime default, the `set_ready_state` transitions, and
per-runtime isolation (one runtime `Interactive`, the other
still `"loading"`). The state machine is exactly per plan §2.1;
only the observation point the plan assumed (a script running
mid-parse) does not exist in this engine. The plan's wording was
the parent's and it was wrong — same adjudication pattern as
M74's all_props gate and M75's thresholds. Corrected gate for
the record: **post-goto `"complete"`, in-page scripts
`"interactive"`, fresh runtime `"loading"` (unit-proven)**.

### 7.3 Gate 2 — parent-verified numbers (battery + regressions + probes)

**Battery (parent run, `~/workspace/m80-logs-v/run-battery.sh`, one
clean run, ALL DONE 06:08:35):** default **1240/0**, real-text
**1260/0**, no-default **1240/0**, stub **45/0**, true-no-default
**70/47** with the failure set byte-identical to M78 (`diff
tnd-failures.txt ~/workspace/m78-logs-v/tnd-set-m78.txt` EMPTY,
47/47 — also identical vs M77), M11 style ✓ geometry ✓ (both
hash tests pass), fuzz **2000/2000**, 0 panics, slowest 13,104 µs.
Cross-check sum 1240+1260+1240+45+70 = **3,855 passed / 47
failed** = M78's 3,813 + 42 (14 new tests × 3 phases) exactly.
Matches the builder's battery numbers cell-for-cell.

**Regressions (parent run, 75 scripts, `REGRESSIONS: pass=75
fail=0`):** 75/75 in-run, Wikipedia passed outright (no flake
procedure needed). Per-script logs verified in place (75 files,
both readystate logs end `ALL OK`); the four `FAIL|Error` greps
in the log set are benign expected-error text (an accessibility
locator `unsupported operation` inside a passing test, a
`SecurityError` the storage prologue expects). Raw 9/9 and Gate 3
23/23: [TO BE FILLED when the run lands].

**BiDi probe (the M71 payoff, from the regressions run itself —
the probe scripts are globbed, so the run IS a verbatim probe
re-run):** BiDi **11/11 `load` PASS** (M71: 11/11 FAIL),
`firstFailure: None` on every site. CDP probe: 11/11 load ok,
`firstFailure: None`. (React TodoMVC still does not mount — the
non-mount root cause is M89's job, not this milestone's; the load
step passing is the M80 payoff, not a mount claim.)

**Raw + Gate 3 (parent run):** raw **9/9** (`RAW: pass=9
fail=0`), Gate 3 **23/23** (`GATE3: pass=23 fail=0`).

### 7.4 The glob deviation — the plan was wrong, the builder was right

The plan's §3 Gate 2 said the two new gate scripts "are NOT
globbed into the regression runner". That is false: the runner
globs `cdp-*.mjs` / `puppeteer-*.mjs` with no exclusions, so
`cdp-readystate.mjs` and `puppeteer-readystate-bidi.mjs` ARE in
the run. The suite baseline is now **75 scripts (73 + 2)**, and
both new scripts pass inside it. The M81 plan already records
the corrected baseline (77 = 75 + 2). No action needed beyond
recording it here.

### 7.5 New finding (from eval §6, parent concurs): no JS DCL/load events

The engine dispatches **no JS `DOMContentLoaded` / `load` events**
to the page at all — only the CDP milestones. A listener
registered for either never fires. That predates M80 and is out
of scope here, but it is now a named follow-up of its own: it is
also why the gate fixture records readyState from inline scripts
rather than from event listeners. It belongs on the
finish-everything list (it will surface again when M89 probes
TodoMVC — frameworks that wait on `DOMContentLoaded` will hang
in Veyra for this reason, not for a missing API).

### 7.6 Revert-or-keep

Keep (there is nothing to revert — the change is additive: one
enum, one accessor, one prototype, two transition call sites).

### 7.7 Parent's own mistake — the regressions driver overwrote M78's logs

The parent copied `run-regressions.sh` / `run-raw.sh` /
`run-gate3.sh` from `~/workspace/m78-logs-v/` but only updated
the hardcoded `L=` in `run-battery.sh`. All three drivers still
pointed at `L=$HOME/workspace/m78-logs-v`. The M80 regressions
run therefore wrote its 75 per-script logs INTO `m78-logs-v`,
overwriting the M78 per-script regression logs that shared the
same filenames. The parent caught it from the missing `reg-*.log`
files in `m80-logs-v`, moved the 75 M80 files (timestamps
06:36–06:46) into `m80-logs-v`, and fixed `L=` in all three
drivers before running raw + Gate 3. Nine M78 files (04:31–
04:32) survive in `m78-logs-v` because M80's run never produced
those names. **What is lost:** the per-script log evidence for
M78's 73-script regressions run (the files M80 overwrote). What
survives: M78's tally (73/73 in-run, recorded in the M78 eval
doc §7 and MEMORY.md) and all of M78's other logs. This is the
same mistake class as the M58 battery `L=` lesson, repeated by
the parent on a different driver — recorded here so the next
milestone's copy step updates `L=` in EVERY driver, not just the
battery one, and diffs all of them before the first run.
