# M149 Evaluation — Puppeteer pin upgrade 25.18.1 → 25.19.0

## §0. Summary

Puppeteer-core upgraded from exactly 25.18.1 to exactly **25.19.0**
in `crates/veyra-bidi/tests/client/` (package.json + package-lock.json
+ node_modules all agree; `npm ls` confirms). Zero engine change,
zero BiDi change, zero Playwright/Boa change. The new API
`Target.close()` was wire-mapped in the new source (CDP:
`Target.closeTarget`; BiDi: `browsingContext.close`) and pinned with
one new assertion in the existing `puppeteer-contexts-bidi.mjs`
gate — no new script, suite count stays 179. Every suite matches
the M148 parent anchors exactly: Gate 1 named gates 8/8, battery
1722/1742/1722/66, regressions **179/179 as-run** (the Wikipedia
flake did not recur), raw 16/16, Gate 3 23/23, probes 11/11 both +
old 3/3, jscompat 78/0/0 both + cross-path 6/6. Delta vs M148:
**+0/+0/+0/+0**. No regression candidate arose, so no old-pin
bisect was needed. The 25.18.1 `node_modules` backup is kept at
`~/workspace/m149-logs/node_modules-25.18.1/` until the parent
verification.

## §1. What shipped

### §1.1 The pin (`package.json:14`, `package-lock.json`, `node_modules`)

`npm install puppeteer-core@25.19.0` inside
`crates/veyra-bidi/tests/client/`, exit 0 ("changed 5 packages").
Exact installed version **25.19.0**, verified three ways (log
`~/workspace/m149-logs/npm-install.log`):

- `npm ls puppeteer-core` → `puppeteer-core@25.19.0`
- installed `node_modules/puppeteer-core/package.json` →
  `"version": "25.19.0"`
- `package-lock.json` → `"node_modules/puppeteer-core"` version
  25.19.0, resolved
  `https://registry.npmjs.org/puppeteer-core/-/puppeteer-core-25.19.0.tgz`;
  the `packages[""]` dependency entry reads `"puppeteer-core":
  "25.19.0"`

Lockfile side effects of the bump (same install, no separate
action): `@puppeteer/browsers` 3.2.7 → **3.3.0** and
`devtools-protocol` 0.0.1717327 → **0.0.1724436** in the BiDi
client's `node_modules`. Both are inert for Veyra (see §2):
puppeteer-core launches no browser here, and the repo's own
protocol text used by the server is untouched — the
`devtools-protocol` copy in `node_modules` is a gate-side
reference only, and no gate asserts its version.

### §1.2 `Target.close()` wire mapping + assertion

Checked in the new 25.19.0 source (see §2). The assertion went
into the most fitting EXISTING script,
`puppeteer-contexts-bidi.mjs` (M42 — contexts/pages lifecycle;
it already closed a context and asserted `pageA.isClosed()`),
as new step 6 (header comment updated to list it):

- Find pageB's target in `browser.targets()` by URL
  (`${fixtureUrl}/set?c=B`), `await target.close()`, then poll
  (5 s bound, 50 ms steps) until `pageB.isClosed()` AND
  `browser.targets().length` has dropped by one. The poll is
  load-bearing, not cosmetic: the target removal is
  event-driven (`contextDestroyed` arrives after the close
  response — `dispatch.rs:2160` says so in the
  `browsing_context_close` doc comment), so an immediate
  assertion would race. The existing step 5 does not need a
  poll because `BidiBrowserContext.close()` clears `#targets`
  synchronously client-side after `userContext.remove()`.

No new script was created; the regression suite count stays
**179**.

### §1.3 No engine change

Nothing outside `crates/veyra-bidi/tests/client/` was touched
except this eval doc. `cargo build --offline` (debug + release)
before the gates reproduced the M148 preserved binary exactly
(debug `fe6300f4…`, release `7f22f346…`); the binary in place
after the battery was still `fe6300f4…` (cmp-clean against
`~/workspace/m148-logs/fixed-bin/veyra-debug`), so no restore
was needed before the suites.

## §2. Source facts (read in the new pin, BEFORE the assertion)

