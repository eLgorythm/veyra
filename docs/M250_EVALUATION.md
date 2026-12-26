# M250 Evaluation — Emulation BiDi 1b

Plan: `docs/M250_PLAN.md` (gassed El 2026-12-26 23:05 WIB).
Baseline M249 `7f6fa14` (public `ddd8c2f`), dispatch
58/69 + 24/24, emulation 10/14 known. Logs:
`~/workspace/m250-logs/`.

## 1. What was built

- **Store reuse** (`veyra-engine-api`): four new scoped
  sets on the M249 `EmulationStore` (geolocation, media,
  network, scripting) with the same precedence
  (contexts > userContexts > global), null reset per
  scope, session-end cleanup, tab/user-context pruning.
  Dispatch 58/69 → **62/69 known**, events 24/24;
  emulation **14/14 known**: 7 real (touch, orientation,
  screenSettings, userAgent, geolocation, network
  offline, scripting), 3 partial (timezone Date-only,
  locale without Intl, mediaFeatures 2/29 features),
  4 explicit unsupported (scrollbar, textLayout,
  forcedColorsTheme, viewportMeta). Remaining 7 unknown
  commands are non-emulation: `browser.getClientWindows`,
  `browser.setClientWindowState`, `browsingContext.print`,
  `browsingContext.setBypassCSP`,
  `browsingContext.startScreencast`,
  `browsingContext.stopScreencast`,
  `userAgentClientHints.setClientHintsOverride`.
- **`emulation.setGeolocationOverride`** (real) +
  **`navigator.geolocation`** built honestly: registry
  interfaces `Geolocation`, `GeolocationPosition`,
  `GeolocationCoordinates`, `GeolocationPositionError`
  (all illegal constructors, error constants 1/2/3 on
  prototype and constructor). `getCurrentPosition` /
  `watchPosition` / `clearWatch`, callbacks always
  asynchronous (GenericJob). Coordinates XOR error
  validated, latitude/longitude ranges, accuracy
  defaults to 1, nullable altitude/altitudeAccuracy/
  heading/speed. Permission interplay (M245): explicit
  `denied` wins even over an override (error code 1);
  error override and no-override/no-provider answer
  code 2 — coordinates are never fabricated.
  `permissions.query({name:"geolocation"})`: explicit
  state wins, coordinates override → `granted`, error
  override → `prompt`, otherwise honest `denied`.
  Insecure context → code 1 (API stays present).
- **`emulation.setMediaFeaturesOverride`** (partial,
  labelled): per-tab state on the store; the style
  engine honestly evaluates exactly **2 of 29** spec
  features (`prefers-color-scheme`,
  `prefers-reduced-motion`, verified in
  `crates/veyra-css/src/media.rs`), and only those flip
  `matchMedia` and computed style. The features map is
  replaced whole; one unsupported non-null feature =
  `unsupported operation`, all-or-nothing (nothing in
  the same map applies); unknown feature name or bad
  value for a supported feature = `invalid argument`;
  a known unsupported feature set to `null` is a
  clearing no-op. CDP media emulation became the base
  layer under the BiDi override; `apply_viewport` now
  pushes per-tab media instead of one global value.
- **`emulation.setNetworkConditions`** (real, offline):
  BiDi network conditions are offline-only on the wire
  (no latency/throughput parameters exist in the spec —
  none invented). Per-tab offline merged with the CDP
  offline set (either source wins, neither clobbers the
  other): `navigator.onLine`, fetch/XHR failure,
  navigation failure. Going offline disconnects live
  WebSockets in the tab (`error` then `close` 1006,
  `wasClean:false`, readyState CLOSED), before the
  `offline` window event. WebTransport does not exist
  and is not faked.
- **`emulation.setScriptingEnabled`** (real): scope
  required, `enabled:false` disables, `enabled:null`
  resets, `enabled:true` is `invalid argument` (spec).
  A disabled tab runs no page scripts, preload/init
  scripts, or dynamic scripts on navigation; other tabs
  unaffected; automation `script.evaluate` still works
  (recorded, gate-proven).

## 2. Gate

- Raw BiDi 8-check gate
  `crates/veyra-bidi/tests/client/raw-m250-emulation.mjs`:
  **8/8**. Covers coordinates shape/instanceof/accuracy
  default, error override + denied interplay +
  no-provider honesty + reset + invalid shapes, per-tab
  isolation + watch/clearWatch, media matchMedia +
  computed flip + isolation + reset, media unsupported
  all-or-nothing, network offline per tab + fetch
  failure + reset, WebSocket disconnect 1006 +
  scripting isolation, old surface + session cleanup.
