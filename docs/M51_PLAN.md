# M51 — IndexedDB (real, in-memory)

**Status: DONE — built + independently verified by parent
2026-11-10 ~08:00 WIB. Authorized by El's chain "Lanjutkan
semua gap nya" (2026-11-10 03:34:10 WIB).**

The headline: full `browser.newContext({ storageState })`
restore end-to-end. M50 closed the interception half;
the restore now fails on the missing `indexedDB` global
(parent-reproduced: `Unable to restore IndexedDB:
cannot convert 'null' or 'undefined' to object`).

## §0. Audit (parent, verified from source)

### What the driver actually touches (playwright-core 1.65.0,
the injected StorageScript — read with python offset
windows, same method as M49)

**Restore** (`restore(originState)`, ~offset 2587845):
```js
try {
  for (const db of await this._global.indexedDB.databases?.call(this._global.indexedDB) || []) {
    if (db.name) this._global.indexedDB.deleteDatabase(db.name);
  }
  await Promise.all((originState?.indexedDB ?? []).map(dbInfo => this._restoreDB(dbInfo)));
} catch (e) {
  throw new Error("Unable to restore IndexedDB: " + e.message);
}
// then sessionStorage.clear(); localStorage.clear(); setItem lines...
```
`_restoreDB(dbInfo)` (~offset 2588100): `indexedDB.open(dbInfo.name,
dbInfo.version)` → `upgradeneeded` listener creates the
stores (`db2.createObjectStore(store.name, { autoIncrement,
keyPath: store.keyPathArray ?? store.keyPath })`) + indexes
(`createIndex(index.name, index.keyPathArray ?? index.keyPath,
{ unique, multiEntry })`) → `await _idbRequestToPromise(openRequest)`
→ if `db.objectStoreNames.length === 0` return early →
`db.transaction(db.objectStoreNames, "readwrite")` →
`objectStore.add(value, key)` per record (value/key either
inline or `parseEvaluationResultValue(...Encoded)`) →
`db.close()`. NOTE: the prologue deletes ALL existing
databases first, so a restore's `open()` ALWAYS fires
`upgradeneeded` — the no-upgrade path is never exercised
by restore.

**Collect** (`_collectDB(dbInfo)`): `indexedDB.open(dbInfo.name)`
(no version) → `db.objectStoreNames` (spread AND passed to
`db.transaction(...)` — must be **iterable**) → transaction
`"readonly"` → per store: `objectStore.getAllKeys()` →
`objectStore.get(key)` per key → `objectStore.indexNames`
(spread) + `objectStore.index(name)` (`name`/`keyPath`/
`multiEntry`/`unique`) → `{ name, version, stores: [{ name,
records: [{ key?/keyEncoded?, value?/valueEncoded? }],
indexes: [{ name, keyPath?, keyPathArray?, multiEntry,
unique }], autoIncrement, keyPath?, keyPathArray? }] }` →
`db.close()`. It throws if `dbInfo.name` is empty or
`dbInfo.version` is unset — so `databases()` must report a
real version for every database.

`_idbRequestToPromise` awaits the request's `success` /
`error` events (the exact listener shape is the driver's
own; the engine must fire standard `success`/`error`
events on the request object with `result`/`error` set).

**NOT blockers (proven by reading):** OPFS — `_restoreOPFS`
catches a throwing `navigator.storage.getDirectory()` and
returns silently when `originState.opfs === undefined`
(Veyra's navigator has no `storage` — throws, caught,
returns). Service workers — `navigator.serviceWorker` is
undefined → `registrations = []`. Both stay out of scope.

### Current state

