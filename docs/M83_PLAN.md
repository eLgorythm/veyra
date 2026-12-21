# M83 — `FormData` / `Blob` / `URLSearchParams` / `AbortController` / `FileReader` (Tier 1)

M71 probe gap #5 (the last of the ranked top-10 that is a pure
API gap): five fetch-companion APIs, all currently `ReferenceError`
on both drivers. The payoff is not the five globals themselves —
it is what they unlock downstream: `fetch` / XHR bodies that are
not strings (M81 Tier 1 throws `TypeError` for all of them),
`new URL(...).searchParams`, `responseType: "blob"` (M81 Tier 2),
and abortable `fetch`.

## §0 — Decisions the builder resolves FIRST (before writing bindings)

These are checks, not assumptions. Report the outcome of each
in the eval §1; if a check overturns a decision below, say so
and re-scope — do not silently build the other thing.

1. **`typeof ArrayBuffer` in a Veyra page.** The M83 audit note
   (2026-11-13) says "ArrayBuffer does NOT exist". That is
   probably WRONG: Boa 0.22 ships `ArrayBuffer` as a standard
   builtin, and `crates/veyra-js/src/indexed_db_bindings.rs:54,196`
   already uses `JsArrayBuffer::from_object`. Verify empirically
   first (a one-line gate or a unit test asserting
   `typeof ArrayBuffer === "function"` plus
   `new Uint8Array([1,2]).buffer instanceof ArrayBuffer`).
   If present (expected): `Blob.arrayBuffer()` returns a real
   `ArrayBuffer`, XHR `responseType: "arraybuffer"` returns one,
   and `fetch`/XHR accept `ArrayBuffer` (and `ArrayBufferView`)
   bodies — all in Tier 1. If absent: `Blob` ships `text()` only,
   `arrayBuffer()` + `responseType: "arraybuffer"` + ArrayBuffer
   bodies move to Tier 2, and the eval says so.
2. **Multipart boundary randomness without a `rand` dep.**
   There is NO `rand` / `getrandom` / `uuid` in `Cargo.lock`
   (M84 audit) — do NOT add a dependency for this. A multipart
   boundary needs uniqueness, not cryptographic randomness:
   build it from a process-wide atomic counter + `Instant` /
   system-time nanos + pid (all std-only), e.g.
   `----VeyraFormBoundary<counter>-<nanos>`. Document the
   construction in the code; never claim it is a CSPRNG output.
3. **`URL.searchParams` is LIVE, not a snapshot.** The spec
   binds the params object to the URL: mutating it updates
   `url.href` (and vice versa). Implement it live (the
   `URLSearchParams` holds a shared `Rc` to the URL's query
   string, or the URL holds the params and re-serializes on
   access — pick the shape that fits `UrlData` in
   `bindings.rs:3708-3815`). A snapshot is a documented
   deviation ONLY if live proves unworkable; the gate asserts
   live behaviour (`params.set(...)` then `url.href` changed).
4. **`URL.createObjectURL` / `revokeObjectURL` are EXCLUDED
   from M83 (plan decision, with reason).** Object URLs need
   a blob registry + a `blob:` URL scheme + `fetch` integration
   for `blob:` URLs — that is its own milestone-sized chunk,
   not a drive-by inside a five-API milestone. `createObjectURL`
   stays `ReferenceError` (honest absence); record it as a
   follow-up. Do NOT ship a `createObjectURL` that returns a
   string no fetch can resolve — that would be a fake.
5. **FileReader comes after Blob, in the same milestone.**
   Its only input is a constructed `Blob` (there is no `File`
   yet — `input[type=file]` is M66 Tier 2, still open), so
   build Blob first, FileReader second, in that order.
6. **Base64 is hand-rolled, no new dep.** `base64` is NOT in
   `Cargo.lock`. `FileReader.readAsDataURL` needs it — write a
   ~20-line standard-alphabet encoder in the Blob/FileReader
   module. Do NOT add a `base64` dependency for this.

## §1 — Design

### 1.1 Modules and install points

One new module per API family, following the M81/M82 precedent
(`xhr_bindings.rs`, `ws_bindings.rs` — one file per API, install
fn per API, called from `install_globals`):

* `crates/veyra-js/src/url_search_params.rs` —
  `install_url_search_params` (+ the `URL.searchParams`
  accessor, which lives in `bindings.rs` next to
  `build_url_proto` at :3708).
