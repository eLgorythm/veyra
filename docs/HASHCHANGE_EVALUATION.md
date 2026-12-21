# `hashchange` dispatch — Evaluation (M102)

## §0. What shipped

M102 dispatches the `hashchange` event at the window, mirroring
the `popstate` dispatch (M57) exactly. The
`window.onhashchange` accessor already existed (M101 table row)
and stored its handler in `window_listeners` — it fires as
soon as something dispatches the event; M102 is that
something. Nothing else changed: no `HashChangeEvent`
constructor (recorded deviation, same as `popstate`'s
plain-`Event` treatment), no Location setters, no change to
the fragment-only in-place entry update (M100 deviation
stands).

**Dispatch.** New `BoaRuntime::dispatch_hashchange(old_url,
new_url)` (runtime.rs): a plain `Event` named `"hashchange"`
(not cancelable, does not bubble) with `oldURL` / `newURL`
own-properties set to the full href forms (fragment included)
— the `popstate` `state` own-property pattern — dispatched
through `dispatch_event_at_window`, then `drain_staging()`.
The `window.onhashchange` handler and `addEventListener`
listeners both fire through the existing path; no dispatch
changes. A stub returning `false` mirrors the stub
`dispatch_popstate`.

**Fire rule — only when the fragment actually changes.**
The call sites compare the parsed `VeyraUrl.fragment`
values; `None` vs `Some("")` count as different.
Same-fragment clicks fire NOTHING.

**Two call sites, both in lib.rs:**
- (a) `apply_fragment_only`: after the in-place update
  (`set_document_url`), when `target.fragment !=
  current.fragment`, `dispatch_hashchange(&current_url,
  href)` on the tab's runtime. The old URL is the
  pre-update `current_url`; the new URL is `href`.
- (b) Traversal landing site, next to the
  `dispatch_popstate` call: the pre-traversal entry URL is
  captured before the traversal runs; after landing
  (`landed == index`), if the old and new URLs have the same
  display form but different fragments,
  `dispatch_hashchange(old, new)`. `popstate` keeps firing
  for every traversal, unchanged.

**Spec-negatives (gated, §3):** `pushState` / `replaceState`
with a fragment change fire NO `hashchange`; a
same-fragment click fires NO `hashchange`; a fragment-only
click that removes the fragment (`#frag` → no fragment)
DOES fire (fragment changed from `Some` to `None`); a full
navigation (`goto`) fires NO `hashchange`.

### Deviations from the plan

None in the engine design. One test-only correction, a
script bug, no engine change:

