# M71 — Probe web modern: evaluasi (§§1–6 builder; §7 parent)

Status: **PROBE — diagnostik, nol perubahan source engine.** Dokumen hasil:
`docs/MODERN_WEB_PROBE.md`. Plan: `docs/M71_PLAN.md`.

## §1. Ringkasan

Veyra sampai lebih jauh di situs modern daripada yang diperkirakan sebelum probe —
tapi "sampai" di sini artinya sempit: **konten SSR termuat dan ter-paint di 9 dari
11 situs**, bukan framework-nya jalan. Dua driver asli (Playwright/CDP,
Puppeteer/BiDi) dicoba ke 11 target; checklist 28 kunci API identik di kedua
driver. Tiga temuan terbesar: (1) goto debug 8–46 dtk dan 2 situs timeout 60 dtk
(Boa tanpa JIT); (2) `document.readyState` TIDAK ADA — langkah `load` gagal di
11/11 situs BiDi padahal event `load` sendiri jalan; (3) contoh React TodoMVC
tidak mount diam-diam (`.todoapp` kosong, tanpa error). Sembilan dari 11 situs
tidak punya first failure di CDP — tapi itu bukan bukti hydrate, dan angka
`innerText` (vue 1.262, angular 1.653 karakter) menunjukkan bagian client-side
kemungkinan tidak mount. Daftar gap berurutan + pemetaan Lightpanda ada di
`MODERN_WEB_PROBE.md` §3.

## §2. Yang dibuat

- BARU `crates/veyra-devtools/tests/client/playwright-modern-probe.mjs` (ESM,
  pola `playwright-probe.mjs` M43): spawn `veyra devtools --port 0`,
  `connectOverCDP`, 11 situs berurutan, satu fresh page per situs; per situs:
  goto DCL 60 dtk → percobaan `load` 30 dtk → title → body innerText + root
  framework (dibaca dari DOM saat runtime) → screenshot → pageerror/console
  (maks 3) → network counts; todomvc mengikuti SATU link contoh (React) dari
  DOM; checklist API sekali per driver (evaluate, eksistensi saja).
- BARU `crates/veyra-bidi/tests/client/puppeteer-modern-probe-bidi.mjs` (pola
  gate BiDi M59+): spawn `veyra bidi --port 0` sendiri, `puppeteer.connect`
  (`protocol: 'webDriverBiDi'`), langkah yang sama; `load` diukur lewat polling
  `document.readyState` (Puppeteer tidak punya `waitForLoadState`).
- BARU `docs/MODERN_WEB_PROBE.md`: hasil per situs + first failure + checklist
  API dua driver + daftar gap berurutan + pemetaan Lightpanda per gap.
- Dokumen ini (`docs/MODERN_WEB_PROBE_EVALUATION.md`) §§1–6.
- Diagnostik pendukung (bukan deliverable repo, tersimpan di
  `~/workspace/m71-logs/`): `diag-readystate-todomvc-bidi.mjs`,
  `diag-followup-bidi.mjs`, `diag-followup-cdp.mjs` (+ output `.log`-nya).
- Satu baris M71 di `docs/ROADMAP.md` (probe, bukan gate hijau).

Nol perubahan source engine. Nol perubahan gate lama. Perhatian: driver regresi
men-glob `playwright-*.mjs` / `puppeteer-*.mjs`, jadi kedua script probe IKUT
terjalankan di suite regresi (masing-masing ~10 menit, situs live) — total
runner menjadi 73 (71 lama + 2 probe), keduanya exit 0. Bukan perubahan gate
lama; tapi milestone berikutnya mungkin mau mengecualikan script diagnostik
live-site dari glob itu.

## §3. Hasil probe (angka headline)

### Per-driver

