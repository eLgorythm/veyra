# Clone spek penuh — evaluasi M196

## 1. Audit parent

Lihat `docs/M196_PLAN.md`. Satu converter empat permukaan;
bigint/circular throw, Map/Set/RegExp/TypedArray/DataView
kehilangan tipe. API Boa 0.22 publik terverifikasi 2026-12-14.

## 2. Scope & gate

Scope plan M196. Gate Playwright+BiDi diskriminan per-check
vs binary M195 `2136677`.

## 3. Implementasi

Satu converter diperluas, tanpa converter kedua. `IdbValue`
dapat varian `BigInt(String)`, `Map`, `Set`,
`RegExp{source,flags}`, `TypedArray{kind,buffer,byte_offset,
length}`, `DataView{buffer,byte_offset,byte_length}`,
`Blob{bytes,type_,file}`, plus `Shared(id,Box)`/`Ref(id)`
untuk identitas. IDB in-memory (tak ada serialisasi disk),
jadi tak ada format lama yang harus tetap terbaca.

Masuk: memo `JsObject -> id` (id global unik via
`AtomicU32` — lihat §5), brand check eksak Boa
(`OrderedMap`/`OrderedSet`/`RegExp`/`DataView` via
`obj.is::<T>()`/`downcast_ref`, entri Map/Set disalin ke Vec
sebelum rekursi), BigInt via `as_bigint().to_string_radix(10)`,
TypedArray via `kind()` + node buffer bersama (sibling view
dan buffer-nya tetap satu buffer), Blob/File via
`blob_of`. Keluar: rekonstruksi dua fase — shell dibuat dan
didaftarkan ke memo sebelum anak diisi, jadi cycle/diamond
jadi satu objek; Map/Set diisi via `downcast_mut` insert/add;
buffer dibangun `JsArrayBuffer::new`+`data_mut` (eval string
byte-list raksasa lama dibuang); Blob/File/RegExp/DataView/
TypedArray via ctor global realm target. Key extraction IDB
meng-unwrap `Shared` dan me-resolve `Ref` terhadap graph root
(cycle back-edge jadi `Undefined` = bukan key valid).
Kedalaman maks 64 tetap.

## 4. Gate & negctl

Gate baru `playwright-clone-full.mjs` 15/15 +
`puppeteer-clone-full-bidi.mjs` 15/15 (circular, diamond,
Map key object, Set, RegExp flags/lastIndex, 11 TypedArray
incl BigInt64/BigUint64, view berbagi buffer, DataView,
bigint besar, Blob/File, IDB Map+circular+bigint,
history.state circular, postMessage Map+circular antar
frame, function/symbol tetap throw, isolasi). Negctl vs
binary M195 `ccd1541b`: 0/15 dua jalur, diskriminan
per-check penuh (check function/symbol ikut diskriminan via
function sebagai Map key). Pin deviasi lama dibalik ke
spek: clone-deviation-pins x2 check 1-4, structured-clone
gate x2 check 2, postmessage x2 check 8 (recorder
summarise circular + hitungan pesan +1).

## 5. Battery & regresi

Run 1 regresi 340/345: id identitas per-graph mulai 0
tabrakan saat graph terpisah digabung di rekonstruksi
(IDB getAll: Ann,Ann,Ann; restore; postMessage BiDi) —
dashboard issue 164. Fix id global unik + recorder gate;
5 gate rerun terisolasi hijau (framelocator-depth timeout
flake, rerun hijau). Battery+chain di-rerun penuh sesudah
fix. Run 2 (final): battery default 1965/0, realtext
1984/1 (flake lama `measurer_counters_add_up`; run 1
1985/0), nodefault 1965/0, stub 83/0, TND 104/47 failed
set identik kanonis M160, fuzz 2000/0, M11 hijau; regresi
**345/345** (343+2 gate baru), raw 17/17, Gate3 23/23,
jscompat 141/0/0 dua jalur + 6/6. Matrix 220/133,
gate-capability check OK. CDP 95/16, BiDi 40 (tak berubah).
Binary final debug `4e2c9b28…`, release `4e4b154b…`.

## 6. Deviasi & follow-up

- Error/DOMException + class instance: plain own-props
  (luar scope, follow-up tercatat; pin check 4 tetap).
- RegExp source/flags + DataView buffer/offset dibaca via
  properti JS (field Boa pub(crate)) — own-property shadow
  terbaca salah.
- Extra own props di Map/Set/RegExp/TypedArray/Date/Blob
  tak ikut ter-clone (sesuai spek structured clone).
- Array extra props/holes: perilaku lama (index 0..length,
  hole jadi undefined).
- Object: own keys semua (termasuk non-enumerable, perilaku
  lama converter) — spek hanya enumerable; tak diubah M196.
- Kedalaman >64 throw DataCloneError (pelindung stack).
- Detached ArrayBuffer clone jadi buffer kosong.
- Worker postMessage tetap jalur JSON lama (pin check 8
  clone-deviation-pins tak berubah) — di luar scope plan.
- Transfer port structuredClone tetap DataCloneError.

## 7. Parent verdict

PASS — M196 DONE & parent-verified 2026-12-14 22:40 WIB.
Verifikasi independen parent `~/workspace/m196-logs-v2/`:
rebuild sha cocok persis builder (`4e2c9b28…`/`4e4b154b…`);
gate rerun 15/15 Playwright + 15/15 BiDi, negctl vs M195
0/15 dua jalur diskriminan per-check; battery default exit 0
(dua kali, log parsial tertimpa resume), realtext 1985/0,
nodefault 1965/0, stub 83/0, TND 104/47 set identik kanonis,
fuzz 2000/0, M11 hijau; regresi **345/345**, raw 17/17,
Gate3 23/23, jscompat 141/0/0 dua jalur + 6/6. Matrix
220/133, CDP 95/16, BiDi 40.

Adjudikasi: fix id global unik (issue 164) sah dan perlu —
tabrakan id antar-graph nyata, rerun penuh sesudah fix.
Deviasi §6 diterima apa adanya; Error/DOMException dan
worker postMessage JSON jadi follow-up tercatat. Driver
parent mati berkali-kali kena restart VM; resume per-fase
lalu per-script regresi (log hijau verifikasi ini dihitung,
sisanya dijalankan) — tak ada fase bersih diulang sebagai
bukti baru, tak ada suite ganda.
