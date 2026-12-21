# M45 — Parallel image decoding (DRAFT)

Status: **DRAFT — audit selesai 2026-11-09, plan menunggu
M44 selesai.** El mengotorisasi Itzli memilih langkah
performa (2026-11-09 13:38 WIB): urutan M44 → M45 →
M46. **§0 wajib sebelum build:** builder me-re-audit
file yang disentuh M44 (`load_subresources`,
`load_images`, `veyra-net` client) terhadap kode
pasca-M44 dan memperbarui plan ini bila struktur berubah.
Jangan membangun dari nomor baris di bawah tanpa
re-verifikasi.

## §1. Goal

Decode gambar keluar dari thread engine ke worker pool,
supaya halaman dengan banyak gambar tidak membayar decode
satu per satu secara sekuensial. Decode adalah CPU-bound
dan independen per gambar — paralelisasi yang paling
bersih di engine ini.

## §2. Audit (diverifikasi parent dari source)

- `decode_image(bytes, content_type) -> Result<DecodedImage, DecodeError>`
  (resource/src/image.rs:74): fungsi MURNI — bytes masuk,
  piksel keluar. Memakai `image::{ImageFormat, ImageReader}`.
  Tidak menyentuh DOM, style, atau layout.
- Jalur pemakaian: `load_images` (engine-api lib.rs:2410)
  loop sekuensial per request gambar: `fetch_resource_logged`
  lalu `cache_loaded_image` (decode di dalamnya) — fetch +
  decode satu per satu. `ImageCache` (resource/src/cache.rs:24)
  menyimpan `Rc<DecodedImage>`; `apply_image_sizes`
  (lib.rs:2465) memberi ukuran intrinsik ke layout dan
  piksel ke paint.
- Fetch sudah paralel sesudah M44 (Phase C batch 2);
  decode adalah fase sekuensial yang tersisa di jalur
  gambar.

## §3. Desain

### Phase A — ukur dulu
Ukur waktu decode total pada fixture dengan gambar
berukuran realistis (mis. 49 gambar Wikipedia, atau
fixture lokal dengan N gambar PNG/JPEG/WebP berukuran
nyata). Catat ms per gambar + total ke eval §2 SEBELUM
membangun fix. Bila decode total < ~100 ms pada fixture,
laporkan sebagai temuan (win kecil) — milestone tetap
berharga sebagai fondasi, tapi jangan klaim besar.

### Phase B — decode paralel
- Sesudah fetch batch gambar selesai (M44), decode semua
  body gambar secara paralel dengan `std::thread::scope`
  (atau pool kecil) — satu task per gambar, hasil
  dikumpulkan dalam document order ke `ImageCache`.
- Decode TIDAK memegang borrow engine (fungsi murni) —
  insert ke cache dilakukan di thread engine sesudah join,
  jadi `Rc<DecodedImage>` tetap aman. Verifikasi
  `DecodedImage: Send` sebagai prasyarat.
- Thread: `min(jumlah_gambar, available_parallelism)`.
  Fallback: bila spawn gagal / 0–1 gambar, decode
  sekuensial seperti hari ini — load TIDAK BOLEH gagal
  karena pool gagal.
- Error per gambar tetap dicatat seperti hari ini
  (record_error), bukan gagal total.

### Di luar scope
Fetch (M44), perubahan raster/paint, GPU, preload
scanning (M46), perubahan format decode.

## §4. Gates
- **Gate 0 (pengukuran):** eval §2 berisi waktu decode
  sebelum/sesudah pada fixture (median 3 run).
- **Gate 1 (kebenaran):** piksel hasil decode IDENTIK
  sebelum/sesudah (hash bytes `DecodedImage` sama) —
  decode deterministik, paralelisme tidak boleh mengubah
  satu piksel pun. Buktikan via test baru + baterai.
- **Gate 2 (baterai + regresi):** default ≥ pasca-M44,
  real-text, no-default, paint, bidi, devtools, stub,
  hash M11, fuzz 2000/2000; semua Gate 1 + Gate 2 hijau.
- **Test baru:** unit decode paralel (N gambar, urutan
  hasil = document order, error per gambar terisolasi),
  integrasi load gambar paralel.

## §5. Risiko
- `DecodedImage` tidak `Send` → milestone tidak bisa
  dalam bentuk ini; laporkan sebagai temuan, jangan
  memaksa dengan `unsafe`.
- M44 mengubah `load_images` — lihat §0.
