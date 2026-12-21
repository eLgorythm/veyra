# M97 Evaluation — Puppeteer pin upgrade 25.16.0 → 25.18.1 + gate re-runs

Milestone M97 upgrades the BiDi test client's `puppeteer-core`
pin from exact `25.16.0` to exact `25.18.1` (the newest 25.18
patch) and re-runs the gates touching the four 25.18 changes.
Driver-side only: zero engine-code changes. It is the third
and last step of El's "Selesaikan semua" chain (M95
`Element.style`, M96 exception surfacing, M97 this
milestone). M79 stays parked, Bab IV stays excluded.

## 0. Audit (parent, 2026-11-19)

See `docs/M97_PLAN.md` §0 for the parent audit. Verified
again by the builder before touching anything:

- **The pin:** `crates/veyra-bidi/tests/client/package.json`
  pinned `"puppeteer-core": "25.16.0"` (exact, no caret);
  `package-lock.json` pinned it too; installed
  `node_modules/puppeteer-core` reported 25.16.0. Every
  BiDi gate/diag/probe script resolves puppeteer-core from
  this one `node_modules` — the upgrade moves them all
  together. CDP scripts use playwright-core 1.65.0, untouched.
- **The target:** newest 25.18 patch, minimum 25.18.1 (the
  version with the reload fix). Research:
  `hidden_files/research-2026-11-18-puppeteer-25.18-boa-0.22.md`.
  `npm view puppeteer-core versions` returns
  `['25.18.0', '25.18.1']` — **25.18.1 is the newest 25.18
  patch**; no 25.18.2 exists at build time.
