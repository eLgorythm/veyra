# M166 PLAN — `Headers.set` / `append` / `delete` (chain item 10)

Chain item 10 of 25 (El's order 2026-12-01 00:47). El picked item 10 on
2026-12-05 17:25 WIB ("Gas item 10 dulu (Headers)") over document.write
Tier 2. Tier 2 stays a separate follow-up, not cancelled. M79 / Bab IV stay
parked. Baseline: M165 binaries (debug
`3dfe0e2c78a8a09004c71d7d33189f5418651cbca489c34b9122367272ca4ad8`, release
`156abdece80867cf089a4ed8df55597e86ffbbb215de67e8d65c82bf045a2aac`).

## §0. The gap (parent audit, 2026-12-05)

What exists today (`crates/veyra-js/src/bindings.rs`):

- `HeadersData { headers: Vec<(String, String)> }` (:410) — the JS projection
  of response headers. Its prototype (`build_headers_proto`, :6661–6684) has
  exactly TWO methods: `get(name)` (returns the FIRST match, or null) and
  `has(name)`, both case-insensitive. No `set` / `append` / `delete`, no
  `forEach` / `keys` / `values` / `entries` / `@@iterator`, no `getSetCookie`.
- `this_headers` (:6423) returns a CLONE of the vec. Any mutation must write
  back into the native data — there is no `this_headers_mut` today.
- `make_headers` (:6686) is called from exactly ONE place:
  `build_response_object` (:6833). Headers objects exist ONLY as
  `response.headers` today.
- **There is no `Headers` global at all** (zero hits for `"Headers"` in
  `crates/veyra-js/src/`). `new Headers()` is a `ReferenceError` today.
  The proto lives only in `__veyra_refs` as `__headers_proto`.
- `response.headers` is a data property holding the ONE Headers object built
  per Response construction (`define_data`, all-true flags) — so it IS the
  same object across accesses ([SameObject] in effect; the "NEW object on
  every call" comment means per `build_response_object` call, not per
  access). No SameObject fix is needed.
- `fetch()` reads `init.headers` via `read_init_headers` (:7068), which walks
  the init object's OWN enumerable string-keyed properties. A Headers
  instance has NO own string-keyed properties (its pairs live in native
  data) — so `fetch(url, {headers: new Headers(...)})` would send ZERO
  headers today. The plan MUST close this: `read_init_headers` tries a
  `HeadersData` downcast first, then the plain-object path.
- `cors.rs` already has the shared helpers the mutators reuse:
  `is_forbidden_header_name`, `strip_forbidden_headers`,
  `strip_non_no_cors_safelisted_headers`, `header_value`, `header_list`.
  Name-token validation lives ONLY in `xhr_bindings.rs:186`
  (`is_valid_token`, `pub(crate)`) — reuse it; do not write a second one.
- XHR has its OWN header store + validation (`setRequestHeader` with
  SyntaxError on bad token/value + silent forbidden-drop per M152,
  `getResponseHeader` joining with `", "`, `getAllResponseHeaders` in hook
  order). XHR is OUT of scope — untouched.

Why the constructor is REQUIRED, not optional: without a `Headers` global,
`set` / `append` / `delete` would only be reachable on `response.headers` —
and per the Fetch Standard a fetch response's headers carry the "immutable"
guard, so all three MUST throw `TypeError` there. A milestone that only
adds three methods nobody can call is vacuous. The constructor is therefore
in scope, with the guard semantics that make the distinction meaningful.

## §0.1 Spec pinning (read the live text — never from memory)

The builder MUST read the live Fetch Standard text for the Headers class
(§3.1 header lists, §3.2 Headers class incl. constructor + init forms,
guard rules) and QUOTE in the eval (§4) the exact rules for the two points
below. The M140 lesson applies: a plan premise about the spec was wrong
once and live text proved it — do not guess.

1. **The `get` + `set-cookie` rule.** `get(name)` combines multiple values
   with `", "` — EXCEPT the spec treats `set-cookie` specially (that is
   exactly why `getSetCookie()` exists). Quote the live rule verbatim in
   the eval and implement exactly that.
2. **The iterator combine rule.** `keys` / `values` / `entries` /
   `for...of` yield names sorted, values combined — with the same
   `set-cookie` exception as (1). Quote it verbatim in the eval.

Other spec facts the plan pins (verify each against the live text while
implementing; if the live text contradicts any of them, the live text wins
and the eval says so):

- Constructor init forms: absent → empty; a Headers instance → copy its
  list; a sequence of [name, value] pairs → append each in order; a record
  (plain object) → append each own enumerable string-keyed entry.
- Name normalization: names are stored LOWERCASED. Invalid name (not a
  valid token) → `TypeError`. Invalid value (contains CR / LF / NUL) →
  `TypeError`. (Note the contrast: XHR's own `setRequestHeader` throws
  `SyntaxError` per the XHR spec — Headers follows the FETCH spec and
  throws `TypeError`. Do not copy the XHR error kind.)
- Guard: `new Headers()` → guard "none" (mutations apply). `response.headers`
  (fetch responses) → guard "immutable" (set/append/delete throw
  `TypeError` with a message naming the guard, e.g. containing
  "immutable"). No "request" / "request-no-cors" / "response" guards are
  reachable in Veyra yet — there is no Request constructor (item 14) and
  no Response constructor (item 14) — but the guard MUST be a real enum on
  `HeadersData` so item 14 reuses it, not a boolean.
- `set` REPLACES all values for the name with the single value; `append`
  ADDS one value (read back combined via `get`); `delete` removes ALL
  entries with the name.
- `getSetCookie()` returns the set-cookie values as an array (one entry per
  value, never combined).
- The header list is kept SORTED by name (stable for equal names, so
  insertion order among equal names is preserved).

## §1. Design

New module `crates/veyra-js/src/headers.rs` (M83 precedent:
`url_search_params.rs` is its own module with an `install_*` fn).
`bindings.rs` keeps ONLY the wiring: the install call, a `make_headers`
delegate, the `build_response_object` guard marking, and the
`read_init_headers` downcast. Do not grow `bindings.rs` with the method
bodies.

- `HeadersData { headers: Vec<(String, String)>, guard: HeadersGuard }`
  (guard enum: `None | Immutable | Request | RequestNoCors | Response` —
  only `None` and `Immutable` are constructed this milestone).
- `this_headers_mut`: downcast to `&mut HeadersData` for the three
  mutators (the clone-only `this_headers` stays for the readers).
- Normalization at the single choke point: every entry into the list
  (constructor init, `set`, `append`) lowercases the name and validates
  (token + value) BEFORE touching the list. `get` / `has` stay
  case-insensitive (they already are) and `get` joins with `", "` per §0.1.1.
- Sorted storage: insert in sorted position (binary search by lowercased
  name, stable — new entries for an existing name go AFTER the existing
  ones). `get` then combines in storage order.
- `getSetCookie()`: filter `set-cookie` entries, return a JS array of the
  values in storage order.
- Iteration: REUSE the `url_search_params.rs` native-iterator pattern
  (shared pairs `Rc` + cursor + view 0 keys / 1 values / 2 entries,
  iterator proto with `next()`). The iterator snapshots the SORTED+COMBINED
  view at creation (names sorted, values combined per §0.1.2) — it does NOT
  need to stay live (spec: the iterator is created from the list; Veyra
  documents snapshot-at-creation as the deviation if the live text demands
  liveness — check the text; URLSearchParams iterators in Veyra are
  snapshot-based too, same shape).
- `Headers` global: install a constructor (length 0... the spec says the
  constructor takes an optional init — `length` 0 per WebIDL optional-arg
  rules; verify against the live IDL) on the global object in
  `install_globals`, with `Headers.prototype` carrying the methods and
  `Symbol.toStringTag === "Headers"`. `instanceof Headers` must work
  (objects built by `make_headers` use the same proto).
- `build_response_object`: mark the Headers it builds `Immutable`.
  `Response.clone()` reads `ResponseData.headers` (the stored Vec), NOT via
  the Headers object — unaffected by the guard. Verify clone still works
  in the gate (check 15 below is cheap — fold it into check 10's page).
- `read_init_headers`: try `downcast_ref::<HeadersData>()` on the init
  object FIRST (copy its list), else the existing plain-object path.
  Non-object / missing `headers` stays empty, as today.

## §2. Files

- NEW `crates/veyra-js/src/headers.rs` — everything above (+ unit tests).
- `crates/veyra-js/src/bindings.rs` — wiring only: install call,
  `make_headers` delegate (keep the same signature), guard marking in
  `build_response_object`, `read_init_headers` downcast.
- `crates/veyra-js/src/lib.rs` (or wherever the module list lives) — declare
  the module.
- NEW gate script(s) + 1 regression entry (see §3).
- Eval doc `docs/HEADERS_EVALUATION.md` (§§0–6 builder, §7 parent).
- NO engine-api / devtools / bidi changes. NO CDP methods. XHR untouched.

## §3. Gate (14 checks, both drivers)

One gate script run on BOTH drivers (follow the M165 shape: a single
`veyra both` process where the harness allows, else one CDP + one BiDi
script — the builder picks the shape that keeps the checks identical;
record the choice in the eval). Local HTTP server fixture (same pattern as
the M165 gate: `http://127.0.0.1:<port>/plain` + a `/set-cookie` route
returning two `Set-Cookie` headers).

1. `new Headers()` empty: `get('x')` → null, `has('x')` → false,
   `[...h]` → `[]`.
2. Constructor from record: `{ 'X-Foo': 'bar', 'Content-Type': 'text/html' }`
   → `get('x-foo') === 'bar'` (case-insensitive read, lowercase storage:
   iteration yields `x-foo`).
3. Constructor from array of pairs: `[['X-A','1'],['X-A','2']]` →
   `get('x-a') === '1, 2'`.
4. Constructor from another Headers: copy is independent (mutate the copy,
   original unchanged).
5. `set` replaces: append `x-a: 1`, append `x-a: 2`, `set('x-a','3')` →
   `get` === `'3'`.
6. `append` combines: `get` joins with `", "` (check 3 covers the shape;
   check 6 appends AFTER construction and re-reads).
7. `delete` removes all: after delete, `get` → null, `has` → false,
   iteration has no such name.
8. Invalid name → `TypeError` (`'Bad Name'`, `''`).
9. Invalid value → `TypeError` (value containing `\n`).
10. `response.headers` mutation → `TypeError` naming the guard (message
    must contain `immutable`): `set`, `append`, `delete` all three, via a
    real `fetch()` to the local fixture. AND `Response.clone()` still
    returns the same headers (folded in — clone reads the stored list).
11. `getSetCookie()`: fixture with two `Set-Cookie` headers → array of 2
    separate values (never combined); `get('set-cookie')` follows the
    live-text rule quoted in §4.
12. Iteration: `keys()` / `values()` / `entries()` / `for...of` /
    `forEach` — names sorted, values combined per §0.1.2; `set-cookie`
    yields one entry per value.
13. `fetch()` interop: `fetch(url, {headers: new Headers([['X-Test','yes']])})`
    → the server sees `x-test: yes` (proves the `read_init_headers`
    downcast).
14. Case normalization end-to-end: `set('X-MiXeD','v')` → iteration yields
    `x-mixed`; `get('X-MIXED')` → `'v'`.

Negctl vs the M165 binaries: expected **0/14**. On M165 `new Headers()`
is a `ReferenceError`, so every check fails — INCLUDING check 10, because
the guard `TypeError` must carry the message `immutable` while M165's
`h.set` is `undefined` (a "not a function" `TypeError` with the WRONG
message — the gate asserts the message, so it fails honestly). If any check
passes on M165, the gate is asserting the wrong thing — fix the gate, not
the expectation.

## §4. Risks / deviations to watch

- The two live-text quotes (§0.1.1, §0.1.2) are load-bearing. If the live
  text says `get('set-cookie')` combines after all, implement that and say
  so — never implement from memory.
- WebIDL `ByteString` conversion: non-string pair members stringify
  (numbers → `"42"`); a `Symbol` must throw `TypeError`. Follow the
  existing `arg_string` conventions and document any deviation.
- `Symbol.toStringTag`: set it (`"Headers"`), matching the other built-ins.
- Workers: check whether `install_globals` reaches worker realms — if
  `Headers` appears there for free, note it; if not, it is OUT of scope
  (worker `navigator` is item 16; a worker-Headers follow-up belongs there,
  not here). The gate does NOT cover workers.
- `Response.clone()` + guard: clone must NOT throw (it reads the stored
  Vec). Covered by check 10.
- Do NOT touch XHR's header paths. Do NOT add a Request/Response
  constructor (item 14). Do NOT change `getAllResponseHeaders` ordering
  (hook order, documented M83 deviation).

## §5. Acceptance (targets — parent verifies every number)

- Gate 14/14 (both drivers), negctl 0/14 vs M165.
- Unit tests (9, named in the plan — the battery delta is pinned):
  `headers_ctor_init_forms`, `headers_set_replaces_append_combines`,
  `headers_delete_removes_all`, `headers_invalid_name_throws`,
  `headers_invalid_value_throws`, `headers_immutable_guard_throws`,
  `headers_get_combines_set_cookie_rule`, `headers_iteration_sorted`,
  `headers_fetch_init_accepts_headers_instance`.
  Battery: default/realtext/nodefault **+9 each** (1852→1861, 1872→1881,
  1852→1861), stub **+9** (66→75 — the tests live in `veyra-js`), TND
  unchanged 104/47 (engine-api only). Cross-check 5746 → **5773**
  (+9/+9/+9/+0/+0).
- Regressions **233/233** (+1 = the new gate script).
- Raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 80/0/0 + 6/6.
- Lib: `veyra-js` 309→318, workspace `--lib` 952→961.
- Matrix: check for a Headers row in `TEST_CAPABILITY_MATRIX.md` — ADD it
  if missing, VERIFIED on gate pass (190 → 191, VERIFIED 80 → 81).
- CDP 92/16 unchanged. M153 44/44 + M163 13/13 + M164 (raw steps 12 +
  Puppeteer steps 2) + M165 10/10 re-run as gates-prev.
- Binaries saved to `~/workspace/m166-logs/veyra-debug-m166` /
  `veyra-release-m166` with `binary-shas.txt`; parent rebuild must
  reproduce BOTH shas before gating.
