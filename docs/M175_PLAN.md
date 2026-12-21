# M175 — `ErrorEvent` + `DOMException` constructors (chain item 19)

## §1 Goal and scope

Chain item 19 closes the two missing error types. Today Veyra has neither
constructor: `window.onerror` (M128) dispatches a plain `Event` with the
five values set as ordinary data properties (`events.rs:582`
`call_window_onerror`), and every DOMException-named throw in the engine
is a plain named `Error` — nine files carry comments saying "no
`DOMException` constructor exists yet" (`abort_bindings.rs:92`,
`canvas_bindings.rs:51`, `crypto_bindings.rs:38`, `indexed_db.rs:288`).
`window.reportError` does not exist at all. The worker `onerror` path
(`worker_bindings.rs:1452`) dispatches a plain `Event` with only `message`
set.

### §1.1 IN — `ErrorEvent` constructor

- Global `ErrorEvent`, `[Exposed=*]` (window + worker): `constructor(DOMString
  type, optional ErrorEventInit eventInitDict = {})`, extends `Event`.
- Readonly attributes: `message` (DOMString, default `""`), `filename`
  (USVString, default `""`), `lineno` / `colno` (`unsigned long`, default
  0), `error` (`any`, default `undefined`).
- `new ErrorEvent("error") instanceof ErrorEvent === true` and
  `instanceof Event === true`. The five attributes are readonly (assignment
  in sloppy mode is ignored; strict mode throws — same rule as the other
  readonly event attributes Veyra already ships).

### §1.2 IN — `window.onerror` dispatches a real `ErrorEvent`

- `call_window_onerror` (`events.rs:582`) builds an `ErrorEvent` instead
  of a plain `Event` + five data properties. The five values become IDL
  attributes; `event instanceof ErrorEvent === true`.
- Behavior preserved from M128: `cancelable` true, the 5-argument
  `window.onerror(message, source, lineno, colno, error)` call shape
  unchanged, `return true` cancels the event (observable as
  `defaultPrevented`), the `in_error_reporting_mode` re-entrancy guard
  unchanged, the throw position parsed from Boa's message frame-first.
- The `ErrorReport` struct stays as the carrier of the five values; the
  event object is the only thing that changes shape.

### §1.3 IN — `DOMException` constructor

- Global `DOMException`, `[Exposed=*]` (window + worker), `Serializable`
  (serialization steps themselves are OUT — see §1.5):
  `constructor(optional DOMString message = "", optional DOMString name = "Error")`.
- Readonly attributes: `name`, `message`, `code` (`unsigned short`).
- `code` is the legacy code from the DOMException names table for the
  name, or 0 when the name has no entry. The full table (WebIDL §4.4):
  IndexSizeError 1, DOMStringSizeError 2, HierarchyRequestError 3,
  WrongDocumentError 4, InvalidCharacterError 5, NoDataAllowedError 6,
  NoModificationAllowedError 7, NotFoundError 8, NotSupportedError 9,
  InUseAttributeError 10, InvalidStateError 11, SyntaxError 12,
  InvalidModificationError 13, NamespaceError 14, InvalidAccessError 15,
  ValidationError 16, TypeMismatchError 17, SecurityError 18, NetworkError
  19, AbortError 20, URLMismatchError 21, QuotaExceededError 22,
  TimeoutError 23, InvalidNodeTypeError 24, DataCloneError 25.
- All 25 legacy `*_ERR` constants exist on the constructor (e.g.
  `DOMException.INDEX_SIZE_ERR === 1`).
- `new DOMException("m", "IndexSizeError")` has `name === "IndexSizeError"`,
  `message === "m"`, `code === 1`; unknown name → `code === 0`; default
  `new DOMException()` has `name === "Error"`, `message === ""`, `code === 0`.
- A `DOMException` is **not** an `Error`: `new DOMException() instanceof
  Error === false` (per spec — `DOMException` does not inherit `Error`).
  Pin this in the gate.

### §1.4 IN — engine throws become real `DOMException` instances

- One shared helper (e.g. `throw_dom_exception(ctx, name, message)` next
  to `throw_named` in `bindings.rs:680`) that constructs a `DOMException`
  instance with the given name/message and throws it.
