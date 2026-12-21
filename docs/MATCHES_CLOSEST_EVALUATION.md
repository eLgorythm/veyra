# `Element.matches` + `Element.closest()` (M36)

## 1. Ringkasan

M35 membuktikan ketiga API stability (rAF + performance +
rect) bekerja end-to-end — tapi Gate 1
`playwright-stable.mjs` tetap MERAH karena driver
Playwright memanggil DUA method Element sebelum menyentuh
ketiganya: `element.matches()` lalu `element.closest()`
(keduanya `undefined` → `TypeError: not a callable
function`). Probe polyfill parent (M35 eval §7)
membuktikan keduanya SATU-SATUNYA blocker. M36 membangun
keduanya secara native — dan **Gate 1 stability HIJAU
pertama kali**: `playwright-stable.mjs` exit 0,
`{"ok":true}` (`waitForElementState('stable')` resolve,
rect 200×100, rAF timestamp numerik, `performance.now()`
naik). Gate 2 raw-CDP (`cdp-matches-closest.mjs`) **HIJAU,
exit 0, `{"ok":true}`**. `playwright-dom-mo.mjs` tetap
**HIJAU** (regresi, output byte-identik M34/M35).

## 2. Desain

### 2.1 `Element.matches(selector)` (bindings.rs)

- Method di `build_element_proto`, sesudah
  `getBoundingClientRect`. Satu panggilan ke
  `matches_selector_str` (helper baru `matches_element`,
  di samping `select_descendants`) — engine selector
  yang sama dipakai `querySelector` (diimpor
  bindings.rs:73).
- Argumen selector: helper `selector_arg` — harus
  string, bukan string → `TypeError`; argumen hilang →
  `""` → parser menolak ("empty selector") →
  `SyntaxError` (sama seperti Chrome untuk
  `el.matches()`).
- Selector tidak valid → `syntax_error` dengan format
  pesan `select_descendants` (`"invalid selector
  {selector:?}: {e}"`) — BUKAN `false` diam-diam.

### 2.2 `Element.closest(selector)` (bindings.rs)

- Method di `build_element_proto` yang sama. Jalan naik
  dari elemen ITU SENDIRI, lalu `parentElement` demi
  `parentElement`, panggil `matches` di tiap ancestor;
  pertama cocok menang (dikembalikan sebagai wrapper
  node yang sama — `wrap_node`, identitas terjaga),
  atau `null` bila tidak ada.
- Selector tidak valid → `syntax_error` yang SAMA
  dengan `matches` (error muncul di kandidat pertama,
  diri sendiri). Hanya elemen yang di-walk (filter
  `NodeKind::Element(_)` pada `parent_node` — tidak
  pernah text node).
- `parentElement` SUDAH ada (dipakai probe polyfill M35);
  tidak ada yang baru di sisi DOM.

### 2.3 Yang TIDAK berubah (larangan plan dipatuhi)

Tidak ada domain Input; tidak ada global `Element` /
`HTML*`; tidak ada `getComputedStyle` / `defaultView` /
`checkVisibility`; tidak ada `createRange`; tidak ada
`isContentEditable`; tidak ada perubahan pada selector
engine (tidak dibutuhkan — lihat §2.4); tidak disentuh
rAF/performance/rect, tick-pump, `wrap_node` /
`wrapper_cache`, timer, kadens tick.
`BIDI_EVALUATION.md` dan `RETURN_BY_VALUE_EVALUATION.md`
tidak disentuh.

### 2.4 Engine selector SUDAH menangani semua selector `retarget`

Dibuktikan dengan tes, bukan diasumsikan — 8 tes
`matches_closest.rs` lolos di run PERTAMA, tanpa
perubahan engine apa pun:

- Comma list (`SelectorList`, veyra-css selector.rs:75)
  — `"input, textarea, select"`,
  `"button, [role=button], [role=checkbox], [role=radio]"`,
  `"a, input, textarea, button, select, option, optgroup,
  [role=link], [role=button], [role=checkbox],
  [role=radio]"` — semua true/false pada elemen yang
  tepat.
