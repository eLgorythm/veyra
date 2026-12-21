# M83 Evaluation — FormData / Blob / URLSearchParams / AbortController / FileReader

## §1. What shipped

Tier 1 of the five fetch companions (`docs/M83_PLAN.md`), plus the
wiring: `fetch()` and `XMLHttpRequest.send()` accept the new body
types, XHR `responseType` gains `"blob"` / `"arraybuffer"`, and
`URL.searchParams` is live. No new dependencies (no `rand` /
`base64` / `uuid` — the multipart boundary is std-only and the
base64 encoder is hand-rolled); `Cargo.toml` / `Cargo.lock`
untouched, `cargo build --offline` passes.

### §0 decisions, in order

- **§0.1 `ArrayBuffer` — CONFIRMED PRESENT.** `typeof ArrayBuffer`
  is `"function"` in a Veyra page (unit `fetch_companions_present`
  + gate group 1). The audit note's "ArrayBuffer does not exist"
  was wrong: Boa ships it, and `indexed_db_bindings.rs` already
  used `JsArrayBuffer`. Consequence: the full §0.1-present scope
  shipped — `Blob.arrayBuffer()`, XHR `responseType:
  "arraybuffer"`, and `ArrayBuffer` / `ArrayBufferView` bodies
  for `fetch()` / XHR. Nothing moved to Tier 2 on this account.
- **§0.2 multipart boundary, std-only.** `----VeyraFormBoundary
  <counter>-<nanos>-<pid>` (`AtomicU64` counter +
  `SystemTime` nanos + `process::id`). Uniqueness is not
  CSPRNG-grade (documented in the plan); two boundaries in one
  process cannot collide (counter), and cross-process collision
  needs the same pid + the same nanosecond.
- **§0.3 `URL.searchParams` is LIVE.** Mutating the params
  updates `url.href`; setting `url.search` refreshes the params;
  the same object is returned on every access (gate group 3).
- **§0.4 `URL.createObjectURL` EXCLUDED.** Still absent
  (`typeof` is `"undefined"`, gate groups 1 + 10) — no fake.
  Needs a blob registry + the `blob:` scheme + fetch
  integration; a follow-up decision, not smuggled in here.
- **§0.5 FileReader after Blob, same milestone.** Shipped.
- **§0.6 base64 hand-rolled.** A ~20-line standard-alphabet
  encoder in `file_reader_bindings.rs` (verified by the
  `readAsDataURL` round-trip: `"AB"` → `data:text/plain;base64,
  QUI=`).

### Files

| File | Lines | What |
| --- | --- | --- |
| `crates/veyra-js/src/url_search_params.rs` | 710 | `URLSearchParams` ctor/proto/iterators + `URL.searchParams` accessor + 3 pure-Rust `parse_query` tests (follow-up) |
| `crates/veyra-js/src/blob_bindings.rs` | 360 | `Blob` ctor/proto + shared-bytes type + `make_array_buffer` + 1 pure-Rust `sanitize_blob_type` test (follow-up) |
| `crates/veyra-js/src/form_data.rs` | 604 | `FormData` ctor/proto/iterators + multipart encoder + 3 pure-Rust `encode_multipart` tests (follow-up) |
| `crates/veyra-js/src/shared_body.rs` | 153 | **Follow-up refactor:** `extract_request_body` + `apply_default_content_type` moved out of `bindings.rs`; 4 pure-Rust CT-helper tests |
| `crates/veyra-js/src/abort_bindings.rs` | 618 | `AbortController` / `AbortSignal` + `abort_error` + `signal_reason` |
| `crates/veyra-js/src/file_reader_bindings.rs` | 690 | `FileReader` ctor/proto + delivery jobs + base64 |
| `crates/veyra-js/src/bindings.rs` | 7552 | orchestration only after the follow-up: `install_globals` (locked install order + no-statics comment) + `fetch()` registration; the body dispatch moved to `shared_body.rs` |
| `crates/veyra-js/src/xhr_bindings.rs` | 1303 | `send()` body set, `responseType` blob/arraybuffer, `response` getter; calls `shared_body` after the follow-up |
| `crates/veyra-js/src/lib.rs` | wiring | 6 new `mod` declarations (`shared_body` added by the follow-up) |
| `crates/veyra-js/src/runtime.rs` | wiring | `EventState` gains `target_abort_signal_id` / `current_target_abort_signal_id` + FileReader equivalents |
| `crates/veyra-js/tests/fetch_companions.rs` | 560 | 15 unit tests |
| `crates/veyra-devtools/tests/client/cdp-fetch-companions.mjs` | 562 | Gate 1 (CDP), 86 assertions |
| `crates/veyra-bidi/tests/client/puppeteer-fetch-companions-bidi.mjs` | 562 | Gate 1 (BiDi), 86 assertions (assertion bodies diff-identical to the CDP gate) |

