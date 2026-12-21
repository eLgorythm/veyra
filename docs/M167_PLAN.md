# M167 PLAN — `bodyUsed` tracking (chain item 11)

El picked item 11 on 2026-12-05 21:43 WIB ("Gas item 11 dulu (bodyUsed)") over
document.write Tier 2. Chain item 11 of 25. Tier 2 stays a separate follow-up.

## §0. Parent audit (2026-12-05, code-read, repo `~/workspace/veyra`)

### §0.1 `bodyUsed` does not exist
Zero hits for `bodyUsed` / `body_used` in `crates/` — only one comment,
in the M152 `clone()` comment (`bindings.rs:6694`): "No `bodyUsed` / `body`
property is added here."

### §0.2 The Response surface today
- `ResponseData` (`crates/veyra-js/src/bindings.rs:379-397`): `body: Vec<u8>`,
  `status`, `url`, `response_type`, `redirected`, `headers`. Its `Trace`
  impl is EMPTY (`custom_trace!(this, _mark, {})`, `:400-402`) — adding a
  field that holds no `Gc` (e.g. `Cell<bool>`) keeps it sound.
- `build_response_proto` (`:6657`): `text()` / `json()` / `clone()` methods.
  `text()` / `json()` read `this_response_body(this)` (`:6401`), which
  clones the bytes and NEVER consumes — both can be called repeatedly and
  always succeed.
- `clone()` (M152, `:6694-6730`): copies the body bytes. Its comment records
  the deviation explicitly: "Veyra has NO body-used tracking (M83) —
  `text()` / `json()` never consume the body — so `clone()` NEVER throws
  for a used body here, where the spec's method steps throw when 'this is
  unusable'. The gate asserts the Veyra behavior (clone after `text()`
  still works; the original stays readable after `clone()`); the deviation
  is recorded in the M152 eval." **M167 closes that recorded deviation —
  the M152 gate expectation flips (see §2.6).**
- `build_response_object` (`:6757`): constructs `ResponseData` + defines
  per-object data props `ok` / `status` / `statusText` / `url` / `type` /
  `redirected` / `headers`. No `bodyUsed`.

### §0.3 Exactly two construction sites — both funnel through one function
- `make_response` (`:6840`, fetch completion; Cors / Basic / Opaque
  tainting) and `clone()` (`:6710`) — both call `build_response_object`.
  So a `used` flag added to `ResponseData` starts `false` everywhere by
  construction; no third site can smuggle in a used response.

### §0.4 No `Request`, no `body` stream, no other consume paths
- No `Response` / `Request` global at all (grep `"Response"` in
  `crates/veyra-js/src/*.rs` = 0 constructor hits; `new Response()` does
  not exist — item 14). So `bodyUsed` is **Response-only** in this
  milestone.
- No `body` (ReadableStream) property, no `arrayBuffer()` / `blob()` /
  `formData()` / `bytes()` / `textStream()` on Response (item 14 /
  unqueued). The only consume paths today are `text()` and `json()`.
- `define_accessor` (`bindings.rs:496`) works on any `JsObject` including
  protos (enumerable + configurable, get-only when `set=None`) — the
  vehicle for the `bodyUsed` getter.
- `runtime.rs:6938` (Rust test) calls `clone()` BEFORE any `text()` and
  reads `text()` on the original + clones — still valid under M167 (clone
  does not disturb the original). Verify it still passes; do NOT change it.

### §0.5 The null-body nuance (decides the data model)
Spec consume-body step 5: a NULL body resolves with empty bytes WITHOUT
disturbing — so `text()` on a null-body response leaves `bodyUsed` false.
Veyra's `make_response` Opaque arm passes `Vec::new()` for the body, and
`Vec<u8>` cannot distinguish null from empty. Decision: model the body as
`Option<Vec<u8>>` (`None` = null body). Opaque → `None`; Basic / Cors →
`Some(body)`. A non-null EMPTY body (`Some(vec![])`, e.g. a 0-byte fetch)
still marks used on consume — that is the spec-correct distinction.

## §1. Scope

IN:
- `bodyUsed` getter on the Response prototype (get-only accessor).
- `text()` / `json()` consume: first call marks used and resolves/rejects
  as today; a second consume rejects with `TypeError`.
- `clone()` throws `TypeError` (synchronously) when the body is used.
- The `Option<Vec<u8>>` body model + the null-body rule (§0.5).
- Pure-Rust unit tests for the consume helper (§2.2).
- New gate (§3), negctl vs the M166 binary, matrix row (§5).

OUT (follow-ups, §7): `Request` + `bodyUsed` on Request (item 14); the
`body` ReadableStream getter (needs a streams milestone, unqueued);
`arrayBuffer()` / `blob()` / `formData()` / `bytes()` / `textStream()`
(item 14 / unqueued); `new Response()` + statics (item 14); workers
(`Response` does not exist in worker realms — same as M166).

## §2. Design

