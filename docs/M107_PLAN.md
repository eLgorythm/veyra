# M107 — `script.createRealm` + sandboxed `realmCreated` lifecycle (BiDi)

**Goal.** Close the M105 §7.3 bound: after a SECOND navigation over
BiDi, `waitForSelector` (and any `puppeteerUtil`-dependent call)
must work — today it dies in ~5 ms on a stale isolated-realm
handle. CDP is unaffected (Playwright polls via the main realm)
and needs nothing.

## §1. Audit facts (parent, code reads only)

### §1.1 Puppeteer 25.18.1 (pinned sources, `crates/veyra-bidi/tests/client/node_modules/puppeteer-core`)

- **`script.createRealm` is NEVER sent.** Zero hits for the command
  string across the whole `puppeteer-core` lib. The milestone name
  is the spec's name for the feature, not a description of what
  Puppeteer does — the builder must not assume Puppeteer calls it.
- The isolated realm is **purely event-driven**. `Frame` creates
  two `WindowRealm`s (`bidi/Frame.js`): default (sandbox
  `undefined`) + internal (sandbox
  `` `__puppeteer_internal_${Math.ceil(Math.random() * 10000)}` ``).
  `#createWindowRealm(sandbox)` (`bidi/core/BrowsingContext.js:303`)
  sends NOTHING — it just builds the local object (`id = ''`).
- `WindowRealm.#initialize` (`bidi/core/Realm.js`) subscribes to
  `script.realmCreated` and matches
  `type === 'window' && context === this.browsingContext.id &&
  sandbox === this.sandbox`. On match ONLY: `this.id = info.realm`,
  `executionContextId = undefined`, emit `'updated'`.
- `BidiFrameRealm` (`bidi/Realm.js`): on realm `'updated'` →
  clear the cached `internalPuppeteerUtil` and rerun all tasks
  (`taskManager.rerunAll()`). The `WaitTask` (mutation polling)
  takes `LazyArg(context => context.puppeteerUtil)`, so a stale
  cached util is what kills the second-navigation wait.
- The base `Realm` class has **NO `realmDestroyed` dispose
  handler** (only `DedicatedWorkerRealm` disposes on it). Realms
  survive navigation; only the `'updated'` signal refreshes them.
  That is why plain `page.evaluate` still works after the 2nd nav
  (M105 probe: "early") while `waitForSelector` dies.
- Puppeteer subscribes to whole modules at connect
  (`bidi/Browser.js`: `['browsingContext', 'network', 'log',
  'script', 'input']`), so `script.realmCreated` /
  `script.realmDestroyed` ARE delivered. Veyra's `subscribed_to`
  (`session.rs:131`) is module-prefix matching, so this works.

### §1.2 Veyra today

- **No `script.createRealm` command.** The dispatch table
  (`crates/veyra-bidi/src/dispatch.rs:220`) has `script.getRealms`
  but no `createRealm` arm — it falls through to
  `unknown_method`.
- **`realmCreated` never carries a `sandbox` field.**
  `realm_info` (`dispatch.rs:587`) emits only
  `{realm, origin, type, context}`. The `ContextsRecreated` arm
  (`dispatch.rs:3132`) emits the default realm's destroy+create
  pair only (same id `realm-<tabId>` — "the destroy+create pair
  tells clients the content behind it is new").
- **Sandbox-targeted evaluates work by accident of ordering.**
  `parse_script_target` (`dispatch.rs:519`) takes the `context`
  branch FIRST and silently ignores the sandbox — a target
  `{context, sandbox}` evaluates in the MAIN global. The
  "isolated realm" is the main realm. `script.getRealms`
  (`dispatch.rs:2276`) lists only one default window realm per
  browsing context.
- `script_evaluate` / `script_call_function` return
  `(Result<Value, BidiError>, Vec<BidiEvent>)` — events CAN ride
  along with a command response. The forwarder arm for
  `ContextsRecreated` is where navigation pairs are emitted.
- Realm id helper: `realm_id(target_id)` → `"realm-{target_id}"`
  (`dispatch.rs:460`). `ServerState` (`server.rs:95`) holds the
  actor, sessions, and a `network_targets` routing map — the
  sandbox registry belongs there, same pattern.

### §1.3 The failure chain (why the 1st load works and the 2nd dies)

1. 1st load: `puppeteerUtil` is installed fresh on first evaluate
   (the sandbox is ignored, so it lands in the main global) →
   `waitForSelector` passes.
2. 2nd navigation: the engine recreates the tab's Boa runtime
   (`ContextsRecreated`, `actor.rs:2658,2999`) → the installed
   util is gone with the old global.
3. Veyra emits `realmCreated` with NO sandbox → Puppeteer's
   internal `WindowRealm` never matches → no `'updated'` →
   the stale cached `puppeteerUtil` handle is reused → the
   WaitTask dies in ~5 ms ("Waiting failed").

## §2. Design

### §2.1 Sandbox registry (`ServerState`)

`HashMap<(u64 /* target_id */, String /* sandbox */), SandboxRealm>`
behind a `Mutex`, where `SandboxRealm { realm_id: String }`.
Realm id format: **`realm-<tabId>-<n>`** (`n` = per-context
counter, starting at 1). Stable across navigation — the
destroy+create pair reuses the same id, mirroring the default
realm's pattern. Registry entries are browser-level (not
session-level): sandboxes survive sessions, die with their
browsing context.

