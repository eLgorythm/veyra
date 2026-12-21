# Popup + FileChooser Evaluation (M214)
## 1. Scope
Kandidat B per M214_PLAN.
## 2. Baseline
M213 c244fc2, regresi 378, jscompat 149, matrix 221/136, gate READY.
## 3. Implementasi
- File chooser: klik `input[type=file]` (langsung/label) mengantre request di SharedDocState; drain engine (main+frame, frame-world sandbox tidak misatribusi) -> AutomationEvent -> actor broadcast. CDP `Page.fileChooserOpened {frameId, mode, backendNodeId, element}` hanya sesi Page-enabled + `Page.setInterceptFileChooserDialog`; BiDi `input.fileDialogOpened {context owner frame, element node RemoteValue, multiple}`; accept via set-files lama (M195), `input.setFiles` menerima konteks frame.
- Popup: `window.open` (return null, WindowProxy tidak dimodelkan), anchor/form `target=_blank`/named semua frame -> tab baru konteks opener sama, opener map (tab+frame), named reuse, cap 64 tab, sandbox `allow-popups` ditegakkan di frame drain. CDP `TargetInfo.openerId` (tab opener), BiDi `originalOpener` (frame opener bila dari iframe, parent null). Active tab dikembalikan ke opener sesudah navigasi popup (atribusi burst navigasi benar).
- Nested BigInt return: `SerializedValue` pohon bertipe menggantikan `serde_json::Value` di walk serialisasi; BiDi leaf `{type:'bigint',value}` bersarang + top-level; CDP RemoteObject bigint top-level, returnByValue pohon ber-BigInt tetap handle-only. `JsValue::BigInt(String)`.
- Pendukung: `DOM.describeNode` kini membawa owner `frameId` (Playwright _getOwnerFrame).
## 4. Gate
Playwright `playwright-popup-filechooser.mjs` 8/8, negctl M213 2/8 (bigint lolos via serializer in-page Playwright). Puppeteer BiDi `puppeteer-popup-filechooser-bidi.mjs` 8/8, negctl 0/8. Pin lama diflip sadar: pptr26 cek 2/4/5, m202 window.open typeof, anchor _blank queue, cdp-dom frameId, describeNode frameId.
## 5. Verifikasi builder
Battery default 2086/0, realtext 2108/0, nodefault 2086/0, stub 85/0, TND 104/47 set identik kanonis, fuzz 2000/2000, hash M11 utuh. Regresi efektif 380/380 (379 + cdp-dom rerun sesudah flip pin), raw 17/17, Gate3 23/23, jscompat 149+149+6 (CDP flake context-destroyed 2x lalu 3x hijau), matrix 221/136 tak berubah.
## 6. Sisa jujur
- `window.open` return null: `const w=window.open(); w.document` tidak bekerja; tidak ada WindowProxy lintas tab, `window.opener` belum.
- Named target hanya tab-level (frame bernama tidak dicari); popup features (width/height/noopener) diabaikan; `rel=noopener` belum memutus opener.
- File chooser: `showOpenFilePicker` absen; cancel event belum; accept attribute tidak difilter.
- CDP returnByValue pohon ber-BigInt handle-only (Playwright serializer in-page menutupinya).

## 7. Parent verdict (2026-12-19)
PASS. Sha identik builder. Gate 8/8 dua jalur negctl 2/8+0/8. Battery 2086/2108/2086 stub 85 TND identik fuzz 2000 hash M11 utuh. Regresi parent 380/380 bersih. Raw 17/17 Gate3 23/23 jscompat 149+149+6 matrix 221/136.
