# `script.createRealm` + sandboxed `realmCreated` lifecycle — Evaluation (M107)

## §0. What shipped

M107 closes the M105 §7.3 bound: after a SECOND navigation over
BiDi, `waitForSelector` (and any `puppeteerUtil`-dependent call)
works — it used to die in ~5 ms on a stale isolated-realm handle.
The fix is the EVENT lifecycle, not a second JS context: a
sandbox registry in `ServerState`, a spec-shaped
`script.createRealm` command, learned sandboxes on
`script.evaluate` / `script.callFunction` targets, and
destroy+create pairs for every registered sandbox on navigation.

- `SandboxRegistry` (`crates/veyra-bidi/src/server.rs`) —
  `(tab id, sandbox name) → realm id`, realm ids
  `realm-<tab>-<n>` (`n` = per-context counter from 1), stable
  across navigation. Browser-level, not session-level.
- `script.createRealm` (`dispatch.rs`) — `{type: "window",
  context, sandbox}` registers (or returns the existing id —
  idempotent) and returns `{"realm": "<id>"}`; a
  `script.realmCreated` (with `sandbox`, `origin` of the
  current URL) rides with the response on first creation only.
  `{type: "window", context}` without a sandbox → `invalid
  argument`; `{type: "dedicated-worker", ...}` → `unsupported
  operation`; unknown `context` → `no such browsing context`;
  empty sandbox → `invalid argument`; unknown `type` value →
  `invalid argument`.
- Learned sandboxes — `script.evaluate` / `script.callFunction`
  with a `{context, sandbox}` target register the pair on first
  sight and attach a `script.realmCreated` (with `sandbox`) to
  the command's returned events, ahead of the console/exception
  events. This is REQUIRED for the Puppeteer gate: Puppeteer
  never sends `createRealm` (zero hits for the command string
  in `puppeteer-core` 25.18.1).
- Navigation re-creation — in the `ContextsRecreated`
  forwarder arm, AFTER the default realm's destroy+create pair,
  one destroy+create pair per registered sandbox of that
  target, in registration order, reusing the same realm ids,
  with the new origin. The sandbox pair MUST come after the
  default pair: the new runtime has to be live before
  Puppeteer re-installs `puppeteerUtil` into it.
- `TargetEvent::Destroyed` — a `realmDestroyed` per registered
  sandbox (after the default one) and the registry entries are
  dropped; sandboxes die with their browsing context.
- `getRealms` lists sandboxes too: `RealmInfo` gains the
  `sandbox` field for sandboxed entries only (absent for the
  default realm, exactly as the spec shapes it).
