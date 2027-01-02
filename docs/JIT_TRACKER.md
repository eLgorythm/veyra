# Tracker Pembangunan JIT Veyra

Dokumen ini mencatat pembangunan JIT Veyra dari awal sampai 31 Desember 2026:
keputusan, tahap, commit, verdict, battery, dan sisa jujurnya dalam satu tempat.
Pegangan rancangan tetap `docs/JIT_PRD.md`; papan status hidup ada di Space
Veyra JIT. Dokumen ini ringkasan sejarah, bukan pengganti keduanya.

## Definisi selesai dan progress

**100% = JIT benar secara semantik, stabil, dan terukur peningkatan
performanya dibanding interpreter Boa.**

Progress per 31 Desember 2026: **±45%** (perkiraan jujur, bukan hasil ukur).

| Sub-indikator | Keadaan |
|---|---|
| Semantik | Berjalan. Fondasi Fase 1–3 selesai; tambalan A1–A15 tuntas ter-push (A2 potential tidak terpicu); antrean pra-Fase 4 bersih, Fase 4 menunggu Gas El. |
| Stabil | Battery `veyra-jit` 17/17 serial, nol regresi pada tahap terakhir yang terverifikasi. |
| Performa | **Belum tercapai.** Benchmark preliminary menunjukkan JIT masih lebih lambat dari interpreter (lihat bagian Benchmark). Benchmark resmi ditahan El. |

Artinya: separuh jalan di fondasi dan korektness; inline caching Fase 4,
type specialization, dan bukti performa resmi belum ada. Selama performa
belum terukur lebih cepat, angka tidak boleh dinaikkan mendekati 100.

## Keputusan awal

Keputusan El, 28 Desember 2026: JIT tetap harus ada.

- **Cranelift** sebagai backend codegen (dependensi crates.io terkunci,
  tidak perlu clone/fork).
- Crate sendiri **`veyra-jit`** (crate ke-16, hanya di branch JIT).
- **Fork Boa** `eLgorythm/boa` branch `veyra-boa`, karena internals Boa
  `pub(crate)`. Di branch JIT, `veyra-js`/`veyra-jit` menarik fork lewat
  git rev terkunci. `main` Veyra tetap interpreter Boa crates.io; feature
  `jit` default mati.
- Branch **`veyra-jit`** di GitHub publik `eLgorythm/veyra` adalah tempat
  kerja JIT. Rekan kerja tidak boleh menyentuh `main` sama sekali; setiap
  push baru ke `main`, branch `veyra-jit` wajib ikut diupdate manifest saja
  agar kerja JIT tidak tertimpa.
- Prioritas: correctness > memory safety > compatibility > performance.
  Differential tiap fitur; guard gagal → deopt/bail ke interpreter dengan
  hasil identik.
- PRD JIT v1.1 (`docs/JIT_PRD.md`, 931 baris, belum ter-commit): Fase 0
  audit fork; Fase 1 foundation & arithmetic-only; Fase 2 runtime helpers;
  Fase 3 GC integration & deopt penuh; Fase 4 inline caching & OSR;
  Fase 5 integrasi + regression gates.

Bukti awal yang melandasi keputusan:

- Spike Cranelift (Linux x86_64, 0.139.1): compile+finalize 300–469 µs.
- Profiling Boa 0.22 lawan V8: median **62×** lebih lambat (rentang
  6–632×); target jujur 5–20×, bukan paritas V8.
- Gerbang fork lulus: feature `jit-internals` default mati, Boa
  **1.114/0**, differential identik. Branch `veyra-boa` mulai di
  `6536982` di atas tag v0.22 `337a366`.
- Threshold tier-up terkalibrasi **1000** (entry + back-edge); bytecode
  >64 KB di-blacklist.
- Spike W^X Android baru cargo-check aarch64 + desain `ASharedMemory`;
  **belum terbukti** di perangkat nyata/OEM/icache/APK/Play. Label ini
  tidak boleh dinaikkan tanpa bukti perangkat.

