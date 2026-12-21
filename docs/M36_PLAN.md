# M36 — `Element.matches` + `Element.closest` (Gate 1 stability hijau)

Status: DONE (2026-11-09, diverifikasi mandiri parent).
DIGAS El 2026-11-09 00:56 WIB. Gate 1 stability HIJAU
pertama kali (`playwright-stable.mjs` exit 0,
`{"ok":true}` — script tidak diubah dari M35, yang
berubah hanya engine di bawahnya). Koreksi parent:
argumen non-string di-stringify seperti `querySelector`
dan Chrome (bukan TypeError) — lihat eval §7.

## 1. Kenapa

M35 membuktikan ketiga API stability (rAF + performance +
rect) bekerja end-to-end lewat driver asli — tapi Gate 1
`playwright-stable.mjs` tetap MERAH karena driver
Playwright memanggil DUA method Element sebelum menyentuh
ketiganya:

```js
// retarget(node, "no-follow-label") — coreBundle.js 1.65.0
if (!element.matches("input, textarea, select") && !element.isContentEditable) {
  element = element.closest("button, [role=button], [role=checkbox], [role=radio]") || element;
}
```

`element.matches` adalah `undefined` → throw `TypeError:
not a callable function`. `element.closest` juga
`undefined` (akan throw berikutnya). Probe polyfill
parent (M35 eval §7) membuktikan keduanya SATU-SATUNYA
blocker: dengan polyfill, SELURUH Gate 1 hijau.
M36 membangun keduanya secara native. Ini BUKAN click
penuh (butuh domain Input — milestone sendiri).

## 2. Kontrak

### 2.1 `Element.matches(selector)`

- Method di `build_element_proto` (bindings.rs:1274).
- Satu baris di atas `matches_selector_str` (sudah
  diimpor bindings.rs:73, dipakai `querySelector` di
  :695): `matches_selector_str(&node, selector)`.
- Argumen harus string; bukan string → TypeError (pola
  binding lain). Selector tidak valid → `syntax_error`
  (pola `select_descendants` :698: `"invalid selector
  {selector:?}: {e}"`) — BUKAN `false` diam-diam.
- Kembalikan boolean: apakah elemen ITU SENDIRI cocok
  dengan selector (tanpa combinator ancestor — itu
  urusan `closest`, bukan `matches`).
- Engine selector SUDAH menangani yang dibutuhkan
  `retarget` (VERIFIKASI dengan tes, jangan diasumsikan):
  comma list (`SelectorList`, veyra-css selector.rs:75),
  `[attr]` / `[attr=value]` (matching.rs:129, nilai
  dibandingkan case-insensitive), tag case-insensitive
  (matching.rs:152, `eq_ignore_ascii_case` — driver
  memakai `"OPTGROUP[DISABLED]"` huruf besar di jalur
  lain). Bila ada selector `retarget` yang ternyata
  TIDAK ditangani engine, laporkan sebagai temuan
  (jangan hack khusus di binding).

### 2.2 `Element.closest(selector)`

- Method di `build_element_proto` (sama).
- Jalan naik dari elemen ITU SENDIRI (`this`), lalu
  `parentElement` demi `parentElement`, panggil
  `matches` di tiap ancestor; kembalikan yang PERTAMA
  cocok, atau `null` bila tidak ada (spec).
- Selector tidak valid → `syntax_error` yang sama
  (pola `matches` — JANGAN beda perilaku antara
  keduanya).
- `parentElement` SUDAH ada (dipakai probe polyfill M35).
  Jangan pakai `parentNode` mentah (bisa text node —
  `closest` hanya elemen).

### 2.3 Yang DILARANG (scope)

- Domain Input (`Input.dispatchMouseEvent` dkk) —
  click penuh milestone sendiri.
- Global `Element` / `HTML*` — `retarget` tidak
  memakainya (method instance, bukan global).
- `getComputedStyle` / `defaultView` / `checkVisibility`
  (harus berpasangan — M35 §2.5).
- `document.createRange` / `Range`.
- `isContentEditable` — `undefined` itu harmless
  (falsy) di `retarget`; JANGAN bangun hanya karena
  "terlihat kurang".
- Perubahan pada selector engine KECUALI bila tes
  membuktikan selector `retarget` gagal — dan bila
  begitu, perbaiki ENGINENYA (bukan hack di binding),
  dengan tes regresi selector.
- Jangan sentuh rAF/performance/rect, tick-pump,
  `wrap_node`/`wrapper_cache`, timer, kadens tick.

## 3. Tes

### Baru: `crates/veyra-js/tests/matches_closest.rs` (pola `node_*.rs`)

- `matches` — tag (`div` true, `span` false, `DIV`
  true — case-insensitive), comma list
  (`"input, textarea, select"` true untuk input,
  false untuk div), `[attr]` (`[disabled]`), `[attr=val]`
  (`[role=button]` true, `[role=link]` false),
  class (`.foo`), id (`#bar`), gabungan
  (`"button, [role=button]"`), selector TIDAK VALID
  (`"div >>"` atau `"["`) → TypeError (bukan false).
