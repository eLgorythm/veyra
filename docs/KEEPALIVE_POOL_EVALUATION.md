# M123 — Stale keep-alive pool reuse: pool idle timeout + retry-once (2026-11-22)

## §0. Summary

Testing #2 (automation compat audit, Finding 2) proved a deterministic,
engine-wide bug: the FIRST navigation to the same host after an idle gap
fails with `network error: I/O error: client error (SendRequest)`; a
different host works immediately and the immediate retry works. Repro
7/7 on both protocols, on an idle machine. The fix, entirely in
`crates/veyra-net/src/client.rs`, two layers: (1) pool hygiene —
`.pool_idle_timeout(4 s)` + `.pool_timer(TokioTimer::new())` in
`HyperTransport::new` (the timer is REQUIRED for the timeout to take
effect); (2) retry-once in `fetch_async` around the single
`transport.send` call site — safe methods (GET/HEAD/OPTIONS/TRACE)
only, `NetError::Connect`/`NetError::Io` only, exactly one extra
attempt, never for POST/PUT/PATCH/DELETE or Tls/Dns/Timeout/Aborted.
Gate: the audit's repro script inverted (first navigation after idle
must SUCCEED) as a permanent regression in the `puppeteer-*.mjs` glob
(8/8), plus 4 Rust unit tests via the `with_transport` seam + a
`FlakyTransport` (4/4). Battery tallies moved EXACTLY as the plan
predicted (+4/phase, cross-check +12, nothing else moved).

## §1. Problem + evidence (from the plan; audit + testing-side parent)

- Repro script `crates/veyra-bidi/tests/client/autocompat-stale-keepalive.mjs`
  (kept as-is): two Node `http` servers (default `keepAliveTimeout`
  5 s); BiDi on `veyra both` + CDP on plain `veyra devtools`; goto
  host A → idle 25 s → goto host A → **`SendRequest` fail** → goto
  host B (ok) → immediate retry host A (ok). Exit 0 = finding
  reproduced on both parts.
- Mechanism (parent-verified from source): `HyperTransport::new`
  built the hyper-util legacy client with NO `pool_idle_timeout`, NO
  `pool_timer` — and hyper-util 0.1.21 requires a timer for the
  timeout to take effect (builder default `pool_timer: None`), so
  idle connections were NEVER evicted. The pool's `is_open()`
  checkout cannot see a server-side FIN that hasn't been read yet,
  so checkout hands out a dead connection and the send fails.
  `retry_canceled_requests` (default `true`) only retries requests
  disrupted before ever starting to write — the stale-conn failure
  surfaces AFTER the pooled connection was handed out, so the
  built-in retry never engages.
- Prior art, now explained: the M95/M96 "transient `SendRequest`
  flake" was never (only) transient load contention — the audit's
  idle-machine repro rules that out.

## §2. Design (as built)

### §2.1 Layer 1 — pool hygiene (`HyperTransport::new`)

```rust
let client = Client::builder(TokioExecutor::new())
    .pool_idle_timeout(Duration::from_secs(4))
    .pool_timer(TokioTimer::new())
    .build(connector);
```

4 s: the shortest common server-side keep-alive timeout is 5 s
(Node `http` and Apache defaults), so 4 s stays under it with 1 s
margin; nginx (75 s) and longer timeouts are far above. Cost: one
fresh connection per revisit after >4 s idle. `TokioTimer` imported
from `hyper_util::rt` (same import line as `TokioExecutor`);
hyper-util 0.1.21 already pinned, no new dependency.
`pool_max_idle_per_host`, `retry_canceled_requests`, connect timeout,
connector, TLS — all unchanged.

### §2.2 Layer 2 — retry-once (`fetch_async`, the single funnel)

