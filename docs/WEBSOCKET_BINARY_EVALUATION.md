# M178 — WebSocket binary-frame delivery — Evaluation

Chain item 22. Plan: `docs/M178_PLAN.md`.
Parent audit: 2026-12-08 ~22:10 WIB.
Builder logs: `~/workspace/m178-logs/`. Parent logs: `~/workspace/m178-logs-v/`.

## §1 Goal and scope

M178 closes chain item 22: incoming WebSocket binary frames are
dropped and counted (`binary_dropped`, an M82 Tier-1 decision
from before Blob/ArrayBuffer existed), and `send()` is
string-only. IN: `WsInbound::Binary(Vec<u8>)` end to end, message
`data` as `Blob` or `ArrayBuffer` per `binaryType`,
`WsOutbound::Binary(Vec<u8>)`, `send()` accepting Blob /
ArrayBuffer / typed arrays / DataView, `bufferedAmount`
accounting for binary. OUT: extensions/permessage-deflate,
worker-scope WebSocket expansion, backpressure machinery.

## §2 Audit basis (parent's read, 2026-12-08)

- `veyra-net/src/ws_client.rs`: `WsInbound::Binary` unit variant,
  payload discarded at the socket (~line 316); `WsOutbound` is
  text-only. Test echo server already echoes binary and answers
  `"send-binary"` with `b"bin"`.
- `veyra-js/src/ws_bindings.rs`: binary arm drops + counts;
  `binaryType` getter/setter exist (default `"blob"`, validated);
  `send()` string-only (Tier-1 comment ~line 552).
- Blob/ArrayBuffer since M83; typed-array byte helpers since
  M83/M177. The M82 comment itself says "M83 unlocks binary".

## §3 Builder results

Implemented per plan §1; builder logs `~/workspace/m178-logs/`.

- `veyra-net/src/ws_client.rs`: `WsInbound::Binary(Vec<u8>)`
  carries the payload end to end (was a unit variant, bytes
  discarded at the socket); `WsOutbound::Binary(Vec<u8>)`
  writes a binary frame. The Rust test
  `binary_frame_reported_as_binary` became
  `binary_frame_delivered_with_payload`: asserts the `b"bin"`
  payload, outbound binary echo byte-exact (non-UTF-8 bytes +
  empty frame), and the buffered counter returning to 0.
- `bufferedAmount`: new shared counter
  `WsBufferedAmount = Arc<AtomicU64>` returned by `spawn_ws`.
  The binding adds a payload's byte length on enqueue (text
  UTF-8 length and binary length alike, so a synchronous read
  after `send()` includes it); the socket thread subtracts
  (saturating) once the frame is written. That is exactly the
  spec definition — bytes queued but not yet transmitted —
  with no new backpressure machinery. Close frames are not
  counted.
- `veyra-js/src/ws_bindings.rs`: the binary arm delivers a real
  `Blob` (type `""`, via `make_blob_object`) or `ArrayBuffer`
  (via `make_array_buffer`) per `binaryType` AT DELIVERY TIME;
  `binary_dropped` field and the drop path are gone.
  `send()` overloads: string (unchanged), `Blob`
  (`blob_of`), `ArrayBuffer` (`array_buffer_bytes`), typed
  arrays / `DataView` (`typed_array_bytes`, byteOffset /
  byteLength window respected); anything else keeps the honest
  `TypeError` (no string coercion — `send(42)` still throws,
  gate check 13 + Rust test). Prototypes looked up at call
  time via the existing helpers (M169 rule).
- Invalid `binaryType` assignment is now IGNORED (WebIDL enum
  assignment, spec) instead of M82's `TypeError` — trivially
  in scope, no gate pinned the throw. The one Rust test that
  asserted the throw (`binary_type_setter` in
  `crates/veyra-js/tests/websocket.rs`) was updated to assert
  the ignore; that update is part of the milestone.
- The M82 gates' section (6) asserted the drop; both
  (`puppeteer-websocket-bidi.mjs`, `cdp-websocket.mjs`) now
  assert delivery (Blob, size 3, type `""`, socket still OPEN,
  text echo still works).
