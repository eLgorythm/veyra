# M82 — `WebSocket`

## §0 — Why this milestone, and its number

M81 (`XMLHttpRequest`) is built; parent verification is in
progress (builder's battery running). This plan is written ahead
so the M82 builder can start the moment M81's §7 lands — no dead
time between milestones in the finish-everything queue.

El 2026-11-13 ~05:00: "Oke selesaikan dulu semua nya jangan lanjut
79 dulu". El 2026-11-13 05:01: "Tapi bab 4 skripsi jangan dulu".
So: M79 (Playwright-protocol) stays parked, Bab IV is excluded, and
the queue runs in the parent's order:

- M80 readyState + a.href — DONE
- M81 `XMLHttpRequest` — built, verifying
- **M82 — `WebSocket`** (this milestone)
- M83 fetch-companion APIs → M84 crypto → M85 Canvas 2d →
  M86 SVG createElementNS → M87 calc()/CSS.supports → M88
  scrolling → M89 TodoMVC diagnosis → M90 teardown → M91 fill
  redesign → M92 harness → M93 small fixes

M71 probe rank: WebSocket is gap #4 (Lightpanda host-implemented
it, WPT websockets 69.3% — read as reference only, AGPL, never
copy). It is the gap most likely to unblock real-time pages after
XHR: chat, live feeds, collaborative editors, and framework dev
servers all speak WebSocket. Unlike `fetch()` / XHR, WebSocket
is cross-origin by design — the plan states the origin policy
explicitly (§2.1).

## §1 — Audit findings (parent, 2026-11-13)

### 1.1 WebSocket is deliberately absent today

- `crates/veyra-js/src/lib.rs:11` doc comment lists `WebSocket`
  among the deliberately absent names; the absence test at
  `crates/veyra-js/src/runtime.rs:3501` asserts
  `typeof WebSocket === "undefined"` + ReferenceError, in the
  same list as `alert`. **M82 must update that test** (remove
  `WebSocket` from the list; `alert` stays) and the lib.rs doc
  comment. The updates are in the diff, not hidden.
- The M71 probe checklist records `WebSocket` as ReferenceError;
  the M82 payoff is the checklist flip to `function`.

### 1.2 The client already exists — as a dependency, not as code

- `tokio-tungstenite 0.28` is ALREADY a dependency of
  `veyra-bidi` and `veyra-devtools` (their servers) and is
  already in `Cargo.lock`. It is NOT a dependency of `veyra-net`
  (the crate that owns the HTTP client). The WS *client* belongs
  in `veyra-net` (new module, e.g. `ws_client.rs`), reusing the
  existing TLS stack (hyper 1.12, hyper-rustls 0.27, rustls
  0.23, tokio 1.54 — all already optional deps of `veyra-net`).
