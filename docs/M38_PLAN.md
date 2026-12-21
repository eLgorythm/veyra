# M38 — Keyboard (fill/type) + 2 perbaikan kecil

Status: DONE (diverifikasi mandiri parent 2026-11-09
~04:50 WIB — Gate 1 + Gate 2 + regresi hijau, baterai
757/757 default, 777/777 real-text, 757/757 no-default,
devtools 87/87, fuzz 2000/2000, M11 hash identik; detail
di `docs/KEYBOARD_EVALUATION.md` §7). DIGAS El 2026-11-09
03:38 WIB ("Gas M38 — keyboard (fill/type)") +
"Sekalian perbaiki" (dua bug M37 §7: UA sheet button +
`DOM.resolveNode` by objectId). Plan ditulis parent
sesudah audit driver. Implementasi oleh subagent;
verifikasi mandiri oleh parent (seperti M21–M37).

## 1. Tujuan

`locator.fill()` / `locator.type()` / `locator.press()` /
`page.keyboard.*` Playwright hijau lewat CDP, plus dua
perbaikan kecil yang sudah terverifikasi di M37 §7.

## 2. Bukti driver (playwright-core 1.65.0, diverifikasi parent)

- **`_fill`** (coreBundle.js:21871): checkElementStates
  `["visible","enabled","editable","non-inert"]` →
  `injected.fill(node, value)`:
  - input tipe `color/date/time/datetime-local/month/range/
    week`: `input.focus()`, `input.value = value`, dispatch
    `input` + `change` → `"done"`.
  - input text-like / textarea: `selectText` (`input.select()
    + focus()`; textarea: `selectionStart = 0`,
    `selectionEnd = value.length`, `focus()`) → `"needsinput"`
    → driver `keyboard.insertText(value)` → **`Input.
    insertText`** (atau `press("Delete")` bila value kosong).
  - bukan input/textarea/contenteditable → throw.
  - `"editable"` = `elementState` → `getReadonly`: INPUT/
    TEXTAREA/SELECT → `hasAttribute("readonly")` (Veyra
    SUDAH punya); `isContentEditable` — Veyra TIDAK punya
    (typeof undefined → falsy → cabang contenteditable
    dilewati; fill contenteditable di luar scope, §8).
- **`_type` / `_press`** (22031/22049): `_focus` →
  `injected.focusNode`: `node.focus()` ×2; bila input &
  belum fokus → `input.setSelectionRange(0, 0)` (try/catch
  — harus ADA dan bekerja; driver yang menentukan posisi
  caret, Veyra hanya mengeksekusi).
- **`keyboard.type`** (22882): tiap char dalam US layout →
  `press(char)` (down+up); char lain → `insertText(char)`.
- **`keyboard.press`** (22898): down modifier, down key, up
  key, up modifier.
- **`RawKeyboardImpl`** (crInput.ts): keydown →
  `Input.dispatchKeyEvent` type `keyDown` (bila ada `text`)
  atau `rawKeyDown`, params `key/code/text/unmodifiedText/
  windowsVirtualKeyCode/location/modifiers`; keyup → `keyUp`;
  `sendText` → `Input.insertText`.
- **Dua perbaikan kecil (sudah diverifikasi parent di M37
  §7, tinggal eksekusi):**
  1. UA sheet (computed.rs:82–87) tanpa aturan `button`:
     bare `<button>` = `display: inline` (Chrome:
     `inline-block`). Perbaikan: SATU aturan
     `button { display: inline-block; }` — JANGAN tambah
     aturan lain.
  2. `DOM.resolveNode` by objectId rusak: `dom_ids`
     (server.rs:962) mem-parse objectId dengan benar, tapi
     arm `resolveNode` (server.rs:1895) membuangnya
     (`let (node_id, backend_node_id, _)`) dan
     `dom_resolve_node` (actor.rs:577, dom.rs:531) tidak
     menerima objectId — padahal engine `dom_resolve_target`
     (dom.rs:404) MENDUKUNG objectId. Perbaikan: teruskan
     objectId lewat arm → actor → engine (tambah parameter
     + field `EngineCommand::DomResolveNode`) + 1 tes.