No absence tests for the five APIs existed in either place the
M81 lesson names (`crates/veyra-js/tests/*.rs`,
`crates/veyra-engine-api/tests/resources.rs`) — grepped clean
before and after the build, so nothing was deleted.

## §2. Design and deviations

- **One module per API family** (plan §1), each following the
  XHR/WS precedent: native data is plain Rust state
  (`Rc<RefCell<…>>`, empty `Trace` — no GC-managed pointer);
  listeners live in that state as `ListenerEntry`s with
  callbacks in `__veyra_refs` under `__cb_<ref>`; the object
  itself lives under `__abort_signal_<id>` / `__filereader_<id>`
  / `__params_<id>` so delivery jobs can find it; `on*`
  handlers are entries in the same listener map.
- **`dispatchEvent` dispatches the caller's event object**
  (the XHR pattern). Both `AbortSignal` and `FileReader` have a
  `dispatch_*_event_state` form (takes the caller's
  `EventState` + event object) and a plain `dispatch_*_event`
  wrapper that creates a fresh `Event` (used by `abort()` and
  the delivery jobs). The first draft dispatched a fresh event
  from `dispatchEvent` too — wrong, and fixed during the build.
- **The abort reason is a genuine `Error` with an own `name`
  of `AbortError`.** The first draft used the M81 convention
  (a `TypeError` whose message starts with `"AbortError: "`).
  That convention is for *thrown* errors, where gates read
  `` `${e.name}: ${e.message}` ``. A stored reason's `.name`
  is read as a property — the draft made
  `signal.reason.name` read `"TypeError"` (caught by the unit
  test). The fix constructs a real `Error` via the intrinsic
  `Error` constructor and sets an own `name` property. Spec
  says the default reason is an `AbortError` DOMException;
  Tier 1 has no `DOMException` yet, so a named `Error` is the
  honest approximation (noted, not hidden).
- **`get_from_refs` returns `Some(undefined)` for a missing
  key** — JS property access never throws. Two places tripped
  on this, both caught by Gate 1 (not by the unit tests):
  `FileReader.result` returned `undefined` instead of `null`
  before any read (the `.unwrap_or(null)` never fired), and
  `signal_reason`'s fallback was dead code for the same reason.
  Both now test `is_undefined()` explicitly. Other call sites
  were audited: XHR / the `URL.searchParams` accessor use
  `.and_then(|v| v.as_object())` (safe — `undefined` has no
  object); `AbortController`'s `get signal` falls back to
  `undefined`, which is its intended value; `get onabort`
  only reads a ref when a handler id is recorded (safe).
- **Iterator protos initially lacked `[Symbol.iterator]`.**
  `[...p.keys()]` / `[...fd.entries()]` threw `"value with
  type \`object\` is not iterable"` in the unit tests. The
  iterator prototype now returns `this` from
  `[Symbol.iterator]` (spec) in both modules.
