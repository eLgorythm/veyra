# M221 Plan — BroadcastChannel + worker.onerror + IDBDatabase EventTarget

Queue #61 batch (messaging/error). Gate READY. Parent-verified workflow.

## Scope
1. BroadcastChannel: constructor(name), postMessage (structured clone),
   onmessage/addEventListener('message'), close(), name readonly.
   Same-origin delivery across tabs/contexts incl. workers if feasible;
   no echo to sender; closed channel receives nothing; cross-origin isolation.
2. worker.onerror: ErrorEvent on Worker object in parent realm when worker
   script throws (message/filename/lineno), addEventListener('error'),
   preventDefault semantics; existing worker-scope onerror preserved.
3. IDBDatabase EventTarget: addEventListener/removeEventListener/dispatchEvent
   + onclose/onversionchange/onabort/onerror handler props wired to real
   lifecycle where it exists; instanceof EventTarget chain honest.

## Gate (discriminating, both paths)
Playwright CDP + Puppeteer BiDi, 8 checks: BC same-origin two tabs,
BC no-echo, BC close, BC cross-origin isolation, worker.onerror fires,
worker error listener, IDBDatabase addEventListener+dispatch,
IDBDatabase handler props. Negctl vs M220 binary must fail most.

## Rules
No fake APIs; TND 104/47 exact; M11 hashes unmoved; battery/regressions/
raw/Gate3/jscompat/matrix; dashboard live; builder no commit.
