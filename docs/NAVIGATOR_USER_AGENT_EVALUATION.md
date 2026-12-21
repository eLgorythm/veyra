# M134 — EVALUATION: `navigator.userAgent` + `navigator.platform`

**Milestone:** M134 — Testing #3 JS-compat DEFERRED `navigator.userAgent/platform`
**Status:** BUILT (El 2026-11-23 17:44 WIB: "Gas semua" on the parent's "Lanjut apa" pick — build ALL six DEFERRED JS-compat items chain-style, order delegated; M134 is the THIRD: classList ✓ → firstElementChild ✓ → navigator.userAgent/platform → import.meta.resolve → import maps → cross-origin modules)
**Plan:** `docs/M134_PLAN.md`
**Wrap-up numbers:** ED **§141**, ARCH **§3.137**
**Builder logs:** `~/workspace/m134-logs/`, parent `~/workspace/m134-logs-v/`
**Baselines (parent-verified M133, final):** battery 1595/1615/1595/52, TND 73/47, fuzz 2000/2000, cross-check 4930/47; regressions 158; raw 16/16, Gate 3 23/23, probes 11/11 both, old probe 2/3 as-run (Wikipedia flake, proven); jscompat 72/0/4 both paths.

## §0. Summary

Testing #3 left `navigator.userAgent/platform` DEFERRED — `navigator`
exposed `{maxTouchPoints}` only (M40). M134 binds two getter-only
accessors in `build_navigator`: `userAgent` returns the ONE shared
identity, and `platform` is derived at compile time from the host.
The strings are the whole milestone, and the audit found the repo
holding THREE UA-flavored values; M134 ends with ONE: a single
`pub const VEYRA_USER_AGENT` in `veyra-core` (deviation §5.1 — the
plan suggested `veyra-net`, which cannot host it without a dependency
cycle) read by all three former owners: the wire client
(`NetConfig::default()`), the engine config (`Config::default()` —
which also unifies CDP `Browser.getVersion`, whose value CHANGES as a
consequence, §5.1), and `navigator.userAgent`. No copied literal
remains in Rust code outside the const itself (one doc example cites
it); gates and tests carry the expected value by design, as every
gate does.

Two new permanent driver gates, 8 checks each, both **8/8** on the
fixed tree, with the required live negative control (**0/8** both,
first run — no gate correction needed, §4.3). Battery tallies move
exactly by the test delta: **1601/1621/1601/52 CLEAN as-run**
(attempt 2; attempt 1 was killed deliberately mid-realtext by the
builder after its default phase exposed the two absence-pinning
tests, §5.4 — partial discarded, full re-run), TND 73/47, fuzz
2000/2000, M11 ✓✓, cross-check **4948/47**. Regressions 158 →
**160/160 CLEAN as-run** (no Wikipedia flake this time). Raw 16/16,
Gate 3 23/23, probes 11/11 both, old probe **3/3**. jscompat
**72/0/3 both** — navigator.userAgent/platform leaves DEFERRED; the
pass count stays 72 because the (F) probe check was ALREADY a pass
(it asserted absence, now asserts presence) — the same miscount
shape as M132 §5.6 / M133 §5.2. No capability-matrix row exists
for userAgent/platform (grep: nothing) — none added.

## §1. Problem and evidence

Testing #3 (2026-11-22) recorded `navigator.userAgent/platform` as
DEFERRED with the evidence "`navigator` exposes `{maxTouchPoints}`
only". Real pages and libraries read `navigator.userAgent` constantly
(for feature detection, analytics, and bot checks); without it, any
such read yields `undefined` and downstream `.includes(...)` calls
throw. The anti-detect research (2026-11-11) had already decided the
principle: TRUTH first — one coherent Veyra identity, never a spoofed
Chrome string. The plan's audit (§1) found the repo violating that
principle in miniature: the engine sent `"Veyra/0.1 (Veyra Core;
+https://0xfndlabs.my.id)"` on the wire (`NetConfig::default()`,
used by the engine's `HyperClient` at `lib.rs:707` and read by the
resource loader at `loader.rs:607` via `HttpClient::config()`),
while CDP `Browser.getVersion` reported `"Veyra/0.1.0 (Veyra
Core/0.1.0)"` (`Config::default()`, `config.rs:63`, via
`actor.rs:2015`).

## §2. Design

### §2.1 One const, three readers (plan §2.1, home deviated — §5.1)

`pub const VEYRA_USER_AGENT: &str` lives in `veyra-core/src/config.rs`
(:41) and is re-exported from `veyra-core`'s lib (`pub use
config::{Config, SearchEngine, VEYRA_USER_AGENT}`). Readers:
- `veyra-net` `NetConfig::default()` (`client.rs:39`) — the wire UA,
  unchanged in value (the literal moved, nothing else).
- `veyra-core` `Config::default()` (`config.rs:63`) — the CDP
  `getVersion` UA. Its value CHANGES from `"Veyra/0.1.0 (Veyra
  Core/0.1.0)"` to the wire string (unification, §5.1). The
  `actor.rs:3981` test (asserts `starts_with("Veyra/")`) still
  passes; the `protocol.rs:506` test now constructs its
  `VersionInfo` from the const instead of a copied literal, and
  the doc comment at `protocol.rs:251` cites the new value.
