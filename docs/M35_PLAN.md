# M35 — Stability untuk jalur action: `requestAnimationFrame` + `performance` + `getBoundingClientRect`

Status: DONE (2026-11-09, diverifikasi mandiri parent).
DIGAS El 2026-11-08 23:50 WIB. Kapabilitas yang dinamai
(rAF + performance + getBoundingClientRect) TERBUKTI
(Gate 2 hijau, 13 tes baru hijau, probe polyfill hijau
lewat driver asli — lihat `docs/RAF_RECT_EVALUATION.md`
§7). Gate 1 sebagai script tetap MERAH karena
`Element.matches`/`Element.closest` (gap bernama lain —
kriteria M36, bukan M35; koreksi plan §2.5 di eval §7).
Plan ditulis parent. Implementasi oleh subagent; verifikasi
mandiri oleh parent (seperti M21–M34).

## 1. Kenapa

Gate 1 DOM hijau (M34) hanya membuktikan SELECTOR flow.
Alur ACTION Playwright (click/fill/dkk) melewati
`checkElementStates` dengan state `["visible", "enabled",
"stable", "non-inert"]` — dan "stable" dicek DULU. Hari ini
ketiganya `undefined`:

- `requestAnimationFrame` — driver `_checkElementIsStable`
  memanggil `this.utils.builtins.requestAnimationFrame(raf)`
  (builtins menangkap rAF page saat install, atau
  `undefined`). Tanpa rAF, stability check melempar
  TypeError sinkron.
- `performance.now()` — `check()` memanggil
  `this.utils.builtins.performance.now()` sebelum membaca
  rect (grep seluruh `veyra-js/src/` → 0 hit `performance`).
- `element.getBoundingClientRect()` — `check()` membandingkan
  rect antar frame (grep `veyra-js/src/bindings.rs` → 0 hit).

M35 membangun ketiganya. Gate M35 BUKAN click penuh (butuh
domain Input + `closest` — lihat §2.3), melainkan
`waitForElementState('stable')`, yang oleh server
(`coreBundle.js`, `ElementHandle.waitForElementState`)
diterjemahkan menjadi `checkElementStates(node, ["stable"],
true)` — HANYA stability, tanpa visible/enabled/non-inert.

## 2. Kontrak

### 2.1 `requestAnimationFrame` / `cancelAnimationFrame` (global)

- Instal di `install_globals` (bindings.rs:2947, pola
  `setTimeout` di :3226).
- `requestAnimationFrame(cb)` → id numerik (counter mulai 1,
  seperti timer); `cancelAnimationFrame(id)` menghapus
  callback yang masih pending (yang sedang jalan tidak
  terpengaruh). `cb` harus function, kalau bukan → TypeError
  (pola `set_timer`).
- Callback disimpan di `HostState` (field baru, pola
  `timers`), DIDRAIN di `BoaRuntime::tick` (runtime.rs:1290,
  sesudah timer): snapshot queue dulu — callback yang
  mendaftarkan rAF baru selama drain jalan di tick
  BERIKUTNYA, bukan tick yang sama (spec). Callback yang
  melempar → script error (pola timer), callback lain tetap
  jalan.
- Argumen callback = timestamp `performance.now()` saat
  dipanggil.
- Penggerak tick TIDAK berubah: server automation men-tick
  tiap 10 ms (M32, actor loop) → rAF jalan ~100×/detik di
  bawah server; `veyra js` one-shot TIDAK pernah men-tick
  (grep `tick_js` di `veyra-cli/src/main.rs` → 0 hit) →
  rAF di sana tidak pernah jalan, SAMA seperti `setTimeout`
  one-shot. Itu perilaku yang sudah ada, bukan
  penyimpangan baru — catat di eval doc, jangan bangun
  thread/ticker baru. **DILARANG** thread ticker baru,
  **DILARANG** mengubah kadens tick M32.

### 2.2 `performance` (global)