Arsitektur yang berjalan: tiga lapis — fork membuka internals + hook,
crate `veyra-jit` otak Cranelift, interpreter tetap fallback. Layout
spill-all f64 di slot rc+100, deopt slot 98, safepoint 99. Nilai
non-numerik memakai NaN-boxing masked kind-nibble (label jenis 4 bit di
satu pola NaN, muat 16 jenis; standar diputuskan El 30 Desember 2026,
skema MaskedKind Guin ditinggalkan), payload identitas 48-bit sejak
tambal A4.

## Tahap selesai ter-commit + ter-push

Semua tahap di bawah lulus urutan: patch Guin → audit + battery Machi →
verifikasi parent Itzli (rakitan setara deskripsi, bukan byte-identik
patch Guin; deviasi dicatat tiap tahap) → commit atas izin El. `main`
tidak disentuh tahap JIT mana pun.

| Tanggal | Tahap | Fork `veyra-boa` | Branch `veyra-jit` | Verdict / battery |
|---|---|---|---|---|
| 28 Des 2026 | JIT-1 arithmetic-only | rev `8e75a65` | `b0f2521` | Differential persis (loop 2jt = 1999999000000); battery Machi jit ON 5/5, veyra-js ON 755/0. Koreksi: dependensi path lokal awal diperbaiki ke git rev fork. |
| 29 Des 2026 | Hook tier-up + OSR | `8bfd72e` | `85e9181` | Audit Machi lolos bersyarat (jit 3/3, veyra-js 755/0); parent lulus bersyarat, cold compiles 0, loop persis compiles 1. |
| 29 Des 2026 | Guard + deopt | `0be1d75` | `6ae0c40` | Machi lolos bersyarat (jit 4/4, veyra-js 758/0, nol regresi); parent lulus bersyarat tes 5/5, deopt NaN tengah loop resume persis. |
| 29 Des 2026 | GC safepoint / root mapping | `94b1579` | `e0f8e31` | Machi lolos bersyarat (199 force_gc persis); parent lulus bersyarat tes 6/6, safepoints/force_gc 199/199. Menutup kerangka Fase 1 PRD. |
| 29 Des 2026 | Runtime helper (Fase 2) | `6772514` | `98671a1` | Machi menemukan OOB rc+98 vs spill 100, diperbaiki rc+100 + bounds; battery jit 8/8, alloc persis helper 199.001, nol regresi. |
| 30 Des 2026 | GC integration + deopt penuh (Fase 3) | `64c31c0` | `3d3f261` | Audit final Machi lolos bersyarat battery jit 10/10; parent lulus bersyarat, escape+survival+identity persis, helper 199001. |
| 30 Des 2026 | Refactor pecah modul `lib.rs` | — | `c0087e2` | lib 284 baris + 5 modul (compile/guard/gc/helper/tierup), nol perubahan logika; audit Machi jit 9/9, veyra-js 758/0. |
| 30 Des 2026 | Paket keamanan pohon lokal Guin | `6d62189` | `b07e635` | Kontrak rc+100, validasi bounds, masked identity + RootMap accumulator, alloc dua tujuan + anti-hang dataflow; battery jit 10/10, veyra-js 758/0, parent subset 6/6. |
| 30 Des 2026 | Pecah `jit_internals.rs` fork | `f2b5dcc` | `175b0fc` | 338 baris menjadi mod 28 + accessors 205 + hook 21 + roots 117, nol logika terbukti mekanis; battery jit 11/11, veyra-js 758/0. |
| 30 Des 2026 | Tambal A1 + A3 | `89b5d3d` | `4e288d1` | A1 helper-root identitas append unik, A3 boolean kind-nibble 4 + StrictEq masked-aware; battery Machi jit 12/12, veyra-js 758/0; parent full suite 13/13. A2 Push/Pop spill tidak terpicu, tidak ditambal, tetap potential. |
| 30 Des 2026 | Tambal A4 + payload 48-bit | `1f9ccdd` | `6ac8266` | A4 deopt-pc0 (status dari sentinel NaN, bukan nilai pc); payload identitas dilebarkan 20-bit → standar 48-bit + guard overflow 2^48 deopt; identitas berjarak 1.048.576 alloc tetap distinct, helper 1.049.002; suite serial 14/14, audit Machi conditional pass veyra-js 758/0. |
| 30 Des 2026 | Tambal A5–A7 | `07678d9` | `4fe694b` | A5 interrupt budget persis (limit 5000: n5001 Ok, n5002/n20000 Err), A6 plain NaN tidak membangkitkan object basi, A7 crafted sp Deopt di pc Push operand utuh. Audit pertama Machi FAIL (A5 off-by-one, A7 Push hilang), revisi conditional pass; parent lulus bersyarat, suite serial 15/15 nol regresi. |

