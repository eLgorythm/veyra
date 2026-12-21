# ANTRE-1 — evaluasi M201

## 1. Audit parent

Lihat `docs/M201_PLAN.md`, temuan di `docs/AUDIT_M200.md`.

## 2. Scope & gate

ANTRE-1; gate FIXING sampai High nol.

## 3. Fix diterapkan

- **H2 sandbox iframe**: token diparse (`veyra-core/src/policy.rs`
  `SandboxFlags`), warisan nested = interseksi; tanpa
  `allow-scripts` script halaman frame tidak jalan (init script
  automation tetap jalan — kontrak automation); tanpa
  `allow-same-origin` origin frame opaque (`contentDocument`
  null, storage tak tersedia, origin `"null"`); tanpa
  `allow-forms` submit form frame dibuang. `allow-popups`/
  `allow-top-navigation`/`allow-modals`/`allow-downloads`:
  jalur popups/modals/downloads tidak ada di engine (vakum,
  tercatat §6); top-navigation dari frame belum terukur.
- **H3 header keamanan**: `DocumentPolicy` per dokumen
  (header + meta CSP/referrer). CSP: script-src (inline
  nonce/unsafe-inline, eksternal, module, frame script),
  connect-src (fetch/XHR/WebSocket), frame-src, worker-src,
  style/img-src pada batch subresource + preload header-CSP.
  XFO DENY/SAMEORIGIN + frame-ancestors pada load frame.
  HSTS: simpan dari respons https, upgrade http→https
  (termasuk redirect), max-age=0 menghapus, IP/localhost
  dikecualikan seperti Chrome. Referrer-Policy: Referer
  kini benar-benar dikirim sesuai policy (default
  strict-origin-when-cross-origin). Permissions-Policy:
  clipboard-read/write ditegakkan.
- **H4 mixed content**: konteks request (initiator/kind)
  diplumb ke net client; https→http subresource/fetch/
  frame diblokir sebelum cache dan di tiap hop redirect;
  navigasi top-level GET tetap boleh, form POST downgrade
  diblokir; loopback dikecualikan (potentially trustworthy);
  WebSocket ws: dari dokumen https melempar SecurityError
  (deviasi: browser gagal async, Veyra throw sinkron).
- **H5 SameSite**: Strict/Lax/default-Lax/None ditegakkan
  saat attach cookie (site-for-cookies = initiator);
  `SameSite=None` tanpa Secure ditolak saat set.
- **H9 fetch integrity/keepalive**: metadata SRI
  sha256/384/512 diverifikasi (algoritma terkuat menang,
  metadata tak dikenal fail-closed); keepalive jujur —
  fetch sinkron, body >64 KiB dengan keepalive ditolak
  (tak ada antrian unload/sendBeacon).
- **H10 PNA dasar**: initiator publik → target
  private/loopback diblokir (HTTP + WebSocket); initiator
  privat/same-host lolos. Batas: hostname yang resolve ke
  IP privat (DNS rebinding) tak terlihat resolver hyper.
- **H12 CDP/BiDi**: Host harus loopback, Origin bila ada
  harus loopback (absen = boleh, klien Node sah tak
  mengirim Origin) — HTTP /json/* dan upgrade WS CDP +
  upgrade BiDi, tolak 403. ID tak terduga 128-bit dari
  /dev/urandom: browser_id, token /devtools/page/, CDP
  sessionId, BiDi session id, init-script identifier.
  Tanpa token auth di endpoint BiDi/browser (keputusan
  kompatibilitas; proses lokal yang memalsukan header
  tetap bisa — tercatat §6).
- **H14 init-script scope**: CDP
  addScriptToEvaluateOnNewDocument kini ter-scope target
  sesi (semantik Chrome), owner per sesi/koneksi, remove
  owner-checked, di-prune saat detach/disconnect/target
  destroyed. BiDi preload sudah ter-scope sejak M117.
- **H17 objectId ownership**: objectId frame-tagged
  divalidasi milik target sesi di semua jalur
  (DOM.*/AX dom_ids/ax_ids, DOM.requestNode,
  Runtime.callFunctionOn/getProperties/releaseObject);
  frame argumen tak cocok konteks = error. Sesi worker
  dikecualikan (target-nya worker id).

## 4. Gate & negctl

