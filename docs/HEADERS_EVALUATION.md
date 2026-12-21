# M166 EVALUATION — `Headers.set` / `append` / `delete` + constructor (chain item 10)

Chain item 10 of 25 (El's order 2026-12-01 00:47). El picked item 10 on
2026-12-05 17:25 WIB ("Gas item 10 dulu (Headers)") over document.write
Tier 2. Tier 2 stays a separate follow-up, not cancelled. M79 / Bab IV
stay parked. Baseline: M165 binaries (debug
`3dfe0e2c78a8a09004c71d7d33189f5418651cbca489c34b9122367272ca4ad8`, release
`156abdece80867cf089a4ed8df55597e86ffbbb215de67e8d65c82bf045a2aac`).

## §0. Audit verification (builder, 2026-12-05)

The plan's §0 audit held up on every point the builder re-checked
against the code:

- `HeadersData { headers: Vec<(String, String)> }` was at
  `bindings.rs:410` (now moved — see §1), the proto
  (`build_headers_proto`) had exactly `get` (first match only) /
  `has`, `make_headers` was called from exactly one place
  (`build_response_object`), there was no `Headers` global
  (`new Headers()` was a `ReferenceError`), and `read_init_headers`
  walked own enumerable string keys — so a `Headers` init sent
  zero headers.
- `Response.clone()` reads `ResponseData.headers` (the stored Vec),
  not the Headers object — unaffected by the guard (gate check 10
  pins it).
- `cors.rs` has the shared forbidden-header helpers; name-token
  validation lived only in `xhr_bindings.rs:186` — see D1 (§5) for
  where it lives now.
- XHR untouched: no change to `xhr_bindings.rs` behavior (only the
  `is_valid_token` import — D1), no change to `getResponseHeader` /
  `getAllResponseHeaders` ordering.
- One plan premise did NOT survive contact with the live text: the
  §0.1.1 `get` + `set-cookie` rule. See §4 — the live text wins,
  the implementation and the gate follow the live text, and the
  plan's premise is corrected on the record below.

## §1. Design as built (D1–D3)

New module `crates/veyra-js/src/headers.rs` (~1100 lines), declared
UNGATED in `lib.rs:70` (`mod headers;`, no `cfg`) — the pure
header-list core + its unit tests run in the stub battery too (the
`inner_text` / `indexed_db` precedent; M166 §5 pins stub +9). Only
the Boa surface inside the file is `#[cfg(feature = "js")]`.

### Pure core (no Boa)

- `is_valid_token` (`headers.rs:67`) — RFC 7230 token, moved
  verbatim from `xhr_bindings.rs:186`.
- `HeadersGuard` (`headers.rs:86`) — `None | Immutable | Request |
  RequestNoCors | Response`. Only `None` and `Immutable` are
  constructed this milestone; the enum is real so item 14 reuses
  it. (`#[allow(dead_code)]` on the unreachable arms — item 14
  constructs them.)
- Normalization at the single choke point: `normalize_header_name`
  (`:102`, `to_ascii_lowercase`), `normalize_header_value` (`:110`,
  trims TAB / LF / CR / SP only — `str::trim` would also strip
  U+000C and Unicode whitespace, which the spec does not),
  `is_valid_header_value` (`:121`, no NUL / CR / LF on the
  NORMALIZED value — spec order is normalize-then-validate).
- `check_mutation` (`:151`) — Fetch §5.1 "validate a header":
  invalid name/value → `Err` (the `TypeError` message); guard
  `Immutable` → `Err` naming the guard (`"Cannot mutate Headers
  with immutable guard (response headers are read-only)"`); guard
  `Request` / `Response` + forbidden name → `SilentSkip` (shaped,
  see D3).
- `append_to_list` (`:186`) / `set_in_list` (`:207`) /
  `delete_from_list` (`:229`) — validate, then mutate. `set` is
  remove-all + one sorted insert (observably identical to the
  spec's "first entry takes the value, others removed", and it
  keeps the sorted invariant). `delete` validates `(name, "")` per
  the method steps (an empty value is always valid, so only the
  name and guard matter); deleting an absent name is a silent
  no-op.
- `get_from_list` (`:250`) — combines ALL values with `", "`,
  including `set-cookie` (live-text rule, §4). `has_in_list`
  (`:272`), `get_set_cookie` (`:280`, one entry per value, never
  combined).
- `sort_and_combine` (`:293`) — Fetch §2.2: names sorted
  (lowercase), values combined — EXCEPT `set-cookie`, one entry
  per value. The stored list is already sorted; the function
  re-sorts a copy (stable) so it is correct on any input order.
- Sorted storage: `insert_sorted` (binary-search insert, new
  entries for an existing name go AFTER the existing ones, so
  equal names keep insertion order).

### Boa surface (`#[cfg(feature = "js")]`)

- `HeadersData { headers, guard }` (`headers.rs:355`) + empty
  `Trace` / `Finalize` / `JsData` — moved from `bindings.rs`.
- `headers_ref` / `headers_mut` (`:371` / `:384`) take the
  `JsObject`, not the `BoaValue`: `BoaValue::as_object()` returns
  an OWNED handle, so a `Ref` borrowed from it cannot escape the
  caller's scope — call sites bind the object first (the first
  debug build caught this as E0515).
