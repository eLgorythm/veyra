# XHR Upload Evaluation (M169 — chain item 13)

## §0. Scope

Chain item 13: real `XMLHttpRequestUpload` (`xhr.upload`,
same object every access, `instanceof`, add/remove/dispatchEvent
+ `on*` handlers); a `ProgressEvent` global (constructor +
read-only `loaded` / `total` / `lengthComputable`); the upload
event sequence in the delivery job (`loadstart` → `progress` →
`load` / `loadend`, error/abort variants); wire the
already-plumbed CORS `force_preflight` flag in the XHR
cross-origin arm (pass `upload_has_listeners` instead of
`false`).

Out of scope (§6): download `progress` events,
`initProgressEvent`, timeout enforcement, worker upload,
sync XHR.

## §1. Plan

`docs/M169_PLAN.md` (parent audit A1–A7, design D1–D8,
expected numbers §3, gate draft §4, verification §5).
Live XHR Standard text read by the builder 2026-12-06
(`raw.githubusercontent.com/whatwg/xhr/main/xhr.bs` +
`whatwg/fetch/main/fetch.bs`), cited in §2.

## §2. Live-spec findings (builder, 2026-12-06)

All from the live `.bs` text (parent re-reads in §7, the M168
pattern).

### §2.1 Preflight condition — ANY listener, not progress-only

XHR §3.5.6 `send()`: "If one or more event listeners are
registered on this's upload object, then set this's upload
listener to true"; the request's `use-CORS-preflight flag`:
"Set if this's upload listener is true." Note at §3.5
(L711–717): "Registering one or more event listeners on an
`XMLHttpRequestUpload` object will result in a CORS-preflight
request." So `force_preflight = upload_has_listeners`
(listeners + `on*` handlers, since DOM event-handler
attributes ARE registered listeners). Gate checks 13 (progress
+ load-only sub-cases) and 17 (`onprogress` property only)
pin this.

### §2.2 Null body / GET — no `loadstart`, but `progress`/`load`/`loadend` DO fire

`send()`: GET/HEAD → body set to null; "If req's body is
null, then set this's upload complete to true." Upload
`loadstart` fires only if "upload complete is false AND
upload listener is true" → **for a null body, NO upload
`loadstart`**. Fetch §4.7 "To transmit request's body": "If
body is null and fetchParams's process request end-of-body is
non-null, then queue a fetch task given process request
end-of-body" → **`processRequestEndOfBody` DOES run for a
null body**, and XHR's `processRequestEndOfBody` fires
`progress` → `load` → `loadend` at the upload object when the
upload listener is true. So GET / empty-body POST with a
listener pins **[progress, load, loadend], NO loadstart**,
each `loaded=0, total=0, lengthComputable=false`. Gate
checks 5 (`send()` half) and 6 pin this. (An empty non-null
body, `send('')`, is NOT null: `loadstart` DOES fire,
(0,0,false) — gate check 5, second half.)

### §2.3 `fire a progress event` — `lengthComputable` iff length ≠ 0

L3088–3098: `loaded` = transmitted; **if `length` is not 0**,
`lengthComputable`=true and `total`=`length` — otherwise both
stay default (false / 0). This is what makes (0,0) events
`lengthComputable === false` (checks 5, 6, 8).

### §2.4 Request error steps — no `progress` in the error path

L1819–1884: if `upload complete` is false → set it true; if
upload listener is true → fire `event` at upload object with
**0 and 0**, then `loadend` at upload with 0 and 0; then
`event` + `loadend` at xhr with 0 and 0. **No `progress` in
the error path.** `abort()` runs the request error steps with
`abort` (L1900–1928). Gate check 7 pins
`[loadstart, error, loadend]` at the upload object.

### §2.5 `ProgressEvent` / `XMLHttpRequestUpload` IDL

`upload` is `[SameObject] readonly attribute
XMLHttpRequestUpload`; `XMLHttpRequestUpload:
XMLHttpRequestEventTarget` (no constructor — `new` must throw
Illegal constructor); event-handler table
`onloadstart/onprogress/onabort/onerror/onload/ontimeout/onloadend`.

