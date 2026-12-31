# M270 Evaluation — Service worker disk tier 1

## 1. Scope delivered
Service workers tier 1: `navigator.serviceWorker`
register/getRegistration(s)/ready/controller, lifecycle
install→activate with waiting worker + skipWaiting,
fetch interception (page `fetch()` + document navigation),
message both ways, `waitUntil`/`respondWith`,
`clients.matchAll/get/claim`, `importScripts`, Cache
Storage persisted on disk. Decisions (El 2026-12-30): disk
persistence per origin, disableable per context, automation
default clean (no profile dir = memory only; `--profile-dir`
/ `VEYRA_PROFILE_DIR` opts in); every website always fresh —
document GETs and SW script update checks send
`Cache-Control: no-cache` and always revalidate (304 still
answers from the stored entry), hashed assets keep normal
HTTP-cache freshness, offline is fallback only.

## 2. What changed
- `veyra-js/src/sw_store.rs` (new, ungated): registrations,
  clients, per-(context, origin) cache partitions, message
  queues; atomic JSON persistence (`service-workers.json`,
  `caches.json`, base64 bodies) in the profile dir; corrupt
  files load empty. With a profile dir, contexts share the
  durable "profile" partition (context ids are per-process);
  per-context opt-out keeps the raw key.
- `veyra-js/src/service_worker.rs` (new, js-gated): realm per
  registration (same thread), lifecycle, update check with
  waiting source, fetch/message dispatch, page-side
  container/registration/worker/client objects, SW globals
  (`registration`, `location`, `skipWaiting`, `clients`,
  `importScripts`).
- Page `fetch()` and GET document navigation consult the
  controlling SW before network; no `respondWith` falls
  through. SW realm gets URL/Headers/Abort/Blob/Request/
  Response/caches/fetch (its own fetch bypasses interception).
- `veyra-net`: request `Cache-Control: no-cache` skips the
  fresh hit but keeps revalidation/304.
- Engine: SW store + client registration per runtime, cache
  hook disk-aware, SW realms ticked + page events delivered
  in `tick_js`, profile dir from env/CLI `--profile-dir`
  (devtools/bidi/both).
- Cache mutations mark the disk store dirty for save.

## 3. Gate
`playwright-m270-service-worker.mjs` +
`puppeteer-m270-service-worker-bidi.mjs`, 9 checks each:
register+lifecycle+controller, fetch interception+caches,
message+matchAll, honest-absent push/sync/preload/module,
document freshness revalidation despite `max-age=3600`,
SW script update revalidation, skipWaiting activation,
persistence across process restart (same profile dir,
registration + caches survive, interception without
re-register), unregister. Builder run: CDP 9/9, BiDi 9/9;
negctl M269 binary (`75fac2f4`) 0/9 on both (no
`navigator.serviceWorker`, stale document served).

## 4. Before/after
Before: no service workers at all; Cache Storage memory-only
per context (M261); documents could serve fresh-from-cache
within `max-age` without contacting the server.
After: SW registers, intercepts, persists across restart;
documents always revalidate; update checks always fetch the
script fresh and park it as waiting until skipWaiting.

## 5. Honest remainders
- Push, background/periodic sync, navigation preload, module
  workers, router: absent (`undefined`/rejected), not faked.
- Subresource loads (img/script/link) are not SW-intercepted
  yet; page `fetch()` and navigation are.
- Same-thread realm: a busy SW blocks the page (head-of-line,
  parked architecture item).
- `clients.openWindow`/`client.navigate` reject honestly;
  `Service-Worker-Allowed` scope widening not honored;
  `ready` mints a fresh pending promise per read when no
  registration matches; `removeEventListener` on SW objects
  removes all listeners of the type.
- Network hook captured per installing tab/context; Android/
  shell profile path not proven (no shell yet).
- Offline navigation fallback works via SW fetch handler
  catch; no built-in offline page without a SW.

## 6. Verification chain
Builder chain in `~/workspace/m270-logs/`: battery default
2193/0, realtext 2215/0, nodefault 2193/0, stub 91/0, TND
104/47 (failed set identical to M269), fuzz exit 0, M11
unmoved; gates M242–M270 all exit 0 except M260 timing
flake (rerun exit 0 both lanes) and negctls exit 1 as
designed; regressions 477/486 with 4 external-probe
timeouts (modern-probe ×2, probe, wikipedia) and 5 rerun
passes (m260 ×2, navigator-window stale serviceWorker pin
fixed, popup-filechooser, resize-blob) = 482/482
non-external; raw 17/17, Gate3 23/23, jscompat 149+149+6,
known-fast median 34.9ms (negctl 37.2ms same window).
Binary shas stable pre/post battery. §7 parent verdict
pending.

## 7. Parent verdict
Parent rerun CDP gate 9/9, sha 0e5b9cb7 matches builder. DONE.
