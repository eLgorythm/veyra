# M33 — `Node.isConnected`

Status: DONE — terverifikasi mandiri parent 2026-11-08 21:29 WIB
(subagent selesai 21:17 WIB; baterai 652/652 default, 672/672
real-text, no-default 652/652; Gate 2 HIJAU; Gate 1 maju DUA
langkah — `waitForSelector OK`, `locator textContent OK` — lalu
FAIL `boundingBox: expected a box, got null` karena kesegaran
objectId CDP (resolveNode mengembalikan id STABIL per node;
release membunuh handle yang masih dipakai). Dua koreksi parent
di eval §7: `waitForSelector` TIDAK pernah cek "stable"
(stability = jalur actionability), dan `locator.textContent`
TIDAK lewat `elementText()`. Gap berikutnya: kesegaran objectId
(kandidat M34).

## 1. Kenapa

Gate 1 Playwright DOM (`playwright-dom-mo.mjs`) sesudah M32:
`$ + textContent OK`, `$$ count OK`, lalu `FAIL flow:
page.waitForSelector: Timeout 5000ms exceeded` dengan
`12 × locator resolved to hidden <div id="late">Late text</div>`.
`#late` kini ADA (timer jalan) — tapi driver tetap
menganggapnya tidak visible.

Akar — dibuktikan parent (M32 eval §7) dari probe raw CDP
sendiri + source driver:
- `typeof document.getElementById("late").isConnected` →
  `"undefined"`.
- Driver (playwright-core 1.65.0 `coreBundle.js`,
  `elementState` offset 1125737, verbatim):
  ```js
  elementState(node, state, frameVisible) {
      const element = this.retarget(node, ["visible", "hidden"].includes(state) ? "none" : "follow-label");
      if (!element || !element.isConnected) {
        if (state === "hidden")
          return { matches: true, received: "hidden" };
        return { matches: false, received: "error:notconnected" };
      }
  ```
  Guard `!element.isConnected` jalan PERTAMA dan mengembalikan
  `{matches: false, received: "error:notconnected"}` SEBELUM
  `isElementVisible` / `computeBox` pernah dipanggil. Karena
  `isConnected` undefined, guard selalu benar → retry sampai
  timeout. Log "hidden" adalah render driver atas
  `matches: false`, bukan hasil `computeBox`.

`isConnected` adalah properti standar `Node` (spec: node
terhubung bila root-nya adalah Document). Implementasi jujur
di Veyra = parent-chain walk sampai Document — satu accessor,
tanpa state baru.

## 2. Kontrak

### 2.1 Site: `build_node_proto`, `crates/veyra-js/src/bindings.rs`

- Tambah accessor read-only `"isConnected"` di `build_node_proto`
  (bindings.rs:752, pola M29: `define_accessor(&proto,
  "isConnected", Some(get), None, ctx)?`, getter memakai
  `this_node(this)?`).
- Getter: walk `parent_node` (veyra-dom node.rs:447) dari node
  ini ke atas sampai `None`; `true` bila walk mencapai node
  dengan `kind == NodeKind::Document`, `false` bila tidak.
  Document sendiri → `true` (walk 0 langkah, dirinya Document).
  Elemen yang dibuat tapi belum di-append → `false`. Subtree
  yang root-nya DocumentFragment → `false` (bukan Document).
- TIDAK ada state baru di `HostState`, TIDAK ada perubahan
  `veyra-dom` (walk memakai `parent_node` yang sudah ada),
  TIDAK ada perubahan protocol (CDP/BiDi), TIDAK ada perubahan
  layout/paint/style.

### 2.2 Yang DILARANG

- **DILARANG** mengembalikan `true` selalu (blanket-true =
  bohong yang sama seperti yang ditolak M31 untuk
  `enumerable`). Tes harus membuktikan `false` untuk node
  detached.
- **DILARANG** memperluas scope ke `requestAnimationFrame`,
  `performance`, `getBoundingClientRect`, `computeBox` /
  `defaultView`, atau global `Element`/`HTML*`. Itu gap
  berikutnya (lihat §2.3) — catat, jangan bangun.
- **DILARANG** menambah API detach (`remove()` /
  `removeChild`) hanya demi tes: bila tidak ada cara JS
  publik untuk melepas node (cek dulu — M7 mencatat
  `remove()` belum ada), tes `false`-sesudah-lepas
  diganti tes detached-subtree (lihat §3). Gap detach API
  dicatat, bukan diperbaiki di sini.

### 2.3 Yang menunggu sesudah M33 (SUDAH diaudit parent — bukan tebakan)

Urutan pasti di jalur `waitForSelector` visible (driver,
`checkElementStates` offset ~1122921): state yang diminta
adalah `["visible", "stable"]`, dan **"stable" dicek
DULU** (`_checkElementIsStable`):

1. `_checkElementIsStable` memanggil
   `this.utils.builtins.requestAnimationFrame(raf)` — builtins
   menangkap rAF page saat install, atau `undefined` bila
   tidak ada. Pemanggilan pertama ini DI LUAR try/catch →
   bila rAF undefined, TypeError sinkron → gate gagal CEPAT
   dengan error (BUKAN timeout). **Jadi blocker berikutnya
   sesudah M33 adalah `requestAnimationFrame` (kandidat M34).**
2. Sesudah rAF ada, `check()` memanggil
   `this.utils.builtins.performance.now()` — **`performance`
   TIDAK ADA di Veyra** (grep seluruh `veyra-js/src/` → 0 hit)
   — lalu `element.getBoundingClientRect()` (juga undefined,
   probe M32). Keduanya blocker berurutan sesudah rAF.
3. Sesudah stability lolos, `elementState(node, "visible")`
   → `isElementVisible` → `computeBox` (prediksi M31:
   early-return `visible: true` tanpa `defaultView` — MASIH
   prediksi, belum terjangkau, jangan diklaim).
4. Langkah gate sesudahnya (`locator.textContent`,
   `boundingBox`) kemungkinan butuh global `Element` /
   `HTMLInputElement` (audit M29) — tetap gap sesudah
   `waitForSelector` lolos.

## 3. Tes

### Baru: `crates/veyra-js/tests/node_isconnected.rs` (pola `node_global.rs`)

- Document → `true`; `documentElement` → `true`; elemen di
  dalam dokumen → `true`; text node di dalam dokumen → `true`.
- `document.createElement('div')` yang belum di-append →
  `false`; subtree detached (div dibuat, child di-append ke
  div detached itu) → `false` untuk child maupun parent.
- Bila ada API detach publik (`removeChild` — cek dulu):
  append lalu lepas → `false`. Bila TIDAK ada, catat di eval
  doc (gap detach API, bukan M33) dan JANGAN bangun API-nya.
- `x instanceof Node` tetap benar untuk node yang dicek
  (identitas wrapper tidak berubah).

### Gate 2 — raw CDP baru (`cdp-node-isconnected.mjs`)

Pola Gate 2 M25–M32: navigate ke fixture, `Runtime.evaluate`
(returnByValue) — `#late` (sesudah timer, atau elemen statis)
`isConnected === true`, elemen detached `=== false`,
`document.isConnected === true` → `{"ok":true}`, exit 0.

## 4. Gate

### Gate 1 — Playwright DOM (`playwright-dom-mo.mjs`): HARUS MAJU

- SEBELUM M33 (baseline M32): `$ + textContent OK`,
  `$$ count OK`, lalu `FAIL flow: page.waitForSelector:
  Timeout 5000ms exceeded` dengan `12 × locator resolved to
  hidden`.
- SESUDAH M33, M33 DONE bila `waitForSelector` TIDAK LAGI
  gagal pada `error:notconnected` — harapan konkret (§2.3):
  gate gagal CEPAT dengan error TypeError dari
  `requestAnimationFrame` yang undefined (BUKAN timeout 5
  detik). Bila gagal di tempat lain, catat blocker
  sebenarnya, jangan ditebak. M33 DONE = `isConnected`
  terbukti + `notconnected` hilang; langkah sesudahnya
  adalah M34.
- JANGAN ubah isi `playwright-dom-mo.mjs`. Selalu
  `cargo build --offline` (full) dulu sebelum gate.

## 5. Baterai penuh — baseline M32

| Suite | M32 | Harapan M33 |
|---|---|---|
| Default (`cargo test --offline`) | 644/644, 0 warning | 644+N, exit 0, 0 warning |
| Real-text (`--features real-text`) | 664/664 | 664+N, exit 0 |
| No-default (`--no-default-features`) | 644/644 | 644+N, exit 0 |
| Paint real-text (`-p veyra-paint --features real-text`) | 40/40 | 40/40 |
| BiDi (`-p veyra-bidi`) | 28/28 | 28/28 |
| DevTools (`-p veyra-devtools`) | 69/69 | 69+N |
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

- BARU `docs/NODE_IS_CONNECTED_EVALUATION.md` (§1–§6 oleh
  subagent, **§7 kosong untuk parent** — tulis
  `*(Diisi parent — bukan subagent.)*`).
- `docs/DEVTOOLS_EVALUATION.md` §3.13 + §4.
- `docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md` §3.37,
  `docs/ROADMAP.md` (M33 DONE + gap berikutnya yang bernama),
  `docs/ENGINE_DECISIONS.md` §42, `docs/JS_EVALUATION.md` §8
  (isConnected masuk daftar yang ADA).
- `BIDI_EVALUATION.md` dan `RETURN_BY_VALUE_EVALUATION.md`
  tidak disentuh.

## 7. Di luar scope

`requestAnimationFrame`; `performance`;
`getBoundingClientRect`; `computeBox` / `defaultView`;
global `Element`/`HTML*`; Input; network events;
`createUserContext`; navigation history; API detach
(`remove()`/`removeChild`); UI/shell.

## 8. Kriteria DONE

- Kontrak §2 terpenuhi (satu accessor, parent-chain walk,
  larangan §2.2 dipatuhi).
- Tes §3 hijau (termasuk kasus `false` detached — blanket-true
  terbukti tidak terjadi); Gate 2 hijau; Gate 1 tidak lagi
  gagal pada `notconnected` (harapan: gagal cepat pada rAF
  — itu M34).
- Baterai §5 hijau + fuzz 2000/2000 + M11 hash identik.
- Dokumen §6 lengkap kecuali §7 eval (punya parent).
- Tidak ada server stray yang tertinggal (`ps aux | grep
  "[v]eyra"` bersih sesudah semua gate).
