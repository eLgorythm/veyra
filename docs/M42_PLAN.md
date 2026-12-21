# M42 — `browser.createUserContext`: isolasi cookie/storage per konteks

Status: **DONE — SELESAI & terverifikasi mandiri 2026-11-09.** Plan ini ditulis parent sesudah audit repo
penuh + audit source driver (bukan dari klaim agent).
Implementasi oleh subagent sesudah El mengetuk "Gas"; verifikasi
mandiri oleh parent (pola M21–M41).

## §1. Goal

M40 membangun `Target.createBrowserContext` MINIMAL: id `ctx-N`
nyata, target di-tag + di-route, tapi konteks berbagi engine —
**TANPA isolasi cookie/storage**. M41 menutup lubang JS per-tab,
tapi jar cookie masih SATU per engine: cookie yang di-set di
konteks A ikut terkirim di navigasi konteks B. M42 membuat
konteks browser menjadi isolasi yang nyata:

- tiap konteks punya **cookie jar sendiri** + **HTTP cache
  sendiri** (dipilih per request lewat id konteks);
- CDP `Storage.getCookies` / `setCookies` / `clearCookies`
  per `browserContextId` (yang dipakai driver Playwright
  untuk `context.cookies()` / `addCookies` /
  `clearCookies` / `storageState`);
- `Target.createBrowserContext` / `disposeBrowserContext` /
  `getBrowserContexts` pindah ke engine sebagai sumber
  kebenaran tunggal (server berhenti minting lokal);
- BiDi `browser.createUserContext` / `removeUserContext` /
  `getUserContexts` + `browsingContext.create {userContext}`
  + modul `storage.getCookies` / `setCookie` /
  `deleteCookies` (yang dipakai Puppeteer BiDi).

Yang M42 TIDAK bangun: `localStorage` / `sessionStorage` /
IndexedDB — ketiganya TIDAK ADA di Veyra (M7), jadi
`storageState` yang membawa `origins` tetap gagal secara
jujur di script restore driver (lihat §2.5 dan §8).

## §2. Audit (semua diverifikasi parent dari source)

### §2.1 Playwright 1.65.0, jalur Chromium (coreBundle.js)

- `doCreateNewContext` (offset 2023912): kirim
  `Target.createBrowserContext {disposeOnDetach: true,
  proxyServer, proxyBypassList}` — `proxyServer` hanya
  ada bila user mengisi opsi `proxy`. Lalu
  `context.initialize()`.
- `CRBrowserContext.initialize()` (offset 2031111):
  `super.initialize()` + `Browser.setDownloadBehavior`
  (SUDAH di-arm Veyra sejak M21, vacuous `{}` —
  itulah kenapa `newContext` M40 lolos). Tidak ada
  panggilan CDP lain saat init.
- `close()` (offset 2038964): kirim
  `Target.disposeBrowserContext {browserContextId}`
  (hanya bila konteks punya id — konteks default tidak
  punya, jalurnya "close-browser").
- `getBrowserContexts`: **0 hit** — Playwright TIDAK
  pernah memanggilnya (konteks dilacak client-side).
- `doGetCookies` (offset 2032535): kirim
  `Storage.getCookies {browserContextId}`, map field
  (`name, value, domain, path, expires, httpOnly,
  secure, sameSite ?? "Lax"`), lalu `filterCookies`
  client-side.
- `addCookies`: kirim `Storage.setCookies {cookies:
  rewriteCookies(cookies).map(toChromiumCookie),
  browserContextId}`.
- `doClearCookies` (offset 2034341): kirim
  `Storage.clearCookies {browserContextId}`.
- `clearCookies(options)` dengan filter (offset
  2599031): TIDAK memanggil `clearCookies` — melainkan
  `addCookies(cookiesToExpire.map(c => ({...c,
  expires: 0})))`. Jadi `setCookies` HARUS
  memperlakukan `expires: 0` sebagai penghapus cookie
  (nama/domain/path yang sama).
- `rewriteCookies` (offset 567240): assert client-side —
  cookie punya EITHER `url` OR (`domain` DAN `path`);
  `url` + `domain` → assert, `url` + `path` →
  assert; `expires` hanya -1 atau positif (0 dipakai
  untuk hapus, lihat atas). Dengan `url`: `domain` =
  hostname URL (host-only), `path` = path URL sampai
  '/' terakhir + 1 (aturan default-path, SAMA dengan
  `default_path` Veyra), `secure` = (https:).
  `url` tidak boleh `about:blank` / `data:`.
