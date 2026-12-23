# Audit Gap Testing — Permukaan API Umum vs M231

El minta 2026-12-23. Baseline **M231 `926ba03`**, binary debug,
probe Playwright-core CDP terhadap fixture lokal (tanpa situs
eksternal). Skrip + log mentah: `~/workspace/apigap-audit-logs-v/`
(`probe-page.js` round 1, `probe2/3/4-page.js` detail,
`results*.json`, `findings.md`). Audit saja: nol `.rs`, engine
tidak diubah, tidak commit.

## Angka

| Round | Cek | Benar | Absen | Salah perilaku |
|---|---|---|---|---|
| 1 permukaan luas | 1.203 (1.185 unik) | 531 | 569 | 85 |
| 2 detail tier-1 | 111 | 49 | 21 | 41 |
| 3 fixture statis | 19 | 8 | 0 | 11 |
| 4 layout/scroll | 6 | 3 | 0 | 3 |

Kejujuran angka: round 1 sengaja memuat permukaan eksotis
(PaymentRequest, XR, WebCodecs, sensor, ad-auction, dll.) —
absen di sana menggelembungkan total dan **bukan** tier-1.
Sebagian "salah perilaku" round 1 adalah metode absen yang
dipanggil (`TypeError: not a callable`) — di tabel bawah
diklasifikasi ulang sebagai absen. Satu cek probe keliru
(`form.elements` mengharap 9; 7 yang benar) — bukan temuan.

## Absen total — yang umum disentuh skrip standar

### Window / global
`matchMedia` (+`MediaQueryList`), `self`, `screen`
(+orientation), `origin`, `outerWidth/Height`,
`alert/confirm/prompt/print`, `customElements`, `Intl`,
`EventTarget`, `requestIdleCallback/cancelIdleCallback`,
`visualViewport`, `status`, `event`, `crossOriginIsolated`,
`stop/find/moveTo/resizeTo`, `DOMParser`, `Notification`,
`Image`, `Audio`, `Option`, `ReadableStream/WritableStream/
TransformStream`, `EventSource`, `SharedWorker`,
`OffscreenCanvas`, `Path2D`, `DOMMatrix/DOMPoint`,
`createImageBitmap`, `AudioContext`, `PerformanceObserver`,
`ReportingObserver`, `caches`, `cookieStore`.

Global ctor tidak diekspos walau instance-nya ada: `Text`,
`Comment`, `CharacterData`, `Attr`, `DOMTokenList`,
`NamedNodeMap`, `CSSStyleDeclaration`, `CSSStyleSheet`,
`CSSRule`, `StyleSheet`, `HTMLTemplateElement`, `Storage`,
`ValidityState`, `TreeWalker`, `NodeIterator`,
`CanvasRenderingContext2D`, `IDBFactory/IDBDatabase/
IDBTransaction/IDBObjectStore/IDBIndex/IDBCursor/IDBKeyRange/
IDBRequest`, `Cache/CacheStorage`, `Animation`,
`KeyframeEffect`, `FontFace`, `Highlight`, `ImageData`,
`TextMetrics`, `CanvasGradient/CanvasPattern`, `ShadowRoot`,
`HTMLSlotElement`, `ElementInternals`,
`WebGLRenderingContext/WebGL2RenderingContext`.

### Element / HTMLElement / Node
Properti: `hidden`, `tabIndex`, `lang`, `dir`, `accessKey`,
`draggable`, `contentEditable`, `spellcheck`, `inert`, `slot`,
`part`, `role`, `ariaLabel/ariaHidden/ariaExpanded/
ariaControls/ariaDescribedBy`, `nonce`, `translate`,
`autocapitalize`, `enterKeyHint`, `inputMode`, `popover`,
`outerText`, `clientTop/Left`, `offsetWidth/Height/Top/Left/
Parent`, `node.baseURI`.
Metode: `toggleAttribute`, `getAttributeNames`,
`hasAttributes`, `get/set/removeAttributeNode`,
`get/set/has/removeAttributeNS`, `getElementsByTagNameNS`,
`insertAdjacentHTML/Element/Text`, `before`, `after`,
`replaceChildren`, `replaceWith`, `compareDocumentPosition`,
`hasChildNodes`, `normalize`, `isEqualNode`, `isSameNode`,
`animate`, `getAnimations`, `requestFullscreen`,
`requestPointerLock`, `set/has/releasePointerCapture`,
`show/hide/togglePopover`, `computedStyleMap`,
`attributeStyleMap`, `getHTML`, `setHTMLUnsafe`,
`classList.supports`.

