# M84 Evaluation — Web Crypto API (`crypto.getRandomValues` + `crypto.randomUUID` + `crypto.subtle.digest`)

## §1. What shipped

Tier 1 `crypto.getRandomValues` + `crypto.randomUUID`, plus
Tier 2 `crypto.subtle.digest` (SHA-1/256/384/512 only) —
`docs/M84_PLAN.md`. No other SubtleCrypto methods, no
`CryptoKey`. No new crates in the vendoring sense:
`getrandom = "0.3"`, `sha2 = "0.10"`, `sha1 = "0.10"` added
as direct deps of `veyra-js` — all three versions were
already locked (`getrandom 0.3.4`, `sha2 0.10.9`, `sha1
0.10.7`) and in the local registry cache; `cargo build
--offline` resolved them with no fetch. `uuid` is NOT in
`Cargo.lock`: `randomUUID` is formatted manually.

### §0 decisions, in order

- **§0.1 TypedArray WRITE path — VERIFIED in a scratch
  test BEFORE the binding was written**
  (`tests/scratch_fill.rs`, 4 tests, deleted after the
  binding was verified — the behaviour is covered by
  `tests/crypto.rs` through the binding). The plan's
  sequence works, with ONE correction: **`JsTypedArray::
  constructor` is NOT usable** — it returns the abstract
  `%TypedArray%` constructor, and calling it throws
  `TypeError("the TypedArray constructor should never be
  called directly")` (proven by the scratch test's first
  run: 0/4). The working sequence is the plan's other
  option, via the per-kind `from_array_buffer` (which
  constructs through the INTRINSIC constructor, so page JS
  overwriting the global `Uint8Array` cannot redirect it):
  `getrandom::fill` → `JsArrayBuffer::from_byte_block` →
  same-kind view → `target.set_values(view, Some(0))`.
  Scratch coverage: `Uint8Array` (bytes 1–8 land exactly),
  `Uint16Array` (little-endian elements), `BigUint64Array`
  (`1n`, `2^64-1n`), `Uint8ClampedArray`, `Int8Array`
  (`-1`, `-128`), a view with a non-zero `byte_offset`
  (fill lands at the view's elements, buffer head
  untouched), empty array (no-op), and `Float32Array`
  kind detection.
- **§0.2 `[SecureContext]` — gated per access, from the
  live per-tab `HostState::document_url`.** `is_secure_context`
  is pure Rust (`https`, or `http` + loopback host:
  `localhost`, `127.0.0.1`, `[::1]`; port/userinfo
  stripped, host lowercased; empty / `about:` / `file:` /
  `data:` / unparseable → NOT secure). `subtle` and
  `randomUUID` are getters returning `undefined` outside a
  secure context; `getRandomValues` is not gated. Gate
  group 5 proves the live read: after `goto("about:blank")`
  the getters flip to `undefined` (so `document_url` IS
  updated on `about:blank` navigation — no engine gap
  here). `None` `document_url` (a never-navigated runtime)
  is NOT secure.
- **§0.3 No new crates — the 13 Nov audit note was wrong
  about dependencies (corrected on the record in the
  plan).** Confirmed at build time: the three versions
  were already locked and cached; nothing was fetched.
- **§0.4 Scope kept.** `generateKey` / `importKey` /
  `exportKey` / `sign` / `verify` / `encrypt` /
  `decrypt` / `deriveBits` / `deriveKey` / `wrapKey` /
  `unwrapKey` / `CryptoKey` all absent;
  `crypto.subtle.generateKey` is `undefined` (gate
  group 1). `getRandomValues` on anything but the 9
  integer TypedArrays throws `TypeMismatchError`.

### Files

