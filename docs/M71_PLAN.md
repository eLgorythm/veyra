# M71 — Probe web modern (diagnostik) + pemetaan Lightpanda

Status: **PLAN — parent-written 2026-11-11 ~23:05 WIB, setelah audit repo + riset pembanding.**
Probe diagnostik ini MENGUKUR, tidak memperbaiki apa pun. Nol perubahan source engine.

El: "Gas probe dulu" (23:00 WIB, widget `widget-0feb7959`) + "lightpanda kan pake zig ya dan dia sudah
support modern web, nanti kamu bisa lihat dari sana dan implementasikan ke rust".

## §0. Koreksi audit (parent, dibaca sebelum build)

1. **"Lightpanda support modern web" itu benar, tapi bukan karena Zig — dan bukan rendering.
   Tiga lapis yang menentukan, jangan dicampur:** (1) **mesin JS** — V8 ngejalanin JS modern dengan
   benar dan cepat (JIT, sintaks baru, WASM); Boa tertinggal di sini (tanpa JIT/WASM, ES2025 parsial,
   Test262 95,60%). (2) **DOM/Web API** — `document`, `fetch`, `XHR`, `WebSocket`, storage, Canvas:
   NEITHER V8 NOR Boa yang bawa; ini kode yang ditulis sendiri — di Veyra oleh kita (Rust), di
   Lightpanda oleh timnya (Zig) di atas V8. Ganti mesin JS sendirian TIDAK memberi DOM/API.
   (3) **layout/paint/CSS** — Veyra punya layout/paint tulisan tangan; Lightpanda TIDAK PUNYA SAMA
   SEKALI (`getBoundingClientRect()` / geometri itu placeholder/sintetis, "faux-layout" 5 px/node;
   screenshot `--dump png/pdf` hanya render teks). Di lapis ini Veyra justru lebih maju. Riset pembanding
   (`~/workspace/research_notes/lightpanda-moli-obscura-specs-20261110-1800/report.md` §1,
   terverifikasi live 2026-11-10): Lightpanda = Zig + V8 + tanpa layout; WPT 80% (1,76 jt/2,2 jt
   subtes) itu JS/DOM, bukan rendering. Doccraft (28 Okt 2026, independen): teks cocok dengan Chrome
   di 33/41 halaman, kosong di 2.
2. **Yang bisa dipindahkan dari Lightpanda ke Veyra adalah DAFTAR PERMUKAAN WEB API + pola
   arsitektur (JS engine + server CDP), bukan kode.** Lightpanda berlisensi **AGPL-3.0** —
   baca sebagai referensi saja, **DILARANG menyalin kode apa pun** ke Veyra (MIT). Kutip path file
   + baris saja. Jangan clone repo Lightpanda ke dalam `~/workspace/veyra`.
3. **Probe ini TIDAK memutuskan ganti Boa → V8.** Tiap gap dicatat asalnya: (a) Web API belum ada di
   kode Veyra sendiri (bisa diimplementasi di Rust), atau (b) kemampuan bahasa JS yang Boa tidak punya
   (butuh kerja upstream Boa / fitur / atau keputusan engine di masa depan oleh El). Ganti engine JS
   adalah keputusan El, bukan kesimpulan probe.
4. **Fakta yang sudah terverifikasi dari kode (parent, 2026-11-11 22:54 WIB):** `XMLHttpRequest` dan
   `WebSocket` sengaja TIDAK dipasang (`crates/veyra-js/src/lib.rs:10`,
   `crates/veyra-js/src/runtime.rs:3453`); `calc` nol kemunculan di `veyra-style`/`veyra-css`;
   "Veyra parses no SVG" (`bindings.rs:6383`); Canvas nol kemunculan di `veyra-js`; `FormData`/`Blob`/
   `ArrayBuffer` sebagai body fetch tidak diterima (`bindings.rs:3971`). Ini ekspektasi awal probe,
   bukan hasil — hasil tetap diukur, bukan diasumsikan.

## §1. Goal

Jawab dengan angka: sejauh mana Veyra sampai di situs web modern (framework JS berat)? Tiap situs dicoba
lewat DUA driver asli — Playwright/CDP (`connectOverCDP`) dan Puppeteer/BiDi — dan yang dicatat adalah
**di mana pertama kali gagal, API apa yang hilang, dan berapa lama tiap langkah**. Hasilnya adalah daftar
gap berurutan untuk milestone perbaikan sesudahnya + pemetaan "bagaimana Lightpanda menutup gap ini".
Bukan satu lagi gate fixture lokal.