- `filterCookies` / `cookieMatchesURL` / `domainMatches`
  (offset 564741): filter client-side — Veyra cukup
  mengembalikan SEMUA cookie konteks. `domainMatches`
  mengharapkan domain cookie punya awalan "." untuk
  pencocokan subdomain — konvensi Chrome: `getCookies`
  mengembalikan domain DENGAN "." untuk cookie domain,
  tanpa "." untuk host-only.
- `setStorageState(progress, state, mode)` (offset
  2611399): mode `"initial"` TIDAK clear dulu; lalu
  `addCookies(state.cookies)` → `Storage.setCookies`;
  `origins` (localStorage/dll) di-restore lewat page
  + `frame.evaluateExpression` dengan `StorageScript`
  — **butuh `localStorage` di engine**. Tanpa itu,
  restore melempar dan `newContext({storageState
  origins})` gagal dengan "Error setting storage
  state". Jujur, bukan bug Veyra — Veyra tidak
  mengklaim `localStorage`.
- `storageState()` read (offset 2608996): cookies via
  `doGetCookies`; origins hanya dikunjungi bila
  `this._origins` tak kosong — dan `_origins` hanya
  terisi sesudah set dengan origins BERHASIL. Karena
  set-origins gagal di Veyra, read selalu
  `{cookies, origins: []}`. Aman.
- `browser.newContext({storageState})` (API layer):
  SELALU memanggil `setStorageState(..., "initial")`
  sesudah `doCreateNewContext` — bahkan bila
  `storageState` undefined (maka no-op: tidak ada
  cookie, tidak ada origins). Jadi tanpa storageState,
  tidak ada panggilan CDP tambahan.

### §2.2 Puppeteer-core 25.16.0, jalur BiDi

- `Browser.createUserContext` (core/Browser.js:256):
  kirim `browser.createUserContext {proxy?}` —
  `proxy` hanya bila `proxyServer` di-set — lalu
  `browser.setDownloadBehavior` HANYA bila policy
  allow/deny (default: tidak dikirim). Balasan
  `{userContext}`.
- `UserContext.getCookies` (core/UserContext.js:153):
  kirim `storage.getCookies {partition: {type:
  "storageKey", userContext, sourceOrigin}}`.
- `UserContext.setCookie` (core/UserContext.js:164):
  kirim `storage.setCookie {cookie, partition}`.
- `UserContext.close` → `browser.removeUserContext
  {userContext}`.
- `Browser.getUserContexts` (core/Browser.js:159):
  kirim `browser.getUserContexts {}` → balasan
  `{userContexts: [{userContext}]}`.
- Kode error `no such user context` ADA di spek BiDi
  (chromium-bidi generated protocol:
  `NoSuchUserContext: 'no such user context'`).
  Veyra `protocol.rs` BELUM mendefinisikannya —
  harus ditambah.
- Puppeteer BiDi TIDAK punya jalur `clearCookies` di
  25.16.0 (tidak ada hit di `BrowserContext.js` /
  `UserContext.js`) — `storage.deleteCookies` tetap
  dibangun karena spek mendefinisikannya dan itu
  pasangan alami `clearCookies` CDP.

### §2.3 Repo: di mana state yang harus diisolasi

1. **Cookie jar**: SATU `CookieJar` di dalam
   `HyperClient` (`crates/veyra-net/src/client.rs:414`,
   dipakai di loop fetch `:531` `header_for` dan
   `:566` `store`). Semua fetch — navigasi
   (`fetch_raw`, engine-api lib.rs:1996), loader
   (`fetch_raw` / `fetch_raw_with_headers`,
   loader.rs:318,382), hook `fetch()` — melewati
   SATU jar yang sama.
2. **HTTP cache**: SATU `MemoryCache` key URL saja
   (`cache.rs:85,124`) di dalam `HyperClient` yang
   sama. Body yang di-cache di konteks A bisa
   disajikan ke konteks B — bocor bila body
   dipersonalisasi cookie. Harus dipartisi juga.
   (Respons cache TIDAK me-store ulang Set-Cookie —
   early-return sebelum loop store — jadi tidak ada
   jalur bocor kedua di situ.)
