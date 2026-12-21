# M217 Plan — Kandidat E tier whitelist WindowProxy lintas-tab
Baseline M216 fc070f9 regresi 384 jscompat 149 matrix 221/136 gate READY.
Scope tier whitelist: window.open return WindowProxy, window.opener, closed, postMessage, hormati noopener. w.document same-origin DI LUAR scope (tier terpisah, isolasi konteks).
Gate diskriminan vs negctl M216. Battery, regresi 384+gate, raw 17, Gate3 23, jscompat 149, TND identik, hash M11 utuh.
