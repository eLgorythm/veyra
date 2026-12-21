# M71 — Probe web modern (diagnostik, 2026-11-11)

Probe diagnostik: sejauh mana Veyra sampai di situs web modern (framework JS berat)?
**Nol perubahan source engine.** Yang diukur: di mana pertama kali gagal, API apa yang
hilang, berapa lama tiap langkah — lewat DUA driver asli (Playwright/CDP
`connectOverCDP` dan Puppeteer/BiDi). Hasilnya adalah daftar gap berurutan untuk
milestone perbaikan (M72+) + pemetaan "bagaimana Lightpanda menutup gap ini".

- Tanggal probe: **2026-11-11** (potret hari itu; situs live bisa berubah).
- Binary: **debug** (`target/debug/veyra`) — yang dipakai semua gate.
- Timeout: 60 dtk per `goto`, 30 dtk per `evaluate` / per percobaan `load`.
- Situs berurutan, satu server per driver, satu fresh page per situs.
- Script: `crates/veyra-devtools/tests/client/playwright-modern-probe.mjs`,
  `crates/veyra-bidi/tests/client/puppeteer-modern-probe-bidi.mjs`.
- Log mentah: `~/workspace/m71-logs/probe-playwright-stdout.log`,
  `~/workspace/m71-logs/probe-puppeteer-stdout.log` (satu JSON per situs +
  satu objek checklist per driver).
- **"First failure: none" di bawah artinya DCL + title + innerText + screenshot
  semuanya jalan — BUKAN bukti framework ter-hydrate/mount.** Mount hanya
  disinyalir lewat panjang `innerText` + jumlah child root; lihat §3.
- Viewport default kedua driver beda (Playwright 1280×720, Puppeteer 800×600),
  jadi byte screenshot TIDAK bisa dibandingkan antar driver.
- Angka `goto_ms` bervariasi besar antar run (jaringan + Boa debug); jangan
  dikutip sebagai benchmark stabil. Bukti: di run pertama (sebelum perbaikan
  checklist, log tertimpa run kedua) `nextjs.org` dan `svelte.dev` SAMA-SAMA
  timeout goto 60 dtk; di run kedua keduanya sukses (11,0 dtk / 8,5 dtk).