`grep -rn "indexedDB" crates/ --include="*.rs"` = **0 hits**
(only docs/eval mentions). No IDB exists anywhere. `origin_of`
exists (veyra-js storage.rs:202, M49 — reuse it, do not
re-implement). `HostState.document_url` exists (runtime.rs:725,
set at :1115) — the bindings' origin source, same as M49.
The Promise helper exists (bindings.rs:3197–3220 — the
global `Promise` constructor + `Promise.resolve(value)` /
`Promise.reject(reason)` static calls, used by `fetch()`).
The async drain exists (`await_promise_value`, runtime.rs:1221
— loops `drain_jobs()` + `tick()` while a promise is pending;
M35 tick-pump). MutationObserver delivery via Boa GenericJob
(M23) is the proven pattern for scheduling a later JS event
from Rust.

### Design constraints the audit settles

- **Per (context, origin), in-memory only** — the same
  model as M49 localStorage. Engine owns one
  `Rc<RefCell<IdbMaps>>`; the hook installed in
  `setup_js_for` captures the tab's context id + tab id
  (origin derived per call from `document_url` via
  `origin_of`). Cleared on `dispose_browser_context` /
  `drop_tab_js` / `clear_data`. Opaque origin → accessing
  `indexedDB` throws `TypeError ("SecurityError:...")`
  (M49 precedent).
- **Values are stored as Boa `JsValue`s by reference,
  not structured-cloned** (documented deviation): a page
  that mutates an object after `put` will see the mutation
  on a later `get` — Chrome copies. No serialization is
  needed in the engine because the same runtime reads
  them back; the driver's trivial/encoded round-trip
  works through the values themselves.
- **Keys:** numbers, strings, `Date`s, `Array`s, `ArrayBuffer`s
  (the driver sends plain JSON-ish keys). Key comparison
  follows the IDB key-order (numbers < dates < strings <
  binary < arrays). Out-of-range/invalid keys throw
  `DataError` (a `TypeError` carrying the name, M24
  precedent — no DOMException in Veyra).
- **Request completion is async even though the work is
  in-memory:** every IDB operation returns a request
  whose `success`/`error` event fires on a LATER turn
  (via Boa GenericJob, M23 pattern, drained by
  `drain_jobs` / the M35 tick-pump). A synchronously
  resolved request would break the driver's
  `_idbRequestToPromise` ordering (it attaches listeners
  after `open()` returns) — this is load-bearing, not
  cosmetic. `databases()` returns a real `Promise`
  (via the `Promise.resolve` helper).

## §1. Design

### Store (NEW `crates/veyra-js/src/indexed_db.rs`,
pure Rust + tests)

```rust
pub struct IdbDatabase { pub name: String, pub version: u64, pub stores: Vec<IdbStore> }
pub struct IdbStore {
    pub name: String, pub key_path: Option<KeyPath>, // String | Vec<String>
    pub auto_increment: bool, pub next_auto: u64,
    pub records: BTreeMap<IdbKey, JsValue>, // ordered by IDB key order
    pub indexes: Vec<IdbIndex>,
}
pub struct IdbIndex { pub name: String, pub key_path: KeyPath, pub unique: bool, pub multi_entry: bool }
pub struct IdbMaps { /* local: (context, origin) -> Vec<IdbDatabase> */ }
```

- `open(name, version?)`: version absent → open current
  or create at version 1; version present and > current
  → versionchange (`upgradeneeded`, then `success`);
  version < current → `error` (`VersionError`); version
  0 or non-integer → `TypeError`. `createObjectStore` /
  `deleteObjectStore` / `createIndex` / `deleteIndex`
  are legal ONLY inside `upgradeneeded` (else
  `InvalidStateError`).
- `deleteDatabase(name)`: removes the database (if any),
  request succeeds with `result: undefined`.
- `databases()`: `[{ name, version }]` for the origin.
- Key extraction: `keyPath` string (dotted path incl.
  `a.b`?) — dotted-path extraction is tier 2; tier 1 is
  a top-level property + array keyPaths. `autoIncrement`:
  counter per store, starting at 1, assigned when no
  explicit key and no keyPath value.
- `add` (fail on duplicate key: `ConstraintError`) vs
  `put` (overwrite). `get` / `getAll` / `getAllKeys` /
  `delete` / `clear` / `count` — tier 1 is `add` + `get`
  + `getAllKeys` (the driver contract); the rest is
  tier 2 (see §1.3).

