# M150 — Retire the raw-WebSocket phases in the M146/M147 gates — PLAN

Parent audit, 2026-11-29 ~19:3x WIB. El: "Selesaikan dulu semua
sebelum masuk cors 3 dong" — chain M149 → M150 → M151; M149 is
DONE & verified, this is step 2. M79 stays parked, Bab IV stays
excluded.

## §0 — Audit findings (verified against the repo, not assumed)

- **Why now:** M148 shipped `Target.attachToBrowserTarget`,
  so Playwright's `context.newCDPSession(page)` and
  `browser.newBrowserCDPSession()` work against Veyra. The
  M146/M147 gates that predate it used a raw-WebSocket
  workaround (`GET /json/list` → `webSocketDebuggerUrl`) to
  get a CDP session. That workaround can now be retired —
  a gate simplification, recorded in the M148 eval §8.
- **Scope correction (audit, read all four scripts):** the
  M148 eval §8 said "the M147 gates" use raw WS. That is
  LOOSE — only TWO scripts actually have raw-WS phases:
  (1) `playwright-network-auth.mjs` (M146, 480 lines):
  `connectRaw(port, pageUrl)` (:174) builds a raw WS to the
  page target's `webSocketDebuggerUrl` from `/json/list`
  (:177–182); header (:29–32) states the workaround reason
  ("`context.newCDPSession` does NOT work on Veyra").
  (2) `playwright-timezone-cdp.mjs` (M147, 196 lines): the
  same M146 pattern (:56–66); header (:3–5) says the same
  stale thing. The other two M147 CDP gates need NOTHING:
  `playwright-five-gaps-cdp.mjs` drives everything through
  `page.evaluate` (alias `pageEval`, :52) and
  `playwright-windows1252-cdp.mjs` through `page.evaluate` +
  `page.goto` — neither ever opens a CDP session. Do NOT
  touch them except to confirm by reading that no session
  code hides in them.
- **The network-auth subtlety (read before rewriting):**
  the M146 gate's headline bug was a RACE — Playwright's
  connection auto-continued the broadcast auth pause before
  the RAW session (a separate WS connection to the page
  target) answered. With `newCDPSession(page)` the answering
  session lives on the SAME Playwright connection. The fix
  (`ServerState::auth_enabled` cross-connection refcount,
  keyed by target id, written only from sessions with
  `Some(target_id)`) should still gate auto-continue — a
  page session HAS a target — but that is a REASONING, not
  a fact: the builder verifies it empirically with the
  negctl below (§2). If the rewritten gate cannot
  discriminate the M146 fix, STOP and report — do not
  weaken the gate to make it pass.
- **Deliberately OUT of scope:** the M148 gate's raw phases
  (checks 7–9 in `playwright-target-attach-browser.mjs`) —
  they observe post-disposal connection-level messages
  (detach results, dead-session errors) that Playwright
  session objects cannot see; raw WS is the only way to
  observe them. And ALL `cdp-*.mjs` scripts — raw WS is
  their normal transport; they test the raw protocol itself.
  Rewriting them would change what they test.
- **Pre-fix binaries for the negctl (both on disk, shas
  verified by the parent):** M145
  `~/workspace/m145-logs/fixed-bin/veyra-debug`
  (`2f36741a…`, pre-auth-stage) and M146
  `~/workspace/m146-logs/fixed-bin/veyra-debug`
  (`6bb29e84…`, pre-timezone-override).
- **No engine change is expected or allowed.** The binary
  stays the M148 preserved one (`fe6300f4…` debug /
  `7f22f346…` release).

## §1 — Scope: what ships

- Rewrite the raw-WS phases in exactly the two scripts
  above to use `context.newCDPSession(page)` (the direct
  replacement for a page-target raw session). If any phase
  addresses the BROWSER target, that phase uses
  `browser.newBrowserCDPSession()` instead — check the
  script, do not assume.
- Update the stale header comments in both scripts
  (network-auth :6/:29–32, timezone :3–5) to state the new
  mechanism; keep every check, assertion, timeout, and
  expected value IDENTICAL. No assertion may be relaxed,
  reworded to pass, or dropped. If a check cannot be
  expressed through the Playwright session, report it as a
  blocker — do not silently drop it.