- Puppeteer-BiDi client gate
  `puppeteer-m250-emulation-bidi.mjs`: **3/3**
  (`page.setGeolocation`, `page.setOfflineMode`,
  `page.setJavaScriptEnabled`). Media features have no
  Puppeteer BiDi path (CDP-only), so the raw gate covers
  them; not claimed as client coverage.
- Negctl (M249 binary `443811ea`): **0/8** — majority
  fail as required.
- M242–M249 gates: all green in the final chain
  (M242/M243/M244/M246/M248 CDP+BiDi 8/8, M245 raw 8/8,
  M249 raw 8/8 + Puppeteer 4/4).

## 3. Stale pins updated (recorded, not weakened)

- `raw-m249-emulation.mjs` check 7 expected
  geolocation/mediaFeatures to answer `unknown method`;
  M250 makes them known by design, so the pin now
  asserts success. The four explicit-unsupported
  assertions are unchanged.
- Stale comments claiming geolocation absent updated in
  `crates/veyra-js/src/bindings.rs` and
  `navigator_window_bindings.rs`.
- Regression pins `playwright-navigator-window.mjs` and
  `puppeteer-navigator-window-bidi.mjs` asserted
  `navigator.geolocation === undefined`; M250 builds the
  API by design, so the pin now asserts the other
  hardware APIs stay absent AND geolocation is present
  with `getCurrentPosition`/`watchPosition` functions
  (stronger, not weaker). Both failed as-run in the
  regression suite for exactly this reason and pass on
  isolated rerun after the pin update.

## 4. Suites

Full chain in `~/workspace/m250-logs/` (one VM restart
killed the chain during nodefault battery; resumed from
nodefault, green phases not rerun; binary shas stable
pre/post battery):

- Battery: default **2166/0**, realtext **2188/0**,
  nodefault **2166/0**, stub **89/0**, all exit 0.
- TND: **104/47**, exit 101 expected; failed set equals
  the canonical 47 except the known M227 rename
  (`tab_dispatches_keydown_only` → `tab_traverses_focus`).
- Fuzz 2000 iterations, 0 panics. M11 style + geometry
  hashes unchanged.
- Regressions as-run **442/446**: 2 navigator-window
  (stale geolocation-absent pin, §3; pass isolated
  rerun after pin update) + 2 modern-probe external
  timeouts (known flake class; both pass isolated
  rerun, `rerun-modern-*.log`). Effective **446/446**.
- Raw **17/17**, Gate3 **23/23**, jscompat CDP/BiDi/both
  **149/149/6** ok.
- Known-fast median **25.4 ms** (runs 25.3–25.9), under
  the unmoved 50 ms pin.

## 5. Honest remainders

- Media: 27 of 29 features unsupported (explicit
  `unsupported operation`, never vacuous). Cross-tab
  computed-style isolation is limited by the single
  active-document style snapshot (pre-existing
  architecture); `matchMedia` isolation is per-tab real,
  computed flip is proven on the target tab.
- Geolocation: `watchPosition` delivers once per
  registration; override changes do not re-notify
  existing watches. `timeout`/`maximumAge` options are
  accepted but not honored (no provider to time out).
  No `toJSON()` on position/coords/error.
- Network: offline only (spec); no throttling exists
  to apply. New WebSocket construction while offline
  follows the existing constructor path.
- Scripting: takes effect on next navigation/script
  run; already-running page code and inline handlers in
  the current document are not retroactively stopped.
  `<noscript>` semantics unchanged (parser models
  scripting disabled). Worker scripts not covered.
- Automation evaluate works in a scripting-disabled tab
  (by design, recorded).

## 6. Docs

README milestone row, COMPATIBILITY "Since M250"
section, ROADMAP line updated with measured dispatch
counts (62/69, emulation 14/14 known, 7 real /
3 partial / 4 unsupported).

## 7. Parent verdict

Parent-verified 2026-12-27. Tally recounted from raw logs:
gate raw 8/8 parent rerun, Puppeteer-BiDi 3/3, negctl M249
0/8, M242-M249 gates green; battery 2166/0, realtext
2188/0, nodefault 2166/0, stub 89/0, TND 104/47 canonical
set, fuzz 2000/0, M11 unmoved; regressions as-run 442/446,
effective 446/446 (2 stale navigator-window pins + 2
modern-probe external timeouts, isolated reruns green);
raw 17/17, Gate3 23/23, jscompat 149/149/6; known-fast
25.4 ms builder median under unmoved 50 ms pin; binary
debug 7155ea22 release 67e229d1, shas stable pre/post
battery. Dispatch 62/69 known + 24/24 events; emulation
14/14 known (7 real / 3 partial / 4 explicit unsupported).
Verdict: DONE.
