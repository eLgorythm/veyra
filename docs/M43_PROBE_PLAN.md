# M43 — Probe Playwright di situs asli (diagnostik)

Status: **DONE — SELESAI & terverifikasi mandiri 2026-11-09.**
Probe diagnostik ini MENGUKUR, tidak memperbaiki apa pun.

## §1. Goal

Jawab dengan angka, bukan perasaan: sejauh mana Veyra
sampai di situs beneran? Tiap situs dicoba lewat driver
Playwright asli; yang dicatat adalah **di mana pertama
kali gagal dan API apa yang kurang**. Hasilnya adalah
daftar gap berurutan untuk milestone sesudahnya — bukan
satu lagi gate fixture lokal.

## §2. Situs (tiga tingkat)

1. `https://example.com` — HTML statis, tanpa JS sama
   sekali. Baseline: harusnya jalan penuh (goto, title,
   body text, screenshot).
2. `https://news.ycombinator.com` — HTML sederhana +
   JS minimal, tanpa framework. Uji pertama yang
   benar-benar menyentuh JS halaman.
3. `https://en.wikipedia.org/wiki/Internet` — satu
   halaman konten, HTML berat + JS secukupnya. Uji
   layout/paint di dokumen besar.

Satu run per situs, timeout 10 detik per langkah.
Situs yang memblokir bot / melempar CAPTCHA dicatat
sebagai "tidak bisa diprobe" — bukan sebagai kegagalan
Veyra, dan diganti situs sekelasnya bila perlu.

## §3. Script

BARU `playwright-probe.mjs` (di
`crates/veyra-devtools/tests/client/`, ESM, pola sama
dengan gate M42: spawn `veyra devtools --port 0`,
`connectOverCDP`, satu server untuk ketiga situs,
berurutan). Per situs, ukur dan cetak JSON:

- `goto` resolve? (domcontentloaded; networkidle
  dicoba dengan timeout — bila hang, catat sebagai
  gap load-state, bukan gagal total)
- `title` kebaca?
- `body.innerText`: panjang + 200 karakter pertama
- `page.screenshot()`: jumlah byte
- `typeof localStorage`: ekspektasi `ReferenceError`
  (Veyra belum punya — catat, jangan perbaiki)
- **first failure**: langkah pertama yang melempar,
  pesan error persis, dan API yang hilang menurut
  audit driver

Tidak ada perbaikan engine di dalam probe. Tidak ada
perubahan pada gate lama.

## §4. Dokumen

BARU `docs/REAL_SITE_PROBE.md`: per situs (hasil +
first failure + API yang hilang), lalu daftar gap
berurutan (yang paling sering memblokir duluan di
atas). `ROADMAP.md` dicatat sebagai probe, bukan
sebagai gate hijau.

## §5. Kriteria DONE

- Ketiga situs dicoba; tiap situs punya first failure
  yang tercatat (atau "jalan penuh" untuk example.com).
- `docs/REAL_SITE_PROBE.md` selesai dengan daftar gap
  berurutan.
- Nol perubahan source engine.
- Tidak ada server nyasar.

## §6. Di luar scope

- Perbaikan apa pun (itu milestone M44+).
- Halaman di balik login / paywall.
- Framework JS berat (React/Vue/dll) — itu tingkat
  probe berikutnya, setelah gap dasar ditutup.
- `fullPage` screenshot (butuh scrolling — belum ada).

## §7. Risiko

- Situs bisa menolak koneksi otomatis (bot wall) —
  catat, ganti situs, jangan lawan.
- Sertifikat TLS asli harus terverifikasi rustls +
  webpki-roots; bila gagal, itu temuan (bukan alasan
  mematikan verifikasi).
- `networkidle` bisa hang di halaman dengan polling —
  timeout + catat.
