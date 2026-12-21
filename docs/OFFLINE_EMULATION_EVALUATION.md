# Offline Emulation Evaluation (M218)
## 1. Scope
Kandidat F per M218_PLAN.
## 2. Baseline
M217 7ca7ba0, regresi 386, jscompat 149, matrix 221/136, gate READY.

## 3. Implementation
CDP `Network.emulateNetworkConditions` + `emulateNetworkConditionsByRule` (workerFrame path) + `Network.overrideNetworkState` (Puppeteer setOfflineMode) -> actor SetOffline -> engine per-tab `offline_tabs` -> live runtime cell. `navigator.onLine` main+worker = !offline. Toggle dispatches trusted `offline`/`online` at window. fetch/XHR http(s) fail while offline (blob/data exempt); navigation fails `net::ERR_INTERNET_DISCONNECTED`. Flag survives runtime rebuild (install_runtime_hooks). Playwright-core bump 1.66.0->1.66.1 both clients (changelog read first: patch only, WebKit locale fix + browser rolls, no breaking).
## 4. Gate
playwright-offline 8/8, puppeteer-offline-cdp 8/8, negctl M217 1/8 both (only fetch-ok-online trivially).
## 5. Numbers
Battery 2093/2115/2093 (+1 unit offline), stub 88/0, TND 104/47 identical canonical, fuzz 2000/0, M11 unmoved, regresi 388/388, raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136.
## 6. Remainders
Latency/throughput throttling accepted-ignored; subresource batch + WebSocket + worker fetch not gated offline; frame/sandbox realm onLine may lag main toggle; online/offline dispatched at window not body; BiDi has no offline command (protocol gap, not faked); DOMStorage out of scope.

## 7. Parent verdict
DONE parent-verified 2026-12-20: gate 8/8 both, negctl 1/8 both, battery 2092+1 flake m12 green rerun/2115/2093, stub 88/0, TND identical, M11 unmoved, regresi 388/388, raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136, Playwright 1.66.1.
