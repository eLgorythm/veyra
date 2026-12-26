# M249 Plan — Emulation BiDi 1a (fondasi store + override yang Puppeteer kirim)

Status: DIGAS El 2026-12-26 20:21 WIB memakai draf plan ini.
Baseline M248 lokal c8bd064, publik 5099b25, battery 2166/0,
regresi 442/444 as-run, known-fast parent 25,6ms, audit
905/280/18. Negctl binary M248 f6046aa7.
Bahan: riset Guin 2026-12-26 yang sudah diverifikasi independen
(`~/workspace/research_notes/verifikasi-bidi-emulation-guin-2026-12-26.md`)
— substansi akurat, hitungan "10/14 nyata" usulnya dikoreksi jadi label
parsial terang-terangan di bawah. Audit M247 menaruh emulation antrean #0
(gap protokol terbesar), walau teks antreannya masih bilang risetnya
"menunggu verifikasi" — itu sudah basi, verifikasinya tuntas hari yang sama.

## Keadaan nyata sekarang (kode, dicek ulang malam ini)

- Emulation BiDi tepat **1/14, dan itu stub**: satu-satunya arm
  `emulation.setScreenOrientationOverride => Ok({})` di
  `crates/veyra-bidi/src/dispatch.rs:194` — tanpa validasi, state, atau
  error context. 13 command lain `unknown method`. Dispatch keseluruhan
  48/69 command + 24/24 event sejak M245; emulation satu-satunya modul
  yang praktis kosong.
- Mesin separuhnya sudah ada dari jalur CDP, per-tab: timezone override
  (dibaca `Date` via TZif sendiri, M147), touch `maxTouchPoints`,
  offline per-tab (M218). Yang belum ada: presedensi tiga lapis
  global/userContext/context itu sendiri, state orientation, override UA
  (sekarang satu konstanta dibaca navigator window, worker, dan net
  client), state locale (`navigator.language` dari env tiap getter,
  Accept-Language tidak pernah dikirim).
- Dua titik bocor antar-tab yang sudah ada hari ini dan bersinggungan:
  viewport resize global engine (`browsingContext.setViewport` mengabaikan
  target) dan state color-scheme/reduced-motion global. Draf ini tidak
  menjanjikan memperbaikinya semua — lihat klausul berhenti di bawah.

## Scope 1a yang diusulkan

1. **Fondasi store emulation**: satu store global/userContext/context
   dengan presedensi contexts > userContexts > global, null = reset scope
   itu lalu fallback, cleanup saat sesi BiDi berakhir. Validasi scoping
   persis spek: 9 command boleh global, 5 wajib scope (locale, timezone,
   screenSettings, screenOrientation, scripting) tanpa scope =
   `invalid argument`; error `no such frame` / `no such user context`
   apa adanya. Store ini yang dipakai ulang 1b nanti, jadi bentuknya
   keputusan desain milestone ini, bukan tempelan per command.
2. **Timezone** (`setTimezoneOverride`): sambungkan ke mesin per-tab yang
   ada. Label jujur: **parsial** — menggerakkan `Date` saja, `Intl` absen
   total di Boa 0.22 jadi tidak ikut; bentuk offset `+07:00` belum bisa
   (hanya nama IANA), ditolak eksplisit atau dicatat deviasi, bukan
   diterima diam-diam.
3. **Locale** (`setLocaleOverride`): state per scope menggantikan bacaan
   env, `navigator.language(s)` mengikutinya, dan header
   `Accept-Language` dibangun baru di net stack (sekarang tidak pernah
   dikirim — WPT locale mengujinya). Label jujur: **parsial** tanpa Intl.
4. **User agent** (`setUserAgentOverride`): override menyentuh tiga titik
   baca konstanta sekarang — navigator window, navigator worker, header
   UA per-request di net client. Titik net client yang belum tahu tab
   peminta di semua jalur adalah risiko terbesar scope ini; jalur yang
   tidak bisa membawa identitas tab dicatat apa adanya di eval, bukan
   diklaim beres.
5. **Touch** (`setTouchOverride`): pemetaan langsung ke mesin CDP per-tab
   yang ada (`maxTouchPoints` ≥ 1, null reset). Nyata-penuh.
6. **Orientation** (`setScreenOrientationOverride`): ganti stub vacuous
   M215 dengan state sungguhan — `screen.orientation.type` mengikuti
   override (4 type spek, tanpa angle), event change ditembak, reset
   null kembali ke turunan aspek viewport. Ini menutup sisa jujur M215
   yang sudah dua minggu tercatat. Nyata-penuh.
