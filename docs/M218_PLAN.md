# M218 Plan — Kandidat F offline emulation tier 1 + bump Playwright 1.66.1
Baseline M217 7ca7ba0 regresi 386 jscompat 149 matrix 221/136 gate READY. Audit ~/workspace/proactivity/post-m217-offline-domstorage-audit-2026-12-20.md.
Scope: CDP Network.emulateNetworkConditions (+ByRule mayFail path Playwright), flag offline per konteks, navigator.onLine, event online/offline, fetch/XHR gagal saat offline. Bump playwright-core 1.66.0->1.66.1 (baca changelog dulu, aturan El). DOMStorage DI LUAR scope.
Gate diskriminan vs negctl M217: Playwright setOffline dua arah + Puppeteer setOfflineMode. Battery, regresi 386+gate, raw 17, Gate3 23, jscompat 149, TND identik, hash M11 utuh.
