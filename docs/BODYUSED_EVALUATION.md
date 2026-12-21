# M167 EVALUATION — `bodyUsed` tracking (chain item 11)

El picked item 11 on 2026-12-05 21:43 WIB ("Gas item 11 dulu (bodyUsed)")
over document.write Tier 2. Chain item 11 of 25. Tier 2 stays a separate
follow-up.

## §0. Audit verification (builder, 2026-12-05)

The plan §0 audit was verified against the code before implementing:

- **§0.1 — `bodyUsed` absent.** Zero hits for `bodyUsed` /
  `body_used` in `crates/` (only the M152 comment in `bindings.rs`
  noting no `bodyUsed` / `body` property was added). Confirmed.
- **§0.2 — Response surface.** `ResponseData` (`bindings.rs:384`)
  held `body: Vec<u8>`; `text()` / `json()` read it via
  `this_response_body` (`:6401`) and never consumed; `clone()`
  (`:6694`) copied the bytes and never threw. Confirmed — and the
  M152 comment's claim ("`clone()` NEVER throws for a used body")
  is now rewritten by this milestone (see §1).
- **§0.3 — Two construction sites.** `make_response` (`:6842`)
  and `clone()` both funnel through `build_response_object`
  (`:6757`). Confirmed — the `used` flag starts `false`
  everywhere by construction; no third site exists.
- **§0.4 — No Request / no `body` stream.** No `Response` /
  `Request` global; no `arrayBuffer()` / `blob()` /
  `formData()` / `bytes()` / `textStream()`. The only consume
  paths are `text()` and `json()`. Confirmed.
- **§0.5 — Null-body nuance.** The Opaque arm passed
  `Vec::new()` — indistinguishable from an empty body.
  `Option<Vec<u8>>` models it (`None` = null body), per the
  plan. Confirmed as the deciding design point.

One plan premise was WRONG — plan §2.6 (see §5.1): no gate
check in either cors-fetch gate asserts clone-after-`text()`
works. The M152 gate's R4 clones BEFORE `text()`; the
"clone after `text()` still works" claim lived only in the
`runtime.rs` test doc comment (and loosely in the M152 eval
§5.2 wording). No gate flip was needed — or made.

## §1. Design as built

### State — `ResponseData` (`bindings.rs:384`)

```rust
pub(crate) struct ResponseData {
    pub body: Option<Vec<u8>>,   // None = null body (Fetch §5.3)
    pub used: Cell<bool>,        // the disturbed flag
    pub status: u16,
    pub url: String,
    pub response_type: String,
    pub redirected: bool,
    pub headers: Vec<(String, String)>,
}
```

`Trace` stays empty — `Cell<bool>` holds no `Gc`. The
`Option` is the spec's "body (null or a body)"; `used` is
the spec's "disturbed". There is no "locked" state in Veyra
(no `ReadableStream`), so "unusable" collapses to `used`.

### The consume helper — pure Rust, no Boa (`bindings.rs:6418`)

```rust
fn try_consume(data: &ResponseData) -> Result<Vec<u8>, String> {
    if data.used.get() { return Err("Response body already used".into()); }
    match &data.body {
        None => Ok(Vec::new()),
        Some(bytes) => { data.used.set(true); Ok(bytes.clone()) }
    }
}
```

As the plan §2.2 sketched, verbatim. A `GcRef` cannot be
returned from the downcast helper (Boa's `downcast_ref`
yields `GcRef<'_, ResponseData>`, not `&ResponseData` — the
first compile attempt failed E0308 on exactly this), so the
call sites go through `try_consume_this(this)` (downcast +
consume in one step; outer `Err` = sync non-Response
`TypeError`, inner `Err` = already-used rejection).

`this_response_body` (`:6401`) was used ONLY by `text()` /
`json()` (verified by grep before deleting) — deleted, as
the plan allowed.

### Unit tests (+3, `bindings::response_body_tests`)

