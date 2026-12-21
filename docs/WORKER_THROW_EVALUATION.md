# Worker Throw Evaluation (M185)
## §1 Scope
Worker throw/reportError must not destroy parent context.
## §2 Audit
Testing re-run 7 finding (PIN 111); M176 record-only intent.
Root causes (backtrace-confirmed):
1. `BoaRuntime::tick` worker-inbound pump held an immutable
   `state.borrow()` temporary in the `if let Some(worker_id)`
   scrutinee for the whole block; the inbound dispatch runs JS
   callbacks, and a throwing callback's
   `record_and_report_callback_error` needs `borrow_mut` —
   panic, engine thread death, parent context destroyed.
2. `reportError` was not defined on DedicatedWorkerGlobalScope
   at all (ReferenceError — which then hit cause 1).
3. Worker `ErrorEvent` from `call_worker_onerror` was
   cancelable=false (spec: true, issue 111).
## §3 Implementation
- runtime.rs: bind `worker_id` before the if-let (borrow scoped).
- worker_bindings.rs: install worker-global `reportError`;
  `call_worker_onerror` ErrorEvent cancelable=true.
- events.rs: `report_error_event` worker arm dispatches a
  cancelable ErrorEvent with message/error values and NO
  5-argument onerror call (worker onerror is an EventHandler),
  under the in-error-reporting-mode guard.
- Gate pins flipped to spec in both error-surface twins
  (checks 6-8: reportError survives+cancelable, throw
  survives+cancelable, re-goto usable); no deviation pins.
## §4 Gate
- CDP playwright-error-surface.mjs: 8/8. BiDi
  puppeteer-error-surface-bidi.mjs: 8/8.
- Negctl vs M184 binary: 5/8 both drivers (6/7/8 fail).
## §5 Verification numbers
Builder 11-phase driver in `~/workspace/m185-logs/`, all phases
DONE. Binaries debug fce5b6d9…, release 00b41298… (touch-forced
rebuild reproduced both shas). Gate 8/8 both, negctl 5/8 both,
gates-prev all green (incl. M184 4+6). Battery default 1963/0,
realtext 1982/1 (sole failure known m12 flake), nodefault
1963/0, stub 83/0, true-nodefault 104/47 set-identical
canonical; fuzz + M11 hashes unchanged. Regressions 301/301,
raw 17/17, Gate3 23/23, jscompat 96/0/0 both + 6/6, lib
veyra-js 371, matrix 205/99, CDP 93/16. Driver died once
mid-battery (VM restart); resumed by phase markers.
## §6 Deviations
- Worker error propagation to the parent Worker object's
  `error` event / pageerror unchanged from M120/M176 behavior
  (record + worker-global dispatch); not reworked here.
- Worker reportError filename is "" (no source known).
## §7 Parent verdict
PASS — parent-verified 2026-12-11. Independent driver in
`~/workspace/m185-logs-v/` (diff vs builder = L only): both shas
reproduced (debug fce5b6d9…, release 00b41298…); gate 8/8 both
drivers; negctl 5/8 both vs M184; gates-prev green; battery
clean default 1963/0, realtext 1983/0, nodefault 1963/0, stub
83/0, true-nodefault 104/47 set-identical; regressions 301/301,
raw 17/17, Gate3 23/23, jscompat 96/0/0 + 6/6, matrix 205/99,
CDP 93/16. Driver died mid-regressions twice; resumed by markers.
