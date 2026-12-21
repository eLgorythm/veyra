# M191 Plan — window/frame postMessage Tier 1 (chain item 23c)

El gas 2026-12-12 13:53 WIB. Baseline HEAD `3f32008` (M190),
regresi 323/323, jscompat 121/0/0, matrix 212/114, CDP 93/16,
battery 1963/1983/1963/83, TND 104/47.

## 1. Audit parent

- `postMessage` window/frame ABSEN jujur sejak M179 (23c parkir):
  `frame_bindings.rs` whitelist cross-origin sudah mencantumkan
  `postMessage` tapi member-nya tidak ada. Worker postMessage ada
  (M120, payload JSON-only) + `MessageEvent` ctor ada
  (`worker_bindings::install_message_event`, data/origin own props,
  origin selalu "").
- Fondasi: `FrameRegistry` per tab di-share ke semua realm
  (`SharedDocState::frames`), frame 0 = top, `resolve(frame_id)`
  → runtime+doc+url. WindowProxy = JsProxy di realm pengakses,
  identity di-cache `__veyra_refs`.
- `structuredClone` global ABSEN (gap terpisah, bukan scope —
  kecuali builder butuh internal clone-nya; jangan klaim global).

## 2. Scope Tier 1

1. `window.postMessage(message, targetOrigin)` +
   `postMessage(message, {targetOrigin})` di: own window,
   WindowProxy (`contentWindow`, `parent`, `top`, `frames[i]`).
   Cross-origin BOLEH (itu gunanya) — masuk whitelist nyata.
2. targetOrigin: `"*"` semua; `"/"` same-origin pengirim; string
   origin persis (`scheme://host[:port]`) harus cocok origin
   target; tidak cocok = drop diam-diam (spek). targetOrigin
   absen/invalid untuk window postMessage = SyntaxError/TypeError
   sesuai spek (window form wajib targetOrigin).
3. Delivery ASYNC (task, bukan sinkron di dalam postMessage) ke
   realm target, urutan FIFO per pengirim. Pakai pola drain
   engine yang ada (worker queue pattern) — jangan deliver dari
   dalam binding langsung ke runtime lain bila itu melanggar
   pola reentrancy yang ada; buktikan dengan gate (handler tidak
   jalan sebelum postMessage return + microtask).
4. `MessageEvent` di realm target: `data` hasil clone,
   `origin` = origin pengirim terserialisasi (about:blank/srcdoc
   mewarisi creator — dokumentasikan), `source` = WindowProxy
   pengirim DI REALM TARGET dengan identity benar
   (`event.source === iframe.contentWindow` di parent;
   `event.source === window.parent` di child), `lastEventId` "",
   `ports` []. `instanceof MessageEvent` + `instanceof Event`
   sejauh bentuk yang ada; isTrusted true (host-dispatched,
   pola M187 — verifikasi konsistensi, jangan asal).
5. Clone subset jujur: primitif, plain object, array, Date?,
   typed array/ArrayBuffer bila murah — minimal setara worker
   JSON + undefined/NaN/Infinity tidak boleh rusak diam-diam:
   pilih representasi internal yang benar untuk subset yang
   diklaim. Function/symbol di data = throw `DataCloneError`
   (spek structured clone), bukan drop diam-diam. Circular:
   dukung atau throw DataCloneError jujur — putuskan, pin gate.
   Transfer list: terima argumen, ports tidak didukung —
   MessageChannel di luar scope; transfer ArrayBuffer boleh
   deviation tercatat (clone saja) bila tidak neuter.
6. `window.onmessage` handler property + `addEventListener
   ('message')` dua-duanya jalan di top & child realm.
7. Self-post (`window.postMessage` ke diri) jalan; parent→child,
   child→parent, child→top, nested child→parent/top, sibling via
   parent.frames[i] bila registry mendukung.
8. Gate baru sepasang: `playwright-postmessage.mjs` (CDP) +
   `puppeteer-postmessage-bidi.mjs` (BiDi), fixture dua origin
   (dua port = dua origin) untuk cross-origin + targetOrigin
   mismatch drop. Regresi 323 → 325. Negctl vs binary M190:
   mayoritas check gagal (postMessage undefined).
9. Matrix: baris postMessage flip ber-evidence gate run ini.

Di luar scope: MessageChannel/MessagePort, BroadcastChannel,
structuredClone global, opener (window.open), service worker,
document.write Tier 2, M79, Bab IV.

## 3. Verifikasi builder

Battery penuh, TND set 47 identik, regresi penuh (harap 325),
raw 17, Gate3 23, jscompat dua jalur, lib, matrix check.
Log `~/workspace/m191-logs/`, parent `m191-logs-v/`.
Eval `docs/POSTMESSAGE_EVALUATION.md` §§3–6 builder, §7 parent.
Dashboard live-update. Builder tidak commit.