- **Playwright/CDP, exit 0, 12 baris JSON (11 situs + checklist):** 9 situs
  first failure none (react 39,8 dtk goto, vue 38,2 dtk, nextjs 11,0 dtk,
  svelte 8,5 dtk, angular 45,9 dtk, mdn 9,7 dtk, example 0,8 dtk, wikipedia
  11,7 dtk, hackernews 1,5 dtk); **todomvc + web.dev goto TIMEOUT 60 dtk**
  (masing-masing cuma 1 request / 1 response — dokumen tiba, DCL tidak).
  `pageerror` 0 di semua situs.
- **Puppeteer/BiDi, exit 0, 12 baris JSON:** 11/11 goto OK (2,9–26,9 dtk) tapi
  **11/11 langkah `load` FAIL** — `document.readyState` tidak pernah
  `'complete'` dalam 30 dtk polling. Title/body/screenshot tetap jalan di
  semua situs sesudahnya. `pageerror` 0 di semua situs.
- **Checklist 28 kunci: IDENTIK di kedua driver** (diverifikasi programatik,
  diff kosong). Yang ada: `fetch`, `IntersectionObserver` (subset M67),
  `MutationObserver`, `localStorage`/`sessionStorage`/`indexedDB`,
  `SVGElement`/`ShadowRoot` (global saja). Yang tidak ada: `XMLHttpRequest`,
  `WebSocket`, `FormData`, `URLSearchParams`, `Blob`, `FileReader`,
  `AbortController`, `ResizeObserver`, `matchMedia`, `crypto`/`crypto.subtle`,
  `scrollTo`/`scrollIntoView`, `navigator.serviceWorker`, `attachShadow`,
  `div.animate`, Canvas 2d, `createElementNS`, `CSS.supports`. Iframe
  `contentDocument` present.

### Temuan yang dipin (diagnostik lanjutan)

- (a) **`document.readyState` tidak ada** — `typeof` undefined,
  `'readyState' in document === false`, di example.com lewat KEDUA driver.
  Menjelaskan 11/11 load FAIL BiDi vs 9/9 load OK CDP (CDP `Page.loadEventFired`
  di-emit, propertinya tidak di-set).
- (b) **Evaluate di blank tab hang (terkonfirmasi ulang)** — `page.evaluate(() =>
  1+1)` di fresh blank tab hang >60 dtk (exit 124); `newPage()` baik-baik saja.
  Kedua script probe menavigasi ke example.com dulu sebelum checklist.
  Follow-up lama, bukan temuan baru.
- (c) **`a.href` (properti IDL) undefined** — semua anchor todomvc: properti
  undefined, `getAttribute('href')` bekerja. Ini yang membuat langkah contoh
  TodoMVC BiDi mengirim URL `undefined`
  (`browsingContext.navigate: invalid argument missing params.url`).
  Script probe diperbaiki (resolve dari atribut).
- (d) **React TodoMVC tidak mount diam-diam** — follow-up BiDi: goto contoh
  2.561 ms, title "TodoMVC: React", innerText 71 karakter (footer statis saja),
  `.todoapp` kosong (0 children), tidak ada `<h1>`, tidak ada pageerror /
  console error setelah 8 dtk. Template-nya 645 byte, script klasik
  (`app.bundle.js` defer + `base.js`), bukan module.
- (e) **Goto_ms bervariasi besar antar run** — run pertama: nextjs + svelte
  timeout goto 60 dtk; run kedua: sukses 11,0 / 8,5 dtk. Angka goto BUKAN
  benchmark stabil (jaringan + Boa debug).
- (f) **innerText identik antar driver** (react 8.396, vue 1.262, nextjs 4.364,
  svelte 2.391, mdn 8.284, example 156; wikipedia 109.463 vs 109.444 dan
  angular 1.653 vs 1.644 — drift kecil halaman live). Konten DOM deterministik;
  screenshot byte beda karena viewport default beda (1280×720 vs 800×600).
- (g) **Delta M43:** Wikipedia goto 18,5 dtk (2026-11-09) → 11,7 dtk (CDP) /
  12,1 dtk (BiDi); example.com + Hacker News tetap jalan.