3. **CookieJar API hari ini** (`cookies.rs`): hanya
   `store(set_cookie, url)`, `header_for(url)`,
   `count()`, `clear()`. TIDAK ADA: enumerasi
   cookie, insert lewat field eksplisit, dan field
   `http_only` — atribut `HttpOnly` DIABAIKAN saat
   parse (`("httponly", _) => {}`), jadi `getCookies`
   hari ini tidak bisa melaporkan `httpOnly` dengan
   jujur. Ketiganya harus ditambah (§3.3).
4. **ImageCache** (`veyra-resource/src/cache.rs:15`):
   key URL saja, decoded image dibagi semua tab.
   **fetched_sheets / script_sources**
   (engine-api lib.rs:213,216): key URL saja.
   Keduanya memo dari fetch yang memakai cookie —
   harus dipartisi per konteks (§3.4).
5. **Konteks hari ini hanya ada di server CDP**
   (`ServerState.browser_contexts` +
   `next_browser_context_id`, server.rs:1236–1300):
   engine TIDAK TAHU konteks ada. `Target.createTarget`
   memvalidasi `browserContextId` di server (unknown
   → error). `Tab.browser_context_id` ada sejak M40
   dan **immutable** (hanya di-set di
   `Tab::new_in_context`, tab.rs:42) — hook fetch()
   boleh capture id konteks saat setup.
6. **BiDi hari ini**: `browser.getUserContexts`
   HARDCODED `[{"userContext": "default"}]`
   (dispatch.rs:86); `browsingContext.create`
   menolak `userContext` != "default" dengan
   `no such browsing context` (dispatch.rs:790);
   `context_info` (getTree) HARDCODED
   `"userContext": "default"` (dispatch.rs:351);
   `TargetInfo` SUDAH membawa `browser_context_id`
   (actor.rs:926–940).
7. **`HttpClient` trait** (`client.rs:195`): 5
   method fetch (`fetch`, `fetch_no_cache`,
   `fetch_raw`, `fetch_with_headers`,
   `fetch_raw_with_headers`) + `config`,
   `cache_stats`, `cookie_count`, `clear_data`.
   SEMUA varian HyperClient bermuara ke SATU
   `fetch_with_cache(url, use_cache, raw,
   headers)`. Implementor lain: `NullClient`,
   `CountingClient` (engine-api tests/js.rs:42),
   `StubClient` (veyra-cli resource_fuzz.rs:104),
   `CannedClient` (veyra-resource loader.rs:706).
8. **`Engine::clear_data`** (lib.rs:2329): clear
   client (cache+jar) + image_cache +
   fetched_sheets/script_sources + records.
   Semantiknya "clear semua" — dipertahankan:
   dengan partisi, clear tetap mengosongkan SEMUA
   konteks.
9. **`Browser.setDownloadBehavior`** SUDAH di-arm
   vacuous (server.rs:1569). **Proxy**: arm
   `createBrowserContext` hari ini menerima +
   MENGABAIKAN `proxyServer` diam-diam — dengan
   M42 itu jadi error jujur (§3.5).

## §3. Desain

### §3.1 Registry konteks milik engine

`Engine` mendapat registry konteks — SATU sumber
kebenaran untuk CDP dan BiDi:

- field: `browser_contexts: HashSet<String>` +
  `next_context_id: u64`; konteks `"default"`
  dibuat di `Engine::new`.
- `create_browser_context() -> String` — mint
  `ctx-N`, daftarkan, kembalikan id.
- `dispose_browser_context(id) -> Result<(), String>`
  — `"default"` → error; unknown → error;
  tutup semua tab di konteks itu (lewat
  `Engine::close_tab`, jadi runtime ikut mati —
  M41) lalu buang jar + cache konteks itu.
- `list_browser_contexts() -> Vec<String>` —
  `["default", "ctx-1", ...]` urutan pembuatan.
- `context_exists(id) -> bool`.
- Server CDP BERHENTI minting/validasi lokal:
  `ServerState.browser_contexts` +
  `next_browser_context_id` DIHAPUS; arm
  `createBrowserContext` / `disposeBrowserContext` /
  `getBrowserContexts` mendelegasi ke actor.
  Validasi `browserContextId` di `Target.createTarget`
  PINDAH ke actor arm `CreateTarget` (satu choke
  point untuk CDP + BiDi); arm server membuang
  cek lokalnya dan mengandalkan error actor.

### §3.2 Jar + cache per konteks (desain A2)

