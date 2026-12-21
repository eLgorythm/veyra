# window/frame postMessage Tier 1 — Evaluation (M191)

## 1. Scope

`window.postMessage` antar browsing context (parent/child/top/
nested, same+cross origin), async delivery, MessageEvent
data/origin/source. Plan: `docs/M191_PLAN.md`.

## 2. Audit (parent, 2026-12-12)

postMessage absen jujur sejak M179 (23c); worker postMessage +
MessageEvent ctor ada (M120). FrameRegistry di-share semua realm,
WindowProxy identity ter-cache. structuredClone global absen.

## 3. Implementation (builder)

- Queue: `FrameRegistry::pending_messages` (per tab, shared
  semua realm). Binding `do_post_message` di `frame_bindings.rs`
  clone payload (subset structured-clone yang sama dengan IDB/
  history: `clone_js_value`), validasi targetOrigin, antre.
  Delivery di tick realm target SETELAH `drain_jobs` (microtask
  dulu — message adalah task), hanya document realm (sandbox
  tidak mencuri delivery). Handler yang post balik antre untuk
  tick target berikutnya.
- Permukaan: `window.postMessage` di global sendiri + trap
  WindowProxy (whitelist cross-origin nyata, identity fn
  ter-cache). Bentuk string + options `{targetOrigin}`; transfer
  list diterima-diabaikan.
- targetOrigin: `*` semua; `/` origin pengirim harus sama
  dengan target; selain itu parse URL, origin-nya harus sama
  persis dengan origin target, mismatch drop diam-diam,
  unparseable `SyntaxError`, absen/tanpa member `TypeError`.
  Clone jalan sebelum drop (payload tak ter-clone tetap throw).
- Origin: serialisasi `scheme://host[:port]` http/https/ws/wss,
  selain itu `"null"`; about:blank/srcdoc mewarisi origin
  creator lewat rantai parent registry.
- MessageEvent terkirim: EventState-backed, proto
  MessageEvent→Event, `isTrusted` true, `data` materialisasi
  segar di realm target, `source` WindowProxy pengirim di realm
  target (identity `=== iframe.contentWindow` / `=== parent`),
  `lastEventId` `""`, `ports` `[]`. `onmessage` +
  `addEventListener('message')` dua-duanya jalan.
- Bug sekalian diperbaiki (dashboard 149/150): `instanceof
  MessageEvent` throw sejak M120 (prototype ctor tak terpasang;
  ctor kini EventState-backed); index numerik WindowProxy
  `mid.frames[0]` undefined (`PropertyKey::Index` tak ditangani
  trap get/has/descriptor).

## 4. Gate results (builder)

Gate baru sepasang, 16 check masing-masing, fixture dua origin:
`playwright-postmessage.mjs` **16/16**, `puppeteer-postmessage-bidi.mjs`
**16/16**. Cakupan: keberadaan own/proxy/cross-origin, self-post
async setelah sync+microtask + bentuk event, parent↔child
same-origin, source identity di parent, cross-origin dua arah,
mismatch + `/` drop, options form, permukaan error
TypeError/SyntaxError/DataCloneError, fidelitas clone
undefined/NaN/Infinity/-0/Date/ArrayBuffer + isolasi mutasi,
nested leaf→mid/top, top→leaf via `mid.frames[0]`, sibling via
`parent.frames[1]`, FIFO, ctor MessageEvent. Negctl vs binary
M190: **0 lolos** kedua driver (abort check 2).

## 5. Deviations / follow-ups (builder)

- Clone subset: function/symbol/bigint/circular throw
  `DataCloneError` (spek: bigint + circular ter-clone);
  typed array terkirim sebagai `ArrayBuffer` (view type hilang);
  Map/Set/RegExp/class instance jadi plain object own-props.
- Transfer list diabaikan: ArrayBuffer di-clone, tidak
  di-neuter. MessageChannel/MessagePort/BroadcastChannel absen.
- `structuredClone` global tetap absen (gap terpisah).
- Delivery terikat tick engine: halaman idle menerima saat
  tick berikutnya (pola worker/WS yang ada), bukan timer
  khusus message.
- Negctl vs M190: 0 check lolos, gate abort di check 2
  (postMessage undefined) — kedua driver.

## 6. Full-suite numbers (builder)

Battery **1963/1983/1963/83** bersih (satu VM restart tengah
nodefault, resume fase itu saja; default+realtext dari run
pertama), TND **104/47** set identik kanonis, fuzz 2000/2000,
M11 hash utuh, regresi **325/325** (323+2 gate baru), raw
17/17, Gate3 23/23, jscompat **121/0/0 dua jalur + 6/6**, lib
veyra-js 371/371 + workspace 1023/0, matrix **213/115** (baris
postMessage baru VERIFIED), CDP 93/16. Sha debug `19f5835a…`,
release `2213a60f…`.

## 7. Parent verdict

PASS (parent, 2026-12-12). Rebuild paksa sha persis builder
(debug 19f5835a, release 2213a60f). Gate parent 16/16 CDP +
16/16 BiDi, negctl vs M190 0 lolos. Battery parent
1962+1flake/1983/1963/83 — satu-satunya gagal
m20_microbenchmark_split_sane (flake timing dikenal), rerun
terisolasi hijau; TND 104/47 set identik kanonik; fuzz/m11
exit 0. Regresi 325/325, raw 17/17, Gate3 23/23, jscompat
121/0/0 dua jalur + 6/6, lib 371/371. Insiden: dua driver
verifikasi sempat bersamaan 17:20-17:37 WIB di log dir sama
(dashboard 151), duplikat dihentikan, tally driver bertahan
bersih tanpa fail untuk diadjudikasi. Deviasi §5 diterima.
