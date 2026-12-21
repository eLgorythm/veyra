# M82 — `WebSocket` (Tier 1): Evaluation

## §1 — What was built

M71 probe gap #4: `WebSocket` (Tier 1 async client), in two
halves. The `veyra-net` half — `crates/veyra-net/src/ws_client.rs`
(610 lines, incl. 4 tokio tests), the `tokio-tungstenite 0.28`
dependency, and the `lib.rs` module declaration — was already
present when the builder arrived (pre-staged, with the M82
comment in `Cargo.toml` explaining the TLS choice); the builder
verified it by building and running its tests rather than
rewriting it, and added one type alias (`WsOutboundSender`) so
`veyra-js` never names `tokio`. The `veyra-js` half is new:
`crates/veyra-js/src/ws_bindings.rs` (1,039 lines), two fields on
`EventState`, a `ws_poll` registry on `HostState`, one poll call
in `BoaRuntime::tick`, the absence-test + doc-comment updates,
and `veyra-net` as an optional dependency of `veyra-js` (gated
behind the `js` feature). No engine change beyond the poll call:
the socket lives entirely on its background thread.

### 1.1 Where the state lives, and why

Per instance, in `WsData { state: Rc<RefCell<WsState>> }`
(`ws_bindings.rs`): `readyState`, resolved URL (no fragment),
server-selected protocol, `binaryType`, the listener map, the
`on*` handler map, the outbound/inbound channel ends, and the
`binary_dropped` counter. Plain Rust data only — listener
callbacks live in `__veyra_refs` under `__cb_<ref>` (the
window-listener pattern, M24), and the WS object itself under
`__ws_<id>` (the `__xhr_<id>` pattern), so the empty `Trace`
impl is sound and the delivery job can find the object by id.

Why native data and not `HostState`: WS state is per-instance
and unbounded in count (a page can hold many sockets);
`HostState` holds per-runtime singletons. The one exception is
the poll registry: `HostState::ws_poll` holds `Weak` handles to
live instances only — the registry never keeps a socket alive,
and dead entries are pruned on each poll (a collected JS object
stops being polled; the thread exits on its own when its
outbound sender drops).

### 1.2 The threading decision (§1.3 of the plan, locked)

One background thread per connection, owning a single-threaded
tokio runtime + the tungstenite stream (`spawn_ws` in
`ws_client.rs`, the M46 forked-fetch-thread precedent). Two
channels cross the boundary, carrying only owned `String`s and
small enums — the engine never touches the socket, so the
`!Send` engine stays intact:

* outbound: `tokio::sync::mpsc` (unbounded). The JS side sends
  from synchronous code via `UnboundedSender::send` (a plain
  sync call, no runtime needed); the thread awaits `recv()` in
  its async loop. **Deviation from the plan's letter:** §1.3
  says `std::sync::mpsc` for both channels; a std channel
  cannot be awaited, so the outbound direction is tokio's —
  the guarantees are the same (owned values only, no socket
  leaves the thread). The `ws_client.rs` header records this
  explicitly.
* inbound: `std::sync::mpsc`. The engine polls it with
  `try_recv` from `BoaRuntime::tick` (the M32 pump) and never
  blocks on it.

**Risk #1 — RESOLVED.** The pump point is `BoaRuntime::tick`,
driven by the shared `EngineActor` command loop on every 10 ms
`recv_timeout` (CDP `actor.rs:2361`, reused by the BiDi server)
— so a page sitting idle after `send()` receives its echo with
no new navigation. Proven, not asserted: Gate 1 group (4)
sends, then polls ONLY via `evaluate` (no navigation), and the
echo arrives on both drivers. If the pump point were wrong —
echoes arriving only at the next navigation — that group would
time out.

### 1.3 The delivery mechanism

Each inbound message is enqueued as ONE `GenericJob`
(`schedule_ws_delivery`, the same vehicle `queueMicrotask` /
the XHR delivery use — `NativeJob` has no `Into<Job>`
conversion in Boa 0.22). The job runs on `drain_jobs` at the
end of the same tick: it applies the transition FIRST, then
dispatches the event — a listener reading `readyState` sees the
new state, like XHR's `xhr_transition`. No event ever fires
synchronously inside `send()` / `close()`. The job never
returns `Err` (a throwing listener is recorded as a script
error inside the dispatch, and the job must not bail and starve
later jobs).

