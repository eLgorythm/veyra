# Audit Gap API — Permukaan Umum vs M240

El menggas audit ulang 2026-12-25 sesudah antrean tier-1
audit M231 bersih total di M240. Baseline **M240 `75b8ceb`**,
binary debug sha256 `26e99369…` (cocok
`docs/M240_EVALUATION.md` §7; binary awal di tree sha-nya
beda — sisa swap negctl — jadi di-rebuild
`cargo build --offline` dulu, semua probe dijalankan ulang
di binary terverifikasi). Probe Playwright-core CDP terhadap
fixture lokal saja, tanpa situs eksternal. Audit saja: nol
`.rs`, engine tidak diubah, tidak commit.

Skrip + log mentah: `~/workspace/apigap-m240-logs/`
(`probe-page.js` s.d. `probe7-page.js`, `run-probe*.mjs`,
`results*.json`, `findings.md`, `analysis.txt`). Round 1–4
memakai probe M231 **persis sama** supaya delta terukur per
cek; round 5 perluasan cek perilaku permukaan M232–M240
(168 cek), round 6 isolasi kegagalan ambigu (41 cek),
round 7 isolasi scroll (9 cek). Klasifikasi sama seperti
audit M231: **benar / absen total / salah perilaku**,
terukur dari probe, bukan dari source.

## Angka dan delta vs M231

| Round | Cek | Benar | Absen | Salah perilaku |
|---|---|---|---|---|
| 1 permukaan luas | 1.203 | **784** | **379** | **40** |
| 2 detail tier-1 | 111 | 77 | 7 | 27 |
| 3 fixture statis | 19 | 17 | 0 | 2 |
| 4 layout/scroll | 6 | 6 | 0 | 0 |
| 5 perluasan M232–M240 | 168 | 101 | 15 | 52 |
| 6 isolasi detail | 41 | 9 | 2 | 30 |
| 7 isolasi scroll | 9 | 6 | 0 | 3 |

Round 1 M231 pada probe yang sama: 539 benar / 579 absen /
85 salah (angka mentah `results.json` M231; laporan M231
menulis 1.185 unik 531/569/85 — hitung ulang nama unik
round ini 1.183: 769/374/40, selisihnya duplikat nama di
daftar probe). Transisi per cek round 1, M231 → M240:

- **200 absen → benar** dan **46 salah → benar**: inilah
  panen M232–M240 (matchMedia + flush + IDL inti, metode
  Element + cookie jar, navigator/window/console/
  performance, 17 ctor event + modifier MouseEvent,
  Selection/Range, validasi form, AbortSignal + `{signal}`,
  CSSOM live, canvas2d core) — terkonfirmasi perilaku di
  round 5, bukan cuma `typeof`: rect sinkron sesudah mutasi,
  cookie mengakumulasi tanpa atribut, modifier +
  `getModifierState`, range live menyesuaikan mutasi,
  ValidityState + invalid event, `{signal}` benar-benar
  melepas listener, insertRule/adoptedStyleSheets berefek
  ke computed style, gradient/pattern/drawImage/composite
  melukis piksel yang benar.
- 379 absen tetap, 39 salah tetap, 538 benar tetap.
- **1 benar → salah**: `getComputedStyle instanceof
  CSSStyleDeclaration` — ctor-nya lahir di M239, tapi
  instance computed-style ctor-nya terbaca `Object`, bukan
  instance ctor itu. Kelas yang sama: elemen bukan
  `instanceof EventTarget`, classList/attributes ctor
  `Object`, `String(style.sheet)` melempar TypeError.

Kejujuran angka: round 1 masih memuat permukaan eksotis
(XR, WebCodecs, sensor, ad-auction, PaymentRequest, dll.) —
absen di sana menggelembungkan 379 dan bukan tier-1.
Sebagian "salah" round 5/6 adalah cek batch (satu anggota
absen menggagalkan batch; rinciannya di `got` tiap hasil).
Koreksi probe, bukan temuan: round 5 validasi
(valueMissing/willValidate/setCustomValidity) gagal karena
kontaminasi state antar-cek — round 6 isolasi membuktikan
benar; `UIEvent.view` default `null` memang spek; round 3
`window scrollTo` gagal karena fixture kurang tinggi —
round 7 halaman statis tinggi benar (scrollY=500, event
scroll fire); `form.elements` harap-9 warisan probe M231
(7 yang benar).

DEFERRED, bukan PASS/FAIL: tainting canvas cross-origin
(butuh origin eksternal), perilaku alert/confirm/prompt
saat dipanggil (hanya `typeof` dicek). Absen disengaja
nilai jujur M234 (share, geolocation, mediaDevices,
getBattery, bluetooth, serviceWorker sebagai permukaan
navigator) dicatat apa adanya, bukan dikejar dipalsukan.

