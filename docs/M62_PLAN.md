# M62 — BiDi cache control (`network.setCacheBehavior` + `page.setCacheEnabled()`)

Status: **IN PROGRESS** (plan written 2026-11-10 ~22:55 WIB; builder not yet spawned)

## Goal

Cache bypass works over BiDi: the raw command `network.setCacheBehavior`
plus Puppeteer's `page.setCacheEnabled(false)` (which drives it) both
land on the engine's existing per-tab cache flag — no engine change.

## §0 — Step 0 probe (run FIRST, log it)

Before touching code, prove the gap from the running server:

1. Start `veyra bidi`, connect a raw WebSocket client, `session.new` →
   `browsingContext.create`.
2. `network.setCacheBehavior {contexts: [id], cacheBehavior: "bypass"}` →
   expected pre-M62: `unknown method`.
3. `network.setCacheDisabled {cacheDisabled: true}` → expected pre-M62:
   `unknown method` (see §1 — verify from the spec whether this
   command exists in BiDi at all).
4. Puppeteer probe: `page.setCacheEnabled(false)` → expected pre-M62:
   rejects (the BiDi command it sends does not exist yet) — record the
   exact error.

Log the probe under `~/workspace/m62-logs/step0-probe.log`.

## §1 — What the driver actually needs (parent-verified, Puppeteer-core 25.16.0)

**CORRECTION to the picked option's name (same pattern as M60's
`page.route()` correction and M61's `continueResponse` finding): the
BiDi command is `network.setCacheBehavior`, NOT
`network.setCacheDisabled`.** That second name is the CDP command
(`Network.setCacheDisabled`). Verified from Puppeteer source:

- `bidi/Page.js:560` `setCacheEnabled(enabled)`:
  `if (!this.#browserContext.browser().cdpSupported) { await
  this.#frame.browsingContext.setCacheBehavior(enabled ? 'default' :
  'bypass'); return; }` — the CDP `Network.setCacheDisabled` send
  below it only runs when a CDP connection exists.
- `bidi/Browser.js:188`: `cdpSupported` is `#cdpConnection !==
  undefined` — false for a pure-BiDi connect (Veyra's case), so the
  BiDi path is the one that runs.
- `bidi/core/BrowsingContext.js:364` `setCacheBehavior(cacheBehavior)`:
  `await this.#session.send('network.setCacheBehavior', {contexts:
  [this.id], cacheBehavior})` — the command lives in the **network**
  module, typed `'default' | 'bypass'` (`.d.ts:105`).

**The builder MUST verify `network.setCacheBehavior` against the W3C
BiDi spec (read it, do not guess) and record the exact params
(`{contexts?, cacheBehavior}`) and reply shape. It must ALSO verify
whether a BiDi `network.setCacheDisabled` exists in the spec at all —
the parent's reading is that it does NOT (it is a CDP-only name). If
the spec has no such command, it stays `unknown method` honestly, and
the milestone's headline is `setCacheBehavior` + `page.setCacheEnabled()`.
Do NOT invent a `network.setCacheDisabled` BiDi command to match the
option's label.**

## §2 — Design

### §2.1 The engine flag already exists (no engine change)

- `Engine::set_cache_disabled_for_tab(target_id, disabled)`
  (`lib.rs:2663`) inserts/removes the tab in `cache_disabled_tabs:
  HashSet<u64>` (lib.rs:443, 678; dropped on tab close, lib.rs:757).
- Document path reads it (`lib.rs:2918`, `active_tab_cache_disabled()`
  at :2672) and fetches with `fetch_raw_with_headers_no_cache` when set
  (:2999, :3042).
- Subresource path reads it (`fetch_many_logged`, lib.rs:3662) and
  passes it to the loader (`loader.rs:514`), which sets
  `entry.use_cache = !cache_disabled` (:571, :624).
- The CDP server already calls it: `EngineActor::set_cache_disabled`
  (actor.rs:1084) from the `Network.setCacheDisabled` handler
  (devtools server.rs:4083). The BiDi server calls the SAME actor
  method. The CDP comment's semantics hold: cache read AND write are
  skipped while set.

### §2.2 The BiDi arm

- New dispatch arm `"network.setCacheBehavior"` in `dispatch.rs`
  (near the other `network.*` arms, :154–168). Params:
  `cacheBehavior` required, must be `"default"` or `"bypass"` (anything
  else → `invalid argument`); `contexts` optional — absent = ALL live
  targets of the session (mirror M60's `addIntercept` absent-contexts
  rule); each context id must resolve to a live target, else
  `no such browsing context` (mirror `addIntercept`'s context
  validation, incl. the `get_target` shape).
- `"default"` → `set_cache_disabled(target, false)`;
  `"bypass"` → `set_cache_disabled(target, true)`. Reply `{}`.
- No new session state: the flag lives in the engine per tab. A tab
  created AFTER the command defaults to cache enabled — that is the
  spec's per-context semantics (the client re-sends per context;
  Puppeteer calls `setCacheBehavior` per page), NOT a Tier 1
  limitation. Do not build auto-arming for cache in this milestone.
