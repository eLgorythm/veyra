# M197 — Batch kecil sisa clone (Error + worker postMessage)

Digas El 2026-12-15 00:00 WIB. Baseline M196 commit `c0ed458`,
regresi 345/345, jscompat 141/0/0+6/6, matrix 220/133, CDP 95/16,
BiDi 40.

## Audit parent

Dua follow-up §6 M196: (1) Error/DOMException clone jadi plain
own-props — spek structured clone modern: Error cloneable
(name/message/stack), DOMException cloneable (name/message).
(2) Worker postMessage masih JSON stringify/parse
(`worker_bindings.rs:33`) — Date/undefined/Map/circular hilang
atau throw salah; pin check 8 clone-deviation-pins.

## Scope

- `IdbValue` + varian Error{name,message,stack?} dan
  DOMException{name,message}; rekonstruksi ctor yang benar
  (Error subclass name dipertahankan sejauh spek: name+message,
  prototipe Error; DOMException name dari daftar spek).
  Berlaku empat permukaan converter.
- Worker postMessage (parent→worker dan worker→parent) lewat
  converter clone yang sama, bukan JSON. Transfer list worker:
  di luar scope kecuali sudah ada — catat jujur.
- Pin check 8 + pin Error lama dibalik ke spek.

Luar scope: document.write parkir, Error cause chain kalau
mahal (catat), class instance tetap plain.

## Gate

Playwright + BiDi diskriminan per-check vs binary M196:
Error/DOMException clone empat permukaan, worker postMessage
Date/Map/circular/bigint/undefined dua arah, function throw
DataCloneError di worker. Battery penuh, regresi 345+gate,
raw 17, Gate3 23, jscompat 141, matrix, TND identik.
Resume per-fase/per-script bila restart VM (pelajaran M196).
