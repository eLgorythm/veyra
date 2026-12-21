# M63 — Interception follows new tabs (`browserContext.route()` fan-out / auto-arm)

Status: **IN PROGRESS** (plan written 2026-11-10 ~00:00 WIB; builder not yet spawned)

## Goal

An intercept added with NO `contexts` covers tabs created AFTER the add —
not just the tabs alive when it was added. The M60 Tier 1 snapshot
limitation is closed: interception becomes scope-based, not
snapshot-based.

## §0 — Step 0 probe (run FIRST, log it)

Before touching code, prove the gap from the running server:

1. Start `veyra bidi`, raw WebSocket client, `session.new` →
   `browsingContext.create` (tab A).
2. `network.addIntercept {phases: ["beforeRequestSent"]}` (NO
   `contexts`) → `{intercept: "intercept-1"}`.
3. `browsingContext.create` (tab B, same session) → navigate B to a
   fixture → expected pre-M63: B's requests are NOT paused (no
   `beforeRequestSent` with `isBlocked: true`, no `FetchPaused`
   observable — the navigate completes without any decision).
4. Control: `network.addIntercept {phases: ["beforeRequestSent"],
   contexts: [A]}` on a second session → create tab C → navigate C →
   expected pre-M63 AND post-M63: C is NOT intercepted (explicit
   contexts never auto-arm — this control must stay un-intercepted
   after the fix).

Log the probe under `~/workspace/m63-logs/step0-probe.log`.

## §1 — What the spec says, and what `browserContext.route()` means here (parent-verified)

**Spec (W3C WebDriver BiDi WD 2026-06-22 §7.5.5.2, read by the
parent).** `network.AddInterceptParameters` =
`{phases: [+InterceptPhase], ?contexts: [+browsingContext.BrowsingContext],
?urlPatterns: [*UrlPattern]}` — there is NO `userContexts` parameter.
The remote-end steps store the intercept with `browsingContexts` =
the navigables list, or null when `contexts` is absent. The spec's
model is therefore NON-snapshot: an intercept with no `contexts`
applies to every navigable, present and future — the per-request
steps consult the intercept map, not a frozen target list. Veyra's
M60 Tier 1 snapshot (live targets resolved once at add time,
`Intercept.targets: Vec<u64>`) is the deviation this milestone
fixes. The `contexts` field is already kept as-sent on the
`Intercept` (`session.rs:28-40`: `contexts: Option<Vec<String>>`
with `None` = all) — the auto-arm logic reads exactly that field.