| File | Lines | What |
| --- | --- | --- |
| `crates/veyra-js/src/crypto_bindings.rs` | ~470 | `crypto` object + `getRandomValues` / `randomUUID` / `subtle.digest` + pure helpers + 3 in-module pure tests |
| `crates/veyra-js/Cargo.toml` | +6 | `getrandom` / `sha2` / `sha1` direct deps |
| `crates/veyra-js/src/lib.rs` | +5 | `mod crypto_bindings` |
| `crates/veyra-js/src/bindings.rs` | +8 | `install_crypto` call + locked-order comment updated (crypto after `file_reader`, before `xhr`) |
| `crates/veyra-js/tests/crypto.rs` | ~270 | 8 Boa-runtime tests |
| `crates/veyra-devtools/tests/client/cdp-crypto.mjs` | 270 | Gate 1 (CDP), 33 assertions |
| `crates/veyra-bidi/tests/client/puppeteer-crypto-bidi.mjs` | 283 | Gate 1 (BiDi), 33 assertions (assertion bodies diff-identical to the CDP gate, 160 lines each) |

No absence tests for `crypto` existed in either M81-lesson
place (`crates/veyra-js/tests/*.rs`,
`crates/veyra-engine-api/tests/resources.rs`) — grepped
clean before and after the build, so nothing was deleted.

## §2. Design and deviations

- **One module** (M81/M82/M83 precedent): `crypto` is a
  plain object (not a constructor — `new crypto()` throws
  `TypeError` because the object is not a constructor, no
  special handling needed). `getRandomValues` is a plain
  method; `randomUUID` and `subtle` are getters reading
  the live `document_url` per access. The subtle object
  (only `digest`) and the `randomUUID` function are stored
  in `__veyra_refs` at install time, so the getters are
  same-object.
- **RNG source: `getrandom::fill` (OS CSPRNG).** A
  `getrandom` error throws a named `OperationError`; there
  is no PRNG fallback anywhere.
- **Errors are real named `Error` objects with an own
  `name`** (the M83 abort-reason precedent, thrown via
  `BoaError::from_opaque`) — `QuotaExceededError`,
  `TypeMismatchError`, `NotSupportedError`, `OperationError`,
  `TypeError` for non-objects / bad algorithm identifiers.
  This is a deliberate refinement of the M81
  `type_error("Name: ...")` convention: the thrown value's
  `.name` reads as the spec name, so gates assert
  `e.name` directly instead of parsing a message prefix.
  No `DOMException` constructor exists yet.
- **`subtle.digest(algorithm, data)`**: algorithm is a
  string (case-sensitive per spec) or an object with a
  string `name`; anything else is a `TypeError` rejection
  (NOT a WebIDL string coercion — a number algorithm
  rejects instead of coercing to `"123"` → `NotSupportedError`;
  documented deviation, untested by the gate). Data is a
  BufferSource via the M83 shared readers
  (`array_buffer_bytes` / `typed_array_bytes` — no second
  reader written). The hash is computed synchronously in
  Rust; the promise settles through ONE `GenericJob` on
  `drain_jobs` (M81/M83 shape) with an `ArrayBuffer` built
  by `make_array_buffer`. Unknown algorithm →
  `NotSupportedError` rejection; non-BufferSource →
  `TypeError` rejection.
- **`randomUUID`**: 16 random bytes; version nibble `0100`,
  variant top bits `10`; lowercase hex `8-4-4-4-12`.
  `format_uuid_v4` is pure Rust with fixed-bytes tests.
- **Gate-script fix (builder's own bug, not the engine):**
  the first BiDi run failed with `waitFor is not defined`
  — the `waitFor` helper lives before group 1 in the CDP
  script, so the generator script (which extracts the body
  from group 1 on) did not copy it. Fixed by adding the
  helper to the BiDi harness in `make-bidi-gate.py` and
  re-generating; the re-run went 33/33.
- **Not shipped (not deviations, just out of scope):**
  every other SubtleCrypto method, `CryptoKey`,
  `getRandomValues` on float types / `DataView`,
  `digest` on anything but SHA-1/256/384/512.

## §3. Gates

Two new gate scripts, local fixtures only (randomness is
local, no network). The fixture page is served from
`127.0.0.1` (loopback = secure, §0.2); the non-secure
group navigates to `about:blank` explicitly first.
33 assertions each; the BiDi script's assertion bodies
are diff-identical to the CDP script's (verified by
`diff` after the transform — 160 lines each).