- `make_headers_object` (`:400`) — builds from raw pairs,
  normalizing into stored form (lowercase + sorted). Wire /
  response lists arrive in wire order; values are trusted here
  (the wire cannot carry CR / LF / NUL); the constructor path
  validates through `append_to_list` instead.
- `build_headers_proto` (`:430`) — `get` / `has` / `set` /
  `append` / `delete` / `getSetCookie` / `keys` / `values` /
  `entries` / `forEach` / `@@iterator`, plus
  `Symbol.toStringTag === "Headers"` as a non-writable /
  non-enumerable / configurable data property. `get` / `has`
  validate the name first (invalid name → `TypeError`, per the
  method steps — the old code did not). The mutators read
  `arg_string` BEFORE the downcast (a `toString` on an argument
  could run user code; no borrow is live yet), and `forEach`
  snapshots the sort-and-combine pairs BEFORE calling the
  callback (a re-entrant `set` during the callback would panic
  on the live `Ref` otherwise).
- Iteration (`:623` / `:654`) — the `url_search_params.rs`
  native-iterator pattern (shared pairs `Rc` + cursor + view 0
  keys / 1 values / 2 entries, iterator proto with `next()`),
  but the pairs are an immutable SNAPSHOT (`Rc<Vec<…>>`) of the
  sort-and-combine view at creation — WebIDL computes the value
  pairs when the iterator is created, so snapshot is correct,
  not a deviation.
- Constructor (`pairs_from_init` `:711`, `build_headers_constructor`
  `:787`) — guard `"none"`, `length` 0 (optional init — WebIDL),
  `ctor.prototype` ↔ `proto.constructor` linked (the
  `XMLSerializer` pattern, so `instanceof Headers` holds).
  Init forms: absent / `undefined` → empty; Headers instance →
  copy via its iteration view (WebIDL converts the iterable as a
  sequence of its sorted+combined pairs — a copy keeps one
  `"1, 2"` entry where the source had two, and keeps
  `set-cookie` values separate); array → sequence of exactly-2
  pairs (a non-pair element or a pair whose size is not 2 throws
  `TypeError`; members stringify via `to_string` — a `Symbol`
  throws `TypeError`, numbers become `"42"`); any other object →
  record of own string-keyed entries; a non-object (including
  `null`) throws `TypeError` (the `HeadersInit` union has no
  string member).
- `install_headers` (`:836`) — sets the global, called from
  `install_globals` right after `URLSearchParams` (the
  fetch-companions order).

### `bindings.rs` wiring only

- `HeadersData` / `this_headers` / `build_headers_proto` /
  `make_headers` moved out; `make_headers` (`bindings.rs:6640`)
  is now a delegate to `make_headers_object(…, Immutable, …)` with
  the same signature, so `build_response_object` is unchanged and
  every `response.headers` is `Immutable`.
- `install_globals`: proto built via
  `crate::headers::build_headers_proto` (`:10581`, stored in
  `__veyra_refs` as before); `crate::headers::install_headers`
  (`:11059`) after `install_url_search_params`.
- `read_init_headers` (`:7020`): a `Headers` instance is downcast
  FIRST and its list copied verbatim; the plain-object path is
  unchanged for records.

## §2. Gate construction

