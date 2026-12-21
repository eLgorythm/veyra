# M134 — PLAN: `navigator.userAgent` + `navigator.platform`

**Milestone:** M134 — third of the six-DEFERRED chain (El 2026-11-23 17:44 "Gas semua")
**Chain (delegated order, no choice opens between milestones):** M132 classList ✓ → M133 firstElementChild ✓ → M134 navigator.userAgent/platform → M135 import.meta.resolve → M136 import maps → M137 cross-origin modules
**Status:** PLAN
**Eval doc:** `docs/NAVIGATOR_USER_AGENT_EVALUATION.md` (§§0–6 builder, §7 parent, §8 logs)
**Wrap-up numbers:** ED **§141**, ARCH **§3.137**
**Builder logs:** `~/workspace/m134-logs/`, parent `~/workspace/m134-logs-v/`, drivers copied from `m133-logs-v/`
**Baselines (parent-verified M133, final):** battery 1595/1615/1595/52, TND 73/47, fuzz 2000/2000, cross-check 4930/47; regressions 158; raw 16/16, Gate 3 23/23, probes 11/11 both, old probe 2/3 as-run (Wikipedia flake, proven); jscompat 72/0/4 both paths.

## §0. Summary

`navigator.userAgent` / `navigator.platform` are DEFERRED in Testing #3: `navigator` is a plain object with exactly ONE property (`maxTouchPoints`, M40). The work is two getters — but the real decision is WHICH strings, because the repo currently holds THREE different UA-flavored strings and the anti-detect research (2026-11-11) already decided the principle: TRUTH first — one coherent Veyra identity, never a spoofed Chrome string. `navigator.userAgent` must be byte-identical to the string the engine actually sends on the wire. `navigator.platform` must be a truthful host-derived value.

## §1. Evidence (parent-audited, 2026-11-23)

- **`navigator` today** (`bindings.rs:6964-6977`, installed `install_globals` :8471-8473, per runtime creation — each sandbox gets its own navigator object with the same values): a plain object, one getter `maxTouchPoints` over `HostState::max_touch_points` (`runtime.rs:1064`, `Cell<u32>`, 0 default). The doc comment (:6959-6962) says "no `userAgent`, no `platform`, no other property — never fake them."
- **The wire UA** (`veyra-net/src/client.rs:39`): `NetConfig.user_agent` default = `"Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)"`, sent as the HTTP `user-agent` header (:909). The engine's fetch client is built from `NetConfig::default()` (`veyra-engine-api/src/lib.rs:707`). A unit test already asserts it starts with `"Veyra/"` (:1387).
- **Two OTHER UA strings live in the repo** — the audit must resolve them, not ignore them:
  - `veyra-core/src/config.rs:63`: `Config.user_agent` = `format!("Veyra/{version} (Veyra Core/{version})")` (CARGO_PKG_VERSION — the protocol test pins 0.1.0, so `"Veyra/0.1.0 (Veyra Core/0.1.0)"`).
  - `veyra-devtools/src/protocol.rs:252,506`: CDP `Browser.getVersion` `user_agent` = `"Veyra/0.1.0 (Veyra Core/0.1.0)"`, sourced from `engine.browser().config.user_agent` (`actor.rs:2015`), with a test asserting it starts with `"Veyra/"` (`actor.rs:3981`).
  - `veyra-resource/src/loader.rs:607` reads `self.client.borrow().config().user_agent` — the builder must confirm which client's config that is (expected: the veyra-net `HyperClient` → the wire UA above).
  - So today the engine sends ONE string on the wire and reports a DIFFERENT string over CDP `getVersion`. That incoherence predates M134; M134 must not add a third live value.