- Convert every existing DOMException-named throw site to the helper:
  the nine files the audit found — `abort_bindings.rs`,
  `bindings.rs`, `canvas_bindings.rs`, `class_list_bindings.rs`,
  `crypto_bindings.rs`, `indexed_db_bindings.rs`, `media_bindings.rs`,
  `runtime.rs`, `xpath_bindings.rs`. (Counts from the audit: InvalidStateError
  ×49, DataError ×11, NotFoundError ×6, InvalidCharacterError ×5,
  ConstraintError ×4, TypeMismatchError ×3, OperationError ×3,
  IndexSizeError ×3, NotSupportedError ×2, NoModificationAllowedError ×2,
  plus one each of VersionError, ReadOnlyError, QuotaExceededError,
  NamespaceError, InvalidAccessError, DataCloneError, AbortError. Pure-JS
  `SyntaxError` throws stay JS `SyntaxError`s — `SyntaxError` is both a JS
  built-in and a DOMException name; only the sites that mean the
  DOMException keep the name, and they throw a real `DOMException`.)
- Message text at each site is preserved verbatim. The battery is the
  safety net: if an existing test asserts `instanceof Error` (or
  `err.constructor === Error`) for a converted throw, the test expectation
  is updated with a recorded note in the eval — the conversion is never
  reverted to satisfy a stale test.

### §1.5 IN (small) — `window.reportError` + worker `onerror` as `ErrorEvent`

- `window.reportError(e)`: report an exception `e` for `this` (HTML
  §8.1.4.6) — fires the `error` event through the same path as an
  uncaught throw. Small, rides the `call_window_onerror` helper.
- Worker `onerror` event (`worker_bindings.rs:1452`) becomes an
  `ErrorEvent` with `message` set and the other attributes defaulted
  (`filename ""`, `lineno 0`, `colno 0`, `error undefined`).

### §1.6 OUT

- `PromiseRejectionEvent` / `unhandledrejection` / `rejectionhandled` —
  a separate item, not this milestone.
- Muted errors (cross-origin script → `"Script error."` / `""` / 0 / 0 /
  `null`): Veyra has no cross-origin script distinction, so there is no
  muted-error path to wire. Recorded deviation D1.
- The §8.1.4.6 step-7.2 worker-object firing (fire `error` at the
  `Worker` object, then re-report with `omitError`): Veyra's worker
  error path fires at the window today (pre-existing structure).
  Recorded deviation D2.
- `DOMException` `stack` (implementation-defined; Boa stack strings are
  not wired) and structured-clone serialization of `DOMException`
  (the `Serializable` steps). Recorded deviation D3.
- Full `errorInfo` propagation from the worker realm (the worker path
  only carries `message` today). Recorded deviation D4.
- `SecurityError` observable cross-origin checks: Veyra has no
  cross-origin objects to check against.

## §2 Live spec text (parent's read, 2026-12-08, crawled 00:56 UTC)

- HTML §8.1.4.6, `ErrorEvent` interface:
  `[Exposed=*] interface ErrorEvent : Event { constructor(DOMString type,
  optional ErrorEventInit eventInitDict = {}); readonly attribute DOMString
  message; readonly attribute USVString filename; readonly attribute
  unsigned long lineno; readonly attribute unsigned long colno; readonly
  attribute any error; }; dictionary ErrorEventInit : EventInit {
  DOMString message = ""; USVString filename = ""; unsigned long lineno = 0;
  unsigned long colno = 0; any error; };` — `error` "must initially be
  initialized to undefined. Where appropriate, it is set to the object
  representing the error (e.g., the exception object in the case of an
  uncaught exception)."
- HTML §8.1.4.6, report an exception: fire an event named `error` at the
  global, **using `ErrorEvent`**, with `cancelable` initialized to true,
  and additional attributes initialized according to `errorInfo`. If the
  script's muted errors is true, set `error` to null, `message` to
  `"Script error."`, `filename` to `""`, `lineno`/`colno` to 0. If
  `notHandled` and the global is a `DedicatedWorkerGlobalScope`, fire
  `error` at the `Worker` object using `ErrorEvent` (same shape), then
  re-report with `omitError` true. `reportError(e)` reports an exception
  `e` for `this`.
- `OnErrorEventHandlerNonNull`: `any ((Event or DOMString) event,
  optional DOMString source, optional unsigned long lineno, optional
  unsigned long colno, optional any error)` — the 5-argument call shape
  M128 already implements.
- WebIDL §4.4, `DOMException`: `[Exposed=*, Serializable] interface
  DOMException { constructor(optional DOMString message = "", optional
  DOMString name = "Error"); readonly attribute DOMString name; readonly
  attribute DOMString message; readonly attribute unsigned short code;
  const unsigned short INDEX_SIZE_ERR = 1; ... DATA_CLONE_ERR = 25; };`
  The `code` getter returns "the legacy code indicated in the
  `DOMException` names table for this's name, or 0 if no such entry
  exists in the table." The constructor steps set name, then message.

## §3 Verification targets

- `ErrorEvent` + `DOMException` constructors exist in window and worker
  realms (`[Exposed=*]`), with the IDL shapes above.
