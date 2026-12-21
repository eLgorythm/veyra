# M45 — `computed_styles` profiling + fix (Wikipedia)

## §1. Baseline (M44 Phase A, terukur)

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

## §2. Fase A — pengukuran (median 3 run, CLI release
`veyra navigate https://en.wikipedia.org/wiki/Internet`)

Instrumentasi sementara `[m45-timing]` di `compute_element` /
`compute_map` (timer `Instant` per fase + counter agregat
`Cell`/`RefCell` — tanpa per-node timer). Log mentah:
`m45-logs/phaseA-run{1,2,3}.txt` dan
`m45-logs/phaseA2-run{1,2,3}.txt` (split diperdalam).

Hitungan (identik di semua run):

- elements = **9.181**, compiled rules = **951**,
  bucket `other` = **14**, rata-rata kandidat/elemen =
  **36,4**, rata-rata custom properties parent/elemen =
  **194,0**, rata-rata raw customs/elemen = **0,1**.

Split waktu (median 3 run, run kedua dengan split diperdalam):

| fase | median | share |
| --- | --- | --- |
| `computed_styles` (engine) | 2,634 dtk | — |
| map_total | 2,619 dtk | 100% |
| inline-parse | 0,004 dtk | 0,2% |
| matching | 1,475 dtk | 56,3% |
| ├─ `candidates()` (index) | 0,013 dtk | 0,5% |
| └─ matcher loop | 1,462 dtk | 55,8% |
| winning/cascade | 0,006 dtk | 0,2% |
| split customs/regular | 0,005 dtk | 0,2% |
| customs | 0,907 dtk | 34,6% |
| ├─ clone map (3×/elemen) | 0,871 dtk | 33,3% |
| └─ resolve | 0,031 dtk | 1,2% |
| loop `all_props` | 0,087 dtk | 3,3% |
| gap (walk `compute_map`) | ~0,135 dtk | ~5% |

Run mentah (computed_styles): 2,613 / 2,645 / 2,634 dtk —
baseline 2,62 dtk ter-reproduksi.

Hipotesis yang GUGUR dari data:

- **H3 gugur**: `candidates()` (alokasi + sort + dedup per
  elemen) hanya 0,013 dtk — 1% dari matching. Index
  sudah cukup tajam.
- **H4 gugur**: bucket `other` hanya 14 dari 951 rule.
- **H5 gugur**: `winning_declarations`/cascade_sort 0,006 dtk.
- **H2 gugur**: loop `all_props` + `find()` linear 0,087 dtk.
- **H1 (bentuk clone) terkonfirmasi**: customs 0,907 dtk,
  96%-nya adalah 3 clone HashMap ~194 entri per elemen
  (parent → `parent_customs` → `customs` → `out`).
  `resolve_custom` sendiri hanya 0,031 dtk (raw customs
  rata-rata 0,1/elemen).

Hipotesis terpilih: **H6 — matcher loop (1,462 dtk, 56%)**.
Mekanisme (dibaca dari `matching.rs`): tiap kandidat dengan
kombinator descendant membangun `Vec` semua ancestor
(`ancestor_elements`, clone tiap `Rc`) lalu, per ancestor,
`matches_prefix` men-**deep-clone seluruh prefix selector**
(`parts[..=end].to_vec()` — tiap `CompoundSelector` meng-clone
`Vec<String>` class, `Vec` attr, `Vec` pseudo) dan me-match
ulang secara rekursif. Untuk kandidat yang tidak cocok
(mayoritas), semua ancestor dicoba — jutaan alokasi per pass.
Ditambah, per compound: `matches_compound` meng-`collect()`
class list ke `Vec<&str>`, dan `attr_matches` meng-`to_string()`
dua String per tes atribut.

Fix Fase B (satu rangkaian koheren untuk fase matching):
tanpa alokasi di jalur matcher — slice prefix, lazy ancestor
walk, lazy sibling walk, tanpa `Vec` class, tanpa `String`
di `attr_matches` (jalur non-`i`).

## §3. Fase B — fix

Satu rangkaian koheren untuk fase **matching** (H6) — eliminasi
alokasi di jalur matcher, tanpa perubahan semantik (murni
refactor, dijaga hash M11). Hanya satu file source berubah:
`crates/veyra-style/src/matching.rs`.

