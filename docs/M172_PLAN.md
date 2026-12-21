# M172 — Worker `navigator` (+ `Headers` in workers) (chain item 16)

El picked item 16 on 2026-12-07 15:50 WIB over document.write Tier 2.
Plan: parent-written after a repo + live-spec audit (2026-12-07 ~16:0x WIB).
Eval doc: `docs/WORKER_NAVIGATOR_EVALUATION.md` (§§1–2 by the parent;
the builder fills §§3+6 itself before reporting done — M167 lesson;
the parent writes §7).

## §1 Goal and scope

IN (part A — the chain item): `navigator` in the dedicated-worker global
scope, a plain object built like the main realm's `build_navigator`
(`bindings.rs:10386`), with exactly the `WorkerNavigator` members Veyra
can truthfully provide (see §2):

- `userAgent` — the ONE shared identity string `VEYRA_USER_AGENT`
  (`veyra-core/src/config.rs:41`), byte-identical to the page's
  `navigator.userAgent` and to the wire UA (M134, no spoofing).
- `platform` — the same host-derived `navigator_platform()` as the page
  (`bindings.rs:10214`, `std::env::consts::{OS, ARCH}` — `"Linux x86_64"`
  here).
- `appVersion` — `""` (the spec getter steps return the empty string when
  the UA does not start with `Mozilla/5.0 (` — see §2; this is
  spec-faithful, not a bug, and the gate pins `""`).
- `appCodeName` — `"Mozilla"`, `appName` — `"Netscape"`,
  `product` — `"Gecko"` (the spec-mandated legacy constants, §2).
- `hardwareConcurrency` — `std::thread::available_parallelism()`, fallback
  `1` (spec: "If this cannot be determined, the getter must return 1").
- `onLine` — `true` (spec: false only when the UA is *definitely*
  offline; Veyra never knows it is offline).

IN (part B — the M166 follow-up that belongs with item 16): `Headers` in
the worker scope — one `install_headers` call in
`install_worker_globals` (`headers.rs:1033`, `#[cfg(feature = "js")]
pub(crate)`, a pure constructor, no fetch/DOM). Standalone construction +
get/set/append/delete + iteration only (there is no `fetch()` in workers
to interop with); the gate pins that.

OUT (documented, gate-pinned absent where marked):

- `language` / `languages` — Veyra has no locale source anywhere (the
  main realm does not expose them either); inventing `"en-US"` would be
  a fake. Pin absent.
- `userAgentData` — NOT part of `WorkerNavigator` (UA Client Hints puts
  it on `Navigator` only). The main realm has it (M139); the worker
  must NOT. Pin absent — a deliberate non-gap.
- `maxTouchPoints` / `clipboard` — window-only, not in
  `WorkerNavigator`. Pin absent.
- `productSub` / `vendor` / `vendorSub` — `[Exposed=Window]` only in the
  IDL. Pin absent (this also catches a wrong reuse of `build_navigator`,
  which would drag in `userAgentData` / `clipboard` / `maxTouchPoints`).
- Shared workers, service workers (do not exist); `WorkerLocation`
  (spec §10.3.3, unqueued follow-up); `fetch` / `importScripts` / XHR /
  WebSocket / storage / `location` / `performance` in workers (Tier 2,
  unchanged); nested workers (unchanged); the M120 boundary
  (`window` / `document` / `fetch` stay absent in workers — gate check 18
  re-pins it).

## §2 Live HTML Standard text (parent's read, 2026-12-07, html.spec.whatwg.org)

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
  Veyra's UA is `Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)` —
  it does not start with `Mozilla/5.0 (` — so `appVersion` is `""`.
