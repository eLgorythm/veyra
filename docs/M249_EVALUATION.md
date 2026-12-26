# M249 Evaluation — Emulation BiDi 1a

Plan: `docs/M249_PLAN.md` (gassed El 2026-12-26 20:21 WIB).
Baseline M248 `c8bd064`, dispatch 48/69 + 24/24, emulation
1/14 vacuous stub. Logs: `~/workspace/m249-logs/`.

## 1. What was built

- **Store foundation** (`veyra-engine-api`): one
  `EmulationStore`, a `ScopedEmulation<T>` per feature
  (global / by-userContext / by-tab), precedence
  contexts > userContexts > global, null removes that
  scope and resolution falls back. Entries carry the
  owning BiDi session; `session.end` and connection close
  remove exactly that session's entries and re-apply.
  Tab close / context dispose prune their entries. Spec
  quirk implemented: locale/timezone set via userContexts
  overwrites existing navigable entries of those contexts.
  The store is the shape 1b reuses.
- **Apply path**: resolution pushed into the tab's shared
  doc state cells (`veyra-js`), so window, sandbox, frame
  and worker realms of the tab read the same value; new
  tabs/runtimes resolve at setup. Timezone/touch only
  while the store owns them, so an untouched CDP-set value
  is not clobbered by an empty store.
- **Timezone** (partial, labelled): existing per-tab CDP
  machine; `Date` moves, Intl absent in Boa 0.22. IANA
  names validated against the TZif loader (unknown zone =
  `invalid argument`); offset form `+07:00` rejected
  explicitly.
- **Locale** (partial, labelled): per-scope state replaces
  the env read for `navigator.language(s)` (window and
  worker); `Accept-Language` built new and sent while an
  override is set (`id-ID,id;q=0.9` shape). No Intl.
  Without an override no Accept-Language is sent
  (recorded remainder).
- **User agent** (real): navigator window + worker and
  the wire `User-Agent` header on navigation, subresource,
  fetch/XHR sync+async paths (emulation headers merge
  under explicit extra headers, which win). Module-script
  fetch has no header channel (same remainder class as
  M245 extra headers).
- **Touch** (real): `maxTouchPoints` >= 1, null reset,
  per scope.
- **Orientation** (real): replaces the M215 vacuous stub
  with state; `screen.orientation.type` follows the
  override (4 spec types, angle stays 0), trusted
  `change` at screen.orientation + legacy
  `orientationchange` at window on effective change,
  null reset returns to viewport-aspect derivation.
- **Screen settings** (real in the model): `screenArea`
  drives screen width/height/availWidth/availHeight,
  total = available, no resize event; null returns to
  the screen=viewport model.
- **Unsupported explicit**: scrollbar, textLayout,
  forcedColorsTheme (spec `unsupported operation`) and
  viewportMeta (recorded implementation choice) validate
  shape first (`invalid argument` on bad shape), then
  answer `unsupported operation` — never vacuous success,
  including for null.
- **Scoping/validation**: contexts/userContexts optional
  non-empty, mutually exclusive; timezone/locale/
  orientation/screenSettings require a scope; unknown
  context = `no such frame`, unknown user context =
  `no such user context`; value shapes validated per
  command.
- Worker `navigator.language(s)` added (same cell);
  previously absent.

Dispatch after: **58/69 commands known** (48 + 10), 24/24
events. Emulation 10/14 known = 4 real (touch,
orientation, screenSettings, UA) + 2 partial (timezone,
locale) + 4 explicit unsupported. The 1b four
(geolocation, mediaFeatures, network, scripting) stay
`unknown method`.

## 2. Gate

