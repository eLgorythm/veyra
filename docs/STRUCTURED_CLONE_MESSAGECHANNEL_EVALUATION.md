# structuredClone + MessageChannel Tier 1 — Evaluation (M193)

## 1. Scope

Plan: `docs/M193_PLAN.md`.

## 2. Audit (parent, 2026-12-12)

Keduanya absen; clone_js_value internal ada (IDB/history/M191).

## 3. Implementation (builder)

- Modul baru `message_channel_bindings.rs`: `structuredClone`
  (subset clone bersama IDB/history/M191; transfer
  ArrayBuffer neuter beneran via Boa `detach`), `MessageChannel`
  + `MessagePort` (ctor port ilegal). Install di window +
  worker scope (`[Exposed=*]`).
- Port state di `FrameRegistry::ports` (entangled, queue,
  started/closed/detached, owner `host_id`, generation);
  wrapper per-realm pola Worker (listener di native data,
  cache `__port_<id>`). Transfer antar-frame nyata: owner
  pindah saat materialisasi di realm target, wrapper segar,
  referensi pengirim neutered permanen via generation
  (termasuk transfer ke diri sendiri — bug awal ketemu gate
  check 9, diperbaiki generation).
- `window.postMessage` + `port.postMessage` transfer list:
  port + ArrayBuffer, validasi all-or-nothing
  (duplikat/detached/bukan-milik/non-transferable
  `DataCloneError`), origin mismatch drop = port hilang
  (sudah detached, urutan spek).
- Delivery task di tick realm owner setelah microtask +
  window message; queue disabled sampai `start()`/`onmessage`
  (implicit start), `addEventListener` tidak men-start;
  `close()` disentangle + drop queue. Event MessageEvent
  trusted, origin "", source null, ports termaterialisasi,
  target/currentTarget/composedPath port (field EventState
  baru).

## 4. Gate results (builder)

Gate baru sepasang 13 check: `playwright-structured-clone-
message-channel.mjs` **13/13**, `puppeteer-structured-clone-
message-channel-bidi.mjs` **13/13**. Cakupan: fidelitas clone
+ isolasi, DataCloneError function/symbol/bigint/circular,
transfer buffer neuter, bentuk channel/identity/illegal ctor,
delivery async + bentuk event, queue-before-start, implicit
start FIFO, close drop, transfer via window self + sender
neutered, transfer ke iframe child + reply via port,
transfer via port.postMessage, validasi transfer, isolasi
clone lintas port. Negctl vs binary M192: **0/13** dua driver.

## 5. Deviations / follow-ups (builder)

- Clone subset sama seperti M191: bigint/circular throw
  (spek ter-clone), typed array jadi ArrayBuffer, Map/Set/
  RegExp/class instance jadi plain object.
- `structuredClone` transfer MessagePort throw
  DataCloneError (port transfer lewat postMessage saja).
- Tanpa BroadcastChannel, `onmessageerror` absen (clone
  gagal throw di pengirim), worker postMessage tetap JSON
  (transfer port ke worker belum), delivery terikat tick
  engine (pola M191).
- Battery nodefault satu flake dikenal
  `m12_probe_layouts_stay_out_of_phases`, rerun terisolasi
  hijau. Driver sempat mati tengah regresi (restart VM),
  resume marker, tally akhir bersih.

## 6. Full-suite numbers (builder)

Battery 1963/1983/1962+1flake/83, TND 104/47 set identik
kanonik, fuzz 2000/2000, M11 exit 0, regresi **328/328**,
raw 17/17, Gate3 23/23, jscompat 121/0/0 dua jalur + 6/6,
lib 371/371 + 1023/0, matrix **215/117**, CDP 94/16.
Sha debug 310abbe9, release 253b5d84.

## 7. Parent verdict

PASS (parent, 2026-12-13). Rebuild paksa sha persis builder
(310abbe9/253b5d84). Gate parent 13/13 CDP + 13/13 BiDi,
negctl vs M192 0/13. Battery parent 1963/1983/1963/83
bersih, TND 104/47 identik, regresi 328/328, raw 17/17,
Gate3 23/23, jscompat 121/0/0 dua jalur + 6/6, matrix
215/117, CDP 94/16. Lib workspace satu flake dikenal
m12_probe, rerun terisolasi hijau. Transfer port antar-frame
jalan penuh.