## 3. Desain

### 3.1 Focus model — `crates/veyra-js`

- `HostState`: `active_element: Option<NodeRef>` (ptr node
  yang fokus; `None` = body).
- `document.activeElement`: getter → node fokus, atau
  `<body>` bila `None` (bila tidak ada body → `null`).
- `HTMLElement.focus()` / `blur()` di `build_element_proto`
  (pola M36): fokus HANYA bila tag termasuk
  `input/textarea/select/button`, `a` dengan `href`,
  punya atribut `tabindex`, atau `contenteditable` (bila
  atribut ada — `isContentEditable` sendiri tetap tidak
  dibangun); selain itu no-op (Chrome). `focus()` pada
  elemen yang sudah fokus = no-op (TIDAK dispatch ulang —
  `focusNode` driver memanggil `focus()` 2×). `focus()`
  mem-blur yang lama dulu: dispatch `blur` + `focusout`
  (bubbles) di lama, lalu `focus` + `focusin` (bubbles) di
  baru. `focus`/`blur` TIDAK bubbles (spec); `focusin`/
  `focusout` bubbles. Semua lewat `dispatch_event_at_node`
  (M28 — JANGAN tulis walk kedua).

### 3.2 Input value model — `crates/veyra-js`

- `HostState`: `input_state: HashMap<usize, InputState>`
  (kunci = ptr node, pola `listeners` M7):
  `InputState { value: String, selection_start: usize,
  selection_end: usize }`. Inisialisasi malas: input →
  atribut `value` atau `""`; textarea → `textContent`.
- Accessor di element proto (dengan cek tag, pola M36):
  - `value` get/set. Set TIDAK dispatch event (spec).
    Set memindahkan caret ke akhir. Input `type=number` +
    nilai non-numerik → `""` (sanitasi Chrome).
  - `type` (input saja): atribut `type` lowercase, default
    `"text"` bila absen.
  - `defaultValue`: atribut `value` (input) / textContent
    awal (textarea) — read-only accessor secukupnya.
  - `selectionStart` / `selectionEnd` get/set (clamp ke
    panjang value; set `selectionStart > selectionEnd` →
    keduanya = nilai itu, per spec).
  - `setSelectionRange(start, end)`, `select()` (start=0,
    end=len). Bukan input/textarea → `select()` /
    `setSelectionRange` throw TypeError (Chrome: Invalid-
    StateError — Veyra memakai TypeError seperti M24,
    tercatat).
- `KeyboardEvent` konstruktor + prototype (di atas
  `Event`): `key`, `code`, `keyCode`, `charCode`, `which`
  (= keyCode), `location`, `repeat`, `ctrlKey/shiftKey/
  altKey/metaKey`, `getModifierState(mod)`. (`UIEvent`
  tidak ada di Veyra — `instanceof Event` harus true,
  dicatat.)
- `InputEvent` konstruktor + prototype (di atas `Event`):
  `data`, `inputType`, `isComposing` (false).

### 3.3 Engine editing — `crates/veyra-js` (runtime) + `veyra-engine-api`

Logika edit tinggal di `BoaRuntime` (punya `HostState` +
konteks Boa); engine hanya merutekan lewat `EngineCommand`
baru (pola `DispatchMouseEvent` M37 — engine `!Send`).

- `BoaRuntime::insert_text(text) -> bool`: target =
  `active_element` bila input text-like/textarea, else
  Ok tanpa aksi (Chrome: no-op). Urutan: dispatch
  `beforeinput` (`InputEvent`, `data=text`,
  `inputType="insertText"`, cancelable) di target → bila
  `defaultPrevented` → berhenti (TIDAK ada insersi, TIDAK
  ada `input`) → ganti seleksi dengan text, caret sesudah
  text → dispatch `input` (sama). Return false bila tidak
  ada target editable.
