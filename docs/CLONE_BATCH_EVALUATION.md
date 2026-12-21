# Batch kecil sisa clone — evaluasi M197

## 1. Audit parent

Lihat `docs/M197_PLAN.md`. Error/DOMException plain own-props;
worker postMessage JSON.

## 2. Scope & gate

Scope plan M197. Gate Playwright+BiDi diskriminan per-check
vs binary M196 `c0ed458`.

## 3. Implementasi

- `IdbValue::Error{name,message,stack}` +
  `IdbValue::DomException{name,message}`. Deteksi:
  DOMException via brand own `__dom_exception` (M175, dicek
  sebelum Error), Error via brand native Boa
  `builtins::error::Error`. Nama Error hanya dipertahankan
  untuk nama native dikenal (Error/Eval/Range/Reference/
  Syntax/Type/URI/Aggregate), selain itu "Error" per spek;
  rekonstruksi ctor subclass yang sama + name + stack.
  DOMException rekonstruksi `construct_dom_exception`
  (code turunan nama). Berlaku empat permukaan converter.
- Worker postMessage dua arah: antrean
  `worker_inbound`/`worker_outbound`/`worker_pending_by_host`
  String JSON → `IdbValue`; kirim `clone_js_value`
  (function/symbol throw DataCloneError), terima
  `idb_value_to_boa`. Helper JSON dihapus. Tanpa transfer
  list worker (tak ada sebelumnya, tetap absen jujur).
- Pin check 4 (Error plain → utuh) + check 8 (worker JSON →
  clone) dibalik di kedua twin clone-deviation-pins.

## 4. Gate & negctl

Gate baru `playwright-clone-batch.mjs` +
`puppeteer-clone-batch-bidi.mjs` 11 check: Error
structuredClone, subclass, DOMException, nested/circular
identity, IDB, history.state, postMessage frame, worker
page→worker Date/Map/circular/bigint/undefined,
worker→page Error/Date/Map/undefined/circular, function
DataCloneError dua arah, undefined top-level + DOMException
ke worker. **11/11 Playwright + 11/11 BiDi**; negctl vs
binary M196 `4e2c9b28` **0/11 dua jalur**, diskriminan
per-check penuh.

## 5. Battery & regresi

Battery: default 1965/0, realtext 1985/0, nodefault
1965/0, stub 83/0, TND 104/47 failed set identik kanonis
M160, fuzz 2000/0, M11 hijau. Regresi 346/347 — satu merah
pin check 8 ekspektasi builder salah (`isDate` membaca
object utuh, bukan `d.when`); ekspektasi dibetulkan,
rerun terisolasi hijau 8/8, jadi efektif 347/347
(345+2 gate baru). Raw 17/17, Gate3 23/23, jscompat
141/0/0 dua jalur + 6/6. Matrix 221/134 check OK.
CDP 95/16, BiDi 40 (tak berubah). Sha final debug
`addae6fa…`, release `9698ce15…`.

## 6. Deviasi & follow-up

- Error `cause` chain tak ikut ter-clone (di luar scope
  plan kalau mahal); extra own props Error/DOMException
  tak ikut (spek).
- Nama Error custom → "Error" (spek), prototipe subclass
  custom tak dipertahankan.
- DOMException name tak dikenal tetap direkonstruksi apa
  adanya (code 0).
- Transfer list worker tetap absen; class instance tetap
  plain own-props.

## 7. Parent verdict

PASS — M197 DONE & parent-verified 2026-12-15 ~03:26 WIB.
Verifikasi independen parent `~/workspace/m197-logs-v2/`:
rebuild sha cocok persis builder (`addae6fa…`/`9698ce15…`);
gate 11/11 Playwright + 11/11 BiDi, negctl vs M196 0/11 dua
jalur diskriminan per-check; battery default 1965/0,
realtext 1985/0, nodefault 1965/0, stub 83/0, TND 104/47
set identik kanonis, fuzz 2000/0, M11 hijau; regresi
**347/347** (pin check 8 yang dibetulkan hijau di parent
tanpa rerun terisolasi), raw 17/17, Gate3 23/23, jscompat
141/0/0 dua jalur + 6/6. Matrix 221/134, CDP 95/16, BiDi 40.
Deviasi §6 diterima; Error cause + transfer list worker
follow-up tercatat.