## Temuan perilaku terpenting yang masih hidup

1. **Dimensi scroll elemen dinamis tidak flush sinkron.**
   Scroller hasil `appendChild`/`innerHTML`:
   `scrollHeight=0`, set `scrollTop` hilang; benar sesudah
   ~150 ms. Rect/client sudah flush sejak M232, scroll
   belum. Skrip yang mengukur scroll sesudah render dapat 0.
2. **Refleksi IDL form belum tuntas.** Absen: input
   `maxLength/minLength/size/autocomplete/accept/list/
   autofocus/capture/dirName/formAction/formMethod/
   formEnctype/formTarget/defaultChecked/indeterminate/
   valueAsDate/stepUp/stepDown/setRangeText/showPicker`
   (setter `maxLength` jadi expando, atribut tak berubah);
   textarea `rows/cols/wrap/maxLength/minLength/textLength`;
   select `add/namedItem/item/selectedOptions/size/type`;
   fieldset `elements/name`; img `loading/decoding/
   crossOrigin/referrerPolicy/useMap/isMap/fetchPriority/
   decode`; anchor `download/hreflang/rel/target/type/
   referrerPolicy/ping` dan **setter bagian URL no-op**
   (pathname/search/hash/host tidak mengubah href); form
   `target/autocomplete/acceptCharset/rel/relList`; table
   `border/cellPadding/cellSpacing`.
3. **Salah perilaku kecil lama masih hidup, terverifikasi
   ulang:** `textContent`/`innerHTML` null → `"null"`,
   undefined → `"undefined"` (harusnya `""`);
   `URL.origin/username/password` undefined (anchor origin
   sudah benar sejak M232, objek URL belum);
   `URL.canParse/parse` absen; `node.baseURI` undefined;
   `Object.prototype.toString.call(document)` =
   `[object Document]`; `indexedDB.cmp` absen;
   `MessagePort.onmessageerror` absen; `Blob.stream/bytes`
   absen; XHR `overrideMimeType/responseXML` absen;
   `location.ancestorOrigins` absen; Worker dari `blob:`
   ditolak (`only http(s) worker scripts`).
4. **`instanceof`/ctor global putus di banyak titik.**
   Ctor absen walau instance ada: `Text`, `Comment`,
   `CharacterData`, `Attr`, `DOMTokenList`, `NamedNodeMap`,
   `Storage`, `TreeWalker`, `NodeIterator`,
   `ElementInternals`, `IDBFactory/IDBDatabase/
   IDBTransaction/IDBObjectStore/IDBIndex/IDBCursor/
   IDBKeyRange/IDBRequest/IDBOpenDBRequest`, `Cache/
   CacheStorage`, `Animation`, `KeyframeEffect`, `FontFace`,
   `Highlight`, `CSSKeyframesRule/CSSKeyframeRule`,
   `TextMetrics`, `PerformanceObserver`, `ReportingObserver`.
5. **getComputedStyle belum lengkap:** camelCase inti sudah
   benar, sisa undefined `textAlign, zIndex, boxSizing,
   flexDirection, justifyContent, alignItems, gap,
   outlineStyle, pointerEvents, userSelect, whiteSpace,
   wordBreak, transitionProperty, animationName` +
   `length/cssText/parentRule`; pseudo-element `display`
   kosong.
6. **`:valid`/`:invalid` belum dikenal** selector engine
   (SyntaxError unknown pseudo-class) — sisa M237.
7. **Document batch absen:** `compatMode, characterSet,
   charset, contentType, domain, lastModified,
   currentScript, designMode, dir, implementation, fonts,
   fullscreenElement, pointerLockElement,
   pictureInPictureElement, all` + `getElementsByName,
   createEvent, createNodeIterator, createAttribute(NS),
   createCDATASection, createProcessingInstruction,
   adoptNode, importNode, execCommand, queryCommandEnabled/
   Supported, caretRangeFromPoint, caretPositionFromPoint,
   exitFullscreen/PointerLock/PictureInPicture,
   startViewTransition, getAnimations, hasStorageAccess,
   requestStorageAccess`.
8. **Element/Node sisa absen:** `hasAttributes,
   hasChildNodes`, keluarga attribute-node
   (`get/set/removeAttributeNode`) + NS
   (`get/set/has/removeAttributeNS`, `getElementsByTagNameNS`),
   `outerText`, `slot/part/popover`, `animate/getAnimations`,
   `requestFullscreen/requestPointerLock` + pointer capture,
   `show/hide/togglePopover`, `computedStyleMap/
   attributeStyleMap`, `getHTML/setHTMLUnsafe`,
   `classList.supports`, `scrollIntoViewIfNeeded`.
   `attributes` NamedNodeMap: `length` + `getNamedItem` ada,
   `item/setNamedItem/removeNamedItem` absen.