### §2.1 State — `ResponseData`
- `body: Option<Vec<u8>>` (was `Vec<u8>`), plus `used: Cell<bool>`
  (default `false`). `Trace` stays empty — `Cell<bool>` holds no `Gc`.
- `build_response_object` takes `body: Option<Vec<u8>>`.
- `make_response`: Opaque arm → `None`; Cors / Basic arms → `Some(body)`.
- `clone()` clones the `Option`; the clone's `used` is fresh `false`.

### §2.2 The consume helper (pure Rust, unit-testable, no Boa)
```rust
// Returns the body bytes, marking the body used — EXCEPT a null body,
// which resolves empty WITHOUT marking (spec consume-body step 5).
fn try_consume(data: &ResponseData) -> Result<Vec<u8>, String> {
    if data.used.get() { return Err("Response body already used".into()); }
    match &data.body {
        None => Ok(Vec::new()),
        Some(bytes) => { data.used.set(true); Ok(bytes.clone()) }
    }
}
```
- Unit tests (+3, in the js-gated suite — see §5 for the count delta):
  fresh → `Ok` + marks used; second call → `Err`; `None` body → `Ok`
  empty + stays unused.
- `this_response_body` (`:6401`) is used ONLY by `text()` / `json()` —
  delete it and call the helper instead (verify the caller list first;
  if anything else uses it, say so in the eval).

### §2.3 The `bodyUsed` getter
- In `build_response_proto`, `define_accessor(&proto, "bodyUsed",
  Some(get), None, ctx)` — `get` downcasts `ResponseData` and returns
  `used.get()` as a boolean. Follow the existing accessor-getter pattern
  in the file (cf. the proto accessors around `:5991`).
- Get-only: assigning `r.bodyUsed = true` must not stick (gate check 3).

### §2.4 `text()` / `json()`
- Call `try_consume` FIRST. On `Err`, `promise_reject` with a `TypeError`
  whose message is exactly `"Response body already used"` (Veyra-style
  message, cf. the `Headers:` messages; the gate asserts the type AND
  that the message contains `"already used"`).
- On `Ok`, keep today's behavior: `text()` decodes lossy UTF-8 and
  resolves; `json()` runs `JSON.parse` and resolves/rejects as today.
- NOTE: `json()` on invalid JSON rejects with the `SyntaxError` from
  `JSON.parse` — AND the body is already marked used (consume happens
  before parsing, per the consume-body algorithm: `successSteps` runs the
  converter AFTER fully-read disturbs the stream). Gate check 10 pins
  both halves.

### §2.5 `clone()`
- If `used` → throw `TypeError` SYNCHRONOUSLY (same message,
  `"Response body already used"`). `clone()` is a sync method — no
  promise involved. Otherwise copy exactly as today.

### §2.6 The M152 gate expectation flips — deliberately
- Find the check in `puppeteer-cors-fetch-bidi.mjs` (and
  `playwright-cors-fetch.mjs` if it carries the same one) that asserts
  clone-after-`text()` WORKS. Flip it to expect the `TypeError` throw.
  This is a deliberate expectation update (M165 D6 pattern), recorded in
  the eval §5 with the reason — NOT a silent edit. The flipped check
  keeps its count; the regression total grows only by the NEW gate (§5).

## §3. Gate — new `crates/veyra-bidi/tests/client/puppeteer-bodyused-bidi.mjs`
One `veyra both` process, M166 shape (14 checks, both drivers). Fixture:
follow the M166 gate's local-server pattern — a same-origin server with a
text endpoint + a JSON endpoint + an invalid-JSON endpoint, and a
cross-origin `no-cors` endpoint for the opaque check. EVERY `evaluate`
total (try/catch) — M157 lesson.

1. Fresh response: `bodyUsed === false`.
2. `'bodyUsed' in r` and `typeof r.bodyUsed === 'boolean'`.
3. `r.bodyUsed = true` does not stick (still `false` after assignment).
4. `text()` resolves with the body AND `bodyUsed` is `true` after.
5. `text()` twice → the second rejects with `TypeError` (message
   contains `"already used"`).
6. `json()` after `text()` → rejects `TypeError`.
7. `json()` resolves on a JSON body AND `bodyUsed` is `true` after.
8. `json()` twice → the second rejects `TypeError`.
9. `text()` after `json()` → rejects `TypeError`.
10. `json()` on invalid JSON → rejects with `SyntaxError` (NOT
    `TypeError`) AND `bodyUsed` is `true` after.
11. `clone()` before consume works; clone's `bodyUsed` is `false`;
    original's `bodyUsed` is still `false`; `text()` on the original
    still resolves.
12. `text()` on the clone resolves; the ORIGINAL's `bodyUsed` is still
    `false` (clone independence).
13. `clone()` after `text()` → throws `TypeError` synchronously.
14. Opaque response (`fetch` cross-origin `no-cors`): `text()` resolves
    `""` AND `bodyUsed` stays `false` (null-body rule, §0.5); `clone()`
    on the opaque response works.

Negctl: run the same gate against the M166 binary — expect **0/14**
(no `bodyUsed` property; `text()` twice both succeed; clone after
`text()` works). Every check must fail there; a check that passes on
M166 is not discriminating and must be rewritten.