- `BoaRuntime::dispatch_key_event(kind, key, code, text,
  vk_code, location, modifiers_mask)`: target =
  `active_element` atau `<body>` bila `None`. Mask CDP:
  1=Alt, 2=Ctrl, 4=Meta, 8=Shift → init `*Key` +
  `getModifierState`.
  - `keyDown`/`rawKeyDown`: dispatch `keydown`
    (`KeyboardEvent`, bubbles, cancelable, composed;
    `keyCode` = vk_code; `charCode` = 0).
    - Bila `key` adalah modifier (Shift/Control/Alt/Meta)
      → hanya event, tidak ada edit.
    - Bila `text` non-kosong (satu char printable):
      dispatch `keypress` (charCode = char), lalu
      `beforeinput` (`inputType="insertText"`, cancelable;
      bila prevented → berhenti) → insersi char di caret
      → dispatch `input`. (Enter di textarea:
      `inputType="insertLineBreak"`, insersi `"\n"`;
      Enter di input satu baris: TIDAK ada insersi.)
    - `Backspace`: hapus seleksi, atau 1 char sebelum
      caret → `beforeinput`/`input`
      (`inputType="deleteContentBackward"`).
    - `Delete`: hapus seleksi, atau 1 char sesudah caret
      → `inputType="deleteContentForward"`.
    - `ArrowLeft/Right/Home/End`: pindah caret (±1 /
      ke ujung); bila Shift dalam mask → perpanjang seleksi
      (ujung bergerak, ujung lain tetap). TIDAK ada
      beforeinput/input.
    - `ArrowUp/Down`: input satu baris → no-op; textarea
      → pindah baris (string math atas `\n`, kolom
      dipertahankan).
    - `Tab`, `Enter` (selain textarea), `Escape`, F-key,
      dst → hanya keydown (TIDAK ada traversal fokus,
      TIDAK ada submit form — §8).
  - `keyUp`: dispatch `keyup` saja.
  - `char`: insersi seperti `insert_text` (tanpa key event).
- `Engine::dispatch_key_event` / `Engine::insert_text`
  (lib.rs): teruskan ke runtime bila ada; tanpa runtime →
  Ok tanpa aksi.

### 3.4 DevTools — `crates/veyra-devtools/src/server.rs`

- Arm **`Input.dispatchKeyEvent`**: params `type`
  (`keyDown`/`rawKeyDown`/`keyUp`/`char`), `key`, `code`,
  `text`, `unmodifiedText` (diterima, diabaikan — `text`
  yang dipakai), `windowsVirtualKeyCode` (default 0),
  `location` (default 0), `modifiers` (default 0),
  `commands` (mac — diterima, diabaikan, tercatat).
  Tipe lain → error.
- Arm **`Input.insertText`**: params `text` (wajib string).
- `Input.dispatchTouchEvent` TETAP `unknown method`.

### 3.5 Perbaikan kecil

- UA sheet: tambah `button { display: inline-block; }`
  di `user_agent_stylesheet()` (computed.rs:82). SATU
  aturan saja.
- resolveNode: teruskan `objectId` (server.rs:1895 →
  actor.rs:577 → dom.rs:531 → `dom_resolve_target`).
  + 1 tes integrasi `dom_resolve_node_by_object_id`.

## 4. Tes (baru)

- `crates/veyra-js/tests/keyboard_event.rs` — konstruktor
  + props + `instanceof Event` + `getModifierState`.
- `crates/veyra-js/tests/focus.rs` — activeElement
  (default body), focus/blur/focusin/focusout (+ urutan),
  focus ganda = no-op, non-focusable no-op, blur.
- `crates/veyra-js/tests/input_value.rs` — value get/set
  (tanpa event), defaultValue, type default/lowercase,
  selectionStart/End + setSelectionRange + select(),
  sanitasi number, `select()` pada div → throw.
- `crates/veyra-engine-api/tests/keyboard.rs` — via
  `Engine`: insert_text (ganti seleksi, caret), keydown
  char (rangkaian keydown/keypress/beforeinput/input),
  Backspace/Delete, ArrowLeft + Shift, Enter di textarea
  (`\n`), `beforeinput` prevented → tidak ada insersi.
- `crates/veyra-devtools/tests/integration.rs` (+N) —
  `input_dispatch_key_event_*`, `input_insert_text_*`
  via raw CDP; `dom_resolve_node_by_object_id`.