### Document
Properti: `compatMode`, `characterSet`, `charset`,
`contentType`, `domain`, `lastModified`, `currentScript`,
`designMode`, `dir`, `implementation`, `fonts`,
`adoptedStyleSheets`, `fullscreenElement`,
`pointerLockElement`, `pictureInPictureElement`, `all`.
Metode: `getElementsByName`, `getElementsByTagNameNS`,
`createEvent`, `createNodeIterator`, `createAttribute(NS)`,
`createCDATASection`, `createProcessingInstruction`,
`adoptNode`, `importNode`, `execCommand`,
`queryCommandEnabled/Supported`, `caretRangeFromPoint`,
`caretPositionFromPoint`, `exitFullscreen`,
`exitPointerLock`, `exitPictureInPicture`,
`startViewTransition`, `getAnimations`, `hasStorageAccess`,
`requestStorageAccess`.

### Event
Ctor absen: `PointerEvent`, `WheelEvent`, `FocusEvent`,
`DragEvent`, `ClipboardEvent`, `CompositionEvent`, `UIEvent`,
`HashChangeEvent`, `PopStateEvent`, `StorageEvent`,
`CloseEvent`, `AnimationEvent`, `TransitionEvent`,
`BeforeUnloadEvent`, `SubmitEvent`, `FormDataEvent`,
`ToggleEvent`. Handler `on*` absen: pointer*, touch*,
animationend, transitionend, fullscreenchange,
visibilitychange, orientationchange, open, loadend, search,
got/lostpointercapture.

### CSSOM
`style.sheet`, `link.sheet`, `CSSStyleSheet` ctor
(insertRule/deleteRule/replaceSync), `CSSRule` constants,
`document.adoptedStyleSheets`.

### Navigator
`language`, `languages`, `cookieEnabled`,
`hardwareConcurrency`, `deviceMemory`, `appName`,
`appVersion`, `appCodeName`, `product`, `vendor`,
`doNotTrack`, `pdfViewerEnabled`, `webdriver`, `sendBeacon`,
`vibrate`, `share`, `canShare`, `getBattery`, `getGamepads`,
`plugins`, `mimeTypes`, `javaEnabled`, `userActivation`,
`connection`, `storage`, `locks`, `permissions`,
`geolocation`, `mediaDevices`, `serviceWorker`,
`credentials`, `keyboard`, `bluetooth/usb/serial/hid/xr/gpu`,
`wakeLock`, `mediaSession`, `mediaCapabilities`,
`registerProtocolHandler`, `requestMIDIAccess`,
`requestMediaKeySystemAccess`, `getInstalledRelatedApps`.

### Form / input
Refleksi: input `disabled/readOnly/required/min/max/step/
pattern/maxLength/minLength/size/accept/autocomplete/
autofocus/capture/defaultChecked/indeterminate/valueAsNumber/
valueAsDate/tabIndex/accessKey/dirName/formAction/formMethod/
formEnctype/formTarget/formNoValidate`; select
`selectedIndex/length/name/disabled/required`; option
`text/index/defaultSelected/disabled`; button
`type/disabled/name/value/form`; textarea `rows/cols/wrap/
maxLength/minLength/textLength/readOnly/required`; img
`alt/width/height/loading/decoding/crossOrigin/
referrerPolicy/useMap/isMap/fetchPriority`; anchor
`protocol/host/hostname/port/pathname/search/hash/origin/
text/target/rel/download/hreflang/type/referrerPolicy/ping`;
form `target/noValidate/autocomplete/acceptCharset/rel/
relList`; `details.open`; `template.content`; table
`border/cellPadding/cellSpacing`.
Validasi absen total: `validity`, `validationMessage`,
`willValidate`, `checkValidity`, `reportValidity` (form +
input), `setCustomValidity`, `stepUp/stepDown`,
`setRangeText`, `showPicker`.

### Selection / Range
`sel.type/direction/removeRange/collapseToStart/
collapseToEnd/extend/containsNode/deleteFromDocument/modify/
empty`; `range.detach/compareBoundaryPoints/comparePoint/
intersectsNode/isPointInRange/createContextualFragment`.

### Fetch / XHR / storage / misc
`AbortSignal.abort/timeout/any` (statics), `Blob.stream/
bytes`, `FileReader.readAsBinaryString`,
`XMLHttpRequest.overrideMimeType/responseXML`,
`TextEncoderStream/TextDecoderStream`, `indexedDB.cmp`,
`MessagePort.onmessageerror`, `location.ancestorOrigins`,
`URL.canParse`, `performance.mark/measure/getEntries/
getEntriesByType/getEntriesByName/clearMarks/clearMeasures/
navigation/timing/memory`, `console.trace/dir/dirxml/table/
group/groupEnd/groupCollapsed/count/countReset/assert/clear/
profile/profileEnd/memory`.

