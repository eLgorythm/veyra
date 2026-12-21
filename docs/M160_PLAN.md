# M160 — `location.pathname` (dan `history.length` / `history.state`) sinkron dalam satu script pasca-`pushState`

Rantai gap El 00:47 WIB 2026-12-01, item 4 dari 25. Audit parent 2026-12-02 (riset harian 2026-12-02 +
pembacaan kode langsung, bukan dari ringkasan).

## §0. Gap

`history.pushState()` mengubah `location.pathname` / `history.length` / `history.state`
hanya ANTAR-`evaluate`, bukan DALAM satu script:

```js
history.pushState({x: 1}, '', '/other?q=2#pushed');
location.pathname; // M159: '/index' (basi) — Chrome: '/other'
history.length;    // M159: nilai lama — Chrome: nilai baru
history.state;     // M159: null — Chrome: {x: 1}
```

Gate M100 check 5 (antar-evaluate) hijau di M155+M156; probe parent M100 juga hijau.
Yang gagal hanya pembacaan sinkron dalam evaluate yang sama.

**Spec ground** (HTML Standard §7.4.4, teks live dibaca 2026-12-02 02:17 UTC):
langkah 9 "**Set the URL** given document to newURL", langkah 7: index/length
history sebagai "temporary best-guess values for immediate synchronous access";
§7.4 intro: navigasi SPA bersifat sinkron. `replaceState` tanpa argumen URL
tidak boleh mengubah URL (sudah benar di M159: `if url.is_some()`).

**Scope**: `pushState` + `replaceState` saja. `location.hash` setter +
`assign`/`replace`/`reload` adalah item rantai 18 — BUKAN di sini.
`back()`/`forward()`/`go()` tetap async (traversal adalah task) — `history.length`
sesudah `back()` dalam script yang sama TIDAK berubah, dan itu benar per spek.

## §1. Audit (kode, 2026-12-02)

- **Binding** `crates/veyra-js/src/bindings.rs` `push_or_replace_state` (~7381):
  clone state + resolve/check URL dilakukan SINKRON (DataCloneError /
  SecurityError lempar langsung, benar); tapi mutasinya hanya di-queue:
  `state.borrow().shared.borrow().history_actions.borrow_mut().push(action)`
  (`HistoryAction::PushState { state, url }` / `ReplaceState`, ~7400–7402).
  Komentar di tempat itu eksplisit: "only the mutation itself is deferred
  to the `after_js_for` drain."
- **Drain** `crates/veyra-engine-api/src/lib.rs` `apply_history_action`:
  arm `PushState` ~2484: `history.push(entry)`, `tab.url = new_url`,
  `sync_history_states`, slot state per-index, lalu update sel JS:
  `runtime.set_history_length(history.len())`,
  `runtime.set_history_state(Some(state))`, `runtime.set_document_url(new_url)`
  (hanya `if url.is_some()`). Arm `ReplaceState` ~2540: sama minus length.
  Arm `Traverse` ~2454: clamp target, no-op di luar jangkauan.
  Situs navigasi ~2398: `set_document_url(href)` + `set_history_length(len)`.
- **Getter** membaca sel yang sama: `location.*` turun dari `document_url`
  (bindings.rs ~7086–7118), `history.length` dari sel `history_length`
  (~7263), `history.state` dari `history_state` (~7266).
- **Sel** `crates/veyra-js/src/runtime.rs`, `SharedDocState`:
  `document_url: Option<String>` (:1044), `history_length: Cell<usize>`
  (:1168), `history_state: Option<IdbValue>` (:1175),
  `history_actions: RefCell<Vec<HistoryAction>>` (:1186).
  Setter: `set_history_length` (:1766), `set_history_state` (:1772),
  `set_document_url` (:1780). Dok `set_history_length` bahkan mengasumsikan
  "(The length only changes on a navigation, which rebuilds the runtime
  anyway.)" — asumsi inilah yang M160 balikkan.
- **Tidak ada sel index**: binding tidak bisa menghitung length pasca-push
  dari length saja (kasus back-then-push: forward entries ter-truncate,
  length = index + 2, bukan length + 1).

## §2. Desain

1. **Sel baru** `history_index: Cell<usize>` di `SharedDocState`
   (runtime.rs, di samping `history_length`) + setter `set_history_index`.
   Drain memeliharanya di SETIAP situs yang sudah memanggil
   `set_history_length`: navigasi (~2398), arm PushState, arm ReplaceState,
   arm Traverse (sesudah traversal sukses — dari
   `history.current_index()`). Nilai awal 0 (runtime baru).