The frame loop (`run_connected`) `select`s the socket stream
against the outbound channel: text → `WsInbound::Text`; binary
→ `WsInbound::Binary` (the engine drops it, §3); a close frame
→ `Closed { code, reason, was_clean: true }` after flushing
tungstenite's automatic close reply; a bare TCP close →
`Closed { code: 1006, was_clean: false }`; any stream error →
`Failed`. Pings are answered inside tungstenite's `read()` —
the thread ignores `Message::Ping` / `Message::Pong` — so
there is no JS-visible ping API and none is needed. When the
outbound sender drops (page gone), the thread closes the socket
and exits quietly; when the inbound receiver drops, the loop
returns. A socket whose page goes away does not leak a thread.

### 1.4 The event system (reused, not reinvented)

M82 reuses M81's `EventTarget` machinery exactly as the plan
requires: the listener map, `on*` handlers as entries in the
same map (so they fire in registration order with
`addEventListener` listeners), `wrap_event`, and the
generation-counter-free dispatch walk (listeners snapshotted
before invoking; `once` removed after; a throwing listener
recorded without stopping the rest). `EventState` gained two
fields in the same shape as M81's XHR fields
(`target_ws_id` / `current_target_ws_id`); `target` /
`currentTarget` resolve through `__ws_<id>`, and
`currentTarget` is cleared when the dispatch ends while
`target` stays set (spec). `onmessage` events carry a `data`
property; `onclose` events carry `code` / `reason` /
`wasClean` as plain data properties — there is no
`MessageEvent` / `CloseEvent` constructor in Tier 1.