`HttpClient` trait: kelima method fetch mendapat
parameter `context: &str` (posisi pertama):
`fetch(ctx, url)`, `fetch_no_cache(ctx, url)`,
`fetch_raw(ctx, url)`, `fetch_with_headers(ctx,
url, headers)`, `fetch_raw_with_headers(ctx, url,
headers)`. `HyperClient` menyimpan
`HashMap<String, CookieJar>` + `HashMap<String,
MemoryCache>` di state-nya, dibuat lazy per
konteks saat pertama dipakai. `fetch_with_cache`
memilih jar + cache dari `context` yang
diterima. `cookie_count()` / `cache_stats()`
menjumlahkan semua konteks (didokumentasikan).
`clear_data()` mengosongkan semua konteks.
`NullClient` / `CannedClient` / `CountingClient`
/ `StubClient` mengabaikan parameter itu.

DITOLAK (dicatat, bukan dibangun):
- `set_context()` stateful di trait — lupa
  set/reset = bocor lintas konteks; persis kelas
  bug yang M42 ada untuk membunuh.
- Swap jar di engine sebelum/sesudah tiap fetch —
  dua hal harus di-swap (jar + cache) dan client
  memegang state basi antar request.

### §3.3 API baru `CookieJar` (veyra-net cookies.rs)

- Field baru `Cookie.http_only: bool`; parse
  `HttpOnly` di `parse_set_cookie` (hari ini
  diabaikan).
- `CookieJar::list() -> Vec<CookieView>` — clone
  semua field: name, value, domain,
  host_only, path, expires, secure, http_only,
  same_site.
- `CookieJar::set(CookieInput)` — insert lewat
  field eksplisit (name, value, domain:
  Option<String>, host_only: bool, path: String,
  expires: Option<SystemTime>, secure: bool,
  http_only: bool, same_site: Option<String>).
  Aturan penggantian sama seperti `store()`:
  nama/domain/path yang sama diganti; `expires`
  di masa lalu → HAPUS cookie yang sama
  (nama/domain/path) — ini yang dipakai penghapus
  `expires: 0` dari driver.
- Serialisasi CDP (di engine/devtools, bukan di
  veyra-net): domain cookie (`host_only == false`)
  dikirim DENGAN awalan "." (konvensi Chrome yang
  dibutuhkan `domainMatches` driver); host-only
  tanpa ".". `expires`: -1 untuk session, kalau
  tidak detik epoch. `size` = len(name) +
  len(value) byte. `sameSite`: nilai tersimpan
  dinormalisasi ke `Strict`/`Lax`/`None`
  (case-insensitive); bila tidak ada → `"Lax"`
  (fallback yang dipakai driver sendiri).
- Serialisasi BiDi (`storage.Cookie`): field yang
  sama, tapi `sameSite` huruf kecil
  (`"strict"`/`"lax"`/`"none"`), dan `expiry`
  DIHILANGKAN untuk session cookie (opsional di
  spek); `size` sama.

### §3.4 Plumbing engine

- `Engine::active_context_id() -> String` —
  `browser_context_id` tab aktif.
- Navigasi (`navigate_network` → `fetch_raw`)
  memakai konteks tab aktif. `ResourceRequest`
  mendapat field `context_id: String`; loader
  meneruskannya ke client. `fetch_api(url,
  headers)` loader mendapat parameter konteks;
  hook `fetch()` JS (dipasang per-tab di
  `setup_js_for`) meng-capture id konteks tab itu
  (immutable — invarian §2.3 butir 5, tulis di
  komentar kode).
- `ImageCache` key menjadi `(context, url)`;
  `entries_for(ctx)` untuk paint engine (hanya
  gambar konteks aktif yang dikirim ke
  `set_images`); `clear()` tetap mengosongkan
  semua.
- `fetched_sheets` / `script_sources` key menjadi
  `(context, url)`; read site memakai konteks
  tab aktif.
- `Engine::clear_data` tidak berubah makna.
- Method engine baru (dipakai actor):
  `cookies_for_context(ctx) -> Result<Vec<CookieView>, String>`,
  `set_cookies_for_context(ctx, Vec<CookieInput>) -> Result<(), String>`,
  `clear_cookies_for_context(ctx) -> Result<(), String>`
  — unknown context → error (registry §3.1).

### §3.5 CDP: arm Storage + perubahan arm Target

