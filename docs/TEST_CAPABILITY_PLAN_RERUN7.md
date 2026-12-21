# Re-run 7 Fase 1 — Capability-Aware Testing vs Baseline M182

Perintah: El 2026-12-10 06:20 WIB ("Kalo DONE lanjut ke testing ya"),
diteruskan parent Veyra 2026-12-10 07:58 WIB setelah M182 frameset
Tier 1 DONE & parent-verified (commit `173b6bd`).

## Baseline M182 (parent-verified)

- Gate frameset 14/14 kedua driver
- Battery **1963/1983/1963/83**, TND **104/47**
- Regresi **258/258**, raw **17/17**, Gate 3 **23/23**
- Matrix **202 fitur / 92 VERIFIED** (IMPLEMENTED 89, PARTIAL 6,
  NOT_IMPLEMENTED 13, BLOCKED 2)
- CDP **92 metode / 16 domain**, WPT **1344/1692**
- Binary debug `bb280b87…`, release `76993a36…` (audit Testing
  2026-12-10 07:58 WIB; HEAD `173b6bd`, tree bersih)

PARTIAL saat ini (6): Shadow DOM, XPath 1.0, `<iframe>`,
`<frameset>`/`<frame>`, `document.evaluate` + `XPathResult`,
`document.write` — semuanya Tier 1 yang jujur.

## Aturan mengikat (El 2026-11-21, ditegaskan berulang)

- Audit dulu dari source code; test hanya fitur yang terimplementasi.
- Tanpa mock. Jangan ubah engine demi meloloskan test. Nol perubahan
  `.rs` di fase ini.
- **VERIFIED hanya dari test yang lolos** di run ini, tidak pernah
  dari keberadaan source/API/struktur.
- **DEFERRED bukan PASS/FAIL**, tidak menggagalkan CI, jumlahnya
  dilaporkan.
- Gagal eksternal (network/sertifikat/sandbox) dibedakan dari gagal
  engine. **DILARANG diprobe: Shopee/Tokopedia/TikTok/bank.**
- Tes kompatibilitas BARU: report-first (fase 4), bukan fase ini.
- Jangan edit skrip probe; probe modern = 36 situs × 2 driver.
- Dashboard ACS: temuan/error dicatat saat ditemukan (file
  `findings.md` di log dir), parent Testing yang update dashboard.

## Scope fase 1

1. **Audit matrix M161–M182.** Parent sudah update matrix per
   milestone sampai 202/92 — audit memverifikasi, bukan mengasumsikan:
   tiap fitur milestone M161–M182 (document.write Tier 1, form/DOM
   APIs, AX events, BiDi accessibility locator, pause arbitration,
   Headers, bodyUsed, X-HTTP-Method*, XHR upload, Request/Response,
   sibling family, worker navigator, import-map scopes, location.hash,
   ErrorEvent/DOMException, timer throws, TextEncoder/Decoder, WS
   binary, iframe Tier 1, shadow DOM Tier 1, bfcache Tier 1, frameset
   Tier 1) harus punya baris dengan status yang benar. Flip
   IMPLEMENTED→VERIFIED hanya dengan evidence log dari run ini, via
   `tests/smoke/gate-capability.py flip`; akhiri dengan `check` OK.
   Baris baru hanya untuk fitur yang benar-benar belum punya baris.
2. **Suite penuh vs baseline M182**, sequential, satu per satu:
   - Cek sha binary (debug + release) sebagai **perintah di driver**
     yang abort kalau tidak cocok — bukan komentar (pelajaran build
     18 tes). Rebuild hanya bila perlu; sha hasil rebuild harus
     direproduksi atau dijelaskan.
   - Battery semua fase `--no-fail-fast` → harap 1963/1983/1963/83.
     Tally dari jumlah `passed` pada baris `test result: ok`.
   - TND → harap 104/47; **set gagal harus sama persis** dengan daftar
     kanonis 47 (`~/workspace/m160-logs-v/tnd-expected-failures.txt`);
     perubahan jumlah/identitas = investigasi, exit 101 bukan regresi.
   - Fuzz 2000/2000; M11 hash di `veyra-style`/`veyra-layout`;
     cross-check; WPT bila termasuk driver battery (harap 1344/1692).
   - Regresi → harap 258/258 (termasuk modern-probe 36 situs dua
     driver; kegagalan eksternal dikenal: acid3 + uitestingplayground
     sertifikat cacat, youtube blokir sandbox — catat, bukan regresi).
   - Raw → harap 17/17. Gate 3 → harap 23/23.
   - Smoke 11 situs × 2 driver → harap 22/22 bila belum tercakup
     driver regresi; jangan duplikasi run.
   - Gate Wikipedia timeout **30 detik** (keputusan parent
     2026-12-02), baseline bodyChars ~146.853; lambat eksternal
     dibedakan dari bug engine, baseline tidak diubah.
   - `veyra-js --lib` + lib engine-api: catat angkanya.
3. **Driver hygiene (pelajaran M80/M149/M150):** salin SEMUA driver
   dari `~/workspace/m182-logs-v/` (battery, regressions, raw, gate3,
   jscompat bila perlu), update hardcoded `L=` di **setiap** driver ke
   `~/workspace/testcap7-logs-v` sebelum run pertama, diff terhadap
   versi m182, `mkdir -p` log dir sebelum redirect apa pun. Jangan
   sentuh driver/log evidence milestone atau re-run sebelumnya.
4. **Sequencing CPU:** sandbox 1,5 core. Cek `pgrep -x cargo/rustc/
   veyra` sebelum fase berat; jangan jalan berdampingan dengan build/
   verifikasi milestone atau run benchmark (chat Benchmark Veyra ada
   sejak 2026-12-09). Suite sequential; jangan dua cargo run penuh
   bersamaan. Tiap shell: `export PATH="$HOME/.cargo/bin:$PATH"` +
   `cd ~/workspace/veyra` dalam command yang sama untuk cargo.

## Deliverables fase 1

- Log mentah di `~/workspace/testcap7-logs-v/` (driver + log per fase).
- `docs/TEST_CAPABILITY_MATRIX.md` + `docs/TEST_CAPABILITY_STATE.json`
  ter-update (flip ber-evidence saja), `gate-capability.py check` OK.
- Hasil fase 1 di `docs/TEST_CAPABILITY_RESULTS_RERUN7.md`: audit
  matrix, tally tiap suite vs baseline, deviasi/temuan apa adanya,
  DEFERRED count. Parent Testing menulis verifikasi independennya di
  doc yang sama setelah memeriksa log mentah.
- Laporan balik builder: ringkas satu-dua baris per suite + angka;
  output panjang ke file log, bukan ke laporan.