### Bindings (NEW module in `crates/veyra-js/src/`,
wired in `bindings.rs` `install_globals`)

- Global `indexedDB` (an `IDBFactory` object): `open`,
  `databases`, `deleteDatabase`. No hook installed →
  accessing it throws `TypeError` ("no storage hook"),
  never a fake empty factory (M49 precedent). Opaque
  origin → `TypeError ("SecurityError:...")`.
- `IDBOpenDBRequest` / `IDBRequest`: `result`, `error`,
  `readyState` (`"pending"`/`"done"`), `source`,
  `transaction` (the versionchange transaction during
  `upgradeneeded`); `onsuccess`/`onerror`/`onupgradeneeded`
  properties + `addEventListener`/`removeEventListener`
  (own listener list on the request — NOT the Node
  EventTarget; same small shape as the storage Proxy's
  native data).
- `IDBDatabase`: `objectStoreNames` (iterable,
  array-like — the driver spreads it AND passes it to
  `transaction()`), `transaction(storeNames, mode)`,
  `close()`, `createObjectStore`/`deleteObjectStore`
  (upgradeneeded only).
- `IDBTransaction`: `objectStore(name)`, `mode`,
  `db`, `error`, `oncomplete`/`onerror`/`onabort`
  (tier 2: fire `complete` when the transaction's
  pending requests drain with no error — if this proves
  fiddly, record it as a named gap instead of faking
  it).
- `IDBObjectStore`: `add`/`put`/`get`/`getAll`/
  `getAllKeys`/`delete`/`clear`/`count`, `index(name)`,
  `indexNames` (iterable), `keyPath`, `autoIncrement`,
  `createIndex`/`deleteIndex` (upgradeneeded only).
- `IDBIndex`: `name`, `keyPath`, `multiEntry`, `unique`,
  `get`/`getAll`/`getAllKeys`/`count` (tier 2 — index
  reads are lookups over the store's records by the
  extracted index key; `unique` is enforced on write).
- `IDBKeyRange` global (tier 2): `only`/`lowerBound`/
  `upperBound`/`bound` + `includes` — needed by
  `getAll(range)` / cursor ranges.
- `IDBCursor` (tier 2): `openCursor`/`openKeyCursor`
  on store + index; `continue`/`advance`, `key`/
  `primaryKey`/`value`, `delete`/`update`. The driver
  does NOT use cursors — this tier exists for real
  pages, and may land as a named follow-up if it
  threatens the headline.

### §1.3 Tiers (explicit, to keep the milestone shippable)

- **Tier 1 (gated, must land):** the driver contract —
  `open` (+ `upgradeneeded` + version rules),
  `databases`, `deleteDatabase`, `createObjectStore`,
  `createIndex`, `transaction`, `objectStore`, `add`,
  `get`, `getAllKeys`, `indexNames`/`index`,
  `objectStoreNames`, `close`, request `success`/`error`
  events (async delivery), `databases()` Promise.
- **Tier 2 (include if straightforward, else a named
  follow-up recorded in the eval — do NOT let it block
  the headline):** `put`/`delete`/`clear`/`count`/
  `getAll`, `IDBKeyRange`, cursors, index reads,
  dotted keyPaths, `transaction.oncomplete`, `onversionchange`.

### Engine wiring (mirror M49)

`Engine.idb_maps: Rc<RefCell<IdbMaps>>` + hook installed
in `setup_js_for` (captures the tab's context id + tab
id); `drop_tab_js` drops the tab's session-scoped
nothing (IDB is per-context, not per-tab — only
`dispose_browser_context` drops the context's
databases, plus `clear_data` clears all). No new
threads, no `unsafe`, no new deps. No CDP/BiDi domain
(the driver never uses one for IDB).

## §2. Gates