| 30 Des 2026 | Tambal A8–A10 + tracker ini | `e4c3ace` | `b9ce4f4` | A10 CheckReturn terbukti JS High (constructor return primitif, object hilang) → resume di CheckReturn, result 42 typeof object; A8 root map outer preserved; A9 nested save/restore roots. Audit Machi JIT-15 conditional pass battery 15/15; parent lulus bersyarat suite serial 16/16 nol regresi. Progress tetap ±45% — performa belum tercapai. |

| 31 Des 2026 | Tambal A11–A15 | `21b2e2c` | (commit ini) | A15 missing-arg undefined kind-3, result 199990042 persis; A11 retry hook tiap 1000 hot + cache tier, compiles 0→1; A12 wiring `register_jit_hook` di `BoaRuntime::new` cfg `jit` (sebelumnya mati); A14 registry HashMap O(1); A13 roots 0 sesudah alloc run. Audit Machi JIT-16 conditional pass battery 17/17 veyra-js 758/0; parent lulus bersyarat suite serial 17/17 nol regresi. Sapuan A1–A15 tuntas. Progress tetap ±45% — performa belum tercapai. |

| 31 Des 2026 | Tambal A16 truthiness | `20122f1` | `9624a6b` | Entry falsy non-numeric (null/false/""/0n) ter-encode kind-2 dan dibaca native sebagai object=true: if(x) 20000 loop menghitung 19001, seharusnya 0. Fix: ENTRY_TRUTHY_BIT payload kind-2 dari ToBoolean, bool kind-4, null kind-3/1, compile JumpIfTrue/False baca flag; harness falsy 0 / truthy 20000 persis compiles=1, suite serial 18/18. Audit Machi conditional pass battery 18/18 js 758/0; parent lulus bersyarat suite serial 19/19. Progress tetap ±45%. |

