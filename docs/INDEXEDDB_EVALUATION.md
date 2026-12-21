# M51 — IndexedDB Evaluation (§§1–6)

Real in-memory IndexedDB for the Veyra engine: `indexedDB.open`,
`databases()`, `deleteDatabase`, transactions, object stores, indexes,
key ranges, cursors — enough that Playwright's `storageState()`
collect/restore works end to end, including the headline
`browser.newContext({ storageState })` restore that M49/M50 left
blocked on the missing `indexedDB` global.

Status: **all gates green** (Gate 0 9+16, Gate 1 8/8, Gate 2 6/6,
Gate 3 battery + regressions + fuzz green with one documented
exception: M50's `playwright-intercept.mjs` step 8, which pins the
pre-M51 behaviour — see §4.4). §7 (the DONE decision) is the
parent's, not written here.

Logs: `~/workspace/m51-logs/` (gate logs, battery logs, `m11-*.txt`,
`fuzz.txt`, `regressions/*.log`).

## §1 — The gap, and the driver contract (re-verified from source)

### §1.1 — What was blocked

Before M51 there was no `indexedDB` in the engine at all. That was
the last blocker for the Playwright storage-state restore: M49 proved
`storageState()` collect works for localStorage, M50 removed the
request-interception blocker (`Network.setCacheDisabled` -32601), and
the restore then failed in the driver's IndexedDB prologue
(`Unable to restore IndexedDB: cannot convert 'null' or 'undefined'
to object` — the prologue calls `indexedDB.databases()` and, finding
no global, throws before any localStorage line runs).

### §1.2 — The driver contract, re-read from `coreBundle.js` (1.65.0)