- **`fetch()` with a signal takes the delivery-job path;
  without one it stays inline** (the M81 shape). The hook
  still runs inline in both cases; with a signal the outcome
  is captured and the resolve/reject is enqueued as ONE
  `GenericJob` that re-checks the signal before settling.
  Honest abort (plan §2.4): pre-start (already-aborted
  rejects immediately, hook never runs) and queued-delivery
  cancel only — no interrupting an in-flight request, because
  there is none in Veyra's synchronous fetch.
- **Bundled spec fix (not in the plan, stated here): XHR
  string bodies now get the default `Content-Type:
  text/plain;charset=UTF-8` when the caller did not set one.**
  M81 sent string bodies with no default content-type. The
  same default-CT rule now applies uniformly to `fetch()` and
  XHR for every body type.
- **`URLSearchParams`**: `+` → space, `%XX` decoded,
  malformed `%` kept literally; serialization emits `%XX`
  with uppercase hex and `+` for space; `sort()` by code
  unit; `size` is a getter; iteration snapshots the pairs
  (spec iterators observe live mutation — Tier 2).
- **`Blob`**: parts are strings / Blobs / `ArrayBuffer`s /
  `ArrayBufferView`s flattened, other types stringified;
  `type` lowercased + sanitized (only `token *(; token)*`,
  else `""`); `slice` clamps and never throws; `text()` is
  UTF-8 lossy; `stream()` is NOT installed (Tier 2).
- **`FormData`**: ctor errors are `TypeError` with the exact
  messages the gates assert — `"first argument is not a form
  element"` (non-form first argument), `"submitter is not an
  element"` (non-element submitter), `"submitter is not a
  submit button"` (element that is not a submit button).
  Multipart: `Content-Disposition: form-data; name="…"` +
  `filename` + blob `Content-Type` (or
  `application/octet-stream`); filename defaults to `"blob"`;
  non-ASCII names sent as-is (RFC 7578 is Tier 2).
- **`FileReader`**: read is synchronous in Rust but ALL
  events + the result are deferred through ONE `GenericJob`
  — the driver sees `readyState` 1 immediately after
  `readAsText()` and 2 + `result` after the next evaluate
  (gate group 9 asserts both). `progress` is NOT fired
  (Tier 1); non-UTF-8 encodings are read as UTF-8 without
  throwing; `abort()` while LOADING fires `abort` +
  `loadend`, no `load`.
- **Not shipped (not deviations, just out of Tier 1 scope):**
  `Response.blob()` / `Response.arrayBuffer()`,
  `AbortSignal.abort()` / `.timeout()` statics,
  `Blob.stream()`, `File` / `input[type=file]`.

### Follow-up refactor (El's direction, after the first battery)

- **Shared body path extracted.** `bindings.rs` had grown to
  7,576 lines, so `extract_request_body` + the default-
  `Content-Type` rule moved to a new module
  `crates/veyra-js/src/shared_body.rs` (153 lines). Both
  `fetch()` (`bindings.rs`) and XHR `send()`
  (`xhr_bindings.rs`) call it from there; the duplicated
  CT-defaulting block in both call sites is now one helper,
  `apply_default_content_type(headers, body, content_type,
  header_name)` — `fetch()` passes `"content-type"`, XHR
  passes `"Content-Type"`, so no wire byte changed.
  `BlobData` and `make_array_buffer` were already in
  `blob_bindings.rs`, not `bindings.rs` — they stayed put;
  only the body dispatch moved. `bindings.rs` (now 7,552
  lines) keeps orchestration only.
- **Install order locked.** `install_globals` now installs
  `blob_bindings` + `abort_bindings` FIRST, then
  `url_search_params`, `form_data`, `file_reader`, then
  `xhr`, `ws`, and `fetch` last — with a comment block
  stating the invariant. The installs only define
  constructors (type checks are per-object `downcast_ref`,
  not install-time), so this is ordering hygiene, not a bug
  fix.