9. **Permukaan umum absen total:** `DOMParser`,
   `customElements`, `Intl`, `EventSource`, streams
   (`ReadableStream/WritableStream/TransformStream/
   TextEncoderStream/TextDecoderStream/CompressionStream`),
   `caches`, `cookieStore`, `SharedWorker`, `Path2D`,
   `OffscreenCanvas`, `createImageBitmap`, `ImageBitmap`,
   `document.fonts`, `window.stop/find/moveTo/resizeTo/
   event`, handler `onsearch/onorientationchange/onopen/
   onloadend/onpointerrawupdate`.
10. **Canvas/media sisa:** ctx `filter, shadow*,
    direction, imageSmoothingQuality, letterSpacing,
    wordSpacing, fontKerning, fontStretch, fontVariantCaps,
    textRendering, createConicGradient, isContextLost,
    getContextAttributes`; canvas `captureStream,
    transferControlToOffscreen`; `toDataURL('image/jpeg')`
    mengembalikan PNG. Media: `buffered, seekable, played,
    seeking, crossOrigin, textTracks, audioTracks,
    videoTracks, fastSeek, setSinkId, sinkId, remote,
    preservesPitch, mediaKeys, requestVideoFrameCallback,
    playsInline, disablePictureInPicture,
    requestPictureInPicture, addTextTrack, defaultMuted`.
    `performance.timing/memory/eventCounts/toJSON` dan
    `console.profile/profileEnd/memory/context` absen.
    Selection `modify/empty`, Range
    `createContextualFragment`, `StaticRange`,
    `getComposedRanges` absen.

## Antrean tier-1 baru, terurut dampak

Urutan = sering disentuh skrip Playwright standar/umum ×
ukuran implementasi. Ukuran: kecil (satu batch pola yang
sudah ada), sedang (subsistem kecil baru / banyak titik),
besar (subsistem baru).

1. **Sisa refleksi IDL form/img/anchor/form/table** —
   sedang. Pola M232/dataset M230 sudah terbukti; ini
   permukaan yang paling sering dibaca skrip form standar
   (`maxLength`, `loading`, `rel/target/download`, setter
   URL anchor, `select.add`, `textarea.rows`). Termasuk
   `stepUp/stepDown/setRangeText/showPicker` dan
   `defaultChecked/indeterminate`.
2. **Batch salah-perilaku mikro** — kecil. textContent/
   innerHTML null→"", URL.origin/username/password +
   `canParse/parse`, `node.baseURI`, `[object HTMLDocument]`,
   `indexedDB.cmp`, `MessagePort.onmessageerror`,
   `location.ancestorOrigins`, XHR `overrideMimeType/
   responseXML`, `window.stop/find/moveTo/resizeTo/event`,
   `performance.toJSON`, `String(sheet)` tidak melempar.
   Semua terukur, semua titik kecil, nol desain baru.
3. **Ekspos ctor global + perbaiki rantai `instanceof`** —
   sedang. Text/Comment/CharacterData/Attr/DOMTokenList/
   NamedNodeMap/Storage/TreeWalker/NodeIterator/
   ElementInternals/IDB*/CSSKeyframesRule/TextMetrics +
   elemen `instanceof EventTarget`, computed-style
   `instanceof CSSStyleDeclaration`, classList/attributes
   ctor benar. Skrip standar dan library mengecek
   `instanceof` di mana-mana; sekarang jawabannya salah
   diam-diam.
4. **`DOMParser`** — kecil–sedang. Sangat umum (parse
   string HTML/XML di skrip dan library); parser HTML
   tulisan sendiri sudah ada, tinggal permukaan + mode XML
   jujur sebatas yang didukung.
5. **Batch Document props + metode murah** — sedang.
   compatMode/characterSet/contentType/domain/lastModified/
   currentScript/designMode/dir/implementation/fonts
   (FontFaceSet dasar)/fullscreen+pointerLock+PiP element
   (null jujur) + getElementsByName/createEvent/
   createNodeIterator/createAttribute(NS)/adoptNode/
   importNode/caretRangeFromPoint/execCommand+queryCommand*
   (jujur sebatas contenteditable dasar M236).
6. **Sisa Element/Node murah** — kecil–sedang.
   hasAttributes/hasChildNodes, attribute-node + NS family,
   getElementsByTagNameNS, outerText, slot/part/popover
   props, classList.supports, NamedNodeMap item/set/remove.
7. **Flush dimensi scroll sinkron + `:valid`/`:invalid`** —
   kecil–sedang. Perilaku, bukan permukaan: scrollHeight/
   scrollTop/scrollWidth elemen dinamis ikut flush M232;
   pseudo validasi menyambung M237 ke style engine.