All of the following was re-verified against the bundled driver
during this milestone (several points were not in the plan's audit):

- **Collect is opt-in.** `BrowserContext.storageState()` takes
  `{ indexedDB?: boolean }`, default `false`; the StorageScript's
  `collect(record)` only serialises IndexedDB `if (record.indexedDB)`.
  A plain `storageState()` returns localStorage only — the first
  Gate 1 step-8 run "failed" on exactly this, before the script was
  corrected to `storageState({ indexedDB: true })`.
- **Restore prologue** (per db in the state): `indexedDB.databases()`
  (awaited; must return `[{ name, version }]` with a real version) →
  `deleteDatabase(name)` per existing db (NOT awaited) →
  `_restoreDB`: `indexedDB.open(name, version)` → `upgradeneeded`
  creates stores (`createObjectStore(name, { autoIncrement, keyPath })`)
  + indexes (`createIndex(name, keyPath, { unique, multiEntry })`) →
  await open request → if `db.objectStoreNames.length === 0` return →
  `db.transaction(storeNames, "readwrite")` → `objectStore.add(value,
  key)` per record → `db.close()`. The prologue deletes ALL existing
  DBs first, so a restore's `open()` ALWAYS fires `upgradeneeded`.
  It throws if name is empty or version unset.
- **`_restoreDB` always calls `add(value, key)` — but `_collectDB`
  only records `key` when `objectStore.keyPath === null`.** For a
  keyPath store the restore call is effectively `add(value,
  undefined)`, which WebIDL treats as absent. The binding already
  treats an explicit `undefined` key as absent; the Gate 0 restore
  test was written to the exact driver shape (record without `key`).
- **Collect (`_collectDB`):** `indexedDB.open(name)` (no version) →
  `db.objectStoreNames` (must be ITERABLE — spread AND passed to
  `transaction()`) → `transaction("readonly")` → per store
  `objectStore.getAllKeys()` + `objectStore.get(key)` → `indexNames`
  (spread) + `objectStore.index(name)` (`keyPath` must be `null` when
  absent). A collect failure throws `Unable to serialize IndexedDB:
  <inner>`.
- **Collect runs in the utility world.** Server-side `storageState`
  evaluates the collect script with
  `nonStallingEvaluateInExistingContext(collectScript, "utility")`
  in each existing page; origins not covered fall back to
  `visitOrigins`, which opens a NEW page, installs a request
  interceptor fulfilling `<html></html>`, navigates to the origin,
  and evaluates there. A collect error in an existing page is
  swallowed (`try { } catch { }`) and retried in the fresh page — so
  a failing collect surfaces from the fresh page, with a
  `navigating to …` call log, not from the page that seeded the data.
  (Verified: an isolated-world collect via raw CDP
  `Page.createIsolatedWorld` works.)
- **`_idbRequestToPromise` attaches `success`/`error` listeners
  AFTER `open()` returns** — requests must complete async
  (GenericJob), never synchronously. `databases()` returns a real
  Promise.
- **Not blockers (re-confirmed):** OPFS (restore catches a throwing
  `navigator.storage.getDirectory()` and returns when
  `originState.opfs` is undefined) and service workers
  (`navigator.serviceWorker` undefined → `[]`). Neither was built.

## §2 — Design

Per the plan (§1), with the deviations below (each found or confirmed
while implementing, not assumed).

- **Ownership:** per (context, origin), in-memory only. The engine
  owns one `Rc<RefCell<IdbMaps>>`; the hook is installed in
  `setup_js_for` (captures the tab's context id + tab id; origin per
  call from `document_url` via `origin_of`). Cleared on
  `dispose_browser_context` / `clear_data` (NOT on tab close).
  Opaque origin → `TypeError ("SecurityError:…")`; no hook →
  `TypeError ("no storage hook")`, never a fake empty factory.
- **Values are stored as cloned `IdbValue`, NOT host `JsValue` by
  reference** (deviation from the plan §1 sketch, decided before this
  session and confirmed while implementing): a host `JsValue::Object`
  points into the creating realm's `__veyra_refs`, which dies on
  navigation (M47 `force_collect`) while `IdbMaps` outlives realms,
  and realm-local ids are reused — by-reference storage could return
  a wrong object after navigation. Cloning matches Chrome's
  observable structured-clone behaviour. `IdbValue`:
  Undefined/Null/Bool/Number/String/Bytes/Date/Array/Object;
  `IdbKey`: Number/Date/String/Binary/Array; cycles, functions,
  symbols, bigints → `DataCloneError`. `Date` via `is::<Date>()` +
  `getTime`; `ArrayBuffer` via `JsArrayBuffer::from_object`; typed
  arrays via `JsTypedArray`.
- **Mutations apply synchronously to the Rust store; only event
  delivery is async (GenericJob, M23 pattern).** This makes the
  restore prologue's un-awaited `deleteDatabase` deterministic: the
  next `open()` already sees the DB gone, so `upgradeneeded` always
  fires.
- **Request completion is async even though the work is in-memory.**
  Every IDB operation returns a request whose `success`/`error`
  event fires on a later turn (GenericJob, drained by `drain_jobs` /
  the M35 tick-pump). `databases()` returns a real Promise.
- **Open version rules:** absent → open current or create v1;
  greater → `upgradeneeded` then success; lower → error
  `VersionError`; 0/non-integer → `TypeError`. Version is bumped
  synchronously before `upgradeneeded` runs (no rollback on a
  throwing listener — documented). `createObjectStore` /
  `deleteObjectStore` / `createIndex` / `deleteIndex` legal ONLY
  inside `upgradeneeded` (else `InvalidStateError`).
- **Keys:** numbers/strings/Dates/Arrays/ArrayBuffers, IDB key
  order; invalid keys → `TypeError` carrying the name (M24
  precedent, no `DOMException`).
- **Transactions commit at the next *task*, not at request
  completion — and Boa's executor forces a two-hop deferral**
  (the real spec bug of this milestone, §3.3): when a request
  completes and pending hits 0, the commit job is scheduled, but it
  must NOT commit yet. Boa's `SimpleJobExecutor` drains promise jobs
  in snapshot batches *before* generic jobs each iteration, so a
  `Promise.all` continuation following the last request's success
  runs a full executor iteration AFTER the first commit job. A
  one-hop deferral therefore still commits too early (Gate 1 step 8
  failed on exactly this). The commit job now defers twice: hop 0
  schedules hop 1 and returns; hop 1 commits, still inside the same
  `run_jobs` drain. Both hops re-check `pending == 0 && active`, so
  a request placed by a continuation in between cancels the commit
  and its own completion schedules a fresh commit. `error`/`abort`
  are never deferred. Residual limit (named, §5.3): a continuation
  chain three or more microtask hops deep before placing a request
  can still outrun the two hops.
- **`IDBObjectStore.index()` does NOT require an active
  transaction** (§3.3): it is a plain lookup, and the driver calls it
  after awaiting all record reads. MDN lists `InvalidStateError`
  for `index()` only when the store was deleted, and `NotFoundError`
  for an unknown index. The index's own request methods (`get`,
  `getAll`, …) still check the transaction.