- **The four 25.18 changes touching Veyra areas** (each
  verified in the vendored 25.18.1 code AND diffed against
  the backed-up 25.16.0 tree, `~/workspace/m97-logs/
  node_modules-25.16.0/`):
  - (a) `RemoteException` for BiDi (#15748) — NEW in 25.18:
    `createRemoteExceptionFromLogEntry` (`bidi/util.js`),
    used at `bidi/Frame.js:247` (emits `PageEvent.Exception`)
    and `bidi/Realm.js:341`. Zero matches in 25.16.0.
    Veyra already returns `exceptionDetails` in
    `script.evaluate`; M96 adds the `log.entryAdded`
    exception event. The M96 gate scripts are the first
    check, re-run here.
  - (b) `page.reload()` over BiDi waits for the new document
    (#15746, 25.18.1) — `bidi/Page.js:328`: `Promise.all([
    this.#frame.waitForNavigation({ ...options,
    ignoreSameDocumentNavigation: true }),
    this.#frame.browsingContext.reload(...) ])`, plus an
    `options.signal?.throwIfAborted()` up front. 25.16.0
    called `waitForNavigation(options)` WITHOUT
    `ignoreSameDocumentNavigation` and had NO signal check.
  - (c) `goBack()`/`goForward()` over BiDi honour
    AbortSignal (#15801) — `bidi/Page.js:833` (`#go`):
    `options.signal?.throwIfAborted()` plus
    `AbortSignal.any([options.signal, controller.signal])`
    passed into `waitForNavigation`. 25.16.0's `#go` built
    its own controller and passed ONLY `controller.signal`
    — the caller's signal was ignored entirely.
  - (d) cookie `expiry` sent as integer (#15805) —
    `convertCookiesExpiryCdpToBiDi` (`bidi/Page.js:1020`)
    now returns `Math.floor(expiry)`. 25.16.0 returned the
    value unchanged (`[undefined, -1].includes(expiry) ?
    undefined : expiry`). Veyra reads it with
    `Value::as_u64` (`dispatch.rs:1427`); a float silently
    fell to a session cookie, and `cookies()` reports the
    stored expiry back as integer seconds (`dispatch.rs:
    1282–1285`, omitted for session cookies).
- **`page.route()` STILL does not exist in 25.18.1** — 0
  matches in `bidi/Page.js` and `cdp/Page.js`, same as
  25.16.0 (proven by grep at M89). Not a task; a note for
  the intercept follow-ups only.

## 1. What shipped

### 1.1 The pin: 25.16.0 → 25.18.1, exact

`npm install puppeteer-core@25.18.1 --save-exact` inside
`crates/veyra-bidi/tests/client/` (log:
`~/workspace/m97-logs/npm-install-exact.log`). The first
`npm install` (without `--save-exact`) wrote a caret range
(`^25.18.1`); the builder re-ran with `--save-exact` to
preserve the exact-pin convention the repo has used since
M22. Result, verified:

- `package.json`: `"puppeteer-core": "25.18.1"` (exact;
  diff vs the backed-up 25.16.0 file is exactly that one
  line).
- `package-lock.json`: `"puppeteer-core": "25.18.1"`
  (exact, same diff shape).
- `npm ls puppeteer-core` → `puppeteer-core@25.18.1`;
  installed `node_modules/puppeteer-core/package.json`
  reports `25.18.1`.
- The 25.16.0 tree is recoverable at
  `~/workspace/m97-logs/node_modules-25.16.0/` (32M, full
  copy, version re-verified as 25.16.0) plus the 25.16.0
  `package.json` / `package-lock.json` copies in the same
  directory. The backup is kept until the parent
  verification passes.

### 1.2 Gate edits (test scripts only — no engine code)

**`puppeteer-traverse-history-bidi.mjs` — steps 11 + 12
(new, M97).** The plan's candidate script fits: it is the
navigation-family script (M57), and it ends on the pushed
C2 entry — the ideal launch point for a reload. Step 11
(`page.reload()`): sets a `window.__beforeReload` marker,
reloads with a 10 s timeout, and asserts the reload
returns a response, the title/marker are the C page's
(`Page C` / `C-js`), the marker is GONE (a fresh document
re-ran the script), history state `C2` survives, and
`history.length` is unchanged (5); then reloads with an
already-aborted signal and asserts an abort error and an
unchanged title. Step 12 (AbortSignal): `goBack()` and
`goForward()` each with an already-aborted signal must
throw an abort error and leave title/state untouched. The
script's summary count moves `steps: 10` → `steps: 12`.
No new script was needed — the suite stays at 95.

**`puppeteer-contexts-bidi.mjs` — step 4 (new, M97).**
The plan required the gate to assert a cookie with expiry
persists WITH the right expiry, not merely that setCookie
succeeds. New step 4 (the old step 4, context close,
becomes step 5): `ctxA.setCookie` with
`expires: Date.now() / 1000 + 3600` (a float, the natural
caller form), then `ctxA.cookies()` must show the `timed`
cookie with `expires` within 3 s of the requested value,
and `page.cookies()` must agree exactly. Under 25.16 the
float would have reached Veyra, failed `as_u64`, and the
cookie would have come back a session cookie
(`expires: -1`) — the assertion discriminates the two
pins. The stdout summary (`{ok: true}`) is unchanged; the
Rust integration test `puppeteer_contexts_flow` parses it.

No other gate script was modified. The M96 exception
gates, M62 cache, M38/M67 input, and M60/M61 intercept
gates are re-run as-is.

## 2. Deviations from the plan (found during the build)

### 2.1 Gate 1 FAILS on 25.18.1 — Veyra never emits `browsingContext.navigationCommitted` (the one finding)

The plan expected the named gates to pass on the new pin.
They do not — not because of any of the four 25.18
changes, but because of a fifth, unlisted 25.18 change in
`Frame.#waitForNavigation` (see §6 Gate 1 for the full
bisect): 25.18.1 gates every navigation wait behind a
`browsingContext.navigationCommitted` event, and Veyra
never emits that event (0 matches in
`crates/veyra-bidi/src/`). Every `page.goto` / `reload` /
`goBack` / `goForward` over BiDi hangs to the navigation
timeout; `page.evaluate` and raw-WS BiDi still work.

**Named follow-up (not built here — plan §1 forbids
engine-code changes in M97): `browsingContext.
navigationCommitted`.** Emit the event when a navigation
commits, with `{context, navigation: <loader id>, url}`:
Puppeteer's `Navigation` handler
(`bidi/core/Navigation.js:103`) ignores the event when
`info.navigation === null` and otherwise records the
commit; Veyra already mints a loader id per navigation
(it is the `navigation` value on `navigationStarted`,
dispatch.rs:2404) and emits `navigationStarted` at
dispatch.rs:2987, so the commit event belongs next to
that emission point (or at the navigate-response commit).
Until that follow-up lands, the pin cannot go green: the
repo's BiDi gates are red on 25.18.1 and green on
25.16.0. The pin files stay at 25.18.1 (the upgrade is
the milestone's work product) with the 25.16.0 backup
kept at `~/workspace/m97-logs/node_modules-25.16.0/` —
reverting is one `npm install puppeteer-core@25.16.0
--save-exact` away; the decision belongs to the parent.

### 2.2 The two new gate assertions are proven to discriminate — on the old pin

The reload-signal and cookie-expiry assertions were
designed to pass on 25.18.1 and fail on 25.16.0. The
bisect ran them on the OLD pin and both failed exactly
as designed (reload: `expected an abort error, got ""`;
expiry: `expires: -1, session: true`). They could not
be observed passing on the NEW pin because §2.1 blocks
every navigation first. They are not weakened or
removed; they wait for the follow-up.

## 3. Deliberate deviations from Chrome / the spec

None introduced by M97. The pin upgrade changes no Veyra
behaviour; the two gate edits assert Puppeteer 25.18.1
client behaviour against the existing Veyra server.

## 4. Tests

- **Gate scripts touched (M97):**
  `puppeteer-traverse-history-bidi.mjs` (+2 steps: reload,
  AbortSignal — 12 steps total),
  `puppeteer-contexts-bidi.mjs` (+1 step: cookie expiry —
  5 steps total). No engine tests added or changed: a pin
  upgrade changes no engine code, so the battery counts
  must match the M96 parent anchors exactly.
- **Gate scripts re-run as-is (Gate 1):**
  `puppeteer-network-cache-bidi.mjs` (M62),
  `puppeteer-input-bidi.mjs` (M38/M67),
  `puppeteer-network-intercept-bidi.mjs` +
  `puppeteer-network-response-bidi.mjs` +
  `puppeteer-network-route-bidi.mjs` (M60/M61),
  `puppeteer-exceptions-bidi.mjs` (M96, change (a)),
  `cdp-exceptions.mjs` (M96, CDP side).

## 5. What was NOT built (non-goals, per the plan)

- No engine-code change (a Veyra bug found here is a
  named follow-up, not a fix — one was found: missing
  `browsingContext.navigationCommitted`, §2.1).
- No Playwright pin change (1.65.0 stays), no Boa change
  (0.22.0 stays), no 25.19+.
- No rewrite of historical eval docs' version mentions
  (BIDI_EVALUATION.md §2.1/§4.1 describe their era).
- No change to the diag scripts or their verdict logic.

## 6. Gate results

### Gate 1 — the pin + the touched areas — FAILS on the new pin (one root cause, bisected)

**The pin itself is done and verified:** `npm ls
puppeteer-core` → `puppeteer-core@25.18.1`; `package.json`
+ `package-lock.json` agree on exact `"25.18.1"`;
installed `node_modules/puppeteer-core/package.json`
reports `25.18.1`. The 25.16.0 tree is backed up at
`~/workspace/m97-logs/node_modules-25.16.0/` (version
re-verified) with the 25.16.0 `package.json` /
`package-lock.json` copies.

**The named gates on 25.18.1 — all 8 BiDi scripts exit 1,
the CDP script exits 0:**

| script | 25.18.1 | failure |
|---|---|---|
| `puppeteer-traverse-history-bidi` (edited, steps 11+12) | exit 1 | `Navigation timeout of 10000 ms exceeded` at the first `page.goto` |
| `puppeteer-contexts-bidi` (edited, step 4) | exit 1 | same, first `page.goto` |
| `puppeteer-network-cache-bidi` (M62) | exit 1 | same |
| `puppeteer-input-bidi` (M38/M67) | exit 1 | same |
| `puppeteer-network-intercept-bidi` (M60) | exit 1 | same |
| `puppeteer-network-response-bidi` (M61) | exit 1 | same |
| `puppeteer-network-route-bidi` (M61) | exit 1 | same |
| `puppeteer-exceptions-bidi` (M96, change (a)) | exit 1 | same |
| `cdp-exceptions` (M96, CDP side) | exit 0 | — |

Logs: `~/workspace/m97-logs/gate1-*.log`.

**Root cause — Veyra never emits
`browsingContext.navigationCommitted`, and Puppeteer 25.18
now waits for it.** `Frame.#waitForNavigation`
(`bidi/Frame.js:382` in 25.18.1) gates the load wait behind
`fromEmitterEvent(this.browsingContext,
'navigationCommitted').pipe(first(), ...)`; the event is
emitted by `BrowsingContext` (`bidi/core/
BrowsingContext.js:205`) ONLY from the wire event
`browsingContext.navigationCommitted`. Veyra emits
`navigationStarted`, `domContentLoaded`, `load`,
`historyUpdated` — but `navigationCommitted` has ZERO
matches in `crates/veyra-bidi/src/`. So every
`page.goto` / `reload` / `goBack` / `goForward` over BiDi
hangs until the navigation timeout. `page.evaluate` still
works (the traverse script reaches "1 fresh length is 1
OK" before the first goto), and the raw-WS BiDi tests
pass — the server is fine; only the 25.18.1 client path
hangs. `Page.goto` itself is byte-identical between the
pins (diff exit 0); the change is entirely inside
`Frame.#waitForNavigation` (plus the `ignoreSameDocument-
Navigation` / `fromAbortSignal` plumbing around it).

**Bisect (plan §2) — old pin vs new pin, same scripts:**

- Traverse script on the OLD pin (25.16.0 backup swapped
  in, `bisect-old-pin-traverse.log`): passes steps 1–10
  AND the new step-11 reload assertions (response,
  fresh document, state survives), failing ONLY at the new
  reload-with-aborted-signal assertion (`expected an abort
  error, got ""`) — exactly as designed, since 25.16.0
  has no `throwIfAborted` in `reload`. This proves the
  reload assertions test 25.18 behaviour and that
  navigation works on the old pin.
- Contexts script on the OLD pin
  (`bisect-old-pin-contexts.log`): passes steps 1–3,
  failing ONLY at the new step-4 expiry assertion:
  `expected timed expires ≈ 1795106380.633, got
  {..., "expires": -1, "session": true}` — the float
  expiry fell to a session cookie, exactly the
  discriminator §0(d) predicted. This proves the expiry
  assertion tests 25.18 behaviour and that navigation
  works on the old pin.

**Attribution:** driver-side behaviour change (25.18
requires `navigationCommitted`) exposing a Veyra gap
(the event was never implemented). It is a Veyra bug —
the follow-up is named in §2, not fixed here (plan §1:
no engine-code changes in M97).

**What could NOT be checked on the new pin (blocked by
the same root cause):** the reload wait itself, the
AbortSignal goBack/goForward assertions, the cookie
expiry persistence, and change (a) (`RemoteException` /
`pageerror` on the M96 gates) — all of them need a
working `page.goto` first. The new assertions are proven
to discriminate on the old pin (above); they will be
re-run after the follow-up lands.

### Gate 2 — battery (builder)

M96 parent anchors in parentheses. **FAILS on the new
pin, entirely and only through the 3 Puppeteer
integration tests** — every other test passes; there is
no engine regression (zero engine-code changes in M97).

- default **1420/3** (1423/0).
- real-text **1440/3** (1443/0).
- no-default **1420/3** (1423/0).
- stub **52/0** (52, unchanged).
- true-no-default **73/47** (73/47; failure-set diff vs
  M96 **EMPTY**).
- fuzz **2000/2000**, slowest 33,511 µs (#0).
- M11 style ✓ + geometry ✓.
- Cross-check **4405/56** (4414/47).

The 3 failures are the same test in all three phases:
`puppeteer_flow`, `puppeteer_contexts_flow`,
`puppeteer_locate_nodes_flow` (`crates/veyra-bidi/tests/
integration.rs`) — each spawns a Puppeteer script that
does a `page.goto`, which hangs on
`navigationCommitted` (battery log excerpts: all three
panic with `Navigation timeout ... exceeded`). The
raw-WS counterparts (`raw_bidi_flow`,
`raw_bidi_locate_nodes_flow`) PASS in the same run —
again, server fine, 25.18.1 client path hung. Battery
run: 15:40:01–15:52:02 UTC, exit 101 (the 3 failures).

### Gate 3 — regressions + raw + gate3 (builder) — FAILS on the new pin, same single root cause

- Regressions **67/95** (M96 parent: 95/95). All 28
  failures are `bidi:puppeteer-*.mjs` scripts — every
  Puppeteer-over-BiDi script in the suite — each failing
  with a navigation timeout (29 log files contain
  "Navigation timeout", including the probe below). Every
  CDP/Playwright script passes, including both M96
  exception gates' CDP half.
- Raw **9/9** (unchanged — raw scripts are CDP/raw-WS,
  no Puppeteer client).
- Gate 3 **14/23** (M96 parent: 23/23). All 9 failures
  are `bidi:puppeteer-*.mjs` network/form scripts, each a
  navigation timeout.
- Modern probes: CDP **11/11** `firstFailure: null`
  (unchanged). BiDi: the runner counts
  `puppeteer-modern-probe-bidi.mjs` as "passed" only
  because the probe exits 0 by design — in substance ALL
  11 sites failed at `goto` with `Navigation timeout of
  60000 ms exceeded`. Notably the pages DID load
  server-side (react.dev: 54/54 network responses,
  pageErrors recorded via the M96 surfacing) — the
  navigation succeeds; only Puppeteer's wait hangs.
- Old probe: 2/3 null in-suite (Wikipedia screenshot hit
  the known 10 s font-wait timeout on debug, goto 8,968
  ms passed) → release + 30 s proof run **3/3 null**
  (`~/workspace/m97-logs/old-probe-proof.log`, diff-
  verified proof copy, deleted after). The known
  environmental flake, not an M97 signal.

No other failure mode appears anywhere in Gate 3: every
failure is a navigation timeout, and every passing
script is one that never calls a Puppeteer navigation
wait. The suite is 95 scripts (no new script was added —
the reload assertions went into the existing traverse
script, per the plan).

## 7. Parent verification (2026-11-19 ~23:30–2026-11-20 00:21 WIB)

### 7.1 The mechanism — verified from the vendored code, not from the eval's word

- `grep -rn navigationCommitted crates/veyra-bidi/src/` → **0 matches**. Veyra never emits the event.
- 25.18.1 `Frame.js` (`#waitForNavigation`): the load wait pipes through `fromEmitterEvent(this.browsingContext, 'navigationCommitted').pipe(first(), ...)` with the comment "Wait for the commit before the lifecycle events." — the navigation wait cannot proceed without the event.
- 25.18.1 `BrowsingContext.js`: the `navigationCommitted` emitter fires ONLY from the wire event `browsingContext.navigationCommitted`.
- 25.16.0 (backup tree): **0 matches** for `navigationCommitted` in both `Frame.js` and `BrowsingContext.js` — the requirement is genuinely new in 25.18, not a behaviour Veyra ever satisfied.
- Veyra mints the loader id the event needs: `navigationStarted` is emitted at dispatch.rs:2987 with `"navigation": loader_id` (:2992); the same id is the `navigation` value on the navigate/reload responses (:1616/:1892). The follow-up's shape (§2.1) is buildable from existing state.

### 7.2 Gate 1 — parent, independent

- Traverse script on the **new pin**: exit 1, `Navigation timeout of 10000 ms exceeded` at the first `page.goto` — after the evaluate-only step 1 passes ("1 fresh length is 1 OK"), proving `evaluate` works and only the navigation wait hangs.
- `cdp-exceptions.mjs`: **35/35 exit 0** (CDP side untouched).
- **Bisect re-run by the parent** (25.16.0 backup swapped in with `cp -r`, swapped back and version re-verified 25.18.1 after): traverse on the old pin passes steps 1–11 (reload assertions: fresh document, state survives, `history.length` unchanged) and fails ONLY at the new reload-with-aborted-signal assertion (`expected an abort error, got ""`); contexts on the old pin fails ONLY at the new expiry assertion (`expires: -1, session: true`). Both new assertions are proven to discriminate on the old pin — by the parent's own runs, not just the builder's logs. (First swap attempt's `cp -a` failed on ownership preservation and broke the `&&` chain, so the traverse bisect was re-run with `cp -r` — a tooling note, not a result change.)

### 7.3 Gate 2 — battery (parent, full clean run 23:32:08–23:44:01 WIB)

Default **1420/3**, real-text **1440/3**, no-default **1420/3**, stub **52/0**, TND **73/47** (failure-set diff vs M96 **EMPTY**), fuzz **2000/2000** (slowest 13,371 µs #0), M11 style ✓✓ + geometry ✓✓, cross-check **4405/56** — an **exact match** with the builder on every tally. The 3 failures in each phase are the same three Puppeteer integration tests (`puppeteer_flow`, `puppeteer_contexts_flow`, `puppeteer_locate_nodes_flow`), each a `Navigation timeout`. No engine regression: zero engine-code changes in M97, and the raw-WS counterparts pass in the same run.

### 7.4 Gate 3 — regressions / raw / gate3 / probes (parent, exact match with the builder)

Regressions **67/95** — all 28 failures are `bidi:puppeteer-*.mjs` (every Puppeteer-over-BiDi script in the suite), each a navigation timeout; every CDP/Playwright script passes. Raw **9/9**. Gate 3 **14/23** — all 9 failures are the BiDi puppeteer network/form scripts. Modern probes: CDP **11/11** `firstFailure: null`; BiDi substantively red (the runner counts it "passed" on exit code only — react.dev shows `firstFailure: {step: "goto", error: "Navigation timeout of 60000 ms exceeded"}`; the pages DO load server-side, 54/54 network responses, pageErrors recorded via the M96 surfacing — the navigation succeeds, only Puppeteer's wait hangs). Old probe **2/3** null in-suite (Wikipedia screenshot hit the known 10 s font-wait timeout on debug; goto 9,720 ms passed) → parent's own release+30 s proof run **3/3 null** (Wikipedia goto 4,953 ms, screenshot 606 ms; proof copy diff-verified, deleted after). No second failure mode appears anywhere: every failure is a navigation timeout, and every passing script is one that never calls a Puppeteer navigation wait.

### 7.5 Adjudication — §2.1 accepted; M97 is RED, not green

- The §2.1 finding is **correct and complete**: a fifth, unlisted 25.18 change (`Frame.#waitForNavigation` waiting on `navigationCommitted`) exposes a real Veyra gap — the event was never implemented, and the W3C BiDi spec requires it. It is a Veyra bug, not a Puppeteer bug and not a test bug.
- The follow-up is **named, scoped, and buildable**: emit `browsingContext.navigationCommitted` with `{context, navigation: <loader id>, url}` at commit time, next to the `navigationStarted` emission (dispatch.rs:2987) or at the navigate-response commit. It is NOT built here — the plan forbids engine changes in M97, and the parent agrees: the pin upgrade's job was to surface exactly this kind of gap, not to smuggle the fix.
- The two new gate assertions are **kept as-is** (not weakened, not removed): both are proven discriminators on the old pin, and they will be re-run after the follow-up lands.
- **Verdict: M97 is RED.** The pin upgrade is done and verified (exact 25.18.1 in `package.json` + `package-lock.json`, `npm ls` agrees, 25.16.0 tree backed up at `m97-logs/node_modules-25.16.0/`), the four 25.18 changes are verified in the vendored code, and the two new assertions are proven — but the BiDi gates cannot go green until `navigationCommitted` lands. The chain "Selesaikan semua" (M95 → M96 → M97) ends here: M95 and M96 are green, M97 closes red with one named follow-up. The pin stays at 25.18.1 (reverting would hide a real spec gap and throw away the proven assertions); the 25.16.0 backup is kept until the follow-up's gates pass.
