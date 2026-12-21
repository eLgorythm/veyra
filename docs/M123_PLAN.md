# M123 — Stale keep-alive pool reuse: pool idle timeout + retry-once (2026-11-22)

## §0. Summary

Testing #2 (automation compat audit, Finding 2) proved a deterministic,
engine-wide bug: the FIRST navigation to the same host after an idle gap
fails with `network error: I/O error: client error (SendRequest)`; a
different host works immediately and the immediate retry to the same host
works. Repro 7/7 on both protocols, on an idle machine with no cargo
running. This is the mechanism behind the M95/M96-era "transient
SendRequest flake" — it was never transient load contention, it was a
dead pooled connection being reused.

Fix, entirely in `crates/veyra-net/src/client.rs`, two layers:

1. **Pool hygiene** in `HyperTransport::new`: `.pool_idle_timeout(4 s)`
   + `.pool_timer(TokioTimer::new())` — the timer is REQUIRED for the
   timeout to take effect (hyper-util docs, verified in source).
2. **Retry-once** in `fetch_async` around the single `transport.send`
   call site: if the first attempt fails with `NetError::Connect` or
   `NetError::Io` AND the method is safe (GET/HEAD/OPTIONS/TRACE),
   rebuild the request (the loop already does this per hop) and send
   exactly once more. Non-safe methods never retry; Tls/Dns/Timeout/
   Aborted never retry.

Gate: the audit's repro script, inverted (first navigation after idle
must SUCCEED), as a permanent regression in the `puppeteer-*.mjs` glob,
plus 4 Rust unit tests through the existing transport seam.

## §1. Problem + evidence

### §1.1 The repro (audit, verified by the testing-side parent 7/7)

Script: `crates/veyra-bidi/tests/client/autocompat-stale-keepalive.mjs`
(kept as-is; the M123 gate is its inverted twin, §4.1).

- Fixture: two Node `http` servers (default `keepAliveTimeout` 5 s).
- Part 1 — BiDi on `veyra both`: goto host A (ok) → idle 25 s → goto
  host A again → **`SendRequest` fail** → goto host B (ok) →
  immediate retry host A (ok).
- Part 2 — CDP on plain `veyra devtools`: same shape, same failure.
- Exit 0 in the audit script = the finding reproduced exactly.

### §1.2 Mechanism (parent-verified from source)

- `HyperTransport::new` (`client.rs:537-550`) builds the hyper-util
  legacy client as `Client::builder(TokioExecutor::new()).build(connector)`
  — NO `pool_idle_timeout`, NO `pool_timer`.
- hyper-util 0.1.21 (`Cargo.lock`: `hyper-util 0.1.21`):
  - `pool_idle_timeout` (`client.rs:1075`) sets `pool_config.idle_timeout`
    (default 90 s). But `client.rs:1051`: **"A `Timer` is required for
    this to take effect. See `Builder::pool_timer`"** — and the builder
    default is `pool_timer: None` (`client.rs:1047`). With no timer,
    idle connections are NEVER evicted, not even after 90 s.
  - The pool's checkout checks `is_open()` (`pool.rs:303, 490, 562, 634`)
    — but that only reflects what the LOCAL side knows. A server-side
    FIN that hasn't been read yet leaves the socket looking open, so
    checkout hands out a dead connection and the send fails.
  - `retry_canceled_requests` (`client.rs:1595`) defaults to `true`
    (`client.rs:1034`) — but it only retries requests "disrupted before
    ever starting to write" (`client.rs:257, 377`: `TrySendError::Retryable`
    with `connection_reused`). The stale-conn failure surfaces as a
    `SendRequest` error AFTER the pooled connection was handed out and
    the send failed, so the built-in retry never engages. The audit's
    deterministic repro proves it: default-true retry does not save
    this shape.
- `send()` (`client.rs:552-566`) is `client.request(req).await.map_err(classify_client_error)`
  with no retry of any kind. `classify_client_error` (`:576-640`) maps
  the dead-conn failure to `NetError::Connect` (io kinds
  ConnectionReset/Aborted/Refused) or `NetError::Io` — the signature
  the retry predicate keys on (§2.2).
- Prior art (now explained, not transient): M95/M96 docs call it a
  "transient `SendRequest` flake" (`M95_PLAN.md:115`,
  `EXCEPTION_SURFACING_EVALUATION.md:308,448,597`) and the diag
  "retries on /h2" without explaining it. The audit's idle-machine
  repro (no cargo running, both protocols, in isolation) rules out
  load contention as the (only) cause.

### §1.3 Why a timeout alone cannot close it

A server may close an idle connection at ANY moment — even inside the
idle-timeout window (a 1 s server timeout beats a 4 s pool timeout).
The pool timeout shrinks the exposure; only a retry closes the race.
Hence two layers, not one. The retry is the correctness fix; the
timeout is hygiene that keeps the retry rare.

