# Re-run 8 Fase 2 — Automation Audit BiDi vs CDP vs Baseline M189: Hasil Builder

Builder fase 2, 2026-12-12. Plan:
`docs/AUTOMATION_COMPAT_AUDIT_PLAN_RERUN6.md`. Log mentah:
`~/workspace/autocompat7-logs-v/`. Binary M189 terverifikasi sha
sebagai perintah abort di driver (debug `860cd726…`, release
`af526700…`, `sha-check.log`). Nol perubahan `.rs`/engine.
DEFERRED **0**. Driver disalin dari re-run 7
(`run-autocompat6.sh` → `run-autocompat7.sh`); diff hanya `L=`,
sha M189, dan nama skrip kustom `autocompat7-*`.

## §1 Recount protokol dari source

Metode sama seperti re-run 7, script `recount-protocols.py` di log
dir (bisa dijalankan ulang parent):

- **CDP 93 metode / 16 domain**: 114 distinct string
  `Domain.Method` di `crates/veyra-devtools/src/server.rs` − 21
  event eksplisit (daftar event + baris kemunculan pertama dicetak
  di `recount.log`). Delta +1 dari re-run 7 (92) persis
  `DOM.getFrameOwner` (M184, `server.rs:4119`); DOM sekarang 10,
  Page tetap 17. Cross-check region dispatch: lines 1554–6333,
  distinct 105, events_present 12, methods 93,
  `same_method_set=True`. Catatan proses: region hardcoded salinan
  lama (1554–6288) basi setelah file tumbuh dan sempat memberi
  `same_method_set=False`; script diperbaiki menurunkan region
  dari anchor source, recount diulang exit 0 — lihat `findings.md`.
- **BiDi 39 arms**: dispatch match `crates/veyra-bidi/src/dispatch.rs`
  lines 89–230, 39 pattern distinct (session 5, browser 4,
  browsingContext 9, network 9, script 7, input 2, storage 3).
  Delta nol dari re-run 7 — M183–M189 tidak menambah arm BiDi.

## §2 Audit suite vs baseline re-run 7

Semua exit sesuai harapan (`exits.tsv`; stale-keepalive exit 1
diharapkan). Tally dari `.err` PASS/FAIL + JSON `.log`:

| Check | Hasil | Baseline |
|---|---|---|
| Jalur BiDi | **22/22** `{"ok":true,"passed":22}` | 22/22 |
| Jalur CDP | **22/22** `{"ok":true,"passed":22}` | 22/22 |
| Combined M122 | **13/13** | 13/13 |
| Worker BiDi / CDP | **6/6 / 4/4** | 6/6 / 4/4 |
| Both-live | **4/4** | 4/4 |
| Attach M148 | **9/9** | 9/9 |
| AX tree gate | **44/44** | 44/44 |
| userContext | **12/12** | 12/12 |
| ariaSnapshot cross-check | **9/9** | 9/9 |
| Evaluate-origins | **10/10** | 10/10 |
| Unknown-method | `-32601` Method not found | sama |
| Stale-keepalive | exit 1, 5/7, dua `goto unexpectedly succeeded` (F2 closed) | sama |
| `page.content()` | PASS kedua jalur | PASS |
| Exception asymmetry | BiDi tanpa pesan vs CDP `exception.description` — limitasi terdokumentasi | sama |
| Smoke/probe 36 situs | **CDP 33/36, BiDi 34/36** firstFailure null | 33/36, 34/36 |

Kegagalan smoke murni eksternal dikenal: acid3 (sertifikat CA
sebagai end-entity) + uitestingplayground (sertifikat hostname
lain) kedua driver — penolakan TLS benar; html5test CDP saja
(screenshot timeout 30 dtk menunggu font). YouTube lolos kedua
driver. Tabel per situs di `smoke-table.md`.

## §3 Permukaan automation baru M183–M189

Diaudit dari log regresi fase 1 (`~/workspace/testcap8-logs-v/`),
tanpa duplikasi gate:

- **M183 encode_fragment**: gate 6/6 kedua driver
  (`reg-playwright-encode-fragment`, `reg-bidi-puppeteer-encode-fragment-bidi`).
  Perilaku hash/URL yang terlihat driver kini sesuai spek
  (over-encode M174 A1 tertutup).
- **M184 frameLocator**: CDP 6/6, BiDi 4/4
  (`reg-playwright-framelocator`, `reg-bidi-puppeteer-framelocator-bidi`)
  — click/fill Playwright + frame.click/type Puppeteer mendarat di
  child frame; inilah yang menambah `DOM.getFrameOwner` (CDP
  92→93). Deviasi tercatat apa adanya: CSS eksternal child tidak
  diterapkan, touch/wheel tidak frame-routed, paint child tidak
  dikomposit.
- **M185 worker-throw**: error surface 8/8 kedua driver; throw di
  worker tidak lagi menghancurkan context induk (issue 111
  tertutup). Deviasi tersisa dari audit M175: `toString`/
  `Symbol.toStringTag` (109) dan reportError filename (110) belum.
- **M186 cloneNode/append/prepend**: 10/10 kedua driver.
- **M187 event deviations**: 14/14 kedua driver (eventPhase,
  stopImmediate/stopPropagation, passive preventDefault no-op,
  composedPath, isTrusted/timeStamp). Deviasi tersisa: origin
  `timeStamp` dari event pertama, passive IndexedDB belum
  ditegakkan, konstanta fase subclass absen.
- **M188 isSecureContext + document.timeline**: small-batch 10/10
  kedua driver.
- **M189 Range mutation**: 12/12 kedua driver (lima metode mutasi
  Range + `Selection.setBaseAndExtent`).

Semua permukaan baru berperilaku sama di kedua jalur driver;
tidak ada asimetri BiDi-vs-CDP baru yang ditemukan fase ini.

## §4 Verdict

- **BiDi: GREEN** — 22/22, semua gate persis baseline, 39 arms.
- **CDP: GREEN** — 22/22, semua gate persis baseline, 93 metode/
  16 domain (delta +1 `DOM.getFrameOwner` terjelaskan M184).
- Nol temuan engine baru, DEFERRED 0. Satu-satunya koreksi adalah
  proses recount (region hardcoded basi), dicatat di `findings.md`.

## §5 Deliverables

- Log mentah + driver + recount script: `~/workspace/autocompat7-logs-v/`
  (termasuk `exits.tsv`, `findings.md`, `smoke-table.md`).
- Doc ini: `docs/AUTOMATION_COMPAT_AUDIT_RESULTS_RERUN6.md`.
- Verifikasi independen parent Testing menyusul di doc yang sama.

## Verifikasi independen parent Testing (2026-12-12 ~05:1x WIB)

Log mentah `~/workspace/autocompat7-logs-v/` (45 file): kedua jalur
22 PASS / 0 FAIL; combined 13, ax 44, userContext 12, both-live 4,
attach 9 — semua 0 FAIL; `exits.tsv` bersih kecuali
stale-keepalive exit 1 yang diharapkan. Recount dijalankan ulang
parent: **CDP 93 metode/16 domain**, cross-check region dispatch
`same_method_set=True`, **BiDi 39 arms**. Smoke tepat 5 baris FAIL
eksternal dikenal (acid3 + uitestingplayground dua driver,
html5test CDP). Git hanya doc matrix.

**Verdict parent: fase 2 VERIFIED — GREEN 22/22 dua jalur, recount
93/16 + 39 arms, permukaan M183–M189 terkonfirmasi tanpa asimetri
baru, nol temuan engine, DEFERRED 0.**