> **Addendum 2026-12-02 (El, setelah re-run 6 tutup):** daftar probe jadi
> **12 situs** — ditambah `freek-dev`
> (`https://freek.dev/3244-this-blog-now-runs-on-laravel-rust`, blog Freek Van
> der Herten "This blog now runs on Laravel Rust", Laravel + Rust, host
> Laravel Cloud, open source) di kedua skrip probe (`SITES` ke-12,
> sesudah `hackernews`). Tabel §1 di bawah ini tetap catatan 11 situs
> era M71; baseline re-run 6 (11/11) TIDAK berubah — situs ke-12 masuk
> probe berikutnya.
>
> **Addendum 2026-12-03 00:04 WIB (El):** daftar probe jadi **19 situs** —
> ditambah 7: `github.com`, `www.google.com`, `www.reddit.com`,
> `www.youtube.com`, `the-internet.herokuapp.com`, `httpbin.org`,
> `demo.playwright.dev/todomvc` (ke-13 s.d. ke-19, sesudah `freek-dev`).
> Baseline re-run 6 (11/11) dan verifikasi 12 situs (2026-12-03 ~00:02 WIB,
> 12/12 kedua driver) TIDAK berubah — daftar 19 ini untuk probe
> berikutnya. Catatan: `www.youtube.com` tidak bisa dijangkau `curl`
> polos dari sandbox (000) — kemungkinan diblokir untuk curl, bukan bukti
> situsnya mati; biar probe Veyra yang membuktikan.
>
> **Addendum 2026-12-03 00:13 WIB (El): daftar FINAL 36 situs dalam 6
> kategori — MENGGANTIKAN daftar 25** (edit 19 → 25 tidak pernah
> diterapkan ke skrip; skrip langsung 19 → 36 setelah verifikasi 19
> selesai):
>
> - MODERN FRAMEWORKS & SPA (6): react.dev, vuejs.org, nextjs.org,
>   svelte.dev, angular.dev, todomvc.com
> - WEB STANDARDS & ENGINE COMPLIANCE (6): wpt.live, acid3.acidtests.org,
>   html5test.co, caniuse.com, web.dev, developer.mozilla.org
> - CDP / BIDI AUTOMATION & DOM EDGE-CASES (10): the-internet.herokuapp.com,
>   demo.playwright.dev/todomvc, pptr.dev, pptr.dev/guides/page-interactions,
>   pptr.dev/api/puppeteer.page, pptr.dev/api/puppeteer.elementhandle,
>   pptr.dev/api/puppeteer.keyboard, pptr.dev/api/puppeteer.mouse,
>   books-pwakit.appspot.com, uitestingplayground.com
> - GRAPHICS, CANVAS, WEBGL, & WASM (4): webglsamples.org,
>   threejs.org/examples/, squoosh.app, excalidraw.com
> - NETWORK, TLS, & STATIC/TEXT HEAVY (6): example.com, httpbin.org,
>   badssl.com, en.wikipedia.org/wiki/Internet, news.ycombinator.com,
>   freek.dev/3244-this-blog-now-runs-on-laravel-rust
> - REAL-WORLD HEAVY SITES (4): github.com, www.google.com,
>   www.reddit.com, www.youtube.com
>
> Catatan penerapan (keputusan parent 2026-12-03 00:13 WIB):
>
> - `books-pwakit.appspot.com` **MATI (HTTP 404, aplikasi sudah tidak
>   ada)** — TIDAK dimasukkan ke skrip probe dan TIDAK dihitung sebagai
>   kegagalan engine maupun sinyal probe; hanya dicatat di sini.
> - `badssl.com`: halaman utama TLS-nya valid → diprobe normal. DITAMBAH
>   `expired.badssl.com` sebagai entri terpisah dengan marker
>   `expectTlsReject` — penolakan TLS yang benar dibaca sebagai PASS
>   (bukan firstFailure); kegagalan lain tetap tercatat sebagai temuan.
>   Jadi yang diprobe: 35 situs daftar + expired.badssl.com = 36.
> - Kategori WebGL/WASM: Veyra belum punya WebGL dan WASM — keempat situs
>   itu DIHARAPKAN gagal di capability yang memang belum ada; itu temuan
>   gap, BUKAN regresi.
> - Baseline re-run 6 (11/11), verifikasi 12 situs, dan verifikasi 19 situs
>   TIDAK berubah — daftar 36 ini untuk probe berikutnya.
>
> **Addendum 2026-12-03 00:05 WIB (El):** daftar probe jadi **25 situs** —
> ditambah 6 halaman dokumentasi Puppeteer: `pptr.dev`,
> `pptr.dev/guides/page-interactions`, `pptr.dev/api/puppeteer.page`,
> `pptr.dev/api/puppeteer.elementhandle`, `pptr.dev/api/puppeteer.keyboard`,
> `pptr.dev/api/puppeteer.mouse` (ke-20 s.d. ke-25, sesudah
> `demo.playwright.dev/todomvc`). Ke-6 URL balas HTTP 200 via curl.
> Baseline re-run 6 (11/11), verifikasi 12 situs, dan verifikasi 19 situs
> TIDAK berubah — daftar 25 ini untuk probe berikutnya.

## §1. Hasil per situs

Kolom: goto (DCL, ms) · load · title · innerText (panjang) · root framework
(child) · screenshot (byte) · first failure · network (req/res/gagal).

### Playwright / CDP (`playwright-modern-probe.mjs`, exit 0)

