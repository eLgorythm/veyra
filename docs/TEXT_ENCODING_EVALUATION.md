# M177 — `TextEncoder` / `TextDecoder` — Evaluation

Chain item 21. Plan: `docs/M177_PLAN.md`.
Parent audit: 2026-12-08 ~18:10 WIB; spec basis Encoding Standard
§7.2–§7.6 read live 2026-12-08 (daily research note in the goal
hidden_files).
Builder logs: `~/workspace/m177-logs/`. Parent logs: `~/workspace/m177-logs-v/`.

## §1 Goal and scope

M177 closes chain item 21: `TextEncoder`/`TextDecoder` do not exist
in Veyra. IN: `encoding_rs` 0.8.44 dependency in `veyra-js` (full
WHATWG label table + legacy decoders + incremental decoder state);
hand-written bindings in window AND worker scope (`[Exposed=*]`);
TextEncoder UTF-8 only (`encode`, `encodeInto` with UTF-16
code-unit `read`, code-point-boundary stop, USVString lone
surrogates → U+FFFD); TextDecoder with label resolution
(unknown/`replacement` → `RangeError`), `fatal` → `TypeError` +
reset, BOM stripping unless `ignoreBOM`, `stream: true` state
across calls, BufferSource input shapes. Throws are plain JS
`RangeError`/`TypeError`, never DOMExceptions.

Deliberately OUT: `TextDecoderStream`/`TextEncoderStream` (Streams
API Tier 2); rewiring M147 document charset decoding onto
encoding_rs.

## §2 Audit basis (parent's read, 2026-12-08)

- Zero `TextEncoder`/`TextDecoder` symbols in any crate; matrix
  NOT_IMPLEMENTED. No `encoding_rs` in Cargo.lock; crates.io index
  + static endpoints reachable from the VM (verified by curl), so
  `cargo fetch` populates the registry cache the `--offline`
  drivers build from.
- `Uint8Array` exists via Boa (`JsUint8Array`, crypto_bindings) —
  `encode()` has its container; typed-array/DataView reading
  patterns exist in crypto/FileReader bindings.
- `veyra-net/src/decode.rs` (M147) hand-rolls windows-1252 for
  document decoding — a different surface; D2 keeps both.
- Spec (research note, live read): TextEncoder §7.4 UTF-8 only, no
  label/stream; TextDecoder §7.1–§7.2 label/fatal/BOM/stream rules;
  §4.2 label table; stream variants §7.5–§7.6 need Streams API.
- Worker scope pattern: M172 (`navigator`/`Headers` in workers),
  M175 (constructors in both scopes).

## §3 Builder results

Implemented per plan §1; builder logs `~/workspace/m177-logs/`.

- Dependency: `encoding_rs 0.8.44` added to `crates/veyra-js`
  behind the `js` feature (`dep:encoding_rs`); `cargo fetch`
  populated the registry cache, `Cargo.lock` updated (part of the
  milestone). All driver builds `--offline`.
- New module `crates/veyra-js/src/text_encoding_bindings.rs`
  (~26 KB), wired from `install_globals` (window) and
  `install_worker_globals` (worker). Pure core (`encode_usv`,
  `encode_into_usv`, `DecoderCore` over `encoding_rs::Decoder`)
  separated from the Boa bindings; 5 Rust unit tests in-module
  (exact UTF-8 bytes, encodeInto boundary, label resolution,
  legacy/BOM decode, fatal/stream/reset).
- TextEncoder: `encoding === "utf-8"`; `encode(input = "")`
  returns a fresh `Uint8Array`; USVString conversion walks
  `JsString::code_points()` — verified live through the Boa path
  that a lone surrogate (`"\uD800x"`) encodes as `EF BF BD 78`
  (U+FFFD), not assumed. `encodeInto` writes into an exact-kind
  `Uint8Array` only (clamped/other views → `TypeError`), `read`
  counted in UTF-16 code units, stops at code-point boundaries,
  tail bytes untouched; returns plain `{read, written}`.
- TextDecoder: label resolution via
  `Encoding::for_label_no_replacement` — unknown labels AND
  `replacement` both yield `None` → plain JS `RangeError` (never
  DOMException, gate-asserted). `fatal` decode failure → plain JS
  `TypeError`, replaced output discarded, decoder reset (next
  decode starts clean, gate-asserted). BOM: `ignoreBOM: false`
  uses `new_decoder_with_bom_removal`, `true` uses
  `new_decoder_without_bom_handling` (no BOM sniffing — label
  decides the encoding). `stream: true` keeps the incremental
  decoder across calls; flush and fatal error reset it.
  BufferSource inputs: ArrayBuffer, typed arrays and DataView
  with byteOffset/byteLength respected (existing
  `array_buffer_bytes`/`typed_array_bytes` helpers).