8. **getComputedStyle completion** — sedang. Sisa camelCase
   + length/cssText/parentRule + pseudo-element berisi.
   Library animasi/layout membaca ini terus-menerus.
9. **`customElements`** — sedang–besar. Web components
   adalah permukaan web modern terbesar yang masih absen
   total; define/get/whenDefined + lifecycle
   connected/disconnected/attributeChanged + upgrade.
   Dampak besar, tapi bukan batch murah — urutan di sini
   karena dampak, ukurannya diakui.
10. **Streams + `Blob.stream/bytes` + `EventSource` +
    Worker `blob:`** — sedang–besar. ReadableStream dasar
    (getReader/cancel/tee) membuka fetch body streaming;
    EventSource pola SSE umum; blob worker pola library
    umum yang sekarang ditolak mentah. Bisa dipecah tiga
    milestone.
11. **`Intl` subset** — besar. NumberFormat/DateTimeFormat/
    Collator/PluralRules/RelativeTimeFormat/ListFormat/
    Segmenter absen total; Boa 0.22 tidak menyediakannya.
    Sangat umum di aplikasi nyata, tapi data locale adalah
    proyek sendiri — subset en/id jujur lebih baik daripada
    absen, jangan palsukan locale lain.
12. **Canvas Tier 2** — sedang. filter/shadow/conic/
    Path2D/createImageBitmap/captureStream +
    imageSmoothingQuality/direction/text state;
    toDataURL JPEG butuh encoder (pisahkan).
13. **Media props batch + `img.decode`** — sedang, nilai
    jujur (buffered/seekable/played TimeRanges kosong yang
    benar, textTracks kosong, playsInline, defaultMuted,
    crossOrigin/referrerPolicy refleksi).
14. **`PerformanceObserver` + performance
    timing/memory/eventCounts** — sedang/kecil.
    Observer-nya subsistem; timing/navigation bisa diisi
    dari data nyata yang sudah dicatat.
15. **WAAPI dasar `animate/getAnimations` + Animation/
    KeyframeEffect ctor** — sedang–besar.
16. **Popover + fullscreen/pointer-lock/pointer-capture
    permukaan** — sedang. Nilai jujur + event; fullscreen
    nyata di headless terbatas.
17. **`caches`/CacheStorage** — sedang. Berguna tanpa
    service worker pun (skrip menguji Cache API), tapi
    prioritas di bawah permukaan DOM.

## Tier 2 pendalaman (sudah ada, belum tuntas)

- CSSOM: grouping nested declarations, `conditionText`
  mutation, @keyframes/@page di cssRules (sekarang len=0),
  serialisasi ejaan author, invalidasi selektif,
  `styleSheets[title]`.
- Selection/Range: `modify`, `empty`,
  `createContextualFragment`, `StaticRange`,
  `getComposedRanges`, rect presisi, mouse-drag selection,
  `execCommand` penuh.
- Canvas: tainting cross-origin (DEFERRED di audit ini),
  encoder JPEG/WebP, radial non-konsentris presisi,
  shaping teks (ligature/kerning/bidi), OffscreenCanvas.
- Validasi: bubble UI reportValidity, validationMessage
  lokal, dirty-flag presisi.
- AbortSignal: clamp timeout, strong-ref `any()`.
- Event: engine dispatch pointer event sendiri,
  coalesced/predicted terisi, `oncompositionstart/onsearch`.

## Fitur besar (di luar tier-1)

WebAssembly, WebGL/WebGL2, service worker (registrasi +
lifecycle + fetch interception), geolocation, mediaDevices/
getUserMedia, RTCPeerConnection, AudioContext/WebAudio,
Notification, PaymentRequest, XR, WebCodecs, sensor,
Bluetooth/USB/HID/Serial, speechSynthesis/recognition,
SharedWorker, XPathEvaluator, `navigation` API,
`scheduler`, cookieStore, reportingObserver. Absen jujur
sekarang; masing-masing proyek sendiri, bukan batch.

## Kontrol benar (sampel round 5)

Flush rect sinkron + matchMedia, IDL inti + offset/client,
metode Element M233 + cookie jar, self/screen/origin/
outer*, EventTarget dispatch, Image/Audio/Option,
DOMMatrix/DOMPoint/DOMRect, navigator bahasa/hardware/
sendBeacon/storage.estimate, console/performance mark-
measure, 17 ctor event + modifier, Selection/Range live,
validasi form (isolasi round 6), AbortSignal statics +
`{signal}` + fetch reject, CSSOM live + adopted, canvas
piksel (arc/gradient/pattern/drawImage/ImageData/
measureText/composite/dash/transform/isPointInPath/
toBlob), window scroll halaman tinggi + event scroll,
scroller statis.
