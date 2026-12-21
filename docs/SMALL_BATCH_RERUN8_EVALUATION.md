# Batch kecil sisa re-run 8 — Evaluation (M194)

## 1. Scope

Plan: `docs/M194_PLAN.md`.

## 2. Audit (parent, 2026-12-13)

CSS.escape absen; unhandledrejection tak fire (hook Boa ada,
riset 2026-12-13); issue 109 toStringTag, 110 reportError
filename.

## 3. Implementation (builder)

1. **CSS.escape** (`css_bindings.rs`): pure `css_escape`
   (CSSOM serialize-an-identifier: NULL→U+FFFD, control +
   leading digit + digit-after-`-` escape-as-code-point,
   lone `-` + non-name escape-as-character), unit-tested.
   Binding: 0 args throw TypeError (WebIDL required arg,
   beda dari `supports`); `install_css` juga dipasang di
   worker ([Exposed=Worker]).
2. **unhandledrejection/rejectionhandled**
   (`rejection_bindings.rs` baru): `VeyraHostHooks::
   promise_rejection_tracker` mengantre ke per-realm
   `RejectionTracker` (shared HostState↔hooks, 3 situs
   konstruksi runtime). Drain di tick task pump sesudah
   microtask + port delivery: handler sebelum pump
   membatalkan, sesudah event = `rejectionhandled` pump
   berikutnya. Reason dibaca via `JsPromise::state()` publik
   — workaround catch-internal catatan riset TIDAK dipakai
   (akan menandai promise handled dan membunuh sinyal
   Handle). `PromiseRejectionEvent` ctor (init.promise
   wajib, TypeError), proto chain Event, promise/reason
   accessor pola ErrorEvent; window + worker
   (`onunhandledrejection`/`onrejectionhandled` worker
   ditambah). unhandled cancelable, handled tidak.
3. **Issue 109 toStringTag** (`bindings.rs`
   `install_to_string_tags`): sweep akhir install window +
   worker — tag di prototype tiap ctor yang ada (termasuk
   tabel HTML per-tag), singleton (Window/Navigator/
   Location/History/CSS/console/Crypto/Performance/
   IDBFactory; worker DedicatedWorkerGlobalScope/
   WorkerNavigator), dan proto refs-only (Storage,
   DOMTokenList, CSSStyleDeclaration, keluarga IDB, XHR
   upload, TreeWalker, dll). Temuan kelas: ctor `URL`
   (dan IDBKeyRange) tak punya `prototype` sama sekali —
   `instanceof URL` throw pre-existing; sweep mewire
   ctor.prototype ke proto refs yang dipakai instance.
   classList/style proto lazy ditag saat dibuat.
4. **Issue 110 reportError filename** (`events.rs`
   `stack_position`): frame pertama stack Boa
   (`at fn (file:line:col)`) — script eksternal melaporkan
   URL-nya sendiri + posisi; inline jatuh ke document URL
   dengan posisi nyata; non-Error tetap document URL 0/0.
   Worker: filename dari stack atau "".

## 4. Gate results (builder)

Gate baru sepasang: `playwright-small-batch-rerun8.mjs`
13/13 CDP, `puppeteer-small-batch-rerun8-bidi.mjs` 13/13
BiDi; negctl vs binary M193 0/13 (CDP). Check: escape
values, arity/coercion, tag DOM, tag host, descriptor +
pin text, unhandled basic, handler-cancels (sync +
microtask), rejectionhandled late, on-handler +
preventDefault, ctor shape, reportError filename
eksternal+inline, async-fn rejection, worker realm.

## 5. Deviations / follow-ups (builder)

- Text/comment/doctype wrapper tetap `[object Node]`
  (tak ada CharacterData proto; dipin gate check 5).
- CSS.escape input lossy: lone surrogate → U+FFFD.
- Notify terikat tick pump (pola postMessage M191), bukan
  task queue HTML penuh; entry outstanding menahan
  promise sampai handler datang (sama seperti daftar
  outstanding spek).
- reportError: posisi dari stack penciptaan Error, bukan
  situs panggilan reportError; Error tanpa stack parseable
  → document URL 0/0.
- Iterator proto (collection/classList/headers/params)
  belum ditag.
- Issue dashboard 109/110: builder tidak menutup —
  parent yang adjudikasi sesudah verifikasi.

## 6. Full-suite numbers (builder)

- Gate 13/13 CDP + 13/13 BiDi; negctl vs M193 0/13.
- Battery: default 1964/0 (+1 unit css_escape), realtext
  1984/0, nodefault 1963/1 (flake dikenal m12_probe,
  rerun terisolasi hijau), stub 83/0.
- TND 104/47, set IDENTIK kanonik m160.
- Fuzz 2000/2000 0 panics; M11 style+geometry exit 0.
- Regresi awal 324/6: enamnya pin perilaku lama
  (error-event lineno 0, error-surface PIN 109 x2,
  legacy PIN CSS.escape absent; x2 driver) — pin
  diperbarui ke perilaku M194, rerun keenamnya hijau
  (20/21+1 nondisc, 8/8, 12/12 dua driver) → efektif
  330/330.
- Raw 17/17, Gate3 23/23, jscompat 121/0/0 dua jalur +
  6/6, lib veyra-js 372/372, workspace 1024/0.
- Matrix 216/118, CDP 94/16.
- Sha debug 5a71d82b…, release 8efb26d2….

## 7. Parent verdict

PASS (parent, 2026-12-13). Rebuild paksa sha persis builder
(5a71d82b/8efb26d2). Gate parent 13/13 CDP + 13/13 BiDi.
Negctl vs M193 0/13 FAIL-FAST di check 1 (CSS.escape absen,
satu try/catch) — bukan bukti diskriminan per-check, dicatat
apa adanya. Battery 1964/1984/1964/83 (satu target exec-format
error kepotong restart, rerun hijau), TND 104/47 identik,
regresi 330/330, raw 17/17, Gate3 23/23, jscompat 121/0/0
dua jalur + 6/6, lib exit 0/0, matrix 216/118, CDP 94/16.
Issue 109/110 DITUTUP parent: toStringTag sweep + ctor
prototype URL/IDBKeyRange (157), reportError filename benar.