- Constructors require `new`; prototypes looked up from
  `__veyra_refs` at call time, never captured in a `make_native`
  closure (M169 rule). Getters brand-check via downcast.
- Matrix: existing NOT_IMPLEMENTED row updated in place in BOTH
  `docs/TEST_CAPABILITY_MATRIX.md` and
  `docs/TEST_CAPABILITY_STATE.json` → VERIFIED; 201 rows,
  VERIFIED 92.
- Binaries: debug
  `ee584b0093700fcd53ef95cf7bc113cce025247a14c1633faa6eab9f55711a70`,
  release
  `963a27d49f3f087e82a8399fc16eddfcb7831a46dc54deebd6f3dfcefcf58e89`;
  touch-forced rebuilds reproduced both shas exactly.

## §4 Gate results

Twin gate scripts per plan §4 (shared CHECKS body, loopback HTTP
fixture only, every evaluate total):
`puppeteer-text-encoding-bidi.mjs` (BiDi) and
`playwright-text-encoding.mjs` (CDP), 18 checks each.

- Split adjudicated honestly: **17 discriminating + 1
  nondiscriminating [18]** (fixture load + pre-existing
  `Uint8Array` sanity — passes on M176 too).
- M177 binary, both drivers:
  `{"ok":true,"passed":17,"total":18,"discriminating":17,"failed":[],"nondiscriminating":[18],"nondiscriminatingPassed":1}`
  (`gate-m177-bidi-verify.log`, `gate-m177-cdp-verify.log`).
- Negative control vs the M176 binary
  (`~/workspace/m177-logs/veyra-debug-m176`, copied from
  `~/workspace/m176-logs-v/`), both drivers: exit 1, `passed:0`,
  all 17 discriminating checks fail (constructors absent),
  `nondiscriminatingPassed:1`
  (`negctl-m177-bidi-verify.log`, `negctl-m177-cdp-verify.log`).
- Coverage: encoder bytes/empty/emoji/lone-surrogate, encodeInto
  full-fit and narrow-boundary with untouched tail, decoder
  defaults + round-trip, bogus + `replacement` RangeError (and
  not-DOMException), aliases (`utf8`, `latin1`, `iso-8859-1`,
  `sjis`, `" UTF-8 "`), windows-1252 WHATWG table, shift_jis,
  utf-16le BOM strip + utf-16be, UTF-8 BOM vs `ignoreBOM`, fatal
  TypeError + reset, non-fatal U+FFFD, `stream:true` split
  mid-sequence, ArrayBuffer/subarray/DataView shapes, worker
  round-trip.

## §5 Battery / regressions / probes

Full 11-phase builder driver (`run-verification.sh`, modeled on
M176; all sub-drivers copied, `L=` updated in every one, old
milestone number grepped line-by-line — remaining `176`
references are only the intentional gates-prev M176 block and
the negctl binary — and each driver diffed against its M176
original). Tally: `builder-verification-tally.txt`.

- Build: touch-forced debug+release, shas reproduced exactly.
- Gate + negctl: §4. Gates-prev: all green — M153 44/44,
  M163 13/13, M164 12+2 steps, M165 10/10, M166 14/14,
  M167 14/14, M168 17/17, M169 17/17, M170 28/28, M171 18/18,
  M172 18/18, M173 15/15+3/3, M174 15/15+1/1 both drivers,
  M175 20/20+1/1 both, M176 12/12+4/4 both, M128 7/7 both,
  M120 ×3, cors-fetch 32/32.
- Battery: default **1943/0**, realtext **1963/0**, nodefault
  **1943/0**, stub **83/0** (module is `js`-gated),
  true-nodefault **104/47** with the failed set byte-identical
  to `~/workspace/m160-logs-v/tnd-expected-failures.txt`
  (expected JS-off baseline, exit 101), fuzz **2000/2000**
  (slowest iteration 2138 µs), M11 hashes unchanged.
  Cross-check 1943+1963+1943+83+104 = **6036**. The +5 over
  M176 (1938/1958) is exactly the 5 new unit tests.
- Regressions **248/248** (246 + the two new gate scripts),
  raw **17/17**, Gate 3 **23/23**, jscompat **80/0/0 + 80/0/0
  + 6/6**, lib veyra-js **371/371** + workspace **1015/0**,
  matrix **201 rows / VERIFIED 92**, CDP **92 methods /
  16 domains**.
- Probes not re-run this milestone; M174 numbers stand
  (modern BiDi 34/36, CDP 33/36, old 2/3).
