# M238 Evaluation — AbortSignal statics + {signal} option

Plan: `docs/M238_PLAN.md`. Baseline M237 (`00e4b3c`): battery 2131,
regressions 424/426, gate READY.

## What was already there (audit)

M83 `abort_bindings.rs` already had `reason`, `throwIfAborted()`,
`onabort`, abort event dispatch, and fetch/`Request` signal wiring.
Absent: the three statics. Actively wrong: `addEventListener`
`{signal}` silently ignored at all 13 add sites (negctl check 4:
listener fired twice, `a=2`).

## What was built

- `AbortSignal.abort(reason?)` — already-aborted signal, default
  `AbortError` DOMException reason, custom reason identity kept.
- `AbortSignal.timeout(ms)` — timer-queue backed (plain-u64
  capture + signal registry lookup, `make_native` invariant kept),
  aborts with `TimeoutError` DOMException. Delay clamp matches
  `setTimeout` (0..24h, NaN/negative → 0); WebIDL
  unsigned-long-long wrap not modeled.
- `AbortSignal.any(iterable)` — full iterator protocol, TypeError
  on non-iterable / non-signal member, already-aborted source
  (first in iteration order) aborts dependent immediately with its
  reason, otherwise dependent registered on each source and
  aborted with the first abort's reason.
- Central `abort_signal()` (DOM "signal abort"): reason + aborted
  set, `{signal}` listeners purged from node/window maps, `abort`
  event fired, then `any()` dependents aborted. Controller
  `abort()` now routes through it.
- `{signal}` in `parse_listener_options` (4-tuple now): present
  non-signal value → TypeError (WebIDL `AbortSignal?`), null/
  undefined = none. All 13 add sites: already-aborted signal →
  listener never added; otherwise `ListenerEntry.abort_signal`
  tags it. Removal is two-layer: eager purge of node/window maps
  on abort + skip in central `call_listener_callback` (covers
  XHR/WS/worker/EventTarget/MQL/etc. per-object maps). Re-adding
  the same callback after abort works.
- `AbortSignalState` moved to `runtime.rs` (stub builds need the
  type for `ListenerEntry`); `dependents` field added. HostState
  gains `abort_signals` registry (id → state).
- Other `{signal}` consumers audited: fetch + `Request` already
  wired (verified by gate check 8 with timeout/any signals);
  file pickers take no `signal` option in spec — nothing to wire.

## Evidence

- Gate `playwright-abort-signal.mjs` + BiDi twin: 8/8 + 8/8.
  Negctl vs M237 binary: 0/8 both paths.
- Unit `crates/veyra-js/tests/abort_statics.rs`: 5/5.
- Battery: default **2136/0** (=2131+5), realtext **2158/0**,
  nodefault 2135/1 → effective **2136/0** (sole fail
  `m12_probe_layouts_stay_out_of_phases`, known timing flake,
  green isolated rerun), stub **89/0**, TND **104/47** exit 101
  (failed set = canonical 47 except known M227 rename), fuzz
  2000/0, M11 style+geometry exit 0, hashes unmoved.
- Regressions **428/428** (424 baseline + 2 gate scripts; both
  modern-probe Wikipedia runs passed this time). Raw **17/17**,
  Gate3 **23/23**, jscompat **149+149+6**.
- sha256 debug `d80f2f00…`, release `8897008c…` (identical after
  post-battery rebuild).
- One VM restart killed the nodefault phase; resumed from that
  phase only (default/realtext green work not rerun).

## Honest remainders

- `timeout()` delay clamp deviates from WebIDL conversion for
  negative/huge values (same deviation as `setTimeout`).
- `any()` dependents are strong references held by sources until
  abort (spec uses weak dependent signals; GC nuance only —
  signal objects are already rooted in `__veyra_refs`).
- Per-object listener maps (XHR/WS/worker/…) keep the dead entry
  after abort; dispatch skips it, so behavior matches, but a
  dedupe check on those targets can still match the dead entry
  when re-adding the identical callback+capture. Node/window
  maps are purged eagerly and do not have this issue.
- No `AbortSignal` in worker realms beyond what existed before
  (unchanged from M83).

## §7 Parent verdict

_(parent)_

## §7 Parent verdict (2026-12-24)
DONE parent-verified. Sha d80f2f00; gate 8/8+8/8; battery 2136/0.
Negctl 0/8 (proved {signal} was ignored), regressions 428/428.
Remainders: timeout clamp, any() strong dependent refs, dead
listener entries in per-object maps (dispatch skips them).