- The command is synchronous (no pause, no pump involvement):
  `is_network_decision` does NOT gain it (it is not a decision — the
  M60 pump lesson does not apply). It goes through the normal dispatch
  path like `network.getData`.

### §2.3 What must NOT change

- CDP `Network.setCacheDisabled` behaviour: Gate 3 runs
  `playwright-network` + `cdp-network` unmodified (Playwright sends
  `setCacheDisabled` with `Fetch.enable` on route setup — M50).
- M59/M60/M61 network events + interception: the `fromCache` flag on
  `responseCompleted` is the observable for the gates; the hold/pump/
  suppression machinery is untouched.

## §3 — Files to touch (expected)

- `crates/veyra-bidi/src/dispatch.rs` — the `network.setCacheBehavior`
  arm (+ tests in the same file's test module).
- `crates/veyra-bidi/src/protocol.rs` — only if a new error code is
  needed (expected: none — reuse `invalid argument` /
  `no such browsing context`).
- New gate scripts (§5). Follow the M59/M60/M61 test layout.
- No engine, CDP, or loader change is expected. If the builder finds
  one is needed, it records it as a deviation with the evidence.

## §4 — Out of scope (Tier 2, named follow-ups)

- A BiDi `network.setCacheDisabled` command — only if the spec has
  one (see §1); otherwise it stays `unknown method`.
- Cache auto-arming for tabs created after the command (spec says
  per-context; the client re-sends).
- `Network.clearBrowserCache` over BiDi (no spec command; CDP only).
- Anything in the M63/M64/M65 queue (auto-arm for intercepts,
  `continueWithAuth`, POST + `getData` request bodies).

## §5 — Gates

Run gates SEQUENTIALLY. `cargo build --offline` (debug + release)
before any gate — the binary is the gate precondition (M59 lesson).

- **Gate 0 (Rust):** BiDi lib tests — `setCacheBehavior` validation
  (missing `cacheBehavior` → `invalid argument`; bad value e.g.
  `"off"` → `invalid argument`; unknown context →
  `no such browsing context`; absent `contexts` → all live targets;
  `"default"` clears the flag, `"bypass"` sets it — assert via the
  actor mock the M60 tests use, following that pattern). Target: all
  new tests green; existing suites unchanged.
- **Gate 1 (`crates/veyra-bidi/tests/client/puppeteer-network-cache-bidi.mjs`,
  NEW):** real Puppeteer over BiDi, fixture server that COUNTS hits per
  URL. Steps:
  1. Control: navigate doc+css+js+img twice, cache enabled → second
     load serves subresources from cache (server hit count unchanged
     for css/js/img; `responseCompleted` shows `fromCache: true`).
  2. `page.setCacheEnabled(false)` → navigate again → every
     subresource is re-fetched (hit count +1 each; `fromCache: false`
     on every `responseCompleted`).
  3. `page.setCacheEnabled(true)` → navigate again → cached again
     (hit count unchanged; `fromCache: true`).
  4. A second page with cache still enabled loads cached while the
     first page is bypassed (per-context independence — the flag is
     per target, not global).
- **Gate 2 (`crates/veyra-bidi/tests/client/raw-network-cache-bidi.mjs`,
  NEW):** raw WebSocket BiDi, fixture server with hit counts. Steps:
  `session.new` → `browsingContext.create` (×2) → subscribe `network`
  → `network.setCacheBehavior {contexts: [A], cacheBehavior:
  "bypass"}` → navigate A twice (fresh both times: hit counts rise,
  `fromCache: false`) and B twice (cached second time: hit counts flat,
  `fromCache: true`); `setCacheBehavior {cacheBehavior: "default"}`
  with NO `contexts` → navigate A + B (both cached now — absent
  contexts = all targets); unknown context → `no such browsing
  context`; bad `cacheBehavior` → `invalid argument`; missing
  `cacheBehavior` → `invalid argument`; `network.setCacheDisabled`
  → `unknown method` (recorded, §1).
- **Gate 3 (CDP + M59/M60/M61 BiDi, unmodified):**
  `playwright-network` + `cdp-network` + `playwright-intercept` +
  `cdp-intercept` all `{"ok":true}`; M59 `puppeteer-network-bidi` +
  `raw-network-bidi`, M60 `puppeteer-network-intercept-bidi` +
  `raw-network-intercept-bidi`, M61 `puppeteer-network-response-bidi` +
  `raw-network-response-bidi` all steps OK.
- **Regression:** the full suite (20 Gate 1 + 30 Gate 2 + 11 BiDi
  Puppeteer + 3 extras + 3 raw scripts run separately). Every script
  green except possibly the known environmental
  `playwright-wikipedia` flake (prove it the M59/M60/M61 way: release
  30 s-timeout copy + `curl`; never weaken the gate, never claim
  65/65 when it fails).
- **Battery / M11 / fuzz / true-no-default:** as every milestone —
  default, real-text, no-default, stub, paint, bidi, devtools counts;
  M11 style + geometry hashes unchanged
  (`0x6a9085a8656cf962` / `0xcb0928bc735737b3`,
  `0x4ce347036db9a169` / `0x4b8561e050956a0d` /
  `0x8c6fc9f7a14434c7` / `0xbe223f555cf2551a` /
  `0xd91d7e71817466e3` / `0x096f805fbe8b3dbc`); fuzz 2000/2000,
  0 panics; true-no-default 70/47 with the failure set byte-identical
  to M56's. Battery runs use `--no-fail-fast`; copy
  `~/workspace/m58-logs-v/run-battery.sh` to
  `~/workspace/m62-logs-v/` and update its hardcoded `L=` FIRST.
  Logs outside /tmp. The parent's verification dir is
  `~/workspace/m62-logs-v/`; the builder's is `~/workspace/m62-logs/`.

## §6 — Eval doc

Write `docs/NETWORK_CACHE_BIDI_EVALUATION.md` with §§1–6 (scope,
design, driver evidence, gates with measured numbers, deviations).
§7 is the parent's independent verification — the builder does NOT
write it.

## References (read before building)

- `docs/M60_PLAN.md` + `docs/NETWORK_INTERCEPT_BIDI_EVALUATION.md`
  (the absent-contexts rule, context validation, `no such browsing
  context`) and `docs/INTERCEPTION_EVALUATION.md` (M50 — the engine
  cache flag) and `docs/NETWORK_RESPONSE_BIDI_EVALUATION.md` (M61 —
  the `fromCache` observable + the gate layout).
- `crates/veyra-engine-api/src/lib.rs:2663-2673`
  (`set_cache_disabled_for_tab`, `active_tab_cache_disabled`),
  `:2918` / `:2999` / `:3042` (document path), `:3662`
  (`fetch_many_logged`), `crates/veyra-resource/src/loader.rs:506-571`
  (`cache_disabled` → `use_cache`).
- `crates/veyra-devtools/src/actor.rs:1084`
  (`set_cache_disabled`), `crates/veyra-devtools/src/server.rs:4077-4100`
  (CDP `Network.setCacheDisabled` handler — mirror the engine call).
- `crates/veyra-bidi/src/dispatch.rs:154-168` (network command arms).
- Puppeteer-core 25.16.0: `bidi/Page.js:560-569` (`setCacheEnabled`),
  `bidi/core/BrowsingContext.js:364-368` (`setCacheBehavior` →
  `network.setCacheBehavior {contexts, cacheBehavior}`),
  `bidi/core/BrowsingContext.d.ts:105`, `bidi/Browser.js:188`
  (`cdpSupported`).