## §2. Target (11 situs; reachability dicek parent via curl, Chrome UA, 2026-11-11 ~23:02 WIB)

Primer — framework/dokumen modern (semua 200):

1. `https://react.dev/` — React 19 (272 KB, 1,4 dtk)
2. `https://vuejs.org/` — Vue 3 (84 KB, 0,9 dtk)
3. `https://nextjs.org/` — Next.js (268 KB, 0,6 dtk)
4. `https://svelte.dev/` — Svelte (91 KB, 0,9 dtk)
5. `https://angular.dev/` — Angular (103 KB, 1,0 dtk)
6. `https://todomvc.com/` — TodoMVC multi-framework (32 KB). Muat homepage, lalu ikuti SATU link contoh
   framework (pilih React) yang ditemukan di halaman saat runtime — JANGAN hardcode URL contoh yang belum
   terverifikasi; bila polanya tidak ditemukan, catat.
7. `https://web.dev/` — pola web modern (133 KB, 3,9 dtk — paling lambat di curl; catat bila timeout)
8. `https://developer.mozilla.org/en-US/` — MDN (curl tanpa follow memberi 302 ke path locale; engine
   ikut redirect — catat URL akhir)

Kontrol — delta vs M43 (sudah diprobe 2026-11-09):

9. `https://example.com/` — baseline statis
10. `https://en.wikipedia.org/wiki/Internet` — M43: load 18,5 dtk; ukur sekarang
11. `https://news.ycombinator.com/` — M43: jalan; JS minimal

**DILARANG diprobe:** Shopee / Tokopedia / TikTok / bank (login + bot wall + CAPTCHA — riset anti-detect
§3; juga `demo.vercel.store` mati 404 per curl parent — JANGAN pakai, dan JANGAN tebak URL penggantinya;
bila butuh target toko demo, builder verifikasi live dulu lalu catat URL-nya). Situs yang memblokir bot /
melempar CAPTCHA dicatat sebagai "tidak bisa diprobe", bukan kegagalan Veyra, dan diganti situs sekelasnya
bila perlu.

## §3. Script (DUA, pola dari gate yang sudah ada)

- BARU `crates/veyra-devtools/tests/client/playwright-modern-probe.mjs` (ESM, pola
  `playwright-probe.mjs` M43: spawn `veyra devtools --port 0`, `connectOverCDP`, satu server, situs
  berurutan).
- BARU `crates/veyra-bidi/tests/client/puppeteer-modern-probe-bidi.mjs` (pola gate BiDi M59+:
  spawn `veyra bidi --port 0` sendiri, `puppeteer.connect`, satu server, situs berurutan).

Per situs, per driver, ukur dan cetak JSON satu baris per situs:

- `goto` resolve? (domcontentloaded; `load` dicoba dengan timeout — bila hang, catat sebagai gap
  load-state, bukan gagal total) + `goto_ms`, `dcl_ms`, `load_ms`
- `title` kebaca? + `title` persis
- `body.innerText`: panjang + 200 karakter pertama
- framework mount: `document.querySelector` ke root framework bila diketahui dari DOM
  (`#__next`, `#root`, `#app`, dsb — dibaca dari DOM saat runtime, jangan asumsi) + jumlah child
  element di root
- `page.screenshot()`: jumlah byte (bukti paint jalan)
- `pageerror` / console error selama load: error PERTAMA + pesan persis (maks 3)
- network: jumlah subresource + jumlah gagal (bila driver menyediakannya tanpa API baru)
- **first failure**: langkah pertama yang melempar, pesan error persis, dan API yang hilang menurut
  audit driver

**Checklist eksistensi API** (sekali per driver, via `evaluate`, eksistensi saja — perilaku adalah kerja
fase perbaikan, bukan probe): `typeof XMLHttpRequest`, `typeof WebSocket`, `typeof fetch`,
`typeof FormData`, `typeof URLSearchParams`, `typeof Blob`, `typeof FileReader`,
`typeof AbortController`, `typeof IntersectionObserver`, `typeof ResizeObserver`,
`typeof MutationObserver` (kontrol — M23), `typeof matchMedia`, `typeof crypto` + `typeof crypto.subtle`,
canvas 2d (`document.createElement('canvas').getContext('2d') !== null`), SVG
(`document.createElementNS('http://www.w3.org/2000/svg','svg')` + `typeof SVGElement`),
`CSS.supports('width','calc(1px + 1px)')`, `typeof window.scrollTo` +
`typeof Element.prototype.scrollIntoView`, `typeof navigator.serviceWorker`,
`typeof Element.prototype.attachShadow` + `typeof ShadowRoot`, `typeof document.createElement('div').animate`,
`typeof localStorage` / `sessionStorage` / `indexedDB` (kontrol — M49/M51, harus hijau),
`document.createElement('iframe').contentDocument !== null`.