- `veyra-js` `build_navigator` (`bindings.rs`) — `navigator.userAgent`
  is a getter over the const. `veyra-js` already imports from
  `veyra_core` (`bindings.rs:78`); the `js` feature wiring needed
  no change (`veyra-net` is optional behind `js`, but the const is
  reached via `veyra-core`, which `veyra-js` depends on
  unconditionally).

### §2.2 `platform` — truthful, host-derived, compile-time

`navigator_platform()` (`bindings.rs`, next to `build_navigator`)
derives the value from `std::env::consts::{OS, ARCH}`: `"Linux"` for
`linux`/`android` targets (Android is a Linux kernel — Chrome on
Android reports `"Linux"` too), capitalized OS name otherwise, plus
ARCH as-is. On this host: `"Linux x86_64"`; on Android aarch64 the
same code yields `"Linux aarch64"`. No hardcoded literal, no
`"Win32"`/`"MacIntel"` spoof.

### §2.3 Tests — count discipline (battery delta named explicitly)

- **0 new unit tests in `veyra-js`**; **1 strengthened unit test in
  `veyra-net`**: `config_defaults_are_sane` now also asserts
  `NetConfig::default().user_agent == VEYRA_USER_AGENT` (the
  `starts_with("Veyra/")` assertion stays).
- **6 engine tests** in the new
  `crates/veyra-engine-api/tests/navigator_user_agent_platform.rs`
  (the M132/M133 shape: `Engine::new` + `load_html` +
  `evaluate_js` helpers; no new harness): exact UA string, platform
  exact on Linux x86_64 (cfg-gated — the exact pin is host-honest),
  platform shape with no spoof (host-independent), maxTouchPoints
  still 0, getter-only via property descriptor (no setter), UA
  starts with `Veyra/` and contains no Chrome/Mozilla.
- **2 pre-existing tests updated** (they pinned the old absence —
  §5.4): `runtime.rs::unimplemented_web_apis_are_reference_errors`
  (now asserts the exact UA via the const + platform presence) and
  `touch_event.rs::navigator_max_touch_points_default_zero` (absence
  assertions replaced by `typeof ... === 'string'` presence
  assertions; the exact values are pinned in the new engine test
  file + gates, not duplicated here).
- **Battery delta: +6 per js phase** (default, realtext,
  nodefault): 1595→1601, 1615→1621, 1595→1601. Stub stays 52,
  TND stays 73/47. Cross-check 4930+18 = **4948/47**.

### §2.4 Non-goals (all held)

