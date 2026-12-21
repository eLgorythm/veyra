# M46 — Preload scanning (fetch subresource selama parse)

## §1. Baseline (pasca-M45, terukur)

- `computed_styles` Wikipedia: **1,804 dtk median parent**
  (M45, dari 2,62 dtk); Playwright goto release **median
  6.890 ms parent / 7.197 ms agent** (M45).
- Jalur load saat ini (M44): fetch dokumen → `load_html`
  (parse) → `load_subresources` (batch 1 stylesheet+script
  konkuren, lalu `computed_styles`, batch 2 gambar) — fetch
  subresource pertama baru dimulai SESUDAH parse selesai.
- Baterai pasca-M45: default 851, real-text 871, no-default
  851, stub 9, paint 35, bidi 36, devtools 106; fuzz
  2000/2000; hash M11 style + geometry TIDAK BOLEH BERGERAK.

## §2. Fase A — pengukuran (parse time)

Instrumentasi sementara `[m46-timing]` di `Engine::load_html`
(timer `Instant` di sekitar `browser.load_html_in_active`
= `parse_document` + judul/history; dicabut sesudah
pengukuran). CLI `veyra navigate
https://en.wikipedia.org/wiki/Internet`, median 3 run.
Log mentah: `m46-logs/phaseA-{release,debug}-run{1,2,3}.txt`.

| | run 1 | run 2 | run 3 | median |
| --- | --- | --- | --- | --- |
| parse release | 0,089 dtk | 0,068 dtk | 0,068 dtk | **0,068 dtk** |
| parse debug | 0,435 dtk | 0,491 dtk | 0,501 dtk | **0,491 dtk** |
| total CLI release | 6,619 dtk | 5,269 dtk | 4,548 dtk | 5,269 dtk |
| total CLI debug | 14,732 dtk | 15,330 dtk | 14,962 dtk | 14,962 dtk |

Perbandingan dengan M44 Phase A: parse release 0,06 dtk →
**0,068 dtk ter-reproduksi** (dalam noise). Parse debug 0,30
→ 0,491 dtk — lebih tinggi; kemungkinan varians VM (total
debug justru JAUH lebih cepat: ~15 dtk vs ~29–35 dtk di M44,
berkat fetch konkuren M44 + matcher M45). Parse bukan
bottleneck di kedua konfigurasi.

**Perkiraan win overlap:** di Wikipedia release, overlap
maksimal ≈ waktu parse ≈ **68 ms dari goto ~6,9 dtk
(< 1%)**. Di debug ≈ 491 ms dari ~15 dtk (~3%). Sesuai
prediksi plan §2: M46 adalah win KECIL di Wikipedia
berdasarkan konstruksi. Nilai nyatanya ada di dokumen
dengan parse yang jauh lebih lama — karena itu Gate 1
memakai fixture dokumen besar (parse debug berdetik-detik),
bukan Wikipedia, untuk membuktikan overlap. Total CLI
release turun 8,01 → ~5,3 dtk median vs M44 (efek M45 di
`computed_styles`, bukan M46).

## §3. Implementasi

### 3.1 Fork (a2) — second client sharing state

Pilihan: **(a2)**, sesuai rekomendasi parent §0. Alasan: tanpa bedah di
seam engine (tanpa `mem::replace`/stub), fork adalah konstruktor biasa.
`(a1)` tidak dipilih; `(b)` interleave kooperatif sudah ditolak dengan
bukti (tidak ada parser inkremental); `(c)` scan+fetch sebelum parse
ditolak (tanpa overlap).

Perubahan `crates/veyra-net/src/client.rs`:

- Trait `HttpClient: Send` mendapat `fork(&self) -> Result<Box<dyn
  HttpClient>, NetError>` dengan default impl Err ("fork not supported" —
  NullClient dkk tetap jalan, preload diam-diam dilewati).
- `ClientState` (cookies/cache Mutex + config) menjadi `Arc<ClientState>`;
  `HyperClient.state: Arc<ClientState>`.

**Temuan transport (koreksi terhadap plan §3):** plan menulis transport
sudah `Arc<dyn Transport>` dan bisa dibagi. TIDAK BISA: client legacy
hyper-util + connection pool adalah **runtime-bound** — koneksi yang
di-pool terdaftar di runtime yang membuatnya, dan memakainya dari
`block_on` runtime lain hang sampai total timeout. Bukti: test fork baru
gagal di fetch fork KETIGA (Timeout sesudah 30 dtk; run terinstrumentasi
dengan timeout 5 dtk menunjukkan server tidak pernah menerima request
`/check2` — hit tetap 3 — sementara fork 1 (`/cache`) dan fork 2 (`/set`)
berhasil karena pool-nya masih dingin/kosong). Fix: `transport:
Arc<dyn Transport>` KELUAR dari `ClientState` menjadi field per-client
`HyperClient`; `fetch_async` menerima transport sebagai parameter;
`fork()` membangun `HyperTransport::new(connect_timeout)` yang SEGAR
(runtime + pool sendiri) sambil berbagi hanya jar + cache. `fetch_many`
meminjam ulang transport sebagai `&Arc` bersama (satu copy per closure
task — `&mut` hanya bisa masuk ke satu closure `async move`). Sesudah
pemisahan ini test fork lolos.

