# Re-run tiga testing (re-run 10) — evaluasi M199

## 1. Audit parent

Lihat `docs/M199_PLAN.md`.

## 2. Scope & gate

Scope plan M199, report-first.

## 3. Temuan audit

- Pin regresi/jscompat untuk M195-M198 sudah ter-flip saat
  milestone masing-masing (fetch-companions, legacy-surface,
  clone-deviation-pins, modern-probe) — nol pin basi tersisa
  di permukaan itu.
- Matrix 2 baris basi dibetulkan: Blob "No blob: URLs"
  (blob: sejak M198), DOMException "structured-clone out of
  scope" (clone sejak M197). Checker: 221 features agree.
- Nol temuan engine baru dari audit.

## 4. Test baru / pin dibetulkan

- Baru: `playwright-rerun10-depth.mjs` +
  `puppeteer-rerun10-depth-bidi.mjs`, 8 check cross-feature
  M195-M198 (DataTransfer->input.files->blob fetch,
  structuredClone File, IDB Error+Map+bigint+Blob, worker
  Blob+Error+Map, RO+blob paralel, history.state
  Error+Map+Date, XHR blob+revoke, atob/DataTransfer
  string): 8/8 dua jalur.
- jscompat +8 check (K) dua file: RO initial, blob
  fetch/revoke, Error/DOMException clone, Map/Set/bigint/
  circular, File/DataTransfer/atob, createObjectURL
  validation, RO validation, Blob clone bytes.
- Matrix 2 baris basi (lihat §3).

## 5. Suite & battery

Battery: default 1967/0, realtext 1987/0, nodefault 1967/0,
stub 83/0, TND 104/47 set identik kanonis, fuzz/M11 exit 0.
Regresi **351/351** (349+2 rerun10-depth), raw 17/17,
Gate3 23/23, jscompat **149/149/6** (141+8). Matrix checker
221 features agree (221/136). Sha tak berubah dari M198
(`28a5f2f1`/`7294b26f`) — nol perubahan engine.

## 6. Deviasi & follow-up

- Nol temuan engine, nol pin regresi/jscompat basi; hanya
  2 baris matrix basi.
- Follow-up lama tetap: RO depth-rule, dynamic
  img/script/link loading, worker fetch, Error cause,
  transfer list worker, document.write parkir.

## 7. Parent verdict

PASS — M199 re-run 10 DONE & parent-verified 2026-12-15
~16:13 WIB. Verifikasi independen parent
`~/workspace/m199-logs-v2/`: sha identik M198 (nol
perubahan engine), gate rerun10-depth 8/8 dua jalur,
battery 1967/1987/1967/83, TND identik kanonis, regresi
**351/351**, raw 17/17, Gate3 23/23, jscompat 149/0/0 dua
jalur + 6/6. Matrix 221/136, CDP 95/16, BiDi 40.
Audit bersih: nol pin basi, nol temuan engine; 2 baris
matrix dibetulkan.
