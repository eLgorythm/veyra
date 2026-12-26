# M244 Evaluation — Optimasi install interface per realm

Plan: `docs/M244_PLAN.md`. Baseline M243 (`40fac26`):
battery 2166/0, regresi 436/438 (modern-probe eksternal +
known-fast 55,0/50 ms), TND 104/47, gate READY. Digas El
2026-12-26 00:20 WIB. Target: `puppeteer-first-use-bidi`
known-fast median <50 ms debug, konsisten ≥3 run
terisolasi, back-to-back lawan negctl M243 (`abceffbb`),
tanpa mengubah observability dan tanpa menggeser
threshold/pin.

## 1. Baseline / what was wrong

- Known-fast naik tiap interface ditambah: 49–51 ms
  (M241) → 53,6 (M242, +19 interface) → 55,0 (M243, +4)
  vs threshold pin 50 ms. El menolak menggeser threshold
  (2026-12-25 21:06 WIB); milestone ini membayar pajak
  install-nya.
- Realm creation memasang ~2.363 native function, 519
  method, 1.186 accessor, 691 data property per realm
  (counter instrumentasi), semuanya lewat jalur umum Boa
  (`obj.set` / `define_property_or_throw`) yang melakukan
  validasi + proto-chain walk untuk target yang sebenarnya
  fresh host object.
- Registry sweep M242 mematerialisasi semua
  `global.own_property_keys` + `Vec<String>` + linear scan
  per realm.
- Yang terbesar ternyata bukan registry: `install_file_
  picker` (M226/M229) menjalankan `ctx.eval` atas factory
  JS tertanam 17.717 byte / ~463 baris di SETIAP realm —
  Boa parse+compile ulang seluruhnya per realm creation.

## 2. Profil (instrumentasi env-gated `VEYRA_PROFILE_INSTALL=1`)

Cold-process `veyra js-eval '1'`, median 7 run, sebelum
optimasi choke point (load VM berubah-ubah saat itu;
angka absolut antar-sesi tidak sebanding, urutan hotspot
yang dipakai):

| fase | sebelum |
|---|---|
| Boa context build | 4,79 ms |
| protos+ctors+element-family | 26,41 ms |
| mid-modules (blob..xpath+window/document) | 54,47 ms |
| IndexedDB | 2,31 ms |
| window-handlers+misc | 2,19 ms |
| navigator+canvas+event-ctors | 4,19 ms |
| toStringTag sweep | 3,04 ms |
| registry sweep | 4,74 ms |
| install-globals total | 98,45 ms |

Pecahan segment mid-modules membuktikan hotspot tunggal:
xhr ~1 ms, WebSocket ~0,5, worker/message/broadcast
~0,2–0,4, tetapi **`install_file_picker` sendiri
43,9–50,8 ms** hanya dengan +9 native function — eval
`PICKER_JS` per realm. Hipotesis jeda GC diuji dan
ditolak (`force_collect` sebelum install ~1,5 ms, segment
tidak berubah; eksperimen dicabut). Cache `Script` Boa
antar-realm tidak aman (terikat realm asal, global
resolution salah realm), jadi jalurnya port ke Rust
native, bukan cache dan bukan lazy accessor (descriptor
global berubah = dilarang plan).

Sesudah port + optimasi choke point, binary final, mesin
tenang (load <1, median 7 run): file-picker **0,36 ms**,
registry sweep **1,40 ms**, toStringTag sweep 1,49 ms,
protos-core 6,49 + element-family 6,27 ms,
install-globals total **29,18 ms**. (Run antara di load
lebih tinggi: file-picker 1,05 ms, total 80,39 ms —
urutan hotspot sama.)
Checkpoint profil dipertahankan env-gated permanen
(atomic load per checkpoint saat mati); counter per-call
dan modul bench sementara dicabut.

## 3. Implementasi