| Group | Assertions | What |
| --- | --- | --- |
| 1 | 7 | presence/shape (secure): `typeof crypto` `"object"`, `getRandomValues`/`randomUUID`/`subtle.digest` functions, `new crypto()` throws `TypeError`, `subtle.generateKey` `undefined` |
| 2 | 8 | `getRandomValues`: 9 types filled + same object + lengths + two calls differ + BigInt + empty + clamped range (1 combined), 65536 ok, 65537 `QuotaExceededError`, Float32/Float64/DataView `TypeMismatchError`, non-object `TypeError`, plain object `TypeMismatchError` |
| 3 | 1 | `randomUUID`: v4 regex + 100 unique (combined) |
| 4 | 10 | `subtle.digest`: SHA-256/1/384/512 `"abc"` vectors, `{ name }` form, unknown → `NotSupportedError`, ArrayBuffer/Uint8Array/DataView inputs, `Promise<ArrayBuffer>` + `byteLength` 32 |
| 5 | 6 | non-secure (`about:blank`): `typeof crypto` still `"object"`, `subtle`/`randomUUID` `undefined`, `getRandomValues` still a function + works, `randomUUID()` throws `TypeError` |
| 6 | 1 | M71 payoff: `crypto` PRESENT, `subtle.digest` PRESENT-in-Tier-2 |
| **Total** | **33** | per driver |

Unit tests: `crates/veyra-js/tests/crypto.rs`, 8 tests
(presence, fill, errors, uuid format, digest vectors,
digest inputs + promise shape, non-BufferSource reject,
non-secure context). Pure-Rust tests in-module: 3
(`is_secure_context` secure/not-secure cases,
`format_uuid_v4` fixed bytes).

## §4. Results

Own runs, `~/workspace/m84-logs/` (UTC timestamps in the
logs; WIB = UTC + 7).

- Unit (`veyra-js --test crypto`): **8/8** (first run
  7/8 — the one failure was the builder's own test bug:
  `byteLen` is a number, asserted with `eval_str`;
  fixed to `eval_num`, re-ran 8/8).
- Unit (`veyra-js --lib`): **139/139** (136 + 3 new
  pure-Rust crypto tests).
- Gate 1 CDP (`cdp-crypto.mjs`): **33/33 + ALL OK**,
  exit 0 (first run, `gate1-cdp.log`, 34 OK lines).
- Gate 1 BiDi (`puppeteer-crypto-bidi.mjs`): **33/33 +
  ALL OK**, exit 0 (second run, `gate1-bidi2.log`, 34 OK
  lines). The first run failed with `waitFor is not
  defined` — the builder's gate-generator bug (see §2),
  not the engine; fixed and re-ran green.
- Builds (final tree): debug exit 0, release exit 0,
  zero warnings (`cargo check` clean after the
  `document_url: Option<String>` fix and one unused-import
  removal).

### Battery (00:08:40–00:32:36 UTC)

| Phase | Passed | Failed |
| --- | --- | --- |
| default | 1308 | 0 |
| real-text | 1328 | 0 |
| no-default | 1308 | 0 |
| stub | 45 | 0 |
| true-no-default | 70 | 47 (baseline, unchanged) |
| M11 style + geometry | ✓✓ | — |
| fuzz | 2000/2000, 0 panics | slowest 14,671 µs |

Cross-check: 1308+1328+1308+45+70 = **4059/47** =
M83's 4026/47 + 33 (11 new tests × 3 phases) — closes
exactly. The true-no-default failure set is
byte-identical to M83's (47 lines, diff empty). The 11
new tests are the 8 `crypto.rs` tests + the 3 in-module
pure tests.

