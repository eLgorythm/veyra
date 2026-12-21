# M45 — `computed_styles` profiling + fix (Wikipedia)

Status: **DONE — selesai & terverifikasi mandiri 2026-11-09
~17:15 WIB.** `computed_styles` Wikipedia release 2,62 →
median parent 1,804 dtk (−31%, Gate 1 ≤ 1,83 dtk); matcher loop
−73% (1,462 → 0,396 dtk); Playwright goto release median parent
6.890 ms (dari 8.534 ms M44). Baterai 851/871/851/9/35/36/106,
hash M11 ✓✓, fuzz 2000/2000, regresi 8 Gate 1 + 18 Gate 2 +
BiDi hijau. Bukti: `docs/STYLE_PROFILE_EVALUATION.md` §7.
Sisa: debug goto Wikipedia masih timeout 10 dtk; kenaikan
customs pasca-fix (laporan agent, belum parent-reproduksi)
jadi target H1 berikutnya.

CATATAN: plan decode gambar paralel yang semula bernama M45
dipindah ke `docs/M45_DECODE_DRAFT_SUPERSEDED.md` — data
Phase A M44 membuktikan win-nya kecil di Wikipedia (decode
0,04 dtk release), jadi urutan berubah atas rekomendasi
parent + ketukan El.

## §0. Yang sudah diaudit parent (jangan audit ulang dari nol)

Target: `Engine::computed_styles()` (`crates/veyra-engine-api/
src/lib.rs:1934`) → `StyleEngine::compute` (`crates/veyra-style/
src/computed.rs:557`) → `compute_map` (computed.rs:440) →
`compute_element` per elemen (computed.rs:310).

Per elemen, `compute_element` melakukan:
1. `parse_inline_style_for` (computed.rs:161) — early-out bila
   tanpa atribut `style` (murah, BUKAN tersangka).
2. `collect_matched_declarations` (`cascade.rs:67`) — kandidat
   dari `RuleIndex` + full matcher per kandidat.
3. `winning_declarations` (`cascade.rs:129`) — cascade sort.
4. Split customs/regular; **`parent_customs.clone()` +
   `customs.clone()` ke `out`** — clone SELURUH map custom
   properties parent per elemen (Vector 2022 memakai banyak
   CSS var — tersangka H1).
5. `resolve_custom` per nama custom property.
6. Loop `all_props` (~72 properti): tiap properti
   `regular.iter().find(...)` (linear scan) + `resolve_var`
   + insert ke `out.values` (FxHashMap pre-sized 80 — fix M12;
   catatan M12: di fixture resize, hotspot-nya map ini,
   BUKAN matching — tapi itu fixture UA-only, BUKAN halaman
   nyata; JANGAN ekstrapolasi).
7. `RuleIndex` (`compiled.rs:153`): bucket by_id/by_class/by_tag
   + `other` (semua rule tanpa id/class/tag key). `candidates()`
   mengalokasi `Vec<usize>` + sort + dedup PER ELEMEN, dan
   bucket `other` dibayar SETIAP elemen (tersangka H3/H5).
8. `ensure_compiled` (computed.rs:549) membangun compiled rules
   + index SEKALI per perubahan sheet (cached) — BUKAN per
   compute. Bukan tersangka.

## §1. Baseline (M44 Phase A, terukur — bukan klaim)

- `computed_styles` Wikipedia: **10,84 dtk debug / 2,62 dtk
  release** (timer langsung, log mentah `m44-logs/
  phase-a-timing2.txt`).
- CLI release total 11,06 → 8,01 dtk; Playwright goto median
  8.534 ms (agent) / 8.107 + 7.884 ms (parent).
- Konteks: decode 0,67/0,04 dtk, parse+setup 0,30/0,06 dtk —
  keduanya BUKAN bottleneck. `computed_styles` adalah 31%
  dari load release.
- Baterai pasca-M44: default 851, real-text 871, no-default
  851, stub 9, paint 35, bidi 36, devtools 106; fuzz
  2000/2000; hash M11 style + geometry TIDAK BOLEH BERGERAK.

## §2. Fase A — ukur dulu (wajib, sebelum fix apa pun)