**Test fork** `client::tests::net_tests::fork_shares_cache_and_cookies_across_threads`
(baru): memakai helper `SlowServer` yang sudah ada + path baru `/cache`
yang mengembalikan `cache-control: max-age=60` (path lain mengembalikan
`no-store`, dan `MemoryCache` tidak pernah menyimpan `no-store` — terbukti
dari `cache.rs`: `put` menghormati `no-store`, `get` mengembalikan None
bila tidak fresh). Membuktikan lintas thread, dua arah: fork mengambil
`/cache` → client asli melayaninya `from_cache` tanpa hit server kedua;
fork menyetel cookie lewat `/set` → client asli melihatnya
(`cookie_count() >= 1`) dan mengirimnya di `/check` (log server
`had_cookie=true`); fork segar mengirim cookie client asli di `/check2`.
**veyra-net: 24/24 lib test hijau** (sebelumnya 23; +1 test fork).

### 3.2 Scanner — `crates/veyra-resource/src/scan.rs` (baru)

`scan_resources(html, base_url, context_id) -> Vec<ResourceRequest>`,
diekspos sebagai `scan_resources` + `MAX_SCAN_REQUESTS` dari lib.rs.
Byte-level, zero-allocation tag parsing (borrowed `&str`), urutan dokumen,
dedup by (url, kind), cap 64 (`MAX_SCAN_REQUESTS`, cerminan cap 64/doc
loader). Aturan cerminan `collect_resources` persis: link butuh token rel
`stylesheet`; script butuh classic type (via `CLASSIC_TYPES`, kini
`pub(crate)`) atau `module`; img butuh `src` non-kosong; `javascript:`
tidak pernah (dicek pada nilai SETELAH decode — lihat §3.3); URL
di-resolve via `resolve_url` (kini `pub(crate)`); `<base href>` diabaikan;
hanya `http(s)` yang di-emit (`data:` tetap jalur inline loader; skema
lain ditolak di sana).

Skip set didefinisikan oleh TOKENIZER, bukan spek (diverifikasi dari
source): raw-text `script | style | xmp | iframe | noembed | noframes` +
RCDATA `title | textarea` (`tokenizer.rs` `is_raw_text_element` /
`is_rcdata_element`) + kasus khusus `<plaintext>` (tokenizer.rs:167).
**`<noscript>` DI-SCAN** (Veyra mem-parse-nya sebagai DOM biasa —
scripting disabled, tree_builder.rs:1562-1563) dan **`<template>`
DI-SCAN** (di-parse sebagai children langsung elemen template, doc
tree_builder.rs baris 45, sehingga `descendants_inclusive` — yang
menelusuri children — mengumpulkannya). Comment `<!-- -->`, CDATA,
doctype/bogus comment dilewati (dengan penanganan abrupt-close `<!-->` /
`<!--->`); tag malformed / quote tak tertutup / EOF-di-dalam-tag dilewati
(false negative, bukan request yang salah); atribut duplikat pertama yang
menang; `>` di dalam nilai quoted tidak menutup tag.

**Test: 14 test scanner baru, veyra-resource 34/34 hijau.** Termasuk
`scan_matches_collect_on_fixtures`: 15 fixture (10 awal + 5 entity, §3.3)
di mana set scan HARUS SAMA dengan set collector (comment, string di
dalam script, noscript, template, dedup, type module/importmap,
title/textarea, plaintext, case, URL relatif/protocol-relative, entity).
Dua koreksi ekspektasi test yang dimiliki subagent: (1) `<img
src="unclosed.png><img src="after.png">` adalah SATU tag bagi tokenizer
(nilai quoted berjalan sampai `"` berikutnya), dan `resolve_url` lenien
terhadap `<`, `>`, spasi — scanner meng-emit
`https://example.com/dir/unclosed.png><img src=` dan test kini
meng-assert scan == collect untuk input itu (dibuktikan test debug
sementara, lalu dihapus); (2) test malformed-input kini memakai `<img
src="a.png" title="x><img src="b.png">` (src valid selamat dari atribut
malformed).

### 3.3 Fix entity-decode (diagnosis regresi #1)

**Mekanisme (terbukti, bukan teori).** Sesudah implementasi awal, goto
Wikipedia release: 2× timeout + 6.659 ms (baseline pasca-M45 parent
6.890 ms — hampir semua run > 10 dtk) dan CLI ON median 8.386 dtk vs OFF
5.203 dtk (sesi sama). Timer sementara `[m46-ab]` (preload thread + join
+ batch1/computed_styles/batch2 + stats loader + cache_stats) menunjukkan:

- preload `fetch_many`: 1,77–2,61 dtk, 50 req, ok=50, `from_cache=0`,
  `cache_stats=(51, 2.358.444)` — 51 entri TERSIMPAN (50 subresource +
  dokumen).
- batch1: 0,11–1,25 dtk, `from_cache=0`; batch2: 1,7–1,8 dtk,
  `from_cache=0`; `cache_stats` tumbuh 51 → 98 — loader menyimpan ~47
  entri BARU, jadi key-nya berbeda.
- Test diff sementara (scan vs collect pada `/tmp/wiki.html` — HTML live
  Wikipedia): `collected=50 scanned=50 identical=5`. Lima yang identik
  hanyalah SVG statis tanpa `&` di URL-nya.