Worker `navigator` stays ABSENT (`worker_bindings.rs:892`, Tier 2).
No `navigator.userAgentData`. No other navigator properties
(`language`, `onLine`, `hardwareConcurrency`, …). `maxTouchPoints`
untouched (still 0 by default, still driven by emulation). No
ENGINE_DECISIONS / ARCHITECTURE / ROADMAP / COMPATIBILITY /
MEMORY.md / GOAL.md edits (wrap-up's job).

## §3. Implementation

- **`crates/veyra-core/src/config.rs` (const + default):**
  `VEYRA_USER_AGENT` at :41; `Config::default()` uses it (:63).
  The now-unused `let version = env!("CARGO_PKG_VERSION");` line
  was removed (it would warn). Re-exported in `lib.rs:24`.
- **`crates/veyra-net/src/client.rs` (wire UA):**
  `NetConfig::default()` uses the const (:39); unit test pins
  const == default.
- **`crates/veyra-js/src/bindings.rs` (the two accessors):**
  `navigator_platform()` helper + `userAgent` / `platform`
  getters in `build_navigator`, same `native_fn` +
  `define_accessor` shape as `maxTouchPoints`, getter-only
  (via the existing `js_str` helper). Doc comment (:6959-6962)
  updated — the "never fake them" principle stays, the property
  list changes from one to three.
- **`crates/veyra-devtools/src/protocol.rs` (CDP coherence):**
  doc comment (:251) + test literal (:506) now use/cite the const.
  No change to `actor.rs:2015` — it reads
  `engine.browser().config.user_agent`, which is now the unified
  value by construction.
- **jscompat (both scripts + shared fixture):**
  `tests/jscompat-fixtures/browser-apis.html:74-77` now reads the
  VALUES (`navigator.userAgent`, `navigator.platform`) instead of
  their `typeof`s; both scripts' (F) check asserts
  `'maxTouch:0,ua:Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id),platform:Linux x86_64'`
  and the `deferred('(F) navigator.userAgent/platform', …)` entry
  is dropped from both.
- **`docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md`:** table row 121
  `navigator.userAgent/platform` → yes/✓/✓/PASS (M134); row 120
  (`navigator (maxTouchPoints only)` → PASS partial) unchanged;
  DEFERRED-list row 197 removed. (The doc is otherwise the
  2026-11-22 audit snapshot — see M132 §5.8.)

## §4. Gates

Two NEW permanent driver gates, 8 checks each per plan §4,
every evaluate racing a 10 s watchdog, loopback fixture only.
Both run against the **debug** binary (gate scripts do not
rebuild; `cargo build --offline` debug + release first, exit 0).

### §4.1 Gate 1 — BiDi `crates/veyra-bidi/tests/client/puppeteer-navigator-user-agent-bidi.mjs`

**8/8, exit 0** (`m134-logs/gate-bidi.log`). Checks: 1 userAgent
exact wire string; 2 platform exact host value (`Linux x86_64`,
gate comment says the GATE is host-specific, not the engine);
3 both are strings; 4 no Chrome/Mozilla in the UA; 5
maxTouchPoints still 0 AND both accessors present; 6 navigator
is a non-null object AND carries userAgent; 7 read-only (sloppy
assign is a no-op); 8 `window.navigator === navigator` with the
same exact UA.

### §4.2 Gate 2 — CDP `crates/veyra-devtools/tests/client/playwright-navigator-user-agent.mjs`

**8/8, exit 0** (`m134-logs/gate-cdp.log`). Same 8 checks,
same fixture, Playwright over CDP.

### §4.3 Negative control (REQUIRED, run live on the unmodified tree)

Method: modified files backed up to
`m134-logs/negctl-backup/`; the accessor block reverted from
`bindings.rs` (python exact-string removal, asserted count 1)
and the new test file moved aside; debug rebuilt (grep: 0
`define_accessor(&nav, "userAgent"` / `"platform"` refs in
`bindings.rs`); both gates run; files restored and verified
byte-identical (`diff` clean), debug + release rebuilt, both
gates re-run 8/8 (`m134-logs/gate-bidi.log`, `gate-cdp.log` —
overwritten with the post-restore runs).

- **First negctl run: 0/8 both, exit 1**
  (`m134-logs/gate-bidi-negctl.log`,
  `m134-logs/gate-cdp-negctl.log`). NO gate correction was
  needed — every check fails on the unmodified tree WITHOUT a
  `present` guard: checks 1, 2, 3 fail with `false`
  (`undefined === '...'` is false, `typeof undefined` is
  `'undefined'`); check 4 throws the absence TypeError
  (`.includes` on `undefined`); checks 5, 6 fail on their
  `'userAgent' in navigator` guard (`maxTouchPoints: 0` and
  `type: 'object'` are BOTH true there — the guards are what
  make them fail, §5.3); check 7 fails because assigning to the
  plain-object navigator CREATES the property (`'x'`);
  check 8 fails because `window.navigator.userAgent` is `'x'`
  after check 7's assignment (`same: true`, `ua: 'x'`).

## §5. Deviations

1. **The const lives in `veyra-core`, not `veyra-net` (plan §2.1
   said `veyra-net`).** The plan's suggestion is unworkable for
   the CDP half: `veyra-core` has no `veyra-net` dependency, and
   adding one would create a cycle (`veyra-net` already depends
   on `veyra-core`). `veyra-core` is depended on by ALL THREE
   readers (`veyra-net`, `veyra-js`, `veyra-devtools` via
   `veyra-engine-api`), so it is the only crate that can host a
   single source of truth with zero new dependencies and zero
   cycles. Consequence, and the reason this is a deviation worth
   recording rather than a silent move: the CDP `getVersion` UA
   is UNIFIED, not merely audited — `Config::default()` now
   returns the wire string, so `Browser.getVersion`'s
   `userAgent` changes from `"Veyra/0.1.0 (Veyra Core/0.1.0)"`
   to `"Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)"`.
   That is the plan's preferred outcome (§2.1: "unify onto the
   same const"), reached via a different home. The only UA
   literal left in Rust code is the const itself (plus one doc
   example citing it); the old literal survives only in
   `docs/M134_PLAN.md` (the pre-M134 audit record — correct to
   leave) and in test/gate expected values (pins, by design).
2. **First engine-test run was 5/6 — the TEST was wrong, not
   the engine.** `user_agent_getter_only_no_setter` declared
   `const d` in each of its two `evaluate_js` steps; Boa rejects
   a duplicate lexical declaration across evaluates in the same
   realm — the M133 §5.1 trap, same cause, second occurrence.
   Fixed in the test only: `var` instead of `const`, with a
   comment recording why. No engine change. Post-fix: 6/6.
3. **Gate checks 5, 6, 8 carry presence/exact-value guards the
   plan's bare texts lack.** As written in the plan, check 5
   (`maxTouchPoints === 0`), check 6 (`typeof navigator ===
   'object'`, non-null), and check 8 (`window.navigator ===
   navigator` + `window.navigator.userAgent ===
   navigator.userAgent`) ALL pass vacuously on the unmodified
   tree (`undefined === undefined` is true). Each now also
   asserts the new accessors (`'userAgent' in navigator`,
   `'platform' in navigator`, the exact UA string). The plan's
   substance is preserved (maxTouchPoints is still asserted
   `=== 0`, the singleton is still asserted); the guards are
   the M132 `present`-guard lesson applied proactively, and the
   negctl (§4.3) proves they work: 0/8 with no gate correction.
4. **Battery attempt 1 was killed deliberately by the builder,
   mid-realtext — not by a VM restart.** Its default phase
   finished 1599/2: the two failures were pre-existing tests
   pinning the old absence —
   `runtime::tests::unimplemented_web_apis_are_reference_errors`
   (`navigator.userAgent must not exist`, `runtime.rs:5129`)
   and `touch_event.rs::navigator_max_touch_points_default_zero`
   (`navigator.userAgent === undefined`, `touch_event.rs:233`).
   Both are absence pins whose behavior M134 intentionally
   changes — the same class as the jscompat (F) check flip, not
   engine bugs. The builder killed the run (SIGTERM, partial
   discarded), updated both tests in the tests only (§2.3),
   verified them in isolation (1/1 each), and re-ran the full
   battery from scratch. Attempt 1 is never tallied; its
   default-phase evidence (1599/2, the two named failures) is
   recorded here. Attempt 2 is the tallied run.
5. **Battery attempt 2 was slow** (default ~12 min, realtext
   ~12 min, nodefault ~12 min vs ~6 min per phase in M133) —
   a loaded VM, not a code change; all phases exit 0 and the
   tallies are exact.
6. **jscompat tally is 72/0/3, not 73/0/3:** the (F) probe check
   was ALREADY one of the 72 passes in M133 (it asserted
   `ua:undefined,platform:undefined`; now it asserts the real
   values). Removing the deferred entry drops the total 76 →
   75. Same miscount shape as M132 §5.6 / M133 §5.2 (the plan's
   "72/0/3" pass count was right; only the arithmetic behind it
   needed the note).

## §6. Tallies (builder)

- **Builds:** debug + release `cargo build --offline`, exit 0
  (3 pre-existing warnings each — `bindings.rs:918,939`,
  `observer.rs:215`; none in new code). Post-restore rebuild:
  same.
- **Engine tests:** `navigator_user_agent_platform.rs` 6/6
  (first run 5/6 — test bug, §5.2, fixed in the test only).
  `veyra-net` `config_defaults_are_sane` 1/1 (now pins const ==
  default).
- **Gates (own runs, fixed tree):** BiDi **8/8**, CDP **8/8**,
  exit 0. Negative control (unmodified tree): **0/8 both**
  (first run, no gate correction — §4.3). Post-restore re-run:
  **8/8 both**.
- **Battery (attempt 2 — full re-run after attempt 1 was killed
  deliberately mid-realtext by the builder, partial discarded;
  attempt 1 default was 1599/2 with the two absence-pinning
  tests of §5.4, fixed in the tests only):**
  **1601/1621/1601/52 CLEAN as-run**, TND **73/47**, fuzz
  **2000/2000** (slowest 11,238 µs #0), M11 style ✓ + geometry
  ✓, cross-check **4948/47**. The +6 delta is pinned in the
  logs (`tests/navigator_user_agent_platform.rs` binary runs 6/6
  in each js phase). TND failed names byte-identical to M133.
- **Regressions: 160/160 CLEAN as-run**
  (`regressions-out.log`: `REGRESSIONS: pass=160 fail=0`).
  Both new gates **8/8 inside the run**. No Wikipedia flake
  this time.
- **Raw: 16/16** (`raw-out.log`, exit 0).
- **Gate 3: 23/23** (`gate3-out.log`, exit 0).
- **Probes: 11/11 both** (`probe-bidi.log`: 11 ×
  `firstFailure: null`; `probe-cdp.log`: 11 ×
  `"firstFailure":null`; both exit 0).
- **Old probe: 3/3** (`probe-old.log`): example + Hacker News +
  Wikipedia all pass (no flake this time).
- **jscompat: 72/0/3 both, exit 0** (`jscompat-bidi.log`,
  `jscompat-cdp.log`). Deferred remaining, in order:
  import.meta.resolve (M135), import maps (M136),
  cross-origin modules (M137).

## §7. Parent verification

- **Code read (own).** The §5.1 deviation is justified from the
  crate graph: `veyra-net/Cargo.toml:29` depends on `veyra-core`,
  so a `veyra-net`-hosted const would cycle — `veyra-core` is the
  only zero-new-dep home, and it is depended on by all three
  readers. The const is read in exactly three places:
  `NetConfig::default()` (`client.rs:40`), `Config::default()`
  (`config.rs:70`), `build_navigator` (`bindings.rs:6996`).
  Grep over `crates/` finds no other UA literal in Rust outside
  the const, one doc example (`protocol.rs:252`), and test/gate
  pins — `protocol.rs:507/515` `"Veyra/0.1.0"` is the `Browser`
  version field, not a UA. The two updated absence-pinning
  tests are honest strengthening, not weakening:
  `runtime.rs:5131-5137` now asserts `navigator.userAgent`
  equals the const byte-for-byte (`"navigator.userAgent is the
  wire string"`) + `platform` presence, and
  `touch_event.rs:234-235` asserts both are strings; exact
  values are pinned by the new engine tests + gates.
- **Builds (own):** debug exit 0 (36.85 s), release exit 0
  (2m 28 s).
- **Gates (own runs, fixed tree):** BiDi **8/8**, CDP **8/8**,
  exit 0.
- **Negative control (builder's logs, read in full):** BiDi
  **0/8** — checks 1/2/3 fail on `false`/`undefined`, check 4
  throws, checks 5/6 fail on the proactive `in` guards
  (`maxTouch` 0 and `typeof navigator === 'object'` are true
  there — the guards are doing the work), check 7 fails because
  the sloppy assignment CREATES `'x'`, check 8 then fails
  because `ua` is `'x'`. CDP head matches the same shape
  (0/8). No vacuous pass.
- **Engine tests (own):** `navigator_user_agent_platform` **6/6**
  first run; `veyra-net` `config_defaults_are_sane` **1/1**.
- **Battery (own, `m134-logs-v/`):** **1601/1621/1601/52 CLEAN
  as-run**, TND **73/47** (failed names byte-identical to M133),
  fuzz **2000/2000** (slowest 15,597 µs #0), M11 style ✓ +
  geometry ✓, cross-check **4948/47**. Matches the builder's
  attempt-2 numbers exactly. Duration ~11 min.
- **Regressions (own):** **160/160 CLEAN as-run**, exit 0.
- **Raw (own):** **16/16**, exit 0. (No worker-realms listing
  flake this time — third data point still not reached.)
- **Gate 3 (own):** **23/23**, exit 0.
- **Probes (own):** modern probe **11/11 both** (all
  `firstFailure: null`). Old probe **2/3 as-run** — Wikipedia
  goto timed out at the 10 s cap (the known DEBUG-binary flake,
  not a regression); proof run with 30 s cap + release binary:
  goto **13,744 ms**, `textContentLength` **146,800**,
  `innerTextLength` **109,530** (baselines ~146,731 / ~109,512),
  `firstFailure: null` → **3/3 effective**. Proof script
  deleted after use. **VM restart #39** hit mid-probe
  (00:21–00:22 WIB): the BiDi probe had only reached react.dev
  (site 5/11) — partial discarded, all three probes re-run
  from scratch; nothing else was affected.
- **jscompat (own):** **72/0/3 both**, exit 0. Deferred
  remaining: import.meta.resolve (M135), import maps (M136),
  cross-origin modules (M137).
- **Verdict:** M134 DONE. The unification is real — one const,
  three readers, zero remaining divergence. No gate correction,
  no test weakening, no plan premise overturned beyond the
  §5.1 home deviation, which is justified and produces the
  plan's preferred outcome (CDP `getVersion` unified, not
  merely audited).

## §8. Logs

- `~/workspace/m134-logs/` (builder):
  - `negctl-backup/` — `bindings.rs`,
    `navigator_user_agent_platform.rs` as built
    (negative-control source + restore verification source;
    `.moved` suffix is the same file moved aside during the
    negctl).
  - `gate-bidi.log` — BiDi gate 8/8 (fixed tree,
    post-restore re-run).
  - `gate-cdp.log` — CDP gate 8/8 (fixed tree, post-restore
    re-run).
  - `gate-bidi-negctl.log` — BiDi gate 0/8 (unmodified tree).
  - `gate-cdp-negctl.log` — CDP gate 0/8 (unmodified tree).
  - `battery-run.log`, `battery-default.log`,
    `battery-realtext.log`, `battery-nodefault.log`,
    `battery-stub.log`, `battery-true-nodefault.log`,
    `battery-m11-style.log`, `battery-m11-geometry.log`,
    `battery-progress.txt`, `fuzz.log` — battery attempt 2
    (full re-run; attempt 1 was killed deliberately by the
    builder mid-realtext after its default phase finished
    1599/2 — partial discarded, never tallied).
  - `regressions-out.log` + `reg-*.log` — regressions 160/160
    CLEAN as-run (both new gates 8/8 inside).
  - `raw-out.log` + `raw-*.log` — raw 16/16.
  - `gate3-out.log` + `gate3-*.log` — Gate 3 23/23.
  - `probe-bidi.log`, `probe-cdp.log` — probes 11/11 both.
  - `probe-old.log` — old probe 3/3.
  - `jscompat-bidi.log`, `jscompat-cdp.log` — jscompat 72/0/3
    both.
  - `run-battery.sh`, `run-regressions.sh`, `run-raw.sh`,
    `run-gate3.sh` — suite drivers copied from
    `m133-logs-v/`, `L=` updated in all four (diff = only
    the `L=` line). No driver content changes: the new gates
    enter regressions via the existing `puppeteer-*.mjs` /
    `playwright-*.mjs` globs (158 → 160); raw stays 16 (no
    new named raw runs); Gate 3 stays 23 (fixed list, M134
    gates not in it).
- Final tallies (builder, own runs): builds debug + release
  exit 0, 3 pre-existing warnings each; engine tests 6/6;
  gates BiDi **8/8** + CDP **8/8** (negctl **0/8 both**;
  post-restore re-run 8/8 both); battery
  **1601/1621/1601/52 CLEAN as-run** (attempt 2), TND 73/47,
  fuzz 2000/2000 (slowest 11,238 µs #0), M11 ✓✓, cross-check
  **4948/47**; regressions **160/160 CLEAN as-run**; raw
  **16/16**; Gate 3 **23/23**; probes **11/11 both**; old probe
  **3/3**; jscompat **72/0/3 both, exit 0**.
- **Parent verification tallies (own runs, see §7):** builds debug
  + release exit 0; engine tests 6/6; gates BiDi **8/8** + CDP
  **8/8** (negctl **0/8 both**, read in full); battery
  **1601/1621/1601/52 CLEAN as-run**, TND 73/47, fuzz 2000/2000
  (slowest 15,597 µs #0), M11 ✓✓, cross-check **4948/47**;
  regressions **160/160 CLEAN as-run**; raw **16/16**; Gate 3
  **23/23**; probes **11/11 both**; old probe **2/3 as-run → 3/3
  effective** (Wikipedia flake proven: goto 13,744 ms,
  textContent 146,800, innerText 109,530); jscompat **72/0/3
  both, exit 0**.
- `~/workspace/m134-logs-v/` (parent): `gate-bidi.log`,
  `gate-cdp.log`, `battery-run.log` + phase logs,
  `battery-progress.txt`, `fuzz.log`, `regressions-out.log`,
  `raw-out.log`, `gate3-out.log`, `probe-bidi.log`,
  `probe-cdp.log`, `probe-old.log`,
  `probe-old-wiki-proof.log`, `jscompat-bidi.log`,
  `jscompat-cdp.log`, `run-battery.sh`, `run-regressions.sh`,
  `run-raw.sh`, `run-gate3.sh` (copied from `m134-logs/`,
  `L=` updated in all four, diff = only the `L=` line).
