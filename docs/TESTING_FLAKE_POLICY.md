# Kebijakan flake timing battery (re-run 8 T8-11 + H8-06)

Kelas flake probe-noise yang dikenal — tiga kejadian, semua
rerun tunggal hijau, bukan regresi:

| Tes | Kejadian | Bukti |
|---|---|---|
| `segmentation_subcounters_partition` | fase 1 re-run 8 (realtext 1982+1) | rerun tunggal ok, `testcap8-logs-v/realtext-flake-rerun.log` |
| `timings_recorded_for_simple_page` | M184 (realtext 1982+1) | FRAMELOCATOR_EVALUATION §7 |
| `m12_probe_layouts` | M188 | SMALL_BATCH_EVALUATION / wrap-up M188 |
| `m12_probe_layouts_stay_out_of_phases` (nama drift dari `m12_probe_layouts`) | re-run 9 fase 1 (realtext 1983+1) | rerun tunggal ok, `testcap9-logs-v/flake-rerun-m12.log`; script sempat mengelas REAL karena nama tak persis |

## Kebijakan

1. Tally battery melaporkan flake terkonfirmasi **terpisah**
   dari gagal nyata: bentuk `1982+1flake`, bukan `1983` dan
   bukan diam-diam hijau.
2. Gagal di luar kelas dikenal = gagal nyata. Tidak ada rerun
   yang menutupi gagal nyata; rerun hanya untuk kelas ini.
3. Rerun tunggal, sequential, hanya tes yang gagal — bukan
   suite penuh, bukan retry berulang sampai hijau. Rerun masih
   merah = gagal nyata, investigasi.
4. Driver: `tests/smoke/battery-flake-rerun.sh <log> <cmd...>`
   memindai log battery, memisahkan kelas flake dari gagal
   nyata, rerun sekali, exit 0 hanya bila bersih atau
   FLAKE-CONFIRMED.
5. Tes timing baru yang flake masuk daftar ini hanya dengan
   bukti rerun hijau + catatan kejadian, bukan dugaan.