- **The builder must verify offline resolution FIRST** (the
  crate is in the lockfile, so `cargo build --offline` should
  resolve it — but verify, don't assume): if adding
  `tokio-tungstenite` to `veyra-net` fails offline, STOP and
  report; do NOT vendor anything silently and do NOT fetch
  from the network without saying so.

### 1.3 The hard part is the long-lived inbound path, not the handshake

A WebSocket is a persistent full-duplex connection. The engine
is synchronous and `!Send` (M41+); a blocking `read()` on the
engine thread would freeze navigation, timers, and every other
tab. The handshake is the easy 5% — `connect_async` once. The
design decision is where the socket lives and how inbound
frames reach JS. **The plan decides it here; the builder does
not re-decide it silently:**

- **Decided: one background thread per connection.** The thread
  owns a single-threaded tokio runtime + the tungstenite stream
  for the life of that connection (M46 precedent: the forked
  fetch thread). Two `std::sync::mpsc` channels cross the
  boundary: outbound (JS `send()` / `close()` → thread) and
  inbound (thread → engine). Only owned `String`s / small
  enums cross the channel — the engine never touches the
  socket, so the `!Send` engine stays intact.
- **Rejected: `block_on` on the engine thread.** A blocking
  read in the engine thread stalls everything; the engine has
  no async executor and must not gain one for this milestone.
- **Delivery rides the existing pump.** The engine side polls
  the inbound channel from the tick path (`BoaRuntime::tick`,
  `runtime.rs:2228`, called from `veyra-engine-api/src/lib.rs:1955`
  — the M32 timer pump) and dispatches `MessageEvent`s via the
  job queue (`drain_jobs`), the same shape as M81's delivery
  job. **Risk #1, resolve FIRST before writing the binding:**
  confirm the exact pump point that makes timers and M81's
  delivery run *between driver evaluates* (a page sitting idle
  after `send()` must receive its echo without any new
  navigation). The echo gate (§3) proves it: if the message
  never arrives until the next navigation, the pump point is
  wrong and the eval doc says so — do not paper over it with
  a longer poll.

### 1.4 What exists to build on

- M81's XHR EventTarget machinery (`xhr_bindings.rs`): the
  listener map, `on*` handlers, `wrap_event`, re-entrancy
  discipline (generation counter, short borrows). **Reuse it —
  do not invent a third event system.** The WS binding
  (`ws_bindings.rs`, new, mirroring M81) wires the same
  `addEventListener` / `removeEventListener` / `dispatchEvent`
  + `on*` pattern onto WS instances.
- The `EventState` extension point from M81 (`target_xhr_id` /
  `current_target_xhr_id` in `bindings.rs`): WS instances are
  likewise neither nodes nor the window. The plan expects the
  same shape (`target_ws_id` / `current_target_ws_id`, object
  under `__ws_<id>` in `__veyra_refs`) — if the builder finds
  a cleaner generalization, it states it in the eval doc and
  the parent adjudicates; it does not silently fork the
  pattern.
- Per-instance state on the JS object (M81 XHR precedent:
  `XhrData { state: Rc<RefCell<XhrState>> }`), not `HostState`
  (per-runtime singletons). A page can hold many sockets; the
  background thread handle + channel ends live in the
  per-instance state.

## §2 — Design (builder implements; parent verifies)

### 2.1 Surface (Tier 1)

Real constructor + prototype. `new WebSocket(url, protocols?)`:

- `url`: required, resolved against the document URL (same
  resolver as `new URL` / M80 `a.href`); unresolvable →
  `SyntaxError`. **Cross-origin is ALLOWED** — WebSocket is
  cross-origin by design, unlike `fetch()` / XHR (same-origin
  only, M8). No same-origin gate in Tier 1; the plan states
  this as a feature of the protocol, not a hole.
- `protocols`: optional string or array of strings; stored,
  sent as `Sec-WebSocket-Protocol`, exposed via `protocol`
  (the server-selected one, or `""`). Duplicate / invalid
  token → `SyntaxError` (spec).
- The handshake sends an `Origin` header with the document's
  origin (browsers do; servers that check `Origin` expect it).
  State it in the eval doc; do not send a fake origin.
- `readyState` constants on constructor AND instance:
  `CONNECTING = 0`, `OPEN = 1`, `CLOSING = 2`, `CLOSED = 3`.
  Constructor returns immediately with `CONNECTING`; `onopen`
  fires when the handshake completes (delivered via the
  inbound channel → tick → job queue, §1.3).
- `send(data)`: **string only in Tier 1**; any other type →
  `TypeError` (ArrayBuffer / Blob unlock at M83, same as M81).
  `send()` while not OPEN (CONNECTING / CLOSING / CLOSED) →
  `InvalidStateError` (spec).
- `close(code?, reason?)`: `code` must be 1000 or in
  3000–4999, else `InvalidAccessError`; `reason` longer than
  123 UTF-8 bytes → `SyntaxError` (spec). `close()` sends the
  close frame and moves to CLOSING; `onclose` fires when the
  peer answers or the thread observes the close.
- `url` attribute (the URL as given, serialized, no fragment
  — same rule as XHR `responseURL`). `protocol` as above.
  `extensions`: `""` in Tier 1 (no extensions negotiated;
  `permessage-deflate` is NOT negotiated — stated, not
  silent). `bufferedAmount`: returns `0` in Tier 1
  (documented deviation — the outbound channel is unbounded
  and the thread sends immediately; no backpressure
  accounting in Tier 1).
- `binaryType`: property exists, default `"blob"`, settable to
  `"blob"` / `"arraybuffer"` — but **incoming binary frames are
  DROPPED in Tier 1** (documented deviation): with no `Blob` /
  `ArrayBuffer` in the engine, there is nothing honest to
  deliver them as, and lossy UTF-8 decoding would be a lie.
  M83 unlocks binary. The gate asserts the drop (a binary
  echo produces no string `message` event); the unit tests
  assert it too.
- Events: `onopen` / `onmessage` / `onerror` / `onclose` as
  `on*` handlers AND `addEventListener` (M81 pattern, §1.4).
  `onmessage` receives a real `Event` object with a `data`
  property (string); `onclose` receives a real `Event` with
  `code` / `reason` / `wasClean` properties attached. There
  is NO `MessageEvent` / `CloseEvent` constructor in Tier 1
  (Tier 2). Handshake failure / transport error fires
  `onerror` THEN `onclose` (spec order), `readyState` CLOSED.
  A server-initiated close delivers `onclose` with the
  server's code / reason / `wasClean: true`; a clean local
  close is `code 1000, wasClean: true`.
- `ping` / `pong`: no JS API (protocol-level only). The
  background thread answers pings automatically via
  tungstenite's default behavior — state it, don't implement
  a JS-visible ping.

### 2.2 Threading + lifecycle (the part the parent reads hardest)

- One thread per connection, spawned at construction (after
  the URL resolves; if the URL is bad the constructor throws
  before spawning). The thread runs `connect_async`, then
  loops: `select` on the outbound channel vs the socket.
  Outbound `send()` → text frame out; `close()` → close
  frame, then the thread exits after the peer's close (or
  immediately on error). Inbound frames → the inbound channel
  as an enum (`Opened { protocol }` / `Text(String)` /
  `Closed { code, reason, wasClean }` / `Failed(String)`).
