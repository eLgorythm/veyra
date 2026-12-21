# M49 — `localStorage` + `sessionStorage` (Web Storage)

**Status: DONE — verified by parent 2026-11-10 ~04:10 WIB.
M49 DONE (eval §7). Build by subagent (done 2026-11-10
03:18 WIB), parent verification + wrap-up completed.
See docs/STORAGE_EVALUATION.md §§1–7.**

M43 gap #3 (last of the three). Closes M42's F2:
`storageState()` read on a navigated context could not work
without localStorage — after M49 it can.

## §0. Audit (parent, verified from source)

### The gap

- `localStorage` / `sessionStorage`: **0 hits in engine
  source** — the only mentions are doc comments
  (`veyra-js/src/lib.rs:10`, `bindings.rs:24`) and the
  **test that pins their absence**:
  `unimplemented_web_apis_are_reference_errors`
  (`crates/veyra-js/src/runtime.rs:3049`) asserts both are
  `undefined` + `ReferenceError`. **M49 MUST update that
  test** (remove the two names from the list) — name it
  explicitly; forgetting it is a guaranteed red battery.
- The M43 probe and my M48 probe re-run both confirm the
  live behavior: `typeof localStorage` is `"undefined"`,
  access throws `ReferenceError: localStorage is not defined`.

### Driver contract (playwright-core 1.65.0, read from
`lib/coreBundle.js` — NOT inferred)

- **storageState origins are PURE JS evaluation, no CDP
  Storage domain.** `getDOMStorageItems` / `DOMStorage` /
  `setDOMStorageItem` / `clearDataForOrigin`: **0 hits**.
  Playwright 1.65.0 never calls them.
- The `StorageScript` (offset 2609408) is the whole contract:
  - READ (collect, offset 2582926):
    `Object.keys(this._global.localStorage).filter(name =>
    !name.startsWith(kCoverageStashPrefix)).map(name =>
    ({ name, value: this._global.localStorage.getItem(name) }))`.
    **Consequence: `Object.keys(localStorage)` MUST return
    the stored keys.** The keys must be real own enumerable
    properties of the Storage object (see §1 design).
  - WRITE (restore, offset 2587845):
    `this._global.sessionStorage.clear();
    this._global.localStorage.clear(); for (const {name,
    value} of originState.localStorage || [])
    this._global.localStorage.setItem(name, value);`
  - `hasStorage` (offset 2609408):
    `storage.localStorage.length` must exist and be exact.
  - `page.localStorage.getItem/setItem` (offsets 3300374+)
    go through the same evaluate path.
- `localStorage[k] = v` (indexed assignment, offset 1764254)
  is used by Playwright's launchApp dashboard code, not by
  the storageState path — but a correct Storage must support
  it anyway (see §1: per-key accessors make it work for
  free).

### Shape of the codebase (the pattern to mirror)

- Hooks: `HostState` (`crates/veyra-js/src/runtime.rs:725+`)
  holds `Option<...Hook>` fields (`style_hook`, `layout_hook`,
  `hit_test_hook`, `fetch_hook`, …); the engine installs them
  in `setup_js_for` (engine-api `lib.rs:1138` area) as
  `Rc<dyn Fn>` closures capturing `Rc`-shared state. The
  storage hook follows this shape exactly.
- `HostState.document_url: Option<String>` (runtime.rs:725,
  set at :1098/:2506 from `Document.url`, document.rs:17)
  is how the bindings learn the current document's URL.
- `install_globals` (`bindings.rs:4867`) builds prototypes
  via `build_*_proto` + `ObjectInitializer`; `define_accessor`
  (bindings.rs:375) defines accessor properties with
  `obj.define_property_or_throw(JsString, desc, ctx)` — the
  same helper defines the per-key accessors (§1).
- **No origin/host parser exists anywhere** (grep for `fn
  origin` / scheme handling in veyra-net, engine-api,
  veyra-resource: empty). M49 adds a small pure
  `origin_of(url) -> Option<String>` with unit tests.
- **BiDi needs nothing new.** BiDi storage methods live in
  `crates/veyra-bidi/src/dispatch.rs` (`storage.getCookies` /
  `setCookie` / `deleteCookies`, M42) — cookies only; the
  BiDi surface has no localStorage API. **CDP needs nothing
  new either** (see the 0-hit finding above) — adding
  `Storage.getDOMStorageItems` etc. is a named follow-up,
  NOT part of M49.

## §1. Design

