# M270 Plan — Service worker disk tier 1

El gassed 2026-12-31. Guin research basis. Decisions locked:
disk persistence per origin (disableable per context, automation
default clean), every website always fresh (documents revalidate,
never stale, hashed assets may cache, offline fallback only).
Scope tier 1: register/lifecycle/fetch/message/waitUntil/
skipWaiting/claim/matchAll/caches on disk/realm per registration.
Absent honest: push/sync/preload/module/router.
Gate twins, negctl M269, full chain, README last-5, roadmap.