* `crates/veyra-js/src/blob_bindings.rs` — `install_blob`
  (Blob + the shared blob-bytes type FileReader reads).
* `crates/veyra-js/src/form_data.rs` — `install_form_data`
  (FormData + the multipart encoder, reused by fetch/XHR).
* `crates/veyra-js/src/abort_bindings.rs` —
  `install_abort_controller` (AbortController + AbortSignal).
* `crates/veyra-js/src/file_reader_bindings.rs` —
  `install_file_reader`.

All five installs are called from `install_globals`
(`bindings.rs:6417`), next to the XHR install at :6753 and
the WS install at :6757. No engine change beyond that:
everything is per-instance Rust data + the existing
`GenericJob` / `drain_jobs` delivery vehicle (M81 shape).

### 1.2 Shared machinery (reuse, do not reinvent)

* **EventTarget:** `AbortSignal` and `FileReader` are real
  `EventTarget`s — reuse M81's machinery exactly (listener map,
  `on*` handlers as entries in the same map, `wrap_event`,
  snapshot-before-invoke dispatch, throwing listener recorded
  without stopping the rest). `EventState` gains
  `target_abort_signal_id` / `current_target_abort_signal_id`
  and the FileReader equivalents in the same shape as M81's
  `target_xhr_id` fields; objects live under `__abort_<id>` /
  `__filereader_<id>` in `__veyra_refs`.
* **Promises:** `Blob.text()` / `Blob.arrayBuffer()` return
  real promises via the existing helpers
  (`promise_resolve` / `promise_reject`, `bindings.rs:3995-4000`).
  The read itself is synchronous Rust (bytes already in memory);
  the promise resolves on `drain_jobs` through ONE `GenericJob`
  per call — the same deferred-delivery shape as M81's XHR
  (never resolve synchronously inside the native call).
* **Errors:** the M81 convention — `InvalidStateError` /
  `InvalidAccessError` / `AbortError` surface as `TypeError`s
  whose message carries the name (there is no `DOMException`
  constructor in Veyra); `SyntaxError` / `TypeError` are real
  Boa errors. Gates assert `${e.name}: ${e.message}` (the M82
  lesson: `e.message` alone is only valid for the
  name-in-message convention).
* **Form field enumeration:** `FormData(form)` reuses
  `form_controls` (`form.rs:115`) and `collect_form_data`
  (`form.rs:341`) — the same enumeration M66 submission uses.
  Do not write a second field walker.

### 1.3 Data shapes

* `BlobData { bytes: Vec<u8>, type_: String }` per instance
  (`Rc` shared so FileReader / fetch / XHR read the same bytes
  without copying). `type` is lowercased and sanitized per spec
  (strip non-ASCII / controls; the gate asserts the lowercase).
* `FormData` entries: ordered `Vec<(String, FormDataEntry)>`,
  `FormDataEntry = Text(String) | Blob(Rc<BlobData>, Option<String> filename)`.
  Duplicate names are kept (spec: `get` returns the first,
  `getAll` returns all).
* `URLSearchParams` holds an ordered `Vec<(String, String)>`
  plus, for the live `URL.searchParams` binding, a shared
  handle to the owning URL's query (see §0.3).
* `AbortSignalData { aborted: bool, reason: Option<BoaValue> }`
  per signal; `abort()` sets it once (later calls are no-ops)
  and dispatches `abort` to the signal's listeners.

## §2 — Scope (Tier 1)

### 2.1 `URLSearchParams`

* Ctor: no-arg (empty), string (leading `?` stripped; parse
  `application/x-www-form-urlencoded`, `+` → space, `%XX`
  decoded, malformed `%` kept literally — spec), sequence of
  pairs, record object, another `URLSearchParams` (copy).
* Methods: `append` / `delete` (all values with that name) /
  `get` / `getAll` / `has` / `set` / `sort` / `keys` /
  `values` / `entries` / `forEach` + iteration protocol
  (`for...of`, spread). `size` accessor.
* `toString()`: `application/x-www-form-urlencoded`
  serialization (space → `+`, `%XX` uppercase hex).
* `URL.searchParams`: live binding (§0.3). `new URL(...)`
  already exists (`bindings.rs:3791`); the `searchParams`
  accessor is new.

### 2.2 `Blob`

* Ctor: `new Blob(parts?, options?)` — parts are strings,
  `Blob`s, `ArrayBuffer`s, `ArrayBufferView`s (all flattened to
  bytes; a part of any other type stringifies — spec). `options`
  only reads `type` (anything else ignored, documented).
