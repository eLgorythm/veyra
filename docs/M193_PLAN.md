# M193 Plan — structuredClone + MessageChannel Tier 1

El gas 2026-12-12 23:20 WIB. Baseline HEAD `5f760c3` (M192),
regresi 326/326, jscompat 121/0/0, matrix 214/116, CDP 94/16.

## 1. Audit parent

- `structuredClone`/`MessageChannel`/`MessagePort` absen jujur.
  Internal clone ada: `clone_js_value`
  (indexed_db_bindings.rs:152) dipakai IDB, history, postMessage
  M191 — subset: primitif, plain object, array, Date,
  ArrayBuffer; function/symbol/bigint/circular throw
  DataCloneError; typed array → ArrayBuffer; Map/Set/RegExp →
  plain object.
- postMessage M191: transfer list diterima-diabaikan, ports [].

## 2. Scope Tier 1

1. `structuredClone(value[, {transfer}])` global window (+worker
   bila murah): clone subset yang sama, jujur. Transfer
   ArrayBuffer: neuter bila bisa, kalau tidak deviation tercatat
   (jangan klaim). Error DataCloneError untuk yang tak ter-clone.
2. `MessageChannel` + `MessagePort`: port1/port2 entangled,
   `postMessage` async task delivery (pola M191: setelah
   microtask), `onmessage` + addEventListener('message'),
   `start()` (queue sebelum start — spek: port dari channel
   mulai disabled sampai onmessage diset/start dipanggil;
   implementasikan semantics itu, pin gate), `close()`.
   MessageEvent data/origin ""/source null/ports.
3. Transfer port lewat window.postMessage(msg, origin, [port])
   dan port.postMessage(msg, [port]): port pindah realm,
   event.ports[0] bisa dipakai balas. Ini bagian besar —
   kalau terlalu besar, potong jujur: channel same-realm dulu,
   transfer antar-frame deviation/follow-up tercatat. Builder
   nilai dari kode, laporkan di eval §5 apa yang benar-benar
   jalan; gate hanya klaim yang jalan.
4. Gate sepasang CDP+BiDi (structuredClone+channel di page;
   transfer bila jalan). Regresi 326→328. Negctl vs M192.
5. Matrix baris structuredClone/MessageChannel flip evidence.

Di luar scope: BroadcastChannel, worker MessageChannel penuh
bila mahal, document.write Tier 2, M79, Bab IV.

## 3. Verifikasi builder

Battery, TND 47 identik, regresi harap 328, raw 17, Gate3 23,
jscompat, lib, matrix. Log m193-logs, parent m193-logs-v.
Eval docs/STRUCTURED_CLONE_MESSAGECHANNEL_EVALUATION.md §§3–6.
Dashboard live-update, tidak commit, satu pohon driver saja.
