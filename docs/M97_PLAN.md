# M97 — Puppeteer pin upgrade 25.16.0 → 25.18.x + gate re-runs — PLAN

Parent audit, 2026-11-19 ~20:10 WIB (read-only prep while the M95
parent battery runs; builder spawns only after the M96 wrap-up).
El: "Selesaikan semua" — the three named M94 follow-ups, in order:
M95 `Element.style`, M96 exception surfacing, M97 this milestone.
M79 stays parked, Bab IV stays excluded.

## §0 — Audit findings (verified against the repo, not assumed)

- **The pin:** `crates/veyra-bidi/tests/client/package.json`
  pins `"puppeteer-core": "25.16.0"` (exact, no caret);
  `package-lock.json` pins it too (:12, :172–173, resolved
  tarball URL). Installed `node_modules/puppeteer-core`
  reports 25.16.0. Every BiDi gate/diag/probe script resolves
  puppeteer-core from this one `node_modules` — the upgrade
  moves them all together. CDP scripts use playwright-core
  1.65.0 and are UNTOUCHED by this milestone.
- **The target:** newest 25.18 patch, minimum 25.18.1 (the
  version with the reload fix below). Do NOT jump to 25.19+
  — out of scope; the research covered 25.18 only.
  Research: `hidden_files/research-2026-11-18-puppeteer-25.18-boa-0.22.md`
  (Puppeteer 25.18.0 + 25.18.1 released 2026-11-17).
- **The four 25.18 changes touching Veyra areas:**
  (a) `RemoteException` for BiDi (#15748) — Veyra already
  returns `exceptionDetails` in `script.evaluate`; M96 adds
  the `log.entryAdded` exception event. Under 25.18 a
  `script.evaluate` throw must still map correctly — the
  M96 gate scripts are the first check, re-run them here.
  (b) `page.reload()` over BiDi waits for the new document
  (#15746, 25.18.1) — M52 reload path. NOTE: NO
  `puppeteer-*.mjs` script tests `reload()` today — the
  builder adds reload assertions to the most fitting EXISTING
  BiDi script (navigation family; `puppeteer-traverse-history-bidi.mjs`
  is the candidate) and records the choice. A new script is
  acceptable only if none fits, with the suite count noted.
  (c) `goBack()`/`goForward()` over BiDi honour AbortSignal
  (#15801) — M57 area, covered by
  `puppeteer-traverse-history-bidi.mjs`.
  (d) cookie `expiry` sent as integer (#15805) — exactly
  what Veyra reads (`Value::as_u64`, dispatch.rs:1381; a
  float would silently fall to session cookie). Covered by
  `puppeteer-contexts-bidi.mjs` (M42) — the gate must assert
  a cookie with expiry persists WITH the right expiry, not
  merely that setCookie succeeds.
- **Docs carrying the pin:** ARCHITECTURE.md (several
  25.16.0 mentions), BIDI_EVALUATION.md (§2.1, §4.1).
  Historical eval docs describe the version current when
  written — do NOT rewrite them. Update ARCHITECTURE.md's
  CURRENT-state pin mentions + ROADMAP/COMPATIBILITY in the
  wrap-up only.
- **M62 cache / M38+M67 input gates:**
  `puppeteer-network-cache-bidi.mjs` (M62),
  `puppeteer-input-bidi.mjs` (M38/M67). M60/M61 intercept:
  `puppeteer-network-intercept-bidi.mjs`,
  `puppeteer-network-response-bidi.mjs`,
  `puppeteer-network-route-bidi.mjs`. All re-run inside the
  full Gate 3 suite; the eval calls each out by name.

## §1 — Scope: what ships

- Upgrade the pin: `npm install puppeteer-core@25.18.x`
  (newest 25.18 patch) inside
  `crates/veyra-bidi/tests/client/`, updating package.json
  + package-lock.json + node_modules. Verify with `npm ls
  puppeteer-core` and the installed package.json version.
  Record the EXACT version installed.
- Re-run the M62 cache, M38/M67 input, M42 cookies, M60/M61
  intercept gates (named above) + the M96 exception gates
  (change (a) above) + the FULL Gate 3 suite + the full
  battery. Any behaviour change is a finding, not a fix:
  if 25.18 exposes a Veyra bug, record it as a named
  follow-up; do NOT fix engine code inside M97 (a pin
  upgrade must not smuggle engine changes).
- If the npm registry is unreachable from this VM, M97 is
  BLOCKED: report it, do not vendor a tarball by hand and do
  not hand-edit node_modules.

## §2 — Gates

**Gate 1 — the pin + the touched areas.**

- `npm ls puppeteer-core` shows the new 25.18.x version;
  package.json + package-lock.json agree; the exact version
  is recorded in the eval.
- The named gates all pass on the new pin:
  `puppeteer-network-cache-bidi.mjs` (M62),
  `puppeteer-input-bidi.mjs` (M38/M67),
  `puppeteer-contexts-bidi.mjs` (M42, expiry assertion),
  `puppeteer-network-intercept-bidi.mjs` +
  `puppeteer-network-response-bidi.mjs` +
  `puppeteer-network-route-bidi.mjs` (M60/M61),
  `puppeteer-traverse-history-bidi.mjs` (M57, back/forward;
  + the new reload assertions),
  `puppeteer-exceptions-bidi.mjs` (M96, change (a)).
- A NEW failure on the new pin that passed on 25.16.0 is a
  REGRESSION CANDIDATE: the builder bisects it to
  driver-side behaviour change vs Veyra bug by running the
  same script against the OLD pin (keep the old
  node_modules recoverable until the verdict — e.g. a
  `node_modules-25.16.0` copy or a git-less backup under
  `~/workspace/m97-logs/`; the repo is not a git repo, so
  the backup is the only way back).

**Gate 2 — battery.** Standard `run-battery.sh`. Anchors:
the M96 PARENT verification tallies (to be filled by the
parent at spawn time — do NOT use the builder's M96
numbers as anchors). Expected deltas: none except new
tests from M96 (already in the anchors) — a pin upgrade
changes NO engine code, so the battery counts must match
the M96 parent exactly.

**Gate 3 — regressions/raw/gate3/probes.** Standard
drivers. Anchors: the M96 parent tallies (fill at spawn).
Suite count: 95 after M96, plus 1 only if the builder adds
a new reload script (see §0(b)) — otherwise 95.

## §3 — Non-goals (do NOT build)

- Any engine-code change (a pin upgrade is driver-side
  only; a Veyra bug found here is a follow-up, not a fix).
- Playwright pin (1.65.0 stays), Boa version (0.22.0 stays),
  25.19+.
- Rewriting historical eval docs' version mentions.
- Any change to the diag scripts or their verdict logic.

## §4 — Risks / notes for the builder

- `page.route()` does NOT exist in vendored puppeteer-core
  25.16.0 (proven by grep at M89) — re-check its existence
  in 25.18.x before any gate claims it (if it now exists,
  that is a note for the intercept follow-ups, not a task).
- Puppeteer 25.18 may change BiDi wire behaviour in ways
  the eval must attribute correctly: a changed error shape
  is a driver change, a changed Veyra-visible event order
  is a Veyra finding. Quote the wire difference, not the
  headline.
- Keep the 25.16.0 node_modules recoverable until Gate 3
  passes on the new pin. Delete the backup only after the
  parent verification.
- Logs: `~/workspace/m97-logs/` (builder), parent verifies
  in `~/workspace/m97-logs-v/`. Eval:
  `docs/PUPPETEER_25_18_EVALUATION.md` (§§0–6 builder, §7
  parent).