**Akar:** scanner membaca nilai atribut MENTAH tanpa men-decode HTML
character reference, sementara parser asli men-decode `&amp;` → `&`.
URL scanner mengandung literal `&amp;` (`?lang=en&amp;modules=...`,
`?utm_source=...&amp;utm_campaign=...`); preload mengambil 50 URL SALAH
(semua 200 — server mentolerir param `amp;` yang tak dikenal), menyimpan
di bawah key cache yang salah, dan loader mengambil ulang 50 URL benar.
Preload tidak menghemat apa-apa dan join men-serialisasi ~1,7 dtk-nya
sebelum batch 1 → regresi ~3,2 dtk.

**Fix (satu-satunya perubahan perilaku):** di `maybe_emit`, nilai atribut
(href/src, plus `rel` dan `type` demi eksak) di-decode dengan fungsi
tokenizer SENDIRI, `veyra_html::entities::decode_entities_in_attribute`,
SEBELUM cek `javascript:` dan `resolve_url`. Decoding dulu juga membuat
cek `javascript:` eksak: collector menolak `javascript&#58;...` (nilai
DOM sudah ter-decode), dan scanner harus begitu juga — cek pada nilai
mentah akan meloloskannya sebagai false positive.

**Perubahan dependency:** `veyra-html` adalah dev-dependency
`veyra-resource` — tidak tersedia di kode lib. Dipromosikan ke dependency
reguler (`crates/veyra-resource/Cargo.toml`) dengan komentar alasan.
Tidak ada cycle: `veyra-html` hanya depend ke `veyra-dom`.

**Verifikasi fix:** test diff wiki sesudah fix: `collected=50 scanned=50
identical=50`. 5 fixture entity baru di `scan_matches_collect_on_fixtures`:
`&amp;` di query string, `&#38;` / `&#x26;` numerik, URL load.php gaya
Wikipedia, `javascript&#58;...` ditolak kedua belah pihak, dan legacy
no-semicolon `&amp` sebelum alfanumerik yang tetap literal (aturan
tokenizer).

**Temuan sekunder (masking, BUKAN bug M46):** `IMAGE_TYPES` loader =
`["image/png", "image/jpeg", "image/gif", "image/webp"]` — TANPA
`image/svg+xml`. Kelima SVG statis gagal `BadContentType` di `finish()`
(dan `stats.from_cache` hanya dihitung untuk resource yang LOLOS
`finish()`), jadi cache hit mereka tidak pernah terlihat di stat — perilaku
pra-M44 (M8: tanpa decode SVG), bukan regresi M46. Menjelaskan 5 dari 7
`failed` di stat loader.

### 3.4 Integrasi engine — `crates/veyra-engine-api/src/lib.rs`

- `scan_resources` ditambahkan ke `pub use veyra_resource::{...}`.
- `PreloadHandle { handle: Option<JoinHandle<()>> }` (baru, dekat
  `mint_loader_id`): `join(&mut self)` mengambil handle; `Drop` ikut
  join, sehingga thread tidak pernah outlive navigasi.
- Field `Engine.preload: Option<PreloadHandle>` (init `None` di
  `Engine::new`).
- `start_preload(&mut self, url, html)` (dua varian cfg; varian tanpa
  resources adalah no-op): membuang handle basi dulu (`Drop`-nya join),
  scan, return awal bila scan kosong atau fork gagal (perilaku M44),
  selain itu fork, bangun `Vec<FetchRequest>`, spawn thread bernama
  `"veyra-preload"` yang menjalankan `client.fetch_many(&fetch_reqs)`
  dan MEMBUANG hasilnya (shared HTTP cache memegang body; kegagalan
  berarti absen dari cache dan `load_subresources` me-retry normal).
  Tidak merekam apa pun — `fetch_many_logged` loader merekam setiap
  hasil (termasuk cache hit) sesudah parse, persis seperti M44.
- Dipanggil di `load_html` sesudah network-log clear, SEBELUM
  `browser.load_html_in_active` (parse).
- **Join point (diubah sesudah diagnosis §3.5):** join terjadi SETELAH
  `computed_styles()`, SEBELUM `load_images()` — BUKAN di awal
  `load_subresources` seperti implementasi pertama. Handle di-`take()`
  di awal `load_subresources` (supaya early return tetap join lewat
  `Drop`), lalu di-join setelah style pass. Varian no-op (tanpa
  resources) membuang handle (safety net).