| Situs | goto | load | title | innerText | root | shot | first failure | net |
|---|---|---|---|---|---|---|---|---|
| react.dev | 39.801 | ok 26 ms | React | 8.396 | `#__next`: 3 | 135.629 | — | 54/53/1 |
| vuejs.org | 38.172 | ok 7 ms | Vue.js - The Progressive JavaScript Framework | 1.262 | `#app`: 1 | 22.539 | — | 14/11/3 |
| nextjs.org | 11.021 | ok 52 ms | Next.js by Vercel - The React Framework | 4.364 | — | 35.639 | — | 47/47/0 |
| svelte.dev | 8.522 | ok 14 ms | Svelte • Web development for the rest of us | 2.391 | `#main`: 1 | 51.460 | — | 19/18/1 |
| angular.dev | 45.855 | ok 44 ms | Home • Angular | 1.653 | — | 120.272 | — | 30/28/2 |
| todomvc.com | **TIMEOUT 60 dtk** | — | — | — | — | — | **goto** | 1/1/0 |
| web.dev | **TIMEOUT 60 dtk** | — | — | — | — | — | **goto** | 1/1/0 |
| developer.mozilla.org/en-US | 9.736 | ok 19 ms | MDN Web Docs | 8.284 | — | 173.145 | — | 27/27/0 |
| example.com | 831 | ok 3 ms | Example Domain | 156 | — | 58.018 | — | 2/2/0 |
| en.wikipedia.org/wiki/Internet | 11.723 | ok 36 ms | Internet - Wikipedia | 109.463 | — | 23.673 | — | 54/55/0 |
| news.ycombinator.com | 1.460 | ok 16 ms | Hacker News | 3.917 | — | 67.493 | — | 5/5/0 |

### Puppeteer / BiDi (`puppeteer-modern-probe-bidi.mjs`, exit 0)

| Situs | goto | load | title | innerText | root | shot | first failure | net |
|---|---|---|---|---|---|---|---|---|
| react.dev | 26.934 | **FAIL** | React | 8.396 | `#__next`: 3 | 59.184 | **load** | 54/54/0 |
| vuejs.org | 4.606 | **FAIL** | Vue.js - The Progressive JavaScript Framework | 1.262 | `#app`: 1 | 13.808 | **load** | 15/15/0 |
| nextjs.org | 14.115 | **FAIL** | Next.js by Vercel - The React Framework | 4.364 | — | 29.617 | **load** | 47/47/0 |
| svelte.dev | 9.752 | **FAIL** | Svelte • Web development for the rest of us | 2.391 | `#main`: 1 | 35.953 | **load** | 19/18/1 |
| angular.dev | 16.803 | **FAIL** | Home • Angular | 1.644 | — | 11.817 | **load** | 30/30/0 |
| todomvc.com | 2.957 | **FAIL** | TodoMVC | 7.167 | — | 191.355 | **load** | 19/19/0 |
| web.dev | 19.265 | **FAIL** | web.dev | 2.081 | — | 15.077 | **load** | 14/14/0 |
| developer.mozilla.org/en-US | 11.197 | **FAIL** | MDN Web Docs | 8.284 | — | 138.714 | **load** | 27/27/0 |
| example.com | 1.223 | **FAIL** | Example Domain | 156 | — | 49.282 | **load** | 2/2/0 |
| en.wikipedia.org/wiki/Internet | 12.131 | **FAIL** | Internet - Wikipedia | 109.444 | — | 14.772 | **load** | 54/54/0 |
| news.ycombinator.com | 1.466 | **FAIL** | Hacker News | 3.917 | — | 44.396 | **load** | 5/5/0 |

"load FAIL" di semua situs BiDi = `document.readyState` tidak pernah mencapai
`'complete'` dalam 30 dtk polling (lihat §2.1 — `readyState` ternyata tidak ada
sama sekali). `pageerror` dan console error: **0 di semua situs, kedua driver** —
tidak ada JS yang throw secara terbuka.

Delta vs M43 (2026-11-09): Wikipedia goto 18,5 dtk → 11,7 dtk (CDP) / 12,1 dtk
(BiDi); example.com dan Hacker News tetap jalan.