## §3. Verification evidence (builder)

(Filled by the parent from the builder's raw logs — the builder left
this section as TODO and the fix-round agent ended without a final
report; see §7.9.)

Builder driver `~/workspace/m169-logs/run-verification.sh`, 11 phases,
all done; tally `builder-verification-tally.txt`. Binaries (post-fix):
debug `1ec5ad601397f5262fa1d717492ae5c7ab579e2f0b7847e078eeba958f0eb0f9`,
release `4e3726ab17c40165a047d8377edf8344b5c50c17afb56de7dbc17894a34d51ed`
(saved in `~/workspace/m169-logs/`).

- **Gate** `puppeteer-xhr-upload-bidi.mjs`: **17/17**, both drivers
  (summary `{"ok":true,"passed":17,"failed":[]}`; 17 `[PASS]` lines
  in `gate-m169-verify.err`).
- **Negctl** (M168 binary): **1/17** — check 14 only (cross-origin
  GET without an upload listener → no preflight; a control touching
  no upload feature). The other 16 fail with ReferenceError /
  TypeError. Plan §3's original 0/17 expectation was the parent's
  error (see §7.1); the driver expectation was corrected to 1/17
  before the run.
- **Gates-prev**, all green: M153 44/44, M163 13/13, M164 raw 12 +
  Puppeteer 2, M165 10/10, M166 14/14, M167 14/14, M168 17/17.
- **Battery run 1** (pre-fix): default / realtext / nodefault exit
  101 with **2 failures** — `xhr_constructor_and_constants`
  (stale M81-era pin, `xhr.rs:143`) and
  `old_root_released_after_navigation` (`m47_phase4.rs:50`,
  deterministic, JS-realm heap object added by M169 retained the
  old root). TND unaffected (m47 passes there; 104/47).
- **Fix round** (§5.7/§5.8): pin updated; ProgressEvent
  constructor no longer captures the prototype in its
  `make_native` closure (new `wrap_progress_event_with_values`,
  refs lookup at call time). Verified in isolation: m47 green,
  xhr tests 20/20. Driver relaunched from scratch on the new
  binaries (phase-1 rebuild reproduced both shas exactly).