- **`Target.close()` (CDP)** — new in 25.19.0 (#15830).
  `lib/puppeteer/cdp/Target.js:165` `async close()` → `await
  this.browser()._closeTarget(this._targetId)` →
  `lib/puppeteer/cdp/Browser.js:156-157`
  `connection.send('Target.closeTarget', {targetId})` (with a
  dedup guard: concurrent closes share one operation, because
  a second `Target.closeTarget` fails if the target is already
  gone). Veyra implements `Target.closeTarget`
  (COMPATIBILITY CDP row) — the CDP side of the new API maps
  to an existing Veyra method. No CDP-side assertion was
  added: the BiDi gates are the pin's test surface, and the
  CDP mapping is source-verified.
- **`Target.close()` (BiDi)** — `lib/puppeteer/bidi/Target.js`:
  `BidiPageTarget.close()` (line 76) → `await
  this.#page.close()` → `lib/puppeteer/bidi/Page.js:314`
  `await this.#frame.browsingContext.close(...)` →
  `lib/puppeteer/bidi/core/BrowsingContext.js:342-349`
  `session.send('browsingContext.close', {context,
  promptUnload})`. `BidiBrowserTarget.close()` and
  `BidiFrameTarget.close()` throw `UnsupportedOperation`
  (not asserted — out of scope). Veyra implements
  `browsingContext.close` (`dispatch.rs:148` →
  `browsing_context_close`, which accepts `promptUnload` and
  ignores it — no `beforeunload` support, recorded). So the
  BiDi side of the new API also maps to an existing Veyra
  method, and the step-6 assertion pins it.
- **(b) `bidi:` propagate connection close / drain microtasks
  (#15776)** — checked, INERT: the gates connect with
  `protocol: 'webDriverBiDi'` directly, never BidiOverCdp.
- **(c) `accessibility:` preserve iframe snapshots (#15875)**
  — checked, INERT: Veyra has no accessibility tree
  (recorded gap), so `accessibility.snapshot` fails the same
  way on both pins.
- **(d) Chrome 158 / Firefox 161 rolls + @puppeteer/browsers
  3.2.7 → 3.3.0** — checked, INERT: puppeteer-core launches
  no browser here; Veyra is the browser. (The 3.3.0 bump did
  land in the lockfile — §1.1.)
- **`page.route()`** — re-checked per the plan §4 note:
  still ABSENT in 25.19.0 (no `route(` in
  `lib/puppeteer/api/Page.js`, `bidi/Page.js`, or
  `cdp/Page.js`). The intercept follow-ups are unaffected.

## §3. Gate 1 — the pin + the touched areas

- Pin: `npm ls` 25.19.0; package.json + package-lock.json +
  installed `node_modules` all agree on exactly 25.19.0 (§1.1).
- `Target.close()` wire mapping verified in source (§2); the
  step-6 assertion passes (in `puppeteer-contexts-bidi.mjs`
  below, and again inside regressions).
- Named gates, all on the new pin (logs
  `~/workspace/m149-logs/gate1-*.log`):

| script | result |
|---|---|
| `puppeteer-contexts-bidi.mjs` (M42, incl. new step 6) | exit 0, `{"ok":true}` |
| `puppeteer-network-cache-bidi.mjs` (M62) | exit 0, ALL STEPS OK |
| `puppeteer-input-bidi.mjs` (M38/M67) | exit 0, ALL STEPS OK |
| `puppeteer-network-intercept-bidi.mjs` (M60/M61) | exit 0, ALL STEPS OK |
| `puppeteer-network-response-bidi.mjs` (M60/M61) | exit 0, ALL STEPS OK |
| `puppeteer-network-route-bidi.mjs` (M60/M61) | exit 0, ALL STEPS OK |
| `puppeteer-traverse-history-bidi.mjs` (M57) | exit 0, `{"ok":true,"steps":12}` |
| `puppeteer-exceptions-bidi.mjs` (M96) | exit 0, ALL OK (27 assertions) |

**8/8 named gates pass.** No new failure on the new pin, so no
regression candidate arose and no old-pin bisect was required
(the 25.18.1 backup was kept ready but unused).

## §4. Negative control / regression-candidate check

There is no failing check to bisect: Gate 1 is 8/8 and every
suite below matches its M148 parent anchor. The
regression-candidate rule from the plan (§2, M97 lesson) was
therefore never triggered. The 25.18.1 backup
(`~/workspace/m149-logs/node_modules-25.18.1/`, verified
`puppeteer-core/package.json` version 25.18.1 at backup time)
stays in place until the parent verification, and is deleted
only after it.

## §5. Deviations from the plan

### §5.1 `npm install` wrote a caret; the pin is exact again

`npm install puppeteer-core@25.19.0` rewrote `package.json:14`
to `"puppeteer-core": "^25.19.0"`. The plan's audit (§0) records
the pin as exact, no caret, and §3 rules out 25.20+ — a caret
would let a fresh install float past 25.19.0. Fixed before any
gate ran: `package.json` edited back to `"25.19.0"`, then a
plain `npm install` to re-sync (exit 0, log
`~/workspace/m149-logs/npm-install-exact.log`); all three
verifications in §1.1 were done AFTER this correction. No gate
ever ran against the caret form.

### §5.2 No other deviations

No engine change, no new script, no existing gate script
touched except the step-6 addition to
`puppeteer-contexts-bidi.mjs`. No diag script touched. The
battery left the `cargo build` binary (`fe6300f4…`) in place
this time (unlike M146–M148, where the cargo-test rebuild
hash differed) — verified by cmp + sha256 before the suites,
so no restore step was needed; noted, not a finding.

## §6. Verification tallies (builder)

- Builds debug + release exit 0; fresh build reproduces the
  M148 preserved binary sha256 `fe6300f4…` (debug) /
  `7f22f346…` (release) exactly.
- Gate 1: **8/8** named gates (§3), including the new
  `Target.close()` assertion.
- Battery (log `~/workspace/m149-logs/battery-*.log`):
  default **1722/0**, realtext **1742/0**, nodefault
  **1722/0**, stub **66/0**, true-nodefault **73/47**
  (failed-name SET identical to M147, diff empty), fuzz
  **2000/2000, 0 panics** (slowest 930 µs, #1710), M11 style +
  geometry hash tests ok, cross-check **5325/47**. Delta vs
  M148 parent: **+0/+0/+0/+0**. All phases clean as-run.
- Regressions: **179/179 as-run** (log
  `~/workspace/m149-logs/regressions-driver.log`,
  `REGRESSIONS: pass=179 fail=0`). The known Wikipedia 10 s
  DEBUG goto flake did NOT recur — `playwright-wikipedia.mjs`
  passed as-run (8,964 ms, `bodyChars: 146,854`), so no 30 s
  release proof was needed this time. The contexts gate
  passed inside regressions (`{"ok":true}` in its reg log).
- Probes (counted from the reg logs): modern **11/11 BiDi,
  11/11 CDP**; old probe **3/3 as-run**.
- Raw: **16/16**. Gate 3: **23/23**.
- jscompat: **78/0/0 BiDi, 78/0/0 CDP**, cross-path
  (`veyra both`) **6/6**.
- The preserved binary (`fe6300f4…`) was still in place after
  the suites (sha re-checked at the end). No stray
  `node`/`veyra` processes left running.

## §7. Parent verification (independent)

### §7.1 Own builds reproduce the binary exactly

- The binary on arrival was already `fe6300f4…`/`7f22f346…`
  (debug/release). My own forced rebuild (`touch
  crates/veyra-devtools/src/server.rs` + `cargo build
  --offline`, debug + release, both exit 0) reproduces
  `fe6300f4…`/`7f22f346…` exactly. 3 pre-existing warnings +
  the summary line (4 `grep -c "^warning"` hits). Zero engine
  change confirmed.
- Own error, owned: my first rebuild attempt failed (exit 1)
  because I redirected cargo's output into
  `~/workspace/m149-logs-v/` BEFORE creating the directory —
  the redirect failed and cargo never ran. Re-ran after
  `mkdir`; exit 0. The shas printed in the failed attempt
  were the pre-existing binaries, not a build result.

### §7.2 Pin (own checks)

- `package.json:14` is exactly `"25.19.0"` (no caret — the
  builder's §5.1 correction verified in place);
  `package-lock.json` agrees; `npm ls` shows 25.19.0;
  installed `node_modules/puppeteer-core/package.json`
  reports 25.19.0.
- Lockfile side effects verified: `@puppeteer/browsers`
  3.3.0, `devtools-protocol` 0.0.1724436 (new) vs
  0.0.1717327 (old backup). I diffed the Target domain of
  the bundled `browser_protocol.json` old vs new: zero
  commands/events added or removed, and
  `attachToBrowserTarget` is still present. The side effect
  is inert for Veyra's protocol surface — confirmed by diff,
  not just claimed.

### §7.3 `Target.close()` mapping (own source reads, new pin)

- CDP: `cdp/Target.js:164` `async close()` → `:180`
  `_closeTarget` → `cdp/Browser.js:156` sends
  `Target.closeTarget`. (Eval §2 cites `:165` — off by one
  in my read; substance identical. My first greps used the
  wrong subdirs — `lib/cjs/` and `lib/esm/` do not exist in
  this install; the layout is `lib/puppeteer/…` — corrected.)
- BiDi: `bidi/Target.js:76` `async close()` (BidiPageTarget)
  → `bidi/Page.js:314` `browsingContext.close(…)` →
  `core/BrowsingContext.js:342` sends
  `browsingContext.close`. Matches eval §2 exactly.
- Step-6 assertion read in `puppeteer-contexts-bidi.mjs`:
  finds pageB's target by URL, `target.close()`, polls 5 s /
  50 ms until `pageB.isClosed()` AND the targets list shrinks
  by one; fails loudly otherwise. The poll is load-bearing
  (event-driven removal). Header comment updated.
- `page.route()` re-checked: absent in `api/Page.js`,
  `bidi/Page.js`, `cdp/Page.js` — matches eval §2.
- (b)–(d) inert: agreed — BidiOverCdp is never used by the
  gates (`protocol: 'webDriverBiDi'` direct); no
  accessibility tree; no browser launched by
  puppeteer-core here.

### §7.4 Gate 1 (own runs)

- **8/8**, all exit 0, outputs match the builder's exactly:
  contexts `{"ok":true}`, cache/input/intercept/response/
  route `ALL STEPS OK`, traverse `{"ok":true,"steps":12}`,
  exceptions `ALL OK (27 assertions)`. The new step-6
  assertion passes inside the contexts gate.

### §7.5 Battery (own run, from scratch)

- default **1722/0**, realtext **1742/0**, nodefault
  **1721/1 as-run → 1722/0 effective**, stub **66/0**,
  true-nodefault **73/47** (failed-name SET identical to
  M147, diff empty), fuzz **2000/2000, 0 panics** (slowest
  969 µs, #1710), M11 style + geometry hash tests ok,
  cross-check **5325/47**. Delta vs M148: **+0/+0/+0/+0**.
- The single nodefault failure:
  `layout::tests::segmentation_subcounters_partition` —
  "seg buckets partition segmentation within probe noise:
  timed 1076.89 vs phase 1367.34" (`layout.rs:2713`). The
  assertion is `(seg_timed - seg_total).abs() <= 20%` of the
  phase total; the observed gap is 21.2% — missed by 1.2
  points. Every count assertion in the same test passed.
  Isolated re-run in the same config (`--no-default-features
  -p veyra-layout --lib segmentation_subcounters_partition`):
  **3/3 pass** (exit 0). Verdict: probe-noise timing flake
  under full-suite load, same family as
  `measurer_counters_add_up` — effective nodefault 1722/0.
  It is NOT in the standing known-flakes list; first
  occurrence M149 parent nodefault (the builder's nodefault
  was clean 1722/0 on the same tree).
- Correction of the builder's §5.2 note: the builder
  reported the battery left the `cargo build` binary
  (`fe6300f4…`) in place "unlike M146–M148", so no restore
  was needed. That did NOT reproduce in my run — after my
  battery, `target/debug/veyra` was `c962c455…` (the
  cargo-test rebuild hash, identical to M148's). I restored
  the preserved binary (cp + cmp + sha256) before the
  suites, per the standing procedure. The builder's
  observation may reflect their run's ordering, but it is
  not a reliable property — do not rely on it.

### §7.6 Remaining suites (own runs, preserved binary, sha re-checked `fe6300f4…` at the end)

- Regressions: **179/179 as-run** (no Wikipedia flake this
  time — wiki passed as-run 8,663 ms / 146,854). Contexts
  gate `{"ok":true}` inside regressions. Probes: modern
  **11/11 BiDi, 11/11 CDP**; old probe **3/3 as-run**.
- Raw: **16/16**. Gate 3: **23/23**.
- jscompat: **78/0/0 BiDi, 78/0/0 CDP**, cross-path
  (`veyra both`) **6/6**.

### §7.7 Verdict: PASS

- M149 does what the plan asked: pin exactly 25.19.0,
  `Target.close()` mapped in source and pinned by one
  assertion in an existing script, zero engine change, zero
  regressions, delta +0. The 25.18.1 `node_modules` backup
  was deleted after this verification, per the plan (the
  registry is reachable, so `npm install
  puppeteer-core@25.18.1` can restore it if ever needed).
