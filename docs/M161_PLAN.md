# M161 — `document.write` / `page.setContent` Tier 1 (write sesudah load)

Rantai gap El 00:47 WIB 2026-12-01, item 5 dari 25. Audit parent 2026-12-03
(riset harian 2026-12-03 `research-2026-12-03-document-write-setcontent.md` +
pembacaan kode langsung + source client Puppeteer 25.19.0 / Playwright 1.65.0
yang terinstal, bukan dari ringkasan).

## §0. Gap

`document.write` TIDAK ADA sama sekali di Veyra: memanggilnya =
`ReferenceError` (`ARCHITECTURE.md` §6: "the `document` object has no
such method"), matrix `NOT_IMPLEMENTED` (`TEST_CAPABILITY_MATRIX.md:55`).
Akibatnya `page.setContent` rusak di kedua driver
(`M154_PLAN.md:30`, `M129_PLAN.md:126` — "needs `document.write`").

**Scope: Tier 1 SAJA — write sesudah load.** `page.setContent` hanya
butuh ini: navigasi ke `about:blank`, lalu `document.open()` →
`document.write(html)` → `document.close()`. **Tier 2 — write SELAMA
parse** (skrip inline di tengah dokumen memanggil `document.write`) —
TIDAK BISA dengan arsitektur sekarang dan BUKAN di sini: `load_html_impl`
mem-parse SELURUH dokumen dulu (batch), baru setup runtime, baru
`run_scripts()`; tidak ada skrip yang pernah jalan selagi parser hidup.
Tier 2 butuh parse ↔ eksekusi skrip yang diselang-seling — milestone
terpisah, bukan M161.

**Spec ground** (HTML Standard §8.4, teks live dibaca 2026-12-03 ~06:40 WIB):
§8.4.1 `open()` — ganti `Document` in-place, buat script-created parser,
readiness `"loading"`; langkah 5: `open()` DIABAIKAN bila ada active parser
dengan script nesting level > 0; langkah 9–11: hapus semua listener/handler;
langkah 12: URL and history update steps dengan URL dokumen entry.
§8.4.3 `write(...)` — langkah 9: bila insertion point undefined, jalankan
document open steps (**implicit open**) kecuali unload counter atau
ignore-destructive-writes counter > 0; langkah 11: parser proses string
segera bila tak ada pending parsing-blocking script. §8.4.2 `close()` —
tanpa script-created parser = no-op; bila ada, sisipkan EOF eksplisit.
§8.4.4 `writeln()` = `write()` + U+000A.

## §1. Audit (kode, 2026-12-03)

- **Binding** `crates/veyra-js/src/bindings.rs` `build_document_proto`
  (~5288): method terdaftar — `getElementById`, `getElementsByTagName`,
  `getElementsByClassName`, `querySelector(All)`, `createElement`,
  `createElementNS`, `createTextNode`, `createComment`, `createRange`,
  `createTreeWalker`, `evaluate`, `getSelection`, `elementFromPoint(s)`,
  `hasFocus`, `activeElement`, `title`, `readyState`, dst. **Tidak ada
  `write`, `writeln`, `open`, `close`.** (Satu-satunya `"close"` di file
  adalah nama event, :9744.)
- **Jalur load** `crates/veyra-engine-api/src/lib.rs` `load_html_impl`
  (:6413) — urutan yang menentukan semuanya: `fire_navigation_committed`
  → clear network log → `start_preload` → parse
  (`load_html_in_active` / `load_html_in_active_replace`) →
  `mark_style_dirty` → `setup_js_for` (BoaRuntime BARU) →
  `fire_dom_content_loaded` → `load_subresources` → `run_scripts()` →
  `dispatch_js_readystatechange` / `dispatch_js_dom_content_loaded` →
  readyState `"complete"` → `dispatch_js_load`. Entry publik:
  `load_html` (:6399, push) dan `load_html_no_push` (:6409, replace).
  **Inilah seam Tier 1**: rewrite sesudah `close()` = panggil ulang
  ekor ini dengan HTML hasil tulis.
- **Drain** — `after_js` (:2124, doc: "Called after every JS entry
  point") → `after_js_for` (:2145) → `after_js_for_in_realm` (:2158),
  yang men-drain deferred actions (preseden M160:
  `history_actions` di `SharedDocState`, di-queue binding, diterapkan
  `apply_history_action` ~2474). Rewrite TIDAK BOLEH sinkron di dalam
  `evaluate` — akan menghancurkan BoaRuntime yang sedang menjalankan
  skrip itu (`setup_js_for` membangun runtime baru). Bentuk yang benar:
  binding meng-queue, drain menerapkan sesudah evaluate kembali.
- **Preseden parse-string** — setter `innerHTML` (bindings.rs
  :1955-2024) sudah memanggil `parse_fragment(&html, &tag)` dan menukar
  isi elemen. Pola "parse string → ganti DOM" sudah terbukti di codebase.
- **Jalur `setContent` di client yang terinstal (dicek dari source,
  2026-12-03):**
  - Puppeteer-CDP `setFrameContent` (`node_modules/puppeteer-core/lib/
    puppeteer/cdp/Frame.js:262-268`) → **`Page.setDocumentContent`**
    (CDP method, `{frameId, html}`). Komentar di tempat itu eksplisit:
    menulis dari page lewat `document.write` membuat Chrome menganggap
    parser-blocking cross-site script sebagai kandidat intervensi.
    **Jadi CDP butuh arm baru.**
  - Puppeteer-BiDi → base `Frame.setFrameContent` (`api/Frame.js:609-616`)
    → `evaluate(html => { document.open(); document.write(html);
    document.close(); })`. **BiDi hanya butuh binding JS.**
  - Playwright 1.65.0: client mengirim `_channel.setContent` ke server
    Playwright sendiri (bukan langsung ke CDP); docs Playwright:
    "This method internally calls `document.write()`". Server
    Playwright tidak terinstal di sini, jadi jalur pastinya tidak bisa
    diverifikasi dari bundle client — tapi KEDUA seam (binding JS +
    arm CDP) menutup kedua kemungkinan itu.
- **CDP server** `crates/veyra-devtools/src/server.rs`: TIDAK ADA
  `setDocumentContent` (grep kosong). Dispatch :2378; arm Page di
  :2803-3097 (`Page.navigate` :2890, `Page.reload` :2943, pola
  `await_with_live_events` + `require_target`). **CDP 91 → 92 method**,
  16 domain tetap.
- **Tidak ada yang perlu diubah di BiDi**: tidak ada command setContent
  di spek BiDi; jalur Puppeteer-BiDi lewat `script.evaluate`.

## §2. Desain

1. **Binding** (`veyra-js/src/bindings.rs`, `build_document_proto`
   ~5288): daftarkan `open()`, `write(...text)`, `writeln(...text)`,
   `close()` pada `Document`.
   - `open()`: kosongkan dokumen (hapus semua child), readiness
     `"loading"`, tandai script-created parser aktif, kosongkan buffer
     tulis. (Langkah 9–11 §8.4.1 — hapus listener/handler — tercapai
     lewat rebuild runtime di `close()`: runtime lama dibuang
     `setup_js_for`, listener ikut mati. Dokumentasikan ekuivalensi
     ini, jangan bangun penghapus listener terpisah.)
   - `write(...text)`: gabungkan semua argumen (ToString per argumen,
     spek), append ke buffer. **Implicit open** (§8.4.3 langkah 9):
     bila belum ada script-created parser aktif, jalankan langkah
     `open()` dulu.
   - `writeln(...text)`: `write()` + `"\n"` di akhir.
   - `close()`: tanpa script-created parser aktif → no-op. Bila ada:
     **queue rewrite action** (buffer + URL dokumen saat ini) untuk
     drain; JANGAN re-parse di sini.
2. **State** di `SharedDocState` (`veyra-js/src/runtime.rs` ~1062,
   preseden M160): buffer tulis + flag script-created-parser aktif +
   satu queued rewrite action. Drain di `after_js_for_in_realm`
   (~2158): terapkan rewrite **PALING AKHIR**, sesudah semua action
   lain — rewrite membangun ulang runtime (`setup_js_for`), jadi
   action untuk runtime lama harus sudah diterapkan dulu. Drain
   memanggil `load_html_no_push(url_saat_ini, buffer)` — varian
   replace: **tidak ada history entry baru, URL tidak berubah**
   (§8.4.1 langkah 12 dengan URL entry dokumen). Guard: rewrite
   hanya di-drain sekali per evaluate (realm worker/sandbox tidak
   punya `document`; bila evaluate datang dari sandbox yang berbagi
   dokumen, jangan gandakan).
3. **Arm CDP** (`veyra-devtools/src/server.rs`, dispatch Page):
   `Page.setDocumentContent` dengan params `{frameId, html}`.
   Validasi param seperti `Page.navigate` (missing → `-32602`).
   Panggil primitif engine yang SAMA dengan drain `close()` —
   `load_html_no_push` dengan URL tab saat ini — secara sinkron di
   actor (tunggu load selesai seperti `Page.navigate` lewat
   `await_with_live_events`), balas `{}`. Chrome mengembalikan
   objek kosong untuk method ini.
4. **Skrip di konten yang ditulis DIEKSEKUSI.** Spek membolehkan UA
   untuk TIDAK mengeksekusi `<script>` hasil write — tapi Playwright
   `setContent` dengan skrip inline adalah kasus pemakaian nyata
   (docs Playwright memakai `exposeBinding` + skrip di `setContent`).
   Keputusan sadar: eksekusi (load tail `run_scripts()` sudah
   melakukannya gratis). Pin di gate.
5. **Jangan**: jangan sentuh parser batch (`parse_document`); jangan
   bangun interleaving parse ↔ skrip (Tier 2); jangan ubah
   `load_html_impl` urutannya; jangan fire `popstate`/navigasi baru;
   jangan ubah history length; jangan bump Puppeteer/Playwright di
   M161 (baca changelog Puppeteer 26.0.0 dulu sebelum bump berikutnya
   — major, jangan bump buta); jangan klaim `document.write` selama
   parse didukung.

### Deviasi yang didokumentasikan (bukan di-fix di M161)

- **Semantik drain, bukan sinkron**: dalam satu script yang sama,
  sesudah `close()`, DOM LAMA masih terlihat; dokumen baru baru
  terlihat di evaluate BERIKUTNYA. Chrome memproses string sisipan
  segera bila tak ada pending parsing-blocking script — Veyra tidak
  bisa (re-parse sinkron menghancurkan runtime yang sedang jalan).
  Gate mem-pin semantik drain ini (cek 10). `page.setContent` tetap
  jalan karena Playwright/Puppeteer menunggu event `load`, yang
  di-fire drain (`dispatch_js_load` di ujung `load_html_impl`).
- **Langkah 5 §8.4.1 (open selama parse = no-op) adalah vacuous di
  Veyra**: parser batch — tidak ada skrip yang pernah jalan selagi
  parser hidup, jadi tidak ada JS yang bisa mengamati dokumen yang
  sedang di-parse. Gate TIDAK mem-pin kasus ini; catat di §5 eval.
- **Ignore-destructive-writes counter TIDAK diimplementasikan**
  (Tier 2): implicit open dari skrip eksternal pasca-load tidak
  diblokir di M161. Pin sebagai gap yang diketahui, bukan gate.
- **`InvalidStateError` XML tidak pernah fire**: Veyra hanya HTML.
- **`open()` tidak mengubah URL/history**: sesuai langkah 12 dengan
  URL entry dokumen (untuk `setContent` dari `about:blank`, URL hasil
  tetap `about:blank` — pin di gate cek 9).

## §3. Gate (3 skrip baru, regresi 224 → 227)

- `crates/veyra-devtools/tests/client/playwright-document-write.mjs`
  (CDP/Playwright) + `crates/veyra-bidi/tests/client/puppeteer-document-write-bidi.mjs`
  (BiDi/Puppeteer). Semua `evaluate` harus TOTAL (try/catch, pelajaran
  M157) — di binary lama `document.write` adalah `ReferenceError`
  dan evaluate yang tidak total akan membunuh skrip negctl sebelum
  mencetak satu cek pun.
- **Diskriminator (gagal di binary M160, lolos di M161)** — fixture
  lokal mandiri seperti gate M160 (server fixture lokal, tanpa network
  eksternal); mulai dari `about:blank` + satu halaman fixture:
  1. `open(); write('<h1>baru</h1>'); close()` sesudah goto halaman
     fixture → isi lama hilang, `<h1>baru</h1>` ada, `title` ikut
     string yang ditulis.
  2. `write()` multi-argumen digabung jadi satu dokumen.
  3. `writeln()` menambah LINE FEED (terlihat sebagai text node).
  4. `write()` sesudah load TANPA `open()` eksplisit → implicit open,
     halaman lama hilang.
  5. `close()` tanpa script-created parser → no-op (DOM utuh).
  6. Skrip inline di string yang ditulis DIEKSEKUSI
     (`window.__t = 1` terbaca di evaluate berikutnya).
  7. `page.setContent('<h1>x</h1><script>window.__s=1</script>')` →
     konten ada, skrip jalan, `load` fire, `page.content()`
     mengembalikan dokumen baru.
  8. `page.setContent` dua kali berturut-turut (dokumen kedua
     menggantikan yang pertama sepenuhnya).
  9. URL tetap `about:blank` sesudah `setContent`; `history.length`
     TIDAK bertambah.
  10. **Semantik drain**: dalam evaluate yang sama sesudah `close()`,
      DOM lama masih terlihat; di evaluate berikutnya, DOM baru
      terlihat. (Deviasi §2 — pin, jangan disamarkan.)
- `crates/veyra-devtools/tests/client/cdp-set-document-content.mjs`
  (raw WebSocket, preseden T-14): `Page.setDocumentContent` langsung
  → konten terganti, skrip jalan, event `load` teramati, `frameId`
  benar; param hilang/salah → `-32602` (konvensi `Page.navigate`).
- **Negctl** vs binary M160: 0/N pada ketiga skrip (write =
  `ReferenceError`; `setDocumentContent` = method tidak dikenal).
  Skrip raw harus memperlakukan error method-tidak-dikenal sebagai
  kegagalan yang diharapkan, bukan crash.
- **Unit test** baru di `veyra-js --lib` untuk: gabungan multi-arg
  `write`, `writeln` + LF, implicit-open flag, no-op `close()` tanpa
  parser, guard drain-sekali.

## §4. Verifikasi (parent, pola M157–M160)

Build debug + release reproduce sha; gate 3 skrip baru kedua driver;
negctl vs binary M160 (debug `3f9070e2…`, release `5332bcac…`,
tersimpan `m160-logs/` + `m160-logs-v/`); battery
default/realtext/nodefault/stub/TND/fuzz/M11 (`--no-fail-fast`, log di
`~/workspace/m161-logs-v/`); TND 103/47 = expected set (El 2026-12-02);
regresi 227/227; raw 17/17 (wiring D-01); Gate 3 23/23; probe 36 situs
dari log regresi (CDP 32/36, BiDi 33/36 — sama seperti run 224, probe
tidak memakai `document.write`); jscompat 80/0/0 kedua driver + 6/6;
`veyra-js --lib`. Simpan binary di `m161-logs/` + `m161-logs-v/`
(negctl M162 bergantung padanya). Perhatian: binary clobber oleh
`cargo test` — restore + verifikasi sha sebelum gate (pelajaran M159);
`pgrep -x veyra` + kill by PID sebelum swap binary (pelajaran M150).

## §5. Follow-up (bukan di sini)

- Tier 2: `document.write` selama parse — interleaving parser ↔ skrip,
  milestone terpisah (butuh perubahan arsitektur parser, bukan M161).
- Ignore-destructive-writes counter (implicit open skrip eksternal).
- Item rantai 6: `input.name`/`placeholder` + `document.forms` (+
  `form.elements` / `RadioNodeList` / past names map) — riset spek
  selesai 2026-12-03 (`research-2026-12-03-document-forms-input-name.md`).
- `document.open()` dengan URL berbeda / `document.open(url)` (spek
  punya varian 2-argumen) — tidak di M161.

## §6. Risiko

- **Rewrite membangun ulang runtime** — action lain yang di-queue
  untuk runtime lama (history, dst.) harus di-drain dulu; bila urutan
  drain salah, action hilang diam-diam. Gate regresi M57/M100/M102/
  M104 + negctl M160 menangkap regresi traversal/fragment.
- **Preload/init script pasca-rewrite** — `setup_js_for` adalah jalur
  yang sama dengan navigasi, jadi preload (M108/M117) dan init script
  seharusnya terpasang ulang; builder WAJIB mengaudit dan mem-pin di
  gate bila ada yang tidak ikut (bukan asumsi).
- **Drain ganda dari realm berbeda** — guard sekali-per-evaluate harus
  ada; tanpa itu dua realm bisa men-queue dua rewrite dan dokumen
  kedua menimpa yang pertama tanpa jejak.
- **CDP arm sinkron menunggu load** — bila `load_html_no_push`
  gagal (mis. HTML kosong? bukan error — dokumen kosong valid),
  balas error `-32602` seperti `Page.navigate`, jangan gantung.
