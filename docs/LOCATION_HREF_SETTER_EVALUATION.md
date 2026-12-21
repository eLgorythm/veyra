# M125 — `location.href` setter navigates (2026-11-22)

## §0. Summary

Testing #3 (JS compat, Finding F4) proved `location.href = <url>` was a
silent no-op: the `href` accessor in `build_location` was getter-only.
The fix adds the setter in `crates/veyra-js/src/bindings.rs`
(`set_href`, :5112): resolve the assigned value against the document
URL (`resolve_url_input`, :4410), throw `SyntaxError` on an
unparseable value (live HTML Standard §7.2.4 step 3), no-op
`javascript:` (the engine has no `javascript:` execution path),
otherwise queue a `NavigateAction` (`queue_navigate`, now
`pub(crate)`, `form.rs:779`) for the existing engine drain
(`Engine::after_js_for`), which fragment-pushes via
`apply_fragment_only` (M104) or navigates. No new drain, no new
history code, no engine change beyond the binding. Two new permanent
driver gates (BiDi + CDP), 8/8 each; negative control 2/8 each.

Two corrections/deviations from the plan, both recorded in §2:

1. **Plan correction (spec overturns the plan):** invalid-URL
   assignment THROWS `SyntaxError`, it does not no-op (plan §2.1
   step 2 / §4.1 check 6 said no-op). Live standard §7.2.4 `href`
   setter step 3: "If *url* is failure, throw a `SyntaxError`
   `DOMException`." Gate check 6 asserts the throw (M119 precedent:
   the live standard overturns the plan's pin).
2. **Recorded Chrome deviation:** a byte-identical URL assignment
   is a NO-OP in Veyra (Chrome reloads). Proven from
   `apply_fragment_only`: display forms equal + fragment equal →
   returns `true`, the drain skips `navigate_with_body`. The drain
   cannot distinguish "setter assigned the same URL" from "anchor
   clicked the same fragment", and M104 already decided
   same-fragment = no-op. Gate check 5 pins the observed no-op.

## §1. Problem + evidence (from the plan; audit + testing-side parent)

- Finding F4 (`docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md`, §I/F):
  BiDi and CDP both `68 passed / 4 failed / 8 deferred` with F4
  failing identically. Repro (`jscompat-bidi.mjs:340-343`): after
  `location.href = <basic-script.html URL>`, `page.url()` never
  changes — the assignment is silently ignored.
- Audit (parent, plan §2): all 9 Location accessors getter-only
  (`build_location`, `bindings.rs:5018`; `href` accessor :5107 with
  setter `None`). The comment above them read: "assigning a
  Location property is a navigation and belongs to M8/shell work".
  No Location methods exist (no `assign`/`replace`/`reload`).
- The navigation mechanism already existed: `queue_navigate`
  (`form.rs:779`) + `NavigateAction` (`runtime.rs:891`) +
  `take_navigate_actions` (`runtime.rs:1593`), drained by
  `Engine::after_js_for` (engine-api `lib.rs:2167`).

## §2. Design (as built)

All in `crates/veyra-js/src/bindings.rs` (plus one visibility
change in `form.rs`). The setter:

1. `arg_string(args, 0, ctx)?` — the assigned value, coerced to
   string (Web IDL `USVString`).
2. `resolve_url_input(&raw, None, state)` — resolves against
   `document_url` (`bindings.rs:4410`; `VeyraUrl::resolve`,
   `veyra-core/src/url.rs:93`). `None` → throw `SyntaxError`
   (`throw_named`, :524 — the established DOMException-named-throw
   pattern, also used for an invalid qualified name at :3776).
3. `url.scheme == "javascript"` → return `undefined`, queue
   nothing (scheme is lowercased at parse, `url.rs:220`, so all
   cases are caught).
4. Otherwise `crate::form::queue_navigate(state, NavigateAction
   { url: url.to_href() })` and return `undefined`. Never navigate
   inline from a binding — the engine is mid-evaluation.

### §2.1 Spec citations (verified from the live standards, 2026-11-22)