One script, `crates/veyra-bidi/tests/client/puppeteer-headers-bidi.mjs`,
run on BOTH drivers in a single `veyra both` process (the M165
shape): Puppeteer over BiDi owns the main tab, Playwright over CDP
attaches to that same tab, and every check runs its snippet via
both `page.evaluate` calls — a check passes only when BOTH drivers
agree. Local fixture in-script: `/blank` (page), `/plain` (header
`X-Plain: yes`), `/set-cookie` (two `Set-Cookie` headers),
`/echo-headers` (JSON of the request headers the server saw).

The 14 checks (plan §3, in order): (1) empty ctor + `instanceof`
+ toStringTag + `Headers.length` 0; (2) record init (lowercase
storage, sorted iteration); (3) sequence init combines duplicates;
(4) Headers-init copy is independent; (5) `set` replaces all;
(6) `append` combines; (7) `delete` removes all; (8) invalid name
→ `TypeError` (set / append / delete / get / ctor, `'Bad Name'`
and `''`); (9) invalid value → `TypeError` (value with `\n`);
(10) `response.headers` mutations throw `TypeError` naming
`immutable` (all three) + `Response.clone()` keeps the headers;
(11) `getSetCookie()` two separate values, `get('set-cookie')`
COMBINED (live-text rule, §4); (12) iteration sorted + combined,
`set-cookie` one entry per value (keys / values / entries /
for...of / forEach); (13) `fetch()` interop — the server sees
`x-test: yes` from a `Headers` init; (14) case normalization
end-to-end.

Every evaluate is total (try/catch inside the snippet, M157).
Summary JSON `{"ok","passed","failed"}` on stdout — the same
shape as the M165 gate, so the parent's driver greps
`"passed":14`. The script joins the `puppeteer-*.mjs` regression
glob (+1 → 233).

## §3. Gate results

Builder run, debug binary, 2026-12-05
(`~/workspace/m166-logs/gate-m166.log` / `.err`):

```
[headers] PASS 1 empty ctor + instanceof + toStringTag + length 0
[headers] PASS 2 record init lowercases + sorts
[headers] PASS 3 sequence init combines duplicates
[headers] PASS 4 Headers-init copy is independent
[headers] PASS 5 set replaces all values
[headers] PASS 6 append combines with comma-space
[headers] PASS 7 delete removes all
[headers] PASS 8 invalid name throws TypeError
[headers] PASS 9 invalid value throws TypeError
[headers] PASS 10 response.headers immutable + clone keeps headers
[headers] PASS 11 getSetCookie separate, get combines (live spec)
[headers] PASS 12 iteration sorted + combined, set-cookie per value
[headers] PASS 13 fetch sends Headers init
[headers] PASS 14 case normalization end-to-end
{"ok":true,"passed":14,"failed":[]}
```

**Gate 14/14, both drivers, exit 0, first run.** Smoke check
before the gate (`veyra js-eval`, debug binary) had already
shown the live-spec behavior directly:
`get('x-a')` → `"1, 2"`, toStringTag `"[object Headers]"`,
`instanceof` true, `Headers.length` 0,
`get('set-cookie')` → `"a=1, b=2"`,
`getSetCookie()` → `["a=1","b=2"]`,
iteration → `[["set-cookie","a=1"],["set-cookie","b=2"]]`.

Negctl vs the M165 binary is the PARENT's job (expected 0/14
per the plan — on M165 `new Headers()` is a `ReferenceError`).

## §4. Spec pinning — live Fetch Standard text (read 2026-12-05)