## §2. Design

### §2.1 Layer 1 — pool hygiene (`HyperTransport::new`)

```rust
let client = Client::builder(TokioExecutor::new())
    .pool_idle_timeout(Duration::from_secs(4))
    .pool_timer(TokioTimer::new())
    .build(connector);
```

- **Value 4 s, rationale (comment it in the code):** the shortest
  common server-side keep-alive timeout is 5 s (Node `http` default,
  Apache default). 4 s stays under it with 1 s margin. nginx (75 s)
  and longer server timeouts are far above and unaffected in practice.
  Cost of eviction: one fresh connection (one handshake) per revisit
  after >4 s idle — cheap against a failed navigation.
- **Timer is mandatory:** `.pool_timer(TokioTimer::new())` — without
  it the timeout never fires (hyper-util `client.rs:1051`). Import
  from `hyper_util::rt::TokioTimer` (available under the existing
  `tokio` feature; verify at compile time).
- **Unchanged:** `pool_max_idle_per_host` (default `usize::MAX`),
  `retry_canceled_requests` (leave default `true`), connect timeout,
  connector, TLS. No new dependency (hyper-util 0.1.21 already pinned).

### §2.2 Layer 2 — retry-once (`fetch_async`, the single funnel)

`transport.send(req)` has exactly ONE call site in the engine
(`client.rs:898`, inside `fetch_async`'s redirect loop) — navigation,
subresources, JS `fetch()`, and XHR all funnel through it. The loop
already rebuilds the `Request` fresh per hop from `(method, body,
extra_headers, cookies, revalidate)`, so a retry needs NO request
cloning: wrap the send so that on a retryable failure the loop body
re-runs the request construction once more for the same hop.

Predicate — retry **exactly once** iff ALL hold:

1. The first `send` returned `Err(e)`.
2. `e` is `NetError::Connect` or `NetError::Io` (the dead-pooled-conn
   signature from `classify_client_error`). NEVER retry `Tls`, `Dns`,
   `Timeout`, `Aborted`, `HttpStatus`, `BodyTooLarge`, `InvalidUrl`,
   `TooManyRedirects`, `RedirectDowngrade`, `UnsupportedScheme`.
3. The method is safe: `GET`, `HEAD`, `OPTIONS`, `TRACE`
   (case-insensitive match on the `method: &str` already in scope).
   NEVER retry `POST`/`PUT`/`PATCH`/`DELETE` — a retried POST could
   double-submit (M65 POST bodies). A method that fails to parse is
   already rejected above the send; it never reaches the retry.
4. The retry is per `send` call (per redirect hop), at most one extra
   attempt. On the second failure, return the error unchanged — same
   `NetError`, same message, no wrapping.

Notes for the implementer:

- The retry must happen BEFORE any response processing (obviously —
  there is no response on this path) and must not touch cache/cookie/
  redirect state: a failed send writes nothing, so re-running the
  request construction is side-effect-free except the network itself.
- Do NOT retry inside `HyperTransport::send`: `client.request(req)`
  consumes the `Request`, so a retry there needs a clone of a consumed
  request, and the trait seam cannot test it without a live server.
  The `fetch_async` placement is testable through the existing
  `with_transport` seam (§4.2). If the code fights this placement,
  record the deviation in the eval doc §7 — do not silently move it.
- Do NOT add a retry to `FailTransport` or any other test transport,
  and do NOT change the `Transport` trait.

### §2.3 Non-goals

- HTTP/2-specific behavior: the fixture and gate are HTTP/1; the
  retry predicate is protocol-agnostic but H2 is unprobed by this
  milestone. (The pool timeout applies to H2 connections too — same
  builder call — but no H2 gate is claimed.)
- WebSocket upgrade path: out of scope unless the builder finds it
  shares the same `send` call site (grep says it does not — the one
  call site is `fetch_async:898`; verify with a grep before claiming).
- Changing `retry_canceled_requests`, `pool_max_idle_per_host`, or
  the connect timeout.
- Any of the other 7 findings (M124–M130). This milestone is the
  keep-alive fix only.

## §3. Implementation steps

1. `HyperTransport::new`: add `.pool_idle_timeout(Duration::from_secs(4))`
   + `.pool_timer(TokioTimer::new())` with the §2.1 rationale comment.
   Verify `Duration`/`TokioTimer` imports; build.
2. `fetch_async`: implement the §2.2 retry-once around `transport.send(req)`.
   Keep the per-hop request construction exactly as-is (the retry
   re-runs it; do not factor it into a helper unless the code gets
   clearer — if you do, say so in the eval doc).
3. Rust unit tests (§4.2) — 4 required, in `client.rs mod tests`
   (starts :1287), via the existing `with_transport` seam + a new
   `FlakyTransport` (fails the first N sends with a canned `NetError`,
   then succeeds; count attempts with an `AtomicUsize`):
   - (a) GET + first send `Connect` → fetch succeeds, attempts == 2.
   - (b) GET + first TWO sends `Connect` → error returned, attempts == 2
     (exactly-once: no third attempt).
   - (c) GET + first send `Tls` → error returned, attempts == 1
     (predicate: no retry on TLS).
   - (d) POST + first send `Connect` → error returned, attempts == 1
     (predicate: no retry on non-safe methods).
   If the seam fights any of these, adapt the test shape and record it —
   the PREDICATES (a)–(d) are the requirement, not the helper's name.
4. Driver gate (§4.1): write the inverted audit script, run it
   against the fixed build until green, then leave it in the
   regressions glob.
5. Full verification battery (§4.3) on the final tree. **Never edit
   sources while the battery runs** (M121 lesson).

## §4. Gates

### §4.1 Gate 1 — stale keep-alive, permanent regression (driver)

New script `crates/veyra-bidi/tests/client/puppeteer-stale-keepalive-bidi.mjs`
— the audit's `autocompat-stale-keepalive.mjs` with INVERTED assertions:

- Same fixture (two Node `http` servers, default 5 s keep-alive),
  same idle (25 s), same two parts (BiDi on `veyra both`, CDP on plain
  `veyra devtools`).
- Assertions (exit 0 = FIXED, exit non-zero = still broken):
  1. First same-host navigation after the 25 s idle SUCCEEDS on the
     first attempt (no error, title reads) — both parts.
  2. Different-host navigation right after succeeds (control).
  3. Immediate retry to the same host succeeds (control).
- The script lives in the `puppeteer-*.mjs` glob, so it runs in every
  regressions run from now on. Expected cost ~1 min (the 25 s idle × 2
  parts, sequential). Do NOT shorten the idle to "make it faster" —
  25 s is the proven repro; a shorter idle re-introduces the boundary
  race the fix is about.
- Before the fix, this script MUST fail (negative control): run it
  once against the unmodified tree (or `git stash` the fix) and record
  the failure in the eval doc. A gate that never failed proves nothing.

### §4.2 Gate 2 — Rust unit tests (4, §3.3)

`cargo test -p veyra-net` (and the battery phases that include it):
(a)–(d) all green. These run offline, no network, no idle waits.

### §4.3 Gate 3 — full parent verification suite (parent runs these)

Builds debug + release exit 0 (warnings = the 3 pre-existing only);
battery default/realtext/nodefault/stub/TND/fuzz/M11; regressions;
raw; Gate 3; modern probes 11/11 both drivers; old probe 3/3 as-run.
**Battery tallies WILL move**: the 4 new unit tests in `veyra-net`
run in the workspace phases, so default/realtext/nodefault each gain
exactly +4 vs M122 (1564→1568, 1584→1588) and the cross-check gains
+12 — the parent verifies the delta is EXACTLY that and nothing else
moved (same discipline as M122's +3 loopback test). Report the exact
numbers in the eval doc; if the delta differs, stop and investigate,
do not wave it through.

## §5. Risks

- **Retry masking a real failure:** bounded by the predicate
  (Connect/Io only, safe methods only, exactly once). A genuinely
  dead server still fails — on the second attempt, with the original
  error. The (b)/(c)/(d) unit tests pin this.
- **4 s eviction hurting HTTPS revisit latency:** one extra handshake
  per revisit after >4 s idle. No perf gate is claimed for this
  milestone; if the battery's goto timings move, report the numbers
  honestly in the eval doc (do not hide a regression behind "expected").
- **H2 unprobed:** stated in §2.3; if the battery or probes surface
  an H2 anomaly, record it as a follow-up, do not expand scope.

## §6. Wrap-up numbers

Next free: ENGINE_DECISIONS **§130**, ARCHITECTURE **§3.126**.
Eval doc: `docs/KEEPALIVE_POOL_EVALUATION.md` (§§0–6 builder, §7 parent,
§8 logs). Builder logs `~/workspace/m123-logs/`; parent logs
`~/workspace/m123-logs-v/`. **Builder logs live in `m123-logs/`, NEVER
in `m123-logs-v/`.** Copy ALL drivers from `~/workspace/m122-logs-v/`
and update the hardcoded `L=` in EVERY one FIRST, then diff all of
them against the previous milestone's. The `L=` line is
`L=$HOME/workspace/m123-logs` — read the `grep ^L=` output itself
before running suites (M119/M120/M121/M122 lesson).

## §7. [PARENT — to be written by the parent agent]

## §8. [LOGS — builder fills in paths + commands]