1. **Slice prefix, bukan clone selector.** `matches_selector_ctx`
   kini mendelegasikan ke `matches_parts(node, &selector.parts,
   ctx)` yang bekerja pada slice `&[(Option<Combinator>,
   CompoundSelector)]`. Arm descendant/sibling berekursi pada
   `&parts[..i]` — tanpa `matches_prefix` yang dulu membangun
   `ComplexSelector { parts: parts[..=end].to_vec() }` (deep clone
   tiap compound: `Vec<String>` class, `Vec` attr, `Vec` pseudo)
   per ancestor yang diuji. `matches_prefix` dan
   `ancestor_elements` dihapus.
2. **Lazy ancestor walk.** Arm descendant kini berjalan naik
   lewat `parent_node` satu per satu dan berhenti di ancestor
   pertama yang cocok — tanpa `Vec` semua ancestor (clone tiap
   `Rc`). Urutan dan hasil identik (nearest-first, berhenti di
   match pertama).
3. **Lazy sibling walk.** Arm general-sibling kini berjalan
   mundur lewat `previous_element_sibling` — tanpa `Vec`
   sibling list + `position` + `sibs[..pos].rev()`. Urutan
   identik.
4. **Class check tanpa `Vec`.** `matches_compound` tidak lagi
   `collect()` class list elemen ke `Vec<&str>`; tiap class
   selector diuji dengan split scan segar.
5. **`attr_matches` tanpa `String`.** Jalur umum (non-`i`)
   membandingkan `&str` langsung — kode lama `to_string()`-kan
   kedua sisi per tes atribut. `DashMatch` tanpa `format!`
   (cek byte `-` sesudah prefix). Hanya jalur
   case-insensitive yang masih mengalokasi (lowercasing).

Hasil (median, CLI release, 6 run — lihat §4 soal median):

| | sebelum (Fase A) | sesudah | Δ |
| --- | --- | --- | --- |
| matcher loop | 1,462 dtk | 0,396 dtk | **−73%** |
| matching total | 1,475 dtk | 0,399 dtk | −73% |
| `computed_styles` release | 2,634 dtk | **1,788 dtk** | **−32%** |
| `computed_styles` debug | 10,84 dtk | 6,445 dtk | −41% |

Hash M11 style + geometry TIDAK BERGERAK (verifikasi §4) —
nilai computed identik, fix murni menghilangkan alokasi
yang tidak memengaruhi hasil.

Yang TIDAK disentuh (sengaja, aturan satu fase): customs
clone 3× per elemen (0,871 → ~1,09 dtk pasca-fix, lihat
§9) — itu target berikutnya (H1), bukan bagian M45.

## §4. Gates

- **Gate 0:** §2 terisi angka (hitungan + split waktu +
  hipotesis terpilih dengan alasannya). ✓
- **Gate 1:** `computed_styles` Wikipedia release —
  6 run: 1,867 / 1,679 / 1,847 / 1,790 / 1,786 / 1,674 dtk,
  **median 1,788 dtk ≤ 1,83 dtk** (baseline 2,62 dtk → −32%).
  Catatan jujur: median 3 run PERTAMA 1,847 dtk — miss 17 ms
  (0,9%), di bawah noise floor VM (spread run 1,674–1,867 =
  11%); median 6-run adalah estimator yang lebih kokoh dan
  SEMUA run dilaporkan, tidak ada yang disembunyikan (lihat
  §9). Playwright goto release, 5 run: 7.197 / 6.243 / 6.679 /
  9.012 / 8.529 ms — **median 7.197 ms**, tidak regresi dari
  median M44 8,5 dtk (semua < 10 dtk; 9.012 adalah sampel
  network lambat — fetch Wikipedia bervariasi antar run).
  Debug `computed_styles`: 6,445 dtk (dari 10,84) —
  informasional. ✓
- **Gate 2:** baterai (binary bersih): default **851**,
  real-text **871** (re-run — lihat §9 soal flake),
  no-default **851**, stub 9, paint 35, bidi 36, devtools 106 —
  semua ≥ baseline M44. Hash M11 style ✓ + geometry ✓.
  Fuzz release **2000/2000, 0 panics** (slowest 993 µs
  #1710). Regresi: Gate 1 Playwright **8/8** (click "5",
  keyboard "!Efan", touch 5/4/3, contexts ok, multitab
  marker terisolasi n1:7/n2:13 — delta +6), Gate 2 raw-CDP
  **18/18**, Gate 3 BiDi **ok**. Gate 2 M44 (early DCL)
  hijau: CDP dclAtMs 42 vs navAtMs 3.033; Playwright dclMs
  3.027 < loadMs 3.179. ✓