- `Storage.getCookies {browserContextId?}` —
  absent → `"default"`; unknown → -32602.
  Balasan `{cookies: [...]}` (§3.3).
- `Storage.setCookies {cookies, browserContextId?}`
  — validasi per §3.7; balasan `{success: true}`.
- `Storage.clearCookies {browserContextId?}` —
  kosongkan jar konteks itu; balasan `{}`.
- `Target.createBrowserContext` — delegasi ke
  actor; `proxyServer` non-empty → -32602
  `"proxyServer is not supported"` (fail-closed
  yang jujur; Veyra tidak punya proxy —
  sebelumnya diabaikan diam-diam, itu bohong).
  `proxyBypassList` tanpa `proxyServer`
  diabaikan (tidak berpengaruh).
- `Target.disposeBrowserContext` — delegasi ke
  actor (default/unknown → error seperti hari
  ini; tab yang tak bisa ditutup → konteks tetap
  terdaftar + error, seperti hari ini).
- `Target.getBrowserContexts` — delegasi ke
  actor.
- `Target.createTarget` — validasi pindah ke
  actor (§3.1).

### §3.6 BiDi: browser + storage

- `browser.createUserContext {proxy?}` —
  `proxy` non-empty → error `invalid argument`
  (tanpa proxy di Veyra); balasan
  `{userContext: "<id>"}` (id `ctx-N` yang sama
  dengan CDP — satu registry).
- `browser.removeUserContext {userContext}` —
  delegasi dispose; unknown → error baru
  `no such user context` (tambah konstanta di
  `protocol.rs`).
- `browser.getUserContexts` — daftar dari
  engine (bukan hardcoded default).
- `browsingContext.create {userContext}` —
  teruskan ke `create_target` dengan validasi
  registry; unknown → `no such user context`
  (hari ini `no such browsing context` — kode
  yang salah, diperbaiki).
- `browsingContext.getTree`: `context_info`
  memakai `info.browser_context_id` (bukan
  hardcoded `"default"`).
- `storage.getCookies {partition: {type:
  "storageKey", userContext, sourceOrigin?}}` —
  `userContext` absent → `"default"`; unknown →
  `no such user context`; `sourceOrigin` terisi
  → error `unsupported operation` (Veyra tidak
  punya partitioned cookies). Balasan
  `{cookies: [...]}` (§3.3).
- `storage.setCookie {cookie, partition}` —
  validasi sama seperti CDP (§3.7, tanpa `url`:
  BiDi `PartialCookie` tidak punya `url` —
  `domain` wajib; bila absent → error).
  Balasan `{}`.
- `storage.deleteCookies {partition, filter?}` —
  tanpa `filter` → kosongkan jar partisi itu;
  dengan `filter` (name/domain/path bila ada)
  → hapus yang cocok saja. Balasan `{}`.

### §3.7 Validasi `setCookies` CDP

Per cookie (atomic: satu tidak valid → -32602,
tidak ada yang di-set — pilihan Veyra, dicatat
sebagai deviasi: Chrome men-set yang valid +
`success: false`):

- `name` non-empty, `value` ada (boleh string
  kosong).
- Tepat satu dari `url` / `domain`: keduanya →
  error; tidak ada → error; `url` + `path` →
  error (sesuai assert driver).
- `url`: harus parse, bukan `about:blank` /
  `data:`; domain = host URL (host-only), path =
  default-path, `secure` = (https:) — persis
  `rewriteCookies`.
- `domain`: cookie domain (`host_only = false`),
  path default `"/"` bila absent.
- `expires`: absent / -1 → session; 0 → hapus;
  positif → detik epoch.
- `sameSite` bila ada harus `Strict`/`Lax`/`None`
  (case-insensitive).
- `partitionKey` bila ada → error (tidak ada
  partitioned cookies di Veyra).

### §3.8 Tidak berubah

- `HttpClient` selain 5 method fetch + map
  internal: `config`, `cache_stats`,
  `cookie_count`, `clear_data` (makna jumlah /
  clear-semua, didokumentasikan).
- `init_scripts` tetap global (deviasi M21).
- `Emulation.setTouchEmulationEnabled` tetap
  per-target (M41) — ortogonal dengan konteks.
- CLI `veyra js` / `veyra composite` / `veyra js`
  single-tab: konteks `"default"` selalu ada,
  nol perubahan call-site di luar plumbing §3.4.