## §4. Live Fetch Standard text (read 2026-12-05 14:45 UTC, fetch.spec.whatwg.org)
Quoted verbatim; if the live text contradicts this plan anywhere, the
LIVE TEXT WINS (M140/M166 pattern — record the correction in eval §4).

- §5.3, "unusable": "An object including the `Body` interface mixin is
  said to be *unusable* if its body is non-null and its body's stream is
  disturbed or locked."
- §5.3, `bodyUsed` getter: "The `bodyUsed` getter steps are to return
  true if this's body is non-null and this's body's stream is disturbed;
  otherwise false."
- §5.3, consume body: "1. If object is unusable, then return a promise
  rejected with a `TypeError`." … "5. If object's body is null, then run
  successSteps with an empty byte sequence." (step 6, non-null: fully
  read the body — that is what disturbs the stream.)
- §5.3, `text()`: "The `text()` method steps are to return the result of
  running consume body with this and UTF-8 decode." (`json()` is consume
  body + JSON-parse; the parse runs inside `successSteps`, i.e. AFTER the
  stream is disturbed — hence check 10.)
- §2.2.6, clone a response: "3. If response's body is non-null, then set
  newResponse's body to the result of cloning response's body."
- `Response.clone()` method steps throw a `TypeError` when "this is
  unusable" (M152 eval; the same step 1 as `Request.clone()` §5.4).
  BUILDER: confirm the `Response.clone()` method steps in the live text
  before implementing — if they differ from this plan, follow the text
  and record the correction in eval §4.

Veyra model note (for eval §4): Veyra has no `ReadableStream`, so there
is no "locked" state — "disturbed" is exactly the `used` flag, and
"unusable" collapses to `used`. The `Option` body models the spec's
"body (null or a body)".

## §5. Targets (M166 parent-verified baselines)
- Gate **14/14** both drivers; negctl **0/14** vs the M166 binary.
- Battery: default **1864**, realtext **1884**, nodefault **1864**, stub
  **75** (the +3 is the §2.2 unit tests, js-gated — they do NOT run in
  stub). TND **104/47** (failed set must equal the canonical 47 exactly).
  Cross-check **5791** (= 1864+1884+1864+75+104). If the builder places
  the unit tests anywhere else, the eval must account for the delta
  explicitly — the arithmetic must close, as in M166.
- Regressions **233 → 234** (new gate +1; the flipped M152 check keeps
  its count). Raw **17/17**, Gate 3 **23/23**, jscompat **80/0/0** BiDi +
  **80/0/0** CDP + **6/6** cross-path, zero deferred.
- Lib: `veyra-js` **318 → 321**, workspace `--lib` **961 → 964**.
- Matrix **191 → 192** rows, VERIFIED **81 → 82** (new `bodyUsed` row).
- CDP **92 methods / 16 domains**, unchanged.
- Binaries in `~/workspace/m167-logs/`, `binary-shas.txt` with debug +
  release shas. Save a copy of each binary at the boundary even if a
  phase is zero-change; the phase-1 rebuild must prove compilation
  (M166 lesson: `touch` the edited source before each build — cargo
  silently no-ops a rebuild when the binary was clobbered).

## §6. Verification notes (for the parent — not the builder)
- Parent log dir: `~/workspace/m167-logs-v/` (builder uses `m167-logs/`;
  if the builder occupies `-logs-v`, the parent takes `-v2` — M166
  convention). Copy ALL suite drivers, update `L=` in EVERY one, diff
  against the M166 parent drivers before the first run. `mkdir -p` the
  log dir BEFORE redirecting anything into it.
- `cargo build --offline` (debug + release) before gates; the release
  sha MUST reproduce the builder's saved release sha; a debug mismatch
  is recorded, not failed (M166: both reproduced exactly — the
  byte-stability claim is refuted, but the compare stays).
- Negctl baseline: the M166 binaries in `~/workspace/m166-logs/`
  (debug `4437498f…`, release `9d2d0972…`).
- Battery tally method: sum per-crate `test result:` lines; TND failed
  set diffed against `~/workspace/m160-logs-v/tnd-expected-failures.txt`.
  The m12 flake (`layout::tests::m12_probe_layouts_stay_out_of_phases`)
  is known — isolated re-run 1/1 before calling it a flake.
- Watchdog: one cron, 15m, goal-owned, owns ALL phases through the DONE
  report; stays alive until `done-report-sent` exists (M166 design,
  PROVEN); the tick runs the driver in the FOREGROUND only, never a
  background launch.

## §7. Follow-ups (not this milestone)
- `body` ReadableStream getter (needs a streams milestone — unqueued).
- `arrayBuffer()` / `blob()` / `formData()` / `bytes()` / `textStream()`
  (item 14 / unqueued). `textStream()` is new in Chrome 151.
- `Request` + `bodyUsed` on Request (item 14).
- `new Response()` + `Response.error()` / `redirect()` / `json()`
  (item 14).
