# TESTING GAPS — USULAN TES KOMPATIBILITAS BARU (re-run 7, fase 4)

Audit read-only. **Dokumen ini DAFTAR SAJA — tidak ada tes dibangun,
tidak ada skrip diubah, tidak ada engine disentuh.** Aturan
report-first El (2026-12-02): daftar ini dilaporkan ke El + parent
Veyra dulu; pembangunan hanya setelah disetujui. Preseden re-run 6:
18 tes T-01–T-18 disetujui El, dibangun terverifikasi 31/31.

Audit 2026-12-10. Baseline: re-run 7 fase 1–3 VERIFIED vs M182 —
matrix 204 fitur / VERIFIED 93, automation GREEN 22/22 dua jalur
(recount CDP 92/16, BiDi 39 arms), jscompat 80/0/0 dua jalur +
cross-path 6/6, regresi 258/258, nol temuan engine.

## §0 Metode

1. **Inventaris matrix:** 204 baris — VERIFIED 93, IMPLEMENTED 89,
   PARTIAL 7, NOT_IMPLEMENTED 13, BLOCKED 2. Kandidat utama: baris
   IMPLEMENTED/PARTIAL yang klaimnya belum ditutup satu gate driver,
   dan deviasi Tier 1 yang belum di-pin.
2. **Bahan fase 1–3:** hasil capability/automation/jscompat re-run 7,
   termasuk tabel audit cakupan JS M161–M182 (fase 3) dan deviasi
   Tier 1 (fase 2 §4).
3. **Audit source:** tiap usulan (a) mengutip bukti fitur ADA
   (file + simbol). Fitur tanpa code path masuk kategori (c) gap
   fitur, bukan usulan tes. Temuan audit dicatat di
   `~/workspace/testgaps7-logs-v/findings.md` saat ditemukan —
   termasuk koreksi: `document.createDocumentFragment` ternyata ADA
   sejak M180, berlawanan dengan catatan plan.
4. **Pin deviasi:** mengikuti preseden re-run 6 (sticky=relative,
   `@import` tak di-fetch, dll.), perilaku Tier 1 yang menyimpang
   dari spek diusulkan di-pin apa adanya — bukan diklaim PASS
   sebagai perilaku spek, dan bukan disembunyikan.

---

## (a) Usulan tes baru (20)

Diurutkan per prioritas. Tiap usulan: yang dites, bukti source,
driver, perkiraan check, alasan.

### HIGH

**T-01 — `frameLocator` click/fill/type (Playwright) + frame click
(Puppeteer).**
Yang dites: interaksi input asli ke elemen di dalam iframe
same-origin lewat API standar driver — `page.frameLocator('#f')
.getByRole('button').click()`, `fill` ke input anak, dan padanan
Puppeteer `frame.click`/`frame.type`. Bukti source: frame tree +
`frame.evaluate` terbukti jalan kedua driver (gate M179 16/16);
CDP server membawa `frameId` per frame
(`crates/veyra-devtools/src/server.rs:3438`). Yang belum pernah
dicoba: node→frame mapping di DOM domain untuk input (fase 2 §4).
Driver: CDP + BiDi. Perkiraan: 6–8 check CDP, 4 check BiDi.
Alasan: ini permukaan automation paling standar yang belum
terbukti; skrip Playwright umum memakai frameLocator, bukan
`frame.evaluate`. Kalau gagal, hasilnya temuan jujur untuk
milestone, bukan kegagalan tes.

**T-02 — `document.createDocumentFragment` gate driver.**
Yang dites: buat fragment, appendChild beberapa node, sisipkan ke
dokumen (anak berpindah, fragment kosong sesudahnya),
`querySelector`/`childNodes` di fragment, `instanceof
DocumentFragment`, fragment bersarang. Bukti source:
`crates/veyra-js/src/bindings.rs:6218` (M180) — fitur ADA, hanya
ter-cover Rust test `crates/veyra-js/tests/shadow_dom.rs:112`,
belum ada gate driver dan belum ada baris matrix (H-02). Driver:
CDP + BiDi. Perkiraan: 8 check × 2. Alasan: API DOM dasar yang
dipakai framework di mana-mana; koreksi atas catatan lama "belum
ada" harus dibuktikan di level driver, sekalian baris matrix baru
yang bisa langsung VERIFIED ber-evidence.