### Regressions / raw / Gate 3 (final tree)

- Regressions: **79/83 in-run** (`REGRESSIONS: pass=79
  fail=4`). Suite is 83 scripts (81 + the 2 new crypto
  gates, which pass in-run with ALL OK on both drivers).
  The 4 failures:
  1. `cdp-fetch-companions.mjs` + `puppeteer-fetch-
     companions-bidi.mjs` — STALE gate assertions (the
     M81/M83 lesson, fourth instance): their M71
     checklist expected `typeof crypto === "undefined"`,
     and M84 makes it `"object"`. Fixed in both scripts
     (expectation + label + header comments) and both
     re-ran green (`fix-gate-cdp-fetch.log`,
     `fix-gate-bidi-fetch.log`, ALL OK, exit 0).
  2. `playwright-early-dcl.mjs` — the known title-race
     flake (`FAIL: title readable right after DCL goto`).
     Isolated re-run: exit 0,
     `{"ok":true,"dclMs":3040,"loadMs":3159}`.
  3. `playwright-wikipedia.mjs` — the known
     environmental flake (`page.goto: Timeout 10000ms
     exceeded`). Isolated re-run: exit 0,
     `{"ok":true,"ms":9845,"title":"Internet -
     Wikipedia","bodyChars":146698}` — 9,845 ms, just
     under the 10 s timeout; a margin flake, not a
     regression.
- Probe drivers: CDP + BiDi modern probes **11/11
  `firstFailure: null`** each (crypto now flips to
  present in the M71 checklist; `subtle` is
  PRESENT-in-Tier-2).
- Raw: **9/9** (`RAW: pass=9 fail=0`).
- Gate 3: **23/23** (`GATE3: pass=23 fail=0`).
- Fuzz: **2000/2000**, 0 panics.

## §5. Findings and follow-ups

- **`JsTypedArray::constructor` returns the abstract
  `%TypedArray%` constructor.** The plan listed it as an
  option for building the same-kind source view; the
  scratch test proved it unusable (throws on call). The
  per-kind `from_array_buffer` route (intrinsic
  constructors) is the correct one — any future TypedArray
  writer should use it, not `constructor()`.