## §4. Analisis + hipotesis (bukan temuan)

1. **Kenapa goto 8–46 dtk?** Dua penyebab yang tidak dipisahkan probe ini:
   jaringan hari itu (curl parent: 0,6–1,4 dtk per dokumen) vs eksekusi JS
   bundle framework di Boa debug tanpa JIT. Yang bisa dikatakan: DCL menunggu
   script deferred selesai; bundle React/Next/Vue ratusan KB; debug Boa
   menafsirkan itu lambat. Bukti tidak langsung: situs kecil/statis cepat
   (example 0,8–1,2 dtk, HN 1,5 dtk), situs framework lambat; dan todomvc
   (32 KB, 1 request) tetap timeout — di sana bukan ukuran dokumen yang
   menghambat, melainkan sesuatu setelah dokumen tiba (eksekusi script atau
   pipeline load). **Butuh ukur terpisah (release vs debug, tanpa jaringan)
   sebelum menyalahkan satu penyebab.** Jangan kutip "Boa lambat" sebagai
   fakta dari probe ini saja.
2. **Kenapa React TodoMVC tidak mount tanpa error?** Hipotesis, belum
   dibuktikan: (i) bundle memakai API yang gagal diam-diam di dalam
   try/catch React (mis. `MessageChannel` untuk scheduler — TIDAK diukur
   probe ini, jangan klaim ada/tidak); (ii) deferred script dieksekusi tapi
   mount gagal di commit phase dan React unmount tanpa console error yang
   sampai ke driver; (iii) sesuatu di pipeline `defer` Veyra. Yang pasti:
   bukan module (script klasik), bukan throw terbuka (0 pageerror), bukan
   network (bundle ter-fetch — goto sukses; meski begitu, probe tidak
   mencatat apakah `app.bundle.js` benar-benar dieksekusi — itu kerja M72+).
3. **Kenapa `load` CDP ok tapi BiDi gagal?** Bukan perbedaan driver — CDP
   `waitForLoadState('load')` mendengar event `Page.loadEventFired` yang
   engine emit; polling BiDi membaca properti `document.readyState` yang
   tidak ada. Satu akar: engine tidak mengimplementasi `readyState`.
4. **Kenapa vue/angular innerText kecil?** Kemungkinan besar bagian
   client-side tidak mount (konsisten dengan temuan React TodoMVC), tapi
   probe ini tidak mengukur mount secara langsung (tidak ada klik/ketik/
   state check). Jangan klaim "Vue tidak mount" — klaim yang benar: "teks
   ter-render jauh lebih sedikit dari homepage lengkap; mount tidak terbukti".
5. **Lightpanda:** yang bisa dipindahkan adalah daftar permukaan Web API +
   pola arsitektur (V8 + server CDP). BUKAN kecepatan rendering (LP tanpa
   layout/paint; geometri sintetis) dan BUKAN kode (AGPL-3.0). Perhatikan juga:
   WPT LP 80% Chrome itu didominasi encoding/wasm; `css` cuma 31,9% lolos —
   jadi "LP support modern web" artinya "JS + Web API jalan", bukan "render
   seperti Chrome".

## §5. Verifikasi nol-drift (baterai / regresi / Gate 3)

Semua angka = baseline M70 persis, nol drift. Build debug + release exit 0
sebelum gate (warm cache, tanpa perubahan source).

- **Baterai** (`run-battery.sh`, `--no-fail-fast`, ~7 menit): default **1205/0**,
  real-text **1225/0**, no-default **1205/0**, stub **45/0**; true-no-default
  **70/47**, failure set **identik 47/47 dengan M70** (diff kosong);
  **fuzz 2000/2000, 0 panics** (slowest 13.887 µs); M11 style
  `m11_style_hashes_unchanged` 1/1 + geometry `m11_geometry_hashes_unchanged`
  1/1 ✓✓.
