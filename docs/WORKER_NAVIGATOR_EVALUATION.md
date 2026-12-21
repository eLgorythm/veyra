# M172 — Worker `navigator` (+ `Headers` in workers) — Evaluation

Chain item 16. Plan: `docs/M172_PLAN.md`.
Parent audit: 2026-12-07 ~16:0x WIB (repo + live HTML Standard text).
Builder logs: `~/workspace/m172-logs/`. Parent logs: `~/workspace/m172-logs-v/`.

## §1 Goal and scope

M172 closes the M120 Tier 1 out-list line that reads `navigator` among
the worker scope's honest absences (`WORKER_REALMS_EVALUATION.md:152`):
the dedicated-worker global scope gains a `navigator` object with
exactly the `WorkerNavigator` members Veyra can truthfully provide —
`userAgent` (the ONE shared identity string), `platform` (host-derived),
`appVersion` (`""` per the spec getter steps), the legacy constants
`appCodeName` / `appName` / `product`, `hardwareConcurrency`
(`available_parallelism`, fallback 1), and `onLine` (`true` — never
known offline). It also installs `Headers` in the worker scope — the
M166 follow-up that belongs with this item (one `install_headers` call,
pure constructor, standalone use only).

Deliberately OUT: `language` / `languages` (no locale source anywhere
in Veyra); `userAgentData` (not part of `WorkerNavigator` — `Navigator`
only); `maxTouchPoints` / `clipboard` (window-only);
`productSub` / `vendor` / `vendorSub` (`[Exposed=Window]` only);
shared/service workers, `WorkerLocation`, `fetch` / `importScripts` /
XHR / WebSocket / storage / `location` / `performance` in workers,
nested workers. All absences are gate-pinned.

## §2 Live HTML Standard text (parent's read, 2026-12-07)

- `WorkerGlobalScope` (`workers.html` §10.2): `readonly attribute
  WorkerNavigator navigator` — `[Exposed=Worker]`.
- `WorkerNavigator` (`workers.html` §10.3.2): `interface WorkerNavigator
  {};` + `includes NavigatorID; includes NavigatorLanguage; includes
  NavigatorOnLine; includes NavigatorConcurrentHardware;`
- `NavigatorID` (`system-state.html`): `appCodeName` (constant
  `"Mozilla"`), `appName` (constant `"Netscape"`), `appVersion`,
  `platform`, `product` (constant `"Gecko"`), `userAgent`;
  `productSub` / `vendor` / `vendorSub` are `[Exposed=Window]` only.
  The `appVersion` getter steps: "Let userAgent be this's relevant
  settings object's environment default User-Agent value. If userAgent
  does not start with `Mozilla/5.0 (`, then return the empty string."
  Veyra's UA (`Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)`)
  does not start with `Mozilla/5.0 (` — so `appVersion` is `""`.