- Matching jar M6 tidak diubah (domain-suffix,
  path-prefix polos, `SameSite` disimpan tapi
  tidak ditegakkan — deviasi yang sudah dicatat).

## §4. Tes

- `crates/veyra-net/tests/cookies.rs` (baru) +
  unit di `cookies.rs`: `list` mengembalikan
  semua field incl. `httpOnly` yang dulu
  diabaikan; `set` mengganti sama nama/domain/
  path; `set` dengan expires lampau menghapus;
  serialisasi domain "." vs host-only (diuji di
  engine/devtools, bukan di veyra-net).
- `crates/veyra-net/tests/client.rs` +N:
  dua konteks lewat client langsung — fetch
  `/set` di ctx A tidak terkirim di ctx B
  (server fixture membedakan lewat header
  `Cookie`); cache terpartisi — URL yang sama
  mengembalikan body berbeda per konteks
  (fixture membedakan lewat `Cookie`).
- `crates/veyra-engine-api/tests/contexts.rs`
  (baru, ≥12): create/dispose/list (id `ctx-N`,
  default tak bisa di-dispose, unknown error);
  isolasi cookie lewat navigasi (`/set` →
  `/echo` per konteks); `cookies_for` /
  `set_cookies_for` / `clear_cookies_for`
  (incl. `expires: 0` hapus, `url` vs `domain`,
  `url`+`domain` error); memo image/sheet
  terpartisi (URL sama, body beda per konteks);
  `clear_data` mengosongkan semua konteks;
  `createTarget` di konteks unknown error.
- `crates/veyra-devtools/tests/integration.rs`
  +N: Storage.getCookies/setCookies/clearCookies
  (incl. absent → default, unknown → -32602,
  proxy error, `success: true`, `expires: 0`
  hapus, `url`+`domain` error); Target
  create/dispose/getBrowserContexts lewat actor;
  createTarget unknown error.
- `crates/veyra-bidi/tests/` +N: browser
  create/remove/getUserContexts;
  browsingContext.create dengan userContext
  (incl. unknown → `no such user context`);
  storage.getCookies/setCookie/deleteCookies;
  getTree `userContext` per konteks.
- TIDAK ADA tes lama yang boleh berubah makna;
  tes yang memanggil method fetch trait harus
  di-update signature-nya saja (mechanical).
  Tes lama yang gagal = regresi.

## §5. Gates

Semua gate BARU (plan ini). Gate lama TIDAK
diubah.

### Gate 1 — `playwright-contexts.mjs` (Playwright over CDP)

Dua konteks A dan B + konteks default:
- `newContext()` A dan B; tiap konteks `goto`
  `/set?c=A` (fixture `Set-Cookie: session=A`,
  lalu `/echo` mengembalikan header `Cookie`
  yang diterima) — A membaca `session=A`, B
  membaca `session=B`, default membaca kosong.
- `context.cookies()` per konteks hanya
  menunjukkan cookie konteks itu.
- `context.addCookies([{name: "seed", value:
  "x", url: fixture}])` di A — terlihat di
  `A.cookies()` dan di `/echo` A, tidak di B.
- `context.clearCookies()` di A — A kosong,
  B utuh.
- `browser.newContext({storageState:
  {cookies: [{name: "ss", value: "1", domain:
  "127.0.0.1", path: "/"}]}})` — konteks baru
  membaca `ss=1` di `/echo` (cookies-only
  state; TANPA origins).
- `context.storageState()` mengembalikan
  cookies konteks itu.
- `context.close()` B — `browser.contexts()`
  menyusut, page B tertutup.
- Print `{"ok":true}`, exit 0.

### Gate 2 — `cdp-contexts.mjs` (raw CDP)

- `Target.createBrowserContext` → id `ctx-N`;
  `Target.createTarget {browserContextId}` →
  navigasi `/set`; `Storage.getCookies` konteks
  itu menunjukkan cookie; `getCookies` default
  kosong.
- `Storage.setCookies` dengan `url` → terlihat
  di konteks itu saja; `expires: 0` menghapus.
- `proxyServer: "http://127.0.0.1:1"` di
  createBrowserContext → error.
- `Storage.getCookies` konteks unknown → error.
- `Target.disposeBrowserContext` → `getCookies`
  konteks itu error; `getBrowserContexts` tak
  lagi mencantumkannya.
- Print `{"ok":true}`, exit 0.

### Gate 3 — `puppeteer-contexts-bidi.mjs` (Puppeteer over BiDi)