- Matrix: `WebSocket` row updated in BOTH
  `TEST_CAPABILITY_MATRIX.md` and `TEST_CAPABILITY_STATE.json`,
  IMPLEMENTED → VERIFIED; 201 rows, VERIFIED 93.
- Binaries: debug
  `92cdccedb0ca28556f83aa7248525d3350bf2d62382850b511f7cea08f6d1528`,
  release
  `90a7a8b61b0f81282c7426aed1234a81bd7fa9694316393157546b88daf68fcb`;
  touch-forced rebuilds reproduced both shas exactly.

## §4 Gate results

Twin gate scripts per plan §4 (shared CHECKS body, loopback
http page + ws echo server on a different port — the M82
shape, binary echo included; every evaluate total):
`puppeteer-websocket-binary-bidi.mjs` (BiDi) and
`playwright-websocket-binary.mjs` (CDP), 13 checks each.

- Split adjudicated honestly: **12 discriminating + 1
  nondiscriminating [13]** (text echo + `send(42)` TypeError +
  close handshake — all already true on M177).
- M178 binary, both drivers:
  `{"ok":true,"passed":12,"total":13,"discriminating":12,"failed":[],"nondiscriminating":[13],"nondiscriminatingPassed":1}`
  (`gate-m178-bidi-verify.log`, `gate-m178-cdp-verify.log`).
- Negative control vs the M177 binary
  (`~/workspace/m178-logs/veyra-debug-m177`, copied from
  `~/workspace/m177-logs-v/`), both drivers: exit 1,
  `passed:0`, all 12 discriminating checks fail (binary
  dropped / `send()` rejects / `binaryType` assignment
  throws), `nondiscriminatingPassed:1`
  (`negctl-m178-bidi-verify.log`, `negctl-m178-cdp-verify.log`).
- Coverage: default-blob delivery with exact bytes, arraybuffer
  delivery, binaryType switching between frames, send
  round-trips for Uint8Array / ArrayBuffer / Blob /
  subarray+DataView windows, interleaved text+binary order,
  empty binary frame, 64 KiB checksum round-trip,
  `bufferedAmount` positive synchronously after a 2 MiB send
  and exactly 0 after its echo, invalid `binaryType` ignored.
- Gate-writing findings (recorded, not engine bugs): object
  arguments do not survive BiDi `page.evaluate` serialization
  and Playwright `evaluate` takes a single argument — the
  collector setup passes one JSON string; materializing an
  8 MiB payload as a JS number array in the page collector
  dominated the check, so large payloads record length +
  checksum and bytes only up to 1 MiB.

## §5 Battery / regressions / probes

11-phase builder driver (`~/workspace/m178-logs/`, tally
`builder-verification-tally.txt`), all phases green:

- Build: touch-forced debug + release reproduced the saved
  shas exactly (above).
- Gates-prev: all green — M153 44/44, M163 13/13, M164 raw 12
  + 2, M165 10/10, M166 14/14, M167 14/14, M168 17/17,
  M169 17/17, M170 28/28, M171 18/18, M172 18/18,
  M173 15/15 + 3/3, M174 15/15 + 1/1 both, M175 20/20 + 1/1
  both, M176 12/12 + 4/4 both, M177 17/17 + 1/1 both,
  M128 7/7 both, M120 ×3, cors-fetch 32/32.
- Battery: default **1943/0**, realtext **1963/0**, nodefault
  **1943/0**, stub **83/0**, TND **104/47** with the failed
  set byte-identical to the canonical list, fuzz **2000/2000**
  (slowest 1274 µs), M11 hashes unchanged, cross-check
  **6036** (same as M177 — the binary test was renamed, no
  net new tests).
- Regressions **250/250** (+2 = the twin M178 gates; the
  updated M82 gates are inside), raw **17/17**, Gate 3
  **23/23**, jscompat **80/0/0 + 80/0/0 + 6/6**, lib
  veyra-js **371/371** + workspace **1015/0**, matrix **201
  rows / 93 VERIFIED**, CDP **92/16**.
