# Audit Gap API — Permukaan Umum vs M246 (M247)

El menggas audit ulang 2026-12-26 sesudah M241–M246.
Baseline **M246 `b633ba9`**, binary debug sha256
`3791e243…` terverifikasi cocok sebelum probe (tanpa
rebuild). Probe Playwright-core CDP terhadap fixture lokal
saja, tanpa situs eksternal. Audit saja: nol `.rs`, engine
tidak diubah, tidak commit.

Skrip + log mentah: `~/workspace/apigap-m246-logs/`.
Round 1–7 memakai probe audit M240 **persis sama** (salinan,
hanya path output diganti) supaya delta terukur per cek;
round 8 perluasan perilaku permukaan M241–M246 (57 cek);
round 9 isolasi kegagalan ambigu (12 cek). Klasifikasi sama:
**benar / absen total / salah perilaku**, terukur dari
probe, bukan dari source. BiDi M245 adalah permukaan
protokol, bukan page API — tidak diprobe di sini; statusnya
48/69 command + 24/24 event dari gate M245, emulation gap
protokol terbesar, antrean terpisah.

## Angka dan delta vs M240

| Round | Cek | Benar | Absen | Salah perilaku |
|---|---|---|---|---|
| 1 permukaan luas | 1.203 | **893** | **291** | **19** |
| 2 detail tier-1 | 111 | 90 | 3 | 18 |
| 3 fixture statis | 19 | 18 | 0 | 1 |
| 4 layout/scroll | 6 | 6 | 0 | 0 |
| 5 perluasan M232–M240 | 168 | 128 | 5 | 35 |
| 6 isolasi detail | 41 | 29 | 0 | 12 |
| 7 isolasi scroll | 9 | 9 | 0 | 0 |
| 8 perluasan M241–M246 | 57 | 53 | 0 | 4 |
| 9 isolasi M246 | 12 | — | — | 12 detail |

Round 1: **893/1.203 = 74,2% benar** mentah; hitung ulang
nama unik **877/1.183 = 74,1%** (M240: 784/379/40 mentah,
769/374/40 unik = 65,2%/65,0%). Transisi per cek round 1,
M240 → M246:

- **87 absen → benar** dan **22 salah → benar**: panen
  M241–M246 — refleksi IDL sisa + mikro + flush scroll,
  registry/instanceof, DOMParser, batch Document/Element +
  NS + responseXML. Terkonfirmasi perilaku di round 8
  (53/57), bukan cuma `typeof`: setter URL anchor mengubah
  href, scroll dinamis flush sinkron, rantai instanceof
  penuh termasuk computed-style/classList/attributes,
  DOMParser XML namespace + parsererror tanpa throw,
  getElementsByName/TagNameNS live, execCommand jujur,
  responseXML XML/overrideMimeType/gagal=null.
- 291 absen tetap, 18 salah tetap, 784 benar tetap.
- **1 absen → salah**: `classList.supports()` sekarang
  melempar TypeError. Isolasi round 9 + spek DOM:
  DOMTokenList tanpa supported tokens memang wajib
  melempar TypeError — perilaku engine **benar spek**,
  ekspektasi probe yang salah. Bukan regresi.
- **Nol benar → salah.** Tidak ada regresi permukaan.

Kejujuran angka: round 1 masih memuat permukaan eksotis
(XR, WebCodecs, sensor, PaymentRequest, dll.) — absen di
sana menggelembungkan 291 dan bukan tier-1; 145 absen
kategori window + 64 navigator sebagian besar kelas itu.
Koreksi probe, bukan temuan: `form.elements` harap-9
warisan probe lama (fixture ini 4, benar); validasi round 5
gagal kontaminasi state — round 9 isolasi benar penuh
(valueMissing/willValidate/customError/disabled);
`UIEvent.view` default null memang spek; scrollTo fixture
pendek round 3 artefak, round 7 halaman statis tinggi
benar. DEFERRED bukan PASS/FAIL: tainting canvas
cross-origin, perilaku dialog saat dipanggil. Absen
disengaja nilai jujur (share, geolocation, mediaDevices,
getBattery, bluetooth, serviceWorker navigator) dicatat
apa adanya.