- The thread MUST NOT panic on a dropped receiver (page
  navigated away, runtime dropped): the channel send fails,
  the thread exits quietly. The engine side MUST NOT block
  on the channel: the tick polls with `try_recv` only.
- The connection is tied to its page runtime: on runtime
  teardown the engine drops the instance state, the outbound
  sender drops, the thread sees the disconnect and exits.
  The eval doc states what happens to a socket whose page
  navigates away mid-connection (expected: thread exits,
  socket closes — no leak, no dangling thread).
- `close()` after CLOSED is a no-op (spec). `send()` after
  `close()` was called → `InvalidStateError`.

### 2.3 Non-goals (stay open, NOT smuggled into M82)

- Binary frames (`ArrayBuffer` / `Blob` delivery) — M83.
- `MessageEvent` / `CloseEvent` constructors — Tier 2.
- `permessage-deflate` or any extension negotiation.
- `bufferedAmount` accounting.
- Reconnection / backoff (no auto-reconnect; a dropped
  socket stays dropped — the page reconnects by constructing
  a new `WebSocket`, like a browser).
- `WebSocket` over a proxy (no proxy support at all, per the
  project limits). `wss` uses the engine's TLS stack; a
  self-signed server cert is rejected (same TLS-strict rule
  as navigation — the storage test proved the refusal is
  correct behavior, not a bug).

## §3 — Gates

### Gate 1 — the behavior (CDP + BiDi, new scripts)

New driver scripts (builder writes, same dirs as the M81 gate
scripts):

- `crates/veyra-devtools/tests/client/cdp-websocket.mjs`
  (Playwright / CDP) and
  `crates/veyra-bidi/tests/client/puppeteer-websocket-bidi.mjs`
  (Puppeteer / BiDi). Both talk to a LOCAL echo server
  (127.0.0.1, no live sites).