**T-03 — Pin `reload()` di `about:blank` (M174 A2).**
Yang dites: `location.reload()` pada halaman `about:blank` —
tidak crash, URL tidak berubah, dokumen tetap bisa di-evaluate;
plus `assign`/`replace` dari `about:blank` ke http. Bukti source:
fallback `reload_with_loader` terimplementasi (eval M174 §A2),
gate `location-hash-reload` check 15 hanya menutup reload di
halaman http tersaji. Driver: CDP + BiDi (tambah check ke gate
yang ada). Perkiraan: 3 check × 2. Alasan: follow-up audit yang
sudah bernama dan sempit; klaim plan D4 saat ini tidak ter-pin
sama sekali.

**T-04 — Pin spek `encode_fragment` (M174 A1) — butuh keputusan.**
Yang dites: `location.hash = "a#b"` menghasilkan `#a#b` (spek
WHATWG: fragment percent-encode set = C0 + spasi `"` `<` `>` `` ` ``;
`#` literal), dan karakter `\ ^ { | } [ ]` tetap literal. Bukti
source: `crates/veyra-core/src/url.rs:363` `encode_fragment`
keep-set-nya meng-encode `#`→`%23` dst.; unit test `url.rs:659`
mem-pin perilaku yang salah itu. **Tes versi spek akan GAGAL di
binary M182.** Dua pilihan untuk El/parent: (i) bangun tes bersama
fix keep-set satu baris (G-11) — direkomendasikan, fix-nya kecil
dan over-encoding terlihat user di URL; atau (ii) pin deviasi apa
adanya seperti preseden re-run 6. Driver: CDP + BiDi.
Perkiraan: 4 check × 2. Alasan: bug diketahui yang terlihat di
permukaan URL; membiarkannya tanpa pin berarti tidak ada yang
menjaga kedua arah.

**T-05 — Twin CDP untuk gate BiDi-only M166–M173.**
Yang dites: versi Playwright/CDP dari gate yang sekarang hanya
BiDi — Headers (M166), X-HTTP-Method* (M168), XHR upload +
ProgressEvent (M169), Request/Response + `fetch(Request)` (M170),
sibling family (M171), worker `navigator` (M172), import-map
`"scopes"` (M173). Bukti source: semua fitur ada dan gate BiDi-nya
hijau di regresi fase 1 (tabel fase 3); asimetri driver adalah
celahnya, bukan fiturnya. Driver: CDP (7 skrip baru meniru gate
BiDi). Perkiraan: total ±60 check. Alasan: target kompatibilitas
adalah skrip Playwright standar; permukaan fetch/DOM baru justru
belum pernah dibuktikan lewat jalur Playwright. Ini batch terbesar
di daftar ini — bisa dipecah per milestone bila El mau bertahap.

**T-06 — Section jscompat baru untuk permukaan M161–M182.**
Yang dites: tambah check ke suite jscompat kedua jalur (sekarang
beku 80 check sejak run 4): Headers/bodyUsed, Request/Response
konstruktor, TextEncoder/TextDecoder round-trip, sibling family,
ErrorEvent/DOMException/reportError, timer throw → onerror,
location.hash, WebSocket binary, import-map scopes, dan check
worker pertama di suite (worker `navigator`). Bukti source: tabel
audit cakupan fase 3 — semua permukaan ter-cover gate milestone,
tidak satu pun ter-cover penuh check jscompat. Driver: CDP + BiDi
(suite yang sama). Perkiraan: 16–20 check × 2 (80 → ±98).
Alasan: jscompat adalah jaring regresi JS lintas-driver; tanpa
section ini, regresi permukaan baru hanya tertangkap gate
milestone satu sisi. Alternatif lebih ramping dari T-05 bila El
memilih satu — T-05 membuktikan jalur Playwright penuh, T-06
menjaga regresi JS-nya.

**T-07 — Pin deviasi shadow DOM: klik input asli, `slotchange`,
`:host`.**
Yang dites (pin apa adanya): `page.click` input asli ke tombol di
dalam shadow root (saat ini tidak mendarat — tidak ada layout/paint
composition, gate M180 mem-pin retargeting via `el.click()`);
`slotchange` tidak ter-fire saat assigned nodes berubah; selector
`:host`/`::slotted` tidak match; `adoptedStyleSheets` tidak ada.
Bukti source: `crates/veyra-js/src/shadow_bindings.rs:18` (module
doc menyatakan ketiadaan itu); `slotchange` hanya nama handler
terdaftar (`bindings.rs:11893`). Driver: CDP + BiDi. Perkiraan:
6 check × 2. Alasan: deviasi Tier 1 terbesar yang belum ter-pin di
level input asli; pin ini yang akan berbalik hijau saat layout
composition dibangun, jadi kemajuannya terukur.

**T-08 — Pin deviasi eligibility bfcache.**
Yang dites (pin apa adanya): halaman `Cache-Control: no-store`,
halaman dengan `unload` handler, dan halaman dengan WebSocket
terbuka — saat ini ketiganya tetap di-parkir dan di-restore
(spek: tidak eligible). Bukti source: eval M181 + fase 2 §4
(eligibility spek penuh deviasi tercatat); gate M181 13/13 tidak
menutup eligibility. Driver: CDP + BiDi. Perkiraan: 6 check × 2.
Alasan: perilaku restore yang menyimpang dari spek adalah yang
paling mungkin mengejutkan skrip standar (state hidup kembali
padahal browser asli reload); pin membuatnya eksplisit dan
terdeteksi bila berubah.

### MEDIUM

**T-09 — Pin `reportError` filename (110) + worker `ErrorEvent`
cancelable (111).**
Yang dites (pin apa adanya): `reportError(e)` menghasilkan
`filename` = URL dokumen (browser: `""`, posisi 0 — eval M175 A2,
gate check 15 hanya mem-pin message + identity); ErrorEvent di
worker global `cancelable: false` (spek global firing: `true` —
eval M175 A3, gate check 21 tidak mem-pin). Bukti source: jalur
`reportError` M175 + worker error path pra-M175
(`worker_bindings.rs`). Driver: CDP + BiDi. Perkiraan: 4 check × 2.
Alasan: dua follow-up audit bernama yang belum ter-pin; pin dulu,
adjudikasi fix-nya urusan milestone (G-06).

**T-10 — Pin deviasi `DOMException`/`ErrorEvent` stringifier (109).**
Yang dites (pin apa adanya): `String(new DOMException("x","AbortError"))`
saat ini `"[object Object]"` (spek: `"AbortError: x"`),
`Object.prototype.toString.call(err)` bukan `"[object
DOMException]"`, ErrorEvent tanpa `Symbol.toStringTag`. Bukti
source: eval M175 A1; tidak ada `toStringTag` untuk kedua
konstruktor di `veyra-js` (Headers punya, `headers.rs:778`).
Driver: CDP + BiDi. Perkiraan: 4 check × 2. Alasan: sama seperti
T-09 — pin sekarang, fix kecilnya (G-06) membalik pin jadi assert
spek. Bisa digabung T-09 jadi satu skrip error-surface.

**T-11 — `MutationObserver` merge rule + transient observers.**
Yang dites: dua registrasi match node yang sama (aturan saat ini:
registrasi pertama menang — matrix limits), `takeRecords` sesudah
mutasi, observer pada node yang dilepas (transient), microtask
delivery ordering terhadap Promise. Bukti source:
`observer.rs` registry + record merge; gate BiDi lama ada, merge
rule belum ter-pin di driver. Driver: CDP + BiDi. Perkiraan:
5 check × 2. Alasan: MutationObserver adalah fondasi
`waitForSelector` dan framework; simplifikasi merge adalah
deviasi yang belum ter-pin.

**T-12 — `outerHTML` setter gate.**
Yang dites: setter mengganti node dengan fragment ter-parse
(konteks parent tag), no-parent no-op, parent Document throw
`NoModificationAllowedError`, serialisasi `innerHTML`/`outerHTML`
round-trip dengan entitas + void element. Bukti source:
`serialize.rs:119/126`, perilaku setter M139; matrix hanya
mengutip `cargo test -p veyra-dom`. Driver: CDP + BiDi.
Perkiraan: 6 check × 2. Alasan: API serialisasi dasar tanpa bukti
level driver.

**T-13 — Event propagation: `composedPath` non-shadow + capture/
once/passive.**
Yang dites: `composedPath()` di pohon biasa (matrix: "not
audited" — padahal M180 membuktikan versi shadow), urutan
capture/target/bubble lintas Document/Window, `once`, `passive`
preventDefault diabaikan, `stopImmediatePropagation`. Bukti
source: `event.rs` + dispatch M121 merged walk; gate
`cdp-dispatch-event` ada tapi sempit. Driver: CDP + BiDi.
Perkiraan: 7 check × 2. Alasan: fondasi event yang klaim matrix-nya
masih "not audited" di satu sisi.

**T-14 — `createElementNS` foreign content (SVG/MathML).**
Yang dites: parse `<svg>`/`<math>` inline — namespace anak,
integration points, `createElementNS` validasi nama/namespace,
serialisasi balik. Bukti source: `names.rs` (M86),
`node.rs:45` `Node::namespace()`; matrix: "HTML-parser
foreign-content not audited". Driver: CDP + BiDi. Perkiraan:
6 check × 2. Alasan: satu-satunya area parser yang dinyatakan
belum diaudit di matrix; situs modern membawa SVG inline di
mana-mana.

**T-15 — Refresh Range/Selection/TreeWalker + pin TreeWalker
filter exception (112).**
Yang dites: `createRange` boundary + `extractContents`,
`getSelection` anchor/focus + `toString`, TreeWalker
`nextNode`/`previousNode` dengan filter — termasuk pin bahwa
exception filter TreeWalker merambat ke pemanggil `nextNode()`
(pengecualian disengaja M176 N1, dashboard Temuan 112), bukan
di-report ke onerror. Bukti source: `range.rs`, `selection.rs`,
`treewalker.rs` (M58 — gate-nya dari era M58). Driver: CDP + BiDi.
Perkiraan: 8 check × 2. Alasan: permukaan lama yang belum disentuh
gate modern, plus satu deviasi bernama yang belum ter-pin.

**T-16 — Storage quota + partisi.**
Yang dites: `localStorage` melewati kuota 5 MiB (perilaku throw
apa), partisi per context/origin, `sessionStorage` per tab.
Bukti source: matrix baris localStorage/sessionStorage (M49,
kuota 5 MiB); gate storage ada, perilaku kuota belum ter-pin.
Driver: CDP + BiDi. Perkiraan: 5 check × 2. Alasan: kuota adalah
klaim matrix tanpa bukti driver; situs yang menabrak kuota adalah
kasus nyata.

**T-17 — Crypto secure-context gating.**
Yang dites: di origin http non-loopback, `crypto.subtle` dan
`randomUUID` tidak tersedia, `getRandomValues` tetap jalan; di
loopback ketiganya jalan. Bukti source: matrix baris crypto
(gating SecureContext); gate `puppeteer-crypto-bidi` ada, sisi
negatif gating belum ter-pin. Driver: BiDi + CDP. Perkiraan:
5 check × 2. Alasan: gating yang salah arah (terlalu longgar)
adalah masalah keamanan, bukan sekadar kompatibilitas.

**T-18 — `navigator.userAgentData.getHighEntropyValues` hints.**
Yang dites: hints dikenal dikembalikan, `formFactors`/`wow64`
diabaikan (pin deviasi follow-up M139), `brands`/`mobile`/
`platform` low-entropy konsisten antara window dan worker (M172).
Bukti source: matrix baris userAgentData; gate followup-m139
12/12 menutup dasarnya. Driver: CDP + BiDi. Perkiraan: 4 check × 2.
Alasan: permukaan fingerprinting yang dibaca skrip deteksi;
deviasinya belum ter-pin.

### LOW (batch refresh permukaan lama)

**T-19 — Batch pin permukaan lama satu skrip per driver.**
`CSS.supports()` + `@supports` + pin ketiadaan `CSS.escape`;
`import.meta.resolve` (ada sejak M135, matrix hanya cargo test);
`Element.style` custom properties `--*` via methods saja (pin
paritas Chrome); `innerText` style-aware vs `textContent`;
`matches`/`closest` dengan selector kompleks; `calc()` Tier 1
batasnya. Bukti source: baris matrix masing-masing IMPLEMENTED
dengan gate lama/cargo saja. Driver: CDP + BiDi. Perkiraan:
12 check × 2. Alasan: menutup klaim IMPLEMENTED lama yang bukti
driver-nya tipis, dalam satu batch murah.

**T-20 — Batch pin timing/paint.**
`requestAnimationFrame` ordering + timestamp monoton,
`performance.now` monoton; Canvas 2D `getImageData` round-trip
piksel + pin `getContext('webgl') === null`; form multipart
submit + submitter + Enter-submit refresh. Bukti source: baris
matrix rAF (M35), Canvas Tier 1, form submission (M66, multipart
Tier 2). Driver: CDP + BiDi. Perkiraan: 10 check × 2. Alasan:
klaim lama era M35–M66 yang belum dibuktikan ulang di binary
sekarang.

---

## (b) Hygiene matrix/doc (8)

Bukan tes; perbaikan catatan supaya audit berikutnya tidak
mengulang temuan yang sama. Tidak mengubah status apa pun tanpa
evidence.

- **H-01 — Header matrix basi.** Audit date 2026-11-21 post-M111,
  "Repo has NO `.git`", driver `puppeteer-core 25.18.1` (sekarang
  25.19.0), build under test M111. Perbarui header ke keadaan
  re-run 7 (204/93, commit `173b6bd`, driver ter-pin sekarang).
- **H-02 — `createDocumentFragment` tidak punya baris matrix.**
  Fitur ada sejak M180 (`bindings.rs:6218`); tambah baris
  IMPLEMENTED sekarang, flip VERIFIED ber-evidence bila T-02
  dibangun dan hijau.
- **H-03 — Baris fetch-companions hanya mengutip gate CDP.**
  URL, URLSearchParams, FormData, Blob, AbortController,
  FileReader mengutip `cdp-fetch-companions` saja, padahal twin
  `puppeteer-fetch-companions-bidi.mjs` ada dan jalan di regresi.
  Perbarui kolom Runnable test.
- **H-04 — Baris fragment basi.** History API: "fragment not
  preserved (VeyraUrl strips it)" dan URL parsing: "fragment is
  stripped and never reaches the loader" — keduanya bertentangan
  dengan M100 (fragment bagian dari VeyraUrl) + M174
  (`location.hash`). Selaraskan teks limits.
- **H-05 — Wording era lama.** GlobalEventHandlers limits masih
  menyebut DEFERRED sandbox M111 padahal M121 merged walk
  menghapus drain; MutationObserver mengutip skrip "NEW" run 1
  (`testcap-sandbox-observer-bidi.mjs`) sebagai bukti utama.
- **H-06 — Duplikasi + versi basi.** CDP Accessibility domain
  limits menyebut "events since M163" dua kali dalam satu sel;
  BiDi network interception mengutip Puppeteer 25.18.1.
- **H-07 — Sitasi gate kabur.** Banyak baris IMPLEMENTED mengutip
  "Gate 1 Mxx scripts" / "Gates Mxx" tanpa nama skrip — tidak
  bisa diverifikasi ulang dari matrix saja. Ganti dengan nama
  skrip persis (inventaris: 322 file di dua client dir).
- **H-08 — Tumpang tindih baris navigasi.** Navigation + history,
  History API, dan bfcache Tier 1 mengklaim permukaan yang
  bertumpuk (back/forward/pushState disebut di tiga baris).
  Konsolidasikan klaim per baris supaya flip VERIFIED kelak tidak
  ambigu.

## (c) Gap fitur — bukan tes (14)

Untuk diputuskan parent/El sebagai milestone; tes menyusul
setelah fiturnya ada. Urutan kasar per dampak ke skrip standar.

- **G-01 — `postMessage` window/frame (23c).** Iframe + frameset
  Tier 1 tanpa postMessage; hanya worker yang punya
  (`worker_bindings.rs`). Penghalang terbesar komunikasi
  parent↔anak untuk situs nyata.
- **G-02 — Shadow DOM Tier 2:** layout/paint composition (klik
  input asli mendarat), CSS scoping/`:host`/`::slotted`,
  `slotchange`, `adoptedStyleSheets`, `delegatesFocus`.
  `shadow_bindings.rs:18` menyatakan ketiadaannya.
- **G-03 — Painting anak iframe/frameset** ke box/cell-nya +
  frameset `target` navigation; border/scrolling/margin frameset
  baru refleksi atribut.
- **G-04 — bfcache eligibility spek penuh** (no-store, unload
  handler, koneksi terbuka memblokir parkir) + scroll
  restoration + cross-tab.
- **G-05 — `document.write` Tier 2** (write selama parse).
  Parkir — membalik arsitektur load; menunggu kata El.
- **G-06 — Perbaikan error-surface kecil:** `DOMException`
  `toString`/`Symbol.toStringTag` + ErrorEvent toStringTag (109),
  worker ErrorEvent `cancelable: true` (111), adjudikasi
  `reportError` filename (110). Pin-nya di T-09/T-10.
- **G-07 — `unhandledrejection`/`PromiseRejectionEvent`.** Nama
  handler terdaftar (`events.rs:61`), dispatch belum ada (M176
  D3: promise job throws di luar scope).
- **G-08 — `structuredClone`** dan **`HashChangeEvent`
  constructor** (hashchange saat ini Event polos + own-properties;
  `runtime.rs:4334`).
- **G-09 — NOT_IMPLEMENTED matrix (13), dikelompokkan:**
  `<base>`, `srcset`, `overflow-wrap`/`break-word`, RTL/bidi
  text, `ResizeObserver`, `blob:` URL/`URL.createObjectURL`,
  service worker, WebAssembly, `ShadowRealm`, HTTP/3 + proxy,
  BiDi `input.setFiles` (+ CDP `DOM.setFileInputFiles` — upload
  file skrip standar), BiDi `network.addDataCollector`.
  (`network.setCacheDisabled` bukan gap — tidak ada di spek BiDi,
  by design.)
- **G-10 — `CSS.escape`** (matrix baris CSS.supports mencatat
  ketiadaannya).
- **G-11 — Fix `encode_fragment` keep-set** ke fragment
  percent-encode set WHATWG (pasangan T-04 pilihan i).
- **G-12 — CDP-only non-matching `FetchPaused` fail-open**
  (deviasi M165; bentuk lama M50).
- **G-13 — Exception BiDi membawa pesan** (N3: `exceptionDetails`
  tanpa message; CDP sudah membawa `exception.description`).
  Limitasi terdokumentasi — naik kelas jadi gap bila El mau
  paritas pesan kedua jalur.
- **G-14 — Template insertion modes** parser (`tree_builder.rs`
  header; baris matrix VERIFIED untuk perilaku saat ini, content
  model `<template>` belum ada).

---

## Ringkasan hitungan

- **(a) Usulan tes baru: 20** (HIGH 8, MEDIUM 10, LOW 2 batch).
  Perkiraan total ±150 check baru kedua driver bila semua dibangun;
  T-05 sendiri ±60.
- **(b) Hygiene: 8.**
- **(c) Gap fitur: 14** (G-09 menampung 13 baris NOT_IMPLEMENTED).

Tidak ada yang dibangun di fase ini. Menunggu persetujuan El —
semua, sebagian (mis. HIGH saja), atau urutan lain.