* Accessors: `size`, `type`.
* Methods: `slice(start?, end?, contentType?)` (clamped, never
  throws on out-of-range — spec), `text()` → `Promise<string>`
  (UTF-8 lossy, spec), `arrayBuffer()` → `Promise<ArrayBuffer>`
  (ONLY if §0.1 verifies ArrayBuffer exists; else Tier 2).
* `stream()` is NOT in Tier 1 (no ReadableStream in Veyra) —
  documented, `ReferenceError`-free absence: the property is
  simply not installed.

### 2.3 `FormData`

* Ctor: `new FormData()` (empty) or `new FormData(form,
  submitter?)` — enumerates the form's controls via §1.2
  (only submittable, non-disabled, named controls; checkboxes /
  radios only when checked; `<select multiple>` yields one
  entry per selected option; file inputs yield nothing in
  Tier 1 — no `File` exists yet — documented). Per the XHR
  research note (`research-2026-11-13-xhr-puppeteer-25.17.md`
  §4): `submitter` that is not a submit button → `TypeError`;
  `form` that is not a form → `TypeError`.
* Methods: `append` / `delete` / `get` / `getAll` / `has` /
  `set` + `keys` / `values` / `entries` / `forEach` +
  iteration protocol. Values: string, or `Blob` (with optional
  `filename` third arg; default filename `"blob"` per spec).
* Multipart encoding (`to_multipart` in the module, used by
  fetch/XHR): boundary per §0.2; per part
  `Content-Disposition: form-data; name="..."` (+
  `; filename="..."` for blobs) and `Content-Type` for blob
  parts (the blob's type, or `application/octet-stream` when
  empty — spec). Non-ASCII names are sent as-is (documented;
  RFC 7578 encoding is Tier 2).

### 2.4 `AbortController` / `AbortSignal`

* `new AbortController()` → `.signal` (an `AbortSignal`,
  same object on every access — cached per controller, not
  rebuilt). `abort(reason?)`: sets `signal.aborted = true`,
  stores `reason` (default: an `AbortError` per the M81
  convention), dispatches `abort` once; later `abort()` calls
  are no-ops.
* `AbortSignal`: `aborted` accessor, `reason` accessor,
  `throwIfAborted()` (throws the stored reason, or an
  `AbortError` when not aborted it returns normally — spec:
  throws only when aborted), `addEventListener('abort')` +
  `onabort`. `AbortSignal.abort()` static (creates an already-
  aborted signal) and `AbortSignal.timeout(ms)` static are
  Tier 2 (timeout needs a timer — out of scope).
* **Honest abort semantics (state in the eval, do not fake):**
  the engine is synchronous and the fetch hook runs inline, so
  a signal can only abort BEFORE the hook runs (checked at
  `fetch()` start — already-aborted → reject immediately) or
  cancel the queued delivery (the delivery job checks the
  signal before resolving and rejects with `AbortError`
  instead). There is no interrupting an in-flight request,
  because there is no in-flight request in Veyra's synchronous
  fetch — same shape as M81's abort semantics.

### 2.5 `FileReader`

* Ctor + `readyState` (0 EMPTY / 1 LOADING / 2 DONE) +
  `result` (null until done) + `error` (null unless failed).
* Methods: `readAsText(blob, encoding?)` (UTF-8 default;
  `encoding` label honored for `utf-8` only in Tier 1 — any
  other label is a documented deviation: read as UTF-8, do not
  throw), `readAsArrayBuffer(blob)` (ONLY if §0.1 verifies
  ArrayBuffer; else Tier 2), `readAsDataURL(blob)` (base64
  hand-rolled per §0.6; `data:<type>;base64,<payload>`),
  `abort()` (only meaningful while LOADING — with synchronous
  reads this is a near-no-op that still fires `abort` +
  `loadend` when a read is in flight; document the shape).
* Events (real `EventTarget`, §1.2): `loadstart` → `load` →
  `loadend` on success; `loadstart` → `error` → `loadend` on
  failure; `progress` is NOT fired in Tier 1 (the read is one
  step — document it, do not fake progress events). `on*`
  handlers for all of them.
* Delivery: the read runs synchronously in Rust, but ALL
  events + `result` assignment are deferred through ONE
  `GenericJob` on `drain_jobs` (M81 shape) — a driver
  evaluating immediately after `readAsText()` sees
  `readyState` 1, and after the next evaluate sees 2 with
  `result` set. The gate asserts this ordering.