- Incidents (both recorded on Dashboard ACS live): (1) VM
  restart killed the driver mid-battery (realtext); resumed via
  phase markers, battery phase re-ran from its start — the
  standing resume-overwrite class, no evidence lost beyond the
  interrupted sub-phase logs. (2) Nodefault compile hit
  `Disk quota exceeded` (exit 101, zero tests) from
  `target/debug/deps` orphan bloat (303 GB logical); cleaned
  667 orphans keep-2-newest per target (df used 104G→53G),
  re-ran the sub-phase alone: 1943/0 exit 0. Failed log
  preserved as `battery-nodefault-diskquota.log`; dashboard
  error entry 114, resolved.

## §6 Deviations and adjudications

- D1 (planned): `TextDecoderStream`/`TextEncoderStream` absent —
  Streams API Tier 2, not faked.
- D2 (planned): M147 document charset decoding not rewired onto
  encoding_rs; `veyra-net/src/decode.rs` hand-rolled
  windows-1252 remains the document path. Two decoders coexist
  until a deliberate follow-up.
- Adjudications (spec-faithful, gate- or unit-pinned where
  noted): `replacement` label → `RangeError` via
  `for_label_no_replacement` (gate 7); `x-user-defined` resolves
  through encoding_rs like any WHATWG label; `encode(null)`
  encodes `"null"` (ToString), missing/`undefined` → empty;
  `decode(null)` / non-BufferSource → `TypeError`,
  missing/`undefined` input = empty/flush; options
  missing/`null`/`undefined` = defaults, non-object options →
  `TypeError`, present members ToBoolean; `encodeInto`
  destination must be exactly `Uint8Array` kind; constructor
  extra arguments ignored (WebIDL); calling without `new` →
  `TypeError`.
- Not gated, stated plainly: `Symbol.toStringTag` on the
  prototypes, SharedArrayBuffer decode input, detached-buffer
  behavior beyond the underlying view helpers' throws. No
  support claimed for these.
- One pre-existing `unused import: parent_node` warning seen in
  `cargo check`; not in the new module, not introduced by M177
  (not baseline-verified).

## §7 Parent verdict — PASS (2026-12-08)

Parent verification (`~/workspace/m177-logs-v/`, own driver run from
the main session, watchdog-guarded; two VM interruptions resumed
foreground-only) reproduces the builder numbers exactly:

- Binaries: touch-forced rebuilds reproduced debug
  `ee584b00…` and release `963a27d4…` exactly.
- Gate **17/17 discriminating + 1/1 nondiscriminating [18] = 18/18
  both drivers**; negctl vs the M176 binary **0/17 + 1/1 both
  drivers**. Gates-prev all green (M153 44/44 … M176 12/12 + 4/4
  both, M128 7/7 both, M120 ×3, cors-fetch 32/32).
- Battery **1943/0** default, **1963/0** realtext, **1943/0**
  nodefault, **83/0** stub, TND **104/47** with the failed set
  byte-identical to the canonical list (parent diffed), fuzz
  **2000/2000**, M11 hashes unchanged, cross-check **6036**
  (+5 = the new unit tests).
- Regressions **248/248**, raw **17/17**, Gate 3 **23/23**,
  jscompat **80/0/0 + 80/0/0 + 6/6**, lib veyra-js **371/371** +
  workspace **1015/0**, matrix **201 rows / 92 VERIFIED** (parent
  counted the JSON: VERIFIED 92, IMPLEMENTED 90, NOT_IMPLEMENTED
  14, PARTIAL 3, BLOCKED 2), CDP **92/16**. Probes not re-run
  (new API surface only; M174 numbers stand).

Code-read confirms the plan: `encoding_rs 0.8.44` behind the `js`
feature, pure core separated from bindings, label resolution via
`for_label_no_replacement` (unknown + `replacement` → plain
`RangeError`, never DOMException), `fatal` → plain `TypeError` +
reset, BOM removal vs no-handling decoders (no sniffing),
`stream: true` state, USVString lone surrogates → U+FFFD verified
live through Boa, prototypes looked up at call time (M169 rule),
window + worker install.

Adjudications:

- **D1** stream variants absent (Streams API Tier 2) — accepted,
  per plan.
- **D2** M147 document decoding not rewired — accepted; two
  windows-1252 implementations coexist until a separate decision.
- **N1** builder incidents recorded honestly: VM restart
  mid-battery (resumed via phase markers) and a nodefault compile
  `Disk quota exceeded` from `target/debug/deps` orphan bloat —
  667 orphans cleaned keep-2-newest (df used 104G → 53G),
  sub-phase re-run clean, failed log preserved. Parent battery
  ran clean after the cleanup.
- Not gated / not claimed: `Symbol.toStringTag`, SharedArrayBuffer
  input, detached-buffer specifics — follow-ups, not deviations
  from the plan.

Verdict: **PASS**. Chain item 21 closed; next choice is item 22
(WebSocket binary-frame delivery) vs `document.write` Tier 2.