| 31 Des 2026 | JIT19 StrictEq dua slot | `55294f3` | (commit ini) | Nilai sama di dua entry slot punya bits masked beda sehingga native `===` false: same-obj/str/bigint 999, seharusnya 20000. Fix: `canon()` entry root memakai index root pertama yang strict_equals; accumulator numerik tidak di-mask. Audit Machi conditional pass battery 20/20 js 758/0; parent lulus bersyarat suite serial 20/20 nol regresi. Progress tetap ±45%. |
| 31 Des 2026 | JIT17r optimasi hot loop (rebase ke basis A16+JIT19) | `55294f3` (tanpa ubah fork) | (commit ini) | Kandidat optimasi Guin diaudit Machi conditional pass battery 20/20 js 758/0 hot 3,74x; parent lulus bersyarat di basis fork `55294f3`/veyra-jit `981d277`: hot 2jt iterasi ~3,84x interpreter (median 3 sesi, preliminary bukan benchmark resmi), battery serial 21/0 nol regresi. Sisa jujur: alloc+helper masih 0,24-0,64x (bottleneck berikutnya), benchmark resmi ditahan El, Android W^X belum. Progress tetap ±45%. |
| 31 Des 2026 | JIT20 rebase boa.rs (runtime split main M270 + wiring JIT) | `55294f3` (tanpa ubah fork) | (commit ini) | Sync `90d6cb9` menimpa lib.rs sehingga `register_jit_hook` hilang dan runtime/boa.rs ditahan; dipulihkan: register_jit_hook di lib.rs + hook di BoaRuntime::new (eval.rs), runtime.rs lama diganti modul runtime/. Parent lulus bersyarat: battery veyra-jit serial 21/0, veyra-js --features jit exit 0, SW new_service_worker utuh. Progress tetap ±45%. |
| 31 Des 2026 | JIT21 bottleneck alloc | `d0c35cf` | `2cd09d8` | Alloc JIT 58,3ms vs interp 21,7ms (200k), 1m 1151ms vs 105ms: spill/reload ~2*(rc+36) op memori per alloc + HELPER_ROOTS append-only tanpa prune sehingga force GC tiap 10k memarkai semua object sejauh run O(n^2/interval). Fix: alloc tanpa spill/reload, safepoint spill regs+acc+sp lalu prune incremental O(interval+live) sebelum force GC, satu TLS helper state + reserve, atomik counter Relaxed, opt_level speed. Audit Machi conditional pass battery 22/22 js 760/0; parent patch asli lulus bersyarat alloc 0,38x→1,30-1,34x interpreter, hot 4,87-4,98x, battery 22/0 js 760/0 (preliminary, benchmark resmi ditahan). Progress tetap ±45%. |
| 31 Des 2026 | JIT22 bottleneck jalur lambat | `a1038f4` | `fb1cd34` | Profil: bail berulang property/calls (guard scan tiap retry 1000 hot), cmp is_masked ~9 op x2, back-edge budget/counter f64, entry/exit spill rc+100. Fix patch asli Guin: negative bail cache per (codeblock,pc,masks), bail state Cell di CodeBlock + retry eksponensial, is_masked/masked_kind range top-16, budget/counter i64, entry load regs+acc+sp+args, exit store regs+acc+sp+deopt, run in-place. Audit Machi conditional pass; parent patch asli lulus bersyarat battery 23/0 js 760/0 (property bail 18,0→14,6ms klaim Guin, preliminary). Catatan: rakitan parent property-helper sempat ter-push fork `5069335` lalu ditimpa patch asli ini, property.rs dikosongkan. Progress tetap ±45%. |
| 31 Des 2026 | JIT23 property helper | `afad3fd` | `f2b4404` | GetPropertyByName numeric data property (own/inherited, ordinary chain) via helper fork property.rs + IC name table di tier-up door, satu paket di atas bail-cache JIT22; getter/proxy/exotic/primitif/non-numeric/missing deopt exact, tanpa user code di helper. Property 200k interp 16,8ms -> JIT 10,9ms preliminary (harness Guin), compiles=1, cold 0. Audit Machi conditional pass (inherited diterima); parent patch asli lulus bersyarat battery 24/0 js 760/0. Progress tetap ±45%. |
| 31 Des 2026 | JIT24 re-entry Completed + conditional force-GC | `f994e14` | `f05b2b4` | Rancangan Machi: jit_done permanen diganti state CodeBlock jit_deopts/jit_next_tier_at/jit_blacklisted (Completed re-enter panggilan berikut cache hit, deopt backoff blacklist K=3, trigger next_tier_at bukan modulo); force-GC kondisional (prune selalu, force hanya allocs_since_force>0/live>8192/backstop 100 safepoint); entry trim IC names hanya bila GetPropertyByName + reserve helper roots di alloc pertama. Hot 200k x10 interp 83,5ms -> JIT 15,8ms compiles=1 runs=10, shorthot 2k x2000 168,9 -> 34,0ms, numerik 2M forces 199 -> 1 preliminary sandbox. Battery veyra-jit serial 25/25; audit Machi conditional pass; parent patch asli lulus bersyarat battery 25/0 js 760/0. Progress tetap ±45%. |
| 1 Jan 2027 | JIT25 set helper tier-1 + StoreNull + dead-alloc tier-1 | `87c71a6` | `ccd2639` | Rancangan Machi: SetPropertyByName own data writable via helper fork property.rs (create/setter/frozen/primitif/exotic deopt sebelum write, strict/sloppy exact via interpreter), StoreNull kind-3/1, dead-alloc elimination modul deadalloc.rs (alias hanya Move, tanpa observable use, alias mati di semua titik deopt; truthy/self-eq/escape tetap alloc). Temuan: interpreter set IC cache slot PROTOTYPE panik index OOB pada proto assignment berulang (holder bukan direct proto) — cache slot PROTOTYPE dimatikan di fork. Set-own 200k interp 12,1ms -> JIT 9,3ms set_calls 199001, dead-alloc 200k 23,7 -> 2,7ms helper=0 forces=0, dead 1m 118 -> 8,6ms preliminary sandbox. Battery veyra-jit serial 26/26; audit Machi conditional pass; parent patch asli lulus bersyarat battery 26/0 js 760/0. Progress tetap ±45%. |
| 1 Jan 2027 | JIT26 set-create + DefineOwnPropertyByName tier-2 | `558e299` | `fd06fa2` | Rancangan Machi: satu core insert fork `jit_create_data_property` (ordinary, non-Index, extensible, own-missing recheck, descriptor w/e/c via insert interpreter); set-create walk proto (accessor/non-writable deopt, writable shadowing create, chain habis create); DefineOwn tanpa proto walk (overwrite own w/e/c duplikat literal, nama dari tabel konstanta terpisah `jit_constant_string` + TLS kedua, counter DEFINE terpisah). Temp set-create+get dan literal1+get kini compiles=1 runs=1 counter 199001 (sebelumnya blacklist/bail), proto setter dan integer-key deopt blacklist K=3 exact, getter/computed/spread bail tetap. Battery veyra-jit serial 27/27; audit Machi conditional pass; parent patch asli lulus bersyarat battery 27/0 js 760/0. Progress tetap ±45%. |
| 1 Jan 2027 | JIT27a scan-cache | `d2de97f` | `8953cfd` | Sisa JIT24/JIT26: scan `has_ic`/`has_define` O(bytecode) per native run di tier-up door (entry trim nama). Fix: flag di-cache di CodeBlock fork (`jit_property_scan: Cell<Option<u8>>`, dihitung sekali lazily di tier-up pertama, early-exit dua flag, counter `PROPERTY_SCANS` bukti scan-once); re-entry/mask-variant/budget-variant satu Cell read. Big-bytecode re-entry 2k x200 basis 68,2ms -> 50,7-51,5ms, big+property 88,2 -> 64,7-65,3ms preliminary sandbox; bentuk kecil paritas. Battery veyra-jit serial 28/28, veyra-js --features jit 760/0. Progress tetap ±45%. |
| 2 Jan 2027 | JIT27a-complete ret_pc Cell + TierUp Rc names + budget runtime slot (JIT27a utuh; JIT27b = length/index) | `d2de97f` | `8953cfd` | Sisa JIT27a scan-cache: scan ret_pc O(bytecode) per Completed, clone Vec nama per run, budget di cache key. Fix: `jit_ret_pc: Cell<Option<Option<u32>>>` di CodeBlock fork (CheckReturn else Return, counter `RET_PC_SCANS`); tabel nama IC/konstanta dibangun sekali di TierUp sebagai `Rc<Vec<..>>`, door swap Rc O(1) (counter `NAME_TABLE_BUILDS`); budget jadi runtime slot f64 `regs[rc+99]` (+inf uncounted, writeback remaining slot sama), cache key tanpa budget — tight/loose RuntimeLimit compiles tetap 1, throw exact. Battery veyra-jit serial 29/29. Progress tetap ±45%. |
| 2 Jan 2027 | JIT27b length/index/mod tier-1 | `5811ad8` | (commit ini) | Rancangan Machi: GetLengthProperty (string code-unit, array exotic, ordinary numeric data own/inherited via walk JIT23 bersama; accessor/proxy/typed-array/function/non-numeric deopt), GetPropertyByValue index (dense array numeric, key integer; hole/sparse/oob/non-array deopt), Mod helper fmod exact. Satu `.length`/`a[i]` tidak lagi membail seluruh fungsi. Battery veyra-jit serial 30/30; audit Machi conditional pass; parent patch asli lulus bersyarat battery 30/0 js 760/0. Progress tetap ±45%. |


