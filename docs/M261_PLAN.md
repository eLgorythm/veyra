# M261 Plan — Cache Storage Tier 1

El gassed 2026-12-28 17:00 WIB. Research: Mas Bro caches report
2026-12-28 (honest substrate, not PWA/offline).

Scope: window realm only, in-memory, partitioned by
(browser context, origin). CacheStorage open/has/delete/keys/match;
Cache put/add/addAll/match/matchAll/keys/delete. Atomic addAll
rollback, Vary handling, put TypeErrors (non-GET, 206, Vary:*),
quota counted incl opaque padding, ignoreSearch/ignoreMethod/
ignoreVary options. No service worker, no fetch interception,
no disk persistence, no worker realm — labelled remainders.
Never claim PWA/offline.

Gate twins playwright-m261-caches.mjs /
puppeteer-m261-caches-bidi.mjs, negctl M260 4d32207e fails.
Battery/gates/regressions/TND/fuzz/M11, known-fast pin 50.