- **Cakupan:** preload hanya berlaku untuk `load_html` (navigasi network
  + load langsung). `Engine::navigate` jalur lokal (`browser.navigate`
  untuk file://, about:, veyra:home) TIDAK preload — HTML tidak tersedia
  sebelum parse di sana (browser membaca file secara internal). Navigasi
  lokal tetap berperilaku M44.

### 3.5 Diagnosis regresi #2 — join-early dan pool dingin

Sesudah fix entity (§3.3), cache hit BEKERJA (timer `[m46-ab]`, run 1:
preload 2,614 dtk / 50 req semua 200; join 2,501 dtk; batch1 728 µs
`from_cache=3/3`; `computed_styles` 2,084 dtk; load_images 1,325 dtk
`from_cache=44`; `cache_stats` 51 → 53), TETAPI goto tetap lebih lambat
dari OFF. A/B bersih sesi sama (preload dimatikan satu baris, rebuild):

| | goto release (median 3) | CLI total (median) |
|---|---|---|
| OFF (preload mati) | 6.767 / 5.274 / 5.173 ms → **5.274 ms** | 5.836 / 5.174 / 5.093 dtk → **5.174 dtk** |
| ON join-early (fix entity) | 7.234 / 6.421 / 6.727 ms → **6.727 ms** | 8.202 / 7.736 / 7.612 / 7.460 / 7.098 dtk → **7.612 dtk** |

Perbandingan dengan baseline pasca-M45 (6.890 ms) MENYESATKAN — network
sesi ini lebih cepat dari sesi M45 (OFF saja 5.274 ms). Perbandingan yang
jujur adalah ON vs OFF sesi sama: **+1.418 ms (goto) / +2.438 dtk (CLI)**.
Timer fase OFF (dengan timer yang sama): batch1 0,087/0,069 dtk,
`computed_styles` 1,957/1,889 dtk, load_images 1,681/1,441 dtk
(`from_cache=0`).

**Mekanisme (terbukti dari angka fase):**

- Fetch loader untuk 50 URL yang sama ≈ **0,4 dtk** (batch1 0,09 dtk +
  porsi fetch load_images ~0,35 dtk — sisanya decode, lihat bawah).
  Fetch preload fork untuk 50 URL yang sama ≈ **2,6 dtk — ~6× lebih
  lambat.** Penyebabnya: fork memakai transport/pool SEGAR (temuan
  §3.1) — setiap host butuh TCP + proxy CONNECT + TLS baru, tanpa
  keep-alive reuse dengan koneksi document fetch. (Pool hangat loader
  hanya menjelaskan sebagian: document fetch menghangatkan
  en.wikipedia.org saja; host image dingin untuk keduanya — tetapi
  angka 6× tetap terukur dan konsisten di 2 run.)
- Join-early men-serialisasi SELURUH 2,6 dtk itu sebelum batch 1, padahal
  hanya ~0,1 dtk yang overlap parse (0,07 dtk). Win overlap yang dibeli
  < biaya serialisasi. Desain join-early TIDAK PERNAH bisa menang lebih
  dari overlap parse — fetch preload dan fetch batch adalah pekerjaan
  YANG SAMA; memindahkannya lebih awal hanya membantu bila overlap
  dengan pekerjaan lain.
- **`load_images` didominasi DECODE, bukan fetch, di kedua arm:**
  OFF 1,68/1,44 dtk vs ON (hit) 1,33/1,20 dtk → porsi fetch hanya
  ~0,35 dtk, decode ~1,3 dtk untuk 44 image Wikipedia. (M44 Phase A
  "decode 0,04 dtk" diukur pada image fixture kecil — bukan image nyata
  Wikipedia.) Decode adalah bottleneck berikutnya sesudah style, di luar
  cakupan M46; dicatat sebagai follow-up, bukan dibangun di sini.

**Fix: join-late (§3.4).** Batch 1 jalan tanpa menunggu (sheet yang
belum selesai di-fetch preload di-fetch ulang batch 1 — duplikat murah,
paling banyak 3 sheet kecil; copy preload mendarat di cache dan tidak
terpakai). Selama `computed_styles` (~2 dtk) preload menyelesaikan
image-nya; join sesudah style hanya menunggu ekornya, lalu batch 2
membaca cache hangat. Preload menjadi best-effort warming: tidak pernah
lebih lambat dari OFF (batch 1/2 mengambil apa yang belum siap), lebih
cepat bila preload memenangkan race. Konsekuensi yang didokumentasikan:
di fixture Gate 1, css/js boleh punya 2 hit server (duplikat batch 1
saat preload masih in-flight) — asersi 1b script diperbarui (§5); png
tetap tepat 1 hit karena join menjamin preload selesai sebelum batch 2.

## §4. Test

- `cargo test --offline -p veyra-resource`: **34/34** (14 test scanner,
  termasuk 5 fixture entity baru di dalam
  `scan_matches_collect_on_fixtures`).
- `cargo test --offline -p veyra-net`: **24/24** (+1 test fork,
  §3.1). Test fork mencakup arah cache + cookie dua arah lintas thread.
- Test diff satu-kali (bukan test commit — HTML live di `/tmp/wiki.html`
  yang ephemeral): scan == collect **50/50** sesudah fix (sebelumnya
  5/50). Log `~/workspace/m46-logs/wiki-diff-fixed.txt`.
- `grep -rn "m46-timing\|m46-ab" crates/` = **0** (semua instrumentasi
  sementara dihapus). Backup lib.rs sementara (`/tmp/lib-m46-orig.rs`,
  `/tmp/lib-m46-fixed.rs`, `/tmp/lib.rs.bak`) ditinggal di /tmp
  (ephemeral, bukan bagian deliverable).
- `cargo build --offline` (debug) exit 0; `cargo build --offline
  --release` exit 0 (log `build-debug-joinlate.txt`,
  `build-release-joinlate.txt`).

## §5. Gates

### Gate 0 — eval §2 dengan parse time + estimasi overlap

Lolos. Parse Wikipedia release median **0,068 dtk**, debug 0,491 dtk;
win overlap di Wikipedia < 1% — dinyatakan plain di §2.

### Gate 1 — fixture proof + Wikipedia goto

**Fixture (`cdp-preload.mjs`, debug, build bersih join-late): HIJAU,
exit 0.**
`{"ok":true,"cssArrivedMs":71,"jsArrivedMs":72,"pngArrivedMs":72,"dclAtMs":924,"navAtMs":6203,"slowMs":2000,"bigDivs":30000,"htmlBytes":1230170,...}`
Fetch dimulai ~71–72 ms, DCL 924 ms — **overlap ~850 ms terbukti**.
(Run join-early sebelumnya: 74/74/75 ms vs DCL 776 ms — proof overlap
tidak bergantung pada posisi join.)

Metode proof: CDP `Network.requestWillBeSent` TIDAK bisa membuktikan
overlap — event network subresource masih burst SESUDAH respons
`Page.navigate` (M44). Proof-nya server-side: fixture server mencatat
kedatangan tiap request dengan `Date.now()` (proses/clock yang sama
dengan script) dan script meng-assert kedatangan server < DCL.

**Temuan cache-freshness (dari debugging Gate 1):** preload hanya
menghemat waktu bila respons masih FRESH di cache saat batch berjalan
— respons tanpa header cache disimpan-tapi-stale (`MemoryCache::put`
menyimpannya, `get` mengembalikan None bila tidak fresh) sehingga loader
mengambil ulang. Run pertama gagal (kedatangan 2184 ms vs DCL 832 ms)
karena map `arrivals` script MENIMPA kedatangan pertama (preload)
dengan kedatangan duplikat yang lebih lambat, DAN respons slow tanpa
header cache sehingga loader mengambil ulang di 2167 ms (css/js) dan
7210 ms (png). Fix: (1) script menyimpan kedatangan PERTAMA per path;
(2) respons slow fixture kini mengirim `cache-control: max-age=60`
(seperti subresource nyata); (3) script meng-assert tepat satu hit
server per slow path — untuk png (lihat 1b di bawah).

**Koreksi script lain selama debugging:** `getComputedStyle(document.body).color`
adalah `undefined` — snapshot hanya punya 7 properti camelCase yang
dibaca driver (display, visibility, cursor, transform, opacity,
borderLeftWidth, borderTopWidth; M37) — cek memakai
`getPropertyValue('color')` yang mengembalikan `'#010203'` (Veyra
men-serialisasi warna sebagai hex, bukan `rgb(1, 2, 3)`). Cek img pertama
memakai `complete`/`naturalWidth` (tidak ada di Veyra — tanpa binding
`HTMLImageElement`), lalu `getBoundingClientRect` 1x1 — rect-nya 0x0,
dan diagnostik (`/tmp/img-rect-diag.mjs`, dihapus sesudahnya) membuktikan
**img data-URI (tanpa preload, tanpa network) JUGA 0x0 — perilaku Veyra
yang sudah ada, BUKAN efek M46** (dicatat di §9); gate kini hanya
meng-assert elemen img ter-parse dengan src `/slow.png`; load dibuktikan
oleh single server hit + `loadingFinished`.

**Asersi 1b diperbarui untuk join-late:** css/js boleh 1 ATAU 2 hit
(duplikat batch 1 saat preload masih in-flight — trade yang
didokumentasikan di §3.5); png TETAP tepat 1 hit (join sebelum batch 2
menjaminnya). Perubahan asersi dicatat di sini, bukan disembunyikan.

**Wikipedia goto (release, `playwright-wikipedia.mjs`, timeout 10 dtk):**

| | run 1 | run 2 | run 3 | median |
|---|---|---|---|---|
| ON join-late | 4.790 ms | 4.751 ms | 5.041 ms | **4.790 ms** |
| OFF (sesi sama) | 6.767 ms | 5.274 ms | 5.173 ms | **5.274 ms** |

Semua < 10 dtk, `title` "Internet - Wikipedia", `bodyChars` 145.615
(identik dengan M44/M45). **M46 menang 484 ms vs OFF sesi sama, dan
jauh di bawah baseline pasca-M45 (parent 6.890 ms).** CLI total
mengonfirmasi arah yang sama: ON 5.708/4.800/4.792 dtk (median 4.800)
vs OFF 5.836/5.174/5.093 dtk (median 5.174) — **menang 374 ms**.
(Win ~0,4–0,5 dtk lebih besar dari batas parse 0,07 dtk karena fetch
image preload tersembunyi di balik style pass ~2 dtk, bukan hanya di
balik parse.)

### Gate 2 — load identik + edge case

**Lolos.**

- Unit test `scan_matches_collect_on_fixtures` (15 fixture): set scan ==
  set collect di semua fixture — comment, string di dalam script,
  noscript, template, dedup, type module/importmap, title/textarea,
  plaintext, case, URL relatif/protocol-relative, dan 5 kasus entity
  (§3.3).
- Test diff satu-kali pada HTML live Wikipedia: scan == collect **50/50**
  (§3.3).
- End-to-end: fixture Gate 1 — png tepat 1 hit server (batch 2 memakai
  cache, bukan re-fetch); goto Wikipedia menghasilkan title/bodyChars
  yang identik (145.615) di semua run ON dan OFF.
- `resource_errors()` identik dengan/tanpa preload by construction:
  scanner tidak merekam apa pun; error dicatat collector sesudah parse
  di kedua jalur. (Tidak ada test terpisah — klaim ini mengikuti langsung
  dari struktur kode: `scan_resources` tidak menyentuh
  `resource_errors`, dan `load_subresources` memanggil
  `collect_resources` yang sama.)

### Gate 3 — baterai + regresi

Lihat §6.

## §6. Baterai + regresi

Semua suite SEQUENTIALLY, VM idle saat gate (tanpa cargo test konkuren).
Log: `~/workspace/m46-logs/test-*.txt`, `reg1-*`, `reg2-*`, `fuzz.txt`.

| Suite | M46 | Baseline pasca-M45 |
|---|---|---|
| default (`cargo test --offline`) | **866 passed, 0 failed** | 851 |
| real-text (`--features real-text`) | **886 passed, 0 failed** | 871 |
| no-default (`--no-default-features`) | **866 passed, 0 failed** | 851 |
| stub (`-p veyra-js --no-default-features`) | **9 passed, 0 failed** | 9 |
| paint crate (`-p veyra-paint`) | **35 passed, 0 failed** | 35 |
| bidi (`-p veyra-bidi`) | **36 passed, 0 failed** | 36 |
| devtools (`-p veyra-devtools`) | **106 passed, 0 failed** | 106 |
| M11 style hash (`-p veyra-style --lib m11_style_hashes_unchanged`) | **1 passed** | — |
| M11 geometry hash (`-p veyra-layout --lib m11_geometry_hashes_unchanged`) | **1 passed** | — |
| fuzz release (`--iterations 2000 --seed 42`) | **2000/2000, 0 panics, slowest 1.500 µs (#1710)** | 2000/2000 |

Delta +15 di default/real-text/no-default = **15 test baru M46
persis: 14 test scanner + 1 test fork.** Tanpa flake di semua run
baterai agent (satu-satunya anomali tooling: `/usr/bin/time` tidak ada
di sandbox — run CLI pertama tidak pernah tereksekusi, diulang dengan
builtin `time`; dan satu build gagal karena typo di baris timer
sementara — keduanya kesalahan agent, bukan regresi).

**Regresi Gate 1 (Playwright, 8/8 HIJAU):** dom-mo `{"ok":true,
"text":"Target text","liCount":3,"lateText":"Late text","box":{"x":0,
"y":0,"width":200,"height":100}}`; stable `{"ok":true}` rect
(0,0,200,100); click `{"ok":true,"count":"5"}`; keyboard
`{"ok":true,"value":"!Efan"}`; network `{"ok":true}`; touch
`{"ok":true,"ts":5,"te":4,"clicks":3,"last":{"x":100,"y":50,"id":0}}`;
multitab ok, markers terisolasi, n1:7/n2:13 (delta +6 — invarian);
contexts `{"ok":true}`.

**Regresi Gate 2 (raw CDP, 18/18 HIJAU):** cdp-dom, cdp-get-properties-enumerable,
cdp-layout-metrics (800×600), cdp-node-dispatch, cdp-node-global,
cdp-return-by-value, cdp-screenshot-clip (100×100), cdp-timer-tick,
cdp-node-isconnected, cdp-objectid-fresh, cdp-raf-rect,
cdp-matches-closest, cdp-input-mouse, cdp-input-keyboard, cdp-network,
cdp-touch, cdp-multitab, cdp-contexts — semua exit 0 `{"ok":true}`.

**Early-DCL (M44, tetap hijau):** CDP
`{"ok":true,"dclAtMs":42,"navAtMs":3027,"loadFiredAtMs":3028,"frameNavigatedAtMs":42}`
— DCL 42 ms vs navigate 3.027 ms; Playwright
`{"ok":true,"dclMs":3032,"loadMs":3232}` (ordering).

**Gate 3 BiDi:** `puppeteer-contexts-bidi.mjs` → `{"ok":true}`.

Tidak ada stray server sesudah semua run (`ps aux | grep "[v]eyra"`
hanya menemukan command shell agent sendiri).

## §7. Verifikasi parent (independen)

Verifikasi dilakukan parent 2026-11-09 ~19:00–19:15 WIB, SEMUA
suite SEQUENTIAL, VM idle. Log: `~/workspace/m46-logs/v-*.txt`.
Binary final adalah build bersih sesudah semua timer sementara
dicabut + satu perbaikan komentar doc oleh parent (lihat bawah).

**Build:** debug + release exit 0 (final, sesudah pencabutan
timer + perbaikan komentar).

**Baterai (parent, pertama coba, nol flake):** default **866/0**,
real-text **886/0**, no-default **866/0**, stub **9/0**, paint
**35/0**, bidi **36/0**, devtools **106/0** — persis sama dengan
angka agent (delta +15 = 14 test scanner + 1 test fork).
M11 style hash ✓, M11 geometry hash ✓. Fuzz release
**2000/2000, 0 panics, slowest 1.546 µs (#1710)** (agent:
1.500 µs, iterasi yang sama — dalam noise).

**Gate 1 fixture (parent, `cdp-preload.mjs`, debug): HIJAU,
exit 0.** `{"ok":true,"cssArrivedMs":67,"jsArrivedMs":68,
"pngArrivedMs":68,"dclAtMs":763,"navAtMs":5851,...}` —
fetch dimulai 67–68 ms, DCL 763 ms → **overlap ~695 ms
terbukti** (agent: 71/72/72 vs DCL 924 → ~850 ms; angka
berbeda karena DCL sesi ini lebih cepat, kesimpulannya sama).

**Gate 1 Wikipedia A/B (parent, release, sesi sama, median 3):**
ON **5.298 / 4.858 / 4.952 ms → median 4.952 ms**; OFF
(preload dimatikan satu baris, rebuild) **5.373 / 5.642 /
5.322 ms → median 5.373 ms**. **Win 421 ms** (agent: 4.790
vs 5.274 → 484 ms — arah dan besaran sama). Title "Internet
- Wikipedia", bodyChars 145.615 identik di semua run ON dan
OFF. Semua < 10 dtk. Perbandingan yang jujur adalah ON vs OFF
sesi sama — angka absolut sesi ini lebih cepat dari baseline
pasca-M45 (6.890 ms) karena network sesi ini lebih cepat,
bukan karena M46.

**Regresi (parent, binary final): 8/8 Gate 1** (dom-mo exact,
stable rect (0,0,200,100), click "5", keyboard "!Efan",
network ok, touch 5/4/3, multitab n1:7/n2:13 delta +6,
contexts ok) **+ 18/18 Gate 2 + early-DCL CDP**
`{"ok":true,"dclAtMs":42,"navAtMs":3031,"loadFiredAtMs":3031,
"frameNavigatedAtMs":42}` **+ early-DCL Playwright**
`{"ok":true,"dclMs":3032,"loadMs":3229}` **+ Gate 3 BiDi**
`{"ok":true}`. **Tidak ada stray server** (`ps` = 0).

**Kode (parent, dibaca langsung):** `fork()` (client.rs:876)
membangun runtime + transport segar sambil berbagi
`Arc<ClientState>` — sesuai klaim §3.1. `start_preload`
(lib.rs:2409) scan → fork → spawn thread bernama
"veyra-preload", hasil dibuang (cache memegang body);
`PreloadHandle::Drop` join — thread tidak pernah outlive
navigasi. Join-late (lib.rs:2650-an) persis seperti §3.4:
`preload.take()` di awal `load_subresources` (Drop = safety
net di early return), batch 1 tanpa menunggu, `join()` sesudah
`computed_styles`, sebelum `load_images`. Scanner (scan.rs,
652 baris, 14 test): `decode_entities_in_attribute` dipakai
pada rel (157), type (174), dan nilai URL (203) SEBELUM cek
`javascript:` (211) — sesuai §3.3. `veyra-html` kini dep
reguler `veyra-resource` (Cargo.toml:27, ada komentar alasan).
`grep -rn "m46-timing\|m46-ab" crates/` = **0** (parent,
sebelum DAN sesudah pencabutan timer parent sendiri).

**Koreksi 1 (parent) — inferensi "decode ~1,3 dtk" di §3.5/§9
SALAH, dibuktikan dengan split timer sementara parent
(`[v46-check]`, dicabut sesudahnya, grep 0).** Dua run CLI
Wikipedia release (preload ON):
`collect_bg` 6,2/6,4 ms; `batch2_fetch` 1,109/1,117 dtk;
`cache_loop` (decode+insert) **48,7/68,5 ms**;
`apply_image_sizes` 5,0/5,2 ms; total `load_images` 1,164/
1,192 dtk. Split lanjutan: `fetch_many_raw` (49 req batch 2)
**1,173/1,049 dtk**; `record_loop` 2,2 ms (negligible).
Jadi decode adalah **~0,05 dtk — persis angka M44 Phase A
(0,049 dtk release, n=42, diukur langsung)** — bukan ~1,3 dtk.
Inferensi agent salah karena mengasumsikan `load_images` =
fetch + decode saja; yang ~1,1 dtk itu `fetch_many_raw`
batch 2, bukan decode. **Konsekuensi: follow-up (i) di §9
("decode image paralel") TIDAK VALID atas bukti ini —
draft decode M45 tetap tersimpan dengan benar, jangan
dibangkitkan dari angka ini.**

**Mekanisme batch2 ~1,1 dtk (parent, rantai bukti):**
`fetch_async` (client.rs:656) hanya mengembalikan cache hit
SEGAR tanpa network; entri stale masuk jalur revalidasi
(If-None-Match → 304 → `from_cache: true`, client.rs:756–769).
`curl -sI` membuktikan thumbnail Wikipedia **TIDAK punya
header `cache-control` sama sekali** (hanya `etag` +
`last-modified` + `age`) → entri yang preload simpan langsung
stale → batch 2 membayar satu conditional GET (304) per
gambar, cap 6 → ~1,1 dtk untuk 49 request. Ini menjelaskan
kenapa win preload hanya ~0,4 dtk (304 lebih murah dari 200,
tapi round-trip-nya tetap dibayar) dan kenapa `from_cache=44`
di log agent tetap konsisten dengan fetch 1,1 dtk (304
dihitung `from_cache`). Hitungan status per-request belum
diukur langsung — tapi rantai header + jalur kode + angka
waktu saling cocok. Follow-up yang benar untuk biaya ini:
heuristic freshness (Chrome: 10% dari umur sejak
last-modified) atau berbagi pool dengan client utama —
keduanya desain milestone baru, bukan M46.

**Koreksi 2 (parent) — komentar doc `start_preload`
(lib.rs:2390) BASAH STALE:** masih menulis "joins it at its
start (before batch 1), so the cache is warm and no URL is
fetched twice" — itu deskripsi join-early, bertentangan
dengan join-late yang dibangun. **Diperbaiki parent** saat
wrap-up (hanya komentar, tanpa perubahan perilaku) menjadi
deskripsi join-late + trade duplikat batch 1. Binary final
di-build dari source yang sudah diperbaiki; baterai/regresi
di atas jalan di binary itu.

**Trade duplikat batch 1 (penilaian parent): DITERIMA,
terdokumentasi.** Batch 1 boleh fetch ulang sheet/script
yang preload belum selesaikan (maks 3 sheet kecil di
Wikipedia; di fixture Gate 1 asersi 1b eksplisit membolehkan
1–2 hit untuk css/js, png tetap 1 hit). Alternatifnya
(join-early) terukur LEBIH BURUK (+1.418 ms goto). Set
resource yang di-load identik (scan == collect 50/50,
title/bodyChars identik) — yang berbeda hanya jumlah
request jaringan, bukan isi dokumen. NetworkLog tetap
dalam urutan dokumen (batch 1/2 memakai `fetch_many_logged`
yang sama).

**Keputusan: M46 DONE.** Gate 1 (overlap fixture + goto
Wikipedia A/B), Gate 2 (set identik + edge case), Gate 3
(baterai + regresi + fuzz) semua hijau di tangan parent.
Batasan yang tercatat: (1) win Wikipedia ~0,4 dtk — kecil
sesuai konstruksi (parse 0,068 dtk); nilai penuh ada di
dokumen dengan parse/style panjang, karena fetch image
preload bersembunyi di balik style pass ~2 dtk. (2) Debug
goto Wikipedia MASIH timeout 10 dtk (total debug load >
10 dtk — di luar cakupan M46; `computed_styles` debug
~6,4 dtk pasca-M45, sisanya fetch + style debug).
(3) Batch 2 masih membayar ~1,1 dtk revalidasi 304 —
follow-up bernama di bawah, bukan bagian M46. (4) Navigasi
lokal (file://, about:, veyra:home) tidak preload —
HTML tidak tersedia sebelum parse di jalur itu (M44).

## §9. Catatan agent

1. **Pilihan (a2) + alasan** — §3.1. Transport TIDAK bisa dibagi antar
   runtime (koreksi terhadap plan §3) — fork membangun transport segar,
   berbagi hanya `Arc<ClientState>`.
2. **Regresi join-early + diagnosis** — §3.3 (entity-decode, 45/50 URL
   salah) dan §3.5 (pool dingin 6× lebih lambat + join serialisasi).
   Keduanya diperbaiki dengan data, bukan teori; angka fase lengkap ada
   di log `ab-*.txt`, `ab-fixed*.txt`, `ab-off*.txt`.
3. **Perbandingan baseline yang jujur** — goto pasca-M45 (6.890 ms)
   berasal dari sesi lain dengan network lebih lambat. A/B yang
   menentukan adalah ON vs OFF di sesi yang sama (goto 4.790 vs 5.274
   ms; CLI 4.800 vs 5.174 dtk). Jangan kutip 6.890 ms sebagai pembanding
   utama M46.
4. **Asersi Gate 1 1b berubah** — css/js boleh 2 hit (duplikat batch 1),
   png tetap 1 hit. Trade ini eksplisit di kode (`load_subresources`)
   dan §3.5, bukan pelonggaran diam-diam.
5. **Temuan yang bukan M46 tapi dicatat:** (a) `load_images` didominasi
   decode (~1,3 dtk untuk 44 image Wikipedia di kedua arm) — bottleneck
   berikutnya sesudah style; (b) SVG gagal `BadContentType`
   (`IMAGE_TYPES` tanpa `image/svg+xml`) — pra-M44, memengaruhi 5 dari
   7 `failed` stat loader dan menyembunyikan cache hit SVG dari stat;
   (c) `getBoundingClientRect` img 0x0 bahkan untuk data-URI — perilaku
   pra-M46; (d) respons tanpa header cache disimpan-tapi-stale sehingga
   preload tidak membantu kecuali respons fresh — fixture Gate 1 memakai
   `max-age=60` karena itu.
6. **Yang TIDAK dilakukan (sesuai plan):** tidak ada parser inkremental;
   tidak ada perubahan aturan collection; scanner tidak mengeksekusi
   apa pun; tidak ada perubahan ke M46_PLAN.md / ROADMAP.md /
   COMPATIBILITY.md / ENGINE_DECISIONS.md / ARCHITECTURE.md (wrap-up
   parent); program memori dan milestone lain tidak dimulai.
7. **Follow-up yang dinamai (bukan bagian M46):** (i) decode image
   paralel / profiling decode — `load_images` ~1,3 dtk adalah biaya
   terbesar kedua sesudah `computed_styles` ~2 dtk di load Wikipedia;
   (ii) membagi runtime/pool dengan client utama agar fetch preload
   secepat fetch loader (butuh refactor runtime multi-thread — risiko
   lebih besar dari nilainya saat ini, karena join-late sudah membuat
   preload best-effort); (iii) `Page.navigate` balas pada saat DCL
   (follow-up M44, belum dibangun); (iv) BiDi live event forwarding
   (follow-up M44).
8. **Flake/typo agent selama milestone (bukan regresi):** satu build
   gagal karena `.filter()` dengan u16 di baris timer sementara;
   `/usr/bin/time` tidak ada (3 run CLI pertama tidak tereksekusi);
   `$?` sesudah pipe melaporkan status `head`, bukan `grep` — nilai
   grep dinilai dari absennya baris cocok.