### §2.2 `script.createRealm` (spec-faithful command)

Dispatch arm per the W3C WebDriver BiDi script module (builder:
verify the exact semantics — duplicate sandbox, error codes —
against the WD text and record the section in the eval):

- `{type: "window", context, sandbox: "<name>"}` → register
  (or return the existing id if the sandbox already exists —
  idempotent), return `{"realm": "<id>"}`, and emit a
  `script.realmCreated` (with `sandbox`, `origin` of the current
  URL) to subscribed sessions.
- `{type: "window", context}` (no sandbox) → `invalid argument`
  (a second default realm cannot be created).
- `{type: "dedicated-worker", ...}` → `unsupported operation`
  (Veyra has no worker realms — honest, same as `getRealms`
  today).
- Unknown `context` → `no such browsing context`.

### §2.3 Learned sandboxes (REQUIRED for the Puppeteer gate)

Puppeteer never sends `createRealm`, so the server must learn
sandbox names from `script.evaluate` / `script.callFunction`
targets: on first sight of a `(context, sandbox)` pair, register
it and attach a `script.realmCreated` event (with `sandbox`) to
the command's returned events. This is the on-demand creation
model (evaluating with a sandbox target creates it). Without
this, the Puppeteer gate cannot pass — the builder must not
ship `createRealm` alone and declare the milestone done.

### §2.4 Navigation re-creation (the actual fix)

In the `ContextsRecreated` forwarder arm, AFTER the default
realm's destroy+create pair, emit for EACH registered sandbox
of that target, in order: `script.realmDestroyed` (old id) then
`script.realmCreated` (`{realm, origin: origin_of(new_url),
type: "window", context, sandbox}`). The sandbox pair MUST come
after the default pair: the new runtime has to be live before
Puppeteer re-installs `puppeteerUtil` into it. The gate proves
the ordering — a flaky gate is a finding, not a pass; do NOT
paper over a race with sleeps in the gate script.

On `TargetEvent::Destroyed`, emit a `realmDestroyed` per
registered sandbox of that target (in addition to the default
one) and drop the registry entries.

### §2.5 `getRealms` + target parsing

- `getRealms` lists sandboxes too: `RealmInfo` gains the
  `sandbox` field for sandboxed entries (absent for the default
  realm, exactly as the spec shapes it).
- `realm_info` gains an optional sandbox parameter for the new
  emission sites; the default-realm sites are untouched.