- **File picker Rust native** (`file_picker_bindings.rs`,
  menggantikan `PICKER_JS` eval): empat class
  (`FileSystemHandle`, `FileSystemFileHandle`,
  `FileSystemDirectoryHandle`,
  `FileSystemWritableFileStream`) + tiga picker function,
  bentuk persis glue lama — global enumerable (assignment
  lama), method non-enumerable, getter `kind`/`name`/
  `locked` non-enumerable, `prototype` w:false/e:false/
  c:false, `prototype.constructor`, rantai file/dir →
  handle, own-property layout `_kind`/`_name`/`_file`/
  `_handle`/`_buffer`/`_position`/`_closed`/`_locked`,
  path di WeakMap realm-private (tidak terekspos ke page
  JS), async method = promise (throw sinkron jadi
  rejection), `Symbol.asyncIterator === entries`.
  Instance dibangun fresh di atas prototype class (native
  constructor Boa menerima `this` berupa function object
  tanpa `ctor.prototype` — pola yang sama dengan ctor
  native lain di engine).
- **Choke point install** (`bindings.rs`): `set_method`,
  `define_accessor`, `define_accessor_full`,
  `define_data`, `store_in_refs`, `set_to_string_tag`
  memakai `insert_property` langsung dengan descriptor
  persis yang dihasilkan jalur lama untuk fresh key
  (termasuk method enumerable dari `obj.set` — tidak
  diubah). Nama property/function lewat cache `JsString`
  thread-local (≤64 byte, maks 8.192 entri, hasher
  Fx-style; string immutable + equality by value, sharing
  antar-realm tak terobservasi).
- **Registry sweep** (`interface_registry.rs`): iterasi
  tabel `INTERFACES` + extra names (HTML element table di
  window realm, kosong di worker), tanpa materialisasi
  own-keys/Vec/linear scan; illegal constructor memakai
  `NativeFunction::from_fn_ptr` stateless (~90/realm).
- Bug yang ditemukan regresi run pertama dan diperbaiki:
  descriptor accessor hasil `insert_property` harus memuat
  kedua field `get`+`set` (undefined bila absen) —
  `define_property_or_throw` dulu melengkapinya diam-diam;
  field `[[set]]` yang hilang mem-panik Boa saat assignment
  ke get-only accessor (modern-probe dua jalur). Gate M244
  kini mem-pin `'set' in descriptor` + assignment no-op.

## 4. Gate

- Gate baru M244 8 cek dua jalur
  (`playwright-m244-install.mjs` /
  `puppeteer-m244-install-bidi.mjs`): descriptor
  global/prototype/constructor/toStringTag + accessor
  lengkap, illegal ctor + rantai instanceof, bentuk class
  file-picker, perilaku handle in-memory, writable stream
  (write/seek/truncate/getWriter lock/close ke disk),
  directory entries/keys/resolve/removeEntry, isolasi
  antar-tab (marker prototype/global tidak bocor), worker
  absence. **8/8 CDP + 8/8 BiDi.**
- Gate M242 registry + M243 DOMParser tetap **8/8 + 8/8**
  dua jalur; gate lama file-picker M226 + save/dir M229
  **8/8 + 8/8**.
- Known-fast terisolasi, back-to-back lawan negctl M243,
  binary final, mesin tenang (load <1): baru **23,7 /
  24,2 / 24,5 ms** vs negctl **52,8 / 53,1 / 54,0 ms**
  (negctl konsisten dengan 55,0 historis M243). Di dalam
  set regresi: median 24,1 ms, hijau. Run antara di load
  ~1–2 sebelum perbaikan descriptor: 40,6 / 42,6 / 45,8
  vs negctl 88,6 / 92,5 / 85,4. Semua run baru <50;
  threshold tidak digeser.

## 5. Suites