- **No-statics rule verified and locked in.** There is NO
  `OnceLock` anywhere in `veyra-js` (grepped) and no
  prototype / constructor reference is stored anywhere — all
  type checks are per-object `downcast_ref`
  (`BlobData` / `FormDataData` / `AbortSignalState`), so no
  realm state can leak between per-tab runtimes (M41/M42
  isolation). The comment in `install_globals` forbids
  introducing a static / `OnceLock` holding JS values.
- **Pure-Rust atomic helpers, now tested without Boa.**
  `parse_query(&str)`, `sanitize_blob_type(&str)` and
  `encode_multipart(&[(String, FormDataEntry)])` take only
  std Rust types (no `BoaValue`, no `&mut Context`). Plain
  `#[test]` unit tests were added for all three (3 + 1 + 3
  tests) plus 4 for the CT helper in `shared_body.rs` — 11
  new tests total, all passing without starting a Boa
  runtime, proving they are directly testable via `cargo
  test` and reusable by Rust-side subsystems.

## §3. Gates

Two new gate scripts, local fixtures only (`/echo2` returns
JSON `{ ct, body }` of the request received). 86 assertions
each; the BiDi script's assertion bodies are diff-identical
to the CDP script's (verified by `diff` after the transform).

| Group | Assertions | What |
| --- | --- | --- |
| 1 | 10 | presence/shape + `ArrayBuffer` + `createObjectURL` absent |
| 2 | 16 | `URLSearchParams` parse/serialize/`+`/get/getAll/set/delete/sort/iteration/`size`/4 init forms |
| 3 | 5 | `URL.searchParams` live both directions |
| 4 | 9 | `Blob` parts/size/type/slice + `text()`/`arrayBuffer()` async |
| 5 | 13 | `FormData` methods/iteration + ctor errors + `FormData(form)` |
| 6 | 8 | `fetch()` urlencoded / multipart / Blob + caller CT wins |
| 7 | 7 | XHR bodies + `responseType` blob/arraybuffer |
| 8 | 10 | `AbortController` abort-once/reason/`throwIfAborted`/`onabort` + abort-before-fetch |
| 9 | 7 | `FileReader` ordering + `readAsDataURL` + `readAsArrayBuffer` |
| 10 | 1 | M71 payoff: five flip to `"function"`, `crypto` still absent |
| **Total** | **86** | per driver |

Unit tests: `crates/veyra-js/tests/fetch_companions.rs`, 15
tests (presence, params basics + live, blob basics + async,
formdata basics + ctor errors, abort basics + abstract ctor,
filereader ordering + data-url/buffer + abort, fetch aborted
signal, fetch body types, XHR body + response types).

## §4. Results

