# Draf M264 — Selector pseudo-class batch (audit kode HEAD M263 `bbef0f8`, 2026-12-29)

Status: DRAF persiapan seam sesudah M263 fullscreen DONE. Belum ada kode diubah,
belum ada milestone dimulai. Keputusan tetap El.

## Temuan audit (dari kode, bukan daftar antrean)

Antrean tier-1 M247 tuntas di M263. Kandidat yang disebut laporan DONE adalah
anchor positioning (dari riset Guin). Audit pagi ini menemukan lubang yang lebih
menyentuh halaman nyata dan belum masuk antrean mana pun: **selector
pseudo-class umum yang absen total**.

- `PseudoClass` di `crates/veyra-css/src/selector.rs` hanya punya: struktural
  (`first/last/only-child`, `nth-*` sebagian), `root`, `empty`, `modal`,
  `defined`, `popover-open`, `fullscreen`, keluarga validitas form M252, dan
  `Not(Box<CompoundSelector>)` — satu compound saja, tanpa combinator/list.
- Pseudo tak dikenal = parse error (`selector.rs:641`), dan rule-nya dibuang
  utuh di `crates/veyra-css/src/parser.rs:302`. Jadi bukan cuma gayanya tidak
  diterapkan — **seluruh rule hilang**, termasuk selector lain dalam list yang
  sama (`.btn, .btn:hover { ... }` kehilangan `.btn` juga).
- Yang absen dan dipakai halaman nyata tiap hari: `:hover`, `:focus`,
  `:focus-within`, `:focus-visible`, `:active`, `:checked`, `:disabled`,
  `:enabled`, `:link`, `:any-link`, `:target`, `:only-of-type`,
  `:nth-last-of-type`, `:is()`, `:where()`, `:has()`, `:not()` kompleks/list,
  `:lang()`, `:dir()`.
- `:focus` styling sudah dicatat sebagai follow-up sejak plan M126
  (`docs/M126_PLAN.md:151`) dan tidak pernah diambil.
- Efek samping jujur yang ikut salah: `querySelector(':hover')` /
  `el.matches(':checked')` throw, dan `@supports selector(:has(...))`
  menjawab false (evaluatornya memang jujur — `veyra-style/src/supports.rs:131`
  — jadi begitu parser bisa, jawabannya ikut benar tanpa kerja tambahan).

## Fondasi yang sudah ada (kenapa ini tier murah)

- State form sudah nyata di `veyra-dom/src/validity.rs`: `is_checked`
  (overlay M252, masih private), `effectively_disabled` termasuk fieldset.
  `:checked`/`:disabled`/`:enabled` tinggal mengekspos + memasang ke matching.
- `type_data` di `veyra-style/src/matching.rs` sudah menghitung posisi dan
  total same-tag per parent — `:only-of-type` dan `:nth-last-of-type` gratis.
- Fokus nyata sejak M66/M126: `active_element` di shared state `veyra-js`.
  Yang belum ada cuma plumbing-nya ke style pass: `MatchContext` belum membawa
  node fokus. `:focus` = node itu sendiri, `:focus-within` = ancestor-nya.
- Matching sudah right-to-left + memo M206; `:is`/`:where` adalah list
  compound/complex yang di-match terhadap node yang sama.

## Usulan scope Tier 1

1. Parser + AST: `:is()`/`:where()` forgiving selector list, `:not()` naik
   kelas ke selector list (complex boleh), `:has()` relative selector
   (descendant default, `>`/`+`/`~` eksplisit), pseudo state di atas.
2. Specificity sesuai Selectors 4: `:is`/`:not`/`:has` = maksimum argumennya,
   `:where` = nol. Ini menyentuh `add_specificity_depth` yang sekarang hanya
   mengenal `Not` — pin tes specificity lama harus tetap hijau.
3. Matching: state pseudos dari validity/fokus, `:has` dengan pencarian
   ter-scope dari node (hati-hati kunci memo M206: hasil `:has` adalah fungsi
   node + argumen, bukan prefix parts — jangan masukkan ke memo yang sama
   tanpa kunci yang benar).
4. `:hover`/`:active`: butuh state pointer masuk style pass. Kalau state
   posisi mouse belum tersimpan di engine, labeli sisa jujur dan jangan
   pura-pura — Tier 1 tetap bernilai tanpa keduanya. `:target` butuh fragment
   URL dokumen; nilai dulu plumbing-nya, masuk kalau murah.
5. Gate pola biasa dua jalur (CDP Playwright + BiDi Puppeteer): computed style
   berubah karena `:checked`/`:focus`/`:has`, `matches()`/`querySelector`
   tidak lagi throw, `@supports selector()` jujur, negctl di tree M263 gagal.

Risiko utama: specificity `:is/:has` yang salah menggeser cascade halaman yang
sekarang benar — gate wajib memuat kasus specificity, bukan cuma match/tidak.
`:has` naif bisa O(n²) di DOM lebar; scope pencarian + memo per pass.

## Perbandingan antrean berikutnya

- **Anchor positioning**: absen total (nol kemunculan `anchor-name` /
  `position-anchor` / `anchor()` di crates), kerja layout-level, pemakaian
  halaman nyata masih rendah. Pasangan popover yang bagus, tapi sesudah ini.
- **CSS animations/transitions**: `@keyframes` masih unknown at-rule
  (`veyra-css/src/cssom.rs:23`), properti `transition-*`/`animation-*` belum
  ada di registry. WAAPI M258 sudah punya mesin interpolasi, tapi integrasi
  cascade + timing-nya milestone sendiri yang lebih besar.
- **WASM/WebGL/service worker**: kelas besar, bukan seam berikutnya.

Rekomendasi: **M264 selector pseudo-class batch**, anchor positioning antre
sesudahnya. Push M263 tetap urutan pertama — brief ini hanya membuat pilihan
sesudahnya berbahan.