**`browserContext.route()` — restated honestly (same pattern as
M60's `page.route()` correction and M62's `setCacheDisabled`
correction).** Playwright's `browserContext.route(pattern,
handler)` is a context-level route: one handler for every page in
the context, including pages opened later. Playwright 1.65.0
CANNOT attach to an arbitrary BiDi endpoint (recorded gap), so
the Playwright API itself is NOT tested in this milestone. What is
built and proven is the engine-side capability its implementation
needs: an intercept that follows new tabs. **No user-context
scoping is invented:** the spec's `addIntercept` has no
`userContexts` param, and accepting user-context ids in
`contexts` would be a spec deviation (a non-top-level-traversable
id must be `invalid argument`). A client that wants
context-scoped interception adds ONE global intercept and filters
events by context client-side — which works once auto-arm exists.
User-context-scoped intercepts stay a named follow-up (needs a
spec decision, not a Veyra extension).

## §2 — Design

### §2.1 The mechanism (one hook point)

On `TargetEvent::Created`, in the per-session forwarder
(`target_event_to_bidi_events`, `dispatch.rs:2501`), for each of
the session's intercepts whose `contexts` is `None`: if the new
target id is not already in `intercept.targets`, push it, then
call `rearm_session` (dispatch.rs:397) — which recomputes
`armed_targets` as the union of all intercepts' `targets`, diffs
it, and syncs the actor's shared refcount (`≤1` unit per target
per session). That is the WHOLE change in behaviour; everything
downstream reuses existing machinery:

- The RWS hold (`session_arms_target`, dispatch.rs:360) reads
  `armed_targets` — a newly armed tab's first navigation is held
  exactly like a tab armed at add time. No hold/pump change.
- `removeIntercept` / session end / disconnect: unchanged.
  `rearm_session` recomputes the union, so removing the intercept
  disarms its auto-armed targets; `resolve_session_intercepts`
  still fails open.
- Multi-session: each session's forwarder arms only ITS OWN
  intercepts (the `session` param). A session with no global
  intercept arms nothing. The actor refcount is per-target, so
  two sessions arming the same target is safe (M60 design).

**Why the forwarder, not the `browsingContext.create` handler:**
the forwarder sees EVERY target creation (including tabs created
via CDP `Target.createTarget` or another BiDi session's create),
while the create handler only sees this session's creates. The
precedent for mutating session state inside the converter already
exists: the `FetchPaused` arm (dispatch.rs:2528) stores the
pending decision there. If the session is `None` in the converter,
skip arming (there is no session to arm for).

### §2.2 What must NOT change

- Intercepts with explicit `contexts`: a new tab is never in the
  list, so it is never armed — spec-faithful, pinned by a
  regression gate (Step 0 control #4 becomes a permanent gate).
- The `Intercept.contexts` as-sent field: keep it (the auto-arm
  decision reads it; do not replace it with a boolean).
- The hold/pump/suppression machinery (M60/M61): untouched. The
  `isBlocked` event shape, the duplicate-event invariant, and the
  fail-open rules are all unchanged.
- CDP `Fetch` behaviour: Gate 3 runs `playwright-intercept` +
  `cdp-intercept` unmodified (CDP has no auto-arm concept — Fetch
  is enabled per target by the driver).

## §3 — Files to touch (expected)

- `crates/veyra-bidi/src/dispatch.rs` — the `TargetEvent::Created`
  arm (+ a small helper if the arm gets long) + tests in the same
  file's test module.
- New gate scripts (§5). Follow the M60/M61/M62 test layout.
- No engine, CDP, loader, or protocol change is expected. If the
  builder finds one is needed, it records it as a deviation with
  the evidence.

## §4 — Out of scope (Tier 2, named follow-ups)

- User-context-scoped intercepts (accepting user-context ids in
  `contexts`) — no spec param; needs a spec decision.
- `urlPatterns` (still an honest `invalid argument` when
  non-empty, M60).
- `authRequired` phase / `continueWithAuth` (M64 next).
- The M62 cache global-default flag (separate follow-up — M63's
  auto-arm is about intercepts, not cache; do NOT fold it in).

## §5 — Gates

Run gates SEQUENTIALLY. `cargo build --offline` (debug + release)
before any gate — the binary is the gate precondition (M59 lesson).

- **Gate 0 (Rust):** BiDi lib tests — add a global intercept
  (no `contexts`) on a test session, simulate a `TargetEvent::Created`
  for a new tab id through the forwarder path, assert the tab is in
  the intercept's `targets` AND in `armed_targets` (and that the
  actor refcount moved — follow the M60 test pattern with the real
  actor); explicit-`contexts` intercept + Created for an unlisted
  tab → NOT armed (targets unchanged, armed_targets unchanged);
  `removeIntercept` after an auto-arm → the auto-armed tab leaves
  `armed_targets`; Created with no intercepts → no-op, no panic.
  Target: all new tests green; existing suites unchanged.
- **Gate 1 (`crates/veyra-bidi/tests/client/puppeteer-network-route-bidi.mjs`,
  NEW):** real Puppeteer over BiDi (driven via `connection.send`,
  like M61's Gate 1 — Puppeteer has no context-level
  `setRequestInterception` API). Fixture server with hit counts.
  Steps:
  1. `session.send('network.addIntercept', {phases:
     ['beforeRequestSent']})` (NO `contexts`) on the default
     context's page A.
  2. `browser.newPage()` (tab B, created AFTER the add) →
     navigate B to the fixture → B's CSS request is BLOCKED
     (fulfill it with the alt stylesheet, assert it applies —
     the M60 fulfill shape, proving the pause is real and
     answerable, not just an event).
  3. Control: a second intercept with `contexts: [A]` only →
     new page C → navigate C → C's requests are NOT blocked
     (navigate completes with no decision needed; hit counts
     prove the real bytes arrived).
  4. `removeIntercept` (global) → new page D → navigate D →
     NOT blocked (disarm flows through auto-armed targets).
  5. A tab created in a NEW user context (`browser.createBrowserContext()`)
     after the global add → its requests ARE blocked (global
     means all user contexts).
- **Gate 2 (`crates/veyra-bidi/tests/client/raw-network-route-bidi.mjs`,
  NEW):** raw WebSocket BiDi. Steps: `session.new` → create A →
  `addIntercept` no-`contexts` → create B → navigate B (blocked
  `beforeRequestSent` with `isBlocked: true` + `intercepts`,
  answered with `continueRequest`); create C in a new user
  context → navigate C (blocked too); second session (no
  intercepts) creates D → navigate D (NOT blocked — per-session
  arming); `removeIntercept` → create E → navigate E (not
  blocked); explicit-`contexts: [A]` intercept → create F →
  navigate F (not blocked — the permanent regression for §2.2);
  unknown-context add still errors as in M60.
- **Gate 3 (CDP + M59/M60/M61/M62 BiDi, unmodified):**
  `playwright-network` + `cdp-network` +
  `playwright-intercept` + `cdp-intercept` all `{"ok":true}`;
  M59 `puppeteer-network-bidi` + `raw-network-bidi`, M60
  `puppeteer-network-intercept-bidi` +
  `raw-network-intercept-bidi`, M61
  `puppeteer-network-response-bidi` +
  `raw-network-response-bidi`, M62 `puppeteer-network-cache-bidi` +
  `raw-network-cache-bidi` all steps OK.
- **Regression:** the full suite (20 Gate 1 + 30 Gate 2 + 12 BiDi
  Puppeteer + 3 extras = 65 scripts) + 5 raw scripts run
  separately. Every script green except possibly the known
  environmental `playwright-wikipedia` flake (prove it the
  M59/M60/M61/M62 way: release 30 s-timeout copy + `curl`;
  never weaken the gate, never claim 70/70 when it fails).
- **Battery / M11 / fuzz / true-no-default:** as every milestone —
  default, real-text, no-default, stub, paint, bidi, devtools counts;
  M11 style + geometry hashes unchanged
  (`0x6a9085a8656cf962` / `0xcb0928bc735737b3`,
  `0x4ce347036db9a169` / `0x4b8561e050956a0d` /
  `0x8c6fc9f7a14434c7` / `0xbe223f555cf2551a` /
  `0xd91d7e71817466e3` / `0x096f805fbe8b3dbc`); fuzz 2000/2000,
  0 panics; true-no-default 70/47 with the failure set byte-identical
  to M60's (normalize both sides first — the M60 file keeps the
  `test … … FAILED` decoration). Battery runs use `--no-fail-fast`;
  copy `~/workspace/m62-logs-v/run-battery.sh` to
  `~/workspace/m63-logs-v/` and update its hardcoded `L=` FIRST.
  Logs outside /tmp. The parent's verification dir is
  `~/workspace/m63-logs-v/`; the builder's is `~/workspace/m63-logs/`.

## §6 — Eval doc

Write `docs/NETWORK_ROUTE_BIDI_EVALUATION.md` with §§1–6 (scope,
design, driver evidence, gates with measured numbers, deviations).
§7 is the parent's independent verification — the builder does NOT
write it.

## References (read before building)

- `docs/M60_PLAN.md` + `docs/NETWORK_INTERCEPT_BIDI_EVALUATION.md`
  §§1–6 (the snapshot rule, `rearm_session`, the refcount, the
  hold-and-replace design) and `docs/NETWORK_RESPONSE_BIDI_EVALUATION.md`
  (M61 — the phase-agnostic hold, `session_arms_target`).
- `crates/veyra-bidi/src/dispatch.rs:360-430`
  (`session_arms_target`, `matching_intercept_ids`,
  `rearm_session`), `:2501` (`TargetEvent::Created` arm),
  `:2528` (the `FetchPaused` arm — the precedent for session
  mutation inside the converter), `:3595` (`rearm_session` call
  site in add/removeIntercept).
- `crates/veyra-bidi/src/session.rs:28-100` (`Intercept`,
  `Session` — `contexts` as-sent, `targets`, `armed_targets`,
  `held`, `pending`).
- W3C WebDriver BiDi WD 2026-06-22 §7.5.5.2 (addIntercept
  params + remote-end steps — no `userContexts`, `browsingContexts`
  null when `contexts` absent).
- Puppeteer-core 25.16.0: `bidi/Page.js` `setRequestInterception`
  (per-page only — no context-level API; Gate 1 drives the
  intercept via `connection.send`, like M61).