- **Crate terpisah:** paint **38/0**, bidi **85/0**, devtools **106/0**.
- **Regresi:** runner **72/73** — satu-satunya gagal `playwright-wikipedia.mjs`
  (`page.goto: Timeout 10000ms exceeded`, flake environmental yang sudah
  dikenal); dibuktikan dengan copy release 30 dtk (diff-verified, hanya
  `10_000`→`30_000`, 4 situs, dihapus sesudahnya):
  `{"ok":true,"ms":4576,"title":"Internet - Wikipedia"}`. Efektif **73/73
  runner** (71 lama + 2 script probe baru, keduanya exit 0) + **9/9 raw** =
  **82/82 efektif**.
- **Gate 3: 23/23 PASS.**
- **Nol perubahan source engine:** file yang berubah sejak build cuma 2 script
  probe + 2 dokumen baru + 1 baris ROADMAP (dicek via `find -newer`); tidak
  ada file di `crates/*/src` yang tersentuh. Tidak ada server nyasar (0 proses
  `veyra devtools`/`bidi` tersisa).

## §6. Follow-up bernama (untuk M72+, bukan M71)

- Ukur penyebab goto lambat secara terpisah (release vs debug, tanpa jaringan)
  sebelum memilih optimasi.
- `document.readyState` (a) — implementasi properti + transisi
  loading → interactive → complete.
- `XMLHttpRequest`, `WebSocket` (a).
- `FormData` / `Blob` / `FileReader` / `URLSearchParams` / `AbortController` (a).
- `crypto` / `crypto.subtle` (a).
- Canvas 2d, SVG `createElementNS` (a).
- `calc()` / `CSS.supports` (a).
- Scrolling (`scrollTo` / `scrollIntoView`) (a).
- `ResizeObserver`, `matchMedia` (a).
- `attachShadow` (a), `serviceWorker` (a).
- Properti IDL `a.href` (a).
- Akar penyebab React TodoMVC tidak mount (hipotesis §4.2) + probe mount
  langsung (klik/ketik/state) untuk situs framework.
- Evaluate di blank tab hang (follow-up lama, terkonfirmasi ulang §3(b)).
- Target toko demo pengganti `demo.vercel.store` (mati 404) — verifikasi live
  dulu sebelum dipakai sebagai target probe berikutnya.

## §7. Verifikasi parent (2026-11-12 00:08–01:00 WIB)

**Nol perubahan engine — TERKONFIRMASI.** `find crates -name '*.rs' -newer ~/workspace/m70-logs-v/run-battery.sh` = kosong. Satu-satunya file baru: 2 script probe, `docs/MODERN_WEB_PROBE.md`, eval ini, 1 baris ROADMAP. Build debug + release parent sendiri: exit 0.

**Re-run probe parent (verbatim, kedua script, 672 dtk, exit 0/0).**
- CDP parent: **11/11 firstFailure none** (builder 9/11). todomvc goto 2.599 dtk, web.dev 15.088 dtk — keduanya JALAN di run parent. react 17.748 (builder 39.801), vue 4.510 (38.172), angular 15.235 (45.855), nextjs 12.955 (11.021), svelte 8.828 (8.522), mdn 11.392 (9.736), example 949 (831), wikipedia 12.386 (11.723), HN 1.386 (1.460). innerText identik semua situs kecuali HN 3.917 → 3.941 (drift live).
- BiDi parent: **11/11 load FAIL, identik dengan builder** (poll `readyState`).
- Checklist 28 kunci: parent-CDP == parent-BiDi == builder-CDP == builder-BiDi (diff programatik kosong). pageErrors 0/0 di run parent.
- **KOREKSI headline §1/§3: "todomvc + web.dev timeout 60 dtk" BUKAN temuan stabil.** Itu flaky antar-run: run 1 builder timeout, run 2 builder jalan, run parent jalan. goto_ms bervariasi sampai ~8× antar-run (vue 38.172 → 4.510 dtk) — angka goto BUKAN benchmark. Yang stabil: checklist API, ketiadaan `readyState`, pola load-fail BiDi. Gap #1 (DCL lambat) tetap berdiri sebagai rentang (1,4–46 dtk antar-run), bukan sebagai dua timeout situs.