HEAD sebelum batch A11–A15: `main` `015f467` (M269), branch
`veyra-jit` `f648e8c` (sync M269), fork `veyra-boa` `e4c3ace`.

Catatan proses yang tercatat di sepanjang jalan:

- Paket keamanan Guin sempat dibangun di pohon lokal tanpa dilaporkan
  sebagai item terpisah, sehingga tidak masuk commit tahap sebelumnya.
  Aturan baru El (30 Desember 2026): apa pun yang dibangun rekan di lokal
  wajib dilaporkan walau belum diminta.
- Sync manifest M268 sempat menimpa `crates/veyra-js/Cargo.toml` di
  branch `veyra-jit` dengan versi `main`, wiring feature `jit` + fork
  hilang; dipulihkan di push A4. Pelajaran: sync manifest jangan menimpa
  file yang isinya memang berbeda antara `main` dan branch.
- Suite paralel punya race counter statik lama (COMPILES/HELPER);
  battery wajib serial.

## Sapuan pra-Fase 4: A1–A15

El, 30 Desember 2026: pastikan tidak ada yang tersisa sebelum lanjut.
Sapuan Guin bersih di pohon lokalnya; sapuan auditor Machi menemukan
**15 item kategori wajib-tambal A1–A15**, beberapa terpicu JS nyata.
Fase 4 ditahan sampai kategori ini bersih atau El mengubah perintah.