- **`platform`: nothing exists.** No platform string anywhere in the Rust sources.
- **Worker scope:** `navigator` is ABSENT in workers (`worker_bindings.rs:892`, "is ABSENT, honestly"; Tier 2 per the module doc :28). Window scope only — see §2.3.
- **jscompat pins the absence in BOTH scripts** (`jscompat-bidi.mjs:307-310`, `jscompat-cdp.mjs:310-313`): probe `maxTouch:0,ua:undefined,platform:undefined` + `deferred('(F) navigator.userAgent/platform', 'navigator exposes {maxTouchPoints} only (bindings.rs:6780); ...')`. NOTE: the deferred text cites `bindings.rs:6780` — stale; the code is at :6964 now. The probe text is built in the SHARED fixture `tests/jscompat-fixtures/browser-apis.html:74-77` (it writes `typeof navigator.userAgent` / `typeof navigator.platform`) — one fixture edit covers both drivers. `docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md`: row 120 (`navigator (maxTouchPoints only)` → PASS partial), row 121 (`navigator.userAgent/platform` → DEFERRED), DEFERRED-list row 197, §J line 255.

## §2. Design

### §2.1 `userAgent` — one source of truth, the wire string

- Extract a `pub const` (e.g. `VEYRA_USER_AGENT`) in `veyra-net` holding `"Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)"`. `NetConfig::default()` uses it (no behavior change — the literal moves, the value does not).
- `build_navigator` returns that const for `userAgent` (a getter over the const; `veyra-js` already depends on `veyra-net` optionally, `Cargo.toml:39` — the builder confirms the feature wiring, since `build_navigator` lives in the `js` feature).
- **No duplicated literal anywhere.** A gate check pins the exact JS value; a veyra-net unit test pins `NetConfig::default().user_agent == VEYRA_USER_AGENT`.
- **The CDP `getVersion` UA is audited, not silently left:** the builder reads `actor.rs:2015` + `config.rs:63` and records in the eval doc whether the CDP value now matches `navigator.userAgent`. If it does not, the builder EITHER unifies it onto the same const (preferred — one identity everywhere, and the `actor.rs:3981` test still passes since the const starts with `"Veyra/"`) OR records a deliberate, evidenced reason it must differ (e.g. a distinct CDP contract). What is forbidden is adding `navigator.userAgent` as a third live value without examining the other two.

### §2.2 `platform` — truthful, host-derived, compile-time

- A helper next to `build_navigator` deriving the value from `std::env::consts::{OS, ARCH}` at compile time: `format!("Linux {}", ARCH)` for `linux`/`android` targets (`ARCH` as-is: `x86_64`, `aarch64`, …); other OSes use the capitalized OS name + ARCH. On this host the value is `"Linux x86_64"` — the gates pin exactly that (with a comment that it is the host value).
- NOT hardcoded as a plain literal: the same code must give the right answer on Android (`"Linux aarch64"`). NOT spoofed: no `"Win32"` / `"MacIntel"` unless the host actually is one.
- Rationale (recorded for the eval doc): Chrome's legacy `navigator.platform` values are exactly this shape (`"Linux x86_64"`, `"Linux armv81"`, `"Win32"`, `"MacIntel"`); Veyra reports its own host in the same shape.

### §2.3 Scope (do NOT build)

- Window scope only. Worker `navigator` stays ABSENT (Tier 2, `worker_bindings.rs:892`) — record as a follow-up.
- `navigator.userAgentData` NOT in scope — record as a follow-up.
- No other navigator properties (`language`, `onLine`, `hardwareConcurrency`, …) — NOT in scope.
- `maxTouchPoints` untouched (still 0 by default, still driven by emulation).

## §3. Implementation