- Objek global `performance` dengan `now()` dan
  `timeOrigin`.
- `now()` = milidetik (float) sejak time origin, dihitung
  dari `HostState.now` (jam yang sama dengan timer —
  `state.now` di-set tiap `tick`).
- Time origin: tangkap SEKALI saat `HostState` dibuat
  (field baru `time_origin: Instant` + epoch ms dari
  `SystemTime` saat yang sama — JANGAN pakai `state.now`
  sebagai origin, ia bergerak tiap tick).
- `timeOrigin` = epoch ms (float) saat origin. Bila tidak
  ada `SystemTime` yang masuk akal di konteks ini, catat
  dan putuskan di implementasi — JANGAN mengarang angka.

### 2.3 `Element.getBoundingClientRect()`

- Method di `build_element_proto` (bindings.rs:1274).
  Kembalikan PLAIN OBJECT `{x, y, width, height, top, left,
  right, bottom}` (deviasi terdokumentasi: bukan DOMRect —
  tidak ada konstruktor DOMRect; driver hanya membaca
  `.top/.left/.width/.height`).
- Nilai = BORDER box dalam CSS px, relatif terhadap viewport
  (scroll offset 0 — invarian yang sama dengan quad M27).
  Elemen inline → UNION semua fragmen barisnya (bukan
  first-fragment M27 — union itu murah karena `frags`
  sudah ada, dan ini perilaku Chrome yang benar).
- Node TANPA layout box (display:none, detached, belum
  pernah di-layout) → rect NOL semua (perilaku Chrome
  yang benar, bukan kebohongan).
- Jembatan layout MENGIKUTI preseden hook: `fetch_hook` /
  `module_fetch_hook` di `HostState`, diinstal Engine
  (`set_fetch_hook`, engine-api lib.rs:383, runtime dibuat
  :359). Tambah hook layout di `HostState` + setter di
  `BoaRuntime`, diinstal Engine saat membuat runtime.
  Hook mengembalikan border box node dari layout tree
  YANG SEDANG BERJALAN (bukan snapshot basi) — gunakan
  kembali query `dom_geometry` (dom.rs:314, `own` +
  `frags`) atau pemetaan node→box yang sama.
  Bila hook `None` (runtime telanjang tanpa Engine) →
  TypeError jujur ("no layout engine"), BUKAN angka nol
  palsu.
- Engine memastikan layout segar SEBELUM JS jalan:
  `evaluate_js` / `evaluate_js_awaited` /
  `call_function_on` memanggil `self.layout(w, h)` dulu
  (pola yang sama dipakai `layout_metrics` lib.rs:1263 dan
  `dom_geometry` dom.rs:319; VERIFIKASI sifat no-op-saat-
  bersih di implementasi, jangan diasumsikan).
- Deviasi yang HARUS dicatat (bukan disembunyikan): skrip
  yang memutasi DOM lalu membaca rect DALAM evaluate yang
  sama mendapat box pra-mutasi (layout ulang hanya terjadi
  sebelum evaluate, dan `mutated` baru diproses
  `after_js`). Gate M35 tidak menyentuh kasus ini; jangan
  pura-pura Chrome-sempurna.
- **DILARANG** merestrukturisasi kepemilikan `Engine`
  (mis. `Rc<RefCell<LayoutEngine>>`) demi hook ini.
  **DILARANG** mengubah `wrap_node` / `wrapper_cache`,
  timer, atau kadens tick.

### 2.4 Yang DILARANG (scope)

- Domain Input (`Input.dispatchMouseEvent` dkk) —
  click penuh butuh itu, milestone sendiri.
- `getComputedStyle` / `defaultView` / `checkVisibility` —
  lihat §2.5.
- `Element.closest`, `document.createRange`,
  `Range.getBoundingClientRect` — lihat §2.5.
- `DOMRect`, `DOMPoint`, dan teman-temannya.

### 2.5 Yang menunggu sesudah M35 (SUDAH diaudit parent)