**Bacaan kode (parent).** `document.readyState`: satu-satunya kemunculan `readyState` di veyra-js adalah request IndexedDB (`indexed_db_bindings.rs:1619-1623`) — properti di `document` memang tidak ada. `a.href`: `HTMLAnchorElement` hanya entri tabel (`bindings.rs:1827`), tanpa accessor; satu-satunya accessor `href` di bindings.rs adalah `URL.prototype.href` (3621) dan `location.href` (4103). Script probe dibaca: pola spawn (CDP `devtools --port 0`, BiDi `bidi --port 0`), timeout 60.000/30.000, checklist navigasi ke example.com dulu — semua sesuai plan.

**Spot-check Lightpanda (parent, main branch).** 5 path yang dikutip builder ada dan nyata: `src/browser/webapi/net/XMLHttpRequest.zig`, `src/browser/webapi/net/WebSocket.zig`, `src/browser/webapi/Document.zig`, `src/browser/webapi/Blob.zig`, `src/browser/webapi/Crypto.zig` — semua dengan header copyright Lightpanda (Selecy SAS). Builder mengutip commit e2593a0; parent memeriksa main.

**Diag susulan parent — React TodoMVC tidak mount: TERKONFIRMASI dengan bukti tersimpan.** Script `~/workspace/m71-logs-v/diag-parent-todomvc-mount.mjs` (BiDi, 2026-11-12 00:20): goto 2.988 dtk, title "TodoMVC: React", innerText 71 karakter (footer saja), `.todoapp` ADA tapi **0 children, innerHTML length 0**, **h1Count 0**, script `app.bundle.js` + `./base.js` ada di halaman, pageErrors [], consoleErrors []. Klaim §3(d) builder ("`.todoapp` kosong, tidak ada `<h1>`") sebelumnya tanpa baris log tersimpan — sekarang ada (`diag-parent-todomvc-out.log`). Akar penyebab tetap TIDAK DIKETAHUI (bundle ada, mount diam-diam).

**Baterai parent (441 dtk):** default 1205/0, real-text 1225/0, no-default 1205/0, stub 45/0, true-no-default 70/47 (failure set IDENTIK 47/47 dengan M70), M11 style + geometry 1/1, fuzz 2000/2000 0 panic (terlambat 11.475 µs), paint 38, bidi 85, devtools 106 — semua identik baseline M70.

**Regresi + raw + Gate 3 (parent).** Run pertama mati di 58/73 karena restart runtime; diulang penuh dari nol (18 mnt): runner **72/73** — satu-satunya gagal `playwright-wikipedia.mjs` (timeout debug 10 dtk, flake lingkungan yang sama seperti M59–M70; salinan release 30 dtk `{"ok":true,"ms":3947}`, salinan dihapus) → efektif **73/73**; raw **9/9**; Gate 3 **23/23**.

**Catatan untuk ke depan.** (1) Log probe run-1 builder tertimpa run 2 — klaim variansi run-1 bersandar pada kata builder. (2) Suite regresi kini memuat 2 script probe (glob) — tiap run penuh menelan ~20 menit waktu situs live; apakah script diagnostik situs-live dikeluarkan dari glob adalah keputusan El, belum dibuat. (3) "9/11" di §1 dikoreksi di atas; "11/11 load FAIL" BiDi dan checklist identik berdiri.

**Putusan:** M71 murni diagnostik, nol drift, semua baseline sama dengan M70. Daftar gap berurutan (§3 `MODERN_WEB_PROBE.md`) siap jadi bahan pilih El.