- `NavigatorLanguage`: `language`, `languages`.
  `NavigatorOnLine`: `onLine` ("must return false if the user agent is
  definitely offline, and true otherwise").
- `NavigatorConcurrentHardware` (`workers.html`): `readonly attribute
  unsigned long long hardwareConcurrency;` — "the number of logical
  processors potentially available to the user agent... If this cannot
  be determined, the getter must return 1."
- `Headers` is `[Exposed=(Window,Worker)]` per the Fetch Standard —
  exposed in workers in every engine; the gate's
  `typeof Headers === "function"` inside the worker is the confirmation
  (no separate spec crawl needed for a one-line reuse).

Repo facts (parent audit, 2026-12-07):

- The worker scope is built by exactly one function,
  `install_worker_globals` (`worker_bindings.rs:895`), called from
  `BoaRuntime::new_worker` (`runtime.rs:2445`). Its module doc and the
  `runtime.rs` doc comment both list `navigator` among the ABSENT
  globals — the builder updates both comments (they are the file's
  contract, M120 §3).
- `build_navigator` (`bindings.rs:10386`) is PRIVATE and builds the
  WINDOW navigator (`maxTouchPoints`, `userAgent`, `platform`,
  `userAgentData`, `clipboard`). It must NOT be reused wholesale for
  the worker — the member sets differ. The builder writes a new
  `build_worker_navigator` in `worker_bindings.rs`, reusing
  `navigator_platform()` (make it `pub(crate)`) and `VEYRA_USER_AGENT`
  (already pub in `veyra-core`).
- No `available_parallelism` precedent in the repo (grep = 0 hits) —
  the builder introduces it with the spec fallback `1`.
- The main realm exposes NO `language` / `onLine` / `hardwareConcurrency`
  / `appVersion` / `appCodeName` / `appName` / `product` (grep = 0 hits
  outside the `languagechange` event name) — the worker members are
  new surface, not a copy of the page navigator.
- Engine tests exist: `crates/veyra-engine-api/tests/worker_realms.rs`
  (M120, 5 tests, harness `engine_with_worker_page` +
  `create_worker` + evaluate in the worker). The builder adds
  `worker_navigator.rs` mirroring that harness (M171 pattern).
- Gate pattern: `puppeteer-worker-realms-bidi.mjs` (BiDi, 5 assertions)
  and `playwright-worker-cdp.mjs` (CDP, 3 assertions) — fixture HTTP
  server in-script, `page.workers()` + `worker.evaluate(...)`, worker
  creation polled up to 5 s (the `Create` action drains after the
  evaluate that queued it). The M172 gate is ONE script, both drivers
  (the M171 sibling-gate pattern).

## §3 Verification targets (builder driver, 11 phases)

- **Build:** touch-forced rebuild reproduces BOTH saved shas exactly
  (debug rebuilds are byte-stable here — M166–M171). Save binaries as
  `veyra-debug-m172` / `veyra-release-m172` in `~/workspace/m172-logs/`.
- **Gate** `puppeteer-worker-navigator-bidi.mjs`: **18/18** on BOTH
  drivers (BiDi + CDP/Playwright, same tab). Checks:
  1. `typeof navigator === "object"` in the worker;
     `self.navigator === navigator`.
  2. `navigator === navigator` across reads (installed once, same
     object).
  3. `userAgent` === the page's `navigator.userAgent` (exact
     `Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)`).
  4. `platform` === the page's `navigator.platform`.
  5. `appVersion === ""` (§2 steps — pin the empty string, do NOT
     "fix" it to the UA string).
  6. `appCodeName === "Mozilla"`.
  7. `appName === "Netscape"`.
  8. `product === "Gecko"`.
  9. `hardwareConcurrency`: `typeof` number, integer, `>= 1`.
  10. `onLine === true`.
  11. `language` / `languages` absent (`typeof === "undefined"`).
  12. `userAgentData` absent (deliberate non-gap, §1).
  13. `maxTouchPoints` absent.
  14. `clipboard` absent.
  15. `productSub` / `vendor` absent (Window-only).
  16. `Headers`: `typeof Headers === "function"` in the worker;
      `new Headers([["x-a","1"]]).get("x-a") === "1"`; set/append/delete
      + iteration round-trip (post the entries string back).
  17. Get-only: assigning `navigator.userAgent` does not stick.
  18. M120 boundary intact: `typeof window/document/fetch ===
      "undefined"` in the worker.
  Every `evaluate` in the gate must be total (try/catch) — M157 lesson.
- **Negctl** vs the M171 binary (debug, `~/workspace/m171-logs-v/
  veyra-debug-m171`, sha verified before the run): **0/18** — every
  check touches `navigator` or `Headers` in the worker, neither of
  which exists on M171. No vacuous check.
- **Gates-prev** all green: M153 44/44, M163 13/13, M164 raw 12 +
  Puppeteer 2, M165 10/10, M166 14/14, M167 14/14, M168 17/17, M169
  17/17, M170 28/28, M171 18/18, cors-fetch 32/32, PLUS the M120 worker
  gates (`puppeteer-worker-realms-bidi.mjs` 5/5,
  `playwright-worker-cdp.mjs` 3/3, `raw-worker-realms-bidi.mjs` as the
  script reports) — the worker surface changed, so the worker gates
  stay.
- **Battery** (all `--no-fail-fast`; exits 0 except TND 101, expected):
  default / realtext / nodefault +N (the new engine tests; exact N from
  the test file), stub **75/0**, TND **104/47** (failed set diffed vs
  `~/workspace/m160-logs-v/tnd-expected-failures.txt` — IDENTICAL),
  fuzz **2000/2000**, m11-style + m11-geometry exit 0.