- Probes not re-run as a separate phase (the modern-probe
  scripts inside regressions ran green); M174 probe numbers
  stand.
- Incidents: the first battery run's default phase exited 101
  on the single `binary_type_setter` failure (old throw
  assertion — see §3), then a VM restart killed the driver
  mid-realtext. The test was updated, the interrupted progress
  preserved (`battery-progress-interrupted.txt`), and the
  battery re-ran clean from the phase start via phase
  markers. No disk-quota event (87–88G free throughout).

## §6 Deviations and adjudications

- **D1 — no extensions** (permessage-deflate not negotiated;
  `extensions` stays `""`). Per plan.
- **Invalid `binaryType` assignment**: fixed to spec (ignored,
  WebIDL enum) — was a `TypeError` throw since M82. Gate
  check 12 pins the ignore; the Rust test was updated to
  match. Adjudicated in-scope per plan §2.
- **`bufferedAmount` exactness**: exact by construction for
  the queued-bytes definition (add on enqueue, subtract once
  written; saturating subtract guards caller mismatch). What
  it does not model: bytes already handed to the OS socket
  buffer count as transmitted (same as browsers). The gate
  asserts the honestly-assertable shape: positive
  synchronously after a 2 MiB send, exactly 0 after the echo.
  Text sends are counted by UTF-8 length through the same
  counter (not separately gated).
- **Worker-scope WebSocket**: confirmed absent
  (`worker_bindings.rs` lists WebSocket among the not-installed
  surfaces; `install_web_socket` is called only from
  `install_globals`). Not expanded, per plan §1.3.
- Not gated / not claimed: `send()` while CONNECTING keeps the
  M82 `InvalidStateError` (spec); detached-buffer send
  specifics; `MessageEvent`/`CloseEvent` constructors still
  absent (events carry `data`/`code`/`reason`/`wasClean` as
  plain properties, M82 shape).

## §7 Parent verdict

**Verdict: PASS** (parent independent verification, 2026-12-09,
`~/workspace/m178-logs-v/parent-verification-tally.txt`).

Parent-measured: touch-forced rebuilds reproduced the builder binaries
exactly (debug `92cdcced…`, release `90a7a8b6…`). Gate 12/12
discriminating + 1/1 nondiscriminating [13] both drivers; negctl vs the
M177 binary 0/12 + 1/1 both drivers, exit 1. Gates-prev all green.
Battery default 1943/0, nodefault 1943/0, stub 83/0, TND 104/47
set-identical, fuzz 2000/2000, M11 unchanged; realtext 1962/1 — the one
failure is the known timing flake `microbenchmark_split_sane`, isolated
rerun green (exit 0), builder battery was 1963/0. Regressions 249/250 —
the one failure is the known timing flake `puppeteer-first-use-bidi`
known-fast (median 72.5 ms under load), isolated rerun green (median
46.6 ms), builder regressions 250/250. Raw 17/17, Gate 3 23/23, jscompat
80/0/0 + 80/0/0 + 6/6, lib veyra-js 371/371, workspace 1014/1 (known
flake `m12_probe_layouts_stay_out_of_phases`, isolated rerun green),
matrix 201 rows / VERIFIED 93, CDP 92/16. Probes not re-run (M174 numbers
stand).

Parent code-read confirms: `WsInbound::Binary(Vec<u8>)` /
`WsOutbound::Binary(Vec<u8>)` end to end, `binary_dropped` gone from the
tree, message `data` Blob/ArrayBuffer per `binaryType` at delivery time,
`send()` Blob/ArrayBuffer/typed-array/DataView with window respected,
invalid `binaryType` assignment ignored per WebIDL enum (M82 throw
retired, gate-pinned), `bufferedAmount` exact queued-bytes via a shared
atomic counter. Deviations stand as §6: no extensions/permessage-deflate,
no worker WebSocket.
