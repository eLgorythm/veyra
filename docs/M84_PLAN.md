# M84 Plan — Web Crypto API (`crypto.getRandomValues` + `crypto.randomUUID` + `crypto.subtle.digest`)

Milestone 5 of the finish-everything chain (El 2026-11-13 05:00; M79 PARKED, Bab IV EXCLUDED).
Parent audit: fresh, 2026-11-16, from the repo — NOT from the 2026-11-13 audit note alone.
That note's dependency premises are STALE (corrected on the record in §0.3 below).

## §0. Decisions, in order — resolve FIRST, report in eval §1

### §0.1 The TypedArray WRITE path — PINNED by the parent audit (not by the builder)

`getRandomValues` must fill the CALLER's TypedArray in place and return the same
object. The read path is proven in-tree (`blob_bindings.rs:123-146`:
`JsTypedArray::from_object` → `typed.buffer(ctx)` → `view_bytes` via
`JsArrayBuffer::data()`).

The write path is DIFFERENT and was the open item in the 15 Nov research (§3.5).
Parent-verified against the local Boa 0.22.0 source
(`~/.cargo/registry/src/*/boa_engine-0.22.0`):

- `JsArrayBuffer::data()` returns `Option<&[u8]>` — IMMUTABLE only.
- The mutable slice (`bytes_mut`, `array_buffer/mod.rs:231`) is `pub(crate)` —
  NOT reachable from `veyra-js`.
- The PUBLIC write surface on `JsTypedArray`
  (`src/object/builtins/jstypedarray.rs`) is: `fill<T>` (single value only),
  `set_values(source: JsValue, offset: Option<u64>, ctx)` (line 454 — calls
  `TypedArray.prototype.set`), `copy_within`, `reverse`, `sort`. There is NO
  public mutable byte slice.

**Therefore the fill strategy is:** build a source view OF THE SAME KIND over a
fresh `ArrayBuffer` holding the random bytes, then `target.set_values(view, Some(0), ctx)`.

1. `getrandom::fill(&mut bytes)` — `byteLength` bytes.
2. `JsArrayBuffer::from_byte_block(bytes, ctx)?` (proven pattern, `blob_bindings.rs:108`).
3. Build a view of the TARGET's kind over that buffer: call the kind's
   constructor (from the global object by kind name, or via
   `JsTypedArray::constructor(ctx)`) with the buffer as its argument.
4. `target.set_values(view_jsvalue, Some(0), ctx)?`.

Why same-kind, not a `Uint8Array` source for everything: `set` copies
ELEMENT-wise with conversion. A `Uint8Array` source into a `Uint16Array`
target would zero-extend each byte into an element — NOT a byte fill. The
source view must have exactly the target's element length and kind, so the
copy reproduces the raw bytes (including `BigInt64Array`/`BigUint64Array`,
whose elements are read as BigInts from the same bytes, and
`Uint8ClampedArray`, whose 0–255 values pass through unchanged).

Builder: verify this exact sequence in a scratch test BEFORE writing the
binding. If `set_values` proves unworkable for any kind, report the evidence
and STOP — do NOT silently fall back to per-element indexed property writes.
That fallback is a documented deviation only if El accepts it, never a quiet
substitution (65,536 indexed sets is not a fill).

### §0.2 `[SecureContext]` — gating per access, from the LIVE `document_url`

Spec (W3C WebCryptoAPI L2 FPWD, read 15 Nov): `getRandomValues` is NOT gated;
`subtle` and `randomUUID()` ARE `[SecureContext]`. Veyra has NO secure-context
concept (zero mentions in `veyra-js`/`veyra-engine-api`).

Decision (locked): **gate per access, from the live per-tab
`HostState::document_url`** — NOT by conditional installation. `install_globals`
has a FIXED surface (`bindings.rs:6`) and `document_url` changes on every
navigation without a reinstall, so conditional installation would be wrong
twice over.

