# M178 — WebSocket binary-frame delivery (chain item 22)

## §1 Goal and scope

M178 closes chain item 22: incoming WebSocket binary frames are
dropped and counted (`binary_dropped`), and `send()` is
string-only. The drop was an M82 Tier-1 decision ("no Blob /
ArrayBuffer exists to deliver them as — M83 unlocks binary");
Blob/ArrayBuffer have existed since M83 and typed-array helpers
grew in M177, so the unlock is overdue.

Parent audit (2026-12-08 ~22:10 WIB):
- `crates/veyra-net/src/ws_client.rs`: `WsInbound::Binary` is a
  unit variant — payload bytes are discarded at the socket
  (line ~316); `WsOutbound` has only `Text`. The test echo server
  already echoes binary frames and answers the text
  `"send-binary"` with one binary frame (`b"bin"`).
- `crates/veyra-js/src/ws_bindings.rs`: the `WsInbound::Binary`
  arm drops + counts (`binary_dropped`); `binaryType`
  getter/setter already exist (default `"blob"`, validated
  against `"blob"`/`"arraybuffer"`); `send()` rejects non-string
  (Tier-1 comment at line ~552).

### §1.1 IN — inbound binary delivery

- `WsInbound::Binary(Vec<u8>)` carries the payload end to end.
- Message event `data` per `binaryType` at delivery time:
  `"blob"` → a real `Blob` (type `""`), `"arraybuffer"` → a real
  `ArrayBuffer` with exact bytes. Text frames unchanged.
- The drop path and `binary_dropped` counter go away (field
  removed; any test asserting the drop is updated to assert
  delivery — that is the milestone, not a regression).

### §1.2 IN — outbound binary send

- `WsOutbound::Binary(Vec<u8>)`; `send()` accepts `Blob`,
  `ArrayBuffer`, typed arrays and `DataView` (byteOffset /
  byteLength respected) and transmits a binary frame. String
  send unchanged. Other types keep the current honest error.
- `bufferedAmount` accounts binary payloads the same way it
  accounts text (builder verifies the current accounting and
  extends it; no new backpressure machinery).

### §1.3 OUT

- `extensions` / permessage-deflate negotiation.
- Worker-scope WebSocket (separate surface; builder confirms
  current state and does not expand it).
- Backpressure beyond `bufferedAmount` accounting.

## §2 Spec basis

WHATWG HTML WebSocket interface: `binaryType` (`"blob"` default /
`"arraybuffer"`), message event `data` is `Blob` or `ArrayBuffer`
for binary frames per `binaryType`, `send()` overloads
(DOMString / Blob / ArrayBuffer / ArrayBufferView). No live spec
read this milestone — the surface is small and the M82 audit
already pinned the deviation; builder adjudicates any edge
(e.g. invalid `binaryType` assignment is ignored per spec vs the
current throw — check and record, fix only if trivially in scope).

## §3 Verification targets

Standard full driver (11 phases): build (touch-forced debug +
release sha reproduction), gate, negctl vs the M177 binary
(`~/workspace/m177-logs-v/veyra-debug-m177`, debug `ee584b00…`),
gates-prev (M153/M163–M177 gates + M128 + M120 + cors-fetch),
battery (default / realtext / nodefault / stub / true-nodefault
47-set identity / fuzz 2000 / M11 hashes), regressions, raw 17,
Gate 3 23, jscompat 80/0/0 + 80/0/0 + 6/6, lib, matrix, CDP
count (92/16 expected unchanged). Probes: re-run only if the
builder judges a probe-surface change; otherwise M174 numbers
stand. Matrix: WebSocket row updated in BOTH
`TEST_CAPABILITY_MATRIX.md` and `TEST_CAPABILITY_STATE.json` if
its status/text mentions the binary drop.

## §4 Gate design (builder writes the exact check list; targets below)

Twin scripts (loopback `http` + `ws` fixture only, every evaluate
total): `crates/veyra-bidi/tests/client/puppeteer-websocket-binary-bidi.mjs`
+ `crates/veyra-devtools/tests/client/playwright-websocket-binary.mjs`.
The fixture needs a WS echo server (the M82 gate's pattern —
reuse its server shape; binary echo included). Targets:

1. Default `binaryType === "blob"`; server binary frame arrives
   as `data instanceof Blob`, `size` exact, bytes read back exact
   (via `arrayBuffer()`/`text()` as available).
2. `binaryType = "arraybuffer"`; binary frame arrives as
   `data instanceof ArrayBuffer`, bytes exact.
3. Switching `binaryType` between frames changes the next
   delivery shape.
4. `send(Uint8Array)` → server echoes binary → received bytes
   exact (round-trip).
5. `send(ArrayBuffer)` round-trip exact.
6. `send(Blob)` round-trip exact.
7. `send(DataView / subarray with byteOffset)` sends only the
   window bytes.
8. Text send/receive unchanged alongside binary (interleaved
   text + binary both delivered, order preserved).
9. Empty binary frame (0 bytes) delivered as empty Blob /
   ArrayBuffer, not dropped.
10. Large-ish binary payload (e.g. 64 KiB pattern) round-trips
    byte-exact.
11. `bufferedAmount` reflects a binary send (builder adjudicates
    what is honestly assertable synchronously).
12. Nondiscriminating: text echo / open-close sanity that already
    passed on M177.

Negative control vs the M177 binary: discriminating checks fail
(binary dropped / send rejects); nondiscriminating pass.

## §5 Expected deviations

- **D1 — no extensions** (permessage-deflate not negotiated).
- Builder adjudicates: invalid `binaryType` assignment behavior,
  `bufferedAmount` exactness, worker-scope WebSocket state.

## §6 Follow-ups (not this milestone)

Worker WebSocket, extensions, Streams API + text stream variants
(M177 D1), document.write Tier 2, iframe/shadow DOM (item 23),
bfcache (24), frameset (25).