Instrumentasi SEMENTARA `[m45-timing]` di `compute_element`
/ `compute_map` (timer `Instant` per fase + counter
agregat `Cell<u64>` — BUKAN per-node timer; lihat M11–M20
soal distorsi). Ukur di CLI release `veyra navigate`
Wikipedia (median 3 run):
- Hitungan: jumlah elemen, jumlah compiled rule, ukuran
  bucket `other`, rata-rata kandidat/element, rata-rata
  custom properties per elemen (parent customs size).
- Split waktu: inline-parse vs matching (kandidat +
  matcher) vs winning/cascade vs customs clone+resolve vs
  loop `all_props` vs insert map.
- Tulis hasilnya di `docs/STYLE_PROFILE_EVALUATION.md` §2.
- **Hapus instrumentasi sesudahnya** (grep 0 cocok —
  pola M44).

## §3. Fase B — perbaiki SATU hotspot terukur saja

Hipotesis (BUKAN resep — pilih dari data Fase A):
- H1: clone map customs per elemen → share `Rc` (immutable,
  clone-on-write hanya bila elemen mendefinisikan var baru).
- H2: loop `all_props` + `find()` linear per properti →
  index winners sekali (map/array by PropertyId) sebelum loop.
- H3: `candidates()` alokasi+sort+dedup per elemen → buffer
  reuse / dedup tanpa sort / smallvec.
- H4: matcher pada bucket `other` → kunci selector lebih
  tajam (rightmost compound) atau pre-filter tambahan.
- H5: `winning_declarations`/cascade_sort per elemen →
  kurangi alokasi / sortir hanya bila perlu.
- H6: apa pun yang Fase A tunjuk (tulis mekanismenya).

Aturan: SATU fix (atau satu rangkaian koheren untuk SATU
fase). Hash M11 style + geometry HARUS identik (bila
bergerak, fix SALAH — revert, jangan update hash).
Nilai computed HARUS identik (hash adalah penjaganya).
**Tanpa thread** — paralelisasi style (ala Stylo) butuh
refactor DOM `Rc<RefCell>` → `Arc<RwLock>` dan di luar scope
milestone ini. Tanpa perubahan perilaku publik.

**Bila Fase A membuktikan tidak ada fix yang lolos Gate 1,
milestone DITUTUP di profiling + docs (preseden M18–M20) —
jangan memaksa fix.**

## §4. Gates

- **Gate 0:** §2 terisi angka (bukan narasi): hitungan +
  split waktu + hipotesis terpilih dengan alasannya.
- **Gate 1:** `computed_styles` Wikipedia (CLI release,
  median 3) **≤ 1,83 dtk** (≥ 30% di bawah baseline 2,62 dtk)
  DAN goto release Playwright tidak regresi dari median
  8,5 dtk. Debug diukur juga (informasional — target
  release).
- **Gate 2:** baterai ≥ baseline M44 (851/871/851, stub 9,
  paint 35, bidi 36, devtools 106), hash M11 style +
  geometry ✓✓, fuzz release 2000/2000, regresi 8 Gate 1 +
  18 Gate 2 + Gate 3 BiDi hijau.
- **Gate 3:** `grep -rn "m45-timing" crates/` = 0; tidak ada
  server nyasar sesudah run.

## §5. Out of scope

Layout, parse, fetch (M44), decode (draft tersimpan di
`M45_DECODE_DRAFT_SUPERSEDED.md`), preload scan (M46),
innerText, localStorage, DNS, thread untuk style/layout,
perubahan API publik style engine.

## §6. Jebakan (dari M11–M44)

- Hash M11 adalah guardrail — bila bergerak, revert.
- Jalankan suite + gate BERURUTAN di VM idle (variance
  ~1,5×; gate timing-sensitif flake bila ada cargo test
  bersamaan — preseden M44).
- Log verifikasi ke `~/workspace/m45-logs/` (bukan /tmp).
- Gate script TIDAK me-rebuild binary — `cargo build
  --offline` dulu sebelum gate Playwright/CDP.
- Jangan pakai `pkill -f "veyra devtools"` (membunuh shell
  sendiri) — cek `ps aux | grep "[v]eyra"`, kill by PID.
- Node gate script di `crates/veyra-devtools/tests/client/`
  (ESM `.mjs`); `VEYRA_BIN` override untuk binary release.
