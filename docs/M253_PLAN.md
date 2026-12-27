# Draf plan M253 — Streams Tier 1 (Readable/Writable/Transform + Blob.stream + Response.body)

Status: draf persiapan proaktif 2026-12-27 pagi. Belum digas El, belum ada
builder/kode. M252 (:valid + getComputedStyle, antrean audit M247 #3)
sedang berjalan — fase battery per 08:04 WIB, fase realtext exit 101
menunggu adjudikasi builder. Baseline resmi draf ini diisi dari verdict
parent M252 saat digas, negctl memakai binary M252. Antrean audit M247:
#4 streams/EventSource/Worker blob, #5 Intl, #6 canvas tier 2, #7 media,
#8 WAAPI, #9 PerformanceObserver, #10 caches, #11 popover/fullscreen.

## Keadaan nyata sekarang (kode, dicek ulang pagi ini, read-only)

- **Streams absen total.** `ReadableStream`/`WritableStream`/
  `TransformStream`/`TextEncoderStream`/`TextDecoderStream`/
  `CompressionStream`/`ByteLengthQueuingStrategy`/
  `CountQueuingStrategy`: nol implementasi di semua crate. Dua-satunya
  kemunculan nama `ReadableStream` adalah komentar jujur ketiadaan:
  `blob_bindings.rs:21` ("`stream()` is NOT installed (no
  `ReadableStream` in Veyra) — honest absence, not a stub") dan
  `bindings.rs:8858` (body tidak punya state "locked", hanya
  "disturbed"). Jadi ini greenfield, bukan melengkapi stub.
- **Yang sudah ada sebagai fondasi:** `Blob`/`File` dengan bytes
  `Rc<Vec<u8>>` bersama (M83/M195) — `Blob.stream()` tinggal membungkus
  bytes yang sudah di memori. `TextEncoder`/`TextDecoder` lengkap
  (M177, `encoding_rs`, state incremental `stream: true`) — varian
  stream-nya eksplisit ditunda waktu itu "butuh Streams API, Tier 2
  terpisah"; milestone ini yang membayar utang itu. Deferred promise +
  satu `GenericJob` di `drain_jobs` (pola M81) adalah mesin async yang
  sama yang dibutuhkan reader/writer. `Symbol.asyncIterator` sudah
  pernah dipasang (file picker, M229) — pola async iterator ada.
- **Body fetch/Response masih buffered penuh.** `bodyUsed` ada
  (M167/M170), tapi `Response.body` bukan stream (tidak ada accessor
  stream-nya), request body stream tidak diterima
  `extract_request_body` (shared_body.rs: string/URLSearchParams/
  FormData/Blob/buffer saja), dan net stack mengembalikan `Vec<u8>`
  utuh. Artinya `Response.body` di Tier 1 hanya bisa jujur sebagai
  stream di atas bytes yang sudah terunduh penuh — chunking-nya
  kosmetik, bukan streaming jaringan. Itu harus dilabeli terang, bukan
  diklaim streaming beneran. Streaming jaringan asli (chunk tiba
  bertahap dari socket) adalah kerja net stack tersendiri, di luar
  scope ini.
- **EventSource juga absen total** (satu kemunculan: komentar bfcache
  soal "open WS/EventSource" di luar scope). Worker ada, `blob:` URL
  resolve di fetch (M198) tapi Worker dari blob belum terverifikasi.
  Antrean #4 mengelompokkan ketiganya, tapi ketiganya tidak satu
  pekerjaan: streams = API JS murni di atas mesin promise; EventSource
  = koneksi SSE persisten + reconnect + parsing event-stream di net
  stack; Worker blob = jalur loader. Rekomendasi: **pecah** — M253
  streams saja, EventSource milestone sendiri sesudahnya.

## Scope yang diusulkan (Tier 1)

1. **ReadableStream inti**: konstruktor dengan underlying source
   (`start`/`pull`/`cancel`), `getReader()` (default reader: `read()`,
   `releaseLock()`, `cancel()`, `closed`), `locked`, `cancel()`,
   `tee()`, `pipeTo()`/`pipeThrough()` dasar, async iterator
   (`Symbol.asyncIterator` + `values()`), queuing strategy
   (`CountQueuingStrategy`, `ByteLengthQueuingStrategy`,
   `highWaterMark`, `desiredSize` di controller). Backpressure
   dihormati sebatas model pull: `pull` tidak dipanggil membabi buta
   saat antrean penuh.
2. **WritableStream inti**: underlying sink (`write`/`close`/`abort`),
   `getWriter()` (`write`/`close`/`abort`/`ready`/`desiredSize`),
   `locked`. Error propagation: sink error → writer promises reject
   dengan reason yang sama, bukan error karangan.
3. **TransformStream**: pasangan readable/writable + transformer
   (`transform`/`flush`), cukup untuk rantai pipe standar.
4. **Titik sentuh yang sudah menunggu**: `Blob.stream()` (bytes
   bersama, chunk wajar), `Response.body` sebagai ReadableStream di
   atas body buffered + `bodyUsed`/disturbed menyatu dengan lock
   (membaca stream = disturbed; `text()` sesudah `getReader()` harus
   reject seperti spek), `TextEncoderStream`/`TextDecoderStream` di
   atas mesin M177. Request body berupa ReadableStream: terima dan
   drain penuh sebelum kirim (label jujur: bukan upload streaming,
   `duplex` tidak diklaim), atau tolak eksplisit — keputusan di plan
   final, yang tidak boleh: diterima lalu di-stringify diam-diam.
5. **Registry/instanceof**: konstruktor terdaftar di interface
   registry M242, `instanceof` benar, brand check pada method
   (panggilan dengan `this` asing = TypeError), worker scope ikut
   (streams ada di worker di browser asli; pola install window+worker
   seperti TextEncoder M177).

## Di luar scope, dicatat jujur

- Streaming jaringan asli untuk fetch (chunk dari socket bertahap,
  abort di tengah body, backpressure ke TCP) — net stack Tier 2.
- BYOB reader (`getReader({mode:"byob"})`) dan `ReadableStreamBYOBReader`
  — tolak eksplisit atau absen tercatat, jangan stub.
- `CompressionStream`/`DecompressionStream` — butuh codec gzip/deflate
  di engine; kandidat sendiri, jangan diselundupkan.
- EventSource dan Worker blob — milestone terpisah (lihat di atas).
- Transferable streams lewat postMessage — tidak ada model transfer
  stream di MessageChannel sekarang; catat.

## Risiko dan klausul berhenti

- **Install cost**: lima konstruktor + reader/writer/controller
  prototype per realm menyentuh known-fast <50ms pin. Pola M244
  (install malas/native, bukan factory JS) wajib; kalau first-use
  lewat pin, berhenti dan lapor, pin tidak digeser.
- **Model antrean adalah keputusan desain**: state stream
  (readable/closed/errored, antrean chunk, pending reads) hidup di
  Rust per objek, promise diselesaikan lewat deferred yang ada.
  Kalau bentuknya membengkak jadi mesin kedua di samping executor,
  berhenti dan pecah scope (Readable dulu, Writable/Transform
  menyusul) daripada memaksakan satu milestone raksasa.
- **Isolasi konteks**: stream tidak boleh bocor antar-tab/realm;
  gate menyertakan cek dua konteks seperti pola emulation.

## Gate dan verifikasi (pola tetap)

- Gate 8 cek CDP+BiDi (konstruktor+reader, tee, pipeTo/Through,
  Blob.stream, Response.body+bodyUsed, Text streams, async iterator,
  error propagation), negctl binary M252 mayoritas gagal, gate
  M242–M252 hijau.
- Battery x4+TND (set 47 identik), fuzz, M11, regresi, raw, Gate3,
  jscompat — driver disalin, `L=` diperbarui semua sebelum run
  pertama, sekuensial.
- Eval §1–6 builder, §7 parent. Angka audit permukaan diukur ulang
  hanya kalau probe dijalankan; jangan klaim persen baru tanpa probe.

## Alternatif sah sesudah M252

- **Intl (#5)**: absen total, Boa tanpa fitur intl — nilai skrip
  standar tinggi (DateTimeFormat/NumberFormat di mana-mana) tapi
  permukaan CLDR-nya jauh lebih besar dari streams dan keputusan
  dependensi data locale-nya keputusan El tersendiri.
- **EventSource saja**: lebih kecil dari streams, tapi menyentuh net
  stack persisten; streams dulu membuat `Response.body` dan
  Text streams ikut beres dalam satu fondasi.
- Rekomendasi draf ini: **M253 streams Tier 1**, EventSource antre
  berikutnya, Intl sesudah keputusan data locale.
