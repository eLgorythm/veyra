# M174 — `location.hash` setter + `location.assign` / `replace` / `reload` — Evaluation

Chain item 18. Plan: `docs/M174_PLAN.md`.
Parent audit: 2026-12-07 ~23:50 WIB (repo + live HTML Standard text).
Builder logs: `~/workspace/m174-logs/`. Parent logs: `~/workspace/m174-logs-v/`.

## §1 Goal and scope

M174 closes chain item 18: the last missing `Location` surface.
`location.hash` has a getter only (read-only since M100); `assign`,
`replace` and `reload` do not exist at all on the `Location` object.
The fragment machinery already exists — `apply_fragment_only` (M104),
the drain arm, `history.replace_current`, and the engine reload path
(`reload_with_loader`, the CDP `Page.reload` path).

Deliberately OUT: the other `Location` setters (`protocol`, `host`,
`hostname`, `port`, `pathname`, `search`); `URL.prototype.hash`
setter; `location.ancestorOrigins`; fragment scrolling; the M125
byte-identical-reload deviation for `href` / `assign` (carried, not
changed — `reload()` is the explicit reload); cross-origin
`Location` access (`SecurityError` on `assign` step 2, not observable
in Veyra).

## §2 Live HTML Standard text (parent's read, 2026-12-07)

