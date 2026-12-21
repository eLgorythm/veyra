# M149 — Puppeteer pin upgrade 25.18.1 → 25.19.0 + gate re-runs — PLAN

Parent audit, 2026-11-29 ~18:0x WIB. El: "Selesaikan dulu semua
sebelum masuk cors 3 dong" — the M148-close choice's small items
first, chain-style in delegated order: M149 this milestone, then
M150 (retire the raw-WS phases in the M146/M147 gates), then M151
(CORS Tier 3). M79 stays parked, Bab IV stays excluded.

## §0 — Audit findings (verified against the repo, not assumed)

- **The pin:** `crates/veyra-bidi/tests/client/package.json:14`
  pins `"puppeteer-core": "25.18.1"` (exact, no caret);
  `package-lock.json:12` agrees. `npm ls puppeteer-core` shows
  25.18.1; installed `node_modules/puppeteer-core/package.json`
  reports 25.18.1. Every BiDi gate/diag/probe script resolves
  puppeteer-core from this one `node_modules` — the upgrade
  moves them all together. CDP scripts use playwright-core
  1.65.0 and are UNTOUCHED by this milestone. The devtools
  client dir has NO puppeteer-core (Playwright is the sole
  Fase 3 client gate, El's decision 2026-11-08).
- **The target:** exactly **25.19.0** (released 2026-11-25,
  per the live pptr.dev changelog). Do NOT jump to 25.20+.
- **The 25.19.0 changes touching Veyra areas** (pptr.dev
  changelog, read by the parent):
  (a) `Target.close()` added (#15830) — NEW Puppeteer API.
  Veyra implements `Target.closeTarget` (COMPATIBILITY CDP
  row). The builder checks in the new puppeteer-core source
  what wire command `Target.close()` sends (expected:
  `Target.closeTarget`) and adds an assertion to the most
  fitting EXISTING BiDi script, recording the choice — the
  M97 reload-assertion pattern. A new script is acceptable
  only if none fits, with the suite count noted.
  (b) `bidi:` propagate connection close and drain microtasks
  in BidiOverCdp (#15776) — INERT for Veyra: the gates
  connect with `protocol: 'webDriverBiDi'` directly, never
  BidiOverCdp. Recorded as checked, not a task.
  (c) `accessibility:` preserve iframe snapshots when root
  is specified (#15875) — INERT: Veyra has no accessibility
  tree (recorded gap; the `accessibility` locator needs it),
  so `accessibility.snapshot` fails the same way on both
  pins. Recorded as checked, not a task.
  (d) Chrome 158 / Firefox 161 rolls + @puppeteer/browsers
  3.2.7 → 3.3.0 — INERT: puppeteer-core launches no browser
  here; Veyra is the browser.
- **Docs carrying the pin:** COMPATIBILITY.md line 30
  (Puppeteer (BiDi) row — "puppeteer-core 25.18.1"),
  ARCHITECTURE.md:718 (current-state mention). Historical
  entries (ARCH §3.99/§3.100, ROADMAP M97/M98, the M97 eval
  `docs/PUPPETEER_25_18_EVALUATION.md`) describe the version
  current when written — do NOT rewrite them. Update the
  CURRENT-state mentions in the wrap-up only.
- **The M97 lesson (RED, 2026-11-19/20):** a pin bump can
  expose a REAL Veyra gap — 25.18's `page.goto` waited for
  `browsingContext.navigationCommitted`, which Veyra never
  emitted; El refused the revert and M98 shipped the event.
  So a new failure on the new pin is a REGRESSION CANDIDATE
  until bisected (same script, old pin vs new pin), never
  assumed to be a driver quirk. And the M97 rule stands: a
  Veyra bug found here is a named follow-up, NOT a fix inside
  this milestone (a pin upgrade must not smuggle engine
  changes).

## §1 — Scope: what ships

- Upgrade the pin: `npm install puppeteer-core@25.19.0`
  inside `crates/veyra-bidi/tests/client/`, updating
  package.json + package-lock.json + node_modules. Verify
  with `npm ls puppeteer-core` and the installed
  package.json version. Record the EXACT version installed.
- Check the `Target.close()` wire mapping in the new source
  (§0(a)) and add the assertion as specified there.
- Re-run the named gates (§2) + the FULL Gate 3 suite + the
  full battery + regressions/raw/probes/jscompat (parent
  anchors below). Any behaviour change is a finding, not a
  fix: if 25.19 exposes a Veyra bug, record it as a named
  follow-up; do NOT fix engine code inside M149.
- Keep the 25.18.1 node_modules recoverable until the
  verdict (e.g. a `node_modules-25.18.1` copy under
  `~/workspace/m149-logs/`; the repo is not a git repo, so
  the backup is the only way back). Delete the backup only
  after the parent verification.
- If the npm registry is unreachable from this VM, M149 is
  BLOCKED: report it, do not vendor a tarball by hand and do
  not hand-edit node_modules.
- Logs: builder `~/workspace/m149-logs/` (copy ALL FOUR
  suite drivers from `~/workspace/m148-logs-v/`, update `L=`
  in EVERY one to `$HOME/workspace/m149-logs`, diff all
  before the first run). Parent verifies in
  `~/workspace/m149-logs-v/`. Eval:
  `docs/PUPPETEER_25_19_EVALUATION.md` (§§0–6 builder, §7
  parent).

## §2 — Gates

**Gate 1 — the pin + the touched areas.**

- `npm ls puppeteer-core` shows 25.19.0; package.json +
  package-lock.json agree; the exact version is recorded in
  the eval.
- `Target.close()` wire mapping verified in the new source;
  the assertion (if added) passes.
- The named gates all pass on the new pin:
  `puppeteer-network-cache-bidi.mjs` (M62),
  `puppeteer-input-bidi.mjs` (M38/M67),
  `puppeteer-contexts-bidi.mjs` (M42),
  `puppeteer-network-intercept-bidi.mjs` +
  `puppeteer-network-response-bidi.mjs` +
  `puppeteer-network-route-bidi.mjs` (M60/M61),
  `puppeteer-traverse-history-bidi.mjs` (M57, back/forward/
  reload), `puppeteer-exceptions-bidi.mjs` (M96,
  RemoteException lineage).
- A NEW failure on the new pin that passed on 25.18.1 is a
  REGRESSION CANDIDATE: bisect it to driver-side behaviour
  change vs Veyra bug by running the same script against
  the OLD pin (backup above).

**Gate 2 — battery.** Standard `run-battery.sh`. Anchors
(M148 PARENT tallies — do NOT use the builder's M148
numbers as anchors): default 1722/0, realtext 1742/0,
nodefault 1722/0, stub 66/0, TND 73/47 (failed-name SET
identical to M147), fuzz 2000/2000, M11 style + geometry
ok, cross-check 5325/47. Expected delta: +0/+0/+0/+0 — a
pin upgrade changes NO engine code, so the battery counts
must match the M148 parent exactly.

**Gate 3 — regressions/raw/gate3/probes/jscompat.**
Standard drivers. Anchors (M148 parent): regressions
179/179 effective (178/179 as-run — the known Wikipedia
10 s DEBUG goto flake; 30 s + release proof if it recurs),
raw 16/16, Gate 3 23/23, probes modern 11/11 both, old
probe 3/3 effective, jscompat 78/0/0 both + cross-path 6/6.
Suite count: 179 unless the builder adds a new script
(§0(a) prefers an existing one).

## §3 — Non-goals (do NOT build)

- Any engine-code change (a pin upgrade is driver-side
  only; a Veyra bug found here is a follow-up, not a fix).
- Playwright pin (1.65.0 stays), Boa version (0.22.0 stays),
  25.20+.
- Rewriting historical eval docs' version mentions.
- Any change to the diag scripts or their verdict logic.

## §4 — Risks / notes for the builder

- `page.route()` does NOT exist in vendored puppeteer-core
  25.18.1 (proven by grep at M89) — re-check its existence
  in 25.19.0 before any gate claims it (if it now exists,
  that is a note for the intercept follow-ups, not a task).
- Puppeteer 25.19 may change BiDi wire behaviour in ways
  the eval must attribute correctly: a changed error shape
  is a driver change, a changed Veyra-visible event order
  is a Veyra finding. Quote the wire difference, not the
  headline.
- Keep the 25.18.1 node_modules recoverable until Gate 3
  passes on the new pin. Delete the backup only after the
  parent verification.
- Gate scripts do NOT rebuild the binary — `cargo build
  --offline` (debug + release) before gates; the binary is
  the M148 preserved one (`fe6300f4…` debug) unless a build
  reproduces it. Suites run SEQUENTIALLY; never start a
  second full cargo run beside a live one.