### TodoMVC, contoh React (follow-up BiDi, `diag-followup-bidi.mjs`)

- Di run BiDi utama, langkah `todomvcExample` GAGAL dengan
  `Protocol error (browsingContext.navigate): invalid argument missing params.url at null`
  — penyebabnya gap §2.4 (`a.href` undefined, probe mengirim `undefined` sebagai URL).
- Follow-up dengan URL yang di-resolve dari atribut (`new URL(getAttribute('href'),
  location.href)` → `https://todomvc.com/examples/react/dist`): goto **2.561 ms**,
  title **"TodoMVC: React"**, innerText **71 karakter** (hanya footer statis:
  "Double-click to edit a todo / Created by the TodoMVC Team / Part of TodoMVC"),
  screenshot 20.716 byte, first failure **none**.
- Tapi: `.todoapp` **kosong** (0 children, `innerHTML ""`), **tidak ada `<h1>`**,
  **tidak ada pageerror / console error** (ditunggu 8 dtk). Aplikasi React TIDAK
  mount, diam-diam, tanpa error. Halaman template-nya kecil (645 byte, curl):
  `<script defer src="app.bundle.js">` + `<script src="./base.js">` — script
  klasik, bukan module. Penyebab non-mount TIDAK teridentifikasi oleh probe ini
  (hipotesis: lihat evaluasi §4); itu kerja M72+.

## §2. Temuan yang dipin (diagnostik lanjutan, kedua driver)

### 2.1 `document.readyState` TIDAK ADA (gap a)

`typeof document.readyState === 'undefined'`, `'readyState' in document === false`
— diukur di example.com lewat **kedua driver** (`diag-followup-bidi.mjs`,
`diag-followup-cdp.mjs`). Ini menjelaskan kenapa langkah `load` gagal di 11/11
situs BiDi padahal event `load` sendiri jalan (Playwright `waitForLoadState('load')`
sukses di 9/9 situs yang goto-nya ok — CDP `Page.loadEventFired` di-emit engine,
tapi properti `readyState` tidak pernah di-set). Script apa pun yang polling
`readyState` (termasuk `waitUntil: 'load'` Puppeteer yang membacanya) akan hang.

### 2.2 Checklist evaluate di blank tab HANG (follow-up lama, terkonfirmasi)

`page.evaluate(() => 1 + 1)` di fresh blank tab (belum pernah dinavigasi) hang
lebih dari 60 dtk (diuji terpisah, `timeout 60`, exit 124); server sibuk ~7% CPU
selama hang. `newPage()` sendiri baik-baik saja. Kedua script probe akhirnya
menavigasi ke example.com dulu sebelum checklist. Ini follow-up bernama yang
sudah ada ("evaluate-on-never-navigated-blank-tab Playwright hang") — bukan
temuan baru M71, tapi probe ini membuktikannya ulang.

### 2.3 Checklist eksistensi API — IDENTIK di kedua driver (28 kunci)

| API | Hasil (CDP = BiDi) |
|---|---|
| `typeof XMLHttpRequest` | threw: `XMLHttpRequest is not defined` |
| `typeof WebSocket` | threw: `WebSocket is not defined` |
| `typeof fetch` | `function` |
| `typeof FormData` | threw: `FormData is not defined` |
| `typeof URLSearchParams` | threw: `URLSearchParams is not defined` |
| `typeof Blob` | threw: `Blob is not defined` |
| `typeof FileReader` | threw: `FileReader is not defined` |
| `typeof AbortController` | threw: `AbortController is not defined` |
| `typeof IntersectionObserver` | `function` (subset M67) |
| `typeof ResizeObserver` | threw: `ResizeObserver is not defined` |
| `typeof MutationObserver` | `function` (M23, kontrol) |
| `typeof matchMedia` | threw: `matchMedia is not defined` |
| `typeof crypto` / `crypto.subtle` | threw: `crypto is not defined` / `no-crypto` |
| `typeof localStorage` / `sessionStorage` / `indexedDB` | `object` (M49/M51, kontrol — hijau) |
| `typeof SVGElement` / `typeof ShadowRoot` | `function` (global ada, M67/M54) |
| `typeof window.scrollTo` | `undefined` |
| `typeof Element.prototype.scrollIntoView` | `undefined` |
| `typeof navigator.serviceWorker` | `undefined` |
| `typeof Element.prototype.attachShadow` | `undefined` |
| `typeof div.animate` | `undefined` |
| canvas 2d (`createElement('canvas').getContext('2d')`) | threw: `not a callable function` |
| SVG (`createElementNS('http://www.w3.org/2000/svg','svg')`) | threw: `not a callable function` |
| `CSS.supports('width','calc(1px + 1px)')` | `no-CSS.supports` (global `CSS` tidak ada) |
| iframe `contentDocument` | `present` |

