# M120 Plan — Dedicated worker realms

## §0. Summary

**Problem:** Veyra has no workers at all. `new Worker()` is a
`ReferenceError` (no binding — inferred from the absence of
code, not yet probed through a driver; probe it in §2).
BiDi honestly refuses worker realms in three places
(`dispatch.rs`): `script.createRealm` with
`type: "dedicated-worker"` → `unsupported operation`
("dedicated-worker realms are not supported (Veyra has no
worker realms)", ~:2504); `script.getRealms` with any type
other than `"window"` → `{"realms": []}` (~:2792); evaluate /
callFunction / disown with a `{realm: ...}` target only
resolve window and sandbox realm ids — no worker realm id
can resolve (`parse_script_target` / `require_target`).

**Fix (dedicated-worker ONLY — shared/service workers and
worklets are separate milestones):** (1) engine: `new
Worker(url)` + `postMessage` / `onmessage` + `terminate()`,
one `BoaRuntime` per worker; (2) BiDi: worker realm
registry, `realmCreated` with `owners`, `realmDestroyed`
on terminate/navigation/completion, `getRealms` includes
worker realms, evaluate/callFunction/disown routing by
realm id (no new commands — the spec already allows it);
(3) CDP: a `type: "worker"` target over the existing
auto-attach + flat session.