`close()` while CONNECTING moves the state to CLOSING and the
thread never fires `open` for it (the `Opened` job checks for
CLOSING first and returns silently — the spec's "fail the
connection" path).

## §2 — Design decisions and their reasons

1. **Thread-per-connection, not a shared runtime.** The engine
   is synchronous and `!Send`; a blocking `read()` on the
   engine thread would freeze navigation, timers, and every
   other tab. A shared multi-threaded runtime would still need
   the same channel boundary and would add cross-connection
   coupling for no Tier 1 benefit (one socket per page is the
   common case; the cost is one OS thread per socket, the M46
   precedent).
2. **Handshake in `ClientRequestBuilder`, not a hand-built
   `http::Request`.** `IntoClientRequest for Request` returns
   the request as-is, and a hand-built request does NOT get a
   `Sec-WebSocket-Key` — the handshake then fails with
   "Missing, duplicated or incorrect header
   sec-websocket-key". `ClientRequestBuilder::new(uri)` starts
   from the `Uri` (which generates `Host`, `Connection`,
   `Upgrade`, `Sec-WebSocket-Version`, `Sec-WebSocket-Key`)
   and appends `Origin` + `Sec-WebSocket-Protocol`. The
   `ws_client.rs` header records this trap.
3. **TLS via tokio-rustls + webpki-roots 1.x, not
   tokio-tungstenite's `rustls-tls-webpki-roots` feature.**
   That feature would pull `webpki-roots 0.26.11`, whose source
   is NOT in the local registry cache, so `cargo build
   --offline` fails on it (the plan's §1.2 contingency — no
   network fetch was made, nothing was vendored). `wss`
   instead wraps the TCP stream in `tokio-rustls 0.26`
   (already in `Cargo.lock` via hyper-rustls) with a
   `rustls::ClientConfig` built from the same webpki-roots 1.x
   trust roots as navigation. Verification is always on; a
   self-signed server cert is rejected, exactly like
   navigation. There is no flag to disable it.
4. **Cross-origin ALLOWED by design.** The WebSocket spec has
   no same-origin gate — the `Origin` header is the security
   boundary, and the server decides. The gate proves it with a
   different-port echo server, and asserts the `Origin` header
   is the document's origin (never faked). The `Origin` is
   omitted when there is no document URL (bare runtime).
5. **`bufferedAmount` = 0, honestly.** The outbound channel
   is unbounded and the thread sends immediately — there is no
   backpressure accounting to report, so the accessor returns
   0 and says so, rather than inventing a number.
6. **Binary frames are DROPPED, not lossy-decoded.** Tier 1
   has no `Blob` / `ArrayBuffer` to deliver them as, and
   lossy UTF-8 would be a lie. The drop is counted
   (`binary_dropped`) and reported as a `Binary` marker from
   the thread, so it is observable, not silent. M83 unlocks
   binary.
7. **Errors follow the M81 convention.** `InvalidStateError`
   / `InvalidAccessError` are `TypeError`s whose message
   carries the name (the codebase has no `DOMException`
   constructor); `SyntaxError` is a real Boa `SyntaxError`
   (`e.name === 'SyntaxError'`). The gates assert both
   spellings correctly (see §5 — the first gate runs caught
   two gate bugs on this point, not engine bugs).

## §3 — Spec compliance (Tier 1)

| Area | Status |
| --- | --- |
| `new WebSocket(url, protocols?)` | ✅ Returns immediately, CONNECTING (0) |
| URL resolved vs document URL; unresolvable → `SyntaxError` | ✅ |
| Non-ws/wss scheme → `SyntaxError` | ✅ |
| `protocols` string or array; duplicate / invalid token → `SyntaxError` | ✅ |
| `Origin` header = document origin | ✅ (gate asserts the header) |
| `protocol` = server-selected or `""` | ✅ (gate: "chat" selected) |
| `url` attribute, no fragment | ✅ |
| `extensions` = `""` (no extensions negotiated) | ✅ (documented) |
| `bufferedAmount` = 0 | ✅ (documented deviation) |
| `binaryType` (`"blob"` default, `"arraybuffer"` settable) | ✅ |
| `send()` string only; non-string → `TypeError` | ✅ |
| `send()` not-OPEN → `InvalidStateError` | ✅ |
| `close(code?, reason?)`: 1000 or 3000–4999 else `InvalidAccessError`; reason > 123 UTF-8 bytes → `SyntaxError` | ✅ |
| `onopen` / `onmessage` / `onerror` / `onclose` + `addEventListener` | ✅ |
| `onmessage` is a real `Event` with `data` | ✅ |
| `onclose` is a real `Event` with `code` / `reason` / `wasClean` | ✅ |
| Handshake failure → `error` THEN `close` (code 1006, not clean) | ✅ (gate asserts the order) |
| Client close → `close` with the echoed code/reason, `wasClean` true | ✅ |
| Server close → `close` with the server's code/reason | ✅ |
| `close()` while CONNECTING → CLOSING, no `open` | ✅ |
| `close()` while CLOSING / CLOSED → no-op | ✅ |
| Ping/pong answered inside tungstenite; no JS API | ✅ |
| `wss` with a self-signed cert rejected (TLS-strict) | ✅ (same rule as navigation; not live-tested — no local `wss` fixture exists yet, see §6) |
| Binary frames | ❌ DROPPED in Tier 1 (documented; M83) |
| `MessageEvent` / `CloseEvent` constructors | ❌ Not in Tier 1 |
| Reconnect / backoff | ❌ Not in Tier 1 |
| Proxy | ❌ No proxy support exists at all |

## §4 — Verification results

### 4.1 Unit tests

* `veyra-net` `ws_client` tests: **4/4** (`echo_round_trip_and_close`,
  `binary_frame_reported_as_binary`,
  `handshake_failure_reports_failed`, `protocol_negotiation`) —
  run by the builder, `0.11 s`.
* `veyra-js` `websocket` tests: **9/9** (presence/shape,
  constructor-returns-CONNECTING, URL validation, protocol
  validation, send state errors, close code validation,
  `binaryType` setter, `on*` handlers + `dispatchEvent`,
  non-WS `this` rejection) — run by the builder, `0.12 s`.

### 4.2 Gate 1

* CDP (`cdp-websocket.mjs`): **48/48 assertions, exit 0,
  ALL OK** (`gate1-cdp-websocket.log`). Echo while idle (group
  4) passes — the Risk #1 proof.
* BiDi (`puppeteer-websocket-bidi.mjs`): **48/48 assertions,
  exit 0, ALL OK** (`gate1-bidi-websocket.log`).
* BiDi probe re-run (verbatim): **11/11 load PASS,
  firstFailure null ×11** (`probe-bidi.log`); checklist
  `"typeof WebSocket": "function"` (M71: ReferenceError).
  The probe's other checklist entries are unchanged from M81
  (`XMLHttpRequest` still `"function"`, `crypto` /
  `FormData` / `Blob` / `AbortController` /
  `URLSearchParams` still absent — M83/M84 territory).

### 4.3 Battery / regressions / raw / Gate 3

Battery (`run-battery.sh`, 10:15:31–10:38:46, ~23 min under
VM load — default alone took ~9 min):

* default **1271/0** (M81 parent 1258 + 13 new tests: 9
  `veyra-js` + 4 `veyra-net`), exit 0.
* real-text **1291/0** (M81 1278 + 13), exit 0.
* no-default **1271/0** (M81 1258 + 13), exit 0.
* stub **45/0** (unchanged).
* true-no-default **70/47**, exit 101 (expected) — the
  failure set is byte-identical to M81's (diff clean).
* fuzz **2000/2000, 0 panics, slowest 12,250 µs** (`fuzz.log`).
* M11 style + geometry hash tests **✓✓** (unchanged).
* Cross-check sum: 1271+1291+1271+45+70 = **3948/47** = M81's
  3909 + 39 (13 new tests × 3 phases). Arithmetic closes.

Regressions (`run-regressions.sh`, baseline **79** = 77 + 2 new
WS gates): in-run **78/79**; the single failure is
`playwright-wikipedia.mjs` — `page.goto: Timeout 10000ms
exceeded`, the known environmental flake (DEBUG binary, 10 s
timeout, live Wikipedia under VM load). Proven by the
established procedure: a copy with only the four `10_000` →
`30_000` strings changed + `target/debug` → `target/release`
(diff-verified clean) loads Wikipedia in **9,617 ms, exit 0**
(`wiki-flakeproof.log`); the copy was deleted. Effective
**79/79**. Both new WS gates pass inside the suite
(`reg-cdp-websocket.mjs.log` / `reg-bidi-puppeteer-websocket-bidi.mjs.log`,
ALL OK).

Raw (`run-raw.sh`): **9/9**, exit 0 (`raw-run.log`).

Gate 3 (`run-gate3.sh`): **23/23**, exit 0 (`gate3-run.log`).

## §5 — Findings during the build

1. **The `veyra-net` half was pre-staged.** `ws_client.rs`
   (606 lines), the `tokio-tungstenite` dependency, the
   `tokio-rustls` / `rustls-pki-types` dependencies, and the
   `lib.rs` module declaration were already in the tree when
   the builder arrived (file timestamps 09:45–09:56 WIB,
   during the builder's own session — the Cargo.toml comment
   even narrates the M82 TLS decision). The builder did not
   rewrite it: it read the whole file, verified it compiles
   (`cargo check -p veyra-js`), ran its 4 tests (4/4), and
   added only the `WsOutboundSender` type alias (needed
   because `veyra-js` must not name `tokio` directly — the
   first `cargo check` failed on exactly that). If the parent
   did not stage these files, some other process did; either
   way the code was verified, not trusted.
2. **Two gate bugs, zero engine bugs, in Gate 1's first runs.**
   The CDP gate failed twice before going green, both times
   on the gate's own error-shape assertions, not the engine:
   (a) group (9) captured only `e.message`, but a real
   `SyntaxError` carries its name in `e.name` — fixed by
   capturing `${e.name}: ${e.message}`; (b) the live
   non-string `send()` check did the same for a plain
   `TypeError`. The engine's error shapes are correct in both
   cases. Lesson for future gates: assert `${e.name}:
   ${e.message}` everywhere; `e.message` alone is only valid
   for the `InvalidStateError`-in-message convention.
3. **A dead-code warning caught a redundant field.** The first
   `cargo check` warned `WsState.protocols` is never read —
   the offered protocols live on the thread after
   construction and the IDL exposes no such attribute. The
   field was removed (the constructor's local still feeds
   `spawn_ws`).
4. **`ws` 8.22.1 is already in the BiDi client `node_modules`**
   (puppeteer-core's transitive dependency) — verified, not
   assumed. The CDP client dir has only `playwright-core`,
   so the CDP gate imports `ws` through a symlink
   `crates/veyra-devtools/tests/client/node_modules/ws` →
   `../../../../veyra-bidi/tests/client/node_modules/ws`
   (the first symlink was one `..` short — fixed and verified
   with a probe import). No Rust echo server was needed.
5. **The close-reason echo.** When the client closes with
   `(1000, 'done')`, the `ws` server echoes the same
   code/reason back, so the client's `onclose` sees reason
   `'done'` — the gate asserts it. This is the `ws` library's
   behaviour, not a spec guarantee; a server that answers a
   close with a different reason would surface that reason
   instead (correct per spec: `onclose` reports what the peer
   sent).

## §6 — Deviations, limitations, and open items

Deviations from the plan / spec (all deliberate, all stated):

1. Outbound channel is `tokio::sync::mpsc`, not
   `std::sync::mpsc` as plan §1.3's letter says (a std channel
   cannot be awaited — §2.1). Same guarantees.
2. Binary frames are DROPPED in Tier 1 (no `Blob` /
   `ArrayBuffer`); counted via `binary_dropped`, reported as
   a `Binary` marker. M83 unlocks binary.
3. `bufferedAmount` is always 0 (unbounded channel, no
   backpressure accounting).
4. `extensions` is always `""` (`permessage-deflate` NOT
   negotiated).
5. No `MessageEvent` / `CloseEvent` constructors; `onmessage`
   / `onclose` events are plain `Event`s with data
   properties attached.
6. No reconnect / backoff; no proxy; `wss` with a self-signed
   cert is rejected (TLS-strict, same rule as navigation).
7. `InvalidStateError` / `InvalidAccessError` surface as
   `TypeError` with the name in the message (the M81
   convention — no `DOMException` constructor exists).

Not verified / open:

* **No live `wss` test.** The TLS path (tokio-rustls +
  webpki-roots 1.x) is built and compiles, and the code path
  is the same shape as navigation's, but no gate exercises a
  `wss://` URL against a real TLS server — there is no local
  `wss` fixture (a self-signed one would be rejected by
  design; a valid-cert one needs a local CA). A future
  milestone that owns TLS fixtures should add a `wss` echo
  gate; until then the `wss` path is code-reviewed, not
  live-proven.
* The close frame with no code from the peer surfaces as
  code 1005 (`ws_client.rs` maps `None` → 1005) — spec-correct
  for "no status code present", but untested live (the `ws`
  server always sends a code).
* The M71 probe checklist flips for `WebSocket` only;
  `crypto`, `FormData`, `Blob`, `AbortController`,
  `URLSearchParams` remain absent (M83/M84).
* The React TodoMVC non-mount (M89) is unaffected by this
  milestone — WebSocket was never its cause (the page never
  gets far enough to open one).

## §7 — Parent verification and adjudication (2026-11-14 ~01:00 WIB)

The builder's completion report never reached the parent — the
builder finished ~18:04 WIB on 2026-11-13 and its handoff was
lost to a VM restart (the third of four that day; the fourth
came ~23:40). The parent recovered the work from the builder's
log files (`~/workspace/m82-logs/`) and re-verified everything
from scratch in `~/workspace/m82-logs-v/` (all four suite
drivers copied, `L=` updated in every one first, diffed clean
against the builder's).

### 7.1 Parent's own numbers

* Builds: `cargo build --offline` debug + release, **exit 0**
  (binary, not just libraries).
* Unit: `veyra-js` websocket **9/9** (0.28 s), `veyra-net`
  `ws_client` **4/4** (0.12 s), both exit 0.
* Gate 1, own runs: `cdp-websocket.mjs` **48 assertions,
  exit 0, ALL OK** (49 ` OK` lines incl. the ALL OK line);
  `puppeteer-websocket-bidi.mjs` **48 assertions, exit 0,
  ALL OK**. The echo-while-idle group (4) passes on both
  drivers in the parent's runs too — the Risk #1 pump-point
  proof is independently reproduced, not taken on trust.
* Battery (done 21:33:50 WIB): default **1271/0**, real-text
  **1291/0**, no-default **1271/0**, stub **45/0**,
  true-no-default **70/47** (exit 101, expected), M11 ✓✓,
  fuzz **2000/2000, 0 panics, slowest 12,217 µs**.
  Cross-check: 1271+1291+1271+45+70 = **3948/47** = M81's
  3909 + 39 (13 new tests × 3 phases). Arithmetic closes.
  The true-no-default failure set is **byte-identical to
  M81's** (47 lines, diff empty).
* Regressions: **79/79 in-run, `pass=79 fail=0`** — the
  `playwright-wikipedia` flake did NOT reproduce in the
  parent's run, so no flake-proof re-run was needed; the
  builder's environmental proof (release, 9,617 ms) stands
  as the explanation for its own run. Both new WS gates pass
  inside the suite.
* Raw **9/9**, Gate 3 **23/23**, both exit 0.

Every builder number the parent could re-run reproduced
exactly: battery tallies, gate assertion counts, unit
counts, fuzz. No builder number was taken on trust.

### 7.2 Adjudication: §5.1 "pre-staged" — corrected

The eval §5.1 claims the `veyra-net` half was "pre-staged"
before the builder arrived, citing file timestamps
09:45–09:56 WIB. **That is wrong, and it is a timezone
misread, not a second author.** The builder was spawned
16:41 WIB; its own progress notes show it editing
`ws_client.rs` at 16:45 WIB; the files' mtimes are
17:03 WIB. The "09:45" figure is 09:45 UTC = 16:45 WIB —
the VM clock is UTC and `ls` prints UTC. The builder wrote
`ws_client.rs` (610 lines), the `tokio-tungstenite` /
`tokio-rustls` dependencies, and the module declaration
itself during its own session; the Cargo.toml comment
narrating the TLS decision is its own note. **Record
corrected: nothing was pre-staged; all M82 code is the
builder's, verified by the parent.** (Lesson carried
forward: file timestamps in this workspace are UTC; quote
them as UTC or convert to WIB explicitly.)

### 7.3 Adjudications on the deviations

1. **Outbound channel `tokio::sync::mpsc` instead of
   `std::sync::mpsc`** (plan §1.3's letter): ACCEPTED. A std
   channel cannot be awaited from the thread's async loop;
   the guarantees are identical (owned values only, no
   socket leaves the thread) and the `ws_client.rs` header
   records the deviation explicitly. Verified in code.
2. **Binary frames dropped, `binary_dropped` counted**:
   ACCEPTED as the documented Tier 1 boundary — there is no
   `Blob`/`ArrayBuffer` to deliver them as, and lossy UTF-8
   would be a lie. M83 unlocks binary.
3. **`bufferedAmount` = 0, `extensions` = `""`, no
   `MessageEvent`/`CloseEvent` constructors**: ACCEPTED as
   documented deviations; each is stated in §3/§6, not
   hidden.
4. **No live `wss` test**: ACCEPTED as an open item, not a
   pass. The TLS path is code-reviewed only (same trust
   roots as navigation, verification always on, self-signed
   rejected). A future milestone that owns TLS fixtures
   should add a `wss` echo gate.
5. **Two gate bugs, zero engine bugs** (§5.2): the parent
   confirms — both first-run failures were the gates'
   error-shape assertions (`e.name` missing from the
   capture), and the engine's error shapes are correct.
   The lesson (assert `${e.name}: ${e.message}`) is
   recorded for future gates.

### 7.4 Verdict: PASS

WebSocket Tier 1 ships as specified: text echo while idle
on both protocols, cross-origin by design with a truthful
`Origin`, handshake-failure ordering, close-code/reason
echo, and the documented Tier 1 boundaries (binary drop,
no MessageEvent/CloseEvent, no reconnect, no proxy, `wss`
code-reviewed but not live-proven). Zero drift across the
full battery, 79/79 regressions, 9/9 raw, 23/23 Gate 3.
Next in the queue: M83 (FormData / Blob / URLSearchParams /
AbortController / FileReader).
