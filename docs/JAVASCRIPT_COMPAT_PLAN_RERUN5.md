# Re-run 7 Fase 3 — JavaScript Compatibility vs Baseline M182

Lanjutan re-run 7 (order El 2026-12-10 06:20 WIB via parent Veyra).
Fase 1 + 2 VERIFIED. Plan sebelumnya:
`JAVASCRIPT_COMPAT_PLAN_RERUN4.md` (re-run 6, baseline M160, log
`~/workspace/jscompat5-logs-v/`).

## Baseline jscompat (re-run 6, M160)

- **80/0/0 kedua jalur** (Playwright CDP + Puppeteer BiDi),
  DEFERRED **0**; cross-path `veyra both` **6/6**.
- F1–F4 + G2 tetap CLOSED; diag N1 (exception message asymmetry)
  sesuai perilaku terkini, limitasi terdokumentasi.
- Skrip suite di client dirs + driver re-run 6; binary M182
  (debug `bb280b87…`, release `76993a36…`) cek sha perintah abort.

## Aturan mengikat

Sama seperti fase 1–2: audit dulu dari source, test hanya yang ada,
tanpa mock, nol perubahan `.rs`/engine, DEFERRED dilaporkan bukan
PASS/FAIL, jangan edit skrip probe. **Tes baru report-first** —
fase ini menjalankan suite yang ada dan mengaudit cakupan permukaan
JS baru M161–M182; usulan tes baru masuk fase 4, tidak dibangun di
sini. Temuan dicatat di `findings.md` log dir saat ditemukan; parent
Testing update Dashboard ACS. Sequencing CPU: cek `pgrep -x
cargo/rustc/veyra` sebelum run berat.

## Scope fase 3

1. **Run jscompat suite kedua jalur** (80 check × CDP + BiDi) +
   cross-path `veyra both` 6/6. Tally persis baseline atau jelaskan
   delta dari log.
2. **Konfirmasi F1–F4 + G2 tetap closed** dan perilaku diag N1
   terkini, dari check yang ada di suite.
3. **Audit cakupan permukaan JS M161–M182** terhadap suite: mana
   yang sudah ter-cover check jscompat, mana yang hanya ter-cover
   gate milestone/regresi fase 1, mana yang belum ter-cover sama
   sekali (bahan fase 4): document.write/setContent, form/DOM APIs,
   Headers/bodyUsed/Request/Response/fetch(Request), sibling
   family, worker navigator, import-map scopes, location.hash +
   assign/replace/reload, ErrorEvent/DOMException/reportError,
   timer/handler throws, TextEncoder/TextDecoder, WebSocket binary
   frame, iframe/shadow/bfcache/frameset DOM surface.

## Deliverables fase 3

- Log mentah di `~/workspace/jscompat6-logs-v/`.
- Hasil di `docs/JAVASCRIPT_COMPAT_RESULTS_RERUN5.md`: tally kedua
  jalur + cross-path, status F1–F4/G2/N1, tabel audit cakupan.
  Parent Testing menulis verifikasi independen di doc sama.
- Laporan balik builder ringkas; output panjang ke file log.