### Store (new module `crates/veyra-js/src/storage.rs`)

```rust
pub enum StorageKind { Local, Session }
pub struct Store { entries: Vec<(String, String)>, bytes: usize }
// entries are insertion-ordered; set() on an existing key
// updates in place (keeps position — the spec rule).
// bytes = Σ (key.len() + value.len()) in BYTES (approximation
// of the spec's UTF-16 code-unit count — documented).
pub struct StorageMaps {
  pub local: HashMap<(String /* context id */, String /* origin */), Rc<RefCell<Store>>>,
  pub session: HashMap<(u64 /* tab id */, String /* origin */), Rc<RefCell<Store>>>,
}
pub type StorageHook = Rc<dyn Fn(StorageKind, &str /* origin */) -> Rc<RefCell<Store>>>;
pub fn origin_of(url: &str) -> Option<String>;
pub const MAX_STORAGE_BYTES_PER_ORIGIN: usize = 5 * 1024 * 1024; // 5 MiB, the spec quota
```

- `origin_of`: `http(s)` only; host lower-cased; default
  ports stripped (`:80` for http, `:443` for https);
  everything else (`file:`, `about:`, `data:`, unparseable,
  `None`) → `None` = opaque origin. IPv6 hosts are kept
  verbatim (no port-strip inside brackets) — the unit tests
  pin the exact rules.
- Quota: `Store::set` returns `Err` when the new total would
  exceed 5 MiB; the binding throws `TypeError
  ("QuotaExceededError: ...")` — Veyra has no `DOMException`
  class (M24 precedent: TypeError carrying the name).
- The engine owns ONE `Rc<RefCell<StorageMaps>>` (new field
  on `Engine`); `setup_js_for` installs the hook capturing
  that `Rc` + the tab's context id + tab id. The hook
  creates the (context, origin) / (tab, origin) entry on
  first use. Clearing: `dispose_browser_context` drops that
  context's local entries; `close_tab` (via `drop_tab_js`)
  drops that tab's session entries; `clear_data`, if it
  exists, clears both maps (the builder verifies whether the
  method exists and wires it; if it does not exist, that is
  one line in the eval, not a new feature).
- **Persistence: in-memory only** (documented deviation —
  same as cookies and the HTTP cache). localStorage survives
  tab close + navigation within the process and dies on
  context dispose / process exit. Disk persistence (SQLite)
  is a named follow-up, NOT folded in.

### Bindings (`bindings.rs`)