- `window.onerror` dispatches a real `ErrorEvent` (M128 behavior
  preserved: 5-arg call, cancelable, `return true` cancels,
  re-entrancy guard).
- `window.reportError` fires the `error` event.
- Worker `onerror` event is an `ErrorEvent`.
- Every converted throw site throws a real `DOMException` (`instanceof
  DOMException === true`, `instanceof Error === false`, `name`/`message`
  preserved, `code` per the table).
- No `JsObject` captured in a `make_native` closure (M169 rule) — the
  M169 `ProgressEvent` pattern (`build_progress_event_proto` /
  `build_progress_event_constructor` / `wrap_progress_event_with_values`,
  `bindings.rs:9326–9436`) is the template: proto looked up from refs at
  call time.
- Battery, regressions, raw, Gate 3, jscompat, lib, matrix, CDP counts
  must match the M174 baseline plus the new tests only.

## §4 Gate design (builder writes the exact check list; targets below)

Two twin scripts (BiDi `puppeteer-*-bidi.mjs`, CDP `playwright-*.mjs`),
loopback `http` fixture only, every evaluate total (try/catch into named
check failures — M157 gate-totality). Suggested checks (~20):

- `ErrorEvent` constructor: defaults (`new ErrorEvent("error")` →
  message `""`, filename `""`, lineno 0, colno 0, error `undefined`);
  init values round-trip; `instanceof Event` + `instanceof ErrorEvent`;
  readonly attributes; `new ErrorEvent("error", {bubbles: true})` honors
  `EventInit`.
- `DOMException` constructor: defaults (`name "Error"`, `message ""`,
  `code 0`); `new DOMException("m", "IndexSizeError")` → name/message/
  code 1; the full names table (loop over all 25 legacy names, assert
  each `code`); unknown name → code 0; all 25 `*_ERR` constants;
  `instanceof DOMException === true`, `instanceof Error === false`.
- `window.onerror` event: uncaught throw → `event instanceof ErrorEvent`,
  the five attributes equal the throw site (message, filename, lineno,
  colno, thrown object as `error`); `cancelable === true`; `return true`
  → `defaultPrevented`; the 5-arg `window.onerror` call still works
  (M128 pin).
- `window.reportError(new Error("boom"))` fires the `error` event with
  `message "boom"` and `error` the same object.
- Throw-site conversions (one check each, using existing engine
  surfaces): `insertCell` out of range → `IndexSizeError` DOMException;
  `classList.add("")` → `InvalidCharacterError`; `outerHTML` setter on a
  `Document` child → `NoModificationAllowedError`; `document.evaluate`
  with an unbound prefix → `NamespaceError`; `AbortController.abort()`
  default reason → `AbortError` DOMException.
- Worker: an uncaught throw in a worker → the `onerror` event is an
  `ErrorEvent` with the message set.
- Negative control: run the same scripts against the M174 binary —
  expect 0/N discriminating (the constructors are undefined there, the
  `onerror` event is a plain `Event`); the M128 5-arg call-shape check
  passes on the old binary too and is the nondiscriminating check.

## §5 Expected deviations

- **D1 — no muted errors.** Veyra has no cross-origin script
  distinction, so the `"Script error."` path of §8.1.4.6 step 4 is not
  wired. No gate check can fire it.
- **D2 — worker errors fire at the window, not at the `Worker` object.**
  The §8.1.4.6 step-7.2 propagation (fire at the `Worker` object, then
  re-report with `omitError`) is not built; Veyra's worker error path
  reports to the window's `onerror` (pre-existing structure).
- **D3 — no `DOMException` `stack`, no structured-clone serialization.**
  `stack` is implementation-defined and Boa stack strings are not wired;
  the `Serializable` steps are out of scope.
- **D4 — worker `ErrorEvent` carries only `message`.** The worker path
  propagates the message string only; `filename`/`lineno`/`colno`/
  `error` stay defaulted.
- **D5 — `ErrorEvent` `filename` is the document URL for inline scripts.**
  M128's filename rule (data:/URL → itself, else the document URL) is
  preserved as-is.

## §6 Follow-ups (not this milestone)

- `PromiseRejectionEvent` / `unhandledrejection` / `rejectionhandled`.
- Full worker-object error propagation (§8.1.4.6 step 7.2).
- Muted errors if Veyra ever distinguishes cross-origin scripts.
- `DOMException` `stack` + structured-clone serialization.
- Full worker `errorInfo` propagation (filename/lineno/colno/error from
  the worker realm).
- Any throw site the builder finds that was missed in §1.4 (record the
  file + name in the eval).