- **Cross-check:** default + realtext + nodefault + stub + TND-passed.
- **Regressions:** **239/239** (the new gate file joins via the
  `puppeteer-*.mjs` glob; first-use PASSED).
- **Raw 17/17. Gate 3 23/23. jscompat 80/0/0** BiDi + **80/0/0** CDP +
  **6/6** both.
- **Lib:** veyra-js **342/342**; workspace **985/0** effective (the known
  m12 flake, isolated re-run 1/1 ok every time, costs exactly 1).
- **Matrix:** add the M172 row(s) to BOTH `.md` and
  `TEST_CAPABILITY_STATE.json` — the parent counts both files
  independently and greps the claimed row (M170 §7.2.1 rule; the
  builder's §3 matrix claim is file-verified, never taken on trust).
  Baseline M171: 196 rows / VERIFIED 86.
- **CDP: 92 methods / 16 domains**, 17 events (no new methods —
  `navigator` is JS surface, not protocol).
- **Probes:** modern 34/36 BOTH drivers (`acid3` +
  `uitestingplayground` — site-side TLS cert errors, correct rejection,
  same as M166–M171); old probe 3/3.
- **Engine tests** `crates/veyra-engine-api/tests/worker_navigator.rs`:
  the 8 values + the absences + `Headers` construction in the worker
  (~10 tests, exact count from the file).

## §4 Design notes for the builder

- New `build_worker_navigator(ctx, state)` in `worker_bindings.rs`
  (plain object, `ObjectInitializer`, getter-only accessors via
  `native_fn` + `define_accessor` — the `build_navigator` pattern, NOT
  a reuse of it). Install it on the worker global in
  `install_worker_globals`, next to `install_message_event`. Update the
  module doc + the `runtime.rs` `new_worker` doc comment (both list
  `navigator` as absent — they are wrong after this milestone).
- `navigator_platform()`: make it `pub(crate)` (it is private today).
  `VEYRA_USER_AGENT`: already pub, import it from `veyra-core`.
- `hardwareConcurrency`: `std::thread::available_parallelism().map(|n|
  n.get() as f64).unwrap_or(1.0)` — `BoaValue::from(f64)`, the
  `childElementCount` pattern.
- `install_headers(ctx, state)?` — one call in
  `install_worker_globals`, next to `install_crypto` (the M139
  `XMLSerializer`-in-worker pattern: reuse, not a second
  implementation). Note the `#[cfg(feature = "js")]` on
  `install_headers` — the worker globals already run under `js`
  (crypto is installed the same way).
- M169 rule: no `JsObject` captured in a `make_native` closure —
  plain accessors only, prototypes looked up from refs at call time.
- Driver: copy ALL drivers from `~/workspace/m171-logs/`
  (`run-verification.sh`, `run-battery.sh`, `run-regressions.sh`,
  `run-raw.sh`, `run-gate3.sh`, `run-jscompat.sh`,
  `count-cdp-parent.py`), update `L=` in EVERY one to `m172-logs`,
  diff each against the M171 originals before the first run, adapt the
  gate names / negctl baseline / regressions 239 / matrix baseline /
  tally header (`M172 BUILDER VERIFICATION TALLY`). A stale driver
  (wrong gate/binary names) must NOT run — the watchdog holds off
  (M170 lesson).
- The builder fills eval §§3+6 itself before reporting done (M167
  lesson). All long output goes to log files; the report-back to the
  parent is one concise message with the measured numbers only.

## §5 Deviations (expected — the builder records what actually lands)

- **D1.** The worker `navigator` is a plain object, like the main
  realm's — there is no `WorkerNavigator` constructor or prototype in
  Veyra, so `navigator instanceof WorkerNavigator` is false. The gate
  pins `typeof` + values, never `instanceof`.
- **D2.** `language` / `languages` absent — no locale source (see §1).
- **D3.** `appVersion` is `""` — spec-faithful per the getter steps
  (§2), not a bug.

## §6 Follow-ups (OUT of this milestone)

- Main-realm `navigator.onLine` missing (window `Navigator` also
  includes `NavigatorOnLine` — the page navigator never built it).
- Main-realm `NavigatorID` legacy members (`appCodeName` / `appName` /
  `appVersion` / `product`) missing on `window.navigator`.
- `WorkerLocation` (spec §10.3.3) — unqueued.
- `fetch` / `importScripts` / XHR / WebSocket / storage / `location` /
  `performance` in workers — Tier 2, unchanged.
- M169 worker upload (`XMLHttpRequestUpload` in workers — needs XHR in
  workers first); M166 D2 (non-Array iterable `Headers` init,
  `headers.rs:711`).
- Nested workers — unchanged (no `Worker` constructor in the worker
  scope).