- `is_secure_context(url: &str) -> bool`, pure Rust, in the new crypto module:
  secure iff scheme is `https` OR the host is loopback (`localhost`,
  `127.0.0.1`, `[::1]`). Parse scheme+host the way `origin_of`
  (`storage.rs:202`) does; lowercase the host, strip the port. Empty URL,
  `about:`, `file:`, `data:`, unparseable → NOT secure (follows `origin_of`'s
  opaque treatment — `about:blank` does NOT inherit security here; document
  it). Plain `#[test]` unit tests, no Boa runtime (El's atomic-helper rule).
- `subtle` is a GETTER on the `crypto` object: non-secure → `undefined`
  (the IDL meaning of `[SecureContext]` — the member does not exist there).
- `randomUUID` is a GETTER returning the function in secure contexts,
  `undefined` otherwise — so calling it in a non-secure context throws a
  plain JS `TypeError` (`undefined` is not a function), NOT a `SecurityError`.
- `getRandomValues` is installed plain, no gating.
- The gate reads `document_url` live per access via `state.borrow().document_url.clone()`
  (the proven pattern at `bindings.rs:3886, 4325, 4475, 4673, 6189, 6258`).
  Per-tab `HostState` keeps M41/M42 isolation intact — no statics, no
  `OnceLock` (M83 rule, still binding).

Exposing `subtle`/`randomUUID` without gating is NOT shipped. If a future
milestone wants it, that is an explicit deviation in ITS eval §6 — never
claimed spec-conformant here.

### §0.3 No new crates — the 13 Nov audit note was wrong about dependencies

- `sha2 = "0.10"` and `getrandom = "0.3"` are ALREADY direct deps of
  `veyra-resource` (`Cargo.toml:33-34`), used by M68 `digest_auth.rs`
  (RFC 7616 vectors, byte-for-byte tested). `sha1 0.10.7` is already in
  `Cargo.lock` (transitive).
- Add to `veyra-js/Cargo.toml` directly: `getrandom = "0.3"`,
  `sha2 = "0.10"`, `sha1 = "0.10"`. Do NOT add a `veyra-js → veyra-resource`
  dependency (it would drag `veyra-net`/image in; the hashes are cheaper
  direct). All three versions are already locked (`getrandom 0.3.4`,
  `sha2 0.10.9`, `sha1 0.10.7`) and in the local registry cache — builder
  verifies `cargo build --offline` resolves them FIRST and reports if any
  cannot be fetched, rather than vendoring anything.
- `uuid` is NOT in `Cargo.lock` or the cache: `randomUUID` is formatted
  manually from 16 random bytes (the only offline option).

### §0.4 Scope: Tier 1 + `subtle.digest` in this milestone, nothing else

- Tier 1: `crypto.getRandomValues` + `crypto.randomUUID`.
- Tier 2 (in M84): `crypto.subtle.digest` only — SHA-1/256/384/512.
  Digest is small (one function + a promise) and `sha2` is already in-tree
  and tested by M68, so it rides along; the M71 payoff flips `subtle` to
  PRESENT-in-Tier-2.
- NOT in M84: `generateKey`/`importKey`/`exportKey`/`sign`/`verify`/
  `encrypt`/`decrypt`/`deriveBits`/`deriveKey`/`wrapKey`/`unwrapKey`,
  `CryptoKey`, `getRandomValues` on anything but the 9 integer TypedArrays.
  Those are a separate milestone (they need `CryptoKey` + key management).

## §1. Design

One module, `crates/veyra-js/src/crypto_bindings.rs` (M81/M82/M83 precedent:
one module per API family, own `install_*` fn, registered in `lib.rs`,
called from `install_globals` after `file_reader` and before `xhr` — update
the locked-order comment: blob+abort first, then params/form_data/file_reader,
then crypto, then xhr/ws, fetch last).

- `crypto` object: installed always (fixed surface), NOT constructible
  (`new crypto()` → `TypeError`). Members: `getRandomValues` (plain fn),
  `randomUUID` (getter per §0.2), `subtle` (getter per §0.2, returns the
  `SubtleCrypto` object with ONLY `digest` installed; `generateKey` etc.
  are absent — `crypto.subtle.generateKey` is `undefined`, honest absence).
- RNG source: `getrandom::fill` (OS CSPRNG) — never hand-rolled, never
  `Math.random`. State the source in eval §1. `getrandom` errors (should not
  happen on a system with an OS source) → throw a named `Error`
  (`OperationError`); do NOT fall back to a PRNG.
- Errors follow the M81 convention (named `Error` with an own `name`, no
  `DOMException` constructor — M83's abort-reason precedent; gates assert
  `` `${e.name}: ${e.message}` ``):
  - `getRandomValues` arg not an object → `TypeError`.
  - arg is `Float32Array`/`Float64Array`/`DataView`/anything not one of the
    9 integer TypedArrays → `TypeMismatchError`.
  - `byteLength > 65536` → `QuotaExceededError`.
  - Detached buffer → `TypeError` (Boa's `set_values` throws; do not mask it).
  - `randomUUID` is a getter, so no Rust-side error (see §0.2).
  - `digest` unknown algorithm name → `NotSupportedError`; non-BufferSource
    data → `TypeError`. Algorithm accepts a string (`"SHA-256"`, case-sensitive
    per spec) or an object with a `name` string (`{ name: "SHA-256" }`).
- `randomUUID`: 16 random bytes; `bytes[6]` top nibble `0100` (version 4);
  `bytes[8]` top two bits `10` (variant); lowercase hex, `8-4-4-4-12`
  (RFC 4122 §3). Pure-Rust formatter `format_uuid_v4(bytes: &[u8; 16]) -> String`,
  plain `#[test]`s with fixed bytes (El's atomic-helper rule).
- `subtle.digest(algorithm, data)`: data is a BufferSource — reuse
  `array_buffer_bytes` / `typed_array_bytes` from `blob_bindings.rs`
  (M83 shared helpers; do NOT write a second reader). Compute the hash
  synchronously in Rust (`Sha256::digest` etc.), resolve the promise through
  ONE `GenericJob` on `drain_jobs` (M81/M83 deferred-delivery shape) with an
  `ArrayBuffer` built by `JsArrayBuffer::from_byte_block`. Reuse the promise
  helpers (`bindings.rs:3995-4000`).

## §2. Gates

`cdp-crypto.mjs` (`crates/veyra-devtools/tests/client/`) +
`puppeteer-crypto-bidi.mjs` (`crates/veyra-bidi/tests/client/`), local
fixtures only (randomness is local, no network). The fixture page is served
from `127.0.0.1` (loopback = secure, §0.2); the non-secure group navigates to
`about:blank` first — NOTE: evaluate on a NEVER-navigated blank tab is a
known hang (M71 follow-up), so the gate MUST `goto("about:blank")` explicitly
before evaluating; if that still hangs, report it as a gate-blocker, do not
work around it by faking the context.

| Group | What |
| --- | --- |
| 1 | presence/shape (secure, 127.0.0.1): `typeof crypto` `"object"`, `getRandomValues`/`randomUUID`/`subtle.digest` functions, `new crypto()` throws `TypeError`, `crypto.subtle.generateKey` is `undefined` |
| 2 | `getRandomValues`: all 9 integer types filled, SAME object returned, values differ across two calls, length preserved, empty array ok, 65536 bytes ok, 65537 throws `QuotaExceededError`, `Float32Array`/`Float64Array`/`DataView` throw `TypeMismatchError`, non-object throws `TypeError`, `Uint8ClampedArray` values in 0–255 |
| 3 | `randomUUID`: regex `^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$`, 100 calls all unique, lowercase |
| 4 | `subtle.digest`: SHA-256 `"abc"` → `ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad`, SHA-1/384/512 known vectors, `{ name: "SHA-256" }` object form, unknown algorithm → `NotSupportedError`, `ArrayBuffer`/`Uint8Array`/`DataView` inputs, result is a `Promise<ArrayBuffer>` with the right `byteLength` |
| 5 | non-secure (`about:blank`): `typeof crypto.subtle` `"undefined"`, `typeof crypto.randomUUID` `"undefined"`, `getRandomValues` still works |
| 6 | M71 payoff: `crypto` PRESENT (object), `subtle` PRESENT-in-Tier-2 (`digest` only) |

## §3. Tests

`crates/veyra-js/tests/crypto.rs`: pure-Rust tests (`is_secure_context`
cases: https, http+127.0.0.1, http+localhost, http+[::1], http+example.com,
empty, about:blank, file:; `format_uuid_v4` from fixed bytes) + Boa-runtime
tests (presence, getRandomValues fill + same-object, randomUUID format,
digest vectors). No absence tests for `crypto` existed in either M81-lesson
place (`veyra-js/tests/*.rs`, `engine-api/tests/resources.rs`) — builder MUST
grep both places again at build time; a stale absence test is the M81/M83
lesson (third instance would be embarrassing).

## §4. Verification baselines (M83 PARENT numbers — do NOT copy M80/M81)

Battery: default **1297**, real-text **1317**, no-default **1297**, stub **45**,
TND **70/47**, M11 ✓✓, fuzz **2000/2000** (slowest 20,640 µs).
Regressions baseline **81 → 83** (two new gate scripts join the glob
automatically — verify the count). Raw **9/9**, Gate 3 **23/23**.
Cross-check: new tests × 3 phases must close exactly against the M83 sum
(1297+1317+1297+45+70 = **4026/47**).

Eval: `docs/CRYPTO_EVALUATION.md` (§§1–6 builder, §7 "[Parent fills in.]").

## §5. Driver + workflow rules (standing)

- Copy ALL FOUR drivers from `~/workspace/m83-logs-v/` into
  `~/workspace/m84-logs/` and update the hardcoded `L=` in EVERY one
  FIRST, then diff all of them against the previous milestone's before the
  first run (M80 lesson — the regression driver once overwrote M78's logs).
- Build the binary, not just the libraries (`cargo build --offline`, debug +
  release) before gates. Suites run SEQUENTIALLY; never a second full cargo
  run beside a live one. Each `muse.exec` is a fresh shell: prefix
  `export PATH="$HOME/.cargo/bin:$PATH"` AND `cd ~/workspace/veyra`.
- Gate scripts do NOT rebuild the binary. Gates run on an IDLE VM.
- Brevity guard: ALL long output to log files in `~/workspace/m84-logs/`;
  report back in ONE concise message: files changed, unit/gate/battery/
  regression/raw/Gate 3 numbers, deviations, open items. No pasted logs.