1. `veyra-net`: `pub const VEYRA_USER_AGENT`; `NetConfig::default()` uses it; unit test pins const == default.
2. `veyra-js` `build_navigator`: add `userAgent` + `platform` getters (getter-only, same `native_fn` + `define_accessor` shape as `maxTouchPoints`). Update the doc comment (:6959-6962) — the "never fake them" line stays as the principle, the property list changes.
3. CDP `getVersion` UA audit (§2.1): unify onto the const, or record the evidenced reason it differs. The eval doc states the outcome explicitly.
4. Engine tests: new `crates/veyra-engine-api/tests/navigator_user_agent_platform.rs` (M132/M133 shape, existing harness only): exact UA string, platform `"Linux x86_64"` on this host, `maxTouchPoints` still 0, read-only (assignment is a silent no-op, value unchanged), UA does not contain `"Chrome"`/`"Mozilla"`. Name the test count explicitly — it drives the battery delta.
5. Gates (§4). Battery / regressions / raw / Gate 3 / probes / jscompat (§5).
6. Update the SHARED jscompat fixture (`browser-apis.html:74-77`: read the VALUES, not the `typeof`s) + BOTH scripts' (F) check strings + drop the deferred entry in both + `JAVASCRIPT_COMPATIBILITY_RESULTS.md` (row 121 → PASS (M134), row 120 stays as-is — the surface is now fuller but the row's claim is unchanged; DEFERRED-list row 197 removed).

## §4. Gates

Two permanent driver gates, both drivers, 8 checks each. Negative control REQUIRED (0/8 on the unmodified tree).

### Gate 1 — Puppeteer BiDi `crates/veyra-bidi/tests/client/puppeteer-navigator-user-agent-bidi.mjs`

### Gate 2 — Playwright CDP `crates/veyra-devtools/tests/client/playwright-navigator-user-agent.mjs`

Checks (same list both drivers, loopback fixture only, every evaluate races a 10 s watchdog):
1. `navigator.userAgent === 'Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)'` (exact).
2. `navigator.platform === 'Linux x86_64'` (exact — the host value; comment in the gate says so).
3. `typeof navigator.userAgent === 'string'` and `typeof navigator.platform === 'string'`.
4. No spoof: `userAgent` contains neither `'Chrome'` nor `'Mozilla'`.
5. `navigator.maxTouchPoints === 0` (unchanged surface).
6. `typeof navigator === 'object'` and `navigator !== null`.
7. Read-only: `navigator.userAgent = 'x'` (sloppy) leaves the value unchanged.
8. Same singleton per realm: `window.navigator.userAgent === navigator.userAgent` (and `window.navigator === navigator`).

## §5. Expected tallies

- Battery **1595/1615/1595/52 + (engine-test delta × 3 phases if any)**, TND **73/47**, fuzz **2000/2000**, M11 ✓✓, cross-check **4930/47 + (delta × 3)** — the builder must name any engine-test delta explicitly in the eval doc; if no engine test is added, tallies match M133 exactly.
- Regressions **158 → 160** (the two new gate scripts join via the `puppeteer-*.mjs` / `playwright-*.mjs` globs); raw **16/16**; Gate 3 **23/23**; probes **11/11 both**; old probe **3/3** modulo the known Wikipedia goto-timeout flake (prove it with the standing release-binary procedure if it appears); jscompat **72/0/3 both paths** (navigator.userAgent/platform leaves DEFERRED; remaining 3: import.meta.resolve, import maps, cross-origin modules).
- If any tally differs from the above (other than the named engine-test delta), stop and investigate.

## §6. Risks

1. **A third live UA value.** The repo already has two (wire vs CDP `getVersion`). The plan's §2.1 audit exists precisely so M134 does not add a third. If unification of the CDP value turns out to touch more than the const + one test, the builder records the reason and leaves it — but the eval doc must say so with the exact evidence.
2. **The `js` feature wiring.** `veyra-net` is an OPTIONAL dependency of `veyra-js` (`Cargo.toml:39`, behind the `js` feature). If `build_navigator` cannot see the const in some feature combination, the builder must say so with the exact compiler error — do not duplicate the literal as a fallback.
3. **The jscompat fixture is shared.** One edit to `browser-apis.html` covers both drivers — but BOTH scripts' (F) check strings must be updated to match, or one path goes red. The builder updates all three files and the parent re-runs jscompat on both paths.
4. **Platform on other hosts.** The gate pins `"Linux x86_64"` because the gate runs on this host. If a future host differs, the GATE is host-specific, not the engine — the engine derives it. The gate comment must say that.