- Jalur click penuh: `checkElementStates` dengan
  `["visible","enabled","stable","non-inert"]` juga butuh:
  - `elementState "visible"` → `computeBox` →
    `getElementComputedStyle` → `ownerDocument.defaultView`
    `undefined` → early-return `{visible: true}`.
    **Prediksi M31 kini TERBUKTI dari source driver**
    (coreBundle.js offset 936534): tanpa defaultView,
    visible = true. Jebakan: bila `getComputedStyle`
    ditambah NANTI tanpa `checkVisibility`, jalur visible
    RUSAK (`computeElementStyleVisibilityVisible` memanggil
    `element.checkVisibility()` — masih undefined →
    TypeError). Keduanya harus datang berpasangan.
  - `elementState "enabled"` → `getAriaDisabled` →
    `hasAttribute` (ADA, bindings.rs:1339) + `closest`
    (TIDAK ADA) untuk `OPTGROUP[DISABLED]` / `FIELDSET`.
  - `elementState "non-inert"` → `isElementInert`
    (belum dibaca penuh parent — audit saat milestone-nya).
  - `display:contents` → jalan anak via firstChild /
    nextSibling (ADA) + `createRange` untuk text node
    (TIDAK ADA).
  - `scrollRectIntoViewIfNeeded` → delegate CDP
    `DOM.scrollIntoViewIfNeeded` (M27) + domain Input.
- Jadi kandidat M36 = click end-to-end (Input +
  `closest` + audit `isElementInert`), BUKAN bagian M35.

## 3. Tes

### Baru: `crates/veyra-js/tests/raf_rect.rs` (pola `node_*.rs`)

Drive tick manual seperti tes timer (`rt.tick(t0 + …)`,
runtime.rs:1724):
- `requestAnimationFrame` callback jalan pada `tick`
  (bukan sebelum), menerima timestamp numerik; dua rAF
  berurutan menerima timestamp naik (drive `now` maju).
- Callback yang mendaftar rAF baru selama drain → jalan
  di tick BERIKUTNYA (bukan tick yang sama).
- `cancelAnimationFrame` sebelum tick → callback tidak
  jalan; cancel id tak dikenal = no-op.
- Callback yang melempar → script error tercatat, rAF lain
  tetap jalan.
- `performance.now()` naik antar tick; `timeOrigin` angka
  dan `now() <` selisih wajar; `typeof performance.now`
  `"function"`.
- `getBoundingClientRect` pada runtime telanjang (hook
  `None`) → TypeError, bukan nol palsu.

### Nilai rect — di `crates/veyra-devtools/tests/integration.rs`

Runtime telanjang tidak punya layout — nilai rect HANYA
dapat dites lewat CDP (Engine sungguhan): resolve
`#target` (fixture M27: content 200×100, padding 10,
border 5, margin 20) → `Runtime.callFunctionOn`
`this.getBoundingClientRect()` → border box
`{x:0, y:0, width:230, height:130}` (border box M27:
230×130; posisi 0,0 karena margin tidak masuk rect dan
fixture di body margin 0 — periksa terhadap fixture
yang sebenarnya dipakai `dom_page()`); `#hidden`
(display:none) → semua nol. Bila fixture `dom_page()`
berbeda, sesuaikan angka dengan geometri fixture itu
dan tulis alasannya di komentar tes.

### Gate 2 — raw CDP baru (`cdp-raf-rect.mjs`)

Pola Gate 2 M25–M34: navigate fixture sederhana
(`#target` 200×100 TANPA padding/border → rect
200×100), `Runtime.evaluate` (returnByValue) —
`getBoundingClientRect()` → `{x:0,y:0,width:200,
height:100}`; `performance.now()` angka; rAF promise
selesai dengan timestamp angka; cancelAnimationFrame
membatalkan (flag tetap false sesudah 100 ms) →
`{"ok":true}`, exit 0.

## 4. Gate