### 2.4 Properti IDL `HTMLAnchorElement.href` undefined (gap a)

Di todomvc.com, untuk semua anchor yang cocok `/react/i`: `a.href` (properti)
adalah `undefined`, sementara `a.getAttribute('href')` bekerja
(`examples/react/dist/`, `examples/react-redux/dist`, dst). Ini yang membuat
langkah contoh TodoMVC di run BiDi mengirim URL `undefined`. Kedua script probe
sudah diperbaiki untuk resolve dari atribut (`new URL(attr, location.href)`).

### 2.5 Konten SSR ada, mount tidak terbukti

Semua situs framework merender konten SSR (innerText: react 8.396, nextjs 4.364,
mdn 8.284 karakter — teks nav/hero/fitur nyata, bukan skeleton kosong). Tapi
angka-angka kecil patut dicurigai: vuejs.org cuma 1.262 karakter dan angular.dev
1.653 karakter untuk homepage yang teksnya jauh lebih banyak — bagian yang
dirender client-side kemungkinan tidak mount. Probe ini tidak bisa membedakan
"SSR saja" dari "ter-hydrate" secara pasti; itu butuh probe interaksi (klik/
ketik/state) di M72+.

## §3. Daftar gap berurutan (yang paling sering memblokir duluan di atas)

Asal tiap gap: **(a)** Web API belum ada di kode Veyra (bisa diimplementasi di
Rust) atau **(b)** kemampuan bahasa JS yang Boa tidak punya. Pemetaan Lightpanda
(LP): `V8 builtin` / `host-implemented` / `tidak ditutup` + kutipan path file di
`github.com/lightpanda-io/browser` (dibaca live 2026-11-11, main @ `e2593a0`,
41.890 stars, AGPL-3.0 — referensi baca saja, DILARANG menyalin kode) atau
`tidak terverifikasi` bila tidak ditemukan. WPT Lightpanda per-suite (riset
pembanding, run 1 Nov 2026): dom 94,2%, cors 90,9%, indexeddb 88,3%, xhr 79,1%,
fetch 70,0%, websockets 69,3%, workers 67,2%, intersection-observer 40,1%,
service-workers 38,9%, streams 32,0%.