`raw-m249-emulation.mjs` 8/8 on the final binary: (1)
three-layer precedence + null-reset fallback, (2)
required-scope + spec errors, (3) timezone moves `Date`
in the target tab and NOT the other tab (cross-tab
isolation), offset/unknown rejected, (4) locale to
navigator + Accept-Language observed at a local server,
(5) UA to navigator + wire header + worker, (6)
touch/orientation/screenSettings readable + orientation
change event, (7) four unsupported + 1b unknown, (8) old
surface (setViewport) + session cleanup.
Negctl M248 (`f6046aa7`): 0/8.
Real client `puppeteer-m249-emulation-bidi.mjs` 4/4:
emulateTimezone, emulateLocale, setUserAgent,
setViewport (orientation always sent, touch conditional).

## 3. Suites

Battery default 2165/1 as-run, effective 2166/0: the one
failure was the stale worker-navigator pin (language/
languages absent) compiled before the pin edit landed;
isolated rerun of that test file 10/10 green
(`rerun-worker-navigator-battery.log`). Realtext 2188/0,
nodefault 2166/0, stub 89/0, TND 104/47 exit 101
canonical set, fuzz 2000/0, M11 style+geometry ok.
Binary shas stable pre/post battery: debug `443811ea`,
release `3a95b4c9`. Gates M242/M243/M244/M245/M246/M248
all exit 0 on the final binary; M249 raw 8/8, Puppeteer
4/4, negctl M248 0/8.
Regressions 441/445 as-run, effective 443/445: two
modern-probe external timeouts (CDP+BiDi, exit 124) and
two worker-navigator stale pins (check 11, same class as
battery), both rerun green 18/18 after the pin update.
Raw 17/17, Gate3 23/23. Jscompat BiDi 149 + both 6;
CDP as-run truncated at 70 (ok:false, no failures),
isolated rerun 149/149 ok — effective 149+149+6.

## 4. Known-fast

Median 25.0 ms in the regression first-use run
(runs 25/26.6/24.5/24.9/25.3), pin 50 unmoved.

## 5. Deviations / pin changes

- Stale pins updated to spec (worker navigator language/
  languages now exist via the locale cell): battery
  `worker_navigator_absent_members_are_undefined` and
  regression check 11 in both worker-navigator scripts.
  Recorded, not weakened — the new pins assert presence
  and consistency.
- `viewportMeta` unsupported is an implementation choice,
  not a spec-text obligation (recorded in plan).
- Accept-Language only while a locale override is set.
- CDP/BiDi interplay: a CDP timezone/touch set after a
  BiDi set wins until the next BiDi set or navigation
  setup re-apply; store reset clears only store-owned
  values.

## 6. Honest remainders

- Timezone Date-only (Intl/Temporal system zone), IANA
  names only.
- Locale without Intl; no Accept-Language by default.
- UA/locale headers not on module-script fetch,
  worker fetch, CSP report, auth-retry, warming paths
  (same class as M245 extra-headers remainder).
- Orientation angle always 0; lock still rejects.
- Screen settings is the screen=viewport model, not a
  physical display; viewport resize itself stays global
  engine (pre-existing leak, untouched per plan clause —
  the store did not require moving it).
- 1b: geolocation (API absent), mediaFeatures (2/29
  honest + global state), network (WS tail), scripting
  (global flag) — separate milestone.

## 7. Parent verdict

DONE, parent-verified 2026-12-26. Parent recount: battery
default 2165/1 as-run (stale worker-navigator pin,
isolated rerun green, effective 2166/0), realtext 2188/0,
nodefault 2166/0, stub 89/0, TND 104/47, tree binary
debug 443811ea. Parent re-ran raw BiDi gate 8/8; negctl
M248 0/8; Puppeteer-BiDi client 4/4 builder. Parent
first-use median 25.7 ms ok:true pin unmoved. Regressions
effective 443/445 (2 modern-probe external timeouts),
raw 17/17, Gate3 23/23, jscompat 149+149+6 effective.
Dispatch 58/69 known, emulation 4 real + 2 partial +
4 explicit unsupported, 1b four unknown. Remainders §6
accepted.