**Timeout:** Boa tanpa JIT lambat di bundle besar — 60 dtk per `goto`, 30 dtk per `evaluate`.
Satu run per situs per driver. Situs berurutan, jangan paralel.

## §4. Pemetaan Lightpanda (bagian dari dokumen, bukan kode)

Untuk tiap gap di 10 besar daftar (§5), satu baris: bagaimana Lightpanda menutupnya — `V8 builtin` /
`host-implemented` / `tidak ditutup (geometri sintetis / tidak ada)` — dengan kutipan path file di repo
`github.com/lightpanda-io/browser` (baca live, read-only) atau "tidak terverifikasi" bila tidak ditemukan.
Sumber awal: riset pembanding §1 + `notes/source-01-lightpanda-benchmark-blog.md`. Bila repo tidak bisa
dibaca live, catat itu dan peta diisi dari riset pembanding saja — jangan nebak.

## §5. Dokumen

- BARU `docs/MODERN_WEB_PROBE.md`: per situs (hasil + first failure + API hilang), checklist eksistensi
  API (dua driver berdampingan), lalu **daftar gap berurutan** (yang paling sering memblokir duluan di
  atas; tiap gap: asal (a)/(b) §0.3 + baris pemetaan Lightpanda).
- BARU `docs/MODERN_WEB_PROBE_EVALUATION.md` (§§1–6 builder, §7 parent).
- `ROADMAP.md` dicatat sebagai probe, bukan gate hijau.

## §6. Kriteria DONE

- Ke-11 target dicoba lewat DUA driver (atau tercatat "tidak bisa diprobe" dengan alasan);
  tiap situs punya first failure yang tercatat (atau "jalan penuh").
- Checklist eksistensi API lengkap untuk dua driver.
- `docs/MODERN_WEB_PROBE.md` selesai dengan daftar gap berurutan + pemetaan Lightpanda per gap.
- **Nol perubahan source engine.** Tidak ada perubahan pada gate lama.
- Baterai = baseline M70 (default 1205, real-text 1225, no-default 1205, stub 45, paint 38, bidi 85,
  devtools 106; true-no-default 70/47; M11 ✓✓; fuzz 2000/2000) — buktikan nol drift.
- Regresi 80/80 efektif (71 runner + 9 raw), Gate 3 23/23.
- Tidak ada server nyasar.

## §7. Di luar scope

- Perbaikan apa pun (itu M72+).
- Halaman di balik login / paywall / bot wall (Shopee/Tokopedia/TikTok/bank).
- Keputusan ganti Boa → V8 atau engine JS lain.
- Menyalin kode Lightpanda (AGPL) atau dependensi baru apa pun.
- `fullPage` screenshot (butuh scrolling — belum ada).

## §8. Risiko

- Situs bisa menolak koneksi otomatis (bot wall) — catat, ganti situs, jangan lawan.
- Boa tanpa JIT: framework bundle bisa makan puluhan detik atau timeout 60 dtk — itu TEMUAN
  (ukur dan catat ms-nya), bukan alasan menaikkan timeout diam-diam atau mematikan langkah.
- Situs berubah sewaktu-waktu — catat tanggal probe di dokumen; angka adalah potret hari itu.
- `networkidle` bisa hang di halaman dengan polling — timeout + catat.

## §9. Log & driver

- Log builder: `~/workspace/m71-logs/`; log parent: `~/workspace/m71-logs-v/`.
- Driver baterai: salin `~/workspace/m70-logs-v/run-battery.sh`, update `L=` ke `m71-logs-v` DULU
  (pelajaran M58). Semua run baterai `--no-fail-fast`; M11 hash di `veyra-style`/`veyra-layout`.
- Driver regresi + Gate 3: salin dari `m70-logs-v` (terbaru), update `L=`, diff terhadap builder —
  hanya `L=` yang boleh beda.
- Gate script TIDAK rebuild binary — `cargo build --offline` (debug + release) dulu, binary yang
  digate. Suite SEQUENSIAL; jangan ada dua cargo run penuh berdampingan.
- Tiap `muse.exec` fresh shell: prefix `export PATH="$HOME/.cargo/bin:$PATH"` + `cd ~/workspace/veyra`
  di command yang sama dengan tiap cargo invocation.