### 2.6 What Tier 1 does NOT include (documented)

* `URL.createObjectURL` / `revokeObjectURL` (§0.4 — follow-up).
* `Blob.stream()` (no ReadableStream).
* `AbortSignal.abort()` / `.timeout()` statics (Tier 2).
* `File` constructor / file inputs (M66 Tier 2).
* `fetch` / XHR `ArrayBufferView` bodies beyond `ArrayBuffer`
  itself — include views only if they come free with the
  ArrayBuffer check (§0.1); otherwise Tier 2.
* RFC 7578 non-ASCII filename encoding, `FormData` event on
  form submission (M66 Tier 2).

## §3 — Wiring (the payoff)

### 3.1 `fetch()` bodies (`bindings.rs:4040-4090`)

`fetch_binding` currently rejects any non-string body
(`bindings.rs:4063-4066` comment + `reject_type_error`). Extend
it, in this order:

* `string` → as today.
* `URLSearchParams` → `toString()` bytes; set
  `Content-Type: application/x-www-form-urlencoded` when the
  caller did not supply one.
* `FormData` → multipart bytes (§2.3); set
  `Content-Type: multipart/form-data; boundary=...` when the
  caller did not supply one (a caller-supplied Content-Type
  wins — spec).
* `Blob` → its bytes; set `Content-Type` to the blob's type
  when non-empty and the caller did not supply one.
* `ArrayBuffer` / `ArrayBufferView` → bytes (only if §0.1
  verifies ArrayBuffer; else keep rejecting with `TypeError`).
* Anything else → keep the current `TypeError` (never
  stringify to `"[object Object]"`).

Also read `init.signal`: if present and already aborted,
reject immediately (AbortError, M81 convention); if the
signal aborts before the delivery job runs, the job rejects
instead of resolving (§2.4). Update the `bindings.rs:4063`
comment — it is stale the moment this lands.

### 3.2 XHR `send()` + `responseType` (`xhr_bindings.rs`)

* `send()` accepts the same body types as §3.1 (string /
  FormData / URLSearchParams / Blob / ArrayBuffer). Non-body
  types still throw `TypeError` (the M81 rule, unchanged).
* `responseType: "blob"` (M81 Tier 2, unlocked here):
  `response` is a `Blob` of the response bytes with the
  response `Content-Type` as its type.
* `responseType: "arraybuffer"` (only if §0.1 verifies
  ArrayBuffer): `response` is an `ArrayBuffer` of the bytes.
* `responseType: "json"` and `"document"` stay Tier 2 (M81
  eval §6 — json needs a parser decision, document needs HTML
  parsing with scripting off).

### 3.3 `URL.searchParams`

Getter on the URL prototype returning the live params object
(§0.3, §2.1). Setting `url.search = "..."` must stay
consistent with the params object afterwards (both read the
same query string — the gate asserts one round-trip).

## §4 — Gates

Two new scripts, local fixtures only (same pattern as M80/M81):

* `crates/veyra-devtools/tests/client/cdp-fetch-companions.mjs`
  (CDP/Playwright driver).
* `crates/veyra-bidi/tests/client/puppeteer-fetch-companions-bidi.mjs`
  (BiDi/Puppeteer driver).

Both run against a local echo fixture — extend the XHR fixture
server if it already exists in the client dir, else write one
next to the gates (the M81 fixture served `/ok` `/echo`
`/headers` `/404` `/slow`; M83 needs an endpoint that echoes
the received body + `Content-Type` back as JSON so the gate
can assert multipart/urlencoded bodies arrived intact, plus a
`/slow` endpoint for the abort-after-start case). Assertion
groups (each on BOTH drivers):

1. Presence/shape: `typeof FormData / Blob / URLSearchParams /
   AbortController / FileReader === "function"`; `typeof
   ArrayBuffer` recorded (§0.1 outcome).
2. URLSearchParams: parse/serialize round-trip, `+` handling,
   `get`/`getAll`/`set`/`delete`/`sort`, iteration, `size`.
3. URL.searchParams live: `set` → `href` changes; `search =`
   → params change.
4. Blob: parts flattening, `size`/`type` (lowercased), `slice`,
   `text()` promise, `arrayBuffer()` promise (if §0.1).