Gate baru `playwright-antre1.mjs` (CDP) +
`puppeteer-antre1-bidi.mjs` (BiDi), 19 check per-check
runCheck: **19/19 + 19/19** di binary baru.
Negctl (binary M200 `4b624980…`): Playwright **2/19**
(17 diskriminan), BiDi **3/19** (16 diskriminan).
Non-diskriminan jujur: check 9 sandbox-both-token
(kontrol positif, lolos di negctl), check 15 PNA
(negctl pun gagal fetch karena CORS — PNA dibuktikan
unit test `m201_mixed_content_and_pna_policy` + jalur
kode), BiDi check 18 preload-scope (sudah benar sejak
M117, kontrol). Log: `~/workspace/m201-logs-v/gate-*.log`.

## 5. Suite & battery

Binary builder: debug `88e3fc6a…`, release `dcad36e4…`.
Gate antre1 19/19 Playwright + 19/19 BiDi (negctl 2/19 +
3/19, §4). Battery: default **1975/0**, realtext
**1995/0**, nodefault **1975/0**, stub **83/0**, TND
**104/47 set identik kanonis** (diff kosong vs
`m160-logs-v/tnd-expected-failures.txt`), fuzz 2000/0,
M11 hash utuh. Regresi **355/355** (353 + 2 gate baru),
raw **17/17**, Gate3 **23/23**, jscompat **149/0/0 +
6/6**, matrix **221/136** (tak berubah), CDP 95/16,
BiDi 40 (tak berubah).

Catatan jujur perjalanan: battery pertama exit 101 —
8 test websocket fixture origin publik membuka
ws://127.0.0.1 kini benar-benar diblokir PNA (fixture
dipindah ke origin loopback, asersi utuh) + flake lama
`m12_probe`; putaran kedua `fetch_api_forwards_post`
gagal karena default `fetch_request` melewati
`fetch_raw_with_method` untuk GET (kontrak lama
dipulihkan). Keduanya difix, battery final hijau penuh
di atas. Pin flip tercatat: Referer kini dikirim
(sebelumnya tak pernah), CDP browser-level
addScriptToEvaluateOnNewDocument kini error tanpa
target, identifier init-script acak.

## 6. Sisa ANTRE-1

Gate tetap **FIXING**; item berikut belum selesai dan
tetap tercatat (bukan klaim READY):

- H2: allow-popups/top-navigation/modals/downloads vakum
  (jalur engine tak ada / belum terukur); form frame
  allow-forms belum terbukti end-to-end di gate.
- H3: CSP eval/Function/string-timer, style-src inline
  `<style>`/`style=`, font/media/object/base/form-action,
  report-uri/report-to, upgrade-insecure-requests,
  block-all-mixed-content; SRI atribut script/link;
  meta-CSP preload (preload hanya header-CSP);
  Permissions-Policy selain clipboard + delegasi iframe
  `allow`; `document.referrer` + atribut referrerpolicy
  elemen; HSTS preload list + upgrade ws→wss;
  history-traversal kehilangan header policy.
- H4/H10: DNS rebinding hostname→IP privat tak terlihat;
  PNA preflight (Access-Control-Request-Private-Network)
  belum — blokir keras saja; WS mixed throw sinkron.
- H5: site-for-cookies memakai initiator (top_level
  belum diplumb); public-suffix site = aproksimasi
  dua-label terakhir.
- H9: keepalive tanpa antrian unload nyata.
- H12: tanpa token auth BiDi/browser endpoint; target/
  tab/frame/worker numeric ID tetap prediktabel (random
  mematahkan invarian main-frame-id == target-id);
  proses lokal pemalsu header tak tertahan.
- H14: BiDi preload contexts=None lintas sesi selama
  sesi hidup (deviasi lama); CDP browser-level
  Page.addScript kini error tanpa target (semantik
  Chrome, pemutus klien raw lama tercatat).
- H17: sesi worker dikecualikan dari cek kepemilikan.

## 7. Parent verdict

PASS sebagai putaran ANTRE-1, gate tetap FIXING
(2026-12-16 ~03:45 WIB). Parent: sha cocok builder
(debug 88e3fc6a, release dcad36e4), gate 19/19 dua
jalur, negctl 2/17 + 3/16, battery 1975/1995/1975/83,
TND identik, regresi 355/355, raw 17/17, Gate3 23/23,
jscompat 149/0/0+6/6. Catatan jujur: battery default
parent diulang sesudah VM restart dan menimpa log
default pertama (angka akhir dari run ulangan, hijau);
jscompat sempat abort karena sha debug berubah
sesudah battery, rebuild lalu hijau. Sisa ANTRE-1 di
§6 (CSP eval/form-action/style-inline, DNS rebinding,
token auth BiDi, numeric ID, sandbox popups/top-nav,
PNA preflight) — gate FIXING, bukan READY.