Eval doc to write: `docs/WORKER_REALMS_EVALUATION.md`
(§§0–6 yours; §7 is the parent's).

## §1. Parent audit (verified from the code, 2026-11-22)

- Zero worker infrastructure: `grep -rni worker crates/`
  finds only service-worker comments (`devtools server.rs:
  4244-4255` — "Veyra has NO service workers at all"),
  tokio worker threads, and the BiDi refusal sites. No
  `Worker` global, no `WorkerGlobalScope`, no worker
  runtime.
- `realm_info` / `realm_info_for` (`dispatch.rs:743-770`)
  build `type: "window"` entries only. `script_get_realms`
  (:2782-2837): one default window realm per context + one
  entry per registered sandbox; non-window `type` filter →
  empty list.
- Reusable, already proven: the realm registry + `script.
  realmCreated` / `realmDestroyed` + `getRealms` for window
  & sandbox (M105/M107/M111/M117/M118); the
  `learn_sandbox_event` pattern (realmCreated piggybacked
  on a response) is the same pattern for workers. CDP
  `Target.setDiscoverTargets` / `setAutoAttach` /
  `attachedToTarget` exist (`devtools server.rs:2053-2131`)
  — flat-session attach for pages works; the CDP worker
  side only needs the target. Per-realm runtime pattern
  proven twice: per-tab (M41), per-sandbox (M107/M111).
- Spec surface (from the daily research 2026-11-22,
  read from the live W3C BiDi spec, crawl 02:16 UTC —
  RE-VERIFY the load-bearing lines yourself before
  building): `script.RealmInfo` has 8 variants (§7.6.3.11);
  `script.DedicatedWorkerRealmInfo` has REQUIRED `owners:
  [script.Realm]` — exactly one item (the get-realm-info
  algorithm asserts it); dedicated-worker is the ONLY
  variant with `owners`. `script.Target` = `{context,
  sandbox?}` or `{realm}` (§7.6.3.21) — evaluate /
  callFunction / disown all take `{realm}` directly.
  `script.realmCreated` (§7.6.5.2) subscribe steps priority
  2 = BACKFILL — workers already running when a client
  subscribes are emitted one by one. `script.
  realmDestroyed` (§7.6.5.3) fires when a worker event
  loop is destroyed — end of lifecycle OR prematurely via
  terminate.
- Driver side (Puppeteer-core 25.18.1, vendored — verify
  from the vendored files, don't take the research note's
  word): `bidi/core/Realm.js` — `WindowRealm` listens for
  `script.realmCreated`; if `info.type ===
  'dedicated-worker'` AND `info.owners.includes(this.id)`
  it creates a `DedicatedWorkerRealm` and emits `worker`.
  WITHOUT `owners` containing the owner's realm id, the
  worker is silently dropped by Puppeteer. `bidi/Realm.js`
  — worker exceptions are also emitted as the page's
  `pageerror` ("Match CDP"). pptr.dev/webdriver-bidi lists
  `Page.workers()`, `WorkerCreated`, `WorkerDestroyed` as
  fully supported over BiDi.
- Honest position marker: Firefox 149 emits worker
  realmCreated/realmDestroyed (bug 1936770 FIXED) but
  `script.evaluate` in worker realms is still OPEN (bug
  1936776, NEW). Veyra is not chasing something finished
  elsewhere — the path is events first, evaluate second,
  but THIS milestone ships both (evaluate is the point of
  the realm for the drivers).

## §2. Probe first (mandatory — before the fix)

1. **Engine:** `new Worker(...)` via BiDi evaluate —
   confirm it is a `ReferenceError` today (the research
   note only infers it). Also probe `Worker` in the global
   scope list.
2. **BiDi (raw-WS):** `script.createRealm
   {type: "dedicated-worker"}` → confirm `unsupported
   operation` + the literal message; `script.getRealms
   {type: "dedicated-worker"}` → confirm `{"realms": []}`;
   `script.evaluate {target: {realm: "realm-1-99"}}` →
   confirm the no-such-realm error path.
3. **Puppeteer:** `page.workers()` on a page with a
   `new Worker()` — confirm it is empty today (the worker
   never runs, so nothing to observe — record honestly).
4. **CDP (Playwright):** `page.workers()` — confirm empty
   today.

## §3. What to build

### §3.1 Engine — Tier 1 worker scope

- `new Worker(url)`: fetch the script same-origin through
  the existing loader (local HTTP fixture first, live
  same-origin second); run it in its own `BoaRuntime`
  (reuse the per-realm pattern — M41/M111). The worker
  runs on its own thread (Boa has no worker API; the host
  owns it — verify this claim against Boa 0.22.0's public
  API before building, don't assume).
- `WorkerGlobalScope` minimal: `self`, `postMessage`,
  `onmessage` (+ `addEventListener("message")`), `setTimeout`
  / `setInterval` (+ clear), `terminate()`. `fetch` and
  `importScripts` are DESIGN CHOICES, not spec demands —
  decide in the eval §3 and name what was left out; do NOT
  silently widen scope. `onerror` → report as a page error
  (the Puppeteer "Match CDP" behavior needs the engine to
  surface worker exceptions to the owning page).
- Lifecycle: worker ends (script completes / `close()`?)
  → realm destroyed; `worker.terminate()` → realm
  destroyed; navigation of the owning page kills its
  workers (realm destroyed for each). A worker created
  AFTER its page navigated away must not resurrect.
- `postMessage` between page and worker: structured-clone
  is out of scope — Tier 1 transfers JSON-serializable
  values only; record the boundary honestly (what crosses,
  what throws).

### §3.2 BiDi

- Worker realm registry: ids `realm-worker-<n>` (per
  process; must not collide with `realm-<tab>` /
  `realm-<tab>-<n>`), keyed by (tab, worker). `realmCreated`
  `{type: "dedicated-worker", owners: [<owner window realm
  id>]}` — `owners` MUST contain exactly the owning window
  realm's id, or Puppeteer silently drops the worker
  (§1). Emit on worker start; BACKFILL on subscribe
  (spec priority 2 — a worker already running when a
  client subscribes must still appear).
- `realmDestroyed` on terminate / navigation / natural
  completion, with the worker's related navigables.
- `getRealms` includes worker realms (with `owners`);
  `type: "dedicated-worker"` filter returns exactly them.
- `script.evaluate` / `callFunction` / `disown` with
  `{target: {realm: <worker id>}}` route into the worker
  runtime. `script.createRealm` with
  `type: "dedicated-worker"` — check the live WD for
  whether createRealm may create a dedicated worker at
  all; if the WD does not allow it, KEEP the honest
  `unsupported operation` and record the WD section.
- Nested workers (a worker creating a worker): the
  Puppeteer `DedicatedWorkerRealm` listens for
  realmCreated whose owner is itself — support it if the
  engine shape allows it without a second mechanism;
  otherwise name it in §6, do NOT fake it.

### §3.3 CDP

- Worker as a CDP target: `Target.targetCreated` with
  `type: "worker"`, attachable via the existing
  `setAutoAttach` + flat session, `Runtime.evaluate` in
  that session. Playwright `page.workers()` +
  `worker.evaluate()` is the gate path.

## §4. Gates (§5 of the eval)

- BiDi gate (Puppeteer): `page.workers()` lists the
  worker after `new Worker()`, `worker.evaluate()` runs in
  the worker realm, `WorkerCreated` / `WorkerDestroyed`
  fire (create + terminate), worker exception → page
  `pageerror`, `postMessage` round-trip page↔worker.
  Raw-WS gate: `getRealms {type: "dedicated-worker"}`
  lists the worker with `owners: [<window realm>]`,
  `evaluate {target: {realm}}` runs, backfill (subscribe
  AFTER the worker started still sees `realmCreated`).
  Kept as permanent regressions (regressions 134 → 136
  if two gates land, 134 → 135 if one).
- CDP gate (Playwright): `page.workers()` +
  `worker.evaluate()` on the same fixture.
- Engine tests: worker lifecycle (start / message /
  terminate / navigation-kills), `owners` shape unit test
  where the engine exposes it.

## §5. Verification tallies (expected)

- Builds debug + release: exit 0; warnings = the same 3
  pre-existing (`bindings.rs:884/905`, `observer.rs:215`).
- Battery: default **1551**, realtext **1571**, nodefault
  **1551**, stub **52** (plus exactly the new engine-test
  delta, if any), TND **73/47**, fuzz **2000/2000**, M11 ✓✓,
  cross-check **4798/47** + the same delta.
- Regressions **134 → 135/136** (the new gates), raw
  **12/12**, Gate 3 **23/23**, probes **11/11** both
  drivers, old probe **3/3** as-run.
- Suite: regressions 134 → 135/136.

## §6. Follow-ups (named, not authorized)

- Shared workers, service workers (multi-context, no
  `owners`, registration lifecycle), worklets.
- `importScripts` / `fetch` in the worker scope (if Tier 1
  leaves them out).
- Nested workers (if §3.2 leaves them out).
- Worker network logs (Puppeteer 25.18.0 #15798 — fetch
  from a worker surfacing as page network events).
- Sync delivery, combined CDP+BiDi server (the rest of
  the chain).

## §7. [PARENT — to be written by the parent agent]

## §8. Logs

- Builder logs: `~/workspace/m120-logs/` — NEVER in
  `m120-logs-v/`.
- Parent logs: `~/workspace/m120-logs-v/`.
- Copy ALL suite drivers from `~/workspace/m119-logs-v/` and
  update the hardcoded `L=` in EVERY one to
  `~/workspace/m120-logs` (builder) / `~/workspace/m120-logs-v`
  (parent) FIRST — NOTE: the M119 parent drivers' `L=` line
  is `L=$HOME/workspace/m119-logs-v` (it already ends in
  `-v`); the sed pattern must match the FULL old value
  `m119-logs-v`, not the `m119-logs` prefix (the parent's
  M119 sed matched the prefix and produced `m119-logs-v-v`,
  caught from the `grep ^L=` output before any suite ran).
  Then diff all of them against the previous milestone's
  before the first run.
- Gate scripts do NOT rebuild the binary — `cargo build
  --offline` (debug + release) before gates. Run suites
  SEQUENTIALLY; never start a second full cargo run beside a
  live one. All workspace battery runs use `--no-fail-fast`.
