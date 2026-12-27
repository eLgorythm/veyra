# M253 Evaluation — Streams Tier 1

## §1 Scope delivered

ReadableStream/WritableStream/TransformStream core,
TextEncoderStream/TextDecoderStream, Count/ByteLength queuing
strategies, default reader/writer + three controllers,
`Blob.stream()`, `Response.body`/`Request.body` over buffered
bytes, window + worker. Audit M247 queue #4 (streams part;
EventSource/Worker-blob remain separate milestones).

## §2 Design

State machines are JS (`crates/veyra-js/src/streams.js`,
~27 KB) installed LAZILY: each of the 12 globals starts as a
configurable accessor; first access evaluates the factory once
per realm and replaces every name with a data property
(writable/configurable/non-enumerable). Realm install pays
only 12 getters — known-fast median 26.9 ms vs the unmoved
50 ms pin. Rust side (`streams_bindings.rs`) owns the lazy
install, the internal helper object (refs, never global),
bytes-stream construction for Blob/Fetch bodies, and the
disturbed/locked body checks. Brand checks via WeakMap state;
reader/writer/controller constructors illegal without the
internal token; `instanceof` and `@@toStringTag` correct.
Backpressure: pull only when queueTotal < highWaterMark or a
read is pending, pullAgain on enqueue-while-pulling; writer
`ready`/`desiredSize` track queue vs highWaterMark; sink/
source errors propagate with the original reason.

## §3 Honest remainders

- `Response.body`/`Request.body`: stream over already-buffered
  bytes, 64 KiB chunks — chunking cosmetic, no socket
  streaming (net-stack Tier 2). Same object every get;
  disturbed/locked makes `text()`/`json()`/`blob()`/
  `arrayBuffer()`/`clone()` reject/throw; null body → null.
- BYOB: `getReader({mode:"byob"})` and byte sources throw
  TypeError explicitly; no `ReadableStreamBYOBReader`.
- `CompressionStream`/`DecompressionStream` absent;
  transferable streams absent.
- ReadableStream request/response body rejected explicitly
  (TypeError, no upload streaming, `duplex` not claimed) —
  never silently stringified.
- TransformStream backpressure is simplified (no readable-
  pull gating of writable writes); `WritableStreamDefault-
  Controller.signal` is a fresh never-aborting signal.
- Streams are JS classes, not in the M242 interface registry
  table (instanceof/brand still correct).

## §4 Verification (builder)

- Gate 8 checks: CDP 8/8, BiDi 8/8; negctl M252 binary
  (`1cf8ae39`) 0/8. Prior gates M242–M252 all green.
- Battery: default 2170/0 (+1 unit test), realtext 2192/0,
  nodefault 2170/0, stub 89/0, TND 104/47 canonical,
  fuzz 2000/0, M11 hashes unmoved.
- Regressions 450/452 as-run (2 modern-probe external
  timeouts, known), raw 17/17, Gate3 23/23,
  jscompat 149+149 (+both), known-fast median 26.9 ms.
- Binary shas stable pre/post battery: debug `7042db65`,
  release `cee3660f`.
- One VM restart killed the chain mid-realtext; resumed
  without rerunning green phases. One driver-tail bug
  (undefined `$L`/`phase`) meant gates first ran nowhere;
  rerun properly, logs in `~/workspace/m253-logs/`.

## §5 Files

New: `streams_bindings.rs`, `streams.js`, 2 gate scripts,
this evaluation. Modified: `bindings.rs` (Response body/
bodyUsed/consume), `request_bindings.rs` (same for Request),
`blob_bindings.rs` (`stream()`), `shared_body.rs` (stream
body reject), `lib.rs`, `worker_bindings.rs`.

## §6 Risks / follow-ups

EventSource and Worker-blob (rest of audit #4), socket
streaming for fetch bodies, BYOB, CompressionStream,
transferable streams, TransformStream backpressure fidelity.

## §7 Parent verdict

Parent-verified 2026-12-27. Gate CDP 8/8 parent rerun,
BiDi 8/8, negctl M252 0/8, M242-M252 gates green;
battery 2170/0 default+nodefault, realtext 2192/0, stub
89/0, TND 104/47 canonical, fuzz 2000/0, M11 unmoved;
regressions 450/452 as-run (2 modern-probe external
timeouts); raw 17/17, Gate3 23/23, jscompat 149+149;
known-fast median 26.9 ms vs unmoved 50 ms pin (lazy
accessor install); debug 7042db65. Verdict: DONE.
