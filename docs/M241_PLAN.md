# M241 Plan — refleksi IDL sisa + salah-perilaku mikro + flush scroll
Baseline M240 `75b8ceb`: battery 2154/0, regresi 432/432, gate READY.
Sumber: docs/API_GAP_AUDIT_M240.md tier-1 #1 + #2 + flush scroll #7
(digas El 2026-12-25). Audit terukur: 784/379/40 dari 1.203 cek.

Scope A — sisa refleksi IDL (pola M232/M230, live dua arah ke atribut):
- input: maxLength/minLength/size/autocomplete/accept/list/autofocus/
  capture/dirName/formAction/formMethod/formEnctype/formTarget/
  defaultChecked/indeterminate/valueAsDate/stepUp/stepDown/
  setRangeText/showPicker (showPicker jujur: tanpa UI picker asli,
  perilaku headless yang benar, jangan palsukan dialog).
- textarea: rows/cols/wrap/maxLength/minLength/textLength.
- select: add/namedItem/item/selectedOptions/size/type.
- fieldset: elements/name. form: target/autocomplete/acceptCharset/
  rel/relList. table: border/cellPadding/cellSpacing.
- img: loading/decoding/crossOrigin/referrerPolicy/useMap/isMap/
  fetchPriority/decode (decode promise jujur dari status muat nyata).
- anchor: download/hreflang/rel/target/type/referrerPolicy/ping +
  setter bagian URL (protocol/host/hostname/port/pathname/search/hash)
  benar-benar mengubah href, ter-resolve terhadap base.
Setter harus menulis atribut (bukan expando), getter membaca atribut
dengan default spek. Nilai invalid mengikuti aturan refleksi spek
(clamp/abaikan), bukan throw sembarangan.

Scope B — batch salah-perilaku mikro (semua terukur audit):
- textContent/innerHTML setter null/undefined → "" (bukan "null").
- URL: origin/username/password benar; URL.canParse/parse statics.
- node.baseURI benar; Object.prototype.toString document →
  [object HTMLDocument].
- indexedDB.cmp; MessagePort.onmessageerror;
  location.ancestorOrigins (DOMStringList jujur).
- XHR overrideMimeType + responseXML (parse nyata bila XML, null jujur
  bila bukan).
- window.stop/find/moveTo/resizeTo/event (nilai jujur headless:
  find mengembalikan boolean benar sebatas pencarian teks nyata atau
  false jujur — putuskan dari mekanisme yang ada, laporkan; moveTo/
  resizeTo no-op spek untuk jendela tak bisa digerakkan; event =
  current event selama dispatch, undefined di luar).
- performance.toJSON; String(style.sheet) tidak melempar
  ([object CSSStyleSheet] atau toStringTag yang benar).

Scope C — flush dimensi scroll sinkron:
- scrollHeight/scrollWidth/clientHeight/clientWidth/scrollTop/
  scrollLeft elemen dinamis (appendChild/innerHTML) ikut flush sinkron
  M232: baca sesudah mutasi memberi nilai layout nyata, set scrollTop
  sesudah mutasi tidak hilang. Scroller statis dan window scroll
  tidak boleh regresi (round 7 audit hijau).

Di luar scope eksplisit (tetap antrean berikutnya): ctor global +
instanceof (#3, termasuk getComputedStyle instanceof), DOMParser (#4),
Document batch (#5), Element/Node sisa (#6), :valid/:invalid (#7 sisa),
getComputedStyle completion (#8), customElements (#9), streams (#10).
Jangan palsukan API di luar scope; absen tetap absen.

Gate: 8 cek CDP (Playwright-core) + 8 cek BiDi (Puppeteer-core),
masing-masing mencakup ketiga scope (refleksi dua arah + setter URL
anchor, mikro, flush scroll dinamis), negctl binary M240 harus gagal
mayoritas. Full suites: battery default/realtext/nodefault/stub/TND/
fuzz/M11, regresi, raw, Gate3, jscompat. Dashboard live oleh parent.
Builder tidak commit; parent verifikasi independen + §7 + commit.
