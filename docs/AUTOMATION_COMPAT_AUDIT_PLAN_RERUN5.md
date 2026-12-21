# Re-run 7 Fase 2 — Automation Audit BiDi vs CDP vs Baseline M182

Lanjutan re-run 7 (order El 2026-12-10 06:20 WIB via parent Veyra).
Fase 1 VERIFIED: semua suite persis baseline M182, matrix 204/93,
nol temuan engine. Plan sebelumnya: `AUTOMATION_COMPAT_AUDIT_PLAN_RERUN4.md`
(re-run 6, baseline M160, log `~/workspace/autocompat5-logs-v/`).

## Baseline automation (re-run 6, M160) + delta M161–M182

- Kedua jalur GREEN **22/22 BiDi + 22/22 CDP**; smoke 22/22;
  combined M122 **13/13**; worker BiDi **6/6**, worker CDP **4/4**;
  both-live **4/4**; M148 attach **9/9**; ax gate **44/44**;
  userContext **12/12**; ariaSnapshot-vs-tree cross-check **9/9**.
- CDP **92 metode / 16 domain** (M161 `Page.setDocumentContent`
  menaikkan 91→92); BiDi **39 arms** di M160 — recount wajib dari
  source (M164 accessibility locator masuk `locateNodes` yang sudah
  ada; buktikan, jangan asumsikan).
- Permukaan automation baru M161–M182 yang diaudit fase ini: AX
  events CDP (M163), BiDi `accessibility` locator (M164), arbitrasi
  pause mode gabungan (M165), iframe frame tree + `page.frames()`
  kedua driver (M179), shadow DOM selector piercing (M180), bfcache
  goBack/goForward restore (M181), frameset frame contexts (M182).
- F1–F3 automation lama tetap CLOSED (evaluate hang tab pre-existing,
  stale keep-alive, `page.content()`); asimetri exception BiDi tanpa
  pesan vs CDP `exception.description` = limitasi terdokumentasi.

## Aturan mengikat

Sama seperti fase 1: audit dulu dari source, test hanya yang ada,
tanpa mock, nol perubahan `.rs`/engine, DEFERRED dilaporkan bukan
PASS/FAIL, gagal eksternal dibedakan dari gagal engine, dilarang
probe Shopee/Tokopedia/TikTok/bank, jangan edit skrip probe.
Temuan dicatat di `findings.md` log dir saat ditemukan; parent
Testing update Dashboard ACS. Sequencing CPU: cek `pgrep -x
cargo/rustc/veyra` sebelum run berat, jangan berdampingan dengan
cargo lain (chat Benchmark Veyra bisa run berat).

## Scope fase 2

1. **Recount protokol dari source**: metode CDP per domain (harap
   92/16) dan arms BiDi (harap 39 atau jelaskan delta dari kode).
   Metode hitung: string `Domain.Method` distinct di region dispatch
   `crates/veyra-devtools/src/server.rs`, kurangi event; arms dari
   match dispatch BiDi. Angka harus bisa direproduksi parent.
2. **Run audit suite** (skrip re-run 6 di `autocompat5-logs-v/` +
   client dirs; salin yang perlu ke log dir baru, jangan sentuh
   evidence lama): jalur BiDi 22 check, jalur CDP 22 check, smoke,
   combined M122, worker kedua jalur, both-live, attach M148, ax
   gate, userContext, ariaSnapshot cross-check, exception asymmetry,
   unknown-method, evaluate-origins, stale-keepalive. Binary M182
   (debug `bb280b87…`, release `76993a36…`) dengan cek sha sebagai
   perintah abort di driver.
3. **Audit permukaan baru M161–M182 dari sisi automation**: gate
   milestone-nya sudah jalan di regresi fase 1 (iframe 16/16, shadow
   15/15, bfcache 13/13, frameset 14/14, AX events 13/13, BiDi
   accessibility locator 16/16) — kutip log fase 1
   (`~/workspace/testcap7-logs-v/`), jangan duplikasi run. Nilai:
   apakah `page.frames()`/frameLocator, piercing, restore
   goBack/goForward, dan frame contexts berperilaku seperti yang
   skrip Playwright/Puppeteer standar harapkan; deviasi dicatat apa
   adanya (mis. frameLocator click/fill belum dicoba di M179).
4. **Verdict per jalur** (GREEN/YELLOW/RED) dengan bukti log.

## Deliverables fase 2

- Log mentah di `~/workspace/autocompat6-logs-v/`.
- Hasil di `docs/AUTOMATION_COMPAT_AUDIT_RESULTS_RERUN5.md`:
  recount, tally tiap check vs baseline, audit permukaan baru,
  verdict. Parent Testing menulis verifikasi independen di doc sama.
- Laporan balik builder ringkas: angka per jalur + verdict + temuan;
  output panjang ke file log.
