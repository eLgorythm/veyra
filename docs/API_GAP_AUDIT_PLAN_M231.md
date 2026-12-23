# Audit Gap Testing — Probe Permukaan API Umum (vs M231)

El minta 2026-12-23 (via parent Veyra): audit gap testing di
side chat Testing Veyra. Baseline **M231 `926ba03`**, tree
bersih, binary `target/debug/veyra` ada. Hasil = bahan pilihan
milestone berikutnya untuk El.

## Tugas

Tulis skrip probe (pola gate repo: Playwright-core CDP dan/atau
Puppeteer-core BiDi, atau evaluate langsung) yang mengecek
**ratusan permukaan API umum** yang disentuh skrip standar:

- Global `window` (konstruktor, fungsi, properti)
- Properti/metode `Element`/`HTMLElement`/`Document`/`Node`
- Event (konstruktor + properti instance)
- CSSOM (`CSSStyleDeclaration`, computed style, stylesheet)
- Sisanya yang umum: navigator, location/history, storage,
  timer, fetch/XHR permukaan, form/input, canvas permukaan,
  selection/range, observer, worker permukaan, dsb.

Klasifikasi tiap permukaan **terukur dari probe**, bukan dari
source:

1. **Absen total** — `undefined`/TypeError risk (kelas
   `input.dataset` kemarin).
2. **Ada tapi salah perilaku** — nilai/tipe/semantik menyimpang
   dari spek (probe perilaku kecil, bukan cuma `typeof`).
3. **Benar** — kontrol, supaya daftar gap bisa dipercaya.

Urutkan kandidat **tier-1 murah dulu** (absen tapi implementasi
kecil + sering disentuh skrip standar di atas).

## Aturan mengikat (capability-aware El)

Audit dulu; test hanya yang ada; tanpa mock; **jangan ubah kode
engine**; **jangan commit**; DEFERRED bukan PASS/FAIL; VERIFIED
hanya dari probe yang jalan. Nol `.rs`. Dashboard ACS
live-update (temuan masuk saat ditemukan). Sequencing CPU,
tepat satu driver; jangan probe Shopee/Tokopedia/TikTok/bank
(probe lokal saja, tanpa situs eksternal).

## Deliverables

- Skrip probe + log mentah `~/workspace/apigap-audit-logs-v/`
  (+ `findings.md`).
- Laporan `docs/API_GAP_AUDIT_M231.md`: tabel gap terukur
  (absen / salah perilaku / benar-kontrol), kandidat tier-1
  murah terurut dengan alasan, angka total permukaan dicek.
- Laporan balik ringkas ke parent Testing; parent verifikasi
  independen dari log mentah lalu lapor El + parent Veyra.