7. **Screen settings** (`setScreenSettingsOverride`): di atas model
   screen=viewport yang ada, total=available, tanpa resize event sesuai
   spek. Nyata dalam model itu; dicatat sebagai model, bukan layar fisik.
8. **Unsupported eksplisit, bukan unknown**: `setScrollbarTypeOverride`,
   `setTextLayoutModeOverride`, `setForcedColorsModeThemeOverride`
   (dasar spek `unsupported operation`) dan `setViewportMetaOverride`
   (pilihan implementasi yang sama, dicatat deviasi sadar). Empat arm ini
   murah dan jujur: command dikenal, kemampuan dinyatakan tidak ada —
   scrollbar memang tidak punya model layout/paint, meta viewport
   diabaikan parser, forced-colors tidak dievaluasi media engine.

Hasil jujur 1a: dispatch emulation 10/14 dikenal — 4 nyata-penuh
(touch, orientation, screenSettings, UA), 2 parsial berlabel
(timezone Date-only, locale tanpa Intl), 4 unsupported eksplisit.
Bukan "10/14 nyata"; angka bulat itu yang dikoreksi verifikasi.

## Di luar scope eksplisit (1b, milestone sendiri)

`setGeolocationOverride` (API geolocation absen total — itu membangun API
baru, bukan override), `setMediaFeaturesOverride` (jujur hanya 2/29 fitur
+ memindah state global ke per-tab; Puppeteer tidak mengirimnya via BiDi,
urgensi rendah), `setNetworkConditions` (offline per-tab ada, ekornya
memutus WebSocket terbuka — pekerjaan baru), `setScriptingEnabled`
(flag global harus turun per-tab). Juga di luar: memperbaiki viewport
global dan color-scheme global di luar yang disentuh store ini — kalau
fondasi store ternyata menuntut keduanya dipindah per-tab sekalian,
builder berhenti dan lapor untuk keputusan El, bukan membengkakkan scope
diam-diam.

## Gate dan bukti yang dituntut

- Gate 8 cek BiDi dua jalur pola biasa, negctl binary M248 mayoritas
  gagal: presedensi tiga lapis + reset null, scoping wajib-scope
  ditolak tanpa scope, timezone menggerakkan `Date` di tab sasaran dan
  TIDAK di tab lain (isolasi antar-tab/userContext — ini menyentuh
  angle skripsi 7, buktinya harus eksplisit), locale ke
  `navigator.language` + header `Accept-Language` teramati di server
  lokal, UA ke navigator + header request, touch/orientation/
  screenSettings terbaca halaman, empat unsupported mengembalikan
  `unsupported operation` bukan sukses kosong.
- Klien nyata: Puppeteer `protocol: 'webDriverBiDi'`
  emulateTimezone/emulateLocale/setUserAgent/setViewport
  (orientation selalu terkirim, touch kondisional) hijau — itu permukaan
  yang benar-benar dikirim skrip standar, bukan cuma spek.
- known-fast tetap di bawah pin 50ms yang tidak digeser (milestone ini
  tidak menambah interface realm; state saja). Battery/regresi/raw/
  Gate3/jscompat pola biasa, driver disalin dan semua `L=` diperbarui
  dulu, suite sekuensial, resume per fase.
- Eval mencatat label parsial apa adanya dan deviasi viewportMeta;
  README/COMPATIBILITY hanya klaim terukur (48/69 → 58/69 command
  dikenal, dengan rincian nyata/parsial/unsupported, bukan angka telanjang).

## Kenapa ini seam sesudah M248, dan alternatifnya

M248 menutup antrean #1 audit (perbaiki yang ada). Sesudahnya antrean
#0 emulation adalah gap protokol terbesar dan satu-satunya modul BiDi
yang kosong, risetnya sudah terverifikasi, dan 1a persis permukaan yang
Puppeteer-BiDi benar-benar kirim dengan mesin CDP yang sebagian sudah
per-tab — relatif murah untuk dampaknya. Alternatif sahnya
customElements (antrean #2, permukaan page API absen-total terbesar,
sedang–besar di atas registry M242) kalau El mau jalur web-modern dulu;
draf ini tinggal parkir dan tidak basi karena baseline-nya tercatat.
Tidak ada kode diubah, tidak ada milestone dimulai dari draf ini.
