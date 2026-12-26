# M250 Plan — BiDi emulation 1b (geolocation, media features, network, scripting)

Gassed by El 2026-12-26 23:05 WIB. Gate READY. Baseline
M249 local 7f6fa14, public ddd8c2f, dispatch 58/69 known
+ 24/24 events, battery effective 2166/0, regressions
effective 443/445, known-fast parent 25.7 ms, audit
905/280/18. Emulation 1a store (global/userContext/tab
precedence) is the foundation; reuse it, do not rebuild.

## Scope — the four 1b commands, honest labels

1. `emulation.setGeolocationOverride`: geolocation API is
   absent, so this builds it: `navigator.geolocation`
   getCurrentPosition/watchPosition/clearWatch, Geolocation
   + GeolocationPosition/Coordinates/PositionError via
   registry, permission interplay with M245 setPermission
   (granted/denied/prompt honest), override coordinates
   delivered, error override per spec, null reset. No
   override and no real provider: honest error callback,
   never fabricated coordinates.
2. `emulation.setMediaFeaturesOverride`: per-tab media
   feature state on the store; features the style engine
   honestly supports (audit said 2/29 — verify from code,
   name them) actually flip matchMedia + computed style;
   unsupported features recorded, spec validation, no
   vacuous claim for features that do nothing.
3. `emulation.setNetworkConditions`: offline per-tab on
   the store (existing offline emulation moved/scoped
   honestly), latency/throughput only if really applied
   to fetch/XHR/navigation timing, else explicit partial
   label; open WebSocket tail: close/error honestly when
   going offline if feasible, else record remainder.
4. `emulation.setScriptingEnabled`: per-tab flag down from
   global; disabled tab does not run page scripts, other
   tabs unaffected (isolation proof), automation evaluate
   behavior per spec recorded honestly.

Dispatch target: 62/69 known, emulation 14/14 known with
real/partial breakdown. Remaining unknown are non-
emulation (print/screencast/webExtension class) — name
them from dispatch, do not guess.

## Rules

- Honest labels, spec-shaped errors, no vacuous accepts.
  Known-fast under unmoved 50 ms pin.
- Gate 8-check BiDi: each command behavior + isolation
  (geolocation/scripting per tab) + old surface; real
  Puppeteer-BiDi client check where it sends these.
  Negctl M249 binary majority fail. M242-M249 gates green.
- Full suites sequential, drivers copied, every L= updated
  first: battery x4 + TND 104/47, fuzz, M11, regressions,
  raw, Gate3, jscompat. Resume via exit markers.
- Evaluation §1-6, §7 parent. README/ROADMAP/COMPATIBILITY
  real dispatch counts. No commit/push/dashboard.
