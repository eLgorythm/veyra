# Draf Plan M262 — Popover tuntas (seam sesudah M261 caches)

Disiapkan 2026-12-28 malam, audit read-only dari kode HEAD M260
(`89880d5`) + worktree M261 yang sedang berjalan (tidak disentuh).
Riset popover Guin yang ditugaskan pagi ini belum kembali (Guin di
jalur JIT), jadi draf ini murni dari kode; verifikasi spek resmi
tetap wajib sebelum builder jalan.

## Temuan audit: setengah jadi, dan separuhnya bocor ke visual

Yang sudah ada (document_batch.rs, runtime.rs):
- Refleksi atribut `popover` (auto/manual/hint, nilai tak dikenal
  jatuh ke manual — sesuai spek).
- `showPopover`/`hidePopover`/`togglePopover({force})` dengan state
  nyata `popover_open: HashSet<usize>`, `InvalidStateError` untuk
  tanpa atribut / sudah terbuka / belum terbuka.
- Event `beforetoggle` (cancelable saat show) + `toggle` dengan
  `ToggleEvent` asli (oldState/newState).

Yang belum ada — dan ini mengubah bentuk scope-nya:
1. **Popover tertutup ikut ter-render.** UA stylesheet
   (veyra-style/computed.rs) tidak punya aturan `[popover]` sama
   sekali; dialog punya `dialog{display:none}` + `dialog[open]`,
   popover tidak. Jadi `<div popover>` yang belum pernah dibuka
   tampil seperti div biasa di paint/screenshot. Ini bukan gap
   fitur, ini kebenaran visual yang salah hari ini.
2. **State JS tidak menyambung ke style/layout/paint.** Tidak ada
   `:popover-open` di selector/matching, tidak ada `::backdrop`
   untuk popover (::backdrop yang ada khusus dialog M222), popover
   terbuka tidak masuk top layer (paint/display.rs top layer hanya
   mengumpulkan modal dialog, urut `dialog_top_seq`).
3. **Tidak ada invoker.** `popovertarget`/`popovertargetaction`
   nol di seluruh crates — pola deklaratif yang paling umum dipakai
   halaman nyata (`<button popovertarget="x">`) tidak bekerja.
4. **Semantik auto belum jalan.** `popover_set_showing` tidak
   menutup popover auto lain saat satu dibuka (eksklusivitas auto),
   tidak ada light-dismiss (klik di luar / Escape), komentar kode
   sendiri mencatatnya sebagai remainder. Event `toggle` juga
   masih sinkron, spek mengantrekannya.

## Usulan scope Tier 1 (satu milestone, sekelas caches)

1. UA stylesheet: `[popover]:not(:popover-open){display:none}`
   bentuk speknya, plus gaya dasar popover terbuka (position fixed,
   margin auto, border/padding/background) meniru pola dialog[open]
   yang sudah ada. Ini menutup temuan 1.
2. `:popover-open` sebagai pseudo-class nyata di selector+matching,
   state dibaca dari sumber yang sama dengan `popover_open` —
   satu sumber kebenaran, bukan salinan kedua.
3. Top layer: generalisasi pengumpulan modal dialog M222 jadi
   daftar top-layer berurutan (dialog modal + popover terbuka
   berbagi urutan tampil), `::backdrop` popover memakai jalur
   backdrop dialog yang sudah ada.
4. Invoker: `popovertarget` + `popovertargetaction`
   (toggle/show/hide) di aktivasi button/input, termasuk refleksi
   IDL-nya bila murah.
5. Semantik auto: membuka auto menutup auto lain (dengan event
   masing-masing), light-dismiss klik-di-luar + Escape lewat
   routing input yang sudah ada untuk dialog; manual tidak
   light-dismiss, hint mengikuti aturan spek sebatas yang teruji.
6. Event `toggle` diantrekan (task), bukan sinkron, bila antrean
   task yang ada menampungnya tanpa mesin baru; kalau tidak,
   label jujur sebagai remainder lagi.

Di luar scope (label terang): anchor positioning popover,
`command`/`commandfor` invoker commands, transisi
`@starting-style`/allow-discrete, fullscreen (antrean sendiri).

## Gate usulan

- Negctl binary M261: halaman popover tertutup harus terlihat
  (bukti temuan 1) sebelum, tersembunyi sesudah.
- Screenshot paint: popover tertutup absen, terbuka di atas konten
  + backdrop, urutan dua popover/dialog benar.
- Playwright CDP + Puppeteer BiDi: invoker klik buka/tutup,
  eksklusivitas auto, light-dismiss, Escape, event
  beforetoggle/toggle urutan+cancel, `:popover-open` match.
- Battery/regresi/TND tidak turun; known-fast tetap <50ms
  (milestone ini tidak menambah interface realm).

## Risiko / klausul berhenti

- Generalisasi top layer menyentuh paint dialog M222 — regresi
  dialog modal adalah risiko utama; gate dialog lama wajib hijau
  apa adanya, bukan disesuaikan.
- Kalau light-dismiss butuh routing input baru di luar jalur
  dialog yang ada, berhenti dan lapor: Tier 1 tetap bernilai tanpa
  itu (temuan 1–4), light-dismiss jadi tier 2.

Rekomendasi: ini M262 sesudah M261 caches DONE, sebelum fullscreen.
Alasannya bukan cuma antrean — popover tertutup yang ikut tampil
adalah satu-satunya gap antrean yang membuat halaman nyata salah
gambar hari ini.