5. FormData: append/set/get/getAll/has/delete, iteration,
   `FormData(form)` from a real `<form>` in the page, duplicate
   names.
6. fetch bodies: FormData → multipart arrives intact
   (boundary + parts + filenames asserted from the echo);
   URLSearchParams → urlencoded arrives; Blob → bytes + type
   arrive; caller-supplied Content-Type wins over the default.
7. XHR bodies: same three body types over XHR; `responseType:
   "blob"` → `response instanceof Blob` with right size/type;
   `responseType: "arraybuffer"` (if §0.1).
8. AbortController: `abort()` before `fetch()` → rejects with
   AbortError; `signal.aborted` / `reason` / `throwIfAborted`;
   `onabort` fires; abort-after-start cancels the queued
   delivery (the `/slow` case — assert the rejection, not a
   mid-flight interruption, per §2.4 honesty).
9. FileReader: `readAsText` (result + readyState 1-then-2
   ordering), `readAsDataURL` (prefix + base64 round-trip),
   `readAsArrayBuffer` (if §0.1), `onload`/`onloadend` order,
   empty blob edge case.
10. M71 probe payoff: the probe checklist flips all five to
    `"function"` (the probe scripts re-run verbatim as part of
    regressions; `crypto` stays absent — M84).

## §5 — Verification (parent)

Baselines are the M82 PARENT numbers (2026-11-13/14) — do NOT
copy M80/M81 numbers:

* Battery: default **1271**, real-text **1291**, no-default
  **1271**, stub **45**, true-no-default **70/47**, M11 ✓✓,
  fuzz **2000/2000** (slowest 12,217 µs).
* Regressions baseline **79** → **81** (the two new gate
  scripts join the glob automatically — the runner has no
  exclusions; verify the count).
* Raw **9/9**, Gate 3 **23/23**.
* New unit tests: count them in the eval (§4.1) and check the
  battery delta arithmetic closes (M82 pattern: +13/phase =
  9 veyra-js + 4 veyra-net).
* **M81 lesson, mandatory:** an API's absence test lives in
  TWO places (`veyra-js` tests + `veyra-engine-api/tests/
  resources.rs`). The fresh audit found NO absence tests for
  these five APIs in either place — but the builder MUST grep
  both places again at build time and delete/update any it
  finds (a stale absence test is the one failure M81's builder
  missed and the parent had to fix).
* Battery driver rules (standing): copy ALL FOUR drivers from
  `~/workspace/m82-logs-v/` into `~/workspace/m83-logs-v/`,
  update the hardcoded `L=` in EVERY one FIRST, diff all four
  against M82's before the first run (M58/M80 lesson). Run
  suites SEQUENTIALLY; `cargo build --offline` (debug +
  release, binary not just libraries) before gates; gates run
  on an IDLE VM.

## §6 — Risks and non-goals

1. **ArrayBuffer (§0.1) is the fork in the road.** If Boa
   does not expose it, Blob shrinks to `text()`-only and two
   gate groups shrink with it — that is a live scoping outcome,
   not a failure. The builder reports the check result before
   writing Blob bindings.
2. **Live `searchParams` (§0.3).** If the shared-handle shape
   fights `UrlData`'s ownership, the fallback is a snapshot
   with a DOCUMENTED deviation — but the builder must try live
   first and show why it failed, not default to the easy shape.
3. **Synchronous-engine honesty (§2.4/§2.5).** Nothing in this
   milestone interrupts an in-flight request or streams a
   read. If a gate is written that implies otherwise, the gate
   is wrong, not the engine.
4. **No new dependencies.** If any step wants a crate (base64,
   rand, uuid), the answer is no — hand-roll (base64) or use
   std-only constructions (boundary). Check `Cargo.lock` before
   assuming a dep exists; `cargo build --offline` must pass.
5. **Non-goals:** `createObjectURL`, `Blob.stream()`,
   `AbortSignal` statics, `File`, `responseType: "json"` /
   `"document"`, RFC 7578 encoding, `FormData` submit event.

## §7 — Evaluation

`docs/FETCH_COMPANIONS_EVALUATION.md`, same shape as
`docs/WEBSOCKET_EVALUATION.md`: §1 what was built (§0 check
outcomes first), §2 design decisions, §3 spec compliance
table, §4 verification results (unit / Gate 1 / battery /
regressions / raw / Gate 3), §5 findings, §6 deviations and
open items, §7 parent verification and adjudication (parent
fills in).