Source: https://fetch.spec.whatwg.org/ (crawled 2026-12-05 10:28
UTC), §2.2 (header lists) and §5.1 (Headers class). The two
load-bearing rules, quoted verbatim (the text extractor drops
method names in code spans, so the method names in brackets are
the builder's labels — the steps themselves are verbatim):

### §4.1 The `get` + `set-cookie` rule — the plan's premise was wrong

> To get a header name *name* from a header list *list*, run these
> steps. They return null or a header value.
>
> 1. If *list* does not contain *name*, then return null.
> 2. Return the values of all headers in *list* whose name is a
>    byte-case-insensitive match for *name*, separated from each
>    other by 0x2C 0x20, in order.

> The [get] method steps are:
>
> 1. If *name* is not a header name, then throw a `TypeError`.
> 2. Return the result of getting *name* from [this]'s header list.

There is NO set-cookie exception in `get` — neither in the "get
a header" algorithm nor in the `Headers.prototype.get` method
steps. `get('set-cookie')` COMBINES with `", "`, exactly like
every other name. The plan's §0.1.1 premise ("`get(name)`
combines — EXCEPT the spec treats `set-cookie` specially") is
WRONG, and per plan §4 ("If the live text says `get('set-cookie')`
combines after all, implement that and say so") the implementation
combines, the gate asserts the combined value (check 11:
`'a=1; Path=/, b=2; Path=/'`), and the unit test
`headers_get_combines_set_cookie_rule` pins it. `getSetCookie()`
exists because combining `set-cookie` is lossy/ambiguous (cookie
values contain commas, e.g. `Expires` dates) — it returns the raw
values separately, it does not change what `get` returns.

### §4.2 The iterator combine rule — where the exception actually lives

> To sort and combine a header list *list*, run these steps. They
> return a header list.
>
> 1. Let *headers* be a header list.
> 2. Let *names* be the result of convert header names to a
>    sorted-lowercase set with all the names of the headers in
>    *list*.
> 3. For each *name* of *names*:
>    1. If *name* is ``set-cookie``, then:
>       1. Let *values* be a list of all values of headers in
>          *list* whose name is a byte-case-insensitive match
>          for *name*, in order.
>       2. For each *value* of *values*:
>          1. Append (*name*, *value*) to *headers*.
>    2. Otherwise:
>       1. Let *value* be the result of getting *name* from *list*.
>       2. Assert: *value* is non-null.
>       3. Append (*name*, *value*) to *headers*.
> 4. Return *headers*.

> The [iterable] value pairs to iterate over are the return value
> of running sort and combine with [this]'s header list.

The set-cookie exception lives ONLY in sort-and-combine, i.e.
iteration: `set-cookie` yields one entry per value, everything
else yields one entry with the combined value, names sorted
lowercase. Implemented exactly so (`sort_and_combine`,
`headers.rs:293`); gate check 12 and unit test
`headers_iteration_sorted` pin it.

### §4.3 Other pinned facts (verified against the same live text)

- IDL (§5.1): `typedef (sequence<sequence<ByteString>> or
  record<ByteString, ByteString>) HeadersInit;` —
  `[Exposed=(Window,Worker)] interface Headers {
  constructor(optional HeadersInit init); undefined
  append(ByteString name, ByteString value); undefined
  delete(ByteString name); ByteString? get(ByteString name);
  sequence<ByteString> getSetCookie(); boolean has(ByteString
  name); undefined set(ByteString name, ByteString value);
  iterable<ByteString, ByteString>; };` — constructor `length`
  0 (optional arg), confirmed by the smoke check.
- Validate (§5.1): "If *name* is not a header name or *value*
  is not a header value, then throw a `TypeError`. If *headers*'s
  guard is "`immutable`", then throw a `TypeError`." — invalid
  name/value throws before the guard is consulted, so an
  immutable Headers given an invalid name throws the invalid-name
  error, not the guard error (order preserved in `check_mutation`).
- Header name (§2.2): "a byte sequence that matches the
  field-name token production". Header value (§2.2): "Has no
  leading or trailing HTTP tab or space bytes. Contains no 0x00
  (NUL) or HTTP newline bytes." Normalize (§2.2): "remove any
  leading and trailing HTTP whitespace bytes" — HTTP whitespace
  is LF / CR / TAB / SP (U+000C form feed is NOT included).
- Append (§5.1): "Normalize *value*. If validating (*name*,
  *value*) for *headers* returns false, then return. … Append
  (*name*, *value*) to *headers*'s header list." Set (§5.1):
  same normalize + validate, then "Set (*name*, *value*) in
  [this]'s header list." Delete (§5.1): "If validating (*name*,
  ``) for [this] returns false, then return. … Delete *name*
  from [this]'s header list." Fill (§5.1): sequence → "If
  *header*'s size is not 2, then throw a `TypeError`. Append
  (*header*[0], *header*[1]) to *headers*."; otherwise record →
  "for each *key* → *value* of *object*, append (*key*, *value*)
  to *headers*." Constructor steps: "Set [this]'s guard to
  "`none`". If *init* is given, then fill [this] with *init*."
- `getSetCookie()` (§5.1 summary): "Returns a list of the values
  for all headers whose name is ``Set-Cookie``." (The method-steps
  block itself was dropped by the page-text extractor — the IDL
  return type `sequence<ByteString>` + the summary + the
  sort-and-combine rule jointly pin the behavior: one entry per
  value, in order, never combined.)