In `bindings.rs`, which is `#[cfg(feature = "js")]` — so
these run in default / realtext / nodefault but NOT in the
stub battery (`--no-default-features`), exactly the count
delta the plan §5 predicts (stub stays 75):

- `try_consume_fresh_marks_used` — `Ok` + marks used.
- `try_consume_second_rejects` — `Err` containing
  `"already used"`, stays used.
- `try_consume_null_body_stays_unused` — `Ok` empty, stays
  unused, and a repeat null consume still resolves (the
  null body is never unusable).

### Boa surface (`#[cfg(feature = "js")]`)

- **`bodyUsed` getter** (`build_response_proto`): get-only
  accessor via `define_accessor(&proto, "bodyUsed", Some(get),
  None, ctx)` — returns `used.get()` as a boolean. Assigning
  `r.bodyUsed = true` does not stick (gate check 3).
- **`text()` / `json()`**: call `try_consume` FIRST. On
  `Err`, `reject_type_error(ctx, "Response body already
  used")` — a real `TypeError` (same helper the fetch
  rejections use). On `Ok`, today's behavior is unchanged.
  `json()` consumes BEFORE `JSON.parse`, so invalid JSON
  rejects with the parse `SyntaxError` AND leaves `bodyUsed`
  true (gate check 10 pins both halves).
- **`clone()`**: if `used` → sync `TypeError`
  (`"Response body already used"`, same message). Otherwise
  copies exactly as today; the clone's `used` is fresh
  `false` because `build_response_object` always constructs
  `ResponseData { used: Cell::new(false), .. }`.

### `bindings.rs` wiring only

- `build_response_object` takes `body: Option<Vec<u8>>`.
- `make_response`: Cors / Basic arms → `Some(body)`;
  Opaque arm → `None` (was `Vec::new()`).
- `runtime.rs` M152 test doc comment updated: it claimed
  "a clone after `text()` still works" — now false. The
  TEST itself is untouched (it clones BEFORE any `text()`)
  and still passes; only the stale sentence changed
  (M165 D7 pattern: an inaccurate comment is a defect).

## §2. Gate construction

New `crates/veyra-bidi/tests/client/puppeteer-bodyused-bidi.mjs`
(14 checks, M166 shape: one `veyra both` process, Puppeteer
BiDi + Playwright CDP on the SAME tab, every evaluate total
with try/catch). Fixture: main origin `/blank` (page),
`/text` (`"hello body"`), `/json` (`{"a":1}`), `/badjson`
(`"not json{"`); second origin (different port, no ACAO)
`/allow.json` for the opaque check. All responses
`cache-control: no-store`.

Checks 1–14 follow plan §3 exactly, in order: fresh
`bodyUsed === false`; `in` + `typeof boolean`; assignment
does not stick (inner try/catch so the check is robust in
sloppy and strict mode alike); `text()` resolves + used
after; second `text()` rejects `TypeError` "already used";
`json()` after `text()` rejects `TypeError`; `json()`
resolves + used after; second `json()` rejects `TypeError`;
`text()` after `json()` rejects `TypeError`; invalid-JSON
`json()` rejects `SyntaxError` (NOT `TypeError`) + used
after; clone-before-consume works (clone unused, original
readable); `text()` on the clone resolves while the
ORIGINAL stays unused (clone independence); `clone()` after
`text()` throws `TypeError` synchronously; opaque `text()`
resolves `""` + `bodyUsed` stays `false` + opaque `clone()`
works.

## §3. Gate results

Builder's gate run (`~/workspace/m167-logs/gate-m167-verify.log`):
`{"ok":true,"passed":14,"failed":[]}` — 14/14 on one `veyra both`
process (Puppeteer BiDi + Playwright CDP on the same tab). Negctl
vs the M166 binary: `{"ok":false,"passed":0,"failed":[all 14
checks]}` — the feature is genuinely new in M167.