- **Named `Error` via `from_opaque` is the better throw
  shape** (this milestone's `throw_named`): the thrown
  value's `.name` reads as the spec name. XHR still uses
  the M81 `type_error("Name: ...")` convention; a future
  pass could unify the older bindings onto `throw_named`,
  but that is a churn-only change — not smuggled in here.
- **`digest` on a string rejects** (a string is not a
  BufferSource) — the gate asserts it. `TextEncoder` does
  not exist in Veyra yet, so digest inputs in the gate are
  built from `Uint8Array` literals.
- **`Response.blob()` / `Response.arrayBuffer()`** (M83
  §5, still open) and **`TextEncoder` / `TextDecoder`**
  are the obvious next small companions — neither is
  claimed here.
- **No `DOMException` yet.** `digest`'s
  `NotSupportedError` is a named `Error`; `reason
  instanceof DOMException` would be `false`. If a later
  milestone builds `DOMException`, the crypto errors
  should be re-pointed at it (same note as M83 §5 for
  `AbortError`).

## §6. Next

M85 (Canvas 2d — see `~/workspace/m85-audit-note.md`).
The M71 checklist now reads: present `fetch`,
`MutationObserver`, `localStorage`/`sessionStorage`/
`indexedDB`, `XMLHttpRequest`, `WebSocket`, `FormData`,
`URLSearchParams`, `Blob`, `FileReader`, `AbortController`,
`crypto` (`getRandomValues` / `randomUUID` Tier 1,
`subtle.digest` Tier 2); still absent
`crypto.subtle` beyond `digest`, `ResizeObserver`,
`matchMedia`; still undefined `window.scrollTo`,
`scrollIntoView`, `serviceWorker`, `attachShadow`,
`div.animate`; still throwing canvas 2d / SVG
`createElementNS`; still no global `CSS`.

## §7. Parent verification (independent, own runs, `~/workspace/m84-logs-v/`)

### §7.1 What the parent checked in code (not copied from §§1–6)

- `crypto_bindings.rs` (462 lines) read end-to-end. The fill sequence is
  exactly the plan's §0.1 as corrected: `getrandom::fill` → `JsArrayBuffer::
  from_byte_block` → per-kind `from_array_buffer` (lines 214–224) →
  `target.set_values(source, Some(0))` (line 232). `set_values` is called
  on the TARGET view, so a view with a non-zero `byte_offset` fills only
  its own elements — the scratch test's coverage claim holds by
  construction, and the parent's own Gate 1 run asserts it live (see
  §7.3). `byteLength > 65536` is checked on the target view's `byte_length`
  (line ~200), before any RNG call — the quota is enforced on what the
  caller asked to fill, not on the underlying buffer.
- `is_secure_context` (lines 69–99): scheme lowercased, `https` → secure
  regardless of host; `http` + loopback host only (`localhost`,
  `127.0.0.1`, `[::1]`); userinfo stripped via `rsplit('@')`, port
  stripped, IPv6 bracket handled. `http://192.168.1.1/` is NOT secure
  (pure test asserts it — correct: private ≠ loopback). Empty / `about:` /
  `file:` / `data:` / unparseable → NOT secure. The `about:blank` non-secure
  decision is the documented one from the plan, not a spec inheritance
  claim.
- Getters: `randomUUID` and `subtle` are accessors reading
  `secure_document(state)` live per access (lines ~370–390); the subtle
  object and the uuid function are stored in `__veyra_refs` at install,
  so the getters are same-object. One M83-lesson footnote: the getters'
  `.unwrap_or(BoaValue::undefined())` fallbacks are dead code (the
  `get_from_refs` trap — a missing key returns `Some(undefined)`, not
  `None`), but the keys are stored at install time, so the fallback can
  never fire; harmless, not worth churn.
- `digest`: algorithm parsed by `digest_algorithm` (string, or object with
  a string `name` — anything else `TypeError`); data via the M83 shared
  readers (`array_buffer_bytes` / `typed_array_bytes` — no second reader,
  confirmed by grep); hash computed synchronously in Rust, promise
  settled through ONE `GenericJob` via `schedule_settle` (the M81/M83
  shape). `named_error` builds a real `Error` with an own `name` via the
  `Error` constructor + `set("name", ...)`, thrown via `BoaError::
  from_opaque` — the thrown value's `.name` reads as the spec name, so
  the gates assert `e.name` directly. This is a deliberate refinement of
  the M81 `type_error("Name: ...")` convention, stated openly in §2.
- Install order verified in `bindings.rs`: blob (:7055) + abort (:7059)
  first, params, form_data, file_reader (:7069), crypto (:7073), then xhr
  and ws — the locked-order comment names crypto explicitly. The
  no-statics comment is intact; `grep -c OnceLock crates/veyra-js/src/`
  = 0 (the `BOUNDARY_COUNTER` `AtomicU64` in `form_data.rs` remains the
  only process-wide static, a bare `u64`).

### §7.2 Own runs (final tree, no numbers copied from the builder)

- Builds: `cargo build --offline` debug exit 0, release exit 0.
- Unit: `cargo test -p veyra-js --test crypto` **8/8**; `veyra-js --lib`
  **139/139** (136 + 3 new pure tests).
- Gate 1 (own runs, logs `gate1-cdp.log` / `gate1-bidi.log`): CDP
  **33/33 + ALL OK** (34 OK lines), BiDi **33/33 + ALL OK** (34 OK lines).
- Battery (ALL DONE 01:01:10 UTC): default **1308/0**, real-text
  **1328/0**, no-default **1308/0**, stub **45/0**, TND **70/47**,
  M11 ✓✓, fuzz **2000/2000**, slowest 16,135 µs. Cross-check:
  1308+1328+1308+45+70 = **4059/47** = M83's 4026/47 + 33 (11 new
  tests × 3 phases) — closes exactly. The TND failure set (47 lines)
  is byte-identical to M83's (diff empty).