## Temuan perilaku terpenting yang masih hidup

1. **Empat lubang kecil di permukaan M241–M246 sendiri**
   (round 8/9 isolasi): `select.remove(index)` no-op
   (length tetap 2); `createEvent` tanpa
   `initEvent/initMouseEvent` (undefined — legacy init
   belum ada); `outerText` setter no-op (getter benar);
   `a.relList` undefined (refleksi `rel` ada, token list
   absen, jadi `relList.supports` ikut putus). Plus
   `MouseEvent` view yang diteruskan tidak dipertahankan
   (`view` terbaca bukan window).
2. **`customElements` absen total** — permukaan web modern
   terbesar yang masih kosong: define/get/whenDefined +
   lifecycle + upgrade semua undefined.
3. **Streams/EventSource/Worker blob:** ReadableStream/
   WritableStream/TransformStream/TextEncoderStream absen,
   `Blob.stream/bytes` absen, EventSource absen, Worker
   dari `blob:` ditolak mentah.
4. **`Intl` absen total** (NumberFormat/DateTimeFormat/
   Collator/PluralRules/RelativeTimeFormat/ListFormat/
   Segmenter) — Boa 0.22 tidak menyediakannya.
5. **`:valid`/`:invalid` belum dikenal** selector engine
   (SyntaxError unknown pseudo-class) — sisa M237, dan
   **getComputedStyle belum lengkap**: undefined
   textAlign, zIndex, boxSizing, flexDirection,
   justifyContent, alignItems, gap, outlineStyle,
   pointerEvents, userSelect, whiteSpace, wordBreak,
   transitionProperty, animationName; length ada (31),
   cssText string, parentRule belum; pseudo-element
   display kosong.
6. **Canvas Tier 2:** ctx filter/shadow*/direction/
   imageSmoothingQuality/letterSpacing/wordSpacing/
   fontKerning/fontStretch/fontVariantCaps/textRendering/
   createConicGradient absen; canvas captureStream/
   transferControlToOffscreen absen; Path2D/OffscreenCanvas/
   createImageBitmap/TextMetrics absen; toDataURL jpeg
   mengembalikan PNG; getContext webgl/webgl2 null jujur.
7. **Media batch:** buffered/seekable/played/seeking/
   crossOrigin/textTracks/audioTracks/videoTracks/fastSeek/
   setSinkId/sinkId/remote/playsInline/
   disablePictureInPicture/requestPictureInPicture/
   addTextTrack/defaultMuted absen; TimeRanges absen.
8. **Sisa permukaan murah:** document.charset (alias
   characterSet), createCDATASection,
   createProcessingInstruction, caretPositionFromPoint,
   startViewTransition, getAnimations (document+element),
   hasStorageAccess/requestStorageAccess, animate,
   requestFullscreen/requestPointerLock + pointer capture,
   computedStyleMap/attributeStyleMap, getHTML/
   setHTMLUnsafe, scrollIntoViewIfNeeded; ctor Storage/
   TreeWalker/ElementInternals/Cache/CacheStorage/
   Animation/KeyframeEffect/Highlight/CSSKeyframesRule/
   PerformanceObserver/ReportingObserver absen walau
   sebagian instance ada; handler onsearch/
   onorientationchange/onopen/onloadend/onpointerrawupdate/
   oncompositionstart absen; Selection modify/empty,
   Range createContextualFragment, StaticRange,
   getComposedRanges absen; @keyframes di cssRules len=0;
   performance timing/memory/eventCounts absen;
   console profile/profileEnd/memory/context absen;
   navigator.share/canShare undefined (absen jujur M234,
   dicatat bukan dikejar).