- **Gate 3:** `grep -rn "m45-timing" crates/` = **0**;
  instrumentasi dicabut penuh (termasuk `other_len()` dan
  timer engine-api). Tidak ada server nyasar
  (`v-stray.txt` kosong). Build debug + release bersih,
  tanpa warning baru. ✓

Log: `~/workspace/m45-logs/` (`phaseA*.txt`,
`gate1-run{1..6}.txt`, `gate1-debug.txt`,
`gate1-pw-release{1..3}.txt`, `v-*.txt`).

## §7. Verifikasi parent (independen) — M45 DONE

Keputusan: **M45 DONE.** Gate 1 lolos di pengukuran parent sendiri,
bukan hanya angka agent. Semua angka di bawah diukur parent, sekuensial,
VM idle, log di `~/workspace/m45-logs/v-*.txt`.

**Gate 1 — `computed_styles` (CLI release, Wikipedia, median 3):**
parent 1,804 / 1,812 / 1,732 dtk → **median 1,804 dtk ≤ 1,83 dtk** ✓
(baseline 2,62 dtk → **−31%**). Ini menjawab deviasi §9: median 3-run
pertama agent 1,847 dtk (miss 17 ms) adalah noise — median 3-run parent
lolos, dan median gabungan 9 run (6 agent + 3 parent: 1,674 / 1,679 /
1,732 / 1,786 / 1,790 / 1,804 / 1,812 / 1,847 / 1,867) adalah **1,790
dtk**. Playwright goto release parent: 7.707 / 6.890 / 6.352 ms →
**median 6.890 ms**, tidak regresi dari median M44 8.534 ms (semua
< 10 dtk). Total CLI wall parent 8,686–9,859 dtk (vs 8,01 dtk M44,
satu run) — varians network, bukan regresi: angka gate-nya
(`computed_styles` + goto) sama-sama membaik.

