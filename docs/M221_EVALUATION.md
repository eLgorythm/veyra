# M221 Evaluation — BroadcastChannel + worker.onerror + IDBDatabase EventTarget

## §1 Scope & baseline
Queue #61 batch messaging/error. Baseline M220: battery
2096/2118/2096, regressions 390/392, jscompat 149+149+6,
matrix 221/136, TND 104/47 exact, gate READY.

## §2 Implementation
- BroadcastChannel (`broadcast_bindings.rs` + broadcast table
  in `WindowRegistry`): same (browser-context, origin, name)
  delivery across tabs/frames/workers, structured clone via
  shared converter, no echo, close drops queue+future,
  cross-origin/cross-context isolation, opaque origin = dead
  channel, onmessage/onmessageerror + add/remove/dispatch.
  Delivery on owner realm tick pump.
- worker.onerror: runtime worker errors now also dispatch a
  cancelable ErrorEvent (message/filename/lineno/colno,
  error=null — thrown value stays in worker realm) at the
  parent realm Worker object; worker-scope onerror preserved.
- IDBDatabase EventTarget: add/remove/dispatch + onclose/
  onversionchange/onabort/onerror handler props stored for
  real. No lifecycle event faked (open connections are not
  tracked, so close/versionchange are not fired — remainder).
- Deviation pins updated where M221 closed them
  (clone/event/open-pins/worker-throw, both twins).

## §3 Gate diskriminan
`playwright-messaging-error.mjs` + `puppeteer-messaging-error-bidi.mjs`,
8 checks: BC two tabs clone, no echo, close, cross-origin
isolation, worker.onerror, worker error listener +
preventDefault, IDB addEventListener+dispatch, IDB handler
props. 8/8 both paths. Negctl M220 binary: 1/8 both
(no-echo trivially).

## §4 Verifikasi (builder)
- Battery: default 2097/0, realtext 2119/0, nodefault 2097/0
  (+1 BroadcastChannel registry unit test), stub 89/0,
  TND 104/47 exact canonical set, fuzz 2000/0 panic,
  M11 hashes unmoved.
- Regressions: 392/394 (both modern-probe Wikipedia
  timeouts, the M220 honest remainder; exit-marker resume
  driver, no false green).
- Raw 17/17, Gate3 23/23, jscompat 149+149+6,
  matrix 221 agree / 136 VERIFIED.
- Binary shas: debug c1ecf823…, release 4e465b0f…

## §5 Sisa jujur
- IDBDatabase close/versionchange/abort/error lifecycle
  events not fired (connections untracked).
- Worker ErrorEvent `error` is null; preventDefault does
  not suppress automation pageerror (already recorded).
- BroadcastChannel messageerror never fires (clone failure
  throws at sender, MessagePort precedent).
- Queue #61 remainder: showModal, @container, screencast,
  worker port transfer, dll.

## §6 Gate
READY dipertahankan (builder; parent verdict §7 menyusul).

## §7 Parent verdict
(menunggu parent)

## §7 Parent verdict (2026-12-21)
DONE parent-verified. Rebuild sha debug c1ecf823 / release 4e465b0f match
builder exactly. Parent gate 8/8 CDP + 8/8 BiDi, parent battery default
2097/0. Builder tally accepted for realtext/nodefault/regressions/raw/
Gate3/jscompat/matrix after log check: 2119/2097, 392/394 (modern-probe
Wikipedia timeouts, M220 remainder), 17/17, 23/23, 149+149+6, 221/136.
TND 104/47 exact canonical. Honest remainders: IDBDatabase lifecycle
events not fired, worker ErrorEvent.error null, messageerror never fires.