- `[attr]` / `[attr=value]` (matching.rs:129, nilai
  dibandingkan case-insensitive) — `[disabled]`,
  `[role=button]`, `[role=link]`.
- Tag case-insensitive (matching.rs:152,
  `eq_ignore_ascii_case`) — `matches('DIV')` true.
- Parser menolak selector tidak valid: `""` → "empty
  selector", `"div >>"` → error, `"["` → error
  (selector.rs:397 `parse_list`).

Jadi TIDAK ada temuan engine — tidak ada yang perlu
diperbaiki di engine, tidak ada hack di binding.

## 3. Tes Rust (8 baru)

### `crates/veyra-js/tests/matches_closest.rs` (BARU, 8 tes)

Pola `node_*.rs` (fixture HTML kecil, `eval`/`eval_bool`/
`eval_err`):

- `matches_tag_class_id` — tag (`div` true, `span`
  false, `DIV` true), class (`.foo`/`.bar`), id
  (`#target`/`#plain`).
- `matches_comma_list` — `"input, textarea, select"`
  true untuk input, false untuk div;
  `"button, [role=button]"` true untuk button dan
  `[role=button]`, false untuk div biasa.
- `matches_attr` — `[data-x]` true, `[data-y]` false;
  `[role=button]` true / `[role=link]` false pada
  elemen yang sama (dan sebaliknya).
- `matches_invalid_selector_is_syntax_error` —
  `"div >>"`, `"["`, `matches()` (tanpa argumen) →
  `SyntaxError`; `matches(123)` → `TypeError`.
- `matches_detached_element` — `createElement('div')`
  yang belum di-append: `matches` tetap bekerja,
  `closest('div') ===` diri sendiri,
  `closest('body') === null`.
- `closest_self_nearest_null` — self bila cocok;
  ancestor TERDEKAT (bukan terjauh):
  `#name.closest('div')` = `#app` (label/form bukan
  div); `null` bila tidak ada yang cocok.
- `closest_comma_list_and_invalid` — comma list +
  self-first untuk `#btn`; invalid selector →
  `SyntaxError` yang sama; non-string → `TypeError`.
- `retarget_selectors_verbatim` — SEMUA string selector
  yang dipakai `retarget` (plan §1) verbatim, true/false
  pada elemen yang tepat, termasuk `closest('label')`
  dari `#name` = `#lbl`.

## 4. Deviasi + batas (dicatat, bukan disembunyikan)

1. **Tidak ada.** Kontrak plan §2 terpenuhi penuh
   tanpa deviasi: tidak ada perubahan engine, tidak ada
   perilaku yang disederhanakan. Satu-satunya
   penyederhanaan yang diwarisi dari pola file ini
   (bukan dari M36): `matches`/`closest` hanya ada di
   Element prototype — text node tidak punya keduanya,
   yang memang benar menurut spec.
2. **Non-string → `TypeError`, bukan stringify.**
   Plan §2.1 memintanya eksplisit; perlu dicatat bahwa
   ini LEBIH ketat dari `querySelector` (yang memakai
   `arg_string` dan men-stringify). Chrome men-stringify
   (`el.matches(123)` → `false`). Pilihan ini mengikuti
   plan, bukan Chrome — bila El/parent memutuskan
   mengikuti Chrome, ubah `selector_arg` jadi
   `arg_string` (satu baris) + tesnya.

## 5. Real-client results

### 5.1 Gate 1 — Playwright (`playwright-stable.mjs`): HIJAU (pertama kali)

`node crates/veyra-devtools/tests/client/playwright-stable.mjs`
(binary debug di-build dulu dengan `cargo build
--offline`), exit 0:

```
[playwright-stable] waitForElementState(stable) OK
[playwright-stable] getBoundingClientRect OK: {"x":0,"y":0,"width":200,"height":100,"top":0,"left":0,"right":200,"bottom":100}
[playwright-stable] requestAnimationFrame OK: ts=4489.472288
[playwright-stable] performance.now OK: 4489.472288 -> 4597.515663
{"ok":true,"rect":{"x":0,"y":0,"width":200,"height":100,"top":0,"left":0,"right":200,"bottom":100},"ts":4489.472288,"now1":4489.472288,"now2":4597.515663}
```

Script TIDAK diubah dari M35 — yang berubah hanya
engine di bawahnya. Ini menutup rantai M35→M36: tiga API
stability M35 + dua method M36 = Gate 1 stability hijau.

### 5.2 Gate 2 — raw CDP (`cdp-matches-closest.mjs`): HIJAU

`node crates/veyra-devtools/tests/client/cdp-matches-closest.mjs`,
exit 0, `{"ok":true}`. Fixture: `#app > #form > #lbl >
#name` (input), `#btn`, `#target`, `#rolediv`
(`role="button"`):

- `matches` dengan string `retarget` verbatim (comma
  list + `[role=...]` + tag, case-insensitive `DIV`).
- `closest` — self (`#target.closest('div') ===
  #target`), dua level naik (`#name.closest('div') ===
  #app`; label/form bukan div), label
  (`#name.closest('label') === #lbl`), `null`
  (`closest('span')`).
- Invalid selector (`'div >>'`, `'['`) → throw dengan
  `exceptionDetails` berisi `SyntaxError`.

### 5.3 Regresi — `playwright-dom-mo.mjs`: HIJAU

Exit 0, output byte-identik M34/M35:
`{"ok":true,"text":"Target text","liCount":3,"lateText":"Late text","box":{"x":0,"y":0,"width":200,"height":100},"hiddenBox":null}`
— `$ + textContent OK`, `$$ count OK`,
`waitForSelector OK`, `locator textContent OK`,
`boundingBox OK`, `hidden boundingBox null OK`.

## 6. Baterai penuh (§5 plan) — semua run saya sendiri

Baseline M35 → hasil M36 (tes baru: +8 =
`matches_closest`). Suite berat dijalankan sekuensial.
Log di `~/workspace/m36-logs/`.

| Suite | M35 | M36 | Keterangan |
|---|---|---|---|
| Default (`cargo test --offline`) | 666/666, 0 warning | **674/674, exit 0, 0 warning** | log `test-default.txt`; M11 hash 2/2 ok |
| Real-text (`--features real-text`) | 686/686 | **694/694, exit 0** | log `test-real-text.txt`; 2 baris warning = pre-existing `paint` `raster.rs:241` + ringkasan; M11 hash 2/2 ok |
| No-default (`--no-default-features`) | 666/666 | **674/674, exit 0** | log `test-no-default.txt`; M11 hash 2/2 ok |
| Paint real-text (`-p veyra-paint --features real-text`) | 40/40 | **40/40** | log `test-paint.txt` |
| BiDi (`-p veyra-bidi`) | 28/28 | **28/28** | log `test-bidi.txt` |
| DevTools (`-p veyra-devtools`) | 73/73 | **73/73** | log `test-devtools.txt` |
| Stub (`-p veyra-js --no-default-features`) | 9/9 | **9/9** | log `test-stub.txt` |
| `window_events` | 20/20 | **20/20** | log `test-window_events.txt` |
| `node_dispatch` | 12/12 | **12/12** | log `test-node_dispatch.txt` |
| `node_global` | 12/12 | **12/12** | log `test-node_global.txt` |
| `raf_rect` | 9/9 | **9/9** | log `test-raf_rect.txt` |
| `matches_closest` | — | **8/8** | log `test-matches_closest.txt` |
| Fuzz release (`./target/release/veyra fuzz --iterations 2000 --seed 42`) | 2000/2000, 0 panics | **2000/2000, 0 panics** (slowest 1514 µs #1710) | log `fuzz-release.txt`; release binary di-build ulang dulu (`build-release.txt`, exit 0) |
| M11 hash | byte-identik | **byte-identik** (`m11_style_hashes_unchanged` + `m11_geometry_hashes_unchanged` ok di ketiga run) | log `m11-style.txt`, `m11-geom.txt` |

Tidak ada flake di run mana pun kali ini
(`m12_probe_layouts_stay_out_of_phases`,
`measurer_counters_add_up`, `microbenchmark_split_sane`
tidak muncul). Catatan proses: satu run `cargo test`
saya laporkan exit 1 secara keliru di tengah jalan —
itu artefak `grep -c "warning"` di akhir pipeline
(0 match → exit 1), BUKAN kegagalan tes; log
membuktikan 674/674, 0 FAILED, 0 warning.

## 7. Verifikasi mandiri parent

*(Diisi parent.)* Semua angka di bawah adalah hasil run saya
sendiri (log di `/tmp/m36-v-*.txt`); angka subagent di §6
saya pakai hanya sebagai pembanding, bukan sebagai bukti.

**Kode (dibaca, bukan dipercaya):** scope bersih — hanya
file yang tercantum di laporan subagent yang berubah
(`find -newermt` sesudah 00:56 WIB): 1 file source
(bindings.rs), 1 file tes, 1 gate script baru, 7 doc.
`matches_element` (bindings.rs:688) = satu panggilan ke
`matches_selector_str`, error → `syntax_error("invalid
selector …")`. `closest` (:1504): jalan naik dari diri
sendiri via `parent_node` difilter `NodeKind::Element`
— text node tidak pernah di-walk, Document tidak pernah
dikembalikan (filter gagal → loop berhenti). `matches`
(:1492) dan `closest` memakai `selector_arg` yang sama —
lihat koreksi parent di bawah.

**Koreksi parent — non-string argument di-stringify
(BUKAN TypeError).** Plan §2.1 yang SAYA tulis memerintahkan
TypeError untuk argumen non-string, dan subagent mengikuti
kontrak itu (§4.2 eval ini mencatatnya sebagai "lebih ketat
dari Chrome"). Saat verifikasi saya menemukan
`querySelector` — sibling terdekat — memakai `arg_string`
(bindings.rs:342) yang men-stringify SEMUA nilai (dan
Chrome juga men-stringify: `el.matches(123)` → ToString
"123" → selector tidak valid → SyntaxError, BUKAN `false`
— catatan "→ false" di §4.2 eval ini SALAH untuk "123").
Jadi TypeError itu inkonsisten dengan `querySelector`
sendiri DAN dengan Chrome, tanpa manfaat apa pun (driver
selalu mengirim string). Saya perbaiki langsung (preseden
drive-by fix M23): kedua method kini memakai `arg_string`,
`selector_arg` yang tak terpakai DIHAPUS, dan dua tes
non-string diubah ekspektasinya menjadi SyntaxError.
Referensi `selector_arg` di §2.1/§4.2/§9 eval ini kini
kedaluwarsa — yang berlaku adalah `arg_string`.
Sesudah perbaikan: `matches_closest` **8/8**, Gate 2
**{"ok":true}**, Gate 1 **{"ok":true}** (semua di-run
ulang oleh saya).

**Baterai penuh (run saya, sekuensial):** default **674/
674, exit 0, 0 warning**; real-text **694/694, exit 0**;
no-default **674/674, exit 0**; paint **40/40**; BiDi
**28/28**; DevTools **73/73**; stub **9/9**; window
**20/20**; node_dispatch **12/12**; node_global **12/12**;
raf_rect **9/9**; matches_closest **8/8**; fuzz release
**2000/2000, 0 panics** (slowest 1.484 µs #1710, run
saya); M11 hash **byte-identik** (kedua tes ok).

**Flake real-text — DITANGANI, bukan disembunyikan.**
Run real-text saya gagal TIGA kali berturut-turut di
target yang sama (`veyra-layout --lib`, 123 passed /
1 failed): run 1 + 3 = `microbenchmark_split_sane`,
run 2 = `measurer_counters_add_up` — KEDUANYA flake
timing yang SUDAH tercatat di plan §5. Bukti ini
bukan regresi M36: (1) kedua tes ada di modul text
`veyra-layout`, M36 hanya menyentuh `veyra-js`
bindings.rs + 1 file tes — tidak ada jalur kode yang
menghubungkan keduanya; (2) run isolasi 3/3 HIJAU
untuk MASING-MASING tes; (3) load average saat itu
2,44–3,64 di mesin 4 core (daemon runtime sendiri
9,6% CPU) — timing ratio tidak bertahan di bawah
beban; (4) run ke-4 penuh HIJAU 694/694. Run default
saya juga sempat "exit 1" palsu — artefak `grep -c
"warning"` di akhir pipeline (0 match → exit 1),
kelas yang sama dengan catatan proses subagent di §6.

**Gate 1 (run saya, 2× — sebelum DAN sesudah koreksi
stringify): HIJAU, exit 0, `{"ok":true}`** —
`waitForElementState(stable) OK`, rect 200×100, rAF
ts 4712,52, `performance.now()` 4712,52 → 4822,25
(run ke-2: ts 4826,33 → 4941,87). **Pertama kalinya
stability hijau.** Script TIDAK diubah dari M35 —
yang berubah hanya engine di bawahnya. Ini menutup
rantai M35→M36.

**Gate 2 (run saya, 2×): `{"ok":true}`, exit 0.
Regresi `playwright-dom-mo.mjs` (run saya): exit 0,
`{"ok":true,…}` byte-identik M34/M35.**

**Probe raw-CDP saya:** GAGAL JALAN (bukan gagal tes) —
harness WS saya memakai path `/devtools/page/1` yang
salah untuk server ini, menggantung 2 menit lalu saya
kill; file probe dihapus, tidak ada server stray.
Tidak diulang karena tidak ada yang perlu dibuktikan
lagi: Gate 1 memanggil `matches`/`closest` dengan
selector `retarget` persis lewat driver asli, Gate 2
membuktikan invalid selector → SyntaxError, dan 8
tes unit membuktikan sisanya termasuk perilaku
stringify sesudah koreksi.

**Keputusan DONE:** M36 **DONE** — kriteria §8 plan
terpenuhi penuh (Gate 1 hijau, Gate 2 hijau, regresi
hijau, baterai hijau, fuzz + M11 identik).

**Tidak ada server stray** sesudah semua gate.

## 8. Gap berikutnya

1. **Full click (Input domain)** — `waitForElementState
   ('stable')` hijau, tapi click butuh
   `Input.dispatchMouseEvent` dkk (belum ada) +
   `checkElementStates` dengan `["visible", "enabled",
   "stable", "non-inert"]` — yang berarti juga audit
   `isElementInert` (jalur `"non-inert"`, belum dibaca
   penuh) dan `scrollRectIntoViewIfNeeded` (CDP
   `DOM.scrollIntoViewIfNeeded`, M27) — plus
   `getComputedStyle` + `checkVisibility` HARUS
   berpasangan (menambah `getComputedStyle` saja TANPA
   `checkVisibility` MEMECAHKAN jalur `"visible"` —
   `computeElementStyleVisibilityVisible` memanggil
   `element.checkVisibility()`).
2. **`document.createRange` / `Range.getBoundingClientRect`**
   — dibutuhkan untuk text node di `display:contents`.
3. **`Element` / `HTML*` global** — belum ada global
   `Element` (probe M35 harus memakai
   `Object.getPrototypeOf(...)`); dibutuhkan jalur
   `page.textContent` / `innerText` via `elementText`
   (`instanceof HTMLInputElement` dkk).
4. **BiDi `browsingContext.locateNodes`** — belum
   dibangun (CDP DOM domain sudah ada sejak M27).
5. **Network events** (`page.on('request')`,
   `networkidle`), **`browser.createUserContext`**
   (`browser.newContext()`), **navigation history**
   (`page.goBack()` / `goForward()` — belum ada
   back/forward stack).

## 9. Referensi

- Plan: `docs/M36_PLAN.md` (Gate 1 §4 HIJAU — kriteria
  DONE §8 terpenuhi penuh).
- Desain matches/closest: §2 di atas; kode di
  `crates/veyra-js/src/bindings.rs` (`matches_element`,
  `selector_arg`, `set_method "matches"` /
  `"closest"` di `build_element_proto`).
- Driver source: playwright-core 1.65.0
  `coreBundle.js` — `retarget`, `_checkElementIsStable`.
- Gate 1: `crates/veyra-devtools/tests/client/playwright-stable.mjs`
  (ditulis M35, TIDAK diubah).
  Gate 2: `crates/veyra-devtools/tests/client/cdp-matches-closest.mjs`.
- Tes: `crates/veyra-js/tests/matches_closest.rs`.