- **Gate 1 first run failed at step 6 on both drivers**
  (`history.length` after `goto #trav1`: expected 3, got 5
  CDP / 4 BiDi). The script's entry-count model was wrong
  in two places: (1) the fresh driver tab does NOT start at
  length 1 — CDP starts at 2, BiDi at 1 (the engine-level
  fresh tab starts at 1, per `location_anchor_clicks`);
  (2) `pushState` PUSHES an entry (spec, of course — the
  script's author counted it as in-place). The length
  assertions are now relative (delta from the length after
  `replaceState`, +1 / +2 after the two gotos) instead of
  absolute. Both scripts green after the fix. The
  driver-difference in fresh-tab length is recorded as a
  finding in §4.
- A first diagnostic attempt (a scratch script, deleted)
  hung on `page.evaluate` against the never-navigated blank
  tab — the known carried limitation
  ("evaluate-on-never-navigated-blank-tab hang"); the
  diagnostic was re-run starting from `goto`, which is the
  shape every gate script already uses. Not M102 scope.

## §1. Code map

| Area | File | What changed |
| --- | --- | --- |
| Dispatch | `crates/veyra-js/src/runtime.rs` (`dispatch_hashchange`, real + stub) | New method mirroring `dispatch_popstate` exactly; `oldURL`/`newURL` own-properties via `BoaValue::from(JsString::from(...))` |
| Click site | `crates/veyra-engine-api/src/lib.rs` (`apply_fragment_only`) | After `set_document_url`, fire when `target.fragment != current.fragment` |
| Traversal site | `crates/veyra-engine-api/src/lib.rs` (`navigate_to_history_entry_with_loader`) | Pre-traversal URL captured before the `match`; after landing (`landed == index`), fire when display forms are equal and fragments differ |
| Fixture | `crates/veyra-engine-api/tests/server.rs` (`hist_page`) | `hashchange` listener logging `oldURL->newURL` to `localStorage['hash-log']` (same pattern as the `popstate` `pop-log`) — the history_js tests are unaffected (they read only `pop-log`; no existing test traverses across fragments) |

### Engine tests (new)

- `crates/veyra-engine-api/tests/hashchange.rs` (6 tests):
  `fragment_only_click_dispatches_with_old_and_new_urls`
  (both registration paths + `type`/`bubbles`/`cancelable`
  flags), `same_fragment_click_fires_nothing`,
  `removing_the_fragment_fires`,
  `push_state_and_replace_state_with_fragment_change_fire_nothing`,
  `traversal_across_fragment_change_fires`,
  `traversal_same_fragment_fires_nothing_but_popstate_fires`.

### Gate scripts (new, 2 total → suite 104 → 106)

- CDP (`crates/veyra-devtools/tests/client/`):
  `cdp-hashchange.mjs`.
- BiDi (`crates/veyra-bidi/tests/client/`):
  `puppeteer-hashchange-bidi.mjs`.
- Fixture page (both scripts, same HTML): fragment links
  `#one` / `#two` / `/` (plain), page script registers
  `hashchange` both ways and logs `ae:` / `on:` records
  to `localStorage['hc-log']`, `popstate` to
  `localStorage['ps-log']`.

## §2. Gates

### Gate 1 — the event fires, with the right payloads — 2/2 green

| Script | Result |
| --- | --- |
| `cdp-hashchange.mjs` | PASS (`gate1-cdp-hashchange.log`) — all 8 steps, ALL OK |
| `puppeteer-hashchange-bidi.mjs` | PASS (`gate1-puppeteer-hashchange-bidi.log`) — all 8 steps, ALL OK |

Step flow (both drivers): (0) load, logs empty; (1) click
`#one` fires with `oldURL` = base, `newURL` = base + `#one`,
through BOTH `addEventListener` and `window.onhashchange`;
(2) same-fragment click fires nothing (500 ms settle);
(3) click `#two` fires (old `#one`, new `#two`);
(4) click `/` (remove fragment) fires; (5) `pushState` /
`replaceState` to a different fragment fire nothing
(500 ms settle each); (6) two full `goto`s fire nothing
and push entries (relative length +1 / +2); (7) `back()`
across same-fragment entries: `popstate` fires, no
`hashchange`; (8) `back()` across fragment-differing
entries: `hashchange` fires (old `#trav1`, new
`#replaced`) and `popstate` fires.

### Engine tests — 6 new, all pass

`hashchange` 6/6 on the first run (no failures to iterate
on).

### No-change audit

- `history_js.rs` `popstate` tests still pass unmodified
  (covered by the battery default phase, 1451/0 — the file
  is unchanged; the `hist_page` addition only adds a
  listener, and no existing test traverses across
  fragments).
- The M100 hash-navigation gate scripts still pass
  unmodified (covered by the regressions run — both
  `cdp-hash-navigation.mjs` and
  `puppeteer-hash-navigation-bidi.mjs` green).

### Gate 2 — battery — GREEN (one run, fixed tree)

- default **1451** passed, 0 failed (M101 1445 + 6)
- realtext **1471** passed, 0 failed (M101 1465 + 6)
- nodefault **1451** passed, 0 failed (M101 1445 + 6)
- stub **52** passed (M101 52)
- true-nodefault **73** passed / **47** failed — TND
  failure-set diff vs M101: EMPTY (47 = 47, identical names)
- fuzz **2000/2000**, 0 panics, slowest 11,013 µs (#0)
- M11 style + geometry hashes unchanged ✓✓
- cross-check **4498/47** = M101 4480 + 3×6 ✓

No tally moves except the 6 named new tests. (The battery
took ~28 min — VM slowness, not a regression.)

### Gate 3 — regressions / raw / Gate 3 / probes — GREEN

- regressions **105/106** (suite 104 → 106; the only
  failure is the known Wikipedia flake — proof below)
- raw **9/9** (`raw.log`)
- Gate 3 **23/23** (`gate3.log`)
- probes **11/11 both drivers** (`probe-cdp.log`,
  `probe-bidi.log`: 11 sites, 11 `load` ok, 11
  `firstFailure: null`)
- old probe **3/3** (`probe-old.log`): WS opened, first
  message is Playwright `initialize` (not `session.new`),
  `firefox.connect` times out — the M22 negative result
  holds.

**Wikipedia flake proof** (`wiki-proof.log`): the proof
copy (release binary, 30 s timeout, diff-verified to differ
only in the binary path + timeouts) exited 0 with
`{"ok":true,"ms":13500,"bodyChars":146726}`. The `ms` is
above the M82–M100 proof band (4.6–11.1 s) — the VM was
loaded after a 28-minute battery + 10-minute regressions
run — but `bodyChars` matches the M100 proof exactly
(146,726) and the run passed with margin inside the 30 s
timeout. Flake, not a regression.

## §3. The spec-negative proofs

All four negatives are asserted in both gate scripts AND
in the engine tests (same matrix at both levels):

| Negative | Gate proof | Engine proof |
| --- | --- | --- |
| `pushState` to a different fragment fires nothing | step 5, 500 ms settle, log unchanged | `push_state_and_replace_state_...` |
| `replaceState` to a different fragment fires nothing | step 5, 500 ms settle, log unchanged | same test |
| Same-fragment click fires nothing | step 2, 500 ms settle, log unchanged | `same_fragment_click_fires_nothing` |
| Full navigation (`goto`) fires nothing | step 6, log unchanged after both gotos | (implicit: every engine test asserts the log is empty before its action) |

And the positive that is easy to get wrong: removing the
fragment (`#frag` → plain URL) DOES fire — step 4 in both
gate scripts, `removing_the_fragment_fires` in the engine
tests. The `oldURL`/`newURL` payloads are the full href
forms in every fired event (asserted exactly, including
the fragment on both sides).

## §4. Open items

- **Fresh-tab `history.length` differs by driver** (found
  by the Gate 1 length failure, §0): a fresh CDP page
  starts at length 2, a fresh BiDi page at length 1, an
  engine-level fresh tab at length 1. Pre-existing
  behavior, not M102 scope — but any future gate script
  asserting absolute history lengths must account for it
  (this milestone's scripts assert deltas).
- `hashchange` is now dispatched, but the M100 deviations
  it sat next to remain: fragment-only anchor clicks
  update the CURRENT entry instead of pushing (browsers
  push); `URL.href`/`toString` omit the fragment;
  redirect `Location` with a fragment does not reach the
  document URL; `PopStateEvent` has no JS constructor;
  no `HashChangeEvent` constructor (this milestone's
  recorded deviation — the event is a plain `Event` with
  `oldURL`/`newURL` own-properties).
- Carried: `window.self` missing; `<script src>`
  onload/onerror never fire; `setImmediate` presumably
  absent (unverified); no JS `DOMContentLoaded` / `load`
  events dispatched to the page (M80); evaluate on a
  never-navigated blank tab hangs (known limitation —
  bit the first diagnostic attempt in §0); `script.
  addPreloadScript` `contexts` scoping (M96 §2.8, fresh
  symptom in M101).

## §5. Log index

All logs in `~/workspace/m102-logs/` (drivers copied from
`~/workspace/m101-logs/`, `L=` updated in ALL four,
diff-verified to differ only in `L=`):
- `gate1-cdp-hashchange.log`, `gate1-puppeteer-hashchange-bidi.log`
  — Gate 1, both new scripts, ALL OK.
- `battery-default.log` (1451/0), `battery-realtext.log`
  (1471/0), `battery-nodefault.log` (1451/0),
  `battery-stub.log` (52/0), `battery-true-nodefault.log`
  (73/47), `battery-progress.txt`, `battery-stdout.log`,
  `fuzz.log` (2000/2000, slowest 11,013 µs).
- `regressions.log` (REGRESSIONS: pass=105 fail=1, only
  `playwright-wikipedia.mjs`) + per-script `reg-*.log`
  (including `reg-cdp-hashchange.mjs.log` and
  `reg-bidi-puppeteer-hashchange-bidi.mjs.log`, both ALL
  OK).
- `wiki-proof.log` — Wikipedia flake proof (exit 0,
  `{"ok":true,"ms":13500,"bodyChars":146726}`).
- `raw.log` (RAW: pass=9 fail=0), `gate3.log` (GATE3:
  pass=23 fail=0).
- `probe-cdp.log`, `probe-bidi.log` (11/11
  `firstFailure: null` each), `probe-old.log` (M22
  negative holds).
- `run-battery.sh`, `run-regressions.sh`, `run-raw.sh`,
  `run-gate3.sh` (copied from m101, `L=` updated, diff
  2 lines each).

## §7. Parent verification (parent only)

### 7.1 What the parent checked independently

- **Code reads.** `dispatch_hashchange` (runtime.rs:2681,
  real + stub at :3324) mirrors `dispatch_popstate`
  exactly: plain `Event` named `"hashchange"` (not
  cancelable, does not bubble), `oldURL` / `newURL`
  own-properties as `JsString`s, `dispatch_event_at_window`,
  then `drain_staging()`. Click site (lib.rs:1817): after
  `set_document_url`, fires only when
  `target.fragment != current.fragment`, old = pre-update
  `current_url`, new = `href`. Traversal site (lib.rs:4315):
  `fragment_changed` = same display form AND different
  fragments; fires with the old and new entry URLs;
  `popstate` unchanged above it.
- **Own live probe — the event fires (v2).**
  `m102-logs-v/parent-hashchange-verify.mjs` (CDP, debug
  binary, plain fixture, corrected for the drain lag — see
  §7.2): log empty after load; fragment click fires through
  BOTH `addEventListener` and `window.onhashchange` with
  `oldURL`/`newURL` = the full href forms (base → `#one`,
  `#one` → `#two`); same-fragment click fires nothing
  (after a real settle); removing the fragment (`#two` →
  plain) DOES fire; `pushState` to a different fragment
  fires nothing; event flags `["hashchange", false,
  false]`.
- **Traversal back() — proven by two diagnostics.** The
  v2 probe's back() check read NOTHING after a single
  600 ms settle; the parent did not accept that at face
  value and ran two polling diagnostics
  (`parent-hashchange-back-diag.mjs`,
  `parent-hashchange-back-v2seq.mjs`): in both, `back()`
  lands within 0.5 s and fires `hashchange` with the
  correct payloads (first diag: `#pushed` → `#two` with
  `popstate`; second, the v2 probe's exact sequence:
  `#pushed` → plain base with `popstate`). The v2
  "NOTHING" was a probe timing artifact — a single settle
  after a traversal is not enough on a loaded VM; the
  engine was right. Note the second diagnostic also shows
  the traversal is a real document (re)load: the fresh
  page script resets `window.__hc`, so the log after
  `back()` holds only the back() event itself.
- **Gate script re-run by the parent.** CDP
  `cdp-hashchange.mjs`: `ALL OK` (8 steps).
- **New engine tests re-run by the parent.** `cargo test
  -p veyra-engine-api --test hashchange`: 6/6.
- **Gates tallied from the builder's saved logs.** Battery:
  default 1451/0, realtext 1471/0, no-default 1451/0, stub
  52/0, true-nodefault 73/47, fuzz 2000/2000 (slowest
  11,013 µs), M11 ✓✓ — exactly M101 + 6 in each js phase.
  TND failure-set diff vs M101 verified by the parent
  (failure-name sets, 47 vs 47, diff EMPTY). Cross-check
  4498/47 verified by arithmetic (1451+1471+1451+52+73 =
  4498). Regressions 105/106 (only the known Wikipedia
  flake), raw 9/9, Gate 3 23/23, probes 11/11 both drivers.
  Drivers: all four differ from m101 by exactly 2 lines
  (the `L=` lines).
- **Wikipedia flake proof verified.** `wiki-proof.log`:
  `{"ok":true,"ms":13500,"bodyChars":146726}` — exit 0,
  bodyChars exactly the M100 proof value (146,726). The
  13,500 ms is above the M82–M100 proof band (4.6–11.1 s),
  as the eval says, on a VM loaded after a 28-minute
  battery + 10-minute regressions run; the discriminating
  evidence (exit 0 + exact bodyChars + margin inside the
  30 s timeout) holds. Flake, not a regression.

### 7.2 Adjudication of the deviations — and the parent's own two probe bugs

- **`history.length` model fix (test-only).** The first
  Gate 1 run failed on the script's absolute length
  assertions: a fresh CDP tab starts at length 2, a fresh
  BiDi tab at 1, an engine-level fresh tab at 1 — and
  `pushState` pushes (spec). The scripts now assert
  relative deltas. Accepted; the driver difference is a
  pre-existing finding recorded in §4, and any future gate
  script asserting absolute history lengths must account
  for it.
- **Scratch diagnostic hang (not M102 scope).** The
  builder's first diagnostic hung on `page.evaluate`
  against the never-navigated blank tab — the known
  carried limitation. Re-run from `goto`, as every gate
  script does. Noted, not chased.
- **Parent probe v1 — lag by one step (probe bug, not an
  engine bug).** The first parent probe read the log in
  the same evaluate as the click; a fragment click queues
  a `NavigateAction` and the drain (which applies the
  update and dispatches the event) runs AFTER the evaluate
  returns — so each reading showed the PREVIOUS step's
  events. The payloads were still exactly right; the probe
  was fixed (600 ms settle + dummy evaluate to pump the
  drain before each read) and re-run green. Lesson
  recorded in the probe file: fragment clicks are async
  through the drain; never read the log in the clicking
  evaluate.
- **Parent probe v2 — back() "NOTHING" (probe timing
  artifact, not an engine bug).** See §7.1: a single
  600 ms settle after a traversal is not enough on a loaded
  VM. Two polling diagnostics prove the engine fires
  correctly. Lesson: traversal checks need a poll, not a
  single settle.

### 7.3 Verdict: M102 DONE

`hashchange` is dispatched at the window on fragment-only
clicks and on fragment-changing traversals, with the
correct `oldURL`/`newURL` payloads through both
registration paths, and the four spec-negatives
(`pushState`, `replaceState`, same-fragment click, full
navigation) hold at both gate and engine level. The M100
§4 gap is closed; the remaining M100 deviations
(fragment-only clicks update in place instead of pushing,
`URL.href` without the fragment) stand untouched.
