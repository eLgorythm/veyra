# M239 Plan — CSSOM Tier 1 utuh (constructable + adopted + live model)
Basis: riset Guin 2026-12-24 (~/workspace/side-chats/c14129dc-ec5d-4b6c-9f85-9096324bc2a3/.home/workspace/riset-cssom-guin-2026-12-24.md)
+ verifikasi parent ~/workspace/research_notes/verifikasi-cssom-guin-2026-12-24.md.
Ikuti ED CSSOM, bukan TR. Baseline M238: battery 2136/0, regresi 428/428.
Keadaan awal: snapshot M223 (styleSheets fresh per akses, cssRules plain
object, cssRules <link> eksternal kosong, tanpa insert/delete, tanpa
constructor CSSStyleSheet/MediaList/CSSRuleList, adoptedStyleSheets absen).
Snapshot itu diganti model hidup; jangan pertahankan identity tidak stabil.

Scope Tier 1 utuh:
1. Model sheet/rule AST + state spek (origin-clean, constructed, disallow,
   constructor document, base URL, media, disabled, title, owner/parent),
   adopter reverse index, rules identity stabil.
2. styleSheets Document+ShadowRoot live SameObject (item/length/index,
   urutan Link header lalu tree order, adopted dikecualikan).
3. cssRules live SameObject, CSSRule cssText/parentRule/parentStyleSheet/
   type, CSSStyleRule selectorText get/set (invalid diam), style declaration.
4. insertRule/deleteRule error + urutan cek persis ED: level sheet
   SecurityError -> NotAllowedError -> parse SyntaxError -> @import
   constructed SyntaxError -> insert (IndexSizeError/HierarchyRequestError/
   InvalidStateError di dalam); grouping index sebelum parse. Default
   index 0, return index, append index==length sah.
5. Constructable: new CSSStyleSheet(init baseURL/media/disabled),
   replaceSync buang @import tanpa fetch, replace() promise resolve sheet,
   reject/throw NotAllowedError non-constructed/disallow, flag disallow
   selama replace. Cek WPT constructable-baseURL untuk fallback null.
6. adoptedStyleSheets ObservableArray hidup Document+ShadowRoot:
   assign/push/splice/index/length, validasi NotAllowedError
   (non-constructed / beda constructor document), urutan cascade adopted
   sesudah style/link root yang sama, duplikat tidak dideduplikasi,
   sharing referensi + mutasi merambat semua adopter.
7. MediaList dasar (mediaText/length/item/appendMedium/deleteMedium
   NotFoundError), SameObject PutForwards.
8. Declaration minimum konsisten: cssText/length/item/get/set/remove/
   priority, custom property case-sensitive verbatim, important,
   shorthand yang sudah didukung; properti tak didukung diam no-op,
   bukan palsu tersimpan.
9. Rule subtype read-only yang sudah diparse diekspos jujur
   (style/media/supports/container/layer/import); belum diparse jangan
   objek palsu. Invalidasi kasar full tapi benar + catat jenis perubahan.
Prinsip: absen > palsu. Jangan expose separuh API berperilaku palsu.
Di luar scope (Tier 2/ditunda): grouping nested penuh, conditionText
mutation, keyframes append/delete/find, serialisasi penuh, invalidasi
selektif, @page serialization, adopsi non-constructed, named access.
Gate 8 CDP + 8 BiDi, negctl binary M238, negctl per butir ala laporan
Guin bagian 6. Full suites, dashboard live, no commit.