- Keep the ORIGINALS under `~/workspace/m150-logs/orig/`
  before editing (the repo is not a git repo; the copies
  are the only way back). Equivalence check (§2) runs old
  vs new on the fixed tree.
- Logs: builder `~/workspace/m150-logs/` (copy ALL FOUR
  suite drivers from `~/workspace/m149-logs-v/`, update `L=`
  in EVERY one to `$HOME/workspace/m150-logs`, diff all
  before the first run). Parent verifies in
  `~/workspace/m150-logs-v/`. Eval:
  `docs/GATE_RAW_WS_RETIREMENT_EVALUATION.md` (§§0–6
  builder, §7 parent).

## §2 — Gates

**Gate 1 — the rewritten gates, equivalent + discriminating.**

- Equivalence (fixed tree, preserved binary): the ORIGINAL
  script and the REWRITTEN script both pass with IDENTICAL
  check counts — network-auth 8/8, timezone 15/15. Same
  tree, same assertions, only the session mechanism changed.
- Negctl (discrimination, pre-fix binaries): the REWRITTEN
  network-auth gate on the M145 binary FAILS the auth
  checks (the auth stage did not exist there); the
  REWRITTEN timezone gate on the M146 binary FAILS the
  timezone checks (no override there). Record the exact
  failing sets. A rewritten gate that passes on its pre-fix
  binary is NOT a gate — it proves nothing.
- The five-gaps + windows1252 CDP gates are re-run
  unchanged (they were never raw-WS) and must still pass
  with their M147 counts.

**Gate 2 — battery.** Standard `run-battery.sh`. Anchors
(M149 PARENT tallies — do NOT use the builder's M149
numbers as anchors): default 1722/0, realtext 1742/0,
nodefault 1722/0 effective (as-run 1721/1 — the new
`segmentation_subcounters_partition` probe-noise flake;
isolated 3/3 pass), stub 66/0, TND 73/47 (failed-name SET
identical to M147), fuzz 2000/2000, M11 style + geometry
ok, cross-check 5325/47. Expected delta: +0/+0/+0/+0 — a
gate-only change moves NO engine count.

**Gate 3 — regressions/raw/gate3/probes/jscompat.**
Standard drivers. Anchors (M149 parent): regressions
179/179 as-run, raw 16/16, Gate 3 23/23, probes modern
11/11 both, old probe 3/3 as-run, jscompat 78/0/0 both +
cross-path 6/6. Suite count stays 179 (scripts replaced
in place, none added).

## §3 — Non-goals (do NOT build)

- Any engine-code change.
- Touching `playwright-target-attach-browser.mjs` checks
  7–9, any `cdp-*.mjs` script, the five-gaps or windows1252
  scripts' logic, or any diag script.
- Playwright pin (1.65.0 stays), Puppeteer pin (25.19.0
  stays — just bumped in M149), Boa version (0.22.0 stays).
- New scripts.

## §4 — Risks / notes for the builder

- The network-auth race shape CHANGES with the rewrite
  (same-connection session vs separate raw connection).
  Quote the wire difference in the eval: which connection
  the answering session lives on, and why the refcount
  still gates auto-continue. If the negctl shows the
  rewritten gate no longer discriminates, that is the
  milestone's headline finding — report it, do not patch
  around it.
- `newCDPSession` needs the root session (M148 §7.3):
  `_clientRootSession()` lazily creates it via
  `createBrowserSession()` → `Target.attachToBrowserTarget`.
  That is why the rewrite works now and could not work
  before M148 — state it once in the eval, do not
  re-derive it.
- Gate scripts do NOT rebuild the binary — `cargo build
  --offline` (debug + release) before gates; the binary is
  the M148 preserved one unless a build reproduces it
  (`fe6300f4…`). After any battery (cargo test), the binary
  is the test-profile rebuild — restore the preserved
  binary (cp + cmp + sha256) before the suites; do NOT rely
  on the M149 builder's "battery left it in place" note
  (the parent's M149 run disproved it: `c962c455…`).
- Suites run SEQUENTIALLY; never start a second full cargo
  run beside a live one.
