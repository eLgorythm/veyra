# M245 Evaluation — Permukaan BiDi sisa non-emulation

Plan: `docs/M245_PLAN.md` (El gas opsi A utuh 2026-12-26
12:39 WIB). Baseline dispatch nyata terverifikasi
2026-12-25: 41/69 command + 16/24 event. Emulation di luar
scope (milestone sendiri).

## 1. Baseline / what was missing

Delapan permukaan BiDi absen: dialog
(`handleUserPrompt` + `userPromptOpened/Closed`),
`network.setExtraHeaders`, data collector trio
(`addDataCollector`/`removeDataCollector`/`disownData`)
dengan `getData` tanpa model collector, `permissions.
setPermission`, `browser.setDownloadBehavior` + download
events, `fragmentNavigated`/`navigationAborted`/
`navigationFailed`, dan channel `script.message` dari
preload script. Dialog page auto-dismiss selalu; download
non-HTML ditolak `UnsupportedContentType`.

## 2. Desain

- **Broker dialog** (`AutomationBroker`, engine-api):
  `handleUserPrompt` tidak lewat antrean aktor (thread
  engine terblokir di evaluate yang membuka prompt — alasan
  sama keputusan network-pause). Broker aktif hanya saat
  sesi subscribe `userPromptOpened`; tanpa handler dialog
  auto-dismiss seperti sebelumnya; dengan handler, prompt
  menunggu maks 5 dtk lalu dismiss (tidak hang selamanya).
  Pump server menjawab `handleUserPrompt` inline dan
  meneruskan `userPromptOpened` live, pola keputusan
  network M60.
- **Extra headers**: store global/userContext/navigable,
  urutan resolusi global → userContext → navigable,
  override per nama case-insensitive. Diterapkan di fetch
  sinkron/async, XHR, subresource batch, navigasi dokumen.
- **Data collector**: registry + collected marks
  `(request, dataType) -> collector ids` saat
  request/response terlihat; `getData` tanpa mark =
  `no such network data` (model spek; Puppeteer mendaftarkan
  collector saat connect). Tiga skrip raw lama diperbarui
  menambah collector dulu (pin spek, bukan pelemahan).
- **Permissions**: state eksplisit per (nama, origin) per
  user context; `navigator.permissions.query` membaca
  state itu dulu, default lama sesudahnya.
- **Download**: hanya bila entry behavior eksplisit ada,
  respons attachment/non-HTML jadi download (tulis berkas
  unik / denied tanpa berkas), event willBegin/end +
  `navigationAborted`; tanpa entry penolakan lama tetap.
- **Fragment/failed**: `fragmentNavigated` dari perubahan
  fragment-only (sebelum `historyUpdated` yang tetap),
  `navigationFailed` dari kegagalan navigate aktor.
- **script.message**: satu argumen channel preload;
  fungsi menerima send function, data RemoteValue;
  >1 argumen/non-channel jujur unsupported.

## 3. Implementasi

veyra-js: permission states, prompt hook di
alert/confirm/prompt, channel install + RemoteValue JSON.
veyra-engine-api: broker, extra headers, download
diversion, set_permission, channel preload.
veyra-resource: `ResourceRequest.headers`.
veyra-devtools: TargetEvent baru, command aktor, CDP arm
kosong (CDP beku M21). veyra-bidi: 7 command arm baru,
event mapping, pump inline, collector registry, error
codes `no such alert` / `no such network data`.
Sesudah: **48/69 command + 24/24 event** (hitung dispatch
nyata; sisa command = emulation 13 + print/screencast/
setBypassCSP/webExtension/client-window/setFileDialog
Behavior dll di luar scope).

## 4. Gate

`raw-m245-bidi-surface.mjs` 8/8 (dialog accept/prompt
userText/no-such-alert; extra headers scope navigable +
isolasi konteks lain; collector trio + getData model;
setPermission denied→granted; download behavior + events
+ isi berkas + navigationAborted; fragmentNavigated +
navigationFailed; script.message; permukaan lama).
Negctl biner M244 (`87a219b8`): 1/8 (hanya permukaan
lama). Gate M242/M243/M244 (CDP+BiDi): semua exit 0.

## 5. Suites

Battery default 2166/0, realtext 2188/0, nodefault
2166/0, stub 89/0 (rerun sesudah fix cfg no-js di
`install_bidi_channel`), TND 104/47 exit 101 (set
baseline), fuzz 2000/2000, M11 style+geometry ok.
Regresi 439/440 as-run → 440/440 efektif (1 pin preload
arguments diperbarui ke invalid argument, rerun hijau;
modern-probe keduanya lolos as-run). Raw 15/17 as-run →
17/17 efektif (pin preload + collector raw-network-
response, rerun hijau). Gate3 23/23. jscompat
149+149+6. Known-fast median 23,7 ms (pin 50).
Binary final debug `7f2c5661…`, release `1bddfdbc…`
(sha berubah dari pre-battery karena fix cfg stub;
gate M245 rerun 8/8 di biner final). VM restart di
tengah regresi (395/440) — resume per exit marker,
tidak ada rerun hijau.

## 6. Remainders / deviations (honest)

- Batas tunggu prompt 5 dtk pilihan builder.
- Extra headers belum di module import, worker script
  fetch, preload warming, CSP report, auth-retry.
- Collector tidak terikat sesi (tidak dibersihkan saat
  session end); broker dimatikan saat sesi mana pun
  berakhir (subscribe ulang menyalakan lagi).
- `navigationFailed` hanya jalur navigate aktor, bukan
  reload/history/frame.
- Download: tanpa progres/cancel mid-transfer (body sudah
  utuh saat diversion); `default` = allowed ke
  destinationFolder/`~/Downloads`.
- Channel preload maks satu argumen; ownership/
  serializationOptions diabaikan.
- Emulation tetap absen (milestone sendiri).

## 7. Parent verdict

(kosong — parent)
DONE, parent-verified 2026-12-26. Parent recount matches:
battery 2166/2188/2166/89, TND 104/47 canonical except M227
rename, tree binary debug 7f2c5661. Parent re-ran the M245
raw BiDi gate: 8/8; negctl M244 1/8 (old surface only).
Parent first-use median 24.0 ms, ok:true, pin unmoved.
Regressions effective 440/440 (as-run 439/440, preload
arguments pin; both modern-probes passed as-run), raw
effective 17/17, Gate3 23/23, jscompat 149+149+6. Dispatch
now 48/69 commands + 24/24 events from 41/69 + 16/24;
dialog broker clause not triggered. Remainders in §6
accepted, incl. 5 s prompt bound and extra-headers gaps.
Emulation next, awaiting Guin research verification.