### Canvas / media
Ctx2d absen: `strokeRect, arc, arcTo, rect, roundRect,
ellipse, bezierCurveTo, quadraticCurveTo, clip, transform,
setTransform, resetTransform, getTransform, drawImage,
createLinearGradient, createRadialGradient,
createConicGradient, createPattern, measureText, fillText,
strokeText, putImageData, createImageData, setLineDash,
getLineDash, isPointInPath, isPointInStroke, reset` + state
`lineWidth, lineCap, lineJoin, miterLimit, lineDashOffset,
font, textAlign, textBaseline, direction, globalAlpha,
globalCompositeOperation, imageSmoothingEnabled/Quality,
shadowBlur/Color/OffsetX/OffsetY, filter, canvas,
letterSpacing, wordSpacing, fontKerning, textRendering`.
Canvas: `toBlob, captureStream, transferControlToOffscreen`.
Media: `defaultMuted, buffered, seekable, played, seeking,
crossOrigin, textTracks, audioTracks, videoTracks, fastSeek,
setSinkId, sinkId, disableRemotePlayback, remote,
preservesPitch, mediaKeys, setMediaKeys,
requestVideoFrameCallback, cancelVideoFrameCallback,
getVideoPlaybackQuality, playsInline,
disablePictureInPicture, requestPictureInPicture,
addTextTrack`.

## Ada tapi salah perilaku (terukur)

1. **Layout tidak flush sinkron**: sesudah `innerHTML`/
   `appendChild`, `getBoundingClientRect()` = 0×0 dan
   `clientWidth` = 0; tetap 0 sesudah 2×`requestAnimationFrame`;
   baru benar ~100 ms kemudian. Fixture statis benar
   (rect 784×54,4; elementFromPoint tepat; scrollTop set
   bekerja; window.scrollTo halaman tinggi bekerja).
2. **`document.cookie`**: awal `undefined` (harusnya `""`);
   set mengganti, bukan mengakumulasi; getter mengembalikan
   atribut: sesudah `x=1; path=/` lalu `y=2; path=/` hasilnya
   `"y=2; path=/"`.
3. **getComputedStyle camelCase kosong**: `getPropertyValue`
   benar (`display="block"`, `color="#000000"`,
   `font-size="16px"`) tapi `cs.color/fontSize/fontFamily/
   marginTop/width/height/position/backgroundColor/lineHeight/
   overflow/boxSizing/…` = `undefined`; `cs.length` dan
   `cs.cssText` undefined; arg pseudo-element menghasilkan
   nilai kosong. `display` pada `<p>` hasil innerHTML terbaca
   `"inline"` (statis `"block"`).
4. **MouseEvent modifier hilang**: `ctrlKey/shiftKey/altKey/
   metaKey/movementX/movementY/offsetX/offsetY/pageX/pageY`
   undefined, `getModifierState` absen — padahal
   KeyboardEvent modifier lengkap.
5. **`addEventListener` opsi `{signal}` diabaikan**: listener
   tetap fire sesudah `controller.abort()`.
6. **`textContent`/`innerHTML` = null** menjadi string
   `"null"` (undefined → `"undefined"`), harusnya `""`.
7. **`new URL(...).origin` dan `.username` undefined**
   (bagian lain benar, searchParams bekerja).
8. **`Object.prototype.toString.call(document)`** =
   `[object Document]`, harusnya `[object HTMLDocument]`.
9. **Worker dari `blob:` ditolak** (`only http(s) worker
   scripts are supported (M120 Tier 1)`) — deviasi dikenal,
   dicatat ulang karena pola blob-worker umum di skrip standar.

## Benar sebagai kontrol (sampel, 531 ok round 1)

Dataset + input.dataset (M230), classList penuh,
closest/matches, cloneNode deep/shallow, contains,
attachShadow/shadowRoot, focus/blur/click, querySelectorAll
statis, getElementsByClassName live, createElementNS SVG,
createTreeWalker, Event/CustomEvent/KeyboardEvent/
MessageEvent/ErrorEvent/InputEvent, once/capture/
stopImmediatePropagation/composedPath, style
setProperty/getPropertyValue/removeProperty/cssText/custom
property, `CSS.supports/escape`, location/history pushState/
replaceState/scrollRestoration, URL/URLSearchParams,
localStorage/sessionStorage (termasuk property access),
form.elements + namedItem, select value, dialog
showModal/close/returnValue, MutationObserver/
IntersectionObserver/ResizeObserver callback,
BroadcastChannel, MessageChannel, indexedDB open/put/get,
fetch `blob:`, Response/Headers/FormData/Blob/File,
crypto.randomUUID/getRandomValues/subtle.digest,
structuredClone (Date/Map/Set/BigInt/circular/typed array/
ArrayBuffer/RegExp/Blob), getSelection addRange/toString,
Range selectNodeContents/cloneContents/deleteContents,
canvas getContext('2d') + fillRect + toDataURL PNG,
navigator.userAgent/platform/onLine/maxTouchPoints/clipboard/
userAgentData, performance.now/timeOrigin, rAF timestamp,
geometry statis (rect/client/scroll/elementFromPoint).

