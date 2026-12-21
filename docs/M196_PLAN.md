# M196 — Clone spek penuh (structured clone)

Digas El 2026-12-14 10:16 WIB. Baseline M195 commit `2136677`,
regresi 343/343, jscompat 141/0/0+6/6, matrix 219/132, CDP 95/16,
BiDi 40 arms. Audit: `~/workspace/proactivity/clone-spek-penuh-audit-2026-12-14.md`;
API Boa terverifikasi riset 2026-12-14 (semua publik, tanpa cabang
scope menyusut).

## Audit parent

Satu converter `clone_js_value`/`idb_value_to_boa`
(`indexed_db_bindings.rs:152`, enum `IdbValue` `indexed_db.rs:65`)
dipakai IndexedDB, history.state, postMessage, structuredClone.
Sekarang: bigint+circular throw DataCloneError; Map/Set/RegExp
jadi object polos; TypedArray jadi ArrayBuffer; DataView object
polos. function/symbol throw (benar).

## Scope

Perluas `IdbValue` (jangan converter kedua): BigInt(String),
Map, Set, RegExp{source,flags} (lastIndex 0), TypedArray{kind,
bytes} semua keluarga incl BigInt64Array, DataView, Blob/File
kalau murah, circular/shared-ref dengan identitas dipertahankan
(memo + Ref + rekonstruksi dua fase). Cek serialisasi disk IDB
sebelum ubah bentuk enum; format lama tetap terbaca.
Rekonstruksi buffer tanpa eval string raksasa
(`JsArrayBuffer::new`+`data_mut`).

Luar scope: Error/DOMException (follow-up tercatat), transfer
port structuredClone tetap DataCloneError, document.write parkir.

## Gate

Playwright + BiDi, diskriminan per-check vs binary M195:
circular identity, diamond, Map key object, Set, RegExp flags,
tiap TypedArray, bigint besar, Blob/File, permukaan lama tak
mundur (IDB Map simpan-baca, history.state circular, postMessage
Map antar frame). Pin deviasi clone lama dibalik ke spek di
milestone sama. Battery penuh, regresi 343+gate baru, raw 17,
Gate3 23, jscompat 141, matrix update, TND set identik.