- **Battery run 2** (post-fix): default **1877/0**, realtext
  **1897/0**, nodefault **1877/0**, stub **75/0**, TND **104/47**
  (exit 101 expected), fuzz **2000/2000** (0 panics, slowest
  1022 µs #1710), m11-style / m11-geometry exit 0.
- **Regressions run 1**: 235/236 — `puppeteer-first-use-bidi.mjs`
  timing failure only (nav-cost delta 59.2 ms, unused-cost
  98.8 ms); **run 2: 236/236** (first-use passed in the full
  re-run). The timing failure was adjudicated environmental
  (see §7.5).
- **Raw 17/17, Gate 3 23/23, jscompat** 80/0/0 BiDi + 80/0/0 CDP
  + 6/6 both, **lib** veyra-js 334/334 + workspace 977/0,
  **matrix 194/84**, **CDP 92/16** + 17 events.

## §4. What shipped

- `crates/veyra-js/src/bindings.rs`:
  `EventState::target_upload_id` / `current_target_upload_id`
  (+ `new()` init), `target` / `currentTarget` getters resolve
  `__xhr_upload_<id>`; `build_progress_event_proto` (chains to
  `Event.prototype`, `loaded` / `total` / `lengthComputable`
  getters reading own props `__loaded` / `__total` /
  `__lengthComputable` — the `CustomEvent` `__detail` pattern);
  `build_progress_event_constructor` (`new ProgressEvent(type,
  init?)`, init defaults loaded 0 / total 0 /
  lengthComputable false); `progress_event_values` (the §2.3
  rule, one place); `wrap_progress_event` helper;
  `parse_event_init` made `pub(crate)`; installed in
  `install_globals` next to `CustomEvent` (proto stored as
  `__progress_event_proto`, global `ProgressEvent`).
- `crates/veyra-js/src/xhr_bindings.rs`:
  `XhrState` gains `upload_listeners`, `upload_on_handlers`,
  `upload_complete`, `upload_total`; `UploadData` sharing the
  XHR's `Rc<RefCell<XhrState>>`; `xhr.upload` getter
  lazy-creates the object, stores it in refs as
  `__xhr_upload_<id>`, same object every access; upload proto
  with add/remove/dispatchEvent + the seven `on*` handlers
  (mirroring the XHR methods exactly, including the
  dedup-by-`JsObject::equals` rule and the non-callable
  ignore rule); `dispatch_upload_event_state` /
  `dispatch_upload_progress_event` (target = upload object,
  snapshot + `once` removal + throwing-listener script-error
  rule); `upload_sequence_success` /
  `upload_sequence_error` in the delivery job, before the
  response transitions; abort arm fires upload `abort` +
  `loadend` (0,0) between xhr `readystatechange` and xhr
  `abort` / `loadend` while `!upload_complete`; `send()`
  sets `upload_complete = body.is_none()` and `upload_total`
  = body length, computes `upload_has_listeners` at `send()`
  time, and passes it to `maybe_preflight` (was `false`);
  global `XMLHttpRequestUpload` is an abstract constructor
  (`build_abstract_constructor` — `new` throws Illegal
  constructor); 8 unit tests in a new `mod tests`
  (js-gated by the module itself).
- Gate `crates/veyra-bidi/tests/client/puppeteer-xhr-upload-bidi.mjs`
  (17 checks, both drivers, every evaluate total).
- Matrix row: `XHR upload listeners + ProgressEvent (M169)`,
  VERIFIED, test `puppeteer-xhr-upload-bidi.mjs (17/17)`.

## §5. Deviations from the plan / spec approximations

### §5.1 Plan D3 error-sequence deviation (spec wins)

Plan D3 said the error outcome is `loadstart → progress →
error → loadend`. The live text fires only `error` +
`loadend` at the upload object in the request error steps
(§2.4 — `progress` comes only from chunk transmission,
which Veyra's blocking model has no equivalent of).
Implemented as `loadstart (0,N) → error (0,0) → loadend
(0,0)`, no `progress`; gate check 7 pins it.

### §5.2 Single `progress` event (coalescing)

Spec-literal would fire `progress` twice for a single-chunk
body (chunk callback + end-of-body callback); Veyra fires
one — matches plan D3 and gate check 3. A multi-chunk
streaming body (which Veyra does not have — the hook is
blocking) would be needed to observe more than one.

### §5.3 Delivery-job model (per plan A3/D3)

ALL upload events fire in the delivery job, before the
response transitions. Success non-null body: `loadstart
(0,N) → progress (N,N) → load (N,N) → loadend (N,N)`; null
body: `progress/load/loadend (0,0,false)`, no `loadstart`;
error (`Err` outcome): `loadstart (0,N) → error (0,0) →
loadend (0,0)` if `!upload_complete`, no upload events at
all if null body. Abort arm: if `!upload_complete`, fire
upload `abort (0,0) + loadend (0,0)` between xhr
`readystatechange` and xhr `abort/loadend`.

### §5.4 `loadstart`-before-abort is NOT fired

In the spec, `loadstart` fires inside `send()` itself, so an
`abort()` after `send()` observes it first. In Veyra's model
`loadstart` fires in the delivery job, which the abort
cancels via the generation bump — so an abort between
`send()` and the drain observes upload `[abort, loadend]`
with NO preceding `loadstart`. Architecture-driven
approximation; gate check 8 pins the Veyra sequence
explicitly. Fixing it would mean firing `loadstart`
synchronously inside `send()` (before the hook), which
changes the observable order for the success path too
(`loadstart` would then precede the hook's blocking wait) —
deferred, not attempted here.

### §5.5 `upload` events never `bubbles` / `cancelable`

Engine-fired upload `ProgressEvent`s are created with
`bubbles=false, cancelable=false` (the spec's fire-a-progress-event
steps pass the same). A user-constructed `ProgressEvent`
dispatched at the upload object keeps its own init flags.

### §5.6 `get_from_refs` returns `Some(undefined)` for a missing key (found by the smoke run)

The first gate smoke run was 2/17: every check touching
`x.upload` threw `TypeError: cannot convert 'null' or
'undefined' to object`, because `typeof x.upload` was
`"undefined"`. Cause: `get_from_refs` is `refs_object.get(key,
ctx).ok()` — a property read on the refs object never errors,
so a MISSING key yields `Some(undefined)`, and the lazy
`upload` getter returned it as the cached object. Fixed by
checking `!v.is_undefined()` before returning the cached
value. The other `get_from_refs` uses in this milestone are
safe (they all go through `.and_then(|v| v.as_object())`,
which maps `undefined` to `None`). Lesson for future lazy
getters over `__veyra_refs`: never trust `Some` alone.

### §5.7 Fix round: `ProgressEvent` constructor captured the prototype — dead realm's root survived navigation (m47)

Parent verification found `old_root_released_after_navigation`
(`crates/veyra-engine-api/tests/m47_phase4.rs:50`) failing
deterministically in default/realtext/nodefault (count 2,
must be 1) while passing in true-nodefault (js off).
Bisect (builder): disabling the whole `ProgressEvent` install
made it pass; re-enabling proto build + refs store kept it
passing — the retainer was the constructor install alone.

Root cause: `build_progress_event_constructor` did `let proto
= progress_event_proto.clone()` and captured `proto` in the
`make_native` closure (`wrap_event_with_proto(event_state,
&proto, ctx)` at call time). That violates `make_native`'s
documented safety invariant — the closure captures only
`Rc<RefCell<HostState>>`, "which holds no GC-managed values":
the closure is stored opaquely (`NativeFunction::from_closure`)
and the collector cannot trace through it, so a captured
`JsObject` (`Gc`) handle roots a proto<->ctor cycle (the proto
holds the ctor via its `constructor` property, the ctor's
closure holds the proto) that survives `force_collect()`. The
captured `state` keeps the old `HostState` → old
`SharedDocState` → old `document_root` alive, so the old root
stays at 2 after navigation. Every other event constructor
(`Event`, `CustomEvent`, `MouseEvent`, `KeyboardEvent`) looks
its prototype up from `__veyra_refs` at call time —
`ProgressEvent` was the only one capturing it.

Fix: new `wrap_progress_event_with_values` (refs lookup at
call time, explicit values) + `wrap_progress_event` delegates
to it after `progress_event_values`; the constructor now calls
the helper, so its closure captures only `state`. Constructor
semantics preserved: `lengthComputable` comes from the init
dict as given, NOT recomputed from `total` (that rule lives in
`progress_event_values` for engine-fired events only).
Verified in isolation: m47 test green, xhr tests 20/20.
Rule for future constructors: never capture a `JsObject` in a
`make_native` closure — look prototypes up from refs at call
time, like every other event constructor does.

### §5.8 Fix round: stale `xhr_constructor_and_constants` pin

`crates/veyra-js/tests/xhr.rs:143` asserted `typeof new
XMLHttpRequest().upload === "undefined"` — the M81-era pin of
the honest absence. M169 makes `upload` an object, so the test
failed (`left: "object"`) in all three battery phases. Fixed
to assert `typeof === "object"` + `instanceof
XMLHttpRequestUpload`. Not an engine bug: a test pin that the
feature it pinned has now superseded.

## §6. What stays open (builder)

- Download `progress` events (the response side): not built
  (§0). The same `wrap_progress_event` + a response-side
  sequence in the delivery job would serve it.
- `initProgressEvent`: not built (legacy initializer, §0).
- Timeout enforcement: `timeout` is stored, never enforced
  (pre-existing M81 deviation); upload `ontimeout` exists
  but can never fire.
- Worker upload: `XMLHttpRequest` in worker realms is out of
  scope (§0); `ProgressEvent` itself is a global and exists
  in worker realms (installed in `install_globals`), but the
  upload wiring lives in `xhr_bindings.rs`.
- Sync XHR: `open(..., false)` still throws (pre-existing
  Tier 1 deviation); upload events for a sync send are
  untestable until sync lands.
- §5.4: fire `loadstart` synchronously inside `send()` so an
  abort after `send()` observes it (needs care: it must not
  change the success-path order — `loadstart` before the
  hook's blocking wait is actually the spec order, so this
  is a real fix, just unattempted here).
- `ProgressEvent` constructor init: `loaded`/`total` use
  `to_number` with NaN/negative → 0 (WebIDL unsigned long
  long is `ToNumber` then modulo 2^64; negative/NaN handling
  here is a deliberate simplification, unpinned by the gate
  beyond the tested values).
- The upload `on*` handler list is the seven
  `XMLHttpRequestEventTarget` names; `ontimeout` can never
  fire until timeout enforcement exists (see above).

## §7. Parent verification

**Verdict: PASS.** M169 is DONE and independently verified.

### §7.0 Parent numbers (own driver, `~/workspace/m169-logs-v/`)

11 phases, all done, zero failed phases; tally
`parent-verification-tally.txt` (13:26 UTC = 20:26 WIB, 2026-12-06).
Phase-1 touch-forced rebuild reproduced BOTH builder shas EXACTLY —
debug `1ec5ad601397f5262fa1d717492ae5c7ab579e2f0b7847e078eeba958f0eb0f9`,
release `4e3726ab17c40165a047d8377edf8344b5c50c17afb56de7dbc17894a34d51ed`.

- Gate **17/17** both drivers; negctl vs M168 binary **1/17**
  (check 14 only); gates-prev all green (M153 44/44, M163 13/13,
  M164 raw 12 + Puppeteer 2, M165 10/10, M166 14/14, M167 14/14,
  M168 17/17).
- Battery: default **1877/0**, realtext **1897/0**, nodefault
  **1877/0**, stub **75/0**, TND **104/47** (failed set IDENTICAL
  to the canonical 47, diffed by the parent), fuzz **2000/2000**
  (0 panics, slowest **1469 µs** #1176), m11-style /
  m11-geometry exit 0. Cross-check **5830** (= 1877+1897+1877+75+104;
  M168 was 5806, +24 = the 8 new tests × 3 js-on phases).
- Regressions **236/236**; raw **17/17**; Gate 3 **23/23**;
  jscompat **80/0/0** BiDi + **80/0/0** CDP + **6/6** both.
- Lib: veyra-js **334/334**, workspace **976 passed + 1 failed**
  — the known m12 flake (`layout::tests::m12_probe_layouts_
  stay_out_of_phases`); parent isolated re-run **1/1 ok**
  (0.01 s), accepted; effective 977/0.
- Matrix **194 rows, VERIFIED 84** (counted independently by the
  parent from `docs/TEST_CAPABILITY_STATE.json`: VERIFIED 84,
  IMPLEMENTED 90, NOT_IMPLEMENTED 15, BLOCKED 2, PARTIAL 3).
  CDP **92 methods / 16 domains**, 17 events (unchanged from M168).

### §7.1 Live-text confirmation of §2 (parent's own read)

The parent re-read the live XHR Standard text itself
(`raw.githubusercontent.com/whatwg/xhr/main/xhr.bs`, crawled
2026-12-06 13:37 UTC) — every §2 claim checks out:

- **§2.1** — note L711–717 ("Registering one or more event
  listeners on an `XMLHttpRequestUpload` object will result in a
  CORS-preflight request… registering an event listener causes
  `upload listener` to be set to true, which in turn causes the
  `use-CORS-preflight flag` to be set"); `send()` L1334–1336
  ("If one or more event listeners are registered on this's
  upload object, then set this's upload listener to true");
  request init L1378–1380 (`use-CORS-preflight flag`: "Set if
  this's `upload listener` is true"). **CONFIRMED** — the
  condition is ANY listener (addEventListener or an `on*`
  handler), evaluated at `send()` time; `open()` resets the flag
  (L887), so pre-`open()` listeners still count because the flag
  is computed at `send()`. The shipped `upload_has_listeners`
  (both maps) + `force_preflight` wiring match.
- **§2.2** — `send()` sets `upload complete` false (L1399),
  then "If `req`'s body is null, then set this's `upload complete`
  to true" (L1405–1407); upload `loadstart` fires only "If
  this's `upload complete` is false and this's `upload listener`
  is true" (L1436–1442); `processRequestEndOfBody` (L1479–1504)
  sets `upload complete` true, returns early if the listener is
  false, otherwise fires `progress → load → loadend` at the
  upload object with (transmitted, length). **CONFIRMED** — null
  body: no `loadstart`, but `progress/load/loadend` (0,0,false)
  do fire; `send('')` is non-null, so `loadstart` fires.
  The shipped `upload_success_events` (null → `[progress, load,
  loadend]`, non-null → `[loadstart, progress, load, loadend]`)
  matches exactly.
- **§2.3** — "fire a progress event" L3088–3098: `loaded` =
  transmitted, and "if `length` is not 0" then
  `lengthComputable` = true and `total` = `length`.
  **CONFIRMED** — the shipped `progress_event_values`
  `(loaded, total, total != 0)` is the rule verbatim.
- **§2.4** — request error steps L1819–1884: state → done,
  `readystatechange`, then "If `xhr`'s `upload complete` is
  false" (L1848) → set it true, and if the listener is true →
  fire `event` at the upload object with 0 and 0 (L1863–1865),
  then `loadend` at the upload object with 0 and 0
  (L1868–1870); then `event` + `loadend` at the xhr. No
  `progress` anywhere in the error path. `abort()` L1900–1928
  runs the request error steps with `abort` when the state is
  opened-with-`send()` / headers-received / loading.
  **CONFIRMED** — the shipped `upload_error_events`
  (`[loadstart, error, loadend]`, no `progress`) and the abort
  arm (upload `abort` + `loadend` only while `!upload_complete`)
  match.
- **§2.5** — IDL L219–248: `XMLHttpRequestUpload :
  XMLHttpRequestEventTarget` with no constructor; L307:
  `[SameObject] readonly attribute XMLHttpRequestUpload upload`.
  **CONFIRMED** — the shipped abstract constructor (`new`
  throws Illegal constructor) and the lazy same-object getter
  match. (`ProgressEvent`'s own IDL lives in the Progress Events
  spec; its constructor/getter behavior is gate-pinned by
  checks 11–12.)

### §7.2 Plan §3 negctl 0/17 — the parent's error, owned

The plan's original 0/17 negctl expectation was wrong: check 14
(cross-origin GET without an upload listener → no preflight)
is a control that touches no upload feature, so it passes on the
M168 binary too (the M162 check-14 precedent). The driver
expectation was corrected to 1/17 before the builder's run, and
the parent's own negctl reproduced exactly **1/17** (check 14
only). The plan §3 text was corrected by the parent; this §7
owns the error.

### §7.3 §5.6 `get_from_refs` smoke bug — real, fixed correctly

The first smoke run was 2/17 because `get_from_refs` returned
`Some(undefined)` for a missing key and the lazy `upload` getter
returned it as the cached object. The fix (reject `undefined`
before returning the cached value) is correct, and the parent
checked the other `get_from_refs` uses in this milestone — all go
through `.and_then(|v| v.as_object())`, which maps `undefined`
to `None`. Smoke 2 was 17/17. Accepted; the lesson (never trust
`Some` alone over `__veyra_refs`) stands.

### §7.4 §5.7 m47 root cause — CONFIRMED by parent code read

`build_progress_event_constructor` captured the prototype
`JsObject` in its `make_native` closure, violating the
contract that closures capture only `Rc<RefCell<HostState>>`:
the captured `Gc` handle rooted a proto↔ctor cycle that survived
`force_collect()`, keeping the dead realm's root alive across
navigation. The fix (`wrap_progress_event_with_values`, proto
looked up from `__veyra_refs` at call time) is exactly the
pattern every other event constructor already uses, and the
invariant is now documented in the code itself
(`bindings.rs:8813–8822`). The parent checked the only other
`make_native` in `xhr_bindings.rs` (`build_xhr_constructor`,
:1985) — it also looks the proto up from refs at call time,
no capture. **Rule for future constructors: never capture a
`JsObject` in a `make_native` closure — look prototypes up from
refs at call time.** The fix is why `old_root_released_after_
navigation` now passes in all three js-on battery phases
(1877/0, 1897/0, 1877/0). Accepted.

### §7.5 First-use timing failure — environmental, CLOSED

The builder's regressions run 1 failed `puppeteer-first-use-
bidi.mjs` (nav-cost delta 59.2 ms, unused-cost 98.8 ms).
The parent's A/B exonerated the change: isolated re-runs on the
M169 binary failed identically (43.8 / 98.6), and on the **M168
binary failed identically, worse (64.7 / 108)**; the known-fast
median was stable ~25.2–25.6 ms across all three runs, and the
cell load average was 1.69–2.21 on 1.5 shared CPUs. The
**parent's own regressions run passed 236/236 with first-use
green** (nav-cost delta 9.1 ms vs saving 22.6 ms, unused-cost
delta 0.4 ms). This is a pre-existing load-sensitive timing
measurement, not a regression. CLOSED.

### §7.6 §5.4 loadstart-before-abort — the one observable deviation

Per the live text, `loadstart` fires synchronously inside
`send()` (L1436–1442), so a real browser's `abort()` after
`send()` observes upload `loadstart` first. In Veyra's model
all upload events fire in the delivery job, which the abort
cancels via the generation bump — so abort-before-drain observes
upload `[abort, loadend]` with NO preceding `loadstart`. Gate
check 8 pins the Veyra sequence explicitly, and the code comment
(abort arm) + §5.4 document it honestly. Accepted as a
documented approximation inside the M81 one-shot model; the
§6 follow-up (fire `loadstart` synchronously in `send()`) stays
open — it is a real fix, just unattempted here.

### §7.7 Post-transmission error approximation (parent finding)

Veyra fires upload `error` + `loadend` for **every** error
outcome (when a listener exists and the body is non-null).
The live text fires them only while `upload complete` is false
(L1848) — an error that arrives **after** the body was fully
transmitted (e.g. connection reset while awaiting the response)
would fire NO upload events at all, because
`processRequestEndOfBody` already ran. Veyra's one-shot hook
cannot distinguish the error stage, so it always takes the
pre-transmission branch. Gate check 7 pins the
pre-transmission case (unreachable host) correctly; the
post-transmission case is **not gate-pinned**. Follow-up: have
the hook result carry the error stage (transmit vs await), and
gate a post-transmission error. Not a verdict-changer.

### §7.8 Progress coalescing + the ~50 ms rule

§5.2 is honest: spec-literal would fire `progress` twice for a
single-chunk body (chunk callback + end-of-body callback);
Veyra fires one. The parent adds the adjacent rule: the live
text throttles chunk `progress` to roughly 50 ms intervals
(L1460) — Veyra has no chunking at all (blocking hook), so a
large body still yields exactly one `progress` event with
(loaded=total). Documented approximation; follow-up only if
streaming bodies ever land.

### §7.9 Eval §3 process note

The builder left §3 as TODO and the fix-round agent ended
without a final report and never filled it; the parent filled
§3 from the builder's logs (the M167 pattern). The brief's
"fill §§3+6 yourself" requirement was only half-met — §6 was
filled by the builder, §3 by the parent. Minor process
deviation, recorded; not a verdict matter.

### §7.10 Follow-ups carried (from §6, unchanged)

Download `progress` events (XHR response side) +
`ProgressEvent.initProgressEvent` + XHR `timeout` enforcement
(upload `ontimeout` never fires); §5.4 loadstart fix; §7.7
post-transmission error stage; `ProgressEvent` init
NaN/negative simplification; worker upload; sync XHR.

**Verdict: PASS — M169 DONE and independently verified.**
