# M244 Plan — Optimasi install interface per realm (known-fast)
Digas El 2026-12-26 00:20 WIB. Baseline M243 `40fac26` DONE
parent-verified ter-push publik c5f52ee (battery 2166/0,
regresi 436/438, gate READY). Follow-up tercatat sejak M242:
puppeteer-first-use-bidi known-fast median naik 49-51ms (M241)
→ 53,6 (M242, +19 interface) → 55,0 (M243, +4 interface) vs
threshold pin 50ms debug. El memutuskan threshold TIDAK
digeser; milestone ini membayar pajaknya.

Target terukur: known-fast median < 50ms di debug build,
konsisten antar-run terisolasi (bukan sekali lolos), tanpa
mengubah observability apa pun:
- descriptor global interface tetap data property
  w:true/e:false/c:true; prototype descriptor w:false/e:false/
  c:false; @@toStringTag; prototype.constructor; rantai
  interface-object + prototype persis M242/M243;
- illegal constructor, brand check, wrapper identity,
  instanceof semua jalur tidak berubah;
- isolasi realm tidak bocor: prototype/interface object TIDAK
  boleh dishare mutable antar-realm/tab demi kecepatan;
- lazy-install hanya boleh bila tak terbedakan observasi
  (accessor global = descriptor berubah = dilarang).

Metode wajib urut:
1. Profil dulu, ukur breakdown install per fase (registry wire,
   sweep, bindings non-registry, Boa realm/context creation)
   dengan instrumentasi env-gated sementara; catat angka di
   eval §2. Jangan optimasi menebak.
2. Optimasi hotspot nyata saja (alokasi string/objek berulang,
   sweep kuadratik, lookup refs, FunctionObjectBuilder
   berulang, dsb. sesuai profil). Instrumentasi dicabut atau
   env-gated permanen tanpa biaya saat mati.
3. Bila <50ms tak tercapai tanpa mengubah observability:
   berhenti, laporkan angka + opsi tradeoff ke parent/El.
   Dilarang menggeser threshold, melemahkan pin, atau
   mengubah descriptor diam-diam.

Gate: pin yang ada jadi gate utama — puppeteer-first-use-bidi
lolos terisolasi minimal 3 run median masing-masing <50ms,
back-to-back lawan negctl M243 (abceffbb, ~55ms) di kondisi
sama; gate M242 registry + M243 DOMParser dua jalur tetap
8/8+8/8; descriptor sweep spot-check di gate baru kecil bila
perlu (8 cek: descriptor global/prototype, toStringTag,
illegal ctor, instanceof, isolasi antar-tab prototype tak
dishare). Full suites battery/realtext/nodefault/stub/TND
104/47/fuzz/M11, regresi acuan 436/438 (modern-probe
eksternal kelas tercatat; known-fast kini harus hijau di
dalam set), raw, Gate3, jscompat. Dashboard live parent.
Builder tidak commit; parent verifikasi + §7 + commit.

Di luar scope: fitur API baru, BiDi, responseXML, batch
Document/Element, mengubah threshold/pin apa pun.
