# M177 — `TextEncoder` / `TextDecoder` (chain item 21)

## §1 Goal and scope

M177 closes chain item 21: `TextEncoder` and `TextDecoder` do not
exist in Veyra (zero symbols in any crate; matrix NOT_IMPLEMENTED).
Researched 2026-12-08 from the live Encoding Standard §7.2–§7.6
(note: `~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/research-2026-12-08-textencoder-textdecoder.md`).
Both are `[Exposed=*]` — window AND worker scope. Throws are plain
JS `RangeError`/`TypeError`, NOT DOMExceptions (do not route through
M175's `throw_dom_exception`).

Parent audit (2026-12-08 ~18:10 WIB): no `encoding_rs` dependency
yet; crates.io index + static endpoints reachable from the VM, so
`cargo fetch` works and the crate then lives in the local registry
cache for the drivers' `--offline` builds. `Uint8Array` exists via
Boa (`JsUint8Array`, crypto_bindings). The M147 windows-1252 table in
`veyra-net/src/decode.rs` is document decoding, not this API — do
not rewire it.

### §1.1 IN — dependency: `encoding_rs` 0.8.44 in `veyra-js`

One new dependency for the full WHATWG label table + all legacy
decoders + incremental `Decoder` state (streaming). Hand-rolling
Shift_JIS/GBK/Big5/EUC tables duplicates the crate written for
exactly this. `Cargo.lock` updates with it (the lockfile is
committed since M176). Bindings are hand-written; the crate never
leaks into the JS surface.

### §1.2 IN — `TextEncoder` (window + worker)

`constructor()`, `encoding === "utf-8"`, `encode(input = "")` →
`Uint8Array`, `encodeInto(source, destination)` → `{read, written}`
with `read` counted in UTF-16 code units, stopping at a code-point
boundary when the destination is too small (never split a scalar
value). Input is USVString: lone surrogates become U+FFFD before
encoding — verify the Boa string conversion path actually does this;
do not assume `to_string()` handles it.

### §1.3 IN — `TextDecoder` (window + worker)

`constructor(label = "utf-8", {fatal = false, ignoreBOM = false})`;
getters `encoding` (canonical lowercase name), `fatal`, `ignoreBOM`.
Unknown label OR a `replacement`-encoding label → `RangeError`.
`decode(input?, {stream = false})` → string; `stream: true` keeps
decoder state across calls (fragmented multi-byte sequences), a
non-stream call flushes and resets. `fatal: true` + invalid bytes →
`TypeError` AND the decoder resets. One leading U+FEFF is stripped
for UTF-8/UTF-16LE/BE unless `ignoreBOM: true`. Input is
AllowSharedBufferSource: ArrayBuffer, any typed array, DataView
(respecting byteOffset/byteLength). Legacy labels (shift_jis, gbk,
euc-jp, euc-kr, big5, iso-8859-*, windows-125x, …) decode via
encoding_rs; `encoding` reports the canonical name
(`"shift_jis"`, `"windows-1252"`).

### §1.4 OUT

- `TextDecoderStream` / `TextEncoderStream` (need the Streams API —
  separate Tier 2).
- Rewiring document charset decoding (`veyra-net/src/decode.rs`,
  M147) onto encoding_rs — separate decision, not this milestone.
- `SharedArrayBuffer` input specifics beyond accepting the buffer
  source shapes Boa exposes.

## §2 Spec basis (research read, 2026-12-08)

Encoding Standard §7.4 (TextEncoder: UTF-8 only, no label argument,
no stream option; encode runs the UTF-8 encoder in fatal mode which
cannot error), §7.1–§7.2 (TextDecoder: label resolution, RangeError
on unknown/replacement, fatal TypeError + reset, BOM stripping in
the I/O queue serialization, do-not-flush streaming), §4.2 label
table. Gate cases in §4 come from the research note's verified list.

## §3 Verification targets

Standard full driver (11 phases): build (touch-forced debug +
release sha reproduction; note the new dependency changes both
binaries — shas are new, reproduction is against the builder's saved
binaries), gate, negctl vs the M176 binary
(`~/workspace/m176-logs-v/veyra-debug-m176`, debug `fd6f813c…`),
gates-prev (M153/M163–M176 gates + M128 + M120 + cors-fetch),
battery (default / realtext / nodefault / stub / true-nodefault
47-set identity / fuzz 2000 / M11 hashes), regressions, raw 17,
Gate 3 23, jscompat 80/0/0 + 80/0/0 + 6/6, lib, matrix, CDP count
(92/16 expected unchanged). Probes: re-run only if the builder
judges a probe-surface change; otherwise M174 numbers stand.
Matrix: TextEncoder/TextDecoder row(s) updated in BOTH
`TEST_CAPABILITY_MATRIX.md` and `TEST_CAPABILITY_STATE.json`.
Cargo.lock change is part of the milestone (committed at wrap-up).

## §4 Gate design (builder writes the exact check list; targets below)

Twin scripts (loopback `http` fixture only, every evaluate total):
`crates/veyra-bidi/tests/client/puppeteer-text-encoding-bidi.mjs` +
`crates/veyra-devtools/tests/client/playwright-text-encoding.mjs`.
Targets:

1. `new TextEncoder().encoding === "utf-8"`; `encode("héllo")`
   exact UTF-8 bytes, result `instanceof Uint8Array`.
2. `encode()` no-arg and `encode("")` → length 0.
3. `encode` emoji (4-byte) exact bytes; lone surrogate → U+FFFD
   bytes (EF BF BD).
4. `encodeInto` exact `{read, written}` full fit.
5. `encodeInto` narrow destination stops at code-point boundary
   (multi-byte char not split; read/written exact).
6. `new TextDecoder().encoding === "utf-8"`, `fatal === false`,
   `ignoreBOM === false`; decode UTF-8 bytes round-trip.
7. `new TextDecoder("bogus-label")` throws `RangeError`;
   `new TextDecoder("replacement")` throws `RangeError`.
8. Label aliases canonicalize: `"utf8"` → `"utf-8"`,
   `"latin1"`/`"iso-8859-1"` → `"windows-1252"`,
   `"sjis"` → `"shift_jis"` (builder verifies exact aliases from
   the label table).
9. windows-1252 decode: byte 0x93/0x94 → curly quotes (WHATWG
   table, not Latin-1 controls).
10. shift_jis decode of a known byte sequence → expected string.
11. utf-16le decode (+ BOM stripped); utf-16be decode.
12. UTF-8 BOM stripped by default; kept with `ignoreBOM: true`.
13. `fatal: true` + invalid UTF-8 → `TypeError`; decoder reset
    (next decode of valid bytes works, no leftover state).
14. Non-fatal invalid UTF-8 → U+FFFD replacement.
15. `stream: true` split mid multi-byte sequence across two calls,
    then flush — concatenated output exact.
16. decode input shapes: ArrayBuffer, Uint8Array subarray with
    byteOffset, DataView — all decode the right window.
17. Worker scope: both constructors exist and round-trip inside a
    dedicated worker.
18. Nondiscriminating: `typeof TextEncoder` guard shape /
    `encode` of ASCII (passes trivially? builder adjudicates —
    on the M176 binary the constructors do not exist, so most
    checks are discriminating; any check that passes there is
    recorded nondiscriminating honestly).

Negative control vs the M176 binary: discriminating checks fail
because the constructors are absent; nondiscriminating pass.

## §5 Expected deviations

- **D1 — no stream variants** (`TextDecoderStream` /
  `TextEncoderStream` absent, Streams API Tier 2).
- **D2 — document decoding unchanged** (M147 hand-rolled table
  stays; two windows-1252 implementations coexist until a separate
  decision rewires one).
- Builder adjudicates any encoding_rs-vs-spec edge found (e.g.
  `x-user-defined`, `replacement` label set) in eval §6.

## §6 Follow-ups (not this milestone)

Streams API + stream variants; rewiring document charset decoding
onto encoding_rs; WPT encoding suite adoption.