## Kandidat tier-1 murah, terurut

Urutan = sering disentuh skrip standar × implementasi kecil.

1. **`window.matchMedia` + MediaQueryList** — absen total,
   sangat umum (responsive check, prefers-color-scheme);
   mesin media query sudah ada (@media/@container M223/M228).
2. **Batch refleksi IDL atribut** (hidden/tabIndex/lang/dir/
   accessKey/draggable/contentEditable/spellcheck/inert/role/
   aria*/slot/part/popover + input/select/option/button/
   textarea/img/anchor/form/details/template di atas) — pola
   dataset M230, murni reflection ke atribut; anchor URL parts
   bisa pakai parser URL yang ada.
3. **Batch metode Element/Node murah**: toggleAttribute,
   getAttributeNames, hasAttributes, insertAdjacentHTML/
   Element/Text, before/after/replaceChildren/replaceWith,
   compareDocumentPosition, hasChildNodes, normalize,
   isEqualNode/isSameNode, attribute-node + NS family.
4. **`offset*` + `clientTop/Left`** — data layout sudah ada
   (rect/client/scroll terbukti), tinggal ekspos.
5. **Flush layout sinkron** pada query geometri sesudah mutasi
   DOM — perilaku, bukan permukaan; skrip yang mengukur
   sesudah render dapat 0 sekarang.
6. **`document.cookie` jar benar** + batch properti document
   murah (compatMode, characterSet, contentType, domain,
   lastModified, currentScript, designMode, implementation,
   fullscreen/pointerLock/pictureInPictureElement + exit*,
   fonts, adoptedStyleSheets).
7. **Batch navigator murah**: language/languages,
   cookieEnabled, hardwareConcurrency, appName/appVersion/
   product/vendor, doNotTrack, pdfViewerEnabled, webdriver,
   sendBeacon, vibrate, share/canShare, getBattery,
   getGamepads, plugins/mimeTypes, javaEnabled,
   userActivation, connection, storage.estimate/persist,
   locks, permissions.query.
8. **Batch global window murah**: self, screen+orientation,
   origin, outerWidth/Height, alert/confirm/prompt/print,
   requestIdleCallback, visualViewport, status,
   crossOriginIsolated, EventTarget ctor, Image/Audio/Option
   ctor, DOMMatrix/DOMPoint/DOMRect (Rect sudah ada? —
   DOMRect tidak di daftar absen round 2, DOMMatrix/Point
   absen), console batch, performance.mark/measure/
   getEntries*.
9. **Batch ctor event** (Pointer/Wheel/Focus/Drag/Clipboard/
   Composition/UI/HashChange/PopState/Storage/Close/
   Animation/Transition/BeforeUnload/Submit/FormData/Toggle)
   + MouseEvent modifier/getModifierState/movement/offset/
   page + handler on* pointer/touch/animation/transition/
   fullscreen/visibility.
10. **Validasi form**: validity/ValidityState,
    validationMessage, willValidate, checkValidity/
    reportValidity, setCustomValidity, stepUp/stepDown,
    valueAsNumber/valueAsDate, setRangeText.
11. **CSSOM**: `el.sheet`/`link.sheet`, CSSStyleSheet ctor +
    insertRule/deleteRule/replaceSync, CSSRule constants,
    getComputedStyle camelCase + length/cssText.
12. **Selection/Range pelengkap** + `createContextualFragment`.
13. **AbortSignal statics + opsi {signal} dihormati**,
    Blob.stream/bytes, XHR overrideMimeType/responseXML,
    EventSource, streams (Readable/Writable/Transform).
14. **Canvas2d pelengkap** (arc/gradients/measureText/
    fillText/drawImage/transforms/lineDash/state) + toBlob;
    media props batch.
15. **Ekspos global ctor** yang instance-nya sudah ada
    (Text/Comment/DOMTokenList/NamedNodeMap/
    CSSStyleDeclaration/Storage/IDB*/Cache*/Animation/dll.) —
    `instanceof` skrip standar bergantung ini.
16. Perbaikan kecil: textContent/innerHTML null → "",
    URL.origin/username, indexedDB.cmp,
    MessagePort.onmessageerror, [object HTMLDocument],
    document.createEvent/createNodeIterator/adoptNode/
    importNode/execCommand, DOMParser.

Di luar tier-1 (absen, besar/eksotis): customElements,
Intl, WebAssembly, WebGL, serviceWorker, geolocation,
mediaDevices, RTCPeerConnection, AudioContext, Notification,
PaymentRequest, XR, WebCodecs, sensor, Bluetooth/USB/HID/
Serial, speechSynthesis, caches (sedang), cookieStore.
