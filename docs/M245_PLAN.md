# M245 Plan — Permukaan BiDi sisa (non-emulation)

Status: DIGAS El 2026-12-26 12:39 WIB opsi A utuh. Baseline resmi = M244 `8216dd0` DONE parent-verified ter-push publik e10fdeb ( battery 2166/0, regresi 438/440, known-fast median parent
24,1–24,7ms vs pin 50). Baseline BiDi diambil dari dispatch nyata, bukan
peta laporan: verifikasi independen 2026-12-25
(`~/workspace/research_notes/verifikasi-bidi-masbro-2026-12-25.md`) —
**41/69 command + 16/24 event** sudah ada; M242–M244 tidak menyentuh
permukaan BiDi (M244 hanya menambah gate BiDi-nya sendiri), dan grep pagi
ini mengonfirmasi enam nama gap di bawah masih nol di `dispatch.rs`.

## Kenapa ini kandidat seam sesudah M244

- Urutan yang sudah disepakati sejak verifikasi riset Mas Bro: 1a registry
  (M242) → 1b DOMParser (M243) → optimasi install (M244) → **BiDi permukaan
  sisa**, emulation milestone sendiri sesudahnya. Tiga yang pertama tuntas
  dalam dua hari; ini gilirannya, bukan kandidat baru.
- Yang masih putus buat klien BiDi nyata (Puppeteer `protocol:
  'webDriverBiDi'`): dialog, extra headers, response body lewat
  dataCollector, permissions, download behavior/events, event navigasi
  sisa, `script.message`. Itu permukaan yang disentuh skrip automation
  standar, bukan eksotica spek.
- Emulation sengaja TIDAK dicampur: 13/14 gap, tiap override menyentuh
  engine (geo/timezone/locale/UA/offline) dan scoping-nya satu mesin —
  gate sendiri. Print/screencast/setBypassCSP/webExtension/client-windows
  juga tetap belakangan (subsistem PDF, berat, atau `unsupported operation`
  jawaban sah).

## Scope yang diusulkan (satu milestone permukaan, urutan bangun di dalam)

1. **User prompt**: `browsingContext.handleUserPrompt` +
   event `userPromptOpened`/`userPromptClosed`. Ini satu-satunya bagian
   kerja engine, bukan tempelan dispatch: dialog sekarang auto-dismiss
   terintercept (M234), jadi perlu model prompt yang memblokir script
   sampai di-handle / timeout sesuai spek (accept/dismiss, userText buat
   prompt(), tipe alert/confirm/prompt/beforeunload). Kalau model blocking
   ternyata menuntut perubahan arsitektur realm yang besar, builder
   berhenti dan lapor — bagian ini boleh dipecah jadi milestone sendiri
   atas keputusan El, sisanya tetap jalan.
2. **Network**: `network.setExtraHeaders` (scoping global/userContext/
   navigable satu mesin, header diterapkan ke request berikutnya),
   `addDataCollector`/`removeDataCollector`/`disownData` + `getData`
   diselaraskan ke model spek (collector harus ada sebelum body dibuat;
   tanpa collector → `no such network data`). Ini menutup lubang
   kompatibilitas nyata: klien yang memanggil addDataCollector dulu
   sekarang kena `unknown method` sebelum getData sempat bekerja.
3. **Permissions**: `permissions.setPermission` (modul ekstensi spek)
   di atas model permission engine yang ada; state granted/denied/prompt
   per origin + userContext.
4. **Download**: `browser.setDownloadBehavior` +
   event `browsingContext.downloadWillBegin`/`downloadEnd`.
5. **Event navigasi sisa**: `fragmentNavigated`, `navigationAborted`,
   `navigationFailed` — melengkapi 7/14 event browsingContext yang ada,
   ordering terhadap navigationStarted/Committed/load dijaga.
6. **`script.message`** event (channel dari preload script), pasangan
   addPreloadScript yang sudah ada sejak lama.

Di luar scope eksplisit: emulation (13 command), print, screencast BiDi,
setBypassCSP, webExtension, getClientWindows/setClientWindowState,
setFileDialogBehavior, responseXML, batch Document/Element,
customElements. CDP tetap beku M21 — tidak ada permukaan CDP baru di
milestone ini.

## Gate yang diusulkan

Pola biasa, 8 cek BiDi (Puppeteer BiDi + raw WebSocket untuk yang tidak
dijangkau Puppeteer) + negctl binary M244 harus 0/8:

1. Dialog alert/confirm/prompt: userPromptOpened terbit, handleUserPrompt
   accept/dismiss (+userText) menentukan hasil di halaman, userPromptClosed
   menyusul; prompt tanpa handler tidak menggantung sesi selamanya.
2. setExtraHeaders: header sampai ke server (echo fixture), scoping
   navigable tidak bocor ke tab lain.
3. DataCollector: add → response body terbaca getData → disown →
   getData sesudahnya error spek; getData tanpa collector error.
4. setPermission granted/denied terbaca `navigator.permissions.query`.
5. Download behavior + kedua event dengan filename/URL benar.
6. fragmentNavigated pada hash change; navigationFailed pada host tak
   terjangkau lokal; urutan event tidak acak.
7. script.message dari preload script sampai ke subscriber.
8. Regresi permukaan lama: session/subscribe, evaluate, locateNodes,
   log.entryAdded tetap hijau; known-fast tetap < 50ms (milestone ini
   tidak menambah interface realm, jadi tidak ada alasan bergerak).

Full suites seperti biasa: battery/realtext/nodefault/stub/TND 104/47/
fuzz/M11, regresi acuan 438/440 (dua modern-probe eksternal kelas
tercatat), raw, Gate3, jscompat. Dashboard live selama kerja; builder
tidak commit; parent verifikasi + §7 + commit.

## Keputusan yang punyamu

- **(A) M245 utuh seperti di atas** — rekomendasiku; satu milestone
  permukaan koheren, dialog satu-satunya risiko ukuran dan sudah ada
  klausul berhenti-lapornya.
- **(B) Pecah dialog keluar** — M245 = network/permissions/download/event
  (murni dispatch + model kecil), handleUserPrompt milestone sendiri
  sesudahnya. Lebih cepat hijau, tapi dialog — gap paling terasa buat
  skrip Puppeteer — menunggu satu putaran lagi.
- **(C) Emulation dulu** — gap terbesar (13/14) tapi menyentuh engine di
  banyak titik; urutan verifikasi 25 Des menaruhnya sesudah permukaan ini.

Push M244 + update web + kabari Guin & Mas Bro tetap urutan pertama
seperti pola biasa, apa pun pilihan seam-nya.