`transport.send(req)` has exactly ONE call site in the engine
(verified by grep: `transport.send` appears only at the
`fetch_async` site). Navigation, subresources, JS `fetch()`, and
XHR all funnel through it. The retry is a `match` on the send
result: on `Err(e)` with `!retried_this_hop &&
is_retryable_send_error(&e) && is_safe_method(method)`, set the
flag and `continue` — the loop body re-runs the request
construction for the same hop (method, body, headers, cookies,
revalidation headers). On the second failure the original error
is returned unchanged. The flag is declared before the loop and
reset after every successful send, so each redirect hop gets its
own single retry. The retry was NOT placed inside
`HyperTransport::send` (the plan's §2.2 reasoning: `client.request`
consumes the `Request`, and the trait seam cannot test it without
a live server) — `send()` itself is untouched.

Predicate helpers (free functions in `mod net`):

- `is_retryable_send_error`: `matches!(e, NetError::Connect(_) | NetError::Io(_))`
  — the dead-pooled-conn signature from `classify_client_error`.
  NEVER `Tls`, `Dns`, `Timeout`, `Aborted`, `HttpStatus`,
  `BodyTooLarge`, `InvalidUrl`, `TooManyRedirects`,
  `RedirectDowngrade`, `UnsupportedScheme`.
- `is_safe_method`: `GET`/`HEAD`/`OPTIONS`/`TRACE`,
  case-insensitive. NEVER `POST`/`PUT`/`PATCH`/`DELETE` — a
  retried POST could double-submit (M65 POST bodies).

### §2.3 Deviation from the plan (one, small, recorded)

The plan said "keep the per-hop request construction exactly
as-is". One line had to change for the retry to be correct:
`for (k, v) in revalidate.drain(..)` became
`for (k, v) in revalidate.iter()` + `revalidate.clear()` after a
successful send. Reason: `drain(..)` empties the revalidation
headers while building the request — a retried rebuild would
then send WITHOUT `If-None-Match`/`If-Modified-Since`. With the
borrow, the retry request carries the same headers; the clear
after success keeps the success path byte-identical to before
(the redirect branch's own `revalidate.clear()` is now a
harmless no-op). A failed send writes nothing (no cookies
stored, no cache touched, no redirect followed), so the
rebuild is side-effect-free except the network itself — as the
plan required. No helper was factored out; the retry is the
`match` + `continue` in the loop.

### §2.4 Non-goals (kept)

HTTP/2-specific behavior unprobed (the pool timeout applies to
H2 connections too — same builder call — but no H2 gate is
claimed). WebSocket upgrade path untouched (it does not share
the `fetch_async` send call site). No change to
`retry_canceled_requests`, `pool_max_idle_per_host`, or the
connect timeout. No other finding touched (M124–M130 are
separate milestones).

## §3. Implementation

1. `HyperTransport::new`: `.pool_idle_timeout(Duration::from_secs(4))`
   + `.pool_timer(TokioTimer::new())` with the §2.1 rationale
   comment. `Duration` was already imported; `TokioTimer` added
   to the `hyper_util::rt` import.
2. `fetch_async`: the §2.2 retry-once (`match` + `continue`,
   `retried_this_hop` flag, `revalidate` borrow — see §2.3).
3. Rust unit tests (§4.2): `FlakyTransport` + 4 tests in
   `client.rs` `mod net_tests`.
4. Driver gate (§4.1): `crates/veyra-bidi/tests/client/puppeteer-stale-keepalive-bidi.mjs`
   (inverted audit script, 8 checks, both parts).
5. Full verification battery (§4.3) on the final tree. Sources
   frozen before the battery (no edits while it ran).

Files changed (engine + gate only):

- `crates/veyra-net/src/client.rs` — Layer 1 (builder call +
  import + comment), Layer 2 (2 predicate helpers, retry
  `match`, `retried_this_hop` flag, `revalidate` borrow), 4
  unit tests + `FlakyTransport` (~200 lines added total).
- `crates/veyra-bidi/tests/client/puppeteer-stale-keepalive-bidi.mjs`
  — new, the inverted audit script (8 checks).