- `browser.createBrowserContext()` → page →
  `goto /set` → `browserContext.cookies()`
  menunjukkan cookie; konteks default kosong.
- `browserContext.setCookie(...)` via API →
  terlihat di `cookies()`.
- `browserContext.close()` →
  `browser.getUserContexts()` (lewat
  `browser.browserContexts()`? — Puppeteer
  `browser.browserContexts()` memanggil
  `getUserContexts`) menyusut.
- Print `{"ok":true}`, exit 0.

### Regresi

- Semua 7 Gate 1 lama (dom-mo, stable, click,
  keyboard, network, touch, multitab) +
  semua 17 Gate 2 lama (16 + multitab)
  byte-identik vs M41.
- Baterai ≥ baseline pasca-M41 (default 810,
  real-text 830, no-default 810, paint 40,
  bidi 28, devtools 101, stub 9) + tes baru.

## §6. Dokumen

- BARU `docs/CONTEXT_ISOLATION_EVALUATION.md`
  (§7 = verifikasi parent).
- `DEVTOOLS_EVALUATION.md` §3.22,
  `ENGINE_DECISIONS.md` §51,
  `ARCHITECTURE.md` §3.47, `ROADMAP.md`,
  `COMPATIBILITY.md` (baris Storage domain +
  baris BiDi browser/storage + catatan
  localStorage).
- `M42_DECISION_BRIEF.md` TIDAK ADA — pilihan
  sudah dibuat El ("Gas M42 — createUserContext").

## §7. Kriteria DONE

- Gate 1 + Gate 2 + Gate 3 hijau.
- Regresi byte-identik.
- Tes baru hijau; baterai ≥ baseline + tes baru.
- Fuzz 2000/2000, 0 panics (release).
- Hash M11 identik.
- Biaya: tidak ada pengukuran berat baru —
  jar/cache lazy per konteks (kosong sampai
  fetch pertama); laporkan sebagai angka bila
  ada (jumlah konteks × ukuran jar kosong
  diabaikan).
- Tidak ada server nyasar.

## §8. Di luar scope

- `localStorage` / `sessionStorage` /
  IndexedDB — API Web tersendiri, bukan bagian
  dari isolasi konteks. Konsekuensi yang
  dicatat: `storageState` dengan `origins`
  gagal secara jujur (restore script driver
  melempar `ReferenceError: localStorage is not
  defined`); `context.storageState()` read
  tetap mengembalikan `{cookies, origins: []}`.
- Geolocation / permissions / extra HTTP
  headers / offline / HTTP credentials —
  method CDP lain yang diterapkan on-demand,
  bukan saat pembuatan konteks.
- Proxy — error, bukan implementasi.
- Service Workers (tidak ada di Veyra).
- `Network.getCookies` — driver tidak
  memakainya.
- Init script per-konteks (tetap global).
- Throttling timer tab latar (deviasi M41).

## §9. Risiko

1. Perubahan trait `HttpClient` lebar tapi
   mekanis (5 implementor + fake di tes) —
   satu signature terlewat = compile error,
   bukan bug diam-diam.
2. Hook `fetch()` meng-capture id konteks saat
   setup — invarian "tab tidak pernah ganti
   konteks" sudah diverifikasi (§2.3 butir 5);
   bila suatu hari tab bisa pindah konteks,
   capture ini basi — tulis invarian di komentar
   kode.
3. Validasi `createTarget` pindah server →
   actor: server TIDAK BOLEH menyimpan cek
   keduanya (drift). Satu choke point.
4. `cache_stats()` / `cookie_count()` berubah
   makna jadi jumlah-semua-konteks — tes yang
   assert angka eksak harus dicek satu per satu.
5. Atomicitas `setCookies` (-32602, tidak ada
   yang di-set) adalah pilihan Veyra, BUKAN
   perilaku Chrome yang terverifikasi (Chrome
   men-set yang valid + `success: false`) —
   dicatat sebagai deviasi.
6. `storage.deleteCookies` filter — spek punya
   `filter` (name/value/domain/path); bangun
   subset yang dibuktikan gate (name/domain/path).
7. `Browser.setDownloadBehavior` SUDAH vacuous
   — jangan sentuh; BiDi `browser.setDownloadBehavior`
   hanya dikirim bila policy allow/deny
   (bukan default) — tetap `unknown method`
   sampai ada milestone download.