- §7.2.4 `hash` setter steps: copy the URL; `thisURLFragment` =
  copy's fragment or `""`; `input` = value with a single leading `#`
  removed; set copy's fragment to `""`; basic URL parse `input` with
  fragment state; **if copy's fragment is `thisURLFragment`, return**
  (step 8 — "necessary for compatibility with deployed content,
  which redundantly sets `location.hash` on scroll. It does not apply
  to other mechanisms of fragment navigation, such as the
  `location.href` setter or `location.assign()`"); then
  `Location`-object navigate. Empty string is NOT special-cased.
- `assign(url)`: document null → return; not same origin-domain →
  `SecurityError`; encoding-parse `url` (failure → `SyntaxError`);
  `Location`-object navigate.
- `replace()` "intentionally has no security check" (spec note).
- `reload()`: "Reloads the current page."
- `href` setter "intentionally has no security check."

## §3 Builder results

All numbers below are read from `~/workspace/m174-logs/`; the tally file
`builder-verification-tally.txt` agrees with the per-phase logs in every
case (one log-overwrite caveat is noted under Battery).

### Build

- Debug and release binaries built and verified: debug
  `5c948c7ed72a40a9c6a7c0661e754c57f4625f2660880cd1384c52931cb2be72`,
  release
  `0f6a0b7ad991b4a3167d5c953ccd83679a96fa9fb8d3adfb65e07a155f6cd745`
  (`shas.txt`); `verification-progress.txt` records both shas
  reproduced exactly on the verify rebuild.

### Gate (new binary)

- BiDi `puppeteer-location-hash-reload-bidi.mjs`: **15/15
  discriminating + 1/1 nondiscriminating = 16/16**, exit 0
  (`gate-m174-bidi-verify.log`).
- CDP `playwright-location-hash-reload.mjs`: **15/15 discriminating +
  1/1 nondiscriminating = 16/16**, exit 0
  (`gate-m174-cdp-verify.log`).
- The 16 checks: (1) hash set pushes; (2) `hashchange` fires with
  full-href oldURL/newURL; (3) same-fragment set is a no-op (spec
  step 8) — nondiscriminating; (4) `hash = ""` removes the fragment
  and fires `hashchange`; (5) `hash = "a b"` → `#a%20b`; (6) hash
  without leading `#` gains one; (7) hash set keeps `history.state`
  from an earlier `pushState`; (8) `assign("/page2")` navigates,
  history +1, new document; (9) `assign(location.href)`
  byte-identical is a no-op (no reload, no push); (10)
  `assign("http://")` throws `SyntaxError`, navigates nowhere; (11)
  `assign("javascript:...")` no navigation, no execution; (12)
  `replace("/page3")` navigates, length UNCHANGED, `back()` lands
  before the replaced entry; (13) `replace("#frag")` fragment-only:
  URL changes, length unchanged, `hashchange` fires; (14)
  `replace("javascript:...")` no navigation, no execution; (15)
  `reload()` re-runs the document (title restored, length unchanged,
  no `hashchange`); (16) `reload(true)` behaves like `reload()`
  (extra arg ignored).

### Negative control (M173 binary)

- BiDi and CDP both: **0/15 discriminating, check 3 passing on
  both** (`negctl-m174-bidi-verify.log`,
  `negctl-m174-cdp-verify.log`). The 15 discriminating failures are
  exactly checks 1, 2, 4–16, named in the logs. Check 3 passes on
  the old binary too — it is the only nondiscriminating check.

### Gates-prev (all green)

- M153 44/44; M163 13/13; M164 raw 12 steps; M164 2 steps; M165
  10/10; M166 14/14; M167 14/14; M168 17/17; M169 17/17; M170 28/28;
  M171 18/18; M172 18/18; M173 15/18 discriminating + 3/3
  nondiscriminating; M120 BiDi/CDP/raw green; cors-fetch 32/32.

### Battery (tally method: sum per-crate `test result:` lines)

- default **1931/0**; realtext **1951/0**; nodefault **1931/0**;
  stub **83/0** (exits 0).
- TND **104 passed / 47 expected failures**, exit 101; the failed
  set extracted with `grep "^test.* FAILED" | awk '{print $2}' |
  grep -v "^result:" | sort` is byte-identical to the canonical
  `~/workspace/m160-logs-v/tnd-expected-failures.txt`.
- Fuzz **2000/2000**, 0 panics, slowest 986 µs (#1710).
- M11 style + geometry hashes unchanged (both tests pass).
- Cross-check 1931 + 1951 + 1931 + 83 + 104 = **6000**.
- Battery was interrupted once: `battery-progress.txt` shows
  realtext starting 17:35:13, then the driver restarting from
  default at 17:51:00. The first default run exited 0 at 17:35:13,
  but its log was overwritten by the resumed default run
  (17:51–17:55) — the counts above are from the resumed runs. (The
  M173 battery-resume log-overwrite follow-up recurs; see §6.)

### Regressions / raw / Gate 3 / jscompat

- Regressions **242/242** (`regressions.out`).
- Raw **17/17** (`run-raw.out`).
- Gate 3 **23/23** (`run-gate3.out`).
- jscompat: BiDi **80/0/0**, CDP **80/0/0**, both-path **6/6**
  (`parent-jscompat-*.log`, `jscompat-driver.out`).

### Lib

- `veyra-js --lib` **359/359** (`lib-veyra-js.log`).
- Workspace `--lib` **LIB_SUM 1003, 0 failed**
  (`lib-workspace.log`, summed per the tally method); the m12 flake
  did not fire.
- Phase lib **failed on its first attempt** (18:48) on the driver's
  stale 996 expectation; the parent corrected the expectation to
  1003 (driver file mtime 18:51, between the failed attempt and the
  rerun) and the rerun passed 18:53–18:54. Dashboard issue id 103.

### Matrix / CDP

- Matrix **199 rows / 89 VERIFIED**, counted independently in both
  `docs/TEST_CAPABILITY_MATRIX.md` and
  `docs/TEST_CAPABILITY_STATE.json` (VERIFIED 89, IMPLEMENTED 90,
  NOT_IMPLEMENTED 15, BLOCKED 2, PARTIAL 3 — identical composition
  in both files). The M174 row is VERIFIED in both.
- CDP **92 methods / 16 domains**, 17 events
  (`parent-cdp-count.txt`: 109 strings − 17 events).

### Probes (regression phase)

- Modern BiDi **34/36**: failures `acid3` and
  `uitestingplayground`, both at `goto` with TLS "invalid peer
  certificate" errors (site-side certificate rejections).
- Modern CDP **33/36**: the same two TLS failures, plus
  `html5test` failing at the screenshot step (30 s timeout) — the
  known harness-side probe flake (dashboard issue id 99), which did
  not reproduce in M173 but reproduces here on CDP.
- Old probe **3/3**.

## §4 Design (builder)

### Fragment encoding

- `encode_fragment` (`crates/veyra-core/src/url.rs:363`, unit test
  `encode_fragment_m174` at `:652`): the WHATWG URL fragment
  percent-encode set — ASCII alphanumerics and `!$&'()*+,-./:;=?@_~%`
  pass through, everything else (space → `%20`, `#` → `%23`,
  non-ASCII bytes UTF-8-encoded then percent-encoded) is escaped.
  The hash setter parses its input in fragment state through this
  function rather than reusing the full URL parser, so `"a b"`
  becomes `"a%20b"` and an already-encoded `"a%20b"` stays
  `"a%20b"`.

### Bindings (`crates/veyra-js/src/bindings.rs`)

- `set_hash` (`:8330`): strips a single leading `#`; compares the
  encoded fragment against the current fragment and returns without
  queuing anything when equal (spec step 8 — setter-only bailout, no
  push, no `hashchange`); otherwise queues a `NavigateAction { url,
  replace: false }` for the drain. Empty string is NOT special-cased:
  it builds the fragment-less URL and navigates (removes the
  fragment, fires `hashchange`). The `hash` accessor is now
  get+set (`:8361`); the other seven `Location` accessors stay
  getter-only.
- `location_navigate` (`:8179`): resolves the input with
  `resolve_url_input` against the document URL; unparseable input
  throws `SyntaxError`; `javascript:` returns without queuing
  (no execution path exists); otherwise queues a `NavigateAction`
  carrying the `replace` flag.
- `assign` (`:8378`) is the `href` setter as a method (push);
  `replace` (`:8383`) navigates with `replace: true`;
  `reload` (`:8388`) takes no arguments (extra args ignored per
  WebIDL — `reload(true)` is `reload()`) and only queues a reload.

### The replace / reload mechanism

- `NavigateAction` gains a `replace: bool` field
  (`crates/veyra-js/src/runtime.rs:1075`); `ReloadAction` is a new
  unit struct (`:1086`), stored in `HostState.reload_actions`
  (`:1329`) alongside `navigate_actions`.
- **Queue-only discipline (unchanged from M57/M66/M67):** no binding
  navigates or reloads inline — `form::queue_navigate`
  (`form.rs:1084`) and `form::queue_reload` (`form.rs:1096`, "Never
  reload inline from a binding") only append to `HostState`; the
  engine drain acts. A reload rebuilds the runtime, so doing it
  mid-evaluation would re-enter the loader mid-script.
- Drain (`crates/veyra-engine-api/src/lib.rs`, `after_js_for`):
  navigations drain in call order right after form submissions;
  `apply_fragment_only(tab_id, url, replace)` (`:2463`) handles the
  fragment-only case — same fragment is a no-op (M104 rule), a
  changed fragment pushes a new entry carrying the previous
  `history.state`, and with `replace: true` it replaces the current
  entry in place (`history.replace_current`, length and index
  unchanged, the entry keeps its own state slot). A non-fragment
  replace goes through the new `navigate_with_body_replace`
  (`:5436`, `navigate_network_impl` with push disabled); a
  non-fragment push uses the existing `navigate_with_body`.
- Reloads drain right after the navigations and before the
  `document.write` rewrite (a reload rebuilds the runtime, like a
  rewrite, so the rewrite stays last): each queued `ReloadAction`
  calls `reload_with_loader` (`:6363`) — http(s) re-fetches via
  `navigate_network_no_push`; non-http(s) re-renders the current
  entry's stored html. No push, no `hashchange`, fragment preserved.
- Engine tests in `runtime.rs` (~`:8585–8700`) cover the hash push,
  the step-8 bailout, the empty-string case, fragment-state parsing,
  assign/replace queuing, the `SyntaxError`, the `javascript:`
  no-queue, and the reload queue (`take_reload_actions`).

### Gate scripts

- Two twins, 16 checks each:
  `crates/veyra-bidi/tests/client/puppeteer-location-hash-reload-bidi.mjs`
  and `crates/veyra-devtools/tests/client/playwright-location-hash-reload.mjs`.
  Loopback `http` fixture only (`/page`, `/page2`, `/page3`); every
  page logs `hashchange` to `localStorage['hash-log']` (the M57
  pattern — window globals do not survive a reload, localStorage
  does), so checks 2/3/4/13/15 can assert on the event across
  navigations and reloads. Every evaluate is total (try/catch into
  named check failures — M157 gate-totality).

## §5 Deviations (builder)

- **D1 — byte-identical `href` / `assign` is a no-op, not a reload:
  matches the plan.** The code does exactly this: a fragment-only
  navigation whose target fragment equals the current fragment
  returns from `apply_fragment_only` as a no-op (M104 rule), and a
  byte-identical full URL is the same case — the drain navigates
  nowhere. Gate check 9 pins it (`assign(location.href)`: no reload,
  no push). The step-8 bailout in `set_hash` is the same behavior
  reached by a different route (the setter returns before queuing).
  `reload()` is the explicit reload and is unaffected.
- **D2 — fragment scrolling not implemented: matches the plan.**
  Nothing in the code scrolls to the element matching the fragment;
  fragment navigation updates the URL, history and `hashchange`
  only. Same for anchor clicks (pre-existing). Ungated, follow-up.
- **D3 — `assign`'s `SecurityError` step not observable: matches
  the plan.** Veyra has no cross-origin `Location` objects;
  `location_navigate` performs no origin check, and no gate check
  can fire the step. Pinned non-gap, not a build item.
- **D4 — `reload()` on `about:blank` / non-http(s) falls back to
  re-rendering the current entry's html: code matches the plan, gate
  coverage does not.** `reload_with_loader` implements the fallback
  exactly as planned. But the plan's claim that the gate "pins
  `about:blank` reload as no-crash / URL-unchanged only" is not
  true of the gate as shipped: neither gate script mentions
  `about:blank` at all, and check 15 covers reload only on a served
  http page. The fallback is implemented but unpinned by any gate
  check (see §6).
- **D5 — load-time replace: matches the plan, unchanged.** Veyra
  still pushes for assignments made while the document is loading
  (M125 §5); `replace()` is the explicit replacement API and the
  gates run on loaded pages.
- **Gate correction 1 — check 3 made self-contained.** The first
  live probe showed check 3 failing on the old binary for the wrong
  reason: it asserted the fragment was `#section3` while checks 1–2
  had never moved the fragment there (order-dependence — the no-op
  behavior itself held, len/log unchanged). The check now navigates
  to `#section3` first, so it tests only the step-8 bailout. Final
  negctl: check 3 passes on the M173 binary, and it is the sole
  nondiscriminating check. Harness fix; the engine was not changed.
- **Gate correction 2 — check 10 input changed from the plan's
  `"http://bad url"` to `"http://"`** (both gate scripts, header
  comments). `"http://bad url"` does NOT throw on the new binary:
  Veyra's URL parser accepts a space in the host, so it parses and
  navigates — that is the M170 URL-parser space-in-host follow-up,
  confirmed again here, recorded as dashboard finding id 102.
  `'http://'` (missing host) is genuinely unparseable and throws
  `SyntaxError`, which is what check 10 now asserts.
- **Lib driver-expectation fix.** Phase lib failed on its first
  attempt (18:48) because the driver expected the stale workspace
  lib sum 996; the parent corrected it to 1003 (driver file mtime
  18:51, between the failed attempt and the rerun) and the rerun
  passed 18:53–18:54 (LIB_SUM 1003, 0 failed; m12 flake did not
  fire). Dashboard issue id 103. The phase-10 header comment in the
  driver still carries the stale M172 counts ("veyra-js 342/342,
  workspace --lib 985/0") — cosmetic only; the assertions are
  current (359 / 1003).
- **Path correction (brief, not code):** `encode_fragment` lives in
  `crates/veyra-core/src/url.rs:363`, not
  `crates/veyra-js/src/url.rs` (that file does not exist). The
  matrix row cites it as bare `url.rs`, which is accurate.

## §6 Follow-ups (builder)

Plan §6 items (all still open):

- The other `Location` setters (`protocol`, `host`, `hostname`,
  `port`, `pathname`, `search`).
- `URL.prototype.hash` setter.
- `location.ancestorOrigins`.
- Fragment scrolling (D2).
- Byte-identical reload for `href` / `assign` via a source tag on
  `NavigateAction` (D1).
- `document.write` Tier 2 (standing alternative, El's pick at each
  milestone choice).

New from M174:

- **URL parser accepts a space in the host** (M170 follow-up,
  confirmed again by the check-10 correction — finding id 102):
  `"http://bad url"` parses instead of throwing. The parser's
  host state needs the space rejected (or the deviation pinned
  explicitly if it is ever judged web-compatible).
- **Battery-resume log overwrite recurs** (M173 follow-up): the
  interrupted battery run's first default log was overwritten by
  the resumed run — preserve interrupted-run logs on resume instead
  of reusing the same filenames.
- **D4 gate gap:** add a gate check pinning `reload()` on
  `about:blank` as no-crash / URL-unchanged; the fallback exists in
  `reload_with_loader` but no gate exercises it.
- **html5test CDP screenshot flake** (dashboard issue id 99)
  reproduced on CDP in M174 (30 s screenshot timeout); it did not
  reproduce in M173. Still harness-side, not an engine failure.

## §7 Parent verdict

**Verdict: PASS.** M174 is DONE and verified by the parent's independent
run (`~/workspace/m174-logs-v/`). Every number below was extracted by the
parent from the parent logs, not copied from the builder's tally; where the
parent and builder numbers differ, the difference is named.

### Parent-measured numbers

- **Build:** touch-forced debug + release rebuilds reproduce the builder
  shas exactly — debug
  `5c948c7ed72a40a9c6a7c0661e754c57f4625f2660880cd1384c52931cb2be72`,
  release
  `0f6a0b7ad991b4a3167d5c953ccd83679a96fa9fb8d3adfb65e07a155f6cd745`.
- **Gate (new binary):** BiDi **15/15 discriminating + 1/1
  nondiscriminating = 16/16**, CDP the same, exit 0.
- **Negative control (M173 binary):** **0/15 discriminating + 1/1
  nondiscriminating** on both drivers — the 15 discriminating checks
  fail exactly as listed in the negctl logs; check 3 passes on both.
- **Gates-prev:** M153 44/44, M163 13/13, M164 raw 12 steps, M164 2
  steps, M165 10/10, M166 14/14, M167 14/14, M168 17/17, M169 17/17,
  M170 28/28, M171 18/18, M172 18/18, M173 15/18 + 3/3, M120
  BiDi/CDP/raw green, cors-fetch 32/32.
- **Battery:** default **1931/0**, realtext **1951/0**, nodefault
  **1931/0**, stub **83/0** (the stub sum is 81 + 2 across two test
  binaries — a naive first-line read says 81; the correct tally-method
  sum is 83). TND **104 passed / 47 expected failures**, exit 101,
  the failed set byte-identical to
  `~/workspace/m160-logs-v/tnd-expected-failures.txt` (the parent
  watchdog tick's "TND 99" was a mis-extraction; the parent-measured
  sum is 104, same as M173). Fuzz **2000/2000**, 0 panics, slowest
  993 µs (#1710 — builder: 986 µs, same iteration, timing noise).
  M11 style + geometry hash tests pass (hashes unchanged).
  Cross-check 1931 + 1951 + 1931 + 83 + 104 = **6000**.
- **Regressions 242/242, raw 17/17, Gate 3 23/23.**
- **jscompat:** BiDi **80/0/0**, CDP **80/0/0**, both-path **6/6**,
  0 deferred.
- **Lib:** `veyra-js --lib` **359/359**, workspace **LIB_SUM 1003/0**.
  Total lib 359 + 1003 = **1362/0**.
- **Matrix:** **199 rows / 89 VERIFIED**, counted independently by the
  parent in both `TEST_CAPABILITY_MATRIX.md` and
  `TEST_CAPABILITY_STATE.json` (VERIFIED 89, IMPLEMENTED 90,
  NOT_IMPLEMENTED 15, BLOCKED 2, PARTIAL 3). The M174 row is VERIFIED
  in both.
- **CDP:** **92 methods / 16 domains**, 17 events (109 strings − 17).
- **Probes (parent, from the regression-phase probe logs):** modern
  BiDi **34/36** (acid3 + uitestingplayground, site-side TLS
  certificate rejections at goto — rejection is correct behavior);
  modern CDP **33/36** (the same two TLS failures + html5test
  screenshot timeout, 30 s — the known harness-side flake, dashboard
  issue id 99, reproduced); old probe **2/3** — wikipedia goto
  timeout at the old probe's 10 s limit (known flake; the builder's
  old probe was 3/3, and wikipedia passes in both modern probes at
  the 30 s limit). Not a regression.

### Parent code-read (all read, not inferred)

- `bindings.rs` `location_navigate` (`:8179`): resolve → `SyntaxError`
  on unparseable input, `javascript:` returns without queuing,
  otherwise queue-only `NavigateAction { url, replace }`. Never
  navigates inline.
- `set_hash` (`:8330`): strips one leading `#`, step-8 bailout when
  the encoded fragment equals the current fragment (no queue, no push,
  no `hashchange`), empty string builds the fragment-less URL via
  `to_display()` (which excludes the fragment — verified in
  `url.rs:36`), otherwise `display#fragment`. Queues push-only.
- `assign` / `replace` / `reload` (`:8378–8391`): assign is the href
  setter as a method, replace passes `replace: true`, reload takes
  zero arguments and only calls `queue_reload`. Extra args ignored
  per WebIDL.
- `NavigateAction { url, replace }` (`runtime.rs:1075`),
  `ReloadAction` unit struct (`:1086`), `queue_navigate` /
  `queue_reload` (`form.rs:1084/1096`) — append-only, no inline work.
- Drain (`lib.rs` `after_js_for_in_realm`): navigations in call
  order after form submissions — `apply_fragment_only(tab, url,
  replace)` first, else `navigate_with_body_replace` (push disabled)
  or `navigate_with_body`; reloads next via `reload_with_loader`;
  the `document.write` rewrite last. Order is correct (a reload
  rebuilds the runtime, so it must precede the rewrite).
- `apply_fragment_only` (`:2463`, replace variant): display-form
  comparison excludes fragments (correct — `to_display` has no
  fragment); same fragment → no-op; changed fragment pushes carrying
  the previous `history.state` (via `sync_history_states`), or with
  `replace: true` replaces the current entry in place with
  `history.replace_current` (length/index unchanged, the entry keeps
  its own state slot, forward entries intact). `hashchange`
  dispatches with the pre-update URL as oldURL and the new href as
  newURL, both full href forms, only when the fragment changed.
- `navigate_with_body_replace` (`:5436`) calls
  `navigate_network_impl(input, push: false, ...)` — the `false` is
  the push flag. Confirmed by signature read.
- No `JsObject` / `JsValue` / `JsString` is captured in any native
  closure added here (closures capture only `state`) — the M169 rule
  holds.

### Adjudications

- **A1 — `encode_fragment` over-encodes (new parent finding,
  minor, follow-up, not a blocker).** §4 describes the implemented
  set as "the WHATWG URL fragment percent-encode set" — it is not.
  The URL Standard's fragment percent-encode set is the C0 control
  set plus space, `"`, `<`, `>`, `` ` `` (confirmed against the live
  spec text: the query set is the fragment set *plus* `#`). Veyra's
  keep-set (alphanumerics + `!$&'()*+,-./:;=?@_~%`) additionally
  encodes `#` → `%23`, `\` → `%5C`, `^`, `{`, `|`, `}`, `[`, `]`,
  which the spec keeps literal in a fragment. Observable: `location
  .hash = "a#b"` yields `#a%23b` in Veyra vs `#a#b` in a spec
  browser. The gate only pins space → `%20`, so this edge is
  unpinned. Over-encoding is conservative (never an invalid URL),
  the tested behavior is correct, and the fix is a one-line keep-set
  widening — follow-up for a later item, not a verdict blocker.
- **A2 — D4 plan claim is false (filler found, parent confirms).**
  The plan's §5 D4 says the gate "pins `about:blank` reload as
  no-crash / URL-unchanged only". Neither gate script mentions
  `about:blank`; check 15 covers reload only on a served http page.
  The fallback in `reload_with_loader` is implemented as planned,
  but it is unpinned. Follow-up: add the `about:blank` reload check
  to the gate.
- **A3 — Parent old probe 2/3 is the known wikipedia flake, not a
  regression.** The old probe's 10 s goto timeout on wikipedia is a
  documented flake; the builder's old probe was 3/3 and both modern
  probes pass wikipedia at the 30 s limit.
- **A4 — Battery-resume log overwrite recurs in the parent run.**
  The parent battery restarted (19:27:46 → 19:38:58 after a VM
  restart killed the live-session driver) and the resumed default run
  overwrote the first default run's log — the M173 follow-up recurs
  in both runs of M174. Preserve interrupted-run logs on resume.
- **A5 — Lib driver-expectation fix verified correct.** The +7
  (996 → 1003) is exactly the 7 new `veyra-js` runtime tests
  (352 → 359). The other 6 new tests (5 `fragment_push` + 1
  `encode_fragment`) are integration tests counted in the battery
  (+13: 1918 → 1931), not in `--lib`. The phase-10 header comment
  still carries stale M172 counts ("342/342, 985/0") — cosmetic.
- **A6 — Matrix md/JSON feature names differ cosmetically for 5 rows**
  (M168–M171, M173: backticks/formatting, e.g. md
  `` `Request` / `Response` `` vs JSON `Request/Response`). Statuses
  agree for all 199 features; only a naive name-based comparison
  breaks. Follow-up for the matrix tooling, not a data error.
- **D1–D5:** D1 (byte-identical no-op, pinned by check 9), D2
  (no fragment scrolling), D3 (`SecurityError` unobservable), D5
  (load-time replace unchanged) all match the plan. D4's *behavior*
  matches; only its gate-coverage claim fails (A2).
- **Gate corrections:** check 3 made self-contained (order-dependence
  in the first probe) and check 10 input changed from the plan's
  `"http://bad url"` to `"http://"` are harness fixes; the engine
  was not changed for either. Check 10 re-confirms the M170
  URL-parser space-in-host follow-up (finding id 102): Veyra's parser
  accepts a space in the host, so `"http://bad url"` parses instead
  of throwing.

### Follow-ups carried (in priority order)

1. `encode_fragment` keep-set: widen to the WHATWG fragment
   percent-encode set (A1).
2. D4 gate check: pin `reload()` on `about:blank` (A2).
3. Battery-resume log overwrite: preserve interrupted-run logs (A4).
4. URL parser space-in-host (M170, finding id 102).
5. Fragment scrolling (D2).
6. Other `Location` setters, `URL.prototype.hash` setter,
   `location.ancestorOrigins`, byte-identical reload via a source tag
   on `NavigateAction` (D1).
7. `document.write` Tier 2 (standing alternative, El's pick at each
   milestone choice).

### Verdict rationale

The gate discriminates (15/15 on the new binary, 0/15 on M173),
every battery/regression/jscompat/lib/matrix/CDP number matches the
M173 baseline plus exactly the 13 new tests, the TND set is identical,
the shas reproduce exactly, and the code-read confirms the
queue-only discipline, the replace-in-place mechanism, the state
carry, and the `hashchange` contract. The two genuine findings (A1
over-encoding, A2 unpinned D4) are narrow, unpinned edges — neither
touches a gated behavior. **M174 PASSES.**