Own runs, `~/workspace/m83-logs/` (UTC timestamps in the
logs; WIB = UTC + 7). Two full batteries were run: the first
on the pre-refactor tree, the second on the final tree after
the follow-up refactor — the numbers must match, and they do
(+11 tests from the refactor's pure-Rust tests).

- Unit (`veyra-js --test fetch_companions`): **15/15** (run
  twice: before and after the `result`-getter /
  `signal_reason` fixes).
- Gate 1 CDP (`cdp-fetch-companions.mjs`): **86/86 + ALL OK**,
  exit 0 (third run; runs 1–2 found the two real bugs in §2:
  `result` `undefined`-vs-`null`, and the gate script's own
  missing `window.__r = null` reset in the FileReader block).
  Re-run on the final tree after the refactor: **86/86 +
  ALL OK**, exit 0 (`gate1-cdp-refactor.log`, 87 OK lines).
- Gate 1 BiDi (`puppeteer-fetch-companions-bidi.mjs`):
  **86/86 + ALL OK**, exit 0 (first run, after the CDP fixes).
  Re-run on the final tree after the refactor: **86/86 +
  ALL OK**, exit 0 (`gate1-bidi-refactor.log`, 87 OK lines).
- Builds (final tree): debug exit 0, release exit 0, zero
  warnings (`cargo check` also clean).
- Affected unit tests after the refactor: `veyra-js --lib`
  **136/136** (125 + 11 new pure-Rust tests),
  `fetch_companions` **15/15**, `xhr` **19/19**.

### Battery — pre-refactor (01:09:31–01:37:47 UTC)

The first battery run was killed by a VM restart mid-
`nodefault` (the runtime restart ~01:07 UTC); default and
realtext survived with 2 stale-test failures each, and the
whole battery was re-run from scratch after fixing the two
stale tests (see below). Pre-refactor battery, clean:

| Phase | Passed | Failed |
| --- | --- | --- |
| default | 1286 | 0 |
| real-text | 1306 | 0 |
| no-default | 1286 | 0 |
| stub | 45 | 0 |
| true-no-default | 70 | 47 (baseline) |
| M11 style + geometry | ✓✓ | — |
| fuzz | 2000/2000, 0 panics | slowest 20,982 µs |

Cross-check: 1286+1306+1286+45+70 = **3993/47** = M82's
3948/47 + 45 (15 new tests × 3 phases) — closes exactly.

### Battery — post-refactor, final tree (01:50:33–02:19:56 UTC)

| Phase | Passed | Failed |
| --- | --- | --- |
| default | 1297 | 0 |
| real-text | 1316 | 1 (known flake, see below) |
| no-default | 1297 | 0 |
| stub | 45 | 0 |
| true-no-default | 70 | 47 (baseline, unchanged) |
| M11 style + geometry | ✓✓ | — |
| fuzz | 2000/2000, 0 panics | slowest 16,119 µs |

Cross-check: 1297+1316+1297+45+70 = **4025/48** =
pre-refactor 3993/47 + 33 (11 new tests × 3 phases) − 1
flake — closes exactly. Every phase matches the
pre-refactor battery plus the 11 refactor tests; the
refactor is behavior-preserving.

### Stale tests (M81 lesson, third instance)

The M83 behavior change (non-string bodies accepted,
`responseType: "arraybuffer"` allowed, new fetch rejection
message) broke stale assertions in THREE places, not just
the two the M81 lesson names:

1. `runtime::tests::fetch_post_non_string_body_rejects`
   (`runtime.rs`): expected the old message `"TypeError:
   fetch() only supports a string body"`; updated to
   `"TypeError:fetch() body has an unsupported type"` (a plain
   object still rejects — only the message changed).
2. `xhr_throws` (`tests/xhr.rs`): `responseType =
   'arraybuffer'` no longer throws; the test now uses
   `'json'` (still unsupported).
3. Gate scripts `cdp-xhr.mjs` / `puppeteer-xhr-bidi.mjs`
   (same `responseType 'arraybuffer'` assertion → `'json'`)
   and `puppeteer-network-post-bidi.mjs` step 4 (old fetch
   message → new message). All three re-ran green after the
   fix (`fix-gate-*.log`).

The first battery's default/realtext phases recorded the 2
unit-test failures (1284/2 and 1304/2 as-run); the tests
were fixed and the battery re-run from scratch — the
numbers above are the clean re-runs.

### Regressions / raw / Gate 3 (final tree)

- Regressions: **77/81 in-run** (`REGRESSIONS: pass=77
  fail=4`). The 4 failures are the 3 stale gate scripts
  above (all re-ran green after the fix) + the known
  Wikipedia environmental flake (below). Suite is 81
  scripts (79 + the 2 new fetch-companions gates).
- `playwright-wikipedia.mjs`: `page.goto: Timeout 10000ms
  exceeded` twice in a row (regression run + isolated
  re-run) — live Wikipedia + DEBUG binary + 10 s timeout
  under VM load. M82 proof procedure applied: temp copy
  with release binary + 30 s timeout passed in **4,735 ms**
  (`{"ok":true,"title":"Internet - Wikipedia",
  "bodyChars":146693}`); the proof copy was deleted.
  Environmental, not a regression.
- Probe drivers: CDP + BiDi modern probes **11/11
  `firstFailure: null`** each (the five M83 APIs now flip
  to `"function"` in the M71 checklist; `crypto` still
  absent).
- Raw: **9/9** (`RAW: pass=9 fail=0`).
- Gate 3: **23/23** (`GATE3: pass=23 fail=0`).
- Fuzz: **2000/2000**, 0 panics (both batteries).

### One known flake in the post-refactor battery

`text::real::resolve_microbench::microbenchmark_split_sane`
(`veyra-layout`, realtext phase): a load-sensitive
timing-attribution assertion (`components + probe pairs
5831.7ns < half of full resolve 13494.0ns`). Isolated
re-run after the battery: **4/4 passed**
(`flake-rerun.log`). Known flake (listed in the project
notes), not a refactor regression.

## §5. Findings and follow-ups

- **The `get_from_refs` trap is codebase-wide, not just
  M83.** Any call site that uses `.unwrap_or(...)` on
  `get_from_refs` to mean "missing" is wrong — it gets
  `Some(undefined)` instead. Audited safe today: XHR (uses
  `.and_then(as_object)`), `URL.searchParams` (same),
  `get signal` (fallback *is* `undefined`), `get onabort`
  (guarded by a recorded handler id). Worth a grep before
  the next module that stores values in refs.
- **`Blob` without `URL.createObjectURL` is half a story.**
  Pages can build blobs and read them, but cannot hand a
  blob URL to `<img>` / `fetch()` / navigation. That is the
  §0.4 follow-up decision (blob registry + `blob:` scheme),
  still open.
- **`Response.blob()` / `Response.arrayBuffer()` are the
  obvious Tier 1.5** — the response bytes already exist in
  the fetch binding; the two methods are small. Not claimed
  here.
- **No `DOMException` yet.** `AbortError` is a named
  `Error`; `signal.reason instanceof DOMException` would be
  `false`. If M84+ needs `DOMException` (e.g. for
  `crypto.subtle` errors), it should be built once and the
  abort reason re-pointed at it.
- **FormData iterator snapshots** (spec iterators observe
  live mutation) and **URLSearchParams iterator liveness**
  are Tier 2, stated in the plan, unchanged.
- **M71 probe scripts will now report the five as present.**
  The probe drivers are in the regression glob; the parent
  decides the exclusion (per the queue note).
- **`BOUNDARY_COUNTER: AtomicU64` is the one process-wide
  static in `veyra-js`** (`form_data.rs:145`) — just a `u64`
  counter (no JS content, cannot leak realm state). Left as
  is; the no-statics rule in `install_globals` names it so a
  future reader does not "fix" it by accident.

## §6. Next

M84 (`crypto`: `getRandomValues` + `randomUUID` Tier 1,
`subtle.digest` Tier 2 — see `~/workspace/m84-audit-note.md`).
The M71 checklist now reads: present `fetch`,
`MutationObserver`, `localStorage`/`sessionStorage`/
`indexedDB`, `XMLHttpRequest`, `WebSocket`, `FormData`,
`URLSearchParams`, `Blob`, `FileReader`, `AbortController`;
still absent `crypto`/`crypto.subtle`, `ResizeObserver`,
`matchMedia`; still undefined `window.scrollTo`,
`scrollIntoView`, `serviceWorker`, `attachShadow`,
`div.animate`; still throwing canvas 2d / SVG
`createElementNS`; still no global `CSS`.

## §7. Parent verification (independent, final tree)

All numbers below are the parent's own runs on the final tree
(`~/workspace/m83-logs-v/`, UTC in the logs; WIB = UTC + 7).
Nothing here is copied from the builder's §4 — the parent
re-ran every suite from scratch.

- Builds (final tree): debug exit 0, release exit 0.
- Unit: `fetch_companions` **15/15**, `veyra-js --lib`
  **136/136**, `xhr` **19/19**.
- Gate 1: CDP **86/86 + ALL OK**, BiDi **86/86 + ALL OK**,
  both exit 0.
- Battery (ALL DONE 02:58 UTC 14 Nov):

| Phase | Passed | Failed |
| --- | --- | --- |
| default | 1297 | 0 |
| real-text | 1317 | 0 |
| no-default | 1297 | 0 |
| stub | 45 | 0 |
| true-no-default | 70 | 47 (baseline, identical to M82) |
| M11 style + geometry | ✓✓ | — |
| fuzz | 2000/2000, 0 panics | slowest 20,640 µs |

Cross-check: 1297+1317+1297+45+70 = **4026/47** = M82's
3948/47 + 78 (26 new tests × 3 phases: 15 unit + 11
pure-Rust) — closes exactly. The known
`microbenchmark_split_sane` flake that cost the builder's
post-refactor battery one realtext failure did NOT fire in
the parent run (realtext 1317/0 vs the builder's 1316/1).
True-no-default 70/47 is identical to M82 (same 5 targets
failing with "JavaScript is disabled in this build") —
stub-build behavior, not a regression.

- Regressions: **80/81** (`REGRESSIONS: pass=80 fail=1`,
  23:54 UTC 14 Nov). The parent re-ran after the builder's
  three stale-script fixes, so the builder's in-run 77/81
  (3 stale assertions + Wikipedia) is superseded here: the
  only failure left is `playwright-wikipedia.mjs`, the known
  10 s timeout flake. The builder's §4 proof (release
  binary + 30 s timeout → 4,735 ms) is accepted;
  environmental, not a regression.
- Probes: CDP + BiDi modern probes **11/11
  `firstFailure: null`** each (verified from the parent
  probe logs, all 11 sites per driver). The five M83 APIs
  flip to `"function"` in the M71 checklist; `crypto`
  still absent.
- Raw: **9/9** (`RAW: pass=9 fail=0`, 00:42 UTC 15 Nov).
- Gate 3: **23/23** (`GATE3: pass=23 fail=0`, exit 0;
  23 PASS lines in `gate3-run.log`, run 16:40–16:43 WIB
  15 Nov by the main agent — see process notes).

### Process notes

- Parent verification was interrupted by VM restarts #7–#11
  (16:02 and 18:39 WIB 14 Nov; 06:22, 06:55 and 15:20 WIB
  15 Nov). The battery survived (done 09:58 WIB 14 Nov).
  The first parent regression run stopped at 65/81 (last
  log 19:11 WIB 14 Nov) and was re-run from scratch —
  rule: nothing counts from a partial run — finishing
  80/81 at 06:54 WIB 15 Nov. Restart #10 (06:55) killed
  the session one minute later, before raw/Gate 3. Raw was
  run after the 07:38 correction and finished 9/9 at
  07:42; Gate 3 never started after that (no log activity
  after 07:42 WIB 15 Nov), so the main agent ran it
  16:40–16:43 WIB 15 Nov. No log from any milestone was
  overwritten — the M78/M80 driver-copy lesson held (all
  four drivers `L= m83-logs-v`, verified before the first
  run).
- Two status messages to El were overtaken by events and
  corrected on the record in the side chat: the 06:41 WIB
  "regression died at 65/81" message (the re-run finished
  80/81 fifteen minutes later; corrected 07:40), and the
  07:40 "raw still pending" message (raw finished 9/9 two
  minutes later; corrected 16:39).

### Verdict

**M83 DONE.** Every parent suite is green on the final
tree: unit 15/15 + 136/136 + 19/19, Gate 1 86/86 + 86/86,
battery 1297/1317/1297/0, regressions 80/81 (only the
known Wikipedia flake), raw 9/9, Gate 3 23/23, fuzz
2000/2000, M11 ✓✓. No open verification item.