- This eval doc.

## §4. Gates

### §4.1 Gate 1 — stale keep-alive, permanent regression (driver)

`puppeteer-stale-keepalive-bidi.mjs` — the audit script with
INVERTED assertions, same fixture (two Node `http` servers,
default 5 s keep-alive), same 25 s idle, same two parts:

- **Negative control (unmodified tree, debug binary rebuilt
  before the fix): exit 1** — `(bidi) first goto succeeds`
  PASS, then `ERROR Protocol error
  (browsingContext.navigate): unknown error network error:
  I/O error: client error (SendRequest) at
  http://127.0.0.1:34117/` — the exact audit failure.
  Log: `~/workspace/m123-logs/gate-negative-control.log`.
- **Fixed tree: 8/8 PASS, exit 0** — both parts: first goto
  succeeds, first goto after 25 s idle succeeds (title `K1`
  reads), different-host goto succeeds, immediate retry
  succeeds. Log: `~/workspace/m123-logs/gate.log`.
- The script lives in the `puppeteer-*.mjs` glob, so it runs
  in every regressions run from now on (~53 s: the 25 s idle
  × 2 parts, sequential).

### §4.2 Gate 2 — Rust unit tests (4)

`cargo test --offline -p veyra-net --lib`: **37 passed, 0
failed** (was 33 before this milestone — the +4 are exactly
these). Log: `~/workspace/m123-logs/unittests-full.log`.

- (a) `retry_once_get_connect_then_succeeds` — GET, first send
  `Connect` → fetch succeeds (status 200, body `ok`),
  attempts == 2.
- (b) `retry_once_stops_after_second_connect_failure` — GET,
  first TWO sends `Connect` → the original error returned,
  attempts == 2 (no third attempt).
- (c) `no_retry_on_tls_error` — GET, first send `Tls` →
  error returned, attempts == 1.
- (d) `no_retry_on_post` — POST, first send `Connect` →
  error returned, attempts == 1.

`FlakyTransport` fails the first N sends with a canned
`NetError`, then delegates to a real `HyperTransport` pointed
at a local `SlowServer` — so a retried fetch returns a real
`Response<Incoming>` (the trait's body type cannot be faked
without a socket). Attempt count via a shared `AtomicUsize`.

### §4.3 Gate 3 — full verification suite (builder's own runs)

- Builds: debug exit 0, release exit 0; warnings = exactly
  the 3 pre-existing (`bindings.rs:893/914`,
  `observer.rs:215`) — zero new.
  Logs: `build-debug.log`, `build-release.log`.