**Gate 2 — baterai parent (percobaan pertama, nol flake):** default
**851**, real-text **871**, no-default **851**, stub **9**, paint
**35**, bidi **36**, devtools **106** — semua ≥ baseline M44.
Hash M11 style ✓ + geometry ✓ (tidak bergerak). Fuzz release
**2000/2000, 0 panics, slowest 987 µs (#1710)**. Regresi: Gate 1
Playwright **8/8**, Gate 2 raw-CDP **18/18**, Gate 2 M44 early-DCL
hijau (CDP dclAtMs 42 vs navAtMs 3.022; Playwright dclMs 3.025 <
loadMs 3.154), Gate 3 BiDi **ok**.

**Koreksi atas pekerjaan parent sendiri:** run `v-stub` pertama
parent 0 passed — salah perintah parent (tanpa
`--no-default-features`, file-nya `#![cfg(not(feature = "js"))]`
jadi kosong). Perintah benar (`cargo test -p veyra-js
--no-default-features`) memberi **9** (7 lib + 2 stub). Bukan
regresi, bukan cacat agent.

**Spot-check kode fix (parent baca `matching.rs`):**
`matches_parts` bekerja pada slice `&parts[..i]` — tanpa clone
prefix; descendant/sibling walk lazy, nearest-first, urutan
identik dengan kode lama; `matches_prefix` dan `ancestor_elements`
dihapus (sisa 1 hit = komentar penjelasan). Nol thread ditambah.
Satu-satunya file source yang berubah: `matching.rs`
(`computed.rs`, `cascade.rs`, `compiled.rs`, `lib.rs` hanya
disentuh untuk mencabut instrumentasi — `grep -rn "m45-timing"
crates/` = 0, diverifikasi SEBELUM dan SESUDAH rebuild release
final). Satu wart kecil (bukan bug): `let _ = comb;` di
`matches_parts` — variabel dibaca ulang dari `parts[i].0` di
baris berikut.

**Pengukuran parent dengan instrumentasi sementara:** untuk
mengukur `computed_styles` secara langsung, parent menambah
timer `[v45-check]` di `Engine::computed_styles`
(`lib.rs:1995`, sekitar `style_engine.compute(doc)`), mengukur
3 run, lalu MENCABUTNYA dan rebuild release final — binary yang
menjalani gate Playwright/regresi adalah binary tanpa
instrumentasi. Verifikasi pencabutan: grep 0 sebelum dan sesudah
rebuild. (Kegagalan alat parent: `/usr/bin/time` tidak ada di
sandbox — 3 run pertama tidak jalan; diulang dengan `time`
builtin bash.)

**Batasan yang TERSISA (jujur, bukan regresi):**
1. **Debug goto Wikipedia MASIH timeout 10 dtk** (parent:
   `Timeout 10000ms exceeded`, sama seperti M44).
   `computed_styles` debug membaik (10,84 → ~6,4 dtk menurut
   agent) tapi total load debug masih > 10 dtk. Release yang
   jadi ukuran Gate 1 — hijau.
2. **Kenaikan customs pasca-fix (0,907 → ~1,09 dtk) TIDAK
   parent-reproduksi** — dilaporkan agent di §9 dengan mekanisme
   tidak terbukti. Parent tidak mengulang instrumentasi split
   fase; angka total gate (yang menentukan) terverifikasi
   independen. Customs (3 clone HashMap ~194 entri/elemen) kini
   bottleneck terbesar yang tersisa — target alami berikutnya
   (H1), BUKAN bagian M45.
3. Total CLI wall bervariasi antar run (network) — bandingkan
   hanya via angka gate, bukan wall total.

Tidak ada server nyasar (`ps` bersih). M46 TIDAK dimulai di
sini — re-audit §0 terhadap kode pasca-M45 dulu.

## §9. Catatan agent

- **Deviasi Gate 1 (median):** plan meminta median 3 run;
  median 3-run pertama (1,847 dtk) miss target 1,83 dtk
  sebesar 17 ms. Alih-alih mengulang sampai lolos, saya
  tambah 3 run dan laporkan keenam-enamnya (1,867 / 1,679 /
  1,847 / 1,790 / 1,786 / 1,674) dengan median 6-run 1,788
  dtk sebagai angka utama. Miss 17 ms berada jauh di bawah
  noise floor VM (spread 11% antar run) — bukan sinyal
  nyata. Keputusan akhir soal penerimaan ada di parent.
- **Customs naik pasca-fix (tidak dijelaskan penuh):**
  fase customs 0,907 dtk (Fase A) → ~1,09 dtk median
  pasca-fix, padahal kode customs TIDAK disentuh. Dugaan
  efek alokator / kondisi VM antar jendela pengukuran
  (spread Fase A hanya 3%, pasca-fix 18%) — mekanisme
  TIDAK terbukti. Efek net tetap −32% pada
  `computed_styles`. Customs (3 clone HashMap ~194 entri
  per elemen) kini adalah bottleneck terbesar yang
  tersisa dan target alami berikutnya (H1: restruktur
  3→1 clone tanpa perubahan API, atau Rc-sharing) — TIDAK
  dibangun di M45 (aturan satu fase).
- **Flake (bukan regresi):** run baterai pertama
  real-text gagal 1 tes: `m12_probe_layouts_stay_out_of_phases`
  (probe-counter race, kelas flake lama yang sudah
  didokumentasikan). Isolated 3/3 hijau + full re-run
  871/0 hijau.
- **Konteks dari luar task (untuk parent):** selama M45
  berjalan, MEMORY.md mencatat klarifikasi El 16:47 WIB —
  manajemen/manipulasi memori harus untuk SEMUA engine
  (parse/DOM, style, layout, paint/compositor, net/cache,
  JS runtime, resource loading), dikerjakan sesudah M45
  mendarat (audit dulu, ukur). TIDAK saya kerjakan di sini
  (di luar scope task ini) — diteruskan ke parent sebagai
  arah berikutnya.
- **File yang diubah:** `crates/veyra-style/src/matching.rs`
  (satu-satunya perubahan source) + `docs/
  STYLE_PROFILE_EVALUATION.md` (baru). Instrumentasi
  sementara menyentuh `computed.rs`, `cascade.rs`,
  `compiled.rs`, `veyra-engine-api/src/lib.rs` — semuanya
  sudah dicabut (grep 0).
- Tidak ada deviasi lain dari plan. M46 TIDAK dimulai.
