# Draf Plan M265 — CSS Animations + Transitions Tier 1 (2026-12-29)

Status: DRAF persiapan seam, belum Gas El. Urutan yang diusulkan:
push M263 → M264 selector pseudo-class → M265 ini → anchor positioning parkir.
Bahan: riset Guin 2026-12-29 (6/6) + verifikasi independen ke kode HEAD lokal
`bbef0f8` (M263) siang ini. Tidak ada kode diubah.

## Verifikasi independen (klaim riset vs kode)

1. `@keyframes` memang unknown at-rule: `crates/veyra-css/src/cssom.rs:23`
   mendaftarnya di unknown at-rules; `cssom_bindings.rs:20` keyframes mutation
   tidak didukung. Properti `animation-*`/`transition-*`: nol kemunculan di
   `veyra-css`/`veyra-style`. Klaim Guin terkonfirmasi.
2. Mesin WAAPI M258 bisa dipakai ulang persis seperti kata Guin:
   `crates/veyra-style/src/animation.rs` overlay per node, sampling/composite
   di `veyra-js/src/waapi_bindings.rs`, nilai animasi masuk computed
   style/layout/paint tanpa menyentuh atribut `style`.
3. Temuan presisi yang belum disebut eksplisit: cascade Veyra
   (`veyra-style/src/cascade.rs`) sudah punya `Origin::Animation` rank 3
   (di atas inline normal, di bawah author `!important`), tapi **belum ada
   rank Transition**. Per CSS Cascade 5 urutannya Transition > author
   `!important` > Animation > author normal. Jadi kerja cascade M265 bukan
   "tambah origin" generik — spesifik: satu varian `Origin::Transition`
   rank tertinggi di bawah UA `!important`, plus overlay kedua (atau overlay
   yang sama dengan rank per-entri).
4. Anchor positioning (riset Machi) juga terkonfirmasi absen total: grep
   `anchor` di css/style/layout hanya komentar bench/layout lama, nol
   properti. Biaya layout-level + pemakaian nyata belum ada angka resmi —
   parkir sesudah M265 tetap penilaian yang benar.

## Scope Tier 1 yang diusulkan

- Parser `@keyframes`: from/to/persen, selector invalid membatalkan rule,
  duplikat persen belakangan menang, `!important` di keyframe diabaikan,
  timing function per segmen.
- Properti `animation-*` longhand + shorthand (reset, dua nilai waktu =
  duration lalu delay), koordinasi daftar (name/duration/delay/iteration/
  direction/fill/play-state).
- `transition-*` longhand + shorthand; triggering dari diff before-change
  vs after-change style untuk properti transitionable; reversing dengan
  shortening factor dasar.
- Origin Transition di cascade (temuan 3 di atas) + overlay nilai transisi.
- Events: `animationstart/iteration/end/cancel`,
  `transitionrun/start/end/cancel`.
- `CSSAnimation`/`CSSTransition` sebagai subclass `Animation` yang sudah
  ada, ikut `getAnimations()`; perubahan deklarasi CSS membuat/menghapus
  objeknya, script pause/seek menang atas deklarasi sampai CSS berubah lagi.
- Gate dua jalur CDP (Playwright) + BiDi (Puppeteer) pola biasa, termasuk
  negative control: `!important` mengalahkan animation tapi kalah dari
  transition; properti layout vs transform/opacity.

## Tier 2 / parkir jujur

`animation-composition`, `animation-timeline`/scroll-driven,
`@starting-style`, `transition-behavior: allow-discrete`, `linear()` easing,
animasi pseudo-element. Dilabeli absen, bukan diklaim.

## Risiko utama

- Layout per-frame di paint CPU tiny-skia: transform/opacity murah,
  properti layout (width/top) membayar layout+paint tiap frame. Tier 1
  tetap terima semua properti transitionable, tapi gate wajib mengukur
  biaya frame-nya dan melabeli apa adanya.
- Memori before-change style per elemen bertransisi + clock bersama WAAPI.
- `prefers-reduced-motion`: media feature emulation M250 hanya 2/29 fitur;
  cek dulu apakah reduced-motion termasuk — kalau belum, itu pekerjaan
  kecil yang menumpang, bukan diam-diam dianggap ada.
- Interaksi M264: `:hover` yang baru hidup akan jadi pemicu transition
  paling umum di halaman nyata — alasan M264 sebelum M265, bukan sesudah.

## Yang tidak dilakukan draf ini

Tidak mengubah kode, tidak memulai milestone, tidak menggeser pilihan
push M263 yang masih menunggu El.