- Regressions: **83/83, fail=0** on the parent's FULL re-run
  (`REGRESSIONS: pass=83 fail=0`). The first parent attempt was killed
  by a VM restart at 15/83 scripts (restart #12, ~08:04 WIB); per the
  standing rule the parent re-ran from scratch and tallied nothing from
  the partial run. The builder's in-run 79/83 does not survive into the
  parent tally: its 2 stale M83 fetch-companions assertions were fixed
  (M71 checklist now expects `crypto` present — the fourth instance of
  the M81/M83 stale-absence lesson) and both gates pass in the parent's
  run, and the 2 flakes (early-dcl title race, wikipedia 10 s timeout)
  passed in-run this time. The two new crypto gates pass in-run with
  ALL OK on both drivers.
- Probes: CDP + BiDi modern probes **11/11 `firstFailure: null`** each;
  `crypto` now flips to present in the M71 checklist, `subtle` is
  PRESENT-in-Tier-2 (`digest` only).
- Raw: **9/9**. Gate 3: **23/23**.

### §7.3 Adjudications

1. **The `JsTypedArray::constructor` correction is real and proven.**
   The plan listed it as the primary option for building the same-kind
   source view; the scratch test's first run (0/4) proved it returns the
   abstract `%TypedArray%` constructor, which throws on call. The
   per-kind `from_array_buffer` route (intrinsic constructors, immune to
   page JS overwriting the global) is the correct one — any future
   TypedArray writer should use it, not `constructor()`. The parent
   confirms this from the code, not just the scratch report.
2. **The `throw_named` refinement is accepted.** Real named `Error`
   objects (own `name`) are a better throw shape than the M81
   `type_error("Name: ...")` convention; gates assert `e.name` directly.
   XHR still uses the older convention — a future unification pass is
   churn-only and is NOT smuggled into this milestone (same position as
   §5).
3. **`digest` algorithm `TypeError` (no WebIDL coercion) is a documented
   deviation, not a bug.** A number algorithm rejects with `TypeError`
   instead of coercing to `"123"` → `NotSupportedError`. It is untested
   by the gate (stated in §2) — the parent notes it here so it is not
   discovered later as a surprise. Low stakes: real callers pass strings
   or `{ name }` objects.
4. **No `DOMException` yet — the re-pointing note stands.** `digest`'s
   `NotSupportedError` and the abort reason (M83) are named `Error`s;
   if a later milestone builds `DOMException`, both should be re-pointed
   (same note as M83 §5).
5. **The builder's two first-run failures were its own bugs, not the
   engine** (BiDi `waitFor` helper missing from the generated harness;
   unit `byteLen` asserted with `eval_str` instead of `eval_num`) — both
   fixed and re-run green. The parent's own runs were first-time green
   on the final tree, which is the stronger evidence.
6. **The 13 Nov audit note's dependency premise is retired, again.**
   `getrandom`/`sha2`/`sha1` were already locked and cached; nothing was
   fetched (`cargo build --offline` resolved them). The plan's §0.3
   correction is confirmed by the build itself.

### §7.4 Verdict

M84 is DONE. Tier 1 `getRandomValues` + `randomUUID` and Tier 2
`subtle.digest` are green on both drivers with the SecureContext gating
per access from the live per-tab `document_url`, the TypedArray write
path proven in a scratch test and confirmed in code, and every parent
number reproducing or improving on the builder's (regressions 83/83
clean vs the builder's 79/83 with two fixed stale assertions and two
flakes). Next: M85 (Canvas 2d).