- **`Location.href` setter** — HTML Standard §7.2.4 ("The
  `Location` interface"), verified 2026-11-22 from
  https://whatpr.org/html/6284/nav-history-apis.html (a snapshot
  of https://html.spec.whatwg.org/multipage/nav-history-apis.html).
  The `href` setter steps: (1) if this's relevant `Document` is
  null, return; (2) let *url* be the result of encoding-parsing a
  URL given the value, relative to the entry settings object; (3)
  **if *url* is failure, throw a `SyntaxError` `DOMException`**;
  (4) `Location`-object navigate this to *url*. "The `href`
  setter intentionally has no security check."
- **`assign()`** — same section: identical shape (parse;
  `SyntaxError` on failure; `Location`-object navigate). So the
  href setter ≡ `assign()` (push, not replace) — confirmed.
  `replace()` is the one that does not save the current page in
  session history.
- **`hash` setter step 8** (same section): the same-fragment
  bailout ("If *copyURL*'s fragment is *thisURLFragment*, then
  return") carries the note: "This bailout … does not apply to
  other mechanisms of fragment navigation, such as the
  `location.href` setter or `location.assign()`." — i.e. the spec
  gives the href setter NO same-fragment bailout, which
  corroborates the Veyra deviation in §2.2 (Chrome reloads;
  Veyra no-ops via `apply_fragment_only`).
- **Fragment navigation** — HTML Standard §7.4.2.3.3
  ("Fragment navigations", per the §7.4 TOC). **Hashchange
  firing** — §7.4.6.2 step 7.5 (update document for history step
  application): if the old URL fragment ≠ the entry URL fragment,
  queue a task to fire `hashchange` with `oldURL`/`newURL`.
- **`javascript:` special case** — §7.4.2.3.2 ("The `javascript:`
  URL special case", per the §7.4 TOC): per spec the script
  executes. Veyra no-ops (plan requirement, recorded deviation —
  the engine has no `javascript:` path at all).
- **`Location`-object navigate, load-time replace** — the older
  snapshot (whatpr.org/html/8338/history.html, §7.10.5) states:
  if the relevant Document is not yet completely loaded AND the
  incumbent global object does not have transient activation,
  `historyHandling` is set to `"replace"`. **Not re-verified
  against the current restructured text** (the §7.2.4 page
  references the same algorithm but its definition text was not
  re-read in this milestone). Recorded as a known deviation
  either way: Veyra always pushes; assignments made while the
  document is still loading (e.g. an inline script during parse)
  push instead of replacing. The gates run on loaded pages, where
  push is correct.

### §2.2 `apply_fragment_only` branch table (read in full, engine-api `lib.rs:2195-2262`)

| Target vs current | Return | Drain consequence |
|---|---|---|
| `target.to_display() != current.to_display()` | `false` | Caller navigates via `navigate_with_body(url, "GET", None)` — full navigation, refetch |
| Display forms equal, `target.fragment == current.fragment` | `true` | No push, no hashchange, no refetch — the drain skips `navigate_with_body` |
| Display forms equal, fragment differs | `true` | Pushes `HistoryEntry { url: href, title, html }`, `sync_history_states`, carries previous `history.state` into the new slot, `set_document_url(href)`, `set_history_length`, `dispatch_hashchange(current_url, href)` (M102) |

- **Byte-identical URL → no-op** (row 2: display forms equal AND
  fragment equal → `true`). Chrome reloads on
  `location.href = location.href`; Veyra does not — recorded
  Chrome deviation (§0.2). The drain cannot distinguish "setter
  assigned the same URL" from "anchor clicked the same fragment",
  and M104 already decided same-fragment = no-op. A source tag on
  `NavigateAction` (setter vs anchor) would be needed to make the
  setter reload while anchors stay no-op — follow-up, NOT this
  milestone. Gate check 5 pins the observed no-op.
- **Empty string → no-op**: `VeyraUrl::resolve` (`url.rs:93`):
  empty string → `Ok(self.clone())` (the base URL itself,
  fragment included) → byte-identical → row 2 → no-op. Matches
  the plan's expectation; gate check 7 pins it empirically.

### §2.3 Plan correction — invalid URL throws (M119 precedent)

The plan's §2.1 step 2 ("Unresolvable → no-op") and §4.1 check 6
("invalid-URL no-op") are OVERTURNED by the live standard
(§2.1: href setter step 3 throws `SyntaxError`; the older
snapshot said `TypeError`, the current standard says
`SyntaxError`). Implemented the throw, not the no-op. Gate check
6 asserts: `err.name === "SyntaxError"`, `location.href`
unchanged, `history.length` unchanged. The testing-side F4 check
(`jscompat-bidi.mjs:340-343`) only asserts that a *valid*
same-origin assignment navigates, so the throw cannot break the
cross-check. Note on the throw shape: `throw_named` produces a
named `Error` via `from_opaque` — `.name` reads `"SyntaxError"`
and it is catchable as such. `instanceof DOMException` is false
because Veyra has no `DOMException` constructor (a named
follow-up, pre-existing); the same limitation applies to the
existing `throw_named` usages.

### §2.4 Sandbox-realm answer (plan §2.5 — proven, not assumed)

**A sandbox realm's `location.href` assignment navigates the tab**
(the tab-scoped reading). Code evidence:

- `BoaRuntime::new_sandbox(shared)` (`runtime.rs:1938-1940`)
  takes the SAME `Rc<RefCell<SharedDocState>>` and builds a fresh
  per-realm `HostState` pointing at it.
- `install_globals` builds a `location` object per runtime
  (`bindings.rs:8042`), so each realm has its own `location`
  object — but all of them close over a `HostState` whose
  `.shared` is the same `SharedDocState`.
- `queue_navigate` pushes onto the SHARED queue
  (`form.rs:779-786`; `navigate_actions` at `runtime.rs:1086`;
  `take_navigate_actions` drains the same shared vec,
  `runtime.rs:1593-1594`).
- The M111 invariant in `after_js_for_in_realm`
  (engine-api `lib.rs:1979-1990`) states it explicitly: "every
  deferred action drained here (history / submit / navigate /
  mutation / canvas / scroll) lives in `SharedDocState` — the
  SAME fields no matter which runtime of the tab runs the drain —
  so draining from the running realm is equivalent to draining
  from the main one, and each JS entry point drains exactly once,
  from the realm that ran."

So a sandbox-queued `NavigateAction` is taken by the next drain,
from whichever realm ran. Gate main-realm only, as planned; no
sandbox divergence was found, so there is nothing to gate there.

### §2.5 Non-goals (kept)

- `location.assign` / `replace` / `reload` methods (absent
  entirely — follow-up, NOT M125).
- Other Location setters (`hash` setter is the natural next
  question, NOT bundled — the other eight accessors stay
  getter-only).
- Load-time replace handling (§2.1) and `javascript:` execution
  (§2.1).
- Any of the other findings (M126–M130).

## §3. Implementation

- `crates/veyra-js/src/bindings.rs`:
  - Import `NavigateAction` from `crate::runtime` (:96, added
    to the existing `use crate::runtime::{...}` block).
  - `set_href` native fn (:5112-5139) in `build_location`
    (:5018), per §2 steps 1–4.
  - Accessor wired: `init.accessor(js_string!("href"),
    Some(get_href), Some(set_href), attrs)` (:5142).
  - The stale comment above the accessors updated: it now says
    the OTHER eight accessors stay getter-only, and notes `href`
    gained its setter in M125 (:5139-5141).
- `crates/veyra-js/src/form.rs:779`: `queue_navigate` is now
  `pub(crate)` (was private to `form.rs`); body unchanged.
- No other source file changed. No drain, history, or engine
  change.
- **Engine test: none — driver gates are the proof, recorded
  explicitly.** The plan §3.3 condition ("only if a trivial seam
  exists") was not settled before the battery started: the
  candidate seam is the runtime-test pattern in `runtime.rs`
  (`form_runtime()` + `eval_str` + `take_navigate_actions()`,
  as used by `anchor_click_fragment_only_queues_for_drain`,
  :6256) — evaluating `location.href = '...'` and asserting the
  queued action. That seam was NOT verified in this milestone,
  and adding a test would have required editing sources after
  the battery started (forbidden). The setter's observable —
  the queued navigation and its drain outcome — is pinned
  end-to-end by the two driver gates (8 checks each, negative
  control included). If the parent wants the unit-level pin, the
  seam above is where it goes; it is a one-test follow-up, not a
  gap in the gate coverage.

## §4. Gates

### §4.1 Gate 1 — `location.href` setter, permanent regressions (driver)

- `crates/veyra-bidi/tests/client/puppeteer-location-href-bidi.mjs`
  (BiDi, `puppeteer-*.mjs` glob) and
  `crates/veyra-devtools/tests/client/playwright-location-href.mjs`
  (CDP, `playwright-*.mjs` glob). Local loopback fixture only
  (Node `http` server serving `/` Page A, `/page2` Page B, `/frag`
  Frag Page; no live network). Both scripts assert the plan §4.1
  checks 1–8 (with check 6 corrected per §2.3 and check 5
  encoding the observed no-op per §2.2):
  1. absolute navigate (`location.href` new URL, `history.length`
     +1, new title, new marker),
  2. relative resolves against the document URL,
  3. fragment-only pushes history WITHOUT refetching (same
     content, length +1, new `location.hash`, `hashchange` fires
     once with correct `oldURL`/`newURL`, `window.__probe`
     survives),
  4. same-fragment pushes nothing, fires nothing,
  5. byte-identical URL (no fragment) → no-op (pinned deviation),
  6. invalid URL (`'http://'` — `MissingHost` in `parse_url`,
     `url.rs`) → throws `SyntaxError`, no navigation,
  7. empty string → no-op (resolves to the document URL itself),
  8. `javascript:` → no-op (no navigation, no throw, no script
     execution — `window.__probe2` stays `1`).
  History assertions use RELATIVE deltas only (fresh-tab
  `history.length` differs by driver — M102 §4).
- Fixed tree: BiDi **8/8 PASS, exit 0**; CDP **8/8 PASS, exit 0**.
  Logs: `gate-bidi-fixed.log`, `gate-cdp-fixed.log`.
- Negative control (unmodified tree — the `set_href` block
  reverted, accessor back to `None`, debug rebuilt, scripts run,
  fix restored from backup, diff verified identical, debug +
  release rebuilt): both scripts **exit 1, 2/8 pass**. The 6
  failures are exactly the navigation/throw checks (1–6: the
  F4 repro, verbatim — `page.url()` stays on Page A, `hash`
  stays `""`, `err` is `null`). The 2 passes are the trivial
  no-ops (empty-string, `javascript:`) which pass on the
  unmodified tree because assignment was a no-op there. Logs:
  `gate-bidi-negative.log`, `gate-cdp-negative.log`.
- Restore re-run (after the fix was restored and both binaries
  rebuilt): BiDi **8/8 PASS, exit 0**; CDP **8/8 PASS, exit 0**.
  Logs: `gate-bidi-restore.log`, `gate-cdp-restore.log`.

### §4.2 Gate 2 — full verification suite (builder's own runs)

- Builds: debug exit 0, release exit 0; warnings = exactly the
  3 pre-existing (`bindings.rs:893/914`, `observer.rs:215`) —
  zero new.
- Battery: **1569/1589/1569/52, TND 73/47, fuzz 2000/2000, M11 ✓✓,
  cross-check 4852/47** — exactly M124, as predicted (no engine
  test added, so no delta). All five phases clean as-run (0
  failures anywhere; TND exit 101 is the expected baseline).
  Fuzz slowest 15,746 µs (#0), 0 panics. One VM restart killed
  the first battery run mid-realtext (22 min in); the run was
  re-started from scratch per the standing rule — its completed
  default phase had already tallied 1569/0, exactly matching the
  fresh run. Fresh run 17:14:44–17:42:03 UTC, exit 0.
- Regressions: **142/143 as-run → 143/143 effective**. Only
  `playwright-wikipedia.mjs` failed (DEBUG binary, 10 s timeout:
  `page.goto: Timeout 10000ms exceeded`); proof = copy inside
  client dir with `10_000`→`30_000` + release binary via
  `VEYRA_BIN`, diff-verified (5 changed lines: comment + const +
  3 timeouts), run once: **exit 0, goto 5,660 ms, bodyChars
  146,788** = the M124 baseline — Wikipedia goto tonight is
  volatile around the 10 s debug timeout (5.7 s in the proof,
  14,001 ms in the CDP probe's Wikipedia leg, >10 s in the two
  failed debug runs), external slowness, not an engine change.
  Both new M125 gates 8/8 inside regressions. Log:
  `wiki-flake-proof.log`.
- Raw: **14/14**. Gate 3: **23/23**.
- Modern probes: **11/11 both** (BiDi and CDP;
  `firstFailure: null` ×11 each). CDP probe's Wikipedia leg:
  goto 14,001 ms, innerText 109,512 = baseline.
- Old probe: **2/3 as-run** (example 706 ms, HN 1,177 ms pass;
  Wikipedia leg goto timeout, same external slowness as above)
  → effective **3/3** on the release+30 s proof above.
- JS-compat cross-check (parent, not a gate): expected 70 passed /
  2 failed / 8 deferred after M125 (F4 passes; remaining fails
  exactly F1 → M128, F2 → M126).

## §5. Risks (as built)

- **Byte-identical reload deviation** (§2.2): Chrome reloads,
  Veyra no-ops. Pinned by gate check 5 and recorded here; a
  source tag on `NavigateAction` is the follow-up if the setter
  ever needs to reload while anchor clicks stay no-op.
- **Load-time replace** (§2.1): Veyra always pushes. Only
  observable for assignments made while the document is still
  loading; gates run on loaded pages.
- **`javascript:` no-op vs spec execution** (§2.1): the engine
  has no `javascript:` path at all; the no-op is the safe side.
- **Other non-fetch schemes** (`mailto:`, `tel:`, `data:`) are
  NOT special-cased — only `javascript:` is. They flow to the
  drain like any URL; what `navigate_with_body` does with them
  was NOT probed in this milestone (anchor clicks filter
  `mailto:` at the handler; the setter does not). One line of
  follow-up, not a gate.
- **Throw shape** (§2.3): `.name === "SyntaxError"` is asserted;
  `instanceof DOMException` is unassertable until Veyra has a
  `DOMException` constructor (pre-existing follow-up).

## §6. Wrap-up numbers

Next free: ENGINE_DECISIONS **§132**, ARCHITECTURE **§3.128**.
Eval doc: `docs/LOCATION_HREF_SETTER_EVALUATION.md` (§§0–6 builder,
§7 parent, §8 logs). Builder logs `~/workspace/m125-logs/`;
parent logs `~/workspace/m125-logs-v/`. Suite: regressions
141 → **143** (the two new gate scripts).

## §7. Parent verification (2026-11-23, own runs — verdict: DONE and verified)

### §7.1 Code reads

- `set_href` at `bindings.rs:5112`: `arg_string` coercion,
  `resolve_url_input(&raw, None, state)`, `None` → `throw_named`
  `SyntaxError`, `scheme == "javascript"` → return `undefined`
  (no queue), else `queue_navigate(state, NavigateAction { url:
  url.to_href() })`. Accessor wired `Some(set_href)` at :5142;
  the other eight accessors stay getter-only with the updated
  comment.
- `queue_navigate` (`form.rs:779`) is now `pub(crate)`; body
  unchanged (single push onto the shared `navigate_actions`
  queue). No drain, history, or engine change — confirmed by
  reading the drain (`after_js_for`, engine-api `lib.rs:2167`)
  and `apply_fragment_only` (:2195-2262): the branch table in
  eval §2.2 matches the code exactly (display-form compare,
  fragment-equal → `true` no-op, fragment-differ → push +
  `dispatch_hashchange`).
- The sandbox answer (§2.4) is proven, not asserted: sandbox
  runtimes share `SharedDocState` (`runtime.rs:1938-1940`) and
  the M111 invariant (`lib.rs:1979-1990`) states deferred
  actions live in the shared state no matter which realm drains
  them — a sandbox `location.href` assignment navigates the tab.

### §7.2 Spec adjudication (parent, live standard)

- **Plan correction ACCEPTED.** The plan's §2.1 step 2
  ("unresolvable → no-op") is OVERTURNED. Parent verified from
  the live HTML Standard §7.2.4 ("The `Location` interface",
  https://html.spec.whatwg.org/multipage/nav-history-apis.html,
  read 2026-11-23 01:13 WIB): the `href` setter steps are (1)
  relevant Document null → return, (2) encoding-parse the
  value, (3) **"If *url* is failure, then throw a
  `SyntaxError` `DOMException`"**, (4) `Location`-object
  navigate to *url*. The builder's throw is spec-correct; the
  plan was wrong (M119 precedent: the standard wins).
- **Byte-identical deviation ACCEPTED and pinned.** The same
  section's `hash` setter step 8 note states the same-fragment
  bailout "does not apply to other mechanisms of fragment
  navigation, such as the `location.href` setter or
  `location.assign()`" — so per spec + Chrome,
  `location.href = location.href` reloads. Veyra no-ops
  because `apply_fragment_only` cannot distinguish a setter
  assignment from an anchor click, and M104 already decided
  same-fragment = no-op. Gate check 5 pins the observed
  no-op; the follow-up is a source tag on `NavigateAction`
  (setter vs anchor). This is a recorded Chrome deviation, not
  a silent one.
- **Load-time replace** (§2.1/§5): recorded from an older
  snapshot and explicitly NOT re-verified against the current
  restructured text — the builder said so in the eval doc;
  Veyra always pushes. Only observable for assignments made
  while the document is still loading; gates run on loaded
  pages.

### §7.3 Builds, gates

- `cargo build --offline` (debug) and `--release`: both exit 0;
  warnings = exactly the 3 pre-existing (`bindings.rs:893/914`,
  `observer.rs:215`).
- Gate own runs: BiDi **8/8 PASS exit 0**, CDP **8/8 PASS exit 0**
  (logs `gate-bidi.log`, `gate-cdp.log`).

### §7.4 Battery

Parent run (01:14:42–01:32:43 WIB, exit 0): default **1569/0**,
realtext **1589/0**, nodefault **1569/0**, stub **52/0** — all
clean as-run (zero failures anywhere); TND **73/47**, fuzz
**2000/2000, 0 panics** (slowest 17,835 µs #0), M11 **✓✓**
(style 1/1, geometry 1/1), cross-check **4852/47** — exactly
M124, as predicted (no engine test added, so no delta).

### §7.5 Regressions, raw, Gate 3, probes

- Regressions **142/143 as-run → 143/143 effective**; the only
  failure is `playwright-wikipedia.mjs` (DEBUG binary, 10 s
  timeout). Parent's own proof (copy inside the client dir,
  `10_000`→`30_000`, release binary via `VEYRA_BIN`, copy deleted
  after): **exit 0, goto 4,038 ms, bodyChars 146,788** = baseline
  — Wikipedia's goto tonight is volatile around the 10 s debug
  timeout (4.0 s in the proof, 14,001 ms in the builder's CDP
  probe leg), external slowness, again. Both new M125 gates 8/8
  inside the regressions run.
- Raw **14/14**, Gate 3 **23/23**.
- Modern probes **11/11 both** (`firstFailure: null` ×11 each).
- Old probe **3/3 as-run**. (A VM restart killed the first
  probe run mid-CDP-probe — BiDi had already finished 11/11;
  per the standing rule the whole probe command was re-run
  from scratch, and the re-run is the tally above.)
- JS-compat cross-check (parent, not a gate): BiDi **70 passed /
  2 failed / 8 deferred**, CDP identical **70/2/8** — up from
  69/3/8. F4 (location.href setter) now passes on both paths;
  the two remaining failures are exactly F1 (window.onerror →
  M128) and F2 (click-to-focus → M126), the next two milestones
  in the chain. The 8 DEFERRED items are unchanged
  (outerHTML/XMLSerializer among them → M129).

### §7.6 What this closes

Finding F4 of Testing #3 is closed: `location.href = <url>`
navigates (push, not replace — `assign()`-equivalent), with
fragment-only assignments pushing a history entry without
refetching and firing `hashchange`, invalid URLs throwing
`SyntaxError`, and `javascript:` assignments safely no-oping.
Deviations from the plan: the SyntaxError throw (spec-backed,
§7.2), the byte-identical no-op (pinned Chrome deviation,
§7.2), no engine test (driver gates are the proof, recorded
in §3). No other deviation.

### §7.7 Parent logs (`~/workspace/m125-logs-v/`)

`build-debug.log`, `build-release.log`, `gate-bidi.log`,
`gate-cdp.log`, `run-battery.sh`, `run-regressions.sh`,
`run-raw.sh`, `run-gate3.sh` (copied from `m124-logs-v`,
diff = only the `L=` line in each), `battery-*.log`,
`battery-progress.txt`, `fuzz.log`, `regressions-out.log`,
`wiki-flake-proof.log`, `raw-out.log`, `gate3-out.log`,
`probe-bidi.log`, `probe-cdp.log`, `probe-old.log`,
`jscompat-bidi.log`, `jscompat-cdp.log`.

## §8. Logs
(Parent — to be written.)

## §8. Logs

Builder logs in `~/workspace/m125-logs/`:

- `gate-bidi-fixed.log` — BiDi gate on the fixed tree: 8/8 PASS,
  exit 0. `gate-cdp-fixed.log` — CDP gate: 8/8 PASS, exit 0.
- `gate-bidi-negative.log`, `gate-cdp-negative.log` — both gates
  on the reverted tree: exit 1, 2/8 pass each.
- `gate-bidi-restore.log`, `gate-cdp-restore.log` — both gates
  after the fix was restored: 8/8 PASS, exit 0 each.
- `bindings.rs.fixed.bak`, `form.rs.fixed.bak` — the fixed
  sources, backed up before the negative-control revert.
- `run-battery.sh`, `run-regressions.sh`, `run-raw.sh`,
  `run-gate3.sh` (copied from `m124-logs-v`, diff = only the
  `L=` line in each).
- `battery-progress.txt` (contains BOTH the VM-killed first run
  and the fresh re-run), `battery-default.log` (1569/0),
  `battery-realtext.log` (1589/0), `battery-nodefault.log`
  (1569/0), `battery-stub.log` (52/0),
  `battery-true-nodefault.log` (73/47), `fuzz.log`
  (2000/2000, slowest 15,746 µs #0), `battery-m11-style.log`,
  `battery-m11-geometry.log` (M11 ✓✓), `battery-out.log`.
- `regressions-out.log` — 142/143 as-run, 143/143 effective
  (Wikipedia flake, proof in `wiki-flake-proof.log`).
- `reg-playwright-location-href.mjs.log` — CDP gate 8/8 inside
  regressions. `reg-bidi-puppeteer-location-href-bidi.mjs.log` —
  BiDi gate 8/8 inside regressions.
- `wiki-flake-proof.log` — release + 30 s proof: exit 0, goto
  5,660 ms, bodyChars 146,788.
- `raw-out.log` — 14/14. `gate3-out.log` — 23/23.
- `probe-bidi.log` — 11/11. `probe-cdp.log` — 11/11.
- `probe-old.log` — 2/3 as-run (example 706 ms, HN 1,177 ms;
  Wikipedia leg goto timeout), effective 3/3 on the proof above.

Commands (all with `export PATH="$HOME/.cargo/bin:$PATH"`
and `cd ~/workspace/veyra` in the same invocation; suites
run sequentially, `--no-fail-fast` where the drivers use it):

- `cargo build --offline` (debug, negative + final),
  `cargo build --offline --release`.
- `node puppeteer-location-href-bidi.mjs` (from
  `crates/veyra-bidi/tests/client/`; negative control +
  fixed run + restore re-run), `node
  playwright-location-href.mjs` (from
  `crates/veyra-devtools/tests/client/`; negative control +
  fixed run + restore re-run).
- `bash ~/workspace/m125-logs/run-battery.sh` (twice: first run
  killed by a VM restart mid-realtext, re-run from scratch),
  `run-regressions.sh`, `run-raw.sh`, `run-gate3.sh`.
- `node puppeteer-modern-probe-bidi.mjs`,
  `node playwright-modern-probe.mjs`,
  `node playwright-probe.mjs`.