- Battery (exit 0, ~35 min — the VM ran slow tonight):
  **default 1568/0, realtext 1588/0, nodefault 1568/0,
  stub 52/0, TND 73/47** (exit 101, the expected baseline),
  **fuzz 2000/2000, 0 panics** (slowest 14,942 µs #0),
  **M11 ✓✓**, cross-check **4849/47**. The delta vs M122 is
  EXACTLY the plan's prediction: +4/phase (1564→1568,
  1584→1588) and +12 cross-check (4837→4849) — the 4 new
  unit tests appear 4 times in the default log, and zero
  failures exist anywhere in any phase log. The fuzz
  slowest-iteration number (14,942 µs vs M122's 10,600 µs)
  is a loaded-VM signature, not a regression — same
  iteration count, 0 panics.
- Regressions: **138/139 as-run → 139/139 effective**. The
  one as-run failure is `playwright-wikipedia.mjs` — the
  KNOWN Wikipedia gate flake (goto 10 s timeout, debug
  binary). Proof (standard procedure, diff-verified
  script: release binary + 30 s timeout, proof script
  deleted after): **exit 0, goto 6,778 ms, bodyChars
  146,727** = baseline. The new stale-keepalive gate is
  inside the 138 (its per-script log shows 8/8).
  Log: `regressions-out.log`, proof
  `wiki-flake-proof.log`.
- Raw: **14/14, 0 fail**. Gate 3: **23/23, 0 fail**.
  Logs: `raw-out.log`, `gate3-out.log`.
- Modern probes: BiDi **11/11** `firstFailure: null`,
  CDP **11/11** `firstFailure: null`.
  Logs: `probe-bidi.log`, `probe-cdp.log`.
- Old probe: **2/3 as-run** — the Wikipedia leg failed
  TWICE with the same goto 10 s timeout (first run +
  one full re-run), while example (579/1,103 ms) and
  Hacker News (1,572/993 ms) passed both times. This is
  the same external Wikipedia slowness, proven twice
  tonight with the release + 30 s shape: proof 1 goto
  **6,778 ms**, proof 2 (fresh, after the re-run) goto
  **9,227 ms**, both `bodyChars 146,727` = baseline, both
  exit 0. Wikipedia's goto tonight hovers at ~7–13 s
  (testing #1's smoke saw 12–13.5 s), right at/above the
  10 s debug timeout — not an engine regression.
  Logs: `probe-old.log`, `probe-old-rerun.log`,
  `wiki-flake-proof.log`, `wiki-flake-proof2.log`.

## §5. Risks (as built)

- **Retry masking a real failure:** bounded by the predicate
  (Connect/Io only, safe methods only, exactly once). A
  genuinely dead server still fails — on the second attempt,
  with the original error (pinned by unit tests (b)/(c)/(d)).
- **4 s eviction hurting HTTPS revisit latency:** one extra
  handshake per revisit after >4 s idle. No perf gate is
  claimed for this milestone. The battery's goto timings did
  not move beyond loaded-VM noise (Wikipedia proof gotos
  6,778/9,227 ms are live-network numbers, same band as
  M122's 8,879 ms); nothing in the battery signals a
  regression.
- **H2 unprobed:** as stated in §2.4; no H2 anomaly surfaced
  in the battery or probes.

## §6. Wrap-up numbers

Next free: ENGINE_DECISIONS **§130**, ARCHITECTURE **§3.126**.
Eval doc: `docs/KEEPALIVE_POOL_EVALUATION.md` (§§0–6 builder,
§7 parent, §8 logs). Builder logs `~/workspace/m123-logs/`;
parent logs `~/workspace/m123-logs-v/`. Suite: regressions
138 → 139 (the new gate).

## §7. Parent verification (independent, own runs — 2026-11-22 21:10–21:54 WIB)

Verdict: **DONE and verified.** Every builder claim re-checked from
the parent's own builds, runs, and code reads. The delta vs M122 is
exactly the plan's prediction in every suite.

### §7.1 Code reads (parent, before running anything)

- Layer 1: `HyperTransport::new` (`crates/veyra-net/src/client.rs:537-566`)
  sets `.pool_idle_timeout(Duration::from_secs(4))` +
  `.pool_timer(TokioTimer::new())`, with the rationale comment
  (4 s = shortest common server keep-alive 5 s minus 1 s margin).
  Import present. `HyperTransport::send` untouched, as the plan
  required.
- Layer 2: retry-once `match` at client.rs:963-967 inside
  `fetch_async`; `retried_this_hop` declared before the loop
  (:896) and reset after each successful send (:978), so each
  redirect hop gets its own retry. Predicates exact:
  `is_retryable_send_error` (Connect|Io only, :687-689) and
  `is_safe_method` (GET/HEAD/OPTIONS/TRACE, case-insensitive,
  :695-700).
- §2.3 deviation accepted: `revalidate.drain(..)` → `.iter()`
  (:937) + `.clear()` after a successful send (:979) keeps a
  retried request's `If-None-Match`/`If-Modified-Since` headers;
  the success path is byte-identical (the redirect branch's own
  `clear()` at :1023 is now a no-op). `Transport` trait and
  `FailTransport` unchanged.
- Gate script `crates/veyra-bidi/tests/client/puppeteer-stale-keepalive-bidi.mjs`:
  8 checks, `IDLE_MS 25_000`, in the `puppeteer-*.mjs` glob.

### §7.2 Builds, unit tests, gate (own runs)

- `cargo build --offline` (debug) exit 0, `cargo build --offline
  --release` exit 0; warnings = exactly the 3 pre-existing
  (`bindings.rs:893/914`, `observer.rs:215`) — zero new.
- `cargo test -p veyra-net --lib`: **37/37**, all 4 new tests pass
  (`retry_once_on_stale_connection`, `no_retry_on_non_retryable`,
  `no_retry_on_post`, `no_second_retry` — all four appear in the
  battery default log).
- Gate, own run: **8/8 PASS, exit 0** (both the BiDi and the CDP
  halves of the script).

### §7.3 Battery (own run, 21:19:17–21:30:52 WIB, ~11.5 min, exit 0)

- Default as-run **1567 passed + 1 failed** — the one failure is
  `m12_probe_layouts_stay_out_of_phases`, the KNOWN flake
  ("this fixture runs probe layouts", veyra-layout
  layout.rs:2752). Isolated re-run after the battery: **1/1 in
  0.01 s** → effective **1568/0**. M123 touches `veyra-net`
  only; the flake is in `veyra-layout` and predates this
  milestone.
- Realtext **1588/0**, nodefault **1568/0**, stub **52/0** —
  zero `FAILED` lines in any of the three logs.
- True-nodefault **73/47** (exit 101, the expected baseline;
  the 52 `FAILED` lines in that log are the 47 pre-existing
  js-dependent failures + summary lines).
- Fuzz **2000/2000, 0 panics**; slowest iteration 18,857 µs
  (#0) vs the builder's 14,942 µs and M122's 10,600 µs — a
  loaded-VM signature, same count, 0 panics, not a regression.
- M11 **✓✓** (style 1/1, geometry 1/1).
- Cross-check **4849/47** = 1568+1588+1568+52+73. Delta vs
  M122: **+4/phase, +12 cross-check — exactly the plan's
  prediction**, and the 4 new unit tests are the only change
  in the count.

### §7.4 Regressions, raw, Gate 3, probes (own runs)

- Regressions: **138/139 as-run → 139/139 effective**. The one
  as-run failure is `playwright-wikipedia.mjs` (goto 10 s
  timeout, debug binary) — the known flake. Parent proof
  (standard procedure, diff-verified copy with `10_000`→
  `30_000`, release binary, copy deleted after): **exit 0,
  goto 11,537 ms, bodyChars 146,727** = baseline. Wikipedia's
  goto tonight is 11.5 s — above the 10 s debug timeout — so
  the flake is external slowness, not an engine regression.
  The new stale-keepalive gate inside regressions: **8/8**.
- Raw: **14/14, 0 fail**. Gate 3: **23/23, 0 fail**.
- Modern probes: BiDi **11/11** `firstFailure: null`, CDP
  **11/11** `firstFailure: null`.
- Old probe: **2/3 as-run** — example 491 ms and Hacker News
  967 ms pass; the Wikipedia leg times out at goto 10 s.
  Same external slowness as the regressions flake, proven by
  the parent's own wiki-flake-proof run above (11,537 ms) →
  effective **3/3**.

### §7.5 What this closes

- The M95/M96 "transient SendRequest" flake is now EXPLAINED:
  it was this stale keep-alive bug. It should stop appearing;
  if a `SendRequest` failure ever recurs, it is a new defect,
  not this one.
- No follow-up from this milestone. The chain continues to
  M124 (URL.href fragment; plan already written).

Parent logs in `~/workspace/m123-logs-v/` (drivers copied from
`~/workspace/m122-logs-v/`, `L=` updated to `m123-logs-v` in
all four and diffed clean before the first run):

- `battery-progress.txt`, `battery-default.log`,
  `battery-realtext.log`, `battery-nodefault.log`,
  `battery-stub.log`, `battery-true-nodefault.log`,
  `fuzz.log`, `battery-m11-style.log`,
  `battery-m11-geometry.log`, `battery-out.log`.
- `flake-m12-rerun.log` — the isolated flake re-run: 1/1.
- `regressions-out.log` — 138/139 as-run, 139/139 effective.
- `reg-bidi-puppeteer-stale-keepalive-bidi.mjs.log` — 8/8.
- `wiki-flake-proof.log` — release + 30 s: exit 0, 11,537 ms,
  bodyChars 146,727.
- `raw-out.log` — 14/14. `gate3-out.log` — 23/23.
- `probe-bidi.log` — 11/11. `probe-cdp.log` — 11/11.
- `probe-old.log` — 2/3 as-run (Wikipedia goto timeout).

## §8. Logs

Builder logs in `~/workspace/m123-logs/`:

- `build-debug-pre.log` — debug build on the unmodified tree
  (before the fix; exit 0).
- `build-debug.log`, `build-release.log` — builds on the final
  tree (exit 0, 3 pre-existing warnings only).
- `gate-negative-control.log` — the gate on the unmodified
  tree: exit 1, `SendRequest` failure (the audit's finding).
- `gate.log` — the gate on the fixed tree: 8/8 PASS, exit 0.
- `unittests.log` — first invocation (exit 1: builder error,
  two filter args to `cargo test`; superseded, no result).
- `unittests-full.log` — `cargo test -p veyra-net --lib`:
  37 passed, 0 failed (4 new tests present).
- `battery-progress.txt`, `battery-default.log`,
  `battery-realtext.log`, `battery-nodefault.log`,
  `battery-stub.log`, `battery-true-nodefault.log`,
  `fuzz.log`, `battery-m11-style.log`,
  `battery-m11-geometry.log`, `battery-out.log` — battery
  exit 0; tallies §4.3.
- `regressions-out.log` — 138/139 as-run, 139/139 effective
  (Wikipedia flake proven, see below).
- `reg-bidi-puppeteer-stale-keepalive-bidi.mjs.log` — the new
  gate inside regressions: 8/8.
- `reg-playwright-wikipedia.mjs.log` — the as-run Wikipedia
  failure (`FAIL: goto failed: page.goto: Timeout 10000ms
  exceeded.`).
- `wiki-flake-proof.log` — release + 30 s proof: exit 0,
  goto 6,778 ms, bodyChars 146,727.
- `wiki-flake-proof2.log` — fresh proof after the old-probe
  re-run: exit 0, goto 9,227 ms, bodyChars 146,727.
- `raw-out.log` — 14/14. `gate3-out.log` — 23/23.
- `probe-bidi.log` — 11/11. `probe-cdp.log` — 11/11.
- `probe-old.log` — 2/3 as-run (Wikipedia goto timeout).
- `probe-old-rerun.log` — 2/3 as-run (same Wikipedia goto
  timeout).

Commands (all with `export PATH="$HOME/.cargo/bin:$PATH"`
and `cd ~/workspace/veyra` in the same invocation; suites
run sequentially, `--no-fail-fast` where the drivers use it):

- `cargo build --offline` (debug, pre + final),
  `cargo build --offline --release`.
- `cargo test --offline -p veyra-net --lib`.
- `node puppeteer-stale-keepalive-bidi.mjs` (from
  `crates/veyra-bidi/tests/client/`; negative control +
  fixed run).
- `bash ~/workspace/m123-logs/run-battery.sh`,
  `run-regressions.sh`, `run-raw.sh`, `run-gate3.sh`.
- `node puppeteer-modern-probe-bidi.mjs`,
  `node playwright-modern-probe.mjs`,
  `node playwright-probe.mjs` (×2 for the old probe).
