# M72 — Ukur penyebab goto lambat (MEASURE, bukan fix)

## §0. Konteks + penomoran

El memilih "Ukur penyebab goto lambat dulu" (2026-11-12 00:57 WIB) dari daftar
pasca-M71. Maka **M72 = pengukuran ini**; implementasi protokol Playwright
yang tadinya M72 **geser ke M73**. Urutan fix sesudah pengukuran mengikuti
hasil pengukuran, bukan tebakan.

Pertanyaan yang harus dijawab dengan angka: dari goto 1,4–46 dtk yang terlihat
di probe M71, berapa bagian yang berasal dari (a) binary debug vs release,
(b) jaringan live (variansi + TLS + round-trip), (c) fase-fase engine
(parse / style / layout / paint / JS / subresource), (d) overhead driver
(CDP/BiDi round-trip + spawn server)? Hari ini ketiganya tercampur dalam satu
angka `goto ms`, jadi tidak ada yang bisa diputuskan.

Angka yang sudah diketahui (semua parent-verified, jangan dikutip ulang tanpa
sumber):
- M43: Wikipedia goto ~18,5 dtk (debug, live). M44: release goto ~8,5 dtk
  setelah fetch konkuren (cap 6) + DCL awal. M45: `computed_styles` release
  2,62 → 1,804 dtk. M46: release goto 4,95 dtk (preload on) vs 5,37 dtk (off).
  M47: `computed_styles` release median 576 ms pasca-CoW. M70: compute
  release 46,6 → 23,9 ms pada dokumen 2.005 elemen, debug +71% (121 → 210 ms).
- M71 probe (binary DEBUG, situs live): goto 1,4–46 dtk, bervariasi sampai ~8×
  antar-run (vue 38.172 → 4.510 ms). Angka goto probe BUKAN benchmark.
- Aturan berdiri sejak M70: gate timing adalah gate release-profile.
  Peringatan M47: 1 core sibuk → 2,3× pada timer yang sama; absolut
  lintas-sesi tidak bisa diandalkan — median same-session saja.

## §1. Tujuan (ukur saja)

Bangun harness pengukuran permanen + dokumen evaluasi berisi tabel penyebab
goto yang terpisah dan terurut. Seperti M69: **nol perbaikan, nol optimasi**.
Keputusan fix (dan urutannya) diambil El dari tabel hasil, bukan dari
milestone ini.

## §2. Metode — tiga pemisahan, masing-masing wajib

### (A) Release vs debug, fixture sama, mesin sama
Setiap angka dilaporkan berpasangan release/debug pada fixture yang sama di
sesi yang sama. Binary debug HANYA sebagai kolom pembanding, bukan target.

### (B) Tanpa jaringan dulu, live hanya kolom referensi
Semua pengukuran utama memakai server lokal 127.0.0.1 (tanpa jaringan
eksternal). Live Wikipedia HANYA satu kolom referensi (satu run, dilabeli
"live, tidak stabil") — bukan angka yang diadu.

### (C) Pecah per fase, bukan satu angka goto
Fase yang harus dipisah (jalur `navigate_network_impl`,
`crates/veyra-engine-api/src/lib.rs:3071`):
1. document fetch (jaringan, termasuk TLS bila live),
2. parse,
3. style compute (`computed_styles`),
4. layout,
5. paint / composite,
6. evaluasi JS (termasuk script eksternal),
7. fetch subresource (cap 6, preload thread),
8. ekor DCL → load,
9. overhead driver (round-trip CDP/BiDi + spawn server, diukur terpisah).

Hari ini TIDAK ADA timer fase di jalur navigasi (satu-satunya `Instant` di
engine-api ada di `composite()` dan `tick_js`). Builder menambahkan timer
fase di jalur tersebut, atau mengukur dari luar lewat event yang sudah ada —
yang penting: timer TIDAK BOLEH mengubah perilaku (M11 hashes tidak boleh
bergerak, battery/regressi tidak boleh berubah).

## §3. Infrastruktur yang sudah ada — pakai, jangan bikin baru

- `veyra bench` (`crates/veyra-cli/src/bench.rs`, 1.563 baris, median of 7,
  label build debug/release sudah dicetak): parser bench
  (`article_markup`, small/medium/large), CSS bench, layout bench dengan
  `--profile` (tabel per-fase, M12 Fase A), paint, compositor, net bench
  (server lokal 127.0.0.1, tanpa jaringan eksternal — pola yang dipakai
  ulang), JS bench, resource bench (server lokal, halaman + CSS + JS +
  gambar), module bench, resize bench. Pengukuran goto masuk sebagai
  **bagian bench baru di sini**, bukan tool baru.
- `crates/veyra-devtools/tests/client/latency-bench.mjs` (M21 Fase 3):
  pola pengukuran sisi-driver — server fixture lokal, median of 7, binary
  release. Script ini mengukur startup / evaluate / screenshot, TAPI TIDAK
  mengukur goto. Tambahkan script saudara (atau perluas script ini) yang
  mencatat `page.goto` → DCL pada fixture lokal, release vs debug.
- Fixture: `tests/fixtures/*.html` hanya halaman kecil. Tidak ada fixture
  lokal skala-Wikipedia — generate dari generator bench yang sudah ada
  (`article_markup`, `gen_blocks`) sampai orde 9.172 styled element (angka
  live Wikipedia M69), plus halaman berat-subresource (pakai pola
  resource-bench) dan halaman berat-JS. Jangan salin HTML Wikipedia live
  (subresource-nya membuat salinan lokal tidak setia).

## §4. Gates

- **Gate 1 (bench):** bagian bench baru jalan di binary debug DAN release,
  median of 7, angka per fase konsisten dalam satu sesi (sebaran dilaporkan,
  bukan hanya median).
- **Gate 2 (driver):** script sisi-driver mencatat goto → DCL pada fixture
  lokal, release vs debug, median of 7; overhead driver (spawn + round-trip)
  dilaporkan sebagai baris sendiri.
- **Gate 3 (nol-drift):** battery + regresi + Gate 3 + fuzz 2000/2000 sama
  dengan baseline M71 (default 1205, real-text 1225, no-default 1205,
  stub 45, true-no-default 70/47 set identik, M11 ✓✓, paint 38, bidi 85,
  devtools 106, regresi 73/73 efektif, raw 9/9, Gate 3 23/23). Timer fase
  adalah instrumentasi, bukan perubahan perilaku.

## §5. Deliverables

1. Bagian bench baru di `crates/veyra-cli/src/bench.rs` (+ test bila perlu).
2. Script pengukuran sisi-driver (client dir devtools atau bidi).
3. `docs/GOTO_LATENCY_EVALUATION.md` §§1–6 (builder) + §7 (parent):
   tabel penyebab terpisah (A × B × C), median + sebaran, dan rekomendasi
   fix BERURUTAN berdasarkan angka — rekomendasi saja, bukan eksekusi.
4. 1 baris ROADMAP. ENGINE_DECISIONS + ARCHITECTURE bila ada keputusan
   instrumentasi yang perlu dicatat.

## §6. Bukan tujuan (jangan dikerjakan)

- Optimasi apa pun (termasuk yang "jelas" dari hasil ukur). Fix adalah
  milestone berikutnya, dipilih El.
- Benchmark situs live sebagai angka utama. Live hanya kolom referensi.
- Keputusan Boa → V8, atau perubahan arsitektur apa pun.
- Fixture yang menghubungi jaringan eksternal.