- Tes UA sheet: bare button `display` via
  `getComputedStyle` == `"inline-block"` (di
  computed_style.rs atau file baru).

## 5. Gate

- **Gate 1 — `crates/veyra-devtools/tests/client/
  playwright-keyboard.mjs` (BARU, pola
  `playwright-click.mjs`):**
  1. `locator('#name').fill('Elfan')` → value == "Elfan",
     `input` + `change` masing-masing 1×.
  2. `locator('#bio').fill('hello')` (textarea) → value.
  3. `locator('#age').fill('25')` (type=number) → "25".
  4. `locator('#name').type('!')` → value == "Elfan!"
     (caret di akhir sesudah fill? — fill memilih SEMUA
     lalu insertText mengganti; `type` sesudahnya fokus
     ulang + `setSelectionRange(0,0)` dari driver → caret
     di 0 → '!' di AWAL: ekspektasi == "!Elfan" —
     IKUTI perilaku driver, JANGAN diasumsikan append.
     Bila ragu, assert dari run pertama yang hijau dan
     catat alasannya di eval.)
  5. `locator('#name').press('Backspace')` sesudah
     ArrowRight ×2 → hapus char yang benar (assert
     eksplisit dari run hijau).
  6. `locator('#name').press('Enter')` → keydown/keyup
     tercatat oleh listener (tanpa submit).
  7. `locator('#dis').fill('x', {timeout: 2000})` →
     throw mengandung "not enabled".
  8. `locator('#ro').fill('x', {timeout: 2000})` →
     throw mengandung "not editable".
  9. Bare `<button style="width:200px;height:100px">` →
     `boundingBox()` == 200×100 (bukti perbaikan UA sheet
     lewat driver).
  Exit 0 + `{"ok":true}` bila semua lolos.
- **Gate 2 — `cdp-input-keyboard.mjs` (BARU)**: raw CDP
  `Input.insertText` + `Input.dispatchKeyEvent`
  (keydown char + Backspace) + `DOM.resolveNode` dengan
  `objectId` saja → `{"ok":true}`.
- **Regresi**: `playwright-dom-mo.mjs` +
  `playwright-stable.mjs` + `playwright-click.mjs` TIDAK
  DIUBAH, harus tetap hijau byte-identik.

## 6. Dokumen

- `docs/KEYBOARD_EVALUATION.md` (baru, §7 untuk parent).
- `DEVTOOLS_EVALUATION.md` §3.18, `ENGINE_DECISIONS.md`
  §47, `ARCHITECTURE.md` §3.42, `ROADMAP.md`,
  `COMPATIBILITY.md`, `JS_EVALUATION.md`.

## 7. Kriteria DONE

Gate 1 hijau + Gate 2 hijau + regresi hijau + baterai
penuh tidak turun (baseline pasca-M37: default 708,
real-text 728, no-default 708, paint 40, bidi 28,
devtools 80, stub 9, window 20, node_dispatch 12,
node_global 12, raf_rect 9, matches_closest 8,
mouse_event 10, computed_style 8, element_from_point 5,
hit_test 4) + fuzz 2000/2000 + M11 hash identik. TIDAK
ADA klaim kompatibilitas di luar yang dibuktikan gate.

## 8. Batasan (tercatat, bukan disembunyikan)

- contenteditable: `isContentEditable` tidak ada → fill/
  type pada contenteditable throw "not an <input>...".
- check/uncheck, selectOption, setInputFiles = milestone
  terpisah.
- Enter TIDAK submit form; Tab TIDAK traversal fokus;
  IME/composition tidak ada.
- `keypress` hanya untuk char printable + Enter (bukan
  untuk semua control key).
- `KeyboardEvent` di atas `Event` (tanpa `UIEvent`);
  `beforeinput` cancelable dihormati; `keyCode` diambil
  dari `windowsVirtualKeyCode` driver (Veyra tidak punya
  tabel layout keyboard sendiri).
- `select()` / `setSelectionRange` pada non-input/
  textarea → TypeError (Chrome: InvalidStateError —
  deviasi penamaan error, tercatat).