Post-M50 baselines: default **935**, real-text **955**,
no-default **935**, stub **15**, paint **36**, bidi **36**,
devtools **106**. M11 hashes unchanged. Fuzz 2000/2000.

- **Gate 0 — Rust:** store unit tests (open/version
  rules, upgradeneeded-only creation, add duplicate →
  ConstraintError, autoIncrement sequence, key ordering,
  `databases()` listing, deleteDatabase); binding tests
  (the M49 `storage.rs` test shape — real Boa runtime,
  real `indexedDB` global).
- **Gate 1 — Playwright (NEW `crates/veyra-devtools/
  tests/client/playwright-indexeddb.mjs`):** steps
  (all exact): (1) `indexedDB.open` + create store +
  `add`/`get` round-trip in the page; (2) `databases()`
  lists the database with the right version;
  (3) `deleteDatabase` removes it; (4) version bump
  fires `upgradeneeded` and adds a second store;
  (5) `getAllKeys` + `get` return the written records;
  (6) an opened database is visible from a second tab
  in the SAME context and invisible from a DIFFERENT
  context; (7) **THE HEADLINE: `browser.newContext({
  storageState })` restore end-to-end** — a context
  with localStorage items (the M49 state) restores
  into a fresh context and the page shows the restored
  items (exit 0 iff the restore SUCCEEDS now); (8) the
  same restore with a state that CARRIES indexedDB
  data (a database with one store + records, collected
  via `storageState()`) restores the records into the
  fresh context. Exit 0 iff all pass.
- **Gate 2 — raw CDP (NEW `crates/veyra-devtools/tests/
  client/cdp-indexeddb.mjs`):** `indexedDB.databases()`
  shape, `open` + `upgradeneeded` + `success` event
  ordering (events fire on a LATER turn — assert the
  request's `readyState` is `"pending"` synchronously
  after `open()` returns), `deleteDatabase`, an
  `open` with a LOWER version → `error` event.
- **Gate 3 — battery + regressions + fuzz:** full
  battery (deltas only for the new tests), M11 style +
  geometry hashes, `./target/release/veyra fuzz
  --iterations 2000 --seed 42` → 2000/2000, 0 panics;
  regressions **13/13 Gate 1** (12 old +
  `playwright-intercept.mjs` — i.e. all of
  `playwright-{click,contexts,dom-mo,early-dcl,
  innertext,keyboard,multitab,network,screenshot-mo,
  stable,storage,touch}` + `playwright-intercept.mjs`)
  + **23/23 Gate 2** (22 old + `cdp-intercept.mjs`) +
  BiDi + early-DCL (CDP + Playwright) + preload.
  Temp instrumentation (if any) uses the `[m51-…]`
  prefix and is removed + `grep -rn "m51-" crates/`
  = 0 before and after the gates.

## §3. Delivery

- Eval doc: NEW `docs/INDEXEDDB_EVALUATION.md` §§1–6
  (same shape as the per-milestone evals); parent
  writes §7 after independent verification.
- Flip this plan to DONE after the parent's DONE decision.
- `ENGINE_DECISIONS.md` §59, `ARCHITECTURE.md` §3.54,
  `ROADMAP.md` M51 entry, `COMPATIBILITY.md` (Storage
  row: restore green; Playwright row M51 note),
  MEMORY.md + GOAL.md, goal entry.
- Report to El in Indonesian, measured numbers only,
  then continue the chain (M52 navigation history)
  without waiting for a new tap.

## §4. Out of scope (do NOT fold in)

- OPFS (`navigator.storage.getDirectory` — proven
  non-blocking for the restore; separate milestone).
- Service workers (same — proven non-blocking).
- Disk persistence (in-memory only, same as storage).
- Structured clone (values stored by reference —
  documented deviation).
- `IDBTransaction.oncomplete` if it proves fiddly
  (tier 2, record honestly).
- Cursors / `IDBKeyRange` / index reads if they
  threaten the headline (tier 2, record honestly).
- Any change to the cascade, layout, cookies,
  localStorage, interception, or the drivers.
