# M214 Plan — Kandidat B: popup + fileChooser (semua frame) + nested BigInt return
Baseline M213 c244fc2 regresi 378 jscompat 149 matrix 221/136 gate READY. Riset: ~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/research-2026-12-19-kandidat-b-popup-filechooser-bigint.md
Temuan riset: popup vakum semua frame, event file chooser nol CDP+BiDi, nested BigInt gagal serialisasi.
Scope urut: (1) file chooser event+accept semua frame CDP+BiDi; (2) popup window.open/target=_blank emit contextCreated+opener, Playwright waitForEvent popup + Puppeteer targetcreated; (3) nested BigInt return evaluate.
Gate diskriminan vs negctl M213. Battery, regresi 378+gate, raw 17, Gate3 23, jscompat 149, TND identik, hash M11 utuh.
