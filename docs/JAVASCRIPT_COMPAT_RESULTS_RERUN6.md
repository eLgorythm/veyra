# Re-run 8 Fase 3 — JavaScript Compatibility vs Baseline M189: Hasil Builder

Builder fase 3, 2026-12-12. Plan: `docs/JAVASCRIPT_COMPAT_PLAN_RERUN6.md`.
Log mentah: `~/workspace/jscompat7-logs-v/` (15 file, driver
`run-jscompat7.sh`). Binary M189 dicek sha sebagai perintah abort di
driver (debug `860cd726…`, release `af526700…`). Nol perubahan
`.rs`/skrip. DEFERRED **0**.

## Tally

- **BiDi 96/0/0** — `{"ok":true,"passed":96,"failed":[],"deferred":[]}`,
  exit 0.
- **CDP 96/0/0** — JSON sama, exit 0.
- **Cross-path `veyra both` 6/6**, exit 0.
- Per-section identik kedua jalur: A11 B10 C4 D11 E12 F24 G8 H16
  (section H = permukaan M161–M182 sejak build 20 tes). Persis
  baseline; tidak ada delta.

## F1–F4 / G2 / N1 / N2

- F1–F4 PASS di kedua jalur (window.onerror, click-to-focus,
  URL.href fragment, location.href setter — terkonfirmasi di `.err`).
- Diag G2 0 ms ×2: `polling_order:"sync,promise,queue,timeout"` —
  G2 closed, stabil.
- Diag3 N1: same-evaluate `/pushed3`. N2: `evalMarker:"<wiped>"` +
  `popstate:/` — tidak berubah; traversal same-document, bukan
  restore bfcache, konsisten.

## Audit cakupan permukaan JS M183–M189 vs suite

Suite tetap 96 check (section A–H); tidak ada permukaan M183–M189
yang ter-cover penuh check jscompat. Semuanya ter-cover gate
milestone di regresi fase 1 kedua driver
(`~/workspace/testcap8-logs-v/`). Bahan fase 4 report-first —
tidak ada tes baru dibangun di fase ini.

| Milestone | Di jscompat | Gate fase 1 (kedua driver) |
|---|---|---|
| M183 encode_fragment | Parsial: (H) location.hash set/get after settle; encode set spek tidak dites | `encode-fragment` (CDP 6/6) |
| M184 frameLocator DOM | Tidak ada | `framelocator` |
| M185 worker-throw | Parsial: (H) reportError identity + timer throw (window, bukan worker) | `error-surface` |
| M186 cloneNode/append/prepend | Tidak ada (`append` di suite = Headers.append) | `clonenode` (CDP 10/10) |
| M187 event deviations | Tidak ada (eventPhase/stopImmediate/passive/composedPath/isTrusted nol hit) | `event-deviations` (CDP 14/14) |
| M188 isSecureContext + document.timeline | Tidak ada | `small-batch` |
| M189 Range mutation + setBaseAndExtent | Tidak ada | `range-mutation` (BiDi 12/12) |

Framing koreksi: Range ada sejak M54, Selection M58 (gate
`range-selection-treewalker` + `selection` kedua driver di fase 1);
`@supports` M147 tidak ada di jscompat; `innerText` M48 hanya
check dasar (`innerText:alpha`), perilaku hidden-element tidak di
suite. Kandidat fase 4: section I jscompat untuk permukaan
M183–M189, meniru pola section H.

## Deliverables

- Log: `~/workspace/jscompat7-logs-v/` (driver + log/err per jalur
  + diag + `findings.md`).
- Doc hasil ini. Verifikasi independen parent Testing menyusul di
  doc yang sama.

## Verifikasi independen parent Testing (2026-12-12 ~05:1x WIB)

Log mentah `~/workspace/jscompat7-logs-v/` (15 file): dua baris
`"passed":96` (CDP + BiDi), cross-path `"passed":6` failed kosong,
diag G2 `polling_order:"sync,promise,queue,timeout"` dua jalur,
semua `.err` FAIL 0. Git bersih di luar doc testing.

**Verdict parent: fase 3 VERIFIED — 96/0/0 dua jalur, cross-path
6/6, DEFERRED 0, persis baseline; permukaan M183–M189 belum
ter-cover jscompat (kandidat section I fase 4), ter-cover gate
regresi fase 1.**