Checks 1–14 (all pass): fresh `bodyUsed === false`; `in` +
`typeof boolean`; assignment does not stick; `text()` resolves +
used after; second `text()` rejects `TypeError` "already used";
`json()` after `text()` rejects `TypeError`; `json()` resolves +
used after; second `json()` rejects `TypeError`; `text()` after
`json()` rejects `TypeError`; invalid-JSON `json()` rejects
`SyntaxError` + used after; clone-before-consume works (clone
unused, original readable); `text()` on the clone resolves while
the ORIGINAL stays unused; `clone()` after `text()` throws
`TypeError` synchronously; opaque `text()` resolves `""` +
`bodyUsed` stays `false` + opaque `clone()` works.

## §4. Spec pinning — live Fetch Standard text (read 2026-12-05)

Live text fetched 2026-12-05 ~14:48 UTC
(`fetch.spec.whatwg.org`, "Fetch Living Standard — Last
Updated 30 November 2026"). Every quote in plan §4 was
re-checked verbatim against this fetch — ALL confirmed, no
correction needed:

- §5.3, "unusable": "An object including the `Body`
  interface mixin is said to be *unusable* if its body is
  non-null and its body's stream is disturbed or locked."
- §5.3, `bodyUsed` getter: "The `bodyUsed` getter steps are
  to return true if this's body is non-null and this's body's
  stream is disturbed; otherwise false."
- §5.3, consume body: "1. If object is unusable, then return
  a promise rejected with a `TypeError`." … "5. If object's
  body is null, then run successSteps with an empty byte
  sequence." (step 6, non-null: fully read the body — that
  is what disturbs the stream.)
- §5.3, `text()`: "The `text()` method steps are to return
  the result of running consume body with this and UTF-8
  decode." `json()`: "…running consume body with this and
  parse JSON from bytes. The above method can reject with a
  `SyntaxError`." — the parse runs inside `successSteps`,
  i.e. AFTER the stream is disturbed, hence check 10.
- §2.2.6, clone a response: "3. If *response*'s body is
  non-null, then set *newResponse*'s body to the result of
  cloning *response*'s body."
- §5.5, `Response.clone()` method steps (confirmed by the
  builder, as the plan asked — the plan's §4 description was
  accurate): "1. If this is unusable, then throw a
  `TypeError`. 2. Let *clonedResponse* be the result of
  cloning this's response. 3. Return the result of creating a
  `Response` object, given *clonedResponse*, this's headers's
  guard, and this's relevant realm."

Veyra model note: Veyra has no `ReadableStream`, so there
is no "locked" state — "disturbed" is exactly the `used`
flag, and "unusable" collapses to `used`. The `Option`
body models the spec's "body (null or a body)".

## §5. Deviations, defects, follow-ups

### §5.1 CORRECTION — plan §2.6's premise was wrong: no M152 gate check flips

The plan §2.6 says to "find the check in
`puppeteer-cors-fetch-bidi.mjs` (and
`playwright-cors-fetch.mjs` if it carries the same one)
that asserts clone-after-`text()` WORKS" and flip it.
That check does not exist. Both gates' R4
(`cloneBasic`, check 30/29) clone BEFORE `text()`:

```js
const r = await fetch("/echo-headers");
const c = r.clone(); const cc = c.clone();
const t0 = await r.text(); const t1 = await c.text(); const t2 = await cc.text();
```