## §3 — Implementation

### §3.1 — Files changed

| File | Change |
|---|---|
| `crates/veyra-js/src/indexed_db.rs` (1,096 lines) | Pure store (pre-existing this session): `IdbValue`, `IdbKey`, `KeyPath`, `IdbKeyRange` (`lower`/`upper` are `Option<(IdbKey, bool)>`), `IdbStore`/`IdbDatabase`/`IdbMaps`, `IdbOrigin`, `IdbHook = Rc<dyn Fn(&str) -> IdbOrigin>`. Added this session: `IdbStore::create_index`, `delete_index`, `index_entries_all` (pub wrapper over private `index_entries`, needed for cursors). 9/9 unit tests. |
| `crates/veyra-js/src/indexed_db_bindings.rs` (3,635 lines, NEW) | `indexedDB` factory (`open`/`databases`/`deleteDatabase`), protos for request/db/tx/store/index/cursor/keyrange, `install_indexed_db`; value/key conversion (cycle/depth guards, `DataCloneError`); listener bookkeeping (`__cb_<id>` in `__veyra_refs`); real `Event` objects via `wrap_event` + own `target`/`currentTarget` data properties (the proto's `target` accessor is getter-only — `set` would silently no-op); async completion via Boa `GenericJob` (`schedule_idb_completion` / `schedule_idb_tx_complete` / `schedule_idb_tx_abort`); §3.3 fixes. |
| `crates/veyra-js/src/lib.rs` | `mod indexed_db_bindings` (`#[cfg(feature = "js")]`). |
| `crates/veyra-js/src/bindings.rs` | `install_globals` calls `install_indexed_db` (after storage, before window EventTarget). |
| `crates/veyra-engine-api/src/lib.rs` | `idb_maps: Rc<RefCell<IdbMaps>>` field + init + re-export of `IdbHook, IdbMaps, IdbOrigin`; hook in `setup_js_for` (captures tab's context id + tab id); `drop_context` in `dispose_browser_context`; `clear()` in `clear_data`. Tab close drops nothing (per-context, NOT per-tab). |
| `crates/veyra-js/tests/indexed_db.rs` (473 lines, NEW) | Gate 0 binding tests, 16/16 (real Boa runtime, real `indexedDB` global). |
| `crates/veyra-devtools/tests/client/playwright-indexeddb.mjs` (279 lines, NEW) | Gate 1, 8 steps, uses `target/release/veyra`. |
| `crates/veyra-devtools/tests/client/cdp-indexeddb.mjs` (232 lines, NEW) | Gate 2, 6 steps, raw CDP via `ws` from the bidi client's node_modules. |
| `docs/INDEXEDDB_EVALUATION.md` | NEW (this file, §§1–6). |

Whole workspace builds clean, **0 warnings / 0 errors** (debug +
release). No new threads, no `unsafe`, no new deps. No temp
instrumentation was added at any point (`grep -rn "m51-" crates/`
= 0 before and after the gates).

### §3.2 — Tier 2: what landed

Landed (all covered by Gate 0 and/or Gate 1): `put` / `delete` /
`clear` / `count` / `getAll`, `IDBKeyRange` (`only` / `lowerBound` /
`upperBound` / `bound` + getters), cursors (`openCursor` /
`openKeyCursor`, `continue()` incl. seek-key, `key` / `primaryKey` /
`value` / `direction` / `source`; entries are `(sort key, primary
key)` pairs in walk order, `value` read LIVE from the store at access
time, cursor requests hold the tx pending count until exhausted via
`cursor_held`), index reads (`get` / `getAll` / `getAllKeys` /
`count` / `openCursor` / `openKeyCursor`), dotted keyPaths (via
`extract_key_path`), `transaction.oncomplete` (+ `onerror` /
`onabort`).

NOT landed — named follow-ups (§5): cursor `advance()` /
`delete()` / `update()`; `onversionchange` (no `versionchange` event
dispatch); `deleteObjectStore` exists but is untested by the gates.

### §3.3 — The two real bugs the gates found (both fixed in the bindings)

1. **Transaction auto-commit was synchronous when pending hit 0**
   (found by Gate 0: 5 tests failed with `InvalidStateError: The
   transaction is not active`). Chrome commits at the next *task*,
   not at request completion, so a promise continuation (which runs
   before generic jobs in Boa's executor) may still place requests.
   Fix: when pending hits 0, schedule the complete job WITHOUT
   deactivating; `complete_idb_tx` re-checks `pending == 0 && active`
   when it runs and skips (leaving the tx alive) if new requests
   arrived. Error/abort paths still deactivate immediately.
2. **The commit still fired one executor iteration too early for
   the driver's collect** (found by Gate 1 step 8, after fix 1):
   the collect's `_collectDB` calls `objectStore.index(name)` after
   awaiting all record `get()`s, in a `Promise.all` continuation
   that Boa schedules a full iteration after the commit job. The
   failure was deterministic (3/3 gate runs) and reproduced in
   isolation only with a store that has BOTH a `keyPath` and an
   index — a bare store never calls `index()` and never trips it.
   Probe scripts ruled out, one by one, `deleteDatabase`, multiple
   DBs in parallel, the utility world, the second tab, the other
   context, and the step-7 restore (all pass in isolation). Fixes:
   (a) the two-hop commit deferral (§2); (b) `index()` no longer
   requires an active transaction (§2). Both are needed: (a) keeps
   the tx alive for the continuation, (b) makes the lookup robust
   regardless of commit timing.
3. **Gate-script bugs (mine, in the NEW scripts only — no frozen
   script was touched):** `REQ_HELPER`'s function declaration did
   not land on `globalThis` across evaluates (changed to
   `globalThis.req = …`); the step-8 restore verification used `req`
   on `pageR2` without defining it there; Gate 2 step 3's `req()`
   helper overwrote the `onsuccess` property it was trying to
   observe (changed to `addEventListener('success', …)`).

### §3.4 — Compile fixes worth knowing if touching the file again

`IdbKey` uses `Binary` (not `ArrayBuffer`) and `IdbValue` uses
`Bytes`; `IdbKeyRange` fields are `(key, open)` tuples;
`define_data` takes 7 args; `boa_to_idb_value` is the 4-arg
recursive converter — top-level callers use the `clone_js_value`
wrapper; `None | Some(v) if v.is_undefined()` is illegal in Rust
patterns (use separate arms); RefCell borrows must be bound to
locals before tail-expression matches (`tx.borrow().mode` etc.);
`IdbIndex` must be imported for the index proto's nested
`index_lookup` fn.

## §4 — Gates

All sequential, idle VM, release binary rebuilt from final source
(`cargo build --offline --release`, after the §3.3 fixes; debug
binary also rebuilt for the frozen regression scripts).

### Gate 0 — Rust store + binding tests: GREEN

- Pure store: **9/9** (`cargo test --offline -p veyra-js
  --lib indexed_db`, re-run after the fixes).
- Binding tests: **16/16** (`cargo test --offline -p veyra-js
  --test indexed_db`): open/add/get, `databases()` version,
  `deleteDatabase`, version bump, `getAllKeys`/`getAll`, context
  isolation incl. cross-origin, lower-version error, request
  pending synchronously, duplicate-add error, put/delete/clear/
  count, `IDBKeyRange` + cursor, index reads, tx `oncomplete`,
  opaque-origin throw, no-hook throw, driver restore+collect shape.

### Gate 1 — Playwright `playwright-indexeddb.mjs`: GREEN, 8/8, exit 0

1. add/get round-trip; 2. `databases()` lists t1 v1; 3.
   `deleteDatabase` removes it; 4. version bump fires
   `upgradeneeded` + second store; 5. `getAllKeys` + `getAll`
   return written records; 6. DB visible from a second tab in the
   SAME context, invisible from a DIFFERENT context; **7. THE
   HEADLINE (M49 state): `browser.newContext({ storageState })`
   restores localStorage `sa`/`sb` into a fresh context**; **8. the
   same restore with a state CARRYING IndexedDB data** (DB `shop`,
   store `items` with `keyPath: 'id'` + index `byName`, records
   `{id:7,name:'widget'}`, `{id:8,name:'gadget'}`) — collect returns
   the full entry (`t4` v2, `t5` v1, `shop` v1 with keyPath +
   index), the fresh context restores the records AND the index
   (`idx.get('gadget')` → `{id:8,name:'gadget'}`, `keyPath` →
   `'name'`).

### Gate 2 — raw CDP `cdp-indexeddb.mjs`: GREEN, 6/6, exit 0

Opaque-origin throw (`TypeError: SecurityError: indexedDB is not
available for opaque origins`); `databases()` shape; open +
`upgradeneeded` + success ordering (`sync:pending:true,
upgradeneeded,success:done,awaited:cdp1:1` — the request is
`"pending"` synchronously after `open()` returns); `databases()`
lists cdp1 v1; `deleteDatabase` removes it; open with a LOWER
version → error event (`TypeError: VersionError:…`).

### Gate 3 — battery + regressions + fuzz: GREEN (one documented exception)

- **Battery (final source):** default **960/0** (baseline 935 + 25
  new: 9 pure-store lib tests + 16 binding tests), real-text
  **980/0** (955 + 25), no-default **960/0** (935 + 25), stub
  **24/0** (baseline 15 + the 9 pure-store tests — the pure store
  has no Boa dependency, so it runs in the stub build too; the 16
  binding tests do not run there), paint **36/0**, bidi **36/0**,
  devtools **106/0**. Zero flakes in any run (the known
  `m12_probe_layouts_stay_out_of_phases` /
  `measurer_counters_add_up` race did not appear).
- **M11 hashes:** style `0x6a9085a8656cf962` + geometry hashes
  unchanged (both unit tests green by name).
- **Fuzz** `./target/release/veyra fuzz --iterations 2000 --seed 42`:
  **2000/2000, 0 panics, slowest 8717 µs (#0).**
- **Regressions:** Gate 1 **12/12** old scripts green (click,
  contexts, dom-mo, early-dcl, innertext, keyboard, multitab,
  network, screenshot-mo, stable, storage, touch) + the new
  `playwright-indexeddb.mjs` 8/8 (§4, Gate 1). Gate 2 **23/23**
  green (22 old + `cdp-intercept.mjs`) + the new
  `cdp-indexeddb.mjs` 6/6 (§4, Gate 2). BiDi
  `puppeteer-contexts-bidi` `{"ok":true}`. Early-DCL: CDP
  `dclAtMs` **45** vs `navAtMs` 3,038 (slowCss 3000) / Playwright
  `dclMs` 3,031 < `loadMs` 3,148. Preload css/js/png **37/38/38 ms**
  vs DCL 499 ms. `playwright-multitab` n1:7/n2:13 (M50: 8/14, M49:
  9/15) — `window.__n` is a wall-clock timer counter, not a
  deterministic count; the delta is +6 in both, the script's own
  assertion (`n2 > n1`) passes. Not a regression.

### §4.4 — The one exception: M50's `playwright-intercept.mjs` step 8

The 13th Gate 1 regression script does NOT pass, and the reason is
the milestone itself: its step 8 explicitly asserts that
`browser.newContext({ storageState })` **throws** with the IndexedDB
error ("Full restore is M51's headline" — the script's own comment).
Steps 1–7 are green; step 8 fails with `expected newContext({
storageState }) to throw (missing indexedDB)` because the restore
now succeeds — which is M51's Gate 1 steps 7–8, proven green above.
The script is frozen and was NOT modified. Its step 8 is obsolete
by design and needs updating (assert success instead of the throw,
or retire the step — it duplicates M51 Gate 1 step 7) in the parent's
DONE pass.

## §5 — Limitations (honest, not regressions)

1. **Cursor `advance()` / `delete()` / `update()` are absent.**
   The cursor proto exposes `continue()` only; calling one of the
   others throws `TypeError: … is not a function`. Named follow-up:
   full cursor mutation.
2. **`onversionchange` is not implemented.** No `versionchange`
   event is ever dispatched; opening a second connection at a higher
   version does not notify the first. Named follow-up: versionchange
   dispatch + `versionchange` transaction blocking.
3. **`deleteObjectStore` exists (upgrade-only) but is untested by
   the gates.** Named follow-up: gate coverage for store deletion.
4. **The two-hop commit deferral (§2) covers continuation chains
   up to two microtask hops deep.** A chain three or more hops deep
   before placing a request can still outrun it and see
   `InvalidStateError`. Chrome commits at the next task boundary,
   which Boa's executor has no equivalent of; a fully faithful fix
   would need commit-at-drain-empty (a custom `JobExecutor` hook),
   which is out of scope for this milestone. The driver's flows
   (collect, restore) are at most two hops deep and are covered.
5. **In-memory only; no persistence, no `storage` event, no
   `defineProperty` trap on the storage Proxy** (pre-existing M49
   limits, unchanged). No OPFS, no service workers (proven
   non-blockers, §1.2). No decoded-image dimension cap, no SVG
   images, no proxy support (pre-existing, unchanged).
6. **M50's `playwright-intercept.mjs` step 8 is stale** (§4.4) —
   it pins the pre-M51 throw and now fails by design.

## §6 — Files & logs

- New/changed source: §3.1 table.
- Gate logs: `~/workspace/m51-logs/gate1-playwright-indexeddb.log`
  (final green run), `gate2-cdp-indexeddb.log`,
  `gate1-run1/2/3.log` (the three deterministic pre-fix failures
  of Gate 1 step 8, kept as evidence for §3.3 fix 2).
- Battery logs: `battery-default.txt` (960/0),
  `battery-realtext.txt` (980/0), `battery-nodefault.txt` (960/0),
  `battery-stub.txt` (24/0), `battery-paint.txt` (36/0),
  `battery-bidi.txt` (36/0), `battery-devtools.txt` (106/0),
  `m11-style.txt`, `m11-geometry.txt`, `fuzz.txt`.
- Regression logs: `regressions/` — all 13 Gate 1 + all 23 Gate 2
  + `puppeteer-contexts-bidi.log`.
- Probe scripts used during the §3.3 investigation
  (`m51-probe.mjs`, `m51-probe-world.mjs`) were scratch in the
  client directory and were deleted after use; nothing of theirs
  remains in the repo.
- Binaries used for the gates: `target/release/veyra` rebuilt from
  final source after the §3.3 fixes; `target/debug/veyra` rebuilt
  from the same source for the frozen regression scripts.

## §7 — Parent verification (2026-11-10 ~07:10–08:00 WIB)

**DONE.** The subagent finished its work but its completion
handoff carried no final answer, so the parent verified from
the files and logs it left — every number below is
parent-measured unless marked builder.

- **Builds:** debug + release exit 0, 0 warnings, rebuilt by
  the parent from the final source BEFORE any gate ran.
  Temp grep (`m51-`) = 0. Code reads matched the eval:
  engine owns `idb_maps` (lib.rs:329, init :601), hook in
  `setup_js_for` (:1227–1240), `drop_context` on dispose
  (:786), `clear()` on `clear_data` (:3316); store
  `indexed_db.rs` (1,096 lines) + bindings
  `indexed_db_bindings.rs` (3,635 lines).
- **Battery (parent):** default **960/0** (full run, first
  try, zero flakes); no-default **960/0**; stub **24/0**
  (9 pure-store tests run in the stub build too); paint
  **36/0**; bidi **36/0**; devtools **106/0** — exact match
  with the builder on every suite. **Real-text 980/0 by
  exact composition** (the full workspace real-text run was
  interrupted twice by the exec-session interruption class
  — once mid-run at 58/83 result lines with one layout
  failure, once as a backgrounded run stuck on a pending
  confirmation card, killed by the parent): default 960 +
  layout lib 110→125 (+15, isolated run 125/125 green) +
  paint lib 9→10 (+1, isolated 10/10) + raster 10→14 (+4,
  isolated 14/14) = 980. The one layout failure in the
  interrupted run is the KNOWN `m12_probe_layouts_stay_out_of_phases`
  / probe-counter race class — isolated re-run 125/125
  green, no M51 file involved. The only crates carrying
  the `real-text` feature are layout, paint, cli (cli has
  0 tests in both modes), so the composition is complete.
- **M11 hashes:** style + geometry unit tests green.
  **Fuzz (parent):** 2000/2000, 0 panics, slowest 11,391 µs
  (#0 — first-iteration warmup, same class as the builder's
  8,717 µs #0).
- **Gate 1 (parent, release binary — the M51 scripts hardcode
  it via `new URL('../../../../target/release/veyra')` and
  ignore `VEYRA_BIN`):** `playwright-indexeddb.mjs` →
  `{"ok":true,"steps":8}` — step 7 (localStorage-only
  restore) and step 8 (restore with IndexedDB data +
  index) both green.
- **Gate 2 (parent, release):** `cdp-indexeddb.mjs` →
  `{"ok":true,"steps":6}`.
- **Regressions (parent, final binary):** Gate 1 **13/13**
  (12 old + intercept); Gate 2 **23/23** (22 old +
  `cdp-intercept.mjs`); BiDi `{"ok":true}`; early-DCL CDP
  dclAtMs 42 vs navAtMs 3,040 / Playwright dclMs 3,069 <
  loadMs 3,287; preload css/js/png 59/60/60 ms vs DCL 770 ms.
  Multitab n1:8/n2:14 (delta +6, same invariant).
  **`playwright-storage.mjs` now reports
  `restoredViaPlaywright: true, restoreBlocker: null`** —
  an independent script corroborating the headline (at
  M49/M50 it was `false` with the blocker string).
  `cdp-storage.mjs` still green; its prologue now reads
  `SecurityError: indexedDB is not available for opaque
  origins` — correct: `indexedDB` now EXISTS and throws
  SecurityError on the opaque origin instead of the old
  undefined-property TypeError; the script's equality-vs-
  direct-read design absorbed the wording change.
- **The §4.4 exception — FIXED in the parent's DONE pass:**
  M50's `playwright-intercept.mjs` step 8 pinned the
  pre-M51 throw ("expected … to throw (missing
  indexedDB)"). The parent updated the step (header
  comment + step 8 body) to assert the restore SUCCEEDS
  and `sa`/`sb` are present in the fresh context — the
  same shape as M51 Gate 1 step 7 — and re-ran it green
  (`{"ok":true}`, 22 "OK" lines). This is the established
  frozen-script exception (same class as M39's 404 change
  and M40's timer-tick/input-keyboard step updates): a
  milestone intentionally removes the behaviour a frozen
  script pinned. No other frozen script was touched.
- **Parent process notes (my own mistakes, recorded):**
  (a) the first two gate invocations in the M50 pattern
  failed ENOENT on a 3-`..` VEYRA_BIN path — the M51
  scripts ignore the variable, so Gates 1–2 were
  unaffected; the intercept re-run used the correct
  4-`..` path; (b) a backgrounded real-text re-run stalled
  on a pending confirmation card and was killed by exact
  session id — the composition above replaces it; (c) the
  `ps` hit during Gate 2 was my own shell (the known
  trap); re-check 0 strays.
- **Judgments:** the by-reference→cloned-`IdbValue`
  deviation (§2) is the RIGHT call — the builder's
  reasoning (realm dies on navigation, ids reused) is
  sound and the clone matches Chrome's observable
  structured-clone behaviour; the plan's by-reference
  sketch is superseded. The two-hop commit deferral is
  an honest, bounded approximation of Chrome's
  next-task commit (residual: 3+ hop chains, §5.4 —
  named, not hidden). Tier 2 landed further than the
  plan required (put/delete/clear/count/getAll,
  IDBKeyRange, cursors with `continue()`, index reads,
  dotted keyPaths, tx `oncomplete`).

**M51 DONE.** `browser.newContext({ storageState })`
restores end-to-end — localStorage AND IndexedDB
(incl. indexes) — through the real Playwright driver.
The M49→M50 blocker chain is closed.