### Gate 1 — Playwright stability (`playwright-stable.mjs`, BARU)

Script baru di `crates/veyra-devtools/tests/client/`:
navigate fixture sederhana → `page.$('#target')` →
`handle.waitForElementState('stable')` (HARUS resolve,
bukan timeout) → evaluate `getBoundingClientRect()`
→ 200×100 → evaluate rAF promise + `performance.now()`
naik → `{"ok":true}`, exit 0.
- JANGAN ubah `playwright-dom-mo.mjs` (tetap hijau —
  cek ulang sebagai regresi: exit 0, `{"ok":true}`).
- Selalu `cargo build --offline` (full) dulu sebelum gate.

## 5. Baterai penuh — baseline M34

| Suite | M34 | Harapan M35 |
|---|---|---|
| Default (`cargo test --offline`) | 653/653, 0 warning | 653+N, exit 0, 0 warning |
| Real-text (`--features real-text`) | 673/673 | 673+N, exit 0 |
| No-default (`--no-default-features`) | 653/653 | 653+N, exit 0 |
| Paint real-text (`-p veyra-paint --features real-text`) | 40/40 | 40/40 |
| BiDi (`-p veyra-bidi`) | 28/28 | 28/28 |
| DevTools (`-p veyra-devtools`) | 70/70 | 70+N |
| Stub (`-p veyra-js --no-default-features`) | 9/9 | 9/9 |
| `window_events` | 20/20 | 20/20 |
| `node_dispatch` | 12/12 | 12/12 |
| `node_global` | 12/12 | 12/12 |
| Fuzz release (`./target/release/veyra fuzz --iterations 2000 --seed 42`, binary di-build ulang dulu) | 2000/2000, 0 panics | 2000/2000, 0 panics |
| M11 hash | byte-identik | byte-identik |

Flake yang SUDAH tercatat (bukan regresi bila muncul):
`m12_probe_layouts_stay_out_of_phases`,
`measurer_counters_add_up`, `microbenchmark_split_sane`
(timing-sensitive; konfirmasi dengan run isolasi 3/3 +
run penuh ulang hijau). JANGAN jalankan suite berat
bersamaan.

## 6. Dokumen

- BARU `docs/RAF_RECT_EVALUATION.md` (§1–§6 oleh
  subagent, **§7 kosong untuk parent** — tulis
  `*(Diisi parent — bukan subagent.)*`).
- `docs/DEVTOOLS_EVALUATION.md` §3.15 + §4.
- `docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md` §3.39,
  `docs/ROADMAP.md` (M35 DONE + gap berikutnya yang bernama),
  `docs/ENGINE_DECISIONS.md` §44, `docs/JS_EVALUATION.md` §8
  (rAF/performance/getBoundingClientRect masuk daftar yang
  ADA, dengan deviasi yang dicatat §2.3).
- `BIDI_EVALUATION.md` dan `RETURN_BY_VALUE_EVALUATION.md`
  tidak disentuh.

## 7. Di luar scope

Domain Input; `getComputedStyle` / `defaultView` /
`checkVisibility`; `Element.closest`; `document.createRange`
/ `Range`; `DOMRect`; UI/shell.

## 8. Kriteria DONE

- Kontrak §2 terpenuhi (rAF + performance + rect, larangan
  §2.1/§2.3/§2.4 dipatuhi, deviasi §2.3 dicatat).
- Tes §3 hijau (termasuk cancel, drain-next-tick, dan
  TypeError tanpa hook); Gate 2 hijau; Gate 1
  `waitForElementState('stable')` resolve + rect 200×100
  + rAF + performance naik.
- `playwright-dom-mo.mjs` tetap hijau (regresi).
- Baterai §5 hijau + fuzz 2000/2000 + M11 hash identik.
- Dokumen §6 lengkap kecuali §7 eval (punya parent).
- Tidak ada server stray yang tertinggal (`ps aux | grep
  "[v]eyra"` bersih sesudah semua gate).