It pins "the original stays readable after the clone"
(`t0` resolves after cloning) — never "clone after
`text()` works". R5 (opaque clone) never calls `text()`
at all. The M152 eval §5.2 sentence ("The gate asserts
the Veyra behavior (clone after `text()` still works,
original still readable after `clone()`)") was loose
wording: the engine really did allow clone-after-text at
the time, but no gate check exercised it. The only place
the claim was pinned was the `runtime.rs` test doc
comment — updated here (§1), test untouched.

Consequence: NO gate file was flipped. R4/R5 stay green
under M167 (they clone before consume), the regression
total grows only by the NEW gate (+1, 233 → 234), and
the new behavior is pinned by the M167 gate check 13
instead. The M152 eval is a historical record and is NOT
rewritten; the deviation it recorded (§5.2, no body-used
tracking) is CLOSED by this milestone.

### §5.2 Follow-ups (not this milestone)

- `body` ReadableStream getter (needs a streams milestone
  — unqueued).
- `arrayBuffer()` / `blob()` / `formData()` / `bytes()` /
  `textStream()` (item 14 / unqueued).
- `Request` + `bodyUsed` on Request (item 14).
- `new Response()` + `Response.error()` / `redirect()` /
  `json()` (item 14).

## §6. Acceptance tally (builder-measured)

Builder driver `~/workspace/m167-logs/run-verification.sh`, 11
phases, ALL DONE 16:29:24 UTC 2026-12-05 (tally file
`~/workspace/m167-logs/builder-verification-tally.txt`):

- Build: phase-1 rebuild reproduced BOTH shas exactly —
  debug `ecf067776f994d5febdbc258a558b8674bf3d7d00ba0b8957e79a1efc1abfe63`,
  release `f6929e3c1d5e07f7bf7a263c343b38b49b897b4cccf24f0b6a32eec842d31ff0`
  (binaries `veyra-debug-m167` / `veyra-release-m167` in
  `~/workspace/m167-logs/`).
- Gate 14/14; negctl vs M166 binary 0/14. Gates-prev: M153
  44/44, M163 13/13, M164 raw 12 + Puppeteer 2, M165 10/10,
  M166 14/14.
- Battery: default 1864/0, realtext 1884/0, nodefault 1864/0,
  stub 75/0; TND exit 101, 104 passed / 47 failed (failed set
  identical to the canonical 47); fuzz 2000/2000, 0 panics,
  slowest 1467 µs; M11 style + geometry exit 0.
  Cross-check 5791 = 1864+1884+1864+75+104.
- Regressions 234/234, raw 17/17, Gate 3 23/23, jscompat
  exit 0 on all three (BiDi 80/0/0, CDP 80/0/0, cross-path
  6/6), lib veyra-js 321/321, workspace `--lib` 964/0.
  Matrix 192 rows / VERIFIED 82. CDP 92 methods / 16 domains.

(The builder driver died ~22:33 WIB mid-battery, likely a VM
restart; the `m167-builder-watchdog` tick relaunched it in the
foreground and it ran to completion.)

## §7. Parent verification

Parent driver `~/workspace/m167-logs-v/run-verification.sh` (11
phases, own builds, own logs), ALL DONE 18:24:54 UTC 2026-12-05
(01:24:54 WIB 2026-12-06; tally
`~/workspace/m167-logs-v/parent-verification-tally.txt`). The
driver died mid-regressions (17:33 UTC, probable VM restart);
the parent watchdog relaunched it in the foreground and it ran
to completion — the M166-proven watchdog design working a
third time.

### §7.1 Build — shas reproduced exactly

Touch-forced genuine rebuild of `bindings.rs` reproduced BOTH
builder shas exactly: debug
`ecf067776f994d5febdbc258a558b8674bf3d7d00ba0b8957e79a1efc1abfe63`,
release
`f6929e3c1d5e07f7bf7a263c343b38b49b897b4cccf24f0b6a32eec842d31ff0`.
(Binaries in `~/workspace/m167-logs/`; negctl baseline for
M168.)

### §7.2 Gate + negctl

Gate 14/14 on the parent's own run
(`{"ok":true,"passed":14,"failed":[]}`). Negctl vs the M166
binary 0/14 — all 14 checks fail there, so the gate
discriminates: the feature is genuinely new in M167.
Gates-prev: M153 44/44, M163 13/13, M164 raw 12 steps +
Puppeteer 2, M165 10/10, M166 14/14.

### §7.3 Battery

Default 1863/1 as-run; the sole failure is the known flake
`layout::tests::m12_probe_layouts_stay_out_of_phases` (the
same flake fired in M166's parent default run) — isolated
re-run 1/1 ok, so flake-free default is 1864. Realtext
1884/0, nodefault 1864/0, stub 75/0. TND exit 101, 104 passed
/ 47 failed; the failed set diffed against the canonical
`m160-logs-v/tnd-expected-failures.txt` = IDENTICAL (empty
diff both ways). Fuzz 2000/2000, 0 panics, slowest 949 µs
(#1710). M11 style + geometry exit 0. Cross-check 5791 =
1864+1884+1864+75+104.

### §7.4 Regressions / raw / Gate 3 / jscompat / lib / matrix / CDP

Regressions 234/234 (233 + the new gate). Raw 17/17. Gate 3
23/23. jscompat BiDi 80/0/0, CDP 80/0/0, cross-path 6/6,
zero deferred. Lib veyra-js 321/321, workspace `--lib`
964/0. Matrix 192 rows, VERIFIED 82. CDP 92 methods / 16
domains, 17 events (unchanged).

### §7.5 Adjudications (code-read by the parent)

- **§5.1 CONFIRMED.** R4 in
  `puppeteer-cors-fetch-bidi.mjs:628-636` clones BEFORE any
  `text()`: `const c = r.clone(); const cc = c.clone();`
  then `t0/t1/t2 = await …text()`. It pins "original stays
  readable after the clone", never "clone after `text()`
  works". Same shape in the CDP gate. No gate file was
  flipped, correctly — the M152 eval §5.2 wording was loose;
  the deviation it recorded is CLOSED by this milestone. The
  M152 eval is a historical record and is not rewritten.
- **Scope confirmed.** `bodyUsed` / `body_used` /
  `try_consume` hits live in exactly one file:
  `crates/veyra-js/src/bindings.rs` (22 hits).
  `this_response_body` has 0 hits anywhere — deleted as the
  plan allowed.
- **Implementation read:** `try_consume`
  (`bindings.rs:6432`, error `"Response body already used"`),
  `try_consume_this` (:6412), get-only `bodyUsed` accessor
  (`define_accessor(&proto, "bodyUsed", Some(get), None,
  ctx)`, :6705), `text()` consume-first (:6707), `json()`
  consume-before-parse (:6721, comment :6719), `clone()`
  sync `TypeError` when used (:6763, guarded by `if
  data.used.get()`). Opaque arm yields a `None` body
  (:6940); `build_response_object` always constructs `used:
  Cell::new(false)` (:6841). Gate assertions are real: 8×
  "already used", 17× `TypeError`, 3× `SyntaxError` in the
  gate script; 23 `try {` blocks over 4 `evaluate` calls
  (totality holds).
- **`runtime.rs` comment fixed** (:6880-6886): now says a
  clone after `text()` throws `TypeError`, and the test
  clones BEFORE any `text()`. Accurate.
- **Builder's §3/§6 were left TODO** ("fill after the gate
  run" / "fill after the verification driver runs") even
  though the builder's driver had run. The parent filled
  them from the builder's own gate log and tally file
  (numbers the parent re-verified from the builder logs
  before relaying). Process note: a builder eval is not
  complete until §§3+6 are filled — carry this as a brief
  instruction next time.

### §7.6 Verdict: PASS

All 11 parent phases green, zero `.failed`, the gate
discriminates, the battery is clean modulo the one known
flake (isolated 1/1), TND set identical, no regressions.
`bodyUsed` tracking is VERIFIED per the Fetch §5.3 model
Veyra can express (disturbed-only; no locked state without
a `ReadableStream`).

Follow-ups (unchanged from §5.2): `body` ReadableStream
getter (streams milestone, unqueued); `arrayBuffer()` /
`blob()` / `formData()` / `bytes()` / `textStream()` +
`Request` / `bodyUsed` on Request + `new Response()` /
statics (chain item 14).