2. **Update sinkron di binding** `push_or_replace_state`, SETELAH queue
   action — lipat action itu terhadap sel saat ini:
   - `document_url`: push/replace dengan `url.is_some()` → set ke URL
     hasil resolve; `url == None` → biarkan (replaceState tanpa URL
     mempertahankan URL; pushState tanpa URL membuat entry baru dengan
     URL yang sama — per spek).
   - `history_state`: set ke state hasil clone (push maupun replace).
   - `history_length` + `history_index`: push → `index' = index + 1`,
     `length' = index' + 1` (forward entries ter-truncate);
     replace → tidak berubah.
   - Dua `pushState` dalam satu script: panggilan kedua membaca sel yang
     sudah dilipat panggilan pertama — benar.
   - Drain tetap jalan seperti sekarang dan MENIMPA sel dengan nilai akhir
     engine (`history.len()`, dst.) — idempotent untuk kasus biasa.
     Jangan ubah urutan drain.
3. **Ekstrak helper murni** untuk lipatan (mis. `fold_history_action(len,
   index, push: bool) -> (usize, usize)`) supaya bisa di-unit-test
   tanpa Boa; binding hanya memanggilnya.
4. **Jangan**: jangan fire `popstate` sinkron (hanya traversal/drain);
   jangan sentuh traversal (`back`/`forward`/`go`); jangan ubah
   `resolve_history_url`; jangan ubah urutan drain. M57 guard tetap
   berlaku: pushState bukan traversal, jadi tidak ada re-entrancy di sini.

### Deviasi yang didokumentasikan (bukan di-fix di M160)

- **Traverse-then-push dalam satu script**: `back(); pushState(...)` —
  binding TIDAK melipat action Traverse yang sudah di-queue (pushState
  sinkron berlaku terhadap history pra-traversal, sesuai semantik sinkron
  Chrome; drain mempertahankan urutannya dan menimpa sel dengan nilai
  akhir engine). Gate TIDAK mem-pin kasus ini; catat di §5 eval.
- **Identitas objek `history.state`** antar pembacaan (clone IdbValue) —
  tidak di-pin; itu urusan caching identitas (follow-up terpisah).

## §3. Gate (2 skrip baru, regresi 191 → 193)

- `crates/veyra-devtools/tests/client/playwright-location-pushstate-sync.mjs`
  (CDP/Playwright) + `crates/veyra-bidi/tests/client/puppeteer-location-pushstate-sync-bidi.mjs`
  (BiDi/Puppeteer). Semua `evaluate` harus TOTAL (try/catch, pelajaran M157).
- **Diskriminator (gagal di binary M159, lolos di M160)** — SATU evaluate:
  `pushState({x:1}, '', '/other?q=2#pushed')` lalu baca
  `[location.pathname, location.search, location.hash, location.href,
  history.length, JSON.stringify(history.state)]` — oracle
  `'other?2#pushed…'` (pathname `/other`, search `?q=2`, hash `#pushed`,
  length = length-sebelum + 1, state `{"x":1}`).
- **Varian**: `replaceState` dengan URL (pathname berubah, length TETAP);
  `replaceState` tanpa URL (URL tetap, state berubah, length tetap);
  `pushState` tanpa URL (entry baru, URL sama, length +1);
  `pushState` kedua dalam script yang sama (length +2, pathname kedua);
  `back()` lalu baca `history.length` dalam script yang sama (TIDAK
  berubah — traversal async); `popstate` TIDAK fire sinkron
  (listener terpasang sebelum pushState, counter tetap 0 di akhir script);
  konsistensi antar-evaluate (M100 check 5 tetap hijau).
- **Negctl** vs binary M159: cek sinkron baru HARUS gagal (0/N pada
  cek-cek baru); semua cek lama (antar-evaluate) tetap lolos di binary
  lama. Itu bukti diskriminasi gate.
- **Unit test** baru di `veyra-js --lib` untuk helper lipatan
  (push dari tengah history, replace, push ganda).

## §4. Verifikasi (parent, pola M157–M159)

Build debug + release reproduce sha; gate 2 skrip baru kedua driver;
negctl vs binary M159; battery default/realtext/nodefault/stub/TND/fuzz/M11
(`--no-fail-fast`, log di `~/workspace/m160-logs-v/`); regresi 193/193;
raw 16/16; Gate 3 23/23; probe modern 11/11 kedua driver + old 3/3;
jscompat 80/0/0 kedua driver + 6/6; `veyra-js --lib` (285 + unit baru).
Simpan binary di `m160-logs/` + `m160-logs-v/` (negctl M161 bergantung
padanya). Perhatian: binary clobber oleh `cargo test` — restore +
verifikasi sha sebelum gate (pelajaran M159).

## §5. Follow-up (bukan di sini)

- Item rantai 18: `location.hash` setter + `assign`/`replace`/`reload`.
- Interleaving back-then-push (deviasi §2 di atas) — pin setelah
  semantik traversal sinkron diputuskan.
- `history.state` identity caching.

## §6. Risiko

- Sel `history_index` basi jika ada jalur mutasi history yang tidak
  lewat drain — audit: semua mutasi history lewat `apply_history_action`
  atau situs navigasi ~2398; gate regresi M57/M100/M102/M104 menangkap
  regresi traversal/fragment.
- Lipatan length salah di kasus back-then-push → drain menimpa dengan
  nilai benar di akhir script; dalam script, nilai sync mengikuti
  semantik Chrome (deviasi terdokumentasi, bukan bug diam-diam).