9. **scrollTo sesudah spacer dinamis:** round 9
   appendChild spacer 3000px lalu scrollTo(0,500) →
   scrollY=0; halaman statis tinggi benar (round 7).
   Flush dimensi dokumen untuk scroll jendela belum
   mengikuti flush elemen M241 — perlu isolasi lanjutan
   sebelum disebut bug pasti.

## Antrean tier-1 baru, terurut dampak

Urutan = sering disentuh skrip Playwright standar/umum ×
ukuran implementasi.

0. **Emulation BiDi** — protokol, antrean terpisah dari
   page API ini; gap protokol terbesar (13/14), riset Guin
   2026-12-26 menunggu verifikasi. Urutan di sini hanya
   penanda, bukan hasil probe.
1. **Batch perbaikan kecil M241–M246 + sisa murah** —
   kecil. select.remove, initEvent/initMouseEvent,
   outerText setter, relList, MouseEvent view, charset,
   createCDATASection/ProcessingInstruction,
   caretPositionFromPoint, Storage/TreeWalker ctor,
   handler on* sisa. Semua terukur di audit ini, nol
   desain baru.
2. **`customElements`** — sedang–besar. define/get/
   whenDefined + lifecycle connected/disconnected/
   attributeChanged + upgrade di atas registry M242.
   Dampak absen-total terbesar di page API.
3. **`:valid`/`:invalid` + getComputedStyle completion**
   — kecil–sedang. Pseudo validasi menyambung M237 ke
   style engine; sisa camelCase + parentRule +
   pseudo-element berisi dibaca library layout terus.
4. **Streams + Blob.stream/bytes + EventSource + Worker
   blob:** — sedang–besar, bisa dipecah tiga. ReadableStream
   dasar membuka fetch body streaming.
5. **`Intl` subset en/id jujur** — besar. Data locale
   proyek sendiri; jangan palsukan locale lain.
6. **Canvas Tier 2** — sedang. filter/shadow/conic/
   Path2D/createImageBitmap/captureStream + text state;
   encoder JPEG pisahkan.
7. **Media props batch** — sedang, nilai jujur TimeRanges
   kosong yang benar + refleksi.
8. **WAAPI dasar animate/getAnimations + Animation/
   KeyframeEffect** — sedang–besar.
9. **PerformanceObserver + timing/memory/eventCounts**
   — sedang/kecil.
10. **caches/CacheStorage** — sedang, berguna tanpa
    service worker.
11. **Popover/fullscreen/pointer-lock permukaan penuh**
    — sedang; refleksi + popover dasar sudah M246, sisa
    requestFullscreen/pointer capture/top-layer.

## Tier 2 pendalaman (sudah ada, belum tuntas)

- CSSOM: @keyframes/@page di cssRules, grouping,
  serialisasi ejaan author.
- Selection/Range: modify/empty/createContextualFragment/
  StaticRange/getComposedRanges, mouse-drag selection.
- Canvas: tainting cross-origin (DEFERRED), encoder
  JPEG/WebP, shaping teks, OffscreenCanvas.
- FontFaceSet: fetch @font-face webfont (check() sekarang
  font sistem saja).
- Popover: light-dismiss/top-layer; execCommand undo;
  NodeIterator REJECT subtree; caret pemetaan teks.

## Fitur besar (di luar tier-1)

WebAssembly, WebGL/WebGL2, service worker, geolocation,
mediaDevices/getUserMedia, RTCPeerConnection, WebAudio,
Notification, PaymentRequest, XR, WebCodecs, sensor,
Bluetooth/USB/HID/Serial, speech, SharedWorker,
XPathEvaluator, navigation API, scheduler, cookieStore.
Absen jujur sekarang; masing-masing proyek sendiri.

## Kontrol benar (sampel round 8)

IDL form/img/anchor + setter URL, mikro null/URL/baseURI/
HTMLDocument/cmp/ancestorOrigins, flush scroll dinamis,
instanceof penuh, DOMParser HTML/XML/parsererror,
file-picker shape, Document batch, NS family live,
execCommand jujur, responseXML tiga jalur.