- Storage casing: the spec's list PRESERVES the first-seen casing
  ("If *list* contains *name*, then set *name* to the first such
  header's name. This reuses the casing of the name of the header
  already in *list*") — the plan pins lowercase storage instead.
  Observably equivalent in scope: `get` / `has` are
  case-insensitive and sort-and-combine lowercases for iteration,
  so no in-scope API can observe the stored casing. (A future
  `Response`/`Request` constructor reusing the same list keeps
  the same property.)

## §5. Deviations, defects, follow-ups

- **D1 — `is_valid_token` relocated (deviation from plan §2's
  file list).** The plan says token validation "lives ONLY in
  `xhr_bindings.rs:186` — reuse it; do not write a second one".
  The function moved verbatim to `headers.rs:67` — still exactly
  ONE implementation; `xhr_bindings.rs` (`:79`) and
  `ws_bindings.rs` (`:81`) now import it from `crate::headers`.
  The move is forced by the pinned stub +9: the header core must
  be js-ungated so its tests run in the stub battery, and
  `xhr_bindings` is js-gated (it does not exist in a stub build).
  No XHR behavior changes — the two `setRequestHeader` /
  `open()` call sites and the WS subprotocol site call the same
  function.
- **D2 — Non-Array iterables as constructor init.** The sequence
  path handles arrays only (`obj.is_array()`). A `Set` of pairs
  or a generator init falls through to the record path and yields
  an empty list, where WebIDL would convert the iterable as a
  sequence. No gate covers it; the common forms (array, record,
  Headers) are all pinned. Follow-up: iterate via `@@iterator`
  in `pairs_from_init` (`headers.rs:711`).
- **D3 — `Request` / `RequestNoCors` / `Response` guard arms
  return `Allow`.** `check_mutation` (`headers.rs:151`) does not
  implement the forbidden-name silent-drop for those guards: no
  code path constructs them yet (item 14), and the forbidden-name
  check lives in `cors.rs`, which is js-gated while this core is
  not. Item 14 wires the forbidden check as a one-line arm;
  the enum exists so that wiring is not a refactor. Behaviorally
  identical today (the arms are unreachable).
- **Workers: `Headers` is NOT in worker realms.** Workers have
  their own curated install (`install_worker_globals`,
  `worker_bindings.rs:895`) — `URL`, `Event`, `crypto`, timers,
  `XMLSerializer` (M139), but no fetch companions and no
  `Headers`. That matches the plan §4 ruling: worker `Headers`
  belongs with item 16 (worker `navigator`), not here. The gate
  does not cover workers. (Note the IDL says
  `[Exposed=(Window,Worker)]` — the worker half is the
  follow-up.)
- **Record init uses `own_property_keys` (shared approximation).**
  Like `read_init_headers` and `pairs_from_init` in
  `url_search_params.rs`, the record path walks all own string
  keys without filtering non-enumerable ones; WebIDL record
  conversion uses enumerable own properties only. A record with
  a non-enumerable key would gain a header Chrome would not
  set. Same approximation as the existing code; not
  M166-specific.
- **`null` init throws `TypeError`.** `new Headers(null)` is a
  `TypeError` (the `HeadersInit` union has no string member, so
  WebIDL conversion of `null` fails). Deliberate, spec-shaped;
  not gate-pinned (the plan only pins absent → empty).
- **`get` / `has` now validate the name.** The old `get` returned
  the first match (or null) for any name, including invalid ones;
  the spec's method steps throw `TypeError` for a non-header
  name. `get('Bad Name')` / `has('')` now throw. This is a
  behavior change to the two pre-existing methods — it is the
  spec behavior, and gate check 8 pins it. `get` also changed
  from first-match to combined (`"1, 2"`) per §4.1 — the plan
  pinned this (§1: "`get` joins with `\", \"`").
- **No other deviations.** No engine-api / devtools / bidi
  changes, no CDP methods, no XHR behavior changes, no
  `Request` / `Response` constructors (item 14).

## §6. Acceptance tally (builder-measured)

- Gate: **14/14** (both drivers, one script, debug binary —
  `~/workspace/m166-logs/gate-m166.log`). Negctl: PARENT's job
  (expected 0/14 vs M165).
- Unit tests: **9/9** named in the plan, all pure-Rust (run in
  the stub battery too):
  `headers_ctor_init_forms`, `headers_set_replaces_append_combines`,
  `headers_delete_removes_all`, `headers_invalid_name_throws`,
  `headers_invalid_value_throws`, `headers_immutable_guard_throws`,
  `headers_get_combines_set_cookie_rule`, `headers_iteration_sorted`,
  `headers_fetch_init_accepts_headers_instance`
  (`headers.rs:867–1094`; `cargo test -p veyra-js --lib headers`
  → 9/9 in `~/workspace/m166-logs/unit-headers.log`). The Boa
  surface (real JS init forms, the live guard, the `fetch()`
  downcast) is pinned by the gate, not the unit tests — the unit
  tests pin the pure core the Boa layer delegates to.
- Binaries: `~/workspace/m166-logs/veyra-debug-m166` /
  `veyra-release-m166`, shas in `binary-shas.txt`:
  debug `4437498f945de3a08f1ae9e0858ecd6c7c80e04f834ef7d9a77f1d774dee12df`,
  release `9d2d0972129007234c92c31e48d35bf17248ef8895293d5774717b58324724ae`.
  (Builder build: debug exit 0, release exit 0.)
- **Stale-debug-binary catch (builder verification, 2026-12-05
  18:0x WIB):** the first saved debug binary (`7fd21339…`,
  from the 10:39:55 UTC debug build) predated the last
  `headers.rs` edit (10:40:03 UTC — the `#[allow(dead_code)]`
  attributes, which also cut the veyra-js warning count 9 → 7),
  so the first gate run (10:41:43 UTC, 14/14) ran a debug binary
  that did not contain the final source. The verification
  driver's phase-1 rebuild caught it: the fresh debug rebuild
  hashed `4437498f…`, not `7fd21339…`, while the release rebuild
  reproduced `9d2d0972…` exactly (release was built after the
  edit). Fix: the gate was re-run against the fresh debug binary
  — **14/14, exit 0** (`gate-m166-rerun.log`) — the canonical
  debug binary was re-saved as `4437498f…`, and the driver phase
  1 was patched to the M165 pattern (rebuild proves compilation,
  then `restore_bins` restores the saved binaries; a debug
  rebuild is not byte-stable under incremental codegen, so it is
  never compared byte-for-byte).
- Battery / regressions / raw / Gate 3 / jscompat / lib / matrix /
  CDP — MEASURED, builder verification driver
  (`~/workspace/m166-logs-v/run-verification.sh`, 10 phases, ALL
  DONE 2026-12-05 12:49:40 UTC; tally in
  `~/workspace/m166-logs-v/verification-tally.txt`):
  battery **default 1860 / realtext 1881 / nodefault 1861 / stub 75**,
  TND **104/47** (failed set identical to the canonical 47 —
  `tnd-failed-m166.txt` diffs clean), fuzz **2000/2000** slowest
  3,162 µs (#1010), M11 style + geometry ✓✓, cross-check **5781**
  as-run. Default is 1860 not 1861 for exactly one test: the
  known `m12_probe_layouts_stay_out_of_phases` flake fired in
  the default phase (and in the first workspace-lib run) —
  isolated re-run **1/1 ok** (`m12-isolated-rerun.log`), so the
  flake-free numbers are default **1861**, cross-check **5782**,
  workspace lib **961/0**. (Plan §5's cross-check target 5773
  was short by 9: four phases gain +9, not three — 5746+36 =
  5782.) Regressions **233/233**, raw **17/17**,
  Gate 3 **23/23**, jscompat **80/0/0** BiDi + **80/0/0** CDP +
  **6/6** cross-path, lib veyra-js **318/318**, workspace --lib
  **961/0** (clean re-run; the first run was 960 + the m12 flake
  — the driver phase 9 now sums FAILED lines too and accepts
  exactly that flake), matrix **191 rows / VERIFIED 81**, CDP
  **92 methods / 16 domains**, gates-prev M153 **44/44** + M163
  **13/13** + M164 (raw **12** + Puppeteer **2**) + M165 **10/10**.
  Every plan §5 target met (default/cross-check modulo the one
  proven flake). The driver itself survived one VM restart
  (~11:29 UTC, killed mid-realtext): relaunched from the live
  session, resumed at the unfinished battery phase; the
  battery-progress file was truncated before the relaunch so the
  tally is a single clean run.

## §7. Parent verification (2026-12-05)

Parent driver: `~/workspace/m166-logs-v2/run-verification.sh` (11 phases,
all `phase-*.done`, zero `.failed`). The driver was launched from the
parent's live session (`setsid nohup`, PPID 1, 20:01 WIB); a VM restart
~20:32 killed it mid-battery (realtext, first run: default exit 0, then
dead). The watchdog tick 20:35 ran the driver in the FOREGROUND to
completion (~46 min, exit 0, ALL PHASES DONE 14:23:43 UTC = 21:23:43 WIB)
and — per the fixed M165 design — did NOT delete itself: it reported the
tally and kept ticking. This handoff is the proof the fix works: the
parent was woken by the watchdog, not by El asking.

**Verdict: PASS.**

### §7.1 Parent tallies (own runs, second complete run)

- Build: parent rebuild (touch-forced, genuine recompile) reproduced BOTH
  builder shas EXACTLY — debug `4437498f…`, release `9d2d0972…`. The
  builder's "debug rebuilds are not byte-stable" claim (§6) is REFUTED
  for this change: with a real rebuild from the current source, both
  binaries are byte-identical to the saved ones. (The stale-binary
  incident itself was real and the save+rebuild discipline that caught it
  stands; only the byte-stability generalization is wrong.)
- Gate **14/14** (both drivers, one script, parent's fresh binaries);
  negctl vs the M165 binary **0/14** — all 14 fail, exactly as the plan
  expects (no `Headers` global on M165; check 10's guard-`TypeError`
  message assertion keeps it from passing vacuously on the old binary's
  "not a function" `TypeError`).
- Gates-prev: M153 44/44, M163 13/13, M164 raw steps 12 + Puppeteer
  steps 2, M165 10/10.
- Battery (parent sums from the logs): default **1860/1** — the single
  failure is exactly the known `m12_probe_layouts_stay_out_of_phases`
  flake (parent isolated re-run 1/1 ok) → flake-free **1861**;
  realtext **1881/0**, nodefault **1861/0**, stub **75/0**; TND
  **104/47**, failed set byte-identical to the canonical 47 (diff empty
  both ways); fuzz **2000/2000**, 0 panics, slowest **757 µs** (#1710,
  parent-measured — builder 3,162 µs; timing varies, the count is the
  gate); M11 style + geometry ✓✓ (both exit 0, hashes asserted inside
  the tests). Cross-check **5782** flake-free (5781 as-run) =
  1861+1881+1861+75+104.
- Regressions **233/233**, raw **17/17**, Gate 3 **23/23**, jscompat
  **80/0/0** BiDi + **80/0/0** CDP + **6/6** cross-path, zero deferred.
- Lib: `veyra-js` **318/318**, workspace `--lib` **961/0** clean (the m12
  flake did not fire in the lib run this time). Matrix **191 rows /
  VERIFIED 81** (the Headers row —
  "`Headers` — `set`/`append`/`delete` + constructor (M166)" — is
  VERIFIED). CDP **92 methods / 16 domains**, unchanged.
- Every plan §5 target met (default/cross-check modulo the one proven
  flake).

### §7.2 Adjudications

1. **Live-text correction ACCEPTED.** The plan's §0.1.1 premise was
   wrong — `get('set-cookie')` COMBINES (eval §4.1 quotes the live
   text verbatim; there is no set-cookie exception in `get`). The
   builder implemented the live text, not the plan, and gate check 11
   + unit test `headers_get_combines_set_cookie_rule` pin it. The
   parent code-read confirms: `get_from_list` (`headers.rs:250`)
   combines all values including `set-cookie`, with a NOTE citing the
   live-text rule. This is the M140 mechanism working as designed —
   the plan told the builder to check the live text, and the live text
   won. The plan's premise is corrected on the record here and on the
   dashboard (issue 69).
2. **D1 ACCEPTED.** `is_valid_token` lives exactly once, in
   `headers.rs:67`; `xhr_bindings.rs:79` and `ws_bindings.rs:81`
   import it (parent grep confirms no second copy). The move was
   forced by the pinned stub +9 (the core must be js-ungated); no XHR
   behavior changes — the same function at the same call sites.
3. **D2 ACCEPTED as a follow-up.** Non-Array iterable init falls
   through to the record path (parent code-read: `pairs_from_init`,
   `headers.rs:723`, `obj.is_array()` gates the sequence path). The
   common forms (array, record, Headers) are all gate-pinned; a `Set`
   / generator init silently yielding an empty list is a real (small)
   deviation. Follow-up: iterate via `@@iterator` in `pairs_from_init`.
   Recorded on the dashboard (issue 70).
4. **D3 ACCEPTED.** The `Request` / `RequestNoCors` / `Response` guard
   arms return `Allow` (parent code-read: `check_mutation`,
   `headers.rs:151`). The arms are unreachable — no code path
   constructs those guards yet (item 14) — and the forbidden-name
   check lives in js-gated `cors.rs`, which this ungated core cannot
   call. Item 14 wires the forbidden check as a one-line arm; the
   enum exists so that wiring is not a refactor. Behaviorally
   identical today.
5. **Workers excluded ACCEPTED** (per plan §4). Workers have their own
   curated install (`install_worker_globals`) with no fetch companions
   and no `Headers`. The IDL says `[Exposed=(Window,Worker)]` — the
   worker half is a follow-up belonging with item 16 (worker
   `navigator`), not here. The gate does not cover workers.
6. **Validation order CONFIRMED.** `check_mutation` validates the name
   and value BEFORE consulting the guard (parent code-read) — so an
   immutable Headers given an invalid name throws the invalid-name
   error, not the guard error, exactly as §4.3 pins. The guard message
   names `immutable` ("Cannot mutate Headers with immutable guard
   (response headers are read-only)"), and the unit test asserts the
   message contains `immutable`.
7. **Plan §5 cross-check target 5773 was the PARENT's arithmetic error**
   (forgot the stub +9: four phases gain +9, 5746+36 = 5782, not
   5773). The builder's numbers are self-consistent; the parent
   re-verified the arithmetic from the logs. Corrected on the record
   here and on the dashboard (issue 72). Not a builder error.
8. **Stale-debug-binary incident: CLOSED, with a correction.** The
   builder caught it (phase-1 rebuild), re-ran the gate 14/14 on the
   fresh binary, and re-saved the canonical debug binary. The
   parent's own phase-1 rebuild reproduced BOTH shas exactly — which
   additionally refutes the "debug rebuilds are not byte-stable"
   generalization in §6. What stands: save binaries at every boundary
   + rebuild to catch staleness (this incident is the proof the
   discipline earns its keep).

### §7.3 Process record

- VM restart ~20:32 killed the parent driver mid-battery. The watchdog
  (fixed design: stays alive until `done-report-sent`) ran the driver in
  the foreground from its 20:35 tick to completion and reported the
  tally. **First proof the M165 post-tally-wakeup fix works end to
  end.** The remaining gap is closed by this report itself: the parent
  creates the `done-report-sent` marker when the DONE report is sent,
  and the watchdog deletes itself on the next tick.
- The builder's verification driver lived in `~/workspace/m166-logs-v`
  — the dir the parent's own verification conventionally uses. The
  parent used `~/workspace/m166-logs-v2/` instead to keep its evidence
  independent. Convention going forward: if the builder occupies
  `-logs-v`, the parent takes `-v2` (same as the fix-round rule).
- No harness false-FAILEDs this milestone. The M165 driver lessons
  (absolute paths, grep the shape the script prints) held.

### §7.4 Follow-ups carried

D2 (non-Array iterable init → `@@iterator` in `pairs_from_init`);
worker `Headers` (item 16); `Request` / `Response` guard arms (item 14);
record-init non-enumerable approximation (same as the existing
`read_init_headers` / `url_search_params` code — not M166-specific);
`new Headers(null)` → `TypeError` (spec-shaped, deliberate, unpinned —
the plan only pins absent → empty). The M166 audit finding on the
dashboard (issue 68, `fetch init.headers` ignoring `Headers` instances)
is closed by this milestone — flip it to Selesai at wrap-up.

### §7.5 Probe tallies (inside the 233/233 regression run)

Modern probe (36 sites): **34/36 goto-ok on BOTH drivers**. The 2
failures on each are TLS certificate rejections, site-side — `acid3`
(cert invalid) and `uitestingplayground.com` (its cert is only valid
for `*.azurewebsites.net` names, not the site's own name); plain curl
from the sandbox fails both sites too (000). A TLS-strict client
rejecting those certs is correct behavior, not an engine failure — the
same class as the `expired.badssl.com` correct-rejection already pinned
in the probe table. Old probe: **2/3** (Wikipedia goto timed out at
10 s — the known slow-goto flake, goto-DCL alone runs 9.6–10.8 s;
the 30 s budget applies to the Wikipedia gate, not this probe script).