| # | Gap (Veyra) | Asal | Lightpanda menutupnya |
|---|---|---|---|
| 1 | **DCL lambat: goto 8–46 dtk (debug Boa tanpa JIT)** — 2 situs timeout 60 dtk di run CDP (todomvc, web-dev); semua situs framework 10–40× waktu curl. Ini yang pertama memblokir. | (b) | `V8 builtin` — JIT + snapshot V8 adalah inti kecepatan LP (klaim 9× vs Chromium; WPT 80% Chrome). Bukan Zig. |
| 2 | **`document.readyState` tidak ada** — langkah `load` gagal 11/11 situs BiDi; script polling `readyState` hang. | (a) | `tidak terverifikasi` — `Document.zig` host-implemented (`src/browser/webapi/Document.zig`), tapi `readyState` spesifik tidak dikonfirmasi di file yang dibaca. |
| 3 | **`XMLHttpRequest` tidak ada** | (a) | `host-implemented` — `src/browser/webapi/net/XMLHttpRequest.zig` (WPT xhr 79,1%). |
| 4 | **`WebSocket` tidak ada** | (a) | `host-implemented` — `src/browser/webapi/net/WebSocket.zig` (libcurl; WPT websockets 69,3%). |
| 5 | **API pendamping fetch tidak ada: `FormData`, `Blob`, `FileReader`, `URLSearchParams`, `AbortController`** | (a) | `host-implemented` (sebagian) — `src/browser/webapi/Blob.zig`, `FileReader.zig`, `AbortController.zig` + `AbortSignal.zig` terkonfirmasi live; `FormData` / `URLSearchParams` file persisnya `tidak terverifikasi`. |
| 6 | **`crypto` / `crypto.subtle` tidak ada** | (a) | `host-implemented` — `src/browser/webapi/Crypto.zig` + `CryptoKey.zig` (1.0.2 tambah Ed25519/X25519/ECDSA WebCrypto). |
| 7 | **Canvas 2d tidak ada** (`getContext` bukan callable) | (a) | `host-implemented` — `src/browser/webapi/canvas/` (direktori terkonfirmasi live; kedalaman `tidak terverifikasi`). |
| 8 | **SVG: `createElementNS` bukan callable** (global `SVGElement` ada, API tidak) | (a) | `host-implemented` — `src/browser/webapi/svg/` (direktori terkonfirmasi live; kedalaman `tidak terverifikasi`). |
| 9 | **`calc()` / `CSS.supports` tidak ada** (global `CSS` tidak ada) | (a) | `host-implemented` — engine CSS ada (`src/browser/css/` + `src/browser/webapi/css/` + `CSS.zig`); `calc()` spesifik `tidak terverifikasi` di file yang dibaca. |
| 10 | **Scrolling tidak ada** (`scrollTo` / `scrollIntoView` undefined) | (a) | `tidak terverifikasi` — LP tanpa layout/paint; perilaku scrolling tidak dikonfirmasi di file yang dibaca. |

Di luar 10 besar (terukur, belum diprioritaskan): `ResizeObserver` tidak ada —
LP `host-implemented` (`ResizeObserver.zig`); `matchMedia` tidak ada — LP
`host-implemented` (riset pembanding: "`@media`/`matchMedia` evaluate", status
README); `attachShadow` tidak ada (global `ShadowRoot` ada) — LP
`host-implemented` (`ShadowRoot.zig`); `serviceWorker` tidak ada — LP
`host-implemented` (`ServiceWorker.zig`, `ServiceWorkerContainer.zig`,
`ServiceWorkerRegistration.zig`; WPT service-workers 38,9%); properti IDL
`a.href` undefined — LP `tidak terverifikasi`; **React TodoMVC tidak mount
diam-diam** (penyebab tidak diketahui — hipotesis di evaluasi §4, bukan gap
yang dipetakan).

Tidak diukur probe ini (batasan lama yang sudah diketahui, bukan temuan baru):
CORS, `@import`, `<base>`, srcset, `document.write`, `style` object, `remove()`,
sticky, overflow-wrap, RTL/bidi, HTTP/3, proxy, iframe/sub-frame, shadow DOM
penuh, OPFS, WASM. Geometri LP sendiri sintetis ("faux-layout", 5 px/node,
`Element.zig:1196` per audit independen) — jadi LP BUKAN referensi untuk gap
layout/paint Veyra; yang bisa dipindahkan darinya adalah daftar permukaan Web
API + pola arsitektur (JS engine + server CDP), bukan kode (AGPL-3.0).

## §4. Yang TIDAK diprobe

Shopee / Tokopedia / TikTok / bank (login + bot wall + CAPTCHA — riset
anti-detect §3). `demo.vercel.store` mati 404 — tidak dipakai, tidak ditebak
penggantinya. Tidak ada situs di balik login/paywall.