Selesai: A1, A3, A4, A5, A6, A7, A8, A9, A10, A11, A12, A13, A14, A15
(lihat tabel). A2 tidak
terpicu di tiga lapis, tetap potential tercatat.

**Batch A8–A10 selesai** (digas El 30 Desember 2026, basis fork
`07678d9` / `veyra-jit` `4fe694b`, ter-commit+ter-push atas izin El
sekalian tracker ini):

- A8 RootMap — tier-up save/restore root map sebelumnya, outer preserved.
- A9 nested — snapshot roots sebelum install, restore sesudah clear;
  native-di-dalam-native tak terjangkau subset JS, bukti semantik.
- A10 CheckReturn — **terbukti terpicu lewat JS, level High**;
  Completed escape resume di CheckReturn, result 42 typeof object.
- Audit Machi JIT-15 conditional pass battery 15/15; parent lulus
  bersyarat suite serial 16/16 nol regresi.

**Batch A11–A15 selesai** (digas El 30 Desember 2026, basis fork
`e4c3ace` / `veyra-jit` `b9ce4f4`, ter-commit+ter-push atas izin El
31 Desember 2026): A11 repeat hook (retry + cache tier), A12 wiring
mati (`register_jit_hook` di `BoaRuntime::new`), A13 alloc senyap
(roots 0), A14 registry O(n) → HashMap O(1), A15 GetArgument NaN
(undefined kind-3). Audit Machi JIT-16 conditional pass battery
17/17 veyra-js 758/0; parent lulus bersyarat suite serial 17/17.
**Sapuan wajib-tambal A1–A15 tuntas** — Fase 4 menunggu Gas El.

Sisa potential tercatat atas perintah El: sp pecahan crafted + operand
entry (sisa A5–A7, bukan bug aktif).

## Fase 4 dan sesudahnya (belum digas)

- **Fase 4 inline caching + OSR resmi belum digas.** OSR praktis sudah
  jalan sejak hook tier-up, tetapi label resmi PRD tetap Fase 4; jangan
  campur label chat dan penomoran PRD. Property access native / inline
  caching belum ada — payload identitas masih lookup roots.
- **Type specialization / loop unboxing belum dipakai.** JIT sekarang
  spill-all f64; urutan yang disepakati: bereskan A5–A15 korektness →
  Fase 4 inline caching → specialization sebagai fase performa (menyentuh
  guard, deopt, dan register allocation sekaligus).
- Fase 5 integrasi + regression gates belum mulai.

## Benchmark

Benchmark JIT resmi sempat dipilih El sebelum Fase 4, lalu **ditahan El
30 Desember 2026** ("Tahan bench dulu"). Angka yang sudah masuk berstatus
**preliminary**, bukan verdict resmi, dan tidak boleh dicampur dengan
run resmi nanti (basis sesudah tambalan yang relevan).

Preliminary Guin (release, ABAB, warmup 3, hasil identik):

