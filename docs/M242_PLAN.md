# M242 Plan — registry interface per realm + rantai instanceof (1a)
Digas El 2026-12-25 17:58 WIB: "Gas M242 1a registry/instanceof
pakai draf plan itu". Baseline M241 `410fb58` DONE parent-verified
(battery 2157/0, regresi efektif 432/434 — 2 modern-probe timeout
eksternal, gate READY).
Sumber: riset Guin 2026-12-25 (constructor/instanceof/DOMParser)
+ verifikasi independen
research_notes/verifikasi-constructor-instanceof-domparser-guin-2026-12-25.md.
Koreksi framing verifikasi mengikat: registry = pilihan desain
terbukti, bukan mandat spek; tag CSSStyleProperties jangan gate
keras (instanceof CSSStyleDeclaration yang material); yang sudah
benar tidak boleh regresi.

Masalah terukur: el instanceof EventTarget false; getComputedStyle
plain object tidak instanceof apa pun dan tidak live; classList/
attributes global ctor absen (ReferenceError), attributes snapshot,
getNamedItem bukan Attr; global absen Text/Comment/CharacterData/
Attr/DocumentType/DOMTokenList/NamedNodeMap/CSSStyleProperties/
HTMLDocument/IDB* (selain IDBKeyRange); Document illegal padahal
spek constructible.
Sudah benar, jangan regresi: HTML* instanceof (Puppeteer Locator),
Node/Element/HTMLElement illegal, EventTarget constructible,
NodeList/HTMLCollection rantai, DOMStringMap, Range/Selection,
el.style instanceof CSSStyleDeclaration (M239), wrapper identity,
toStringTag sweep.

Scope:
A. Tabel interface deklaratif terpusat per realm: nama → parent →
   constructibility (constructible/illegal/HTMLConstructor),
   menggerakkan interface object + prototype object + rantai parent
   dua-duanya + descriptor (prototype writable:false,
   configurable:false) + @@toStringTag + prototype.constructor.
   Fondasi ad hoc (build_abstract_constructor, HTML_ELEMENT_TABLE,
   refs map, toStringTag sweep) DIMIGRASI ke tabel, bukan greenfield.
   Worker realm ikut tabel sama sebatas globalnya.
B. Rantai lengkap: EventTarget ← Node ← Element/CharacterData/
   DocumentFragment/Attr/DocumentType; CharacterData ← Text/Comment;
   ShadowRoot ← DocumentFragment; HTMLDocument; CSSStyleProperties
   ← CSSStyleDeclaration. Text/Comment constructible (node document
   = dokumen global pemanggil), Document/DocumentFragment/
   EventTarget constructible, sisanya illegal persis tabel
   verifikasi.
C. Global IDB* illegal + IDBKeyRange statics (IndexedDB nyata);
   IDBVersionChangeEvent constructible.
D. Instanceof permukaan hidup: getComputedStyle → CSSStyleProperties
   live readonly (instanceof CSSStyleDeclaration material),
   classList → DOMTokenList, attributes → NamedNodeMap live,
   getNamedItem mengembalikan Attr nyata.
E. Brand check receiver jalur yang disentuh (this palsu →
   TypeError), sebatas permukaan A–D.

Di luar scope eksplisit: DOMParser (1b, keputusan XML terpisah,
jangan XML palsu), BiDi permukaan sisa + emulation, customElements,
streams, Document/Element batch sisa audit M240 (#5/#6) kecuali
tersentuh langsung rantai A–D. Absen tetap absen.

Gate 8 CDP + 8 BiDi: rantai EventTarget/CharacterData,
constructible vs illegal (Document, IDB*), getComputedStyle
instanceof + live, classList/attributes instanceof + Attr nyata,
descriptor prototype, brand TypeError, regresi HTMLInputElement
instanceof, worker realm sebatas globalnya. Negctl binary M241
(a9534dd1) gagal mayoritas. Full suites battery/realtext/
nodefault/stub/TND 104/47/fuzz/M11, regresi, raw, Gate3, jscompat.
Risiko konsolidasi bindings luas: migrasi per kelompok, gate hijau
tiap kelompok, bukan big-bang. Dashboard live parent. Builder
tidak commit; parent verifikasi + §7 + commit.