- `parse_script_target`: extend the `realm-` branch to accept
  `realm-<tabId>-<n>` (resolve to the tab when `n` is a
  registered sandbox of that tab; unknown `n` → `invalid
  argument`, same as today's unknown-realm branch). The
  `context` branch stays first (sandbox silently ignored at
  execution — see §2.6).

### §2.6 Honest deviation (must be stated in the eval)

**Sandboxed realms SHARE the tab's single Boa global.** There
is no separate global object per sandbox: a sandboxed evaluate
runs in the same runtime, same global, as the default realm —
the sandbox is a named alias that routes to it. That is why
the 1st load already worked, and why this milestone is about
the EVENT lifecycle, not about creating a second JS context.
A truly separate global per sandbox (a runtime-per-sandbox
model) is explicitly OUT of scope — it would be an engine
change, not a BiDi change. The eval must say this plainly,
with the consequence named: page JS can observe `puppeteerUtil`
in the main global (it already can today).

### §2.7 Non-goals

Separate Boa global per sandbox; dedicated-worker realms;
`script.addPreloadScript` `contexts` scoping (M96 §2.8);
`evaluateOnNewDocument` (still rejected — M96 note); any CDP
change (unaffected); `script.removePreloadScript` changes.

## §3. Gates

### Gate 1 — Puppeteer BiDi (the headline)

New `crates/veyra-bidi/tests/client/puppeteer-second-nav-bidi.mjs`
(ONE fixture, the M105 late-node shape: `#late` appears at
500 ms; the navigations ARE the test — no `waitForSelector`
before the first goto, and no extra reloads):

1. goto → `waitForSelector('#late')` PASSES (~500 ms).
2. goto AGAIN (same URL) → `waitForSelector('#late')` **PASSES**
   (~500 ms — assert elapsed > 100 ms, so a 5 ms instant death
   cannot pass as a false green).
3. goto a THIRD time → `waitForSelector('#late')` PASSES.
4. `page.evaluate` after the 2nd nav returns the expected value
   (regression guard for the main realm).

### Gate 1 — raw BiDi (the command + the event order)

New `crates/veyra-bidi/tests/client/raw-create-realm-bidi.mjs`
(raw WebSocket client, no Puppeteer):

1. `script.createRealm` `{type: "window", context, sandbox:
   "s1"}` → returns `{"realm": "realm-<tab>-1"}`-shaped id.
2. `script.getRealms` lists it with `sandbox: "s1"`.
3. `script.evaluate` with target `{context, sandbox: "s1"}`
   works (returns the evaluated value).
4. Duplicate `createRealm` with sandbox `"s1"` returns the SAME
   realm id.
5. `createRealm` `{type: "window", context}` (no sandbox) →
   `invalid argument`.
6. `createRealm` `{type: "dedicated-worker", ...}` →
   `unsupported operation`.
7. `createRealm` with an unknown context → `no such browsing
   context`.
8. Learned sandbox: evaluate with a FRESH sandbox name `"s2"`
   (never created) works AND a `script.realmCreated` with
   `sandbox: "s2"` arrives with the response's events.
9. Subscribe to the `script` module, navigate, assert the event
   order: `realmDestroyed`(default) → `realmCreated`(default) →
   `realmDestroyed`(`s1`) → `realmCreated`(`s1`, sandbox name +
   new origin).

### Gate 2 — unit tests + battery + fuzz + M11

- BiDi-crate unit tests in `dispatch.rs` `mod tests` (8 tests
  there today): realm-id parse/round-trip (`realm-<tab>` vs
  `realm-<tab>-<n>`, unknown `n` rejected), registry
  duplicate-create idempotence, sandbox registration on
  learned targets. No engine-level tests needed — the registry
  is server state; if the builder finds an engine seam, record
  it in the eval.
- Battery: +N new tests (unit tests only — no new engine tests
  expected), TND 68/47 must not move (corrected baseline,
  M106 §7.4), fuzz 2000/2000, cross-check 4568 + 3N, M11 ✓✓.
- Regressions 117/117, raw 10/10 (raw-create-realm joins the
  named raw runs), Gate 3 23/23, probes 11/11 both, old probe
  3/3. Suite 115 → **117**.

## §4. Deviations / open questions for the builder to settle in the eval

1. Duplicate-sandbox `createRealm` semantics (idempotent return
   vs error) — verify against the WD text, record the section.
2. Unknown `realm-<tab>-<n>` in `parse_script_target` — the
   plan says `invalid argument`; if the WD implies another code,
   follow the WD and record it.
3. Whether the learned-sandbox `realmCreated` should ALSO be
   emitted when the sandbox is first seen via `script.callFunction`
   (plan: yes, same as evaluate — both go through the same
   target resolution).
4. Event ordering vs the new runtime's readiness: if the gate's
   2nd-nav wait is flaky, the ordering fix belongs in the
   engine/forwarder, not in the gate.

## §5. Deliverables

- Code + BiDi unit tests + the two Gate 1 scripts above.
- `docs/CREATE_REALM_EVALUATION.md` §§0–6 (§7 placeholder
  untouched, parent only).
- Logs in `~/workspace/m107-logs/` (copy ALL four drivers from
  `~/workspace/m106-logs-v/`, update the hardcoded `L=` in EVERY
  one FIRST, then diff all of them against the previous
  milestone's).
- No edits to GOAL.md / ENGINE_DECISIONS.md / ARCHITECTURE.md /
  ROADMAP.md / COMPATIBILITY.md / MEMORY.md (parent wrap-up).