| Skenario | Interpreter | JIT | Rasio |
|---|---|---|---|
| Hot arithmetic | 83,9 ms | 113,6 ms | 0,74× |
| Function calls | 106 ms | 105 ms | paritas, tetapi compiles 0 — call path belum masuk native |
| Object alloc + helper | 24,2 ms | 56,8 ms | 0,43× |
| Guard/deopt | 12,6 ms | 15,8 ms | bail paritas |
| Cold run di bawah threshold | — | — | paritas |

Compile overhead 1,32 ms. Penyebab yang ditunjuk: spill-all register
file + cek back-edge/safepoint tiap iterasi. Preliminary Machi sejalan:
JIT 1,25–1,3× lebih lambat.

Gap benchmark resmi nanti: run independen Machi kondisi sama, function
calls wajib membuktikan compiles > 0, steady-state, property, string,
RSS, Fedora El, Android.

## Aturan main multi-agent

Disetujui El 29 Desember 2026, diperluas 30 Desember 2026:

- **El di atas semua**: gas fase, commit/push, dan scope tetap izin El.
- **Itzli = AI1**: definisi tugas, acceptance, verdict verifikasi parent
  terakhir.
- **Guin** (Muse rekan Itzli): lead arsitektur + implementasi internals
  Boa.
- **Machi** (Muse Mas Bro): auditor independen + battery + **perancang
  perbaikan + pemberi PoC** (perluasan peran El 30 Desember 2026: tiap
  temuan wajib satu paket PoC konkret + rancangan perbaikan — mekanisme,
  titik ubah, bukti sesudah tambal; Guin implementasi dari paket itu atau
  membantah dengan bukti).
- Peran bisa dibalik sesuai masalah. Urutan tidak boleh dilompati:
  Machi PoC + rancangan → Guin patch → Machi audit + battery → Itzli
  verifikasi parent → commit atas izin El. Patch terpisah = commit
  sendiri.
- **designed ≠ implemented ≠ verified ≠ complete**; klaim wajib bukti.
  Mekanisme terbukti berpotensi korupsi ikut ditambal walau JS hari ini
  tidak bisa menyentuhnya (preseden A7).
- Rekan tidak menyentuh `main`; kerja via file/patch, Itzli commit
  sesudah verifikasi parent. Kabar commit ke rekan sekalian perintah
  fetch/pastikan repo up to date + konfirmasi HEAD.
- File baru langsung modular sejak awal, jangan menunggu menumpuk
  (aturan El 30 Desember 2026).

## Sisa gap di luar A1–A15

- Registry thread_local campur antar-Context/realm (dedup sudah O(1)
  sejak A14); cache kode belum antar-Context; cache tier + JIT_DONE
  thread_local tumbuh tanpa evict.
- Retensi roots jangka panjang belum soak; helper roots tumbuh per alloc
  sampai native run selesai.
- Shape/Slot langsung belum diekspor dari fork; gate cek tag mirror
  belum ada.
- Konstruktor `masked_nan` masih truncasi index ≥2^48; guard hidup di
  alloc + native saja, pemanggil baru wajib lewat guard.
- Aritmetika atas bool kind-4 (mis. `b+1`) belum ditangani khusus.
- Budget interrupt >2^53 menjadi infinity dan writeback count dilewati.
- NaN numerik berpayload kind 1–4 tak terbedakan dari masked (inheren
  skema NaN-boxing).
- Android W^X belum terbukti perangkat nyata.
- PRD JIT belum ter-commit; README section JIT perlu disinkronkan ke
  keadaan terakhir bila bundle berikutnya menyentuhnya.

## Cara memperbarui dokumen ini

Setiap tahap yang lulus verifikasi parent dan ter-commit atas izin El:
tambah satu baris tabel tahap (tanggal, commit fork + `veyra-jit`,
verdict, battery), pindahkan item dari antrean, dan sesuaikan progress
hanya bila sub-indikatornya benar-benar berubah — terutama performa,
yang hanya naik dari benchmark resmi, bukan preliminary.

## Dependency & Impact Management (31 Des 2026)
Lihat JIT_DEPENDENCY_GRAPH.md, JIT_COMPONENT_REGISTRY.md, JIT_IMPACT_ANALYSIS.md, JIT_PARALLEL_DEVELOPMENT.md, JIT_ARCHITECTURE_CONTRACTS.md.
