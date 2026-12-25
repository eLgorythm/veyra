# M243 Plan — DOMParser 1b
Digas El 2026-12-25 21:08 WIB. Baseline M242 `45e05c7` DONE
parent-verified (battery 2160/0, regresi efektif 433/436, gate
READY; known-fast 53,6/50ms diterima El, follow-up optimasi
install tercatat terpisah — bukan scope milestone ini).
Sumber: riset Guin 2026-12-25 + verifikasi independen §6
(research_notes/verifikasi-constructor-instanceof-domparser-guin-2026-12-25.md):
HTML Standard §8.5.1, tepat 5 tipe enum, dokumen baru content
type=type, origin+URL warisi relevantDocument, encoding UTF-8,
scripting disabled, tanpa browsing context/resource loading,
XML error tidak throw melainkan dokumen parsererror namespace
http://www.mozilla.org/newlayout/xml/parsererror.xml, primary
interface Document untuk semua tipe (bukan XMLDocument).

Scope:
A. Global DOMParser constructible lewat registry M242 (baris tabel
   baru, descriptor/toStringTag/prototype.constructor benar),
   parseFromString(string, type) brand-checked. Tipe di luar 5
   enum (text/html, text/xml, application/xml,
   application/xhtml+xml, image/svg+xml) → TypeError WebIDL.
B. text/html: parse penuh parser HTML tulisan sendiri ke dokumen
   inert baru — script tidak dieksekusi, resource tidak dimuat,
   dokumen tidak terhubung browsing context. contentType
   "text/html", URL/origin warisi dokumen pemanggil, encoding
   UTF-8, node hasil instanceof rantai M242 benar, querySelector/
   textContent/innerHTML bekerja, adopsi node ke dokumen utama
   (appendChild/importNode jalur yang ada) tidak rusak.
C. Empat tipe XML: parser XML subset jujur tulisan sendiri —
   elemen + atribut (quote tunggal/ganda), teks, CDATA, komentar,
   processing instruction, deklarasi XML, DOCTYPE dilewati jujur
   (tanpa DTD internal entity expansion; entity tak dikenal =
   error), namespace dasar (xmlns/xmlns:prefix, prefix/localName/
   namespaceURI benar, unbound prefix = error), entity predefined
   + referensi numerik desimal/heksa, well-formedness ditegakkan
   (tag tak cocok, atribut duplikat, teks di luar root, root
   ganda, karakter ilegal → error). Sukses: dokumen contentType
   sesuai tipe, documentElement benar, tagName case-sensitive
   (bukan uppercase HTML), getElementsByTagName/querySelector
   sebatas yang engine dukung. Gagal: TIDAK throw — dokumen
   dengan root parsererror namespace Mozilla + detail teks error.
   application/xhtml+xml dan image/svg+xml memakai jalur XML
   yang sama (elemen XHTML/SVG namespace benar sebatas xmlns).
D. XMLSerializer yang sudah ada (M129) roundtrip dokumen hasil
   DOMParser XML secara masuk akal; perbaiki hanya bila gate
   membuktikan rusak pada jalur ini.

Di luar scope: DTD internal subset/entity kustom, XSLT, XPath,
validasi skema, DOMParser di worker (absen tetap absen bila
globalnya memang tak ada di worker), Document/Element batch
sisa, BiDi, optimasi install realm. Jangan XML palsu: yang
tidak didukung subset harus jadi parsererror atau tercatat
sisa jujur, bukan diam-diam salah parse.

Gate 8 CDP + 8 BiDi: ctor/brand/enum TypeError, text/html
struktur+inert script+contentType/URL, adopsi node, XML sukses
namespace/CDATA/entity, XML gagal parsererror tiga kelas,
xhtml/svg namespace, serializer roundtrip, regresi instanceof
rantai M242. Negctl binary M242 (22cf7156) gagal mayoritas.
Full suites battery/realtext/nodefault/stub/TND 104/47/fuzz/
M11, regresi (acuan efektif 433/436 +2 gate baru; modern-probe
eksternal + known-fast 53,6ms kelas tercatat, laporkan apa
adanya, threshold tidak digeser), raw, Gate3, jscompat.
Dashboard live parent. Builder tidak commit; parent verifikasi
+ §7 + commit.