- `build_storage_proto` (next to the other `build_*_proto`):
  methods `getItem` / `setItem` / `removeItem` / `clear` /
  `key`, plus a `length` accessor. Missing key → `null`
  (`getItem` and out-of-range `key(n)`); args stringified
  (the bindings' existing `arg_string` coercion).
- `install_globals` creates TWO instances with that proto:
  `window.localStorage` and `window.sessionStorage`.
- **Per-key accessor properties (the load-bearing design):**
  when `setItem(k, v)` succeeds, define on the instance an
  **enumerable + configurable accessor** (via
  `define_accessor`) whose getter returns
  `store.get(k)` and whose setter calls `store.set(k, v)`.
  `removeItem` / `clear` delete those properties
  (`delete_property_or_throw` or the file's equivalent —
  the builder verifies the Boa API name at build time).
  This makes `Object.keys(localStorage)` return the keys
  (required by the StorageScript collect), makes
  `localStorage.foo` read the value, and makes
  `localStorage.foo = "x"` write through the store.
  A key that was never set has NO property (so `Object.keys`
  is exact and `"foo" in localStorage` is false until set).
- **Opaque origin:** when `origin_of(document_url)` is
  `None`, accessing `window.localStorage` /
  `window.sessionStorage` throws `TypeError ("SecurityError:
  ...")` — fail closed, Chrome-like. The getter for the
  global itself throws (the object is never handed out for
  an opaque origin). The gates use `http://` fixture
  servers, so this does not affect them.
- **No style hook needed.** No layout involvement.
- The `storage` **event is OUT of scope** (cross-tab
  broadcast — named follow-up, not built here).

### Files

- NEW `crates/veyra-js/src/storage.rs` (+ `mod` wiring in
  `veyra-js/src/lib.rs`).
- `crates/veyra-js/src/runtime.rs`: `HostState.storage_hook`
  field + setter (same shape as `set_style_hook`) + the
  `unimplemented_web_apis_are_reference_errors` test update.
- `crates/veyra-js/src/bindings.rs`: `build_storage_proto`,
  the two globals in `install_globals`, per-key accessor
  sync, opaque-origin throw.
- `crates/veyra-engine-api/src/lib.rs`: the `StorageMaps`
  field, hook installation in `setup_js_for`, clearing in
  `dispose_browser_context` / `drop_tab_js` (+ `clear_data`
  if it exists).
- NEW gate scripts (see §2). NO changes to veyra-style,
  veyra-layout, veyra-dom, veyra-net, the CDP/BiDi servers,
  or the drivers.

## §2. Gates

Post-M48 baselines: default **908**, real-text **928**,
no-default **908**, stub **9**, paint **36**, bidi **36**,
devtools **106**. M11 hashes unchanged. Fuzz 2000/2000.

- **Gate 0 — Rust:** `origin_of` unit tests (http/https,
  default-port strip, case, IPv6, `file:`/`about:`/garbage
  → `None`); `Store` unit tests (insertion order, update
  in place, `key(n)` incl. out-of-range → `None`, quota
  boundary: 5 MiB − 1 ok / +1 over → `Err`, `clear`);
  bindings-level tests with a manually installed hook
  (same shape as the existing hook tests): the full API,
  `Object.keys` enumeration, indexed assignment, the
  opaque-origin `SecurityError` throw, quota throw.
- **Gate 1 — Playwright (NEW `crates/veyra-devtools/tests/
  client/playwright-storage.mjs`):** local fixture servers
  on TWO origins (two ports — `127.0.0.1:A` vs
  `127.0.0.1:B` are different origins). Steps (all exact):
  set/get/length/key/clear/removeItem; `Object.keys`
  enumeration; indexed assignment + read-back; quota
  throw (one 5 MiB + 1 value); persistence across reload
  (same origin, navigate away + back → values survive);
  **isolation:** localStorage in a fresh context is empty;
  sessionStorage does not survive a new tab but DOES
  survive reload in the same tab; cross-origin isolation
  (origin B cannot see origin A's keys); **`storageState`:
  `context.storageState()` on a navigated context returns
  `origins` with the items (closes M42 F2), and
  `browser.newContext({ storageState })` restores them
  into a fresh context (StorageScript restore path).**
  Exit 0 iff all pass.
- **Gate 2 — raw CDP (NEW `crates/veyra-devtools/tests/client/
  cdp-storage.mjs`):** `Runtime.evaluate` exact strings
  (same fixture cases: set/get/keys/length, session
  isolation, quota throw message, opaque-origin
  `SecurityError` on `about:blank`).
- **Gate 3 — battery + regressions + fuzz:** full battery
  (deltas only for the new tests), M11 style + geometry
  hashes, `./target/release/veyra fuzz --iterations 2000
  --seed 42` → 2000/2000, 0 panics; regressions **9/9
  Gate 1** (8 old + `playwright-innertext`) + **19/19
  Gate 2** (18 old + `cdp-innertext`) + BiDi
  `puppeteer-contexts-bidi.mjs` + early-DCL (CDP +
  Playwright) + preload `cdp-preload.mjs`. Temp
  instrumentation (if any) uses the `[m49-…]` prefix and
  is removed + `grep -rn "m49-" crates/` = 0 before and
  after the gates.

## §3. Delivery

- Eval doc: append M49 §§1–6 to a new `docs/
  STORAGE_EVALUATION.md` (same shape as the per-milestone
  evals); parent writes §7 after independent verification.
- Flip this plan to DONE after the parent's DONE decision.
- `ENGINE_DECISIONS.md` §57, `ARCHITECTURE.md` §3.52,
  `ROADMAP.md` M49 entry, `COMPATIBILITY.md` (Wikipedia row
  + Playwright row: storageState origins green), MEMORY.md
  + GOAL.md, goal entry.
- Report to El in Indonesian, measured numbers only.

## §4. Out of scope (do NOT fold in)

- CDP `Storage.getDOMStorageItems` / `setDOMStorageItem` /
  `clearDOMStorageItems` (Playwright 1.65.0 never calls them
  — 0 hits in coreBundle.js).
- BiDi storage items (no such API in the BiDi surface).
- The `storage` event (cross-tab broadcast).
- Disk persistence (SQLite or otherwise).
- IndexedDB / OPFS (the StorageScript mentions them; they
  are separate milestones, not this one).
- Any change to the cascade, layout, cookies, or the drivers.
