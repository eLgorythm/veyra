# M268 Plan — Small-fix batch + hash-filter

El gassed 2026-12-30. Audit first each item, fix class:
1. React TodoMVC hash-filter (filter/clearCompleted 100 vs 0)
2. Pointer capture set/release/has + events
3. getHTML/setHTMLUnsafe
4. Selection/Range behavior gaps (audit probe wrong set)
5. Blob/FileReader behavior gaps
6. IntersectionObserver callback gaps
7. cookieStore, CompressionStream/DecompressionStream
Drop any already-correct with evidence. Gate twins 8 checks,
negctl M267 fails. Full chain. README last-5 + docs/roadmap.
