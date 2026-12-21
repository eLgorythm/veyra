# Probe situs asli — DRAFT desain (belum disetujui, belum ada kode)

Status: **DRAFT — disiapkan 2026-11-09 12:30 WIB, menunggu dua hal sebelum
eksekusi: (1) M42 terverifikasi mandiri (parent verification, §7 eval doc
masih kosong), (2) El menyetujui desain ini.** Bukan milestone, bukan gate —
hanya diagnostik. Tidak ada perbaikan apa pun di dalam probe.

Perintah El (2026-11-09 12:02 WIB, side chat Veyra): "Probe situs asli
(setelah M42)". Janji main agent: desain lengkap disajikan dulu sebelum
eksekusi.

## §1. Tujuan

Mengukur posisi sebenarnya Veyra di situs beneran, bukan di fixture lokal.
Semua gate M26–M42 jalan di fixture kecil localhost — browsernya kelihatan
sama seperti kemarin walau mesinnya sudah beda jauh. Probe ini menjawab satu
pertanyaan per situs: **di mana gagal pertama kali, dan API apa yang kurang?**

## §2. Bukan tujuan

- Bukan gate hijau/merah: satu situs gagal tidak menggagalkan situs lain.
- Tidak memperbaiki apa pun yang ditemukan — daftar gap-nya yang jadi bahan
  milestone sesudahnya.
- Tidak login, tidak isi form, tidak submit, tidak POST. Hanya halaman
  publik, hanya GET.
- Tidak mengukur performa (bukan benchmark) dan tidak membandingkan dengan
  Chromium.

## §3. Preflight (sudah dicek 2026-11-09 12:30 WIB)

Egress internet dari mesin ini jalan — `curl` langsung:

| Situs | Hasil |
|---|---|
| https://example.com | 200, 577 B, 1,28 dtk |
| https://news.ycombinator.com | 200, 1,09 dtk |
| https://en.wikipedia.org/wiki/Main_Page | 200, 1,87 dtk |

Jadi probe bisa jalan di sini, tidak perlu pindah ke mesin El.

## §4. Harness (pola yang sudah terbukti)

Meniru pola script Gate 1 yang ada
(`crates/veyra-devtools/tests/client/playwright-network.mjs`):

1. Spawn `veyra devtools --port 0`, baca port dari stdout
   (`listening on 127.0.0.1:(\d+)`).
2. `chromium.connectOverCDP(http://127.0.0.1:<port>)` dari
   `playwright-core` 1.65.0 — driver yang sama dengan semua Gate 1.
3. Satu halaman (page) baru per situs, supaya kegagalan satu situs tidak
   meracuni situs berikutnya. (Konteks M42 tidak dipakai di sini — isolasi
   antar-situs bukan yang diukur; halaman terpisah sudah cukup.)
4. Script membunuh server sendiri di akhir; exit 0 = probe selesai terekam
   (bukan berarti semua situs lolos).

## §5. Tiga tingkat situs

### Tier 1 — `https://example.com` (HTML statis, tanpa JS)

Harapan: jalan penuh. Satu dokumen, satu `<style>` inline kecil, tanpa
subresource eksternal, tanpa script. Kalau tier ini saja gagal, masalahnya
di jalur fetch/navigasi dasar — bukan di JS atau CSS.

### Tier 2 — `https://news.ycombinator.com` (HTML sederhana + JS minimal)

Harapan: `goto` + title + body text jalan; screenshot keluar. Situs ini
punya stylesheet eksternal, beberapa script, dan tabel panjang — cukup
untuk mengetes subresource loading dan layout halaman nyata, tapi masih
jauh dari halaman modern yang berat.

### Tier 3 — `https://en.wikipedia.org/wiki/Main_Page` (konten berat)

Harapan: kemungkinan besar gagal di tengah jalan — dan justru itu
ukurannya. Wikipedia membawa CSS besar, banyak gambar (srcset), script,
dan pola yang Veyra belum dukung. Yang dicatat adalah **langkah pertama
yang gagal**, bukan apakah halaman tampil sempurna.

## §6. Yang diukur per situs (lima hal yang sama)

1. `goto` resolve atau reject — dan kalau reject, `errorText`-nya apa.
2. Title kebaca (`page.title()`), isinya apa.
3. Body text ke-extract (`body.innerText` / `textContent`), berapa karakter,
   ada marker yang dikenali atau tidak.
4. Screenshot keluar (`page.screenshot()`), berapa byte, dan — kalau bisa —
   apakah dimensinya sesuai viewport.
5. **Kegagalan pertama**: langkah ke berapa, error persisnya, dan API yang
   kurang (mis. `localStorage is not defined`, CORS, `scrollIntoView`,
   `@import`, srcset, dsb.). Plus jejak pendukung: `pageerror`,
   `requestfailed` (dengan `errorText`), dan status response non-200.

Timeout per situs: `goto` 30 dtk, keseluruhan probe dibatasi (mis. 5 menit)
supaya satu situs yang hang tidak menggantung semuanya. Timeout dicatat
sebagai hasil ("hang di langkah X"), bukan sebagai crash probe.

## §7. Keterbatasan Veyra yang sudah diketahui (prediksi, bukan klaim)

Ini yang kemungkinan muncul sebagai kegagalan pertama — ditulis sebagai
prediksi supaya hasil probe bisa dibandingkan, bukan diasumsikan:

- Tanpa `localStorage`/`sessionStorage` — script situs yang menyentuhnya
  saat load akan throw.
- Tanpa CORS, tanpa POST fetch — subresource lintas origin bisa gagal.
- Tanpa scrolling — halaman panjang hanya ter-render viewport atas.
- Tanpa `@import`, `<base>`, srcset, SVG — stylesheet/gambar yang pakai
  itu tidak ke-load atau ke-render sebagian.
- Loading sinkron, body cap 10 MB, redirect maks 5, TLS-only.
- Tanpa `document.createRange`, global `Element`/`HTML*` belum lengkap,
  ukuran intrinsic form control belum ada.

Kalau hasil probe menyimpang dari prediksi ini (mis. gagal di tempat yang
tidak diduga, atau justru lolos di tempat yang diduga gagal), penyimpangan
itu yang paling berharga untuk dicatat.

## §8. Output probe

- Log mentah per situs di `~/workspace/probe-logs/` (stdout script +
  screenshot PNG per situs yang berhasil).
- Satu tabel ringkasan: per situs → langkah terjauh yang lolos →
  kegagalan pertama → API yang kurang.
- Daftar gap terurut (dari yang paling dulu memblokir alur standar) sebagai
  kandidat milestone sesudahnya. Tidak ada usulan milestone yang ditulis
  di dalam probe — itu diputuskan El sesudah melihat tabelnya.

## §9. Yang masih butuh keputusan El sebelum eksekusi

1. Setuju dengan tiga situs di §5, atau ada yang diganti/ditambah
   (mis. situs yang El sendiri sering buka)?
2. Tier 3 pakai Main Page Wikipedia, atau satu artikel spesifik?
3. Boleh menyimpan screenshot halaman asli di `~/workspace/probe-logs/`
   (file lokal saja, tidak diunggah ke mana-mana)?