Rerun penuh pada binary final sesudah perbaikan descriptor
accessor (run pertama: battery sama persis, regresi
436/440 — antre3a font-timing flake + modern-probe dua
jalur panik descriptor + gate BiDi M244 gagal karena
direktori temp tetap hilang saat VM restart; ketiganya
diperbaiki/diperkeras lalu suite diulang penuh; VM
restart sekali lagi di tengah regresi rerun, resume per
marker tanpa mengulang yang hijau).

- Battery: default **2166/0**, realtext **2188/0**,
  nodefault **2166/0**, stub **89/0**, TND **104/47**
  (identitas failed set = kanonis M160 kecuali rename
  M227 `tab_traverses_focus`), fuzz 2000/0 panics, M11
  style+geometry diam.
- Regresi: **438/440** (total 440 = 438 + 2 gate M244);
  dua gagal adalah modern-probe CDP + BiDi kelas eksternal
  (timeout situs luar, tanpa panik — panik descriptor run
  pertama hilang); known-fast hijau di dalam set
  (24,1 ms); antre3a hijau pada rerun.
- Raw **17/17**, Gate3 **23/23**, jscompat
  **149 + 149 + 6**, semua exit 0.
- Sha binary stabil pre/post battery: debug
  `87a219b8…`, release `33a73f3a…`.

## 6. Remainders / deviations (honest)

- Subclassing class file-picker (`class X extends
  FileSystemFileHandle`) kehilangan prototype subclass —
  native constructor Boa tidak menyediakan `new.target`
  pada signature yang dipakai; batas yang sama dengan ctor
  native lain di engine. Instance langsung, instanceof,
  getter, dan alur picker persis lama.
- `close()` writable stream tanpa path kini tidak menulis
  apa pun; glue JS lama menulis file bernama `"undefined"`
  di cwd (path undefined di-stringify) — perbaikan,
  dicatat sebagai deviasi perilaku yang disengaja.
- `insert_property` melewati validasi
  `define_property_or_throw` (frozen/non-extensible/
  exotic target). Asumsi: target install adalah fresh
  host object; caller runtime lain tercakup battery +
  regresi penuh. Pemanggilan pada object yang sudah punya
  property yang sama mengganti descriptor persis seperti
  redefine configurable lama.
- Margin known-fast kini ~2x di bawah threshold pada mesin
  tenang (24 vs 50 ms), tetapi angka absolut sangat
  sensitif load VM (40–46 ms di load 1–2, negctl 85–93);
  install per realm masih didominasi pembuatan
  ~2.363 native function (closure Gc per function) —
  pengurangan berikutnya butuh perubahan model binding,
  di luar scope milestone ini.
- Profil absolut antar-sesi terpengaruh load VM yang
  berubah-ubah (load average sempat 8–16 selama
  verifikasi; VM restart sekali di tengah regresi run
  pertama, resume per marker). Angka yang diklaim hanya
  perbandingan back-to-back dan urutan hotspot.

## 7. Parent verdict

DONE, parent-verified 2026-12-26. Parent recount matches:
battery 2166/2188/2166/89, TND 104/47 canonical except M227
rename, tree binary debug 87a219b8. Parent re-ran gates
M244 + M242 + M243 CDP and M244 BiDi: 8/8 each. Parent
first-use three isolated runs: known-fast median 24.1 /
24.3 / 24.7 ms, all ok:true, vs 50 ms threshold unmoved
(builder back-to-back negctl M243 52.8-54.0). Regressions
438/440, both failures modern-probe external timeouts.
Raw 17/17, Gate3 23/23, jscompat 149+149+6. Root cause was
not the registry: the 17.7 KB embedded PICKER_JS factory
parsed+compiled per realm (~45 ms); native Rust port plus
choke-point insert_property/JsString cache and sweep
cleanup cut install 98.45 -> 29.18 ms median. Descriptor/
observability/realm isolation pinned by the new gate.
Remainders in §6 accepted. Follow-up from M242 closed;
BiDi surface remainder next candidate.
