# Draf plan M254 — EventSource Tier 1 (SSE persisten + reconnect)

Status: draf persiapan proaktif 2026-12-27 siang. Belum digas El, belum ada
builder/kode. M253 streams Tier 1 DONE parent-verified ~13:01 WIB, lokal
`55da6b6`, dashboard 127 verified, belum push/web/kabari — pilihan seam
(push+web+kabari+Gas M254 Intl spike / Gas M254 EventSource / push saja)
menunggu El. Draf ini membuat opsi EventSource-nya nyata, diaudit dari kode
HEAD M253 read-only. Antrean audit M247: #4 streams/EventSource/Worker blob
(streams tuntas M253, sisa EventSource + Worker blob), #5 Intl, #6 canvas
tier 2, #7 media, #8 WAAPI, #9 PerformanceObserver, #10 caches,
#11 popover/fullscreen.

## Keadaan nyata sekarang (kode, dicek ulang siang ini, read-only)

- **EventSource absen total.** Nol implementasi di semua crate; satu-satunya
  kemunculan di kode sendiri komentar bfcache (`bfcache.rs:11`, "open
  WS/EventSource" di luar scope). Greenfield, bukan melengkapi stub.
- **Jalur fetch yang ada TIDAK bisa dipakai apa adanya.** `fetch_async`
  (`veyra-net/src/client.rs`) mengumpulkan body utuh lewat
  `Limited::collect()` menjadi `Vec<u8>` (cap `max_body_bytes` 32 MiB),
  dan seluruh fetch dibungkus `tokio::time::timeout(total)` di
  `fetch_with_cache`. SSE yang benar butuh kebalikannya: body dibaca frame
  demi frame tanpa batas total, koneksi hidup selama halaman hidup.
  Kabar baiknya lapisan transport sudah mengembalikan
  `Response<Incoming>` hyper — frame streaming tersedia di lapisan itu;
  yang mengumpulkan adalah lapisan fetch di atasnya. Jadi kerja net-nya
  jalur streaming baru di samping fetch, bukan membongkar fetch.
- **Pola persistennya sudah ada dan terbukti: WebSocket M82.**
  `ws_client.rs` (848 baris): satu thread latar per koneksi, runtime tokio
  current-thread sendiri, kanal bounded dua arah (M220), thread keluar
  bersih saat sender drop sehingga socket halaman yang pergi tidak bocor.
  Sisi JS `ws_bindings.rs` (1.311 baris): `poll_ws_inbound` menguras kanal
  tiap tick, satu `GenericJob` per pesan di `drain_jobs`, tidak ada event
  yang menyala sinkron, `disconnect_all_ws` saat navigasi. EventSource
  Tier 1 pada dasarnya pola yang sama dengan transport HTTP dan parser
  text/event-stream menggantikan frame WS — bukan arsitektur baru.
- **Bahan JS lain sudah menunggu:** `MessageEvent` constructible dan
  terdaftar di registry M242 (event SSE memang MessageEvent dengan
  `data`/`origin`/`lastEventId`), lazy accessor install pola M253 menjaga
  known-fast tetap di bawah pin 50 ms (M253: 26,9 ms), mesin
  CORS/credentials/cookie per-hop M140–M151 ada di client yang sama untuk
  `withCredentials` dan cross-origin.
- **Yang belum ada sama sekali:** parser event-stream (field
  `data:`/`event:`/`id:`/`retry:`, komentar `:`, dispatch saat baris
  kosong), mesin reconnect (backoff, `Last-Event-ID`, status 204 =
  berhenti permanen sesuai spek), dan perlakuan bfcache/offline per-tab
  M249–M250 untuk koneksi SSE yang terbuka.

## Scope yang diusulkan (Tier 1)

1. **Net: jalur streaming baru** di `veyra-net` meniru `spawn_ws` — thread
   per koneksi, GET `Accept: text/event-stream`, baca `Incoming` frame
   demi frame, kirim potongan bytes lewat kanal bounded ke JS. Tanpa
   `total_timeout`, tanpa collect, tanpa cache. Redirect diikuti dengan
   aturan fetch yang sama; cookie/CORS memakai keputusan M140 yang sama,
   `withCredentials` memetakan ke credentials mode include.
2. **Parser event-stream** murni (tanpa I/O, bisa diuji unit): decoding
   UTF-8 incremental (BOM dibuang), baris CR/LF/CRLF, field
   data/event/id/retry, komentar diabaikan, dispatch hanya saat baris
   kosong dan buffer data tidak kosong, `lastEventId` bertahan antar
   reconnect.
3. **JS binding** meniru `ws_bindings`: konstruktor `EventSource(url,
   {withCredentials})`, `readyState` CONNECTING/OPEN/CLOSED + konstanta di
   konstruktor dan instance, `url`, `withCredentials`, `close()`,
   `onopen`/`onmessage`/`onerror` + `addEventListener` untuk event
   bernama, MessageEvent asli dari registry. Window + worker. Install
   lazy accessor pola M253.
4. **Reconnect sesuai spek:** koneksi putus / status bukan 200 / content-type
   bukan text/event-stream → event `error`, readyState CONNECTING, coba
   lagi sesudah jeda `retry:` server (default wajar, dibatasi), header
   `Last-Event-ID` dikirim bila ada. Status 204 → CLOSED permanen, tidak
   reconnect. `close()` → CLOSED, thread berhenti, tidak ada event
   sesudahnya.
5. **Siklus hidup halaman:** navigasi/`disconnect_all` menutup semua SSE
   tab itu (pola `disconnect_all_ws`); offline emulation per-tab M250
   memutus koneksi SSE tab tersebut seperti WebSocket (close 1006 di sana,
   di sini error + reconnect tertahan selama offline — dipin gate).

## Di luar scope, dicatat jujur

- Worker blob (sisa antrean #4 yang lain) — jalur loader, milestone sendiri.
- Streaming socket untuk `Response.body` fetch — Tier 2 net stack, tidak
  ikut; jalur streaming milestone ini khusus SSE dan tidak diklaim sebagai
  streaming fetch umum.
- Service worker / Cache API (#10) tidak disentuh.
- Bfcache dengan SSE terbuka: eligibility tetap di luar scope seperti
  komentar `bfcache.rs` sekarang, dicatat apa adanya.

## Risiko dan klausul berhenti

- **Risiko terbesar: thread + runtime per koneksi menabrak batas tab/realm.**
  Pola WS sudah membuktikan bentuknya, tapi SSE menambah reconnect loop di
  thread yang sama. Klausul: kalau reconnect harus hidup di engine thread
  (bukan thread koneksi) supaya timer-nya jujur, berhenti dan lapor —
  jangan pasang timer diam-diam yang tidak pernah menyala saat halaman idle.
  Gate wajib membuktikan reconnect terjadi pada halaman yang tidak
  melakukan apa-apa selain menunggu.
- **Backpressure kanal:** server SSE yang membanjiri event tidak boleh
  membuat memori tumbuh tanpa batas; kanal bounded pola M220, dan perilaku
  saat penuh (drop koneksi + error, bukan drop event diam-diam) dipin gate.
- **Known-fast:** install lazy; kalau median known-fast menyentuh pin 50 ms,
  berhenti dan lapor, pin tidak digeser.

## Gate dan verifikasi (pola tetap)

- Gate 8 cek dua jalur (CDP + BiDi) lawan server SSE lokal: open+message
  dasar, event bernama + lastEventId, komentar/retry, reconnect dengan
  Last-Event-ID sesudah server menutup, 204 berhenti permanen, close()
  menghentikan event, cross-origin withCredentials + CORS ditolak jujur,
  isolasi antar-tab (SSE tab A tidak bocor/putus oleh tab B). Negctl binary
  M253 wajib 0/8.
- Battery penuh `--no-fail-fast`, TND 104/47 kanonik identik, regresi,
  raw, Gate 3, jscompat, fuzz, M11 tidak bergerak. Parent verifikasi
  independen sebelum DONE; dashboard diupdate live.

## Alternatif sah sesudah M253

- **Intl spike (#5)**: riset Guin (Intl en/id + ICU4X) ditugaskan pagi ini,
  belum kembali; spike `intl_bundled` bisa jalan tanpa menunggu, tapi
  keputusan data locale tetap keputusan El dan permukaan CLDR-nya jauh
  lebih besar dari EventSource.
- **EventSource (draf ini)**: menutup sisa antrean #4 yang paling terasa di
  skrip standar (pola SSE umum di dashboard/live update), fondasi polanya
  sudah terbukti di WebSocket, tidak menunggu riset siapa pun.
- Rekomendasi draf ini: **M254 EventSource** selagi riset Intl Guin belum
  kembali; Intl sesudahnya dengan bahan riset lengkap. Push M253 + web +
  kabari tetap urutan pertama di kedua pilihan.