- `parse_script_target` — the `realm-` branch accepts
  `realm-<tab>-<n>` (resolves to the tab when `n` is a
  registered sandbox of that tab; unknown `n` → `invalid
  argument`). The `context` branch stays first (sandbox
  silently ignored at execution — the sandbox is a named alias
  onto the tab's single Boa global, §2.6). A `sandbox` with no
  `context` and no `realm` is `invalid argument` (it matches
  neither the WD's `ContextTarget` nor `RealmTarget`).

No engine changes, no CDP changes. No parser changes.

## §1. Code map

| File | Change |
| --- | --- |
| `crates/veyra-bidi/src/server.rs` | `SandboxRegistry` (new struct: `entries` + `next_n`, `get_or_create` / `get` / `by_n` / `sandboxes_of` / `take_for_target`); `ServerState.sandbox_realms: Mutex<SandboxRegistry>` (new field); init in both constructors. +91 lines. |
| `crates/veyra-bidi/src/dispatch.rs` | `script.createRealm` arm + `script_create_realm` (~90 lines); `parse_script_target` now takes `state` (realm-`<tab>`-`<n>` validation, sandbox-only → `invalid argument`); `target_sandbox` + `learn_sandbox_event` helpers; learned-sandbox hook in `script_evaluate` / `script_call_function` (register + prepend `realmCreated` to the returned events); `realm_info_for` (optional `sandbox` field) + `realm_info` wrapper; `script_get_realms` lists sandboxes; `ContextsRecreated` arm emits the sandbox pairs after the default pair; `Destroyed` arm emits per-sandbox `realmDestroyed` + drops the entries; header comment updated (sandboxes no longer "unsupported operation"). 13 new unit tests in `mod tests`. +670 lines. |
| `crates/veyra-bidi/tests/client/puppeteer-second-nav-bidi.mjs` | New, 159 lines, 7 OK-lines. |
| `crates/veyra-bidi/tests/client/raw-create-realm-bidi.mjs` | New, 322 lines, 9 steps. |
| `crates/veyra-bidi/tests/client/puppeteer-wait-for-selector-bidi.mjs` | M105 gate, assertion fix only (§4.10): step (2) is now asserted against the LOAD timestamp (absolute ≥ 300 ms after load) instead of the per-wait floor, plus an M107 addendum to the header NOTE. No fixture or other assertion changed. |
| `~/workspace/m107-logs/run-raw.sh` | `raw-create-realm-bidi.mjs` added to the named list (9 → 10). |
| `~/workspace/m107-logs/run-regressions.sh` | `raw-create-realm-bidi.mjs` added as a named run (suite 115 → 117 with the puppeteer glob +1). |

## §2. Gates

### Gate 1 — Puppeteer BiDi (the headline) — green

`puppeteer-second-nav-bidi.mjs`, 7/7 OK-lines, exit 0 (log
`~/workspace/m107-logs/gate1-bidi-second-nav.log`):

- (1) goto → `waitForSelector('#late')` PASSES, **486 ms**.
- (2) goto AGAIN (same URL) → `waitForSelector('#late')`
  PASSES, **464 ms** — the M105 failure died in ~5 ms; the
  elapsed > 100 ms assertion rules out a false green.
- (3) goto a THIRD time → `waitForSelector('#late')` PASSES,
  **473 ms**.
- (4) `page.evaluate(() => 1)` after the 2nd nav returns 1
  (main-realm regression guard).

The M105 §7.3 bound is closed: the second navigation no
longer kills `waitForSelector`.

### Gate 1 — raw BiDi (the command + the event order) — green

`raw-create-realm-bidi.mjs`, 9/9 steps, exit 0 (log
`~/workspace/m107-logs/gate1-raw-create-realm.log`):

- (1) `createRealm` `{type: "window", context, sandbox: "s1"}`
  → `realm-2-1` (context 2: `browsingContext.create` made tab
  2; tab 1 is the blank default).
- (2) `getRealms` lists it with `sandbox: "s1"`; the default
  entry has no `sandbox` field.
- (3) `evaluate` with target `{context, sandbox: "s1"}`
  returns 2.
- (4) Duplicate `createRealm` with `"s1"` returns the SAME id
  `realm-2-1`.
- (5) `createRealm` `{type: "window", context}` (no sandbox)
  → `invalid argument`.
- (6) `createRealm` `{type: "dedicated-worker", ...}` →
  `unsupported operation`.
- (7) `createRealm` with unknown context →
  `no such browsing context`.
- (8) Learned sandbox: evaluate with FRESH sandbox `"s2"`
  returns 4 AND a `script.realmCreated` with `sandbox: "s2"`
  arrives (`realm-2-2`).
- (9) Navigate (second navigation of the tab): event order
  `realmDestroyed`(`realm-2`) → `realmCreated`(`realm-2`) →
  `realmDestroyed`(`realm-2-1`) → `realmCreated`(`realm-2-1`,
  `sandbox: "s1"`, new origin `http://127.0.0.1:<port>`).

### Gate 2 — unit tests + battery + fuzz + M11 — green

- BiDi-crate unit tests: 13 new in `dispatch.rs` `mod tests`
  (6 `createRealm` paths, `getRealms` listing, 2 learned
  sandbox, 2 `realm-<tab>-<n>` target resolution,
  `ContextsRecreated` order, `Destroyed` drop):
  `cargo test --offline -p veyra-bidi --lib` →
  **78 passed, 0 failed** (65 before M107, +13).
- Battery (`~/workspace/m107-logs/run-battery.sh`, all
  `--no-fail-fast`, 20:57:33–21:10:02 UTC, log
  `battery-run.log`): **default 1489/0, realtext 1509/0,
  nodefault 1489/0, stub 52/0, true-nodefault 68/47** — the
  +13 in each of the three workspace phases is exactly the 13
  new bidi lib tests; stub unchanged; TND 68/47 is the same
  47 pre-existing js-dependent failures (exit 101 expected).
  Cross-check **4607** = 1489+1509+1489+52+68 (predicted
  4568 + 3×13, §4.6).
- Fuzz: **2000/2000, 0 panics**, slowest iteration 14,692 µs
  (#0).
- M11 style ✓, M11 geometry ✓ (hashes unchanged).

### Gate 3 — regressions, raw, gate3, probes — green (effective)

- Regressions (`run-regressions.sh`, suite **115 → 117**):
  **115/117 as-run, 117/117 effective.** The two as-run
  failures are both explained and proven, not waived:
  - `playwright-wikipedia.mjs` — the known DEBUG-binary 10 s
    goto timeout flake. Release proof (proof copy:
    `TIMEOUT` 10_000→30_000, `VEYRA_BIN` release, diff
    verified, run, deleted; log
    `proof-wikipedia-release.log`): exit 0, goto **4,273 ms**,
    title "Internet - Wikipedia", bodyChars 146,733.
  - `bidi:puppeteer-wait-for-selector-bidi.mjs` (the M105
    gate) — step (2) resolved in 169 ms against its 250 ms
    per-wait floor. Root cause is an M107 side effect, NOT a
    behavior bug (§4.10): the first isolated-realm call on a
    page now carries the realm-registration refresh
    (~280-340 ms measured), so step (1) consumed the time
    step (2)'s floor assumed. Fixed in the gate script
    (step 2 asserted against the load timestamp); full
    standalone re-run: **16/16 OK-lines, exit 0** (log
    `gate1-bidi-wait-for-selector-fixed.log`; step 2 resolved
    462 ms after load).
- Raw (`run-raw.sh`): **10/10** (the new
  `raw-create-realm-bidi.mjs` included).
- Gate 3 (`run-gate3.sh`): **23/23**.
- Probes: modern probes 11/11 BiDi + 11/11 CDP (inside the
  regression run, both passed); old probe 2/3 as-run
  (Wikipedia goto 10 s timeout — same known flake) →
  **3/3 release proof** (proof copy: `STEP_TIMEOUT`
  10_000→30_000 + `VEYRA_BIN` release, diff verified, run,
  deleted; log `proof-old-probe-release.log`): example
  1,123 ms, hackernews 1,510 ms, Wikipedia goto 4,241 ms,
  body 109,512 chars, textContent 146,733 chars; the
  proof-run `title` read `""` for Wikipedia while `ok: true`
  — the known probe read race, same as M106.

## §3. The WD finding (verified from the published text)

Before writing the command, the builder verified the exact
`createRealm` semantics against the WD — and found the
command is NOT in it:

- **There is no `script.createRealm` command in the published
  WD.** Zero hits for `createRealm` / `CreateRealm` in the
  W3C TR 2026-02-10 snapshot (`w3.org/TR/2026/WD-webdriver-bidi-20260210/`,
  fetched 2026-11-21), and MDN's script-module command list
  (`addPreloadScript`, `callFunction`, `disown`, `evaluate`,
  `getRealms`, `removePreloadScript` + `realmCreated` /
  `realmDestroyed`) has no `createRealm` either. A June-2026
  secondary survey of the editor's draft lists the script
  module as evaluate/callFunction/preload scripts/realms model
  — still no `createRealm`. The 2022 WG minutes record the
  design decision explicitly: "There's no explicit 'create
  sandbox' command... If it exists, use it, otherwise create a
  new one."
- The WD's sandbox model is **get-or-create** (§5.1 "get or
  create a sandbox realm"): step 1 — an empty name →
  `invalid argument`; steps 5–6 — a duplicate name returns
  the existing realm. "Get a realm from a navigable": sandbox
  null or empty string → the default realm; otherwise
  get-or-create. "Get a realm from a target": `ContextTarget`
  → get a realm from a navigable with the sandbox;
  `RealmTarget` → get a realm given the realm id — and the WD
  itself marks that step "This has the wrong error code", i.e.
  the unknown-realm error code is unsettled in the WD text.
- Consequence for this milestone: `script.createRealm` is
  Veyra implementing the planned shape **ahead of the WD**,
  following the WD's get-or-create semantics for duplicates
  (idempotent return) and the empty-name rule (`invalid
  argument`), with the plan's error codes for the rest
  (window without sandbox → `invalid argument`,
  dedicated-worker → `unsupported operation`, unknown context
  → `no such browsing context`, unknown `realm-<tab>-<n>` →
  `invalid argument`, matching the existing unknown-realm
  branch). If a later WD adds the command with different
  semantics, the command must be re-vetted against it.

## §4. Deviations from the plan / open questions settled

1. **Duplicate-sandbox `createRealm` semantics (plan §4.1) —
   settled: idempotent return.** WD §5.1 steps 5–6 ("get or
   create a sandbox realm"): a duplicate name returns the
   existing realm. No second `realmCreated` is emitted — the
   realm already exists. Unit-tested
   (`create_realm_duplicate_returns_same_id_without_event`).
2. **Unknown `realm-<tab>-<n>` in `parse_script_target`
   (plan §4.2) — settled: `invalid argument`, as the plan
   says.** The WD leaves the unknown-realm error code
   unsettled ("This has the wrong error code" on "get a realm
   from a target"), so the plan's code stands; it also matches
   the pre-existing unknown-realm branch.
   Unit-tested (`realm_target_unknown_n_is_invalid_argument`).
3. **Learned-sandbox `realmCreated` on `script.callFunction`
   (plan §4.3) — settled: yes, same as evaluate.** Both go
   through the same target resolution, and the learned event
   is attached the same way. Unit-tested
   (`learned_sandbox_call_function_registers`).
4. **Event ordering vs the new runtime's readiness (plan
   §4.4) — no flakiness observed.** The Puppeteer gate passed
   on its first run (486 / 464 / 473 ms across three
   navigations); no sleep was added to any gate script. The
   sandbox pairs come after the default pair in the
   `ContextsRecreated` arm, as the plan requires.
5. **`script.createRealm` is not in the published WD (§3).**
   The plan's §2.2 says "verify the exact semantics ... against
   the WD text" — the verification found the command absent
   from the WD through the 2026-02-10 TR. The implementation
   follows the WD's get-or-create model instead, and the
   command is documented as ahead-of-WD in the code comment
   on the dispatch arm. A re-vet is owed if the WD adds it.
6. **Plan staleness: "`8 tests there today`" (Gate 2).** The
   `dispatch.rs` `mod tests` had 65 tests before M107, not 8
   (the plan's count predates several milestones). M107 adds
   13 → **78**. The 13 run in all three workspace battery
   phases (default, realtext, nodefault — the bidi lib tests
   carry no feature gate), so the cross-check baseline is
   4568 + 3×13 = **4607** (see §2 when the battery lands).
7. **`Destroyed` registry drop is first-wins across
   connections.** `target_event_to_bidi_events` runs once per
   connection per broadcast event, so the first connection to
   process a `Destroyed` event takes the tab's registry
   entries; later connections emit only the default pair. The
   drop itself happens whether or not the session is
   subscribed (registry hygiene, not an event). In practice
   Veyra has one driver session at a time; the alternative
   (never dropping) leaks entries for every closed tab.
   Recorded, not fixed — a single-consumer forwarder would be
   a server change, not a BiDi change.
8. **Non-string `sandbox` on a target → `invalid argument`.**
   Not in the plan; the WD's `ContextTarget` requires
   `sandbox: text`, so a non-string value does not match the
   target production. (Previously it was silently ignored with
   the context branch.)
9. **Sandbox-only target (no `context`, no `realm`) →
   `invalid argument`, not `unsupported operation`.** The old
   error message ("sandbox realms are not implemented") is
   stale now that sandboxes exist; a sandbox-only object
   matches neither the WD's `ContextTarget` nor `RealmTarget`.
   No existing test pinned the old message.
10. **M107 makes the FIRST isolated-realm call on a page
    ~280-340 ms slower, and the M105 gate's step (2) floor
    broke because of it — gate fixed, engine untouched.**
    Measured with a temporary probe (deleted after the run;
    two runs): first `waitForSelector('#early')` 339 / 279 ms,
    second `#early` wait 20 / 20 ms, `#late` wait 89 / 161 ms
    with absolute resolve 448 / 461 ms after load (≈ the
    500 ms timer point). Mechanism: the first evaluate /
    callFunction with a fresh sandbox registers it and emits
    `realmCreated`; Puppeteer sets the realm id, emits
    `'updated'`, clears the cached `puppeteerUtil`, reruns the
    task and reinstalls the util — the extra round trips land
    on the first wait. Every later call is ~20 ms. The late
    node still resolves at the correct absolute time, so the
    behavior is right and the M105 gate's per-wait floor
    (250 ms, which assumed step (1) < 250 ms) was the
    artifact: step (1) + step (2) ≈ 446-453 ms in the M107
    runs vs 480 ms in M106 — same timer point, different
    split. The gate now asserts step (2) against the load
    timestamp (≥ 300 ms after load, < 15 s) and passes 16/16
    standalone. The ~300 ms first-use cost is a real,
    named consequence of the learned-sandbox design — it is
    NOT hidden: it is the price of Puppeteer learning the
    realm id on first use, and it disappears after the first
    call on the page. (A server-side "fix" would mean NOT
    emitting `realmCreated` for learned sandboxes, which is
    the feature itself.)

## §5. Open items / follow-ups (NOT this milestone)

- Re-vet `script.createRealm` against the WD if/when the
  command lands in a later WD snapshot (see §3).
- A truly separate Boa global per sandbox (a
  runtime-per-sandbox model) — explicitly out of scope (§2.6
  deviation, §6 below); it would be an engine change.
- Dedicated-worker realms (`unsupported operation` today).
- `script.addPreloadScript` `contexts` scoping (M96 §2.8);
  `evaluateOnNewDocument` (still rejected — M96 note).
- Single-consumer forwarder for the `Destroyed` registry
  drop (§4.7) — only matters with multiple simultaneous BiDi
  sessions.
- The `ContextsRecreated` arm reads the registry under a
  `Mutex` lock while building events; a poisoned lock degrades
  to "no sandbox pairs" (the `if let Ok` / `match` guards) —
  same fail-open shape as the rest of the forwarder.

## §6. Log index

- Builder logs: `~/workspace/m107-logs/` (all four suite
  drivers copied from `~/workspace/m106-logs-v/`, differing by
  exactly the `L=` line; `run-raw.sh` + `run-regressions.sh`
  additionally gain the `raw-create-realm-bidi.mjs` named run).
- Unit tests: `cargo test --offline -p veyra-bidi --lib` →
  78/78 (13 new).
- Gate 1 BiDi: `crates/veyra-bidi/tests/client/puppeteer-second-nav-bidi.mjs` → 7/7 OK-lines.
- Gate 1 raw: `crates/veyra-bidi/tests/client/raw-create-realm-bidi.mjs` → 9/9 steps.
- Battery: default 1489/0, realtext 1509/0, nodefault 1489/0,
  stub 52/0, TND 68/47; fuzz 2000/2000; M11 ✓✓;
  cross-check 4607.
- Regressions: 115/117 as-run → 117/117 effective
  (Wikipedia release proof + M105-gate fix re-run 16/16).
- Raw: 10/10. Gate 3: 23/23. Probes: modern 11/11 both;
  old probe 2/3 as-run → 3/3 release proof.
- Incident: a VM restart killed the first regressions run
  (~27/117 scripts in, no tally taken); the run was
  restarted from scratch and the partial logs deleted.

## §7. Parent verification (parent only)

### §7.1 Parent tallies — GREEN (independent re-runs, own builds)

- Gate 1 BiDi (`puppeteer-second-nav-bidi.mjs`): **7/7**,
  1st-load wait 465 ms, 2nd-nav wait **420 ms**, 3rd-nav wait
  447 ms, main-realm evaluate after 2nd nav OK. The M105 §7.3
  bound is closed: the second navigation no longer kills
  `waitForSelector` — the waits are real (~420-465 ms), not
  the 5 ms instant death.
- Gate 1 raw (`raw-create-realm-bidi.mjs`): **9/9** standalone
  (5/5 repeat runs, 5/5 parallel runs), plus the §7.4 gate-fix
  re-verified the same way.
- M105 gate standalone (`puppeteer-wait-for-selector-bidi.mjs`):
  **16/16**, exit 0 — reproducing the §4.10 phenomenon
  exactly: step (1) 288 ms (the first-use tax), step (2)
  resolved 451 ms after load on a 157 ms wait.
- Unit: `cargo test --offline -p veyra-bidi --lib` **78/78**.
- Battery (own run, `~/workspace/m107-logs-v/`, 04:42-04:59
  UTC): **default 1489/0, realtext 1509/0, nodefault 1489/0,
  stub 52/0, TND 73/47** (see §7.2 — the builder's "68/47"
  inherits the M106 miscount), fuzz **2000/2000** (slowest
  17,063 µs), M11 style ✓ geometry ✓ (both tests pass, hashes
  unchanged by construction), **cross-check 4612** =
  1489+1509+1489+52+73.
- Regressions: **116/117 as-run → 117/117 effective.**
  First parent run was 115/117 (Wikipedia flake + the §7.4
  gate race); the re-run with the fixed gate script passes
  the raw gate, leaving only the Wikipedia flake. Release
  proof (proof copy: `TIMEOUT` 10_000→30_000, `VEYRA_BIN`
  release, diff verified, run, deleted; log
  `proof-wikipedia-release.log`): exit 0, goto **5,086 ms**,
  title "Internet - Wikipedia", bodyChars 146,733.
- Raw: **10/10**. Gate 3: **23/23**.
- Probes: modern probes 11/11 BiDi + 11/11 CDP (inside the
  regression run, both passed); old probe 2/3 as-run
  (Wikipedia goto 10 s timeout — same known flake) → **3/3
  release proof** (proof copy: `STEP_TIMEOUT` 10_000→30_000
  + release binary, diff verified, run, deleted; log
  `proof-old-probe-release.log`): example 799 ms,
  hackernews 775 ms, Wikipedia goto 5,023 ms, body 109,512
  chars, textContent 146,733 chars; the proof-run `title`
  read `""` for Wikipedia while `ok: true` — the known probe
  read race, same as M106.

### §7.2 The TND "correction" is itself wrong: TND is 73/47, not 68/47

The M106 §7.4 "correction" (73 → 68) is a miscount, and this
milestone's plan and the builder's eval both inherited it.
Two independent counts of the same logs prove it:

1. Raw grep sum of every `test result` line in
   `battery-true-nodefault.log`: **73 passed / 47 failed** —
   in the M107 builder log, the M107 parent log, AND the
   M103, M104, M105, M106 parent logs (all four).
2. Paired `Running tests/X.rs` → its own `test result` line:
   **73 passed / 47 failed**, failing binaries identical
   across all of them: `bidi_locate_nodes` (3/10),
   `hit_test` (2/2), `keyboard` (0/14), `multitab` (0/12),
   `touch` (0/9) — the same 47 pre-existing js-dependent
   failures, zero drift.

The M106 parent evidently missed one 5-passed binary in a
manual tally (three binaries carry exactly 5 passed). The
consequence is a 5-point under-count in every cross-check
computed with 68 since M103: the M106 parent cross-check is
**4573**, not 4568; the M107 cross-check (builder and parent)
is **4612**, not 4607. The TND baseline is **73/47**; the
"68" must not be carried into M108. No code change follows
from this — the failing set never moved.

### §7.3 The §3 spec finding is confirmed independently

Parent checked the published spec text directly (web fetch,
2026-11-21): the W3C TR 2026-02-10 script module CDDL lists
`ScriptCommand = (script.AddPreloadScript //
script.CallFunction // script.Disown // script.Evaluate //
script.GetRealms // script.RemovePreloadScript)` — no
`script.CreateRealm`. MDN's script-module page says it
plainly: "There is no separate command for creating a sandbox
realm. You create one by passing a sandbox name alongside a
context ID in the `target` parameter of the `script.evaluate`
or `script.callFunction` command." The plan's premise ("per
the W3C script module") was wrong; the builder caught it, and
the implementation follows the WD's get-or-create model for
duplicates and empty names. `script.createRealm` is a Veyra
extension, ahead of the WD — the COMPATIBILITY row must say
so, and the re-vet is owed if the WD adds the command. The
BiDi method count is **39** only in Veyra's own counting (38
spec-shaped + 1 extension).

### §7.4 Gate-race fix (parent): the raw gate's `mark` straddled the first navigation's event batch

The parent's first regressions run failed
`bidi:raw-create-realm-bidi.mjs` at step (9): "first
realmDestroyed is `realm-2-1`, expected realm-2". This is a
GATE-SCRIPT race, not an engine bug — proven three ways:

1. **Server code read** (`dispatch.rs:3395`): the
   `ContextsRecreated` arm emits ONE `Vec` — default pair
   first, then sandbox pairs in registration order. The
   server-side order is deterministic.
2. **The script's own rule, violated by step (9).** The
   `waitForEvents` comment states broadcast events drain
   AFTER the command reply and must be polled for — but step
   (9) took `mark = events.length` immediately after the
   first navigate returned, with no drain. The navigate
   response and the event messages are independent WebSocket
   messages, so under load the split can fall mid-batch: the
   default pair lands before `mark`, the sandbox pairs after
   it — and the method-name-only predicate then reads the
   first navigation's trailing s1 pair as the second
   navigation's first pair. Exactly the observed error.
3. **Load-dependence.** The script passes 5/5 standalone and
   5/5 parallel, and passed the builder's regression run;
   it failed once in the parent's (loaded) regression run.

Parent fix (gate script only, engine untouched): after the
first navigate, drain the batch before taking `mark` — wait
for a `realmCreated` for s2 (last in registration order,
hence the last event of the batch) with the new origin.
Re-verified 5/5 parallel, no failures. The fixed script is
what the regressions re-run uses.

### §7.5 The first-use tax (§4.10) — reproduced, accepted, with the alternative named

Parent reproduced it exactly: the M105 gate's step (1) took
**288 ms** (builder: 339/279 ms), step (2) resolved 451 ms
after load on a 157 ms wait. The mechanism is as the builder
states: the first evaluate/callFunction with a fresh sandbox
registers it and emits `realmCreated`; Puppeteer sets the
realm id, emits `'updated'`, clears the cached
`puppeteerUtil`, reruns the task and reinstalls the util.
Every later call is ~20 ms. The tax is real (once per page
per sandbox, on the first isolated-realm call — which is
usually the first `waitForSelector`) and bounded, and the
behavior is correct (the late node still resolves at the
right absolute time). Accepted as the price of the
learned-sandbox design. The alternative — emitting
`realmCreated` for learned sandboxes ONLY on navigation and
explicit `createRealm`, never on first sight — would avoid
the tax (Puppeteer's internal realm matches on
type/context/sandbox, not on the old id, so the navigation
pair alone would refresh it), but would leave the realm id
unknown to raw clients until the first navigation. That
trade-off is named here for a future milestone, not taken
now: the WD's get-or-create model makes creation observable,
and the tax is ~300 ms once per page.

### §7.6 The M105 gate edit — reviewed and accepted

The builder changed step (2)'s assertion from a per-wait
floor (≥250 ms) to a load-timestamp floor (≥300 ms after
load, <15 s), with the header NOTE addendum. Parent reviewed
the edit line-by-line: the fixture and all other assertions
are untouched; step (1) still asserts <1000 ms. The old
floor measured step (1)'s slowness, not the timer — the
parent's own re-run proves it (157 ms wait, 451 ms after
load). The discriminating power for the instant-death mode
does not live in the floor: a dying wait REJECTS, and the
gate fails at the await regardless of the floor; the floor
only guards against a wait that resolves impossibly early,
and no timer can fire before ~350 ms real (engine-clock lag,
M105 NOTE). 300 ms sits below that bound with margin. The
edit is sound.

### §7.7 Deviations accepted

- **§2.6 (shared Boa global):** stated plainly in the eval
  and true by construction — sandboxed evaluates route to the
  tab's single runtime. A runtime-per-sandbox model is out of
  scope; the eval says so. No action.
- **§4.1/§4.2/§4.3:** duplicate = idempotent return, unknown
  `realm-<tab>-<n>` = `invalid argument`, learned `realmCreated`
  on `callFunction` too — all follow the WD text where it
  speaks and the plan where it does not; all unit-tested.
- **§4.7 (first-wins `Destroyed` drop across connections):**
  recorded, not fixed. In practice Veyra has one driver
  session at a time; the alternative (never dropping) leaks
  entries for every closed tab. A single-consumer forwarder
  would be a server change — named follow-up.
- **§4.8/§4.9:** non-string `sandbox` and sandbox-only
  targets → `invalid argument`. Sound (WD `ContextTarget`
  requires `sandbox: text`; the old "not implemented" message
  is stale now that sandboxes exist).
- **§4.6 (plan staleness):** the plan said "8 tests there
  today"; the count was 65. The parent's plan error, owned
  here — the count predates several milestones. The +13 is
  exact (65 → 78) and the battery +13 in each workspace phase
  matches.
- **§5 (poisoned-lock fail-open):** the `ContextsRecreated`
  arm degrades to "no sandbox pairs" on a poisoned lock —
  same fail-open shape as the rest of the forwarder. Named,
  not a finding.

### §7.8 Verdict

**GREEN.** M107 closes the M105 §7.3 bound with the event
lifecycle the plan designed: `waitForSelector` survives a
second (and third) navigation over BiDi, the raw command and
event order are proven, and the two parent-found issues (the
TND miscount, §7.2; the gate race, §7.4) are a docs correction
and a gate-script fix — neither touches the engine or the
shipped behavior. The honest deviations are stated, not
hidden: sandboxes share the tab's Boa global, and
`script.createRealm` is a Veyra extension ahead of the WD.
Suite **115 → 117**.
