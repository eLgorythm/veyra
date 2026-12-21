# M46 — Preload scanning (DONE)

Status: **DONE — diverifikasi mandiri oleh parent 2026-11-09
~19:15 WIB; Gate 1 (overlap fixture + goto Wikipedia A/B),
Gate 2 (set identik + edge case), Gate 3 (baterai + regresi +
fuzz) semua hijau di tangan parent. Lihat
`docs/PRELOAD_EVALUATION.md` §7.** El mengotorisasi Itzli memilih langkah
performa (2026-11-09 13:38 WIB): urutan M44 → M45 →
M46; El 16:48 WIB: M46 dulu, program memori sesudahnya.

## §1. Goal

Fetch subresource MULAI SELAMA parse, bukan sesudahnya —
overlap fetch dengan parse (Chrome menyebutnya preload
scanner). Win-nya dibatasi waktu parse: pada dokumen
besar, parse memakan waktu yang hari ini sepenuhnya
serial sebelum fetch pertama dimulai.

## §2. Audit (diverifikasi parent dari source, pasca-M45 — §0)

- `navigate_network` (engine-api lib.rs:2255; varian kedua
  lib.rs:2348 — pasangan cfg network/non-network) → `load_html`
  (parse, lib.rs:2360) → `load_subresources` (lib.rs:2453;
  varian kedua lib.rs:2545) → `collect_resources` (resource
  loader.rs:647) dari DOM YANG SUDAH TER-PARSE → fetch.
  Koleksi resource hanya melihat DOM hasil parse.
  (`navigate_with_loader` lib.rs:2085; `fetch_many_logged`
  lib.rs:2400.)
- Scanner ringan (bukan parse penuh) belum ada. Aturan
  koleksi yang harus ditiru scanner: URL absolut relatif
  terhadap URL dokumen, same-origin, `javascript:` tidak
  pernah di-fetch, caps (64/doc, 5 MiB/resource,
  32 MiB total).
- **Batas win (M44 Phase A, terukur): parse Wikipedia 0,06 dtk
  release / 0,30 dtk debug.** Overlap maksimal di Wikipedia
  adalah ~60 ms release — < 1% dari goto ~6,9 dtk. M46
  adalah win KECIL di Wikipedia berdasarkan konstruksi;
  nilainya ada di dokumen sangat besar / parse lambat.
  Phase A tetap mengukur ulang angka ini sebelum membangun.

## §3. Desain

### Phase A — ukur dulu
Ukur waktu parse dokumen berukuran Wikipedia (1,1 MB)
— berapa latensi yang bisa disembunyikan dengan overlap.
Catat ke eval §2 SEBELUM membangun fix. Bila parse <
~200 ms, laporkan sebagai temuan (win kecil, tapi
scanner tetap berguna di dokumen sangat besar / parse
lambat).

### Phase B — scanner ringan
- Scanner HANYA membaca raw HTML bytes (tanpa parser
  penuh): cari `<link rel=stylesheet href>`,
  `<script src>`, `<img src>` — konservatif. Resolusi
  URL + aturan same-origin SAMA dengan
  `collect_resources`. False negative = tidak ada speedup
  (aman); false positive = fetch terbuang — scanner
  harus konservatif sampai false positive ~0 pada
  fixture.
- Hasil scan masuk ke net cache melalui `fetch_many`
  (M44). `load_subresources` yang asli tetap berjalan
  sesudah parse dan mengenai cache (`from_cache: true`).
  Tidak ada eksekusi apa pun dari scanner.

### Phase C — overlap (TERJAWAB parent §0, dengan bukti — builder
memilih bentuk implementasi, bukan lagi (a) vs (b))

- **(a) TERBUKTI BISA — probe parent 2026-11-09** (test
  sementara `crates/veyra-net/tests/m46_probe_thread_move.rs`,
  DIHAPUS sesudah mengukur; log mentah
  `~/workspace/m45-logs/m46-probe-thread.txt`): `HyperClient`
  DIBUKTIKAN `Send` (assert kompilasi — trait `HttpClient:
  Send`, client.rs:223), dipindah ke `std::thread::spawn`,
  `fetch_many(&mut self)` jalan di sana, `https://example.com`
  → 200 "Example Domain" dalam 0,74 dtk. Runtime
  current-thread tokio ikut pindah dan `block_on` bekerja
  dari thread lain. Dua bentuk implementasi:
  - (a1) Pindah client engine sementara: engine memegang
    `http_client: Rc<RefCell<Box<dyn HttpClient>>>`
    (lib.rs:245) — `Rc` tidak `Send`, TAPI nilai `Box<dyn
    HttpClient>`-nya `Send`; bentuk ini butuh
    `mem::replace` dengan client stub selama parse, lalu
    kembalikan sesudah join. Invasif di seam engine.
  - (a2) Client KEDUA berbagi state (DIREKOMENDASIKAN
    parent): `ClientState` (client.rs:493) diubah jadi
    `Arc<ClientState>` + konstruktor fork — transport
    sudah `Arc<dyn Transport>`, cookies/cache sudah di
    belakang `std::sync::Mutex` (M44, tidak pernah dipegang
    melewati `.await`). Client fetch-thread punya Runtime +
    pool koneksi sendiri (handshake TLS ekstra di load
    pertama — kecil). Tanpa operasi pada field engine.
  Builder memilih (a1) atau (a2) DENGAN ALASANNYA di eval
  §9; (a) sebagai kelas sudah terbukti, jangan buang waktu
  membuktikan ulang mekanismenya.
- **(b) TIDAK BISA tanpa redesign besar — terbukti dari
  source:** tidak ada API parse inkremental/chunked.
  Satu-satunya entry `parse_document(input: &str)`
  (tree_builder.rs:2521) — whole-string, satu tembakan;
  satu-satunya hit "stream" di veyra-html adalah komentar
  dok ("turns a character stream into `Token`s"). Membangun
  parser inkremental (batas chunk melintasi raw-text,
  adoption agency, foster parenting) adalah redesign
  parser — DI LUAR scope M46. (b) DITOLAK dengan bukti.
- (c) Scan + fetch SEBELUM parse (tanpa overlap) — TIDAK
  menghemat apa pun dibanding M44; bukan solusi, hanya
  dicatat sebagai yang ditolak.

### Di luar scope
Perubahan parser penuh, perubahan aturan koleksi,
eksekusi script hasil scan, GPU, decode (M45).

## §4. Gates
- **Gate 0 (pengukuran):** eval §2 berisi waktu parse +
  perkiraan win overlap.
- **Gate 1 (overlap terbukti):** fixture dokumen besar
  dengan subresource lambat — buktikan fetch subresource
  DIMULAI sebelum parse selesai (timestamp
  `requestWillBeSent` < timestamp selesai parse).
  Plus goto Wikipedia: catat ms sesudah M46 (median
  3 run), bandingkan dengan pasca-M44.
- **Gate 2 (kebenaran):** hasil load IDENTIK dengan
  tanpa scanner (set resource yang di-load sama;
  tidak ada fetch ekstra yang lolos ke dokumen).
  Buktikan via test: scan pada fixture HTML dengan
  kasus tepi (komentar, tag di dalam string, URL
  relatif, `javascript:`).
- **Gate 3 (baterai + regresi):** seperti M44/M45.

## §5. Risiko
- Pertanyaan (a) vs (b) adalah inti milestone ini —
  bila jawabannya "tidak bisa tanpa redesign besar",
  milestone BERHENTI di temuan (jangan memaksa).
- Scanner yang salah bisa men-fetch URL yang tidak
  seharusnya — konservatif adalah syarat, bukan opsi.