- **The echo server — builder decides, states the choice:**
  first check whether the `ws` package is already present in
  the client `node_modules` (puppeteer-core depends on it
  transitively — verify, don't assume). If present, the
  fixture server is node + `ws`. If absent, write a minimal
  Rust echo server (test-only, tokio-tungstenite, same dep
  as the client) and state that in the eval doc. Either way
  the server: echoes text frames back, echoes binary frames
  back as binary (so the drop is observable), and offers a
  `/close-1000` path that closes with code 1000 + reason.
- Assertions (each script):
  1. `typeof WebSocket === "function"`;
     `new WebSocket(url) instanceof WebSocket`.
  2. Constructor returns with `readyState === 0`
     (CONNECTING) immediately; poll → `onopen` fires,
     `readyState === 1`, `protocol === ""`.
  3. Echo round-trip: `send("hello-ws")` → `onmessage`
     with `data === "hello-ws"`. **Crucially: the message
     must arrive while the page sits idle — no new
     navigation between `send()` and the poll** (§1.3 risk
     #1). The gate polls `evaluate` only.
  4. `send()` before OPEN (fresh socket, still CONNECTING)
     → `InvalidStateError`. `send(123)` → `TypeError`.
  5. `close()` → `onclose` with `code === 1000`,
     `wasClean === true`, `readyState === 3`.
  6. Server-initiated close (`/close-1000`) → `onclose`
     with the server's code/reason.
  7. **Cross-origin allowed:** the echo server listens on
     a different port than the fixture page — the socket
     still opens (this is the §2.1 origin-policy proof; a
     same-origin-only implementation FAILS this group).
  8. Binary frame dropped: server echoes binary → no
     string `message` event arrives (poll window stated in
     the script; the absence is asserted, not assumed).
  9. Bad URL → `SyntaxError`; `close(999)` →
     `InvalidAccessError`; duplicate protocols →
     `SyntaxError`.
  10. `onerror` + `onclose` on handshake failure (connect
      to a closed port): `readyState === 3`, `onerror`
      fired before `onclose`.
- Plus the **BiDi probe re-run verbatim**: checklist must
  show `WebSocket` PRESENT and M81's 11/11 load PASS must
  hold. (CDP probe re-run optional per the M81 pattern.)

### Gate 2 — zero drift

Parent baselines are **M81's parent-verified numbers** (not
M80's — do NOT copy M80's 1240/1260/1240/45 into this plan;
the parent fills the M81 numbers in at spawn time from the
M81 §7). Expected shape: battery default / real-text /
no-default / stub / TND byte-identical failure set, M11
hashes unchanged, fuzz 2000/2000; **the two new scripts ARE
globbed → suite baseline 79** (77 + 2); regressions 79/79
effective, raw 9/9, Gate 3 23/23. New unit tests (state
machine, echo/delivery, close codes, binary drop, throws)
— builder states the count.

### Gate 3 — the eval doc

`docs/WEBSOCKET_EVALUATION.md` §§1–6 + §7 (parent), same
shape as the M81 eval doc, with every documented deviation
listed (§2.1 binary drop, `bufferedAmount` 0, no
`MessageEvent`/`CloseEvent` constructors, no extensions, no
reconnect, no proxy) and the §1.3 pump-point finding stated
explicitly.

## §4 — Build rules

Copy `~/workspace/m81-logs-v/run-battery.sh` to
`~/workspace/m82-logs/` and update its hardcoded `L=` to the
new log dir FIRST — **and update `L=` in the regression/raw/
gate3 drivers too when you copy them (M80 lesson: the parent
copied the drivers without updating `L=` and the M80
regression run overwrote M78's per-script logs — the tally
survived in docs, the log evidence did not). Diff all copied
drivers against the previous milestone's before the first run.**
Logs to `~/workspace/m82-logs/`; builder logs `~/workspace/m82-logs/`,
parent logs `~/workspace/m82-logs-v/`. Sequential suites; never
start a second full cargo run beside a live one. Every cargo
invocation prefixed with
`export PATH="$HOME/.cargo/bin:$PATH"` AND `cd ~/workspace/veyra`
in the SAME command (each `muse.exec` call is a fresh shell).
Gate scripts do NOT rebuild the binary — `cargo build --offline`
(debug + release) before gates; **build the binary, not just the
libraries**. puppeteer-core stays 25.16.0 (no upgrade mid-M82;
the 25.17.0 upgrade happens after M81 is green, per the
2026-11-13 research note — if it has already happened by the
time M82 spawns, the parent says so at spawn time).
