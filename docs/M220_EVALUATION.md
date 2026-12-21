# M220 Evaluation — Cleanup antrean Medium audit M200

## §1 Scope & baseline
Baseline M219 `5c24aa4` (+README `1d83894`,`1047eb6`): regresi 390,
jscompat 149+149+6, matrix 221/136, battery 2095/2117/2095,
TND 104/47, gate READY Critical/High 0. Scope queue dashboard
#26,#29,#30,#31,#33,#34,#41,#42,#62. Di luar scope: #61 (fitur),
parked (#63 JS tak bisa diinterupsi, #64 head-of-line).

## §2 Adjudikasi per item (audit lawan kode aktual)
- #26 A200-M1 cache key URL saja — TERBUKA, dikerjakan. `Vary`
  selecting headers kini bagian key (variant beda = miss, bukan
  body salah); `Vary: *`/`Cookie`/`Authorization` tak pernah
  disimpan; respons authorized hanya disimpan bila RFC 9111 §3.5
  (`public`/`s-maxage`/`must-revalidate`) dan hanya disajikan ke
  Authorization yang sama. Tes unit `vary_and_authorization_key_the_entry`.
- #29 A200-M6 cap keras — TERBUKA, dikerjakan. Resource/doc
  64→512 (scan ikut 512), per-resource 5→16 MiB, total/doc
  32→128 MiB, script 1→8 MiB, redirect 5→20 (Fetch standard),
  body client 10→32 MiB. Cap retained cache (image 32 MiB,
  per-context 32 MiB) tidak berubah.
- #30 A200-M7 WebSocket — TERBUKA, dikerjakan. Timeout 10 dtk
  per fase (DNS/TCP/TLS/handshake); channel bounded 256 dua arah
  (outbound overflow antre di binding + drain per tick, inbound
  backpressure ke TCP window); `Cookie` handshake dari jar
  konteks (hook `WsCookieHook`, SameSite lawan host dokumen,
  Secure hanya wss).
- #31 A200-M8 frame MIME/status — TERBUKA, dikerjakan. Dokumen
  frame kini gate MIME sama seperti navigasi top-level
  (text/html, XHTML, atau tanpa type di path HTML); HTML status
  error (404) tetap dimuat; 204/205 kosong.
- #33 A200-M11 kompresi — TERBUKA, dikerjakan. `Accept-Encoding:
  gzip, deflate` dikirim (kecuali caller menetapkan sendiri),
  `Content-Encoding` gzip/deflate didekode (flate2 rust_backend,
  sudah ada di Cargo.lock transitif; cap decompressed =
  max_body_bytes, zip-bomb guard), header content-encoding/
  length dibuang sesudah decode, coding tak dikenal = error
  jujur. Brotli tidak diiklankan.
- #34 A200-M12 Referer/Origin — SEBAGIAN sudah tertutup M201
  (Referer per policy). Sisa Origin POST same-origin dikerjakan:
  non-GET/HEAD selalu membawa Origin (Fetch §3.2 step 4),
  termasuk form POST same-origin via initiator fallback.
- #41 A200-M20 error navigasi CDP — TERBUKA, dikerjakan.
  `Page.navigate` gagal kini result `{frameId, errorText:
  net::ERR_*}` (kontrak CDP), bukan protocol error.
- #42 A200-M32 address host:port + data URL — TERBUKA,
  dikerjakan. `localhost:8080[/path]`/`127.0.0.1:port` → http,
  `host.tld:port` → https, `[::1]:port` dikenali; `data:`
  `;base64` text/html didekode (sebelumnya ditolak).
- #62 A200-LOW bundle — SEBAGIAN dikerjakan (yang murah/aman):
  cookie path-match RFC 6265 §5.1.4 (`/foo` tak match `/foobar`),
  `parse_http_date` menolak tanggal mustahil (Feb 31, token
  ekstra; Expires lampau = epoch), CLI input file cap 32 MiB,
  batas pesan WS sudah ada dari tungstenite (64 MiB default —
  adjudikasi: tertutup). Sisa jujur: CDP dom_ids ganda (menolak
  >1 id berisiko mematahkan driver yang mengirim nodeId+
  backendNodeId — tidak dipaksa), params non-objek, attach
  duplikat, setDiscoverTargets filter, origin "" execution
  context, field config inert, komentar basi — tetap tercatat
  di bundle Low, bukan blocker.

## §3 Gate diskriminan
Baru: `playwright-medium-cleanup.mjs` (CDP) +
`puppeteer-medium-cleanup-bidi.mjs` (BiDi), 10 check: gzip+AE,
Origin/Referer POST, Vary variant, redirect 8 hop, script
>1 MiB, frame MIME/404, data base64, host:port, WS cookie,
errorText (CDP) / navigate reject (BiDi).
Hasil: **10/10 dua jalur**. Negctl binary M219
(`~/workspace/m220-logs/veyra-m219`, sha `083df91a…`):
**1/10 dua jalur** (CDP lolos host:port saja; BiDi lolos
navigate-reject saja).

## §4 Verifikasi
Log `~/workspace/m220-logs/`. Binary debug sha `6dbbecc5…`,
release `4c33b881…` (build debug+release hijau; sha debug
dipulihkan byte-stable sesudah relink cargo test).
- Gate baru 10/10 dua jalur (ulang sesudah rebuild final),
  negctl M219 1/10 dua jalur.
- Battery: default 2094/2 (m12 flake + test `cap_at_64` yang
  belum ikut cap baru — keduanya hijau rerun isolasi, test
  diperbarui `cap_at_max`), realtext 2114/4 (m12 +
  microbenchmark + dns flake dikenal + cap yang sama),
  nodefault 2096/0, stub 88/0, TND 104/47 identik kanonis
  (`diff` bersih), fuzz 2000 iterasi 0 panic, M11 style +
  geometry hash utuh. Total efektif 2096/2118/2096
  (baseline +1 tes unit Vary).
- Regresi 390/392: dua modern-probe timeout 900 dtk di
  wikipedia (29/30 site selesai; body innerText wikipedia
  471 dtk di M219 — sudah dekat batas, cap resource lebih
  besar membuatnya lewat; `veyra navigate` wikipedia sendiri
  8 dtk). Rerun isolasi CDP probe timeout lagi di titik yang
  sama. Bukan kegagalan correctness; parent boleh rerun.
- Raw 17/17, Gate3 23/23, jscompat 149+149+6 (CDP flake
  context-destroyed, hijau rerun), matrix 221/136 tak berubah.
- Insiden disk quota di tengah battery: linker bus error +
  `Disk quota exceeded`; orphan `target/debug/deps` 409 binary
  >100 MB dihapus (konvensi keep-2), df 104→70 GB; binary
  negctl M219 di-strip (sha asli `083df91a…` tercatat di §3)
  dan negctl M218 di `m219-logs-v2` dihapus.

## §5 Sisa jujur
- Brotli tidak didukung (tidak diiklankan; server yang memaksa
  br mendapat error jujur).
- Vary: Cookie/Authorization = tidak disimpan (hit-rate, bukan
  correctness).
- Satu variant per URL di cache (variant lain miss + replace).
- WS: timeout per fase 10 dtk; pesan tunggal tetap cap
  tungstenite.
- #62 sisa di §2; #61 + parked di luar scope.

## §6 Gate
Menunggu verifikasi parent (§7).

## §7 Parent verdict (2026-12-21)
DONE parent-verified. Build sha identik builder (debug 6dbbecc5, release 4c33b881).
Gate 10/10 dua jalur, negctl M219 1/10 dua jalur. Battery parent default
2096/0, realtext 2117/1, nodefault 2095/1 (flake DNS sama), stub 88/0,
TND 104/47 identik, fuzz 2000, M11 utuh. Regresi jujur 390/392: dua
modern-probe timeout Wikipedia sama seperti builder; tally resume
pass=392 adalah false green (kriteria skip ok:true di mana pun) dan
TIDAK dipakai. Raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136.
VM restart 11:16 WIB membunuh driver; resume per fase, fase hijau tak diulang.