- `NavigatorLanguage`: `language`, `languages`.
  `NavigatorOnLine`: `onLine` ("must return false if the user agent is
  definitely offline, and true otherwise").
- `NavigatorConcurrentHardware` (`workers.html`): `readonly attribute
  unsigned long long hardwareConcurrency;` — "the number of logical
  processors potentially available to the user agent... If this cannot
  be determined, the getter must return 1."
- `Headers` is `[Exposed=(Window,Worker)]` per the Fetch Standard.

Repo facts from the parent audit: the worker scope is built by exactly
one function, `install_worker_globals` (`worker_bindings.rs:895`),
called from `BoaRuntime::new_worker` (`runtime.rs:2445`); its module
doc and the `runtime.rs` doc comment both list `navigator` as absent
(both must be updated by the builder). `build_navigator`
(`bindings.rs:10386`) is private and builds the WINDOW navigator
(`maxTouchPoints`, `userAgent`, `platform`, `userAgentData`,
`clipboard`) — it must NOT be reused wholesale; the builder writes a
new `build_worker_navigator` reusing `navigator_platform()` (made
`pub(crate)`) and `VEYRA_USER_AGENT` (already pub). No
`available_parallelism` precedent in the repo. The main realm exposes
no `language` / `onLine` / `hardwareConcurrency` / `appVersion` /
`appCodeName` / `appName` / `product`. Engine tests live in
`crates/veyra-engine-api/tests/worker_realms.rs` (M120 harness).
Gate pattern: `puppeteer-worker-realms-bidi.mjs` (BiDi, 5 assertions)
+ `playwright-worker-cdp.mjs` (CDP, 3 assertions) — fixture HTTP server
in-script, `page.workers()` + `worker.evaluate(...)`, poll up to 5 s.

## §3 Builder results

Builder driver: all 11 phases done, zero failures
(`phase-{build,gate,negctl,gates-prev,battery,regressions,raw,gate3,
jscompat,lib,tally}.done` present in `~/workspace/m172-logs/`, no
`phase-*.failed`). Tally:
`~/workspace/m172-logs/builder-verification-tally.txt`.

- **Build:** touch-forced rebuild reproduced BOTH saved shas exactly
  (`verification-progress.txt`): debug
  `dbcb55dc09bbebe2fd73b42874358fc37cf898dba4eb24527b0f02fc8f86ad44`,
  release
  `d21e79e12b69bb4ac85c96ac5d7f586c78a9cc924e1a3cda254d59bb976f408c`.
  Saved as `veyra-debug-m172` / `veyra-release-m172`.
- **Gate** `puppeteer-worker-navigator-bidi.mjs`: **18/18**, both
  drivers (BiDi + CDP/Playwright, same tab). Per-check PASS lines 18,
  FAIL 0 (`gate-m172-verify.err`); the pre-driver smoke run was also
  18/18. Checks: (1) `typeof navigator === "object"`,
  `self.navigator === navigator`; (2) same object across reads;
  (3) `userAgent` === page UA exactly (`Veyra/0.1 (Veyra Core;
  +https://0xfndlabs.my.id)`); (4) `platform` === page platform;
  (5) `appVersion === ""`; (6) `appCodeName === "Mozilla"`;
  (7) `appName === "Netscape"`; (8) `product === "Gecko"`;
  (9) `hardwareConcurrency` number, integer, `>= 1`;
  (10) `onLine === true`; (11) `language` / `languages` absent;
  (12) `userAgentData` absent; (13) `maxTouchPoints` absent;
  (14) `clipboard` absent; (15) `productSub` / `vendor` /
  `vendorSub` absent; (16) `Headers` construct + get/set/append/
  delete + iteration round-trip in the worker; (17) get-only:
  assigning `userAgent` does not stick; (18) M120 boundary intact
  (`window` / `document` / `fetch` undefined, `navigator` present).
- **Negctl** vs the M171 debug binary: **0/18** — all 18 checks named
  as failed, the expected shape (plan target met exactly).
- **Gates-prev** all green: M153 44/44, M163 13/13, M164 raw 12 steps
  + Puppeteer 2 steps, M165 10/10, M166 14/14, M167 14/14, M168 17/17,
  M169 17/17, M170 28/28, M171 18/18, cors-fetch 32/32, plus the M120
  worker gates — BiDi ok (1 worker listed, evaluate mark 42, 1
  destroyed, `boom-worker` error surfaced, postMessage `echo:ping`),
  CDP ok (`{"ok":true,"failures":[]}`), raw ok
  (`realm-worker-1` / `realm-2`).
- **Battery** (all `--no-fail-fast`; exits 0 except TND 101,
  expected): default **1908/0**, realtext **1928/0**, nodefault
  **1908/0** (+10 vs M171 in each — the 10 new engine tests), stub
  **75/0**, TND **104/47** (failed set diffed against the canonical
  list — identical), fuzz **2000/2000** (slowest **950 µs** at #1710),
  m11-style + m11-geometry exit 0. Cross-check **5923**
  (1908+1928+1908+75+104). Note: `battery-progress.txt` shows the
  battery phase starting twice (09:07:54 and 09:51:26 — the first
  realtext run has no exit line); the log files as they stand contain
  one coherent run each (126 `test result:` lines per log, sums exactly
  +10 vs M171).
- **Regressions: 239/239** (the new gate file joins via the
  `puppeteer-*.mjs` glob; first-use passed).
- **Raw 17/17. Gate 3 23/23. jscompat 80/0/0** BiDi + **80/0/0** CDP +
  **6/6** both.
- **Lib:** `veyra-js` **342/342**; workspace **985/0** — the known m12
  flake did NOT fire in this run (0 failed in `lib-workspace.log`).
- **Engine tests** `crates/veyra-engine-api/tests/worker_navigator.rs`:
  **10/10** — `worker_navigator_object_and_self_identity`,
  `worker_navigator_user_agent_matches_page`,
  `worker_navigator_platform_matches_page`,
  `worker_navigator_app_version_empty_and_legacy_constants`,
  `worker_navigator_hardware_concurrency_and_online`,
  `worker_navigator_absent_members_are_undefined`,
  `worker_headers_standalone_construction_and_iteration`,
  `worker_navigator_get_only_assignment_does_not_stick`,
  `worker_m120_boundary_still_intact`,
  `worker_no_worker_navigator_constructor_d1`.
- **Matrix: 197 rows / VERIFIED 87 in BOTH files** (counted
  independently: the `.md` feature tables hold 197 data rows with 87
  `VERIFIED`; `TEST_CAPABILITY_STATE.json` holds 197 rows,
  VERIFIED 87, IMPLEMENTED 90, PARTIAL 3, NOT_IMPLEMENTED 15,
  BLOCKED 2, DEFERRED 0). Baseline M171 was 196/86 — +1 row, +1
  VERIFIED. The M172 row exists exactly once in each file; the M171
  sibling row still exists exactly once in each.
- **CDP: 92 methods / 16 domains**, 17 events (unchanged — `navigator`
  is JS surface, not protocol).
- **Probes:** modern **34/36 BiDi** (failures `acid3` +
  `uitestingplayground`, both site-side TLS certificate errors,
  same as M166–M171) but modern **33/36 CDP** — the third CDP
  failure is `html5test`, a screenshot timeout (30 s, stuck at
  "waiting for fonts to load"), probe-side, not a TLS rejection;
  `html5test` passed on BiDi. Old probe **2/3** — `wikipedia` goto
  timeout 10 s (the known old-probe short-timeout flake;
  `example` + `hackernews` passed). The two shortfalls are below
  the plan targets (34/36 both drivers, 3/3) and are flagged here
  for the parent's §7; neither is an engine failure on the
  evidence in the logs.

## §4 Design (builder)

- New `build_worker_navigator(ctx, state)`
  (`worker_bindings.rs:907`): a plain object from
  `ObjectInitializer::new(ctx).build()`, with 8 getter-only accessors
  via `native_fn` + `define_accessor` — the `build_navigator` pattern,
  NOT a reuse of it (the window navigator drags in `userAgentData` /
  `clipboard` / `maxTouchPoints`, which are not part of
  `WorkerNavigator`). Members: `userAgent` returns `VEYRA_USER_AGENT`
  (imported from `veyra-core`, `worker_bindings.rs:91`);
  `platform` calls `navigator_platform()` (`bindings.rs:10214`, made
  `pub(crate)`); `appVersion` returns `""` with an in-code comment
  citing the spec getter steps and warning not to "fix" it to the UA
  string; `appCodeName` `"Mozilla"`, `appName` `"Netscape"`,
  `product` `"Gecko"`; `hardwareConcurrency` is
  `std::thread::available_parallelism().map(|n| n.get() as f64)
  .unwrap_or(1.0)` as `BoaValue::from(f64)` (the M171
  `childElementCount` pattern); `onLine` is `BoaValue::from(true)`.
  No `JsObject` is captured in a `make_native` closure (M169 rule) —
  plain accessors only, values computed at call time.
- Installed once in `install_worker_globals`
  (`worker_bindings.rs:1044`), next to `install_message_event`, via
  `global.set("navigator", worker_navigator, ...)` — the same object
  on every read (gate check 2 reads the getter twice in one
  expression, so a fresh-object-per-read would fail it).
- `Headers` in workers: `build_headers_proto(ctx, state)?`
  (`headers.rs:619` — `get` / `has` / `set` / `append` / `delete` /
  `getSetCookie` / `keys` / `values` / `entries` / `forEach` /
  `@@iterator` + `Symbol.toStringTag`; `set` / `append` / `delete`
  go through the M170 guarded `headers_set` / `headers_append` /
  `headers_delete`) is built and stored in `__veyra_refs` as
  `__headers_proto` FIRST, then `install_headers(ctx, state)?` is
  called (`worker_bindings.rs:1085–1095`) — the M139
  `XMLSerializer`-in-worker pattern (reuse the page-realm
  constructor, not a second implementation). No fetch/DOM interop:
  standalone construction + mutation + iteration only.
- Doc comments updated as the plan required: the
  `worker_bindings.rs` module doc (line 26) and the
  `install_worker_globals` doc now list `navigator` (M172) /
  `Headers` (M172) among the installed globals, and the `runtime.rs`
  `new_worker` doc comment (line 2428) says the same — both
  previously listed `navigator` as absent.
- Gate (`puppeteer-worker-navigator-bidi.mjs`): one script, both
  drivers, same tab (the M171 pattern) — `veyra both` on ephemeral
  ports, URLs read from stdout; Puppeteer over BiDi owns the tab,
  Playwright over CDP attaches to it. In-script fixture HTTP server
  (`/page` + `/w.js`); the worker is polled on both drivers up to
  5 s (the M120 drain pattern). Every check evaluates its snippet in
  the worker via both drivers and passes only when both agree; every
  evaluate is total (try/catch inside the snippet — M157 lesson).
- Engine tests: new `crates/veyra-engine-api/tests/worker_navigator.rs`
  (10 tests, §3) reusing the M120 harness
  (`engine_with_worker_page` + `create_worker` + `in_worker`).

## §5 Deviations (builder)

All three expected deviations landed exactly as the plan described,
and no further design deviation was found in the code or the logs:

- **D1.** The worker `navigator` is a plain object — there is no
  `WorkerNavigator` constructor or prototype in Veyra, so
  `navigator instanceof WorkerNavigator` is false. The gate pins
  `typeof` + values only, never `instanceof` (no `instanceof` check
  exists in the gate script), and the engine test
  `worker_no_worker_navigator_constructor_d1` pins the absence.
- **D2.** `language` / `languages` are absent — no locale source
  anywhere in Veyra. Gate check 11 pins both as `undefined`; the
  engine test `worker_navigator_absent_members_are_undefined` pins
  the same.
- **D3.** `appVersion` is `""` — spec-faithful per the getter steps
  (§2: the UA does not start with `Mozilla/5.0 (`), not a bug. Gate
  check 5 pins `""`; the engine test
  `worker_navigator_app_version_empty_and_legacy_constants` pins it
  alongside the three legacy constants.

The two probe shortfalls in §3 (CDP modern 33/36 on the `html5test`
screenshot timeout; old probe 2/3 on the `wikipedia` goto timeout)
are verification observations, not design deviations — neither
touches the shipped surface, and both are left for the parent's §7.

## §6 Follow-ups (builder)

Plan §6 items, all still open — none was addressed by this milestone:

- Main-realm `navigator.onLine` missing (the window `Navigator` also
  includes `NavigatorOnLine`; the page navigator never built it).
- Main-realm `NavigatorID` legacy members (`appCodeName` / `appName` /
  `appVersion` / `product`) missing on `window.navigator` — the worker
  now has them, the page still does not.
- `WorkerLocation` (spec §10.3.3) — unqueued.
- `fetch` / `importScripts` / XHR / WebSocket / storage / `location` /
  `performance` in workers — Tier 2, unchanged (gate check 18
  re-pins the boundary).
- M169 worker upload (`XMLHttpRequestUpload` in workers — needs XHR in
  workers first); M166 D2 (non-Array iterable `Headers` init,
  `headers.rs:711`).
- Nested workers — unchanged (no `Worker` constructor in the worker
  scope).

Nothing new surfaced in the builder logs beyond plan §6. The matrix
row records the same two nearest follow-ups ("main-realm `onLine` +
legacy `NavigatorID` members missing; `WorkerLocation` unqueued").

## §7 Parent verdict

**Verdict: PASS — M172 DONE & verified** (parent run 2026-12-07
17:49–19:23 WIB, `~/workspace/m172-logs-v/`, driver exit 0, all 11
phases done, zero `phase-*.failed`).

### 7.1 Parent-measured numbers

- **Build:** touch-forced rebuild reproduced BOTH builder shas
  exactly — debug
  `dbcb55dc09bbebe2fd73b42874358fc37cf898dba4eb24527b0f02fc8f86ad44`,
  release
  `d21e79e12b69bb4ac85c96ac5d7f586c78a9cc924e1a3cda254d59bb976f408c`
  ("both shas reproduced exactly").
- **Gate** `puppeteer-worker-navigator-bidi.mjs`: **18/18** both
  drivers; **negctl 0/18** vs the parent-verified M171 binary
  (all 18 checks named failed, exit 1).
- **Gates-prev** all green: M153 44/44, M163 13/13, M164-raw 12,
  M164 2, M165 10/10, M166 14/14, M167 14/14, M168 17/17, M169
  17/17, M170 28/28, M171 18/18, M120 BiDi/CDP/raw green,
  cors-fetch 32/32.
- **Battery:** default **1907/1**, realtext **1928/0**, nodefault
  **1908/0**, stub **75/0**; TND **104/47** (failed set
  byte-identical to the canonical 47, `diff` clean); fuzz
  **2000/2000** (0 panics, slowest 1052 µs @ #1710); m11-style +
  m11-geometry exit 0. Cross-check effective
  1908+1928+1908+75+104 = **5923** (builder: 5923 — agree).
  Engine tests `worker_navigator.rs` 10/10 are inside the +10
  (default 1908 vs M171 1898).
- **Regressions 239/239** (second run after a mid-run restart —
  the watchdog resumed in the foreground and it completed clean);
  **raw 17/17**; **Gate 3 23/23**; **jscompat 80/0/0 + 80/0/0 +
  6/6** (BiDi + CDP exit 0); **lib veyra-js 342/342, workspace
  985/0** (m12 flake did not fire in the lib run).
- **Matrix 197 rows / VERIFIED 87**, counted independently in
  BOTH files; compositions identical (VERIFIED 87, IMPLEMENTED 90,
  NOT_IMPLEMENTED 15, BLOCKED 2, PARTIAL 3); M172 row exists
  exactly once in each, status VERIFIED.
- **CDP 92 methods / 16 domains**, 17 events (script
  `count-cdp-parent.py`, region bytes 80361..323085).
- **Probes:** modern BiDi **34/36**, modern CDP **33/36**, old
  probe **3/3** (§7.2 for the three failures).

### 7.2 Adjudications

- **m12 flake (default battery, sole failure):** only
  `layout::tests::m12_probe_layouts_stay_out_of_phases` failed
  (panicked at `layout.rs:2752` in the full run). Parent ran it
  in isolation: **1/1 OK** (0.01 s). Standing flake, confirmed
  again — effective default **1908/0**, not a regression.
- **html5test, modern CDP (33/36):** screenshot-step timeout
  (30 s, "waiting for fonts to load... fonts loaded"). The page
  itself loaded and rendered — goto/load/title/body all ok,
  innerText present. The same site **passed on BiDi with the same
  binary**, and the builder's CDP run failed it identically.
  Second consecutive CDP-only occurrence: a CDP screenshot-path
  probe flake, **not an engine failure**. Recorded as a dashboard
  issue so it stops being re-investigated each milestone.
- **acid3 + uitestingplayground (both drivers):** goto TLS
  "invalid peer certificate" — site-side cert errors, correct
  rejections, unchanged since M166.
- **Builder's old-probe 2/3 (Wikipedia goto timeout) did NOT
  reproduce** in the parent run: old probe **3/3**. Known
  short-timeout flake, no action.
- **D1 / D2 / D3 landed exactly as planned:** plain object, no
  `WorkerNavigator` prototype (gate check 1 + engine test
  `worker_no_worker_navigator_constructor_d1`); `language` /
  `languages` absent; `appVersion === ""` (gate check 5, engine
  test pins it). No new deviation found by the parent.

### 7.3 Code reads (parent)

- `build_worker_navigator` (`worker_bindings.rs:907`): plain
  object, 8 getter-only accessors (`define_accessor(..., Some(get),
  None, ...)`), values exactly as the plan: `userAgent` the ONE
  shared `VEYRA_USER_AGENT`, `platform` host-derived
  `navigator_platform()` (now `pub(crate)`, `bindings.rs:10214`),
  `appVersion ""` with the spec-steps comment and the "Do NOT
  fix" note, legacy constants `"Mozilla"` / `"Netscape"` /
  `"Gecko"`, `hardwareConcurrency` from
  `available_parallelism` with fallback 1, `onLine true`. No
  `JsObject` is captured in any closure — the M169 lesson is
  respected.
- `install_worker_globals` (`:979`): navigator built once and
  set on the worker global (`:1044`); `Headers` via
  `build_headers_proto` stored in `__veyra_refs` as
  `__headers_proto` FIRST, then `install_headers` (`:1085–1094`)
  — the M139 `XMLSerializer` pattern, with a comment saying why.
  The finding the builder hit mid-build (proto never built in
  the worker scope) is dashboard finding id 98.
- Module doc (`worker_bindings.rs:26`) and `runtime.rs:2428`
  doc comments updated to list `navigator` / `Headers` (M172).

### 7.4 Follow-ups (unchanged from §6, plus one new)

Plan §6 items all still open: main-realm `onLine` + legacy
`NavigatorID` members; `WorkerLocation`; worker `fetch` /
`importScripts` / XHR / WebSocket / storage / `location` /
`performance` (Tier 2); M169 worker upload; M166 D2 (non-Array
iterable `Headers` init); nested workers. **New:** the CDP
screenshot-path probe flake (html5test, §7.2) — harness-side,
watch it, do not chase it as an engine bug.