- `matches` pada elemen DETACHED (bukan di dokumen) —
  tetap bekerja (selector tidak peduli koneksi).
- `closest` — mengembalikan DIRI SENDIRI bila cocok
  (`div.closest("div") === div`), ancestor terdekat
  (bukan yang terjauh), `null` bila tidak ada yang
  cocok, comma list (`closest("button, [role=button]")`),
  selector tidak valid → TypeError yang sama dengan
  `matches`.
- Selector persis yang dipakai `retarget` (dari §1):
  `"input, textarea, select"`,
  `"button, [role=button], [role=checkbox], [role=radio]"`,
  `"button, [role=button], a, [role=link]"`,
  `"a, input, textarea, button, select, option, optgroup, [role=link], [role=button], [role=checkbox], [role=radio]"`,
  `"label"` — masing-masing diuji true/false pada
  elemen yang tepat.

### Gate 2 — raw CDP baru (`cdp-matches-closest.mjs`)

Pola Gate 2 M25–M35: navigate fixture sederhana,
`Runtime.evaluate` (returnByValue) — `matches` dengan
comma list + `[role=...]` + tag, `closest` naik dua
level + `null`, invalid selector → throw →
`{"ok":true}`, exit 0.

## 4. Gate

### Gate 1 — Playwright stability (`playwright-stable.mjs`, SUDAH ADA)

Script SUDAH ditulis di M35 dan SUDAH benar (memakai
fungsi real, bukan string). JANGAN ubah isinya.
Harapan M36: `waitForElementState('stable')` resolve +
rect 200×100 + rAF + `performance.now()` naik →
`{"ok":true}`, exit 0.
- Selalu `cargo build --offline` (full) dulu sebelum gate.
- Regresi: `playwright-dom-mo.mjs` tetap hijau, exit 0,
  output byte-identik M34/M35.

## 5. Baterai penuh — baseline M35

| Suite | M35 | Harapan M36 |
|---|---|---|
| Default (`cargo test --offline`) | 666/666, 0 warning | 666+N, exit 0, 0 warning |
| Real-text (`--features real-text`) | 686/686 | 686+N, exit 0 |
| No-default (`--no-default-features`) | 666/666 | 666+N, exit 0 |
| Paint real-text (`-p veyra-paint --features real-text`) | 40/40 | 40/40 |
| BiDi (`-p veyra-bidi`) | 28/28 | 28/28 |
| DevTools (`-p veyra-devtools`) | 73/73 | 73+N |
| Stub (`-p veyra-js --no-default-features`) | 9/9 | 9/9 |
| `window_events` | 20/20 | 20/20 |
| `node_dispatch` | 12/12 | 12/12 |
| `node_global` | 12/12 | 12/12 |
| `raf_rect` | 9/9 | 9/9 |
| Fuzz release (`./target/release/veyra fuzz --iterations 2000 --seed 42`, binary di-build ulang dulu) | 2000/2000, 0 panics | 2000/2000, 0 panics |
| M11 hash | byte-identik | byte-identik |

Flake yang SUDAH tercatat (bukan regresi bila muncul):
`m12_probe_layouts_stay_out_of_phases`,
`measurer_counters_add_up`, `microbenchmark_split_sane`
(timing-sensitive; konfirmasi dengan run isolasi 3/3 +
run penuh ulang hijau). JANGAN jalankan suite berat
bersamaan.

## 6. Dokumen

- BARU `docs/MATCHES_CLOSEST_EVALUATION.md` (§1–§6 oleh
  subagent, **§7 kosong untuk parent** — tulis
  `*(Diisi parent — bukan subagent.)*`).
- `docs/DEVTOOLS_EVALUATION.md` §3.16 + §4.
- `docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md` §3.40,
  `docs/ROADMAP.md` (M36 DONE + gap berikutnya yang bernama),
  `docs/ENGINE_DECISIONS.md` §45, `docs/JS_EVALUATION.md` §8
  (`matches`/`closest` masuk daftar yang ADA).
- `BIDI_EVALUATION.md` dan `RETURN_BY_VALUE_EVALUATION.md`
  tidak disentuh.

## 7. Di luar scope

Domain Input; global `Element`/`HTML*`;
`getComputedStyle` / `defaultView` / `checkVisibility`;
`document.createRange` / `Range`; `isContentEditable`;
UI/shell.

## 8. Kriteria DONE

- Kontrak §2 terpenuhi (matches + closest, larangan §2.3
  dipatuhi).
- Tes §3 hijau (termasuk semua selector `retarget` §1
  dan invalid-selector TypeError); Gate 2 hijau.
- **Gate 1 `playwright-stable.mjs` HIJAU, exit 0,
  `{"ok":true}`** — pertama kalinya stability hijau.
- `playwright-dom-mo.mjs` tetap hijau (regresi).
- Baterai §5 hijau + fuzz 2000/2000 + M11 hash identik.
- Dokumen §6 lengkap kecuali §7 eval (punya parent).
- Tidak ada server stray yang tertinggal (`ps aux | grep
  "[v]eyra"` bersih sesudah semua gate).
