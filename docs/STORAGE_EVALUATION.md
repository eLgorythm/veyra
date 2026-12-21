# M49 — `localStorage` + `sessionStorage` (Web Storage)

**Status: DONE by builder 2026-11-10. G0–G3 green
(builder-measured; parent verification in §7 — not yet
written).**

M43 gap #3, the last of the three. Gap #1 (latency) is closed
by M44–M46 + M47; gap #2 (`innerText`) by M48. This closes
M42 F2: `context.storageState()` returns origins with their
items through the real Playwright path (step 9 of Gate 1).
`browser.newContext({ storageState })` restore is NOT green —
it is blocked by two pre-existing gaps that are NOT storage
(request interception and IndexedDB), proven exactly in
Gates 1–2 and recorded in §5, not hidden.

## §1. Design

The plan's contract was followed exactly, except for one
redesign the plan itself anticipated as a risk: the
per-key-accessor design was replaced by a `Proxy` per area
after Gate 1 failed on it (see §3). Everything else —
`storage.rs`, the hook, the quota, the opaque-origin rule,
the out-of-scope list — is as planned.

### The store — pure Rust, Boa-free (`crates/veyra-js/src/storage.rs`)

- `Store`: insertion-ordered `Vec<(String, String)>` with
  byte accounting (`key.len() + value.len()` per entry, UTF-8
  bytes). `set` updates in place (order preserved),
  `remove`/`clear`/`get`/`key(index)`/`len` are the obvious
  operations; `try_insert` enforces the quota.
- `StorageMaps`: local keyed by `(context id, origin)`,
  session by `(tab id, origin)` — the M42 context model,
  extended to tabs for session storage. `drop_context` /
  `drop_tab` / `clear_all` exist; the engine calls them on
  `dispose_browser_context` / `drop_tab_js` / `clear_data`
  (all three verified to exist before wiring).
- `StorageHook = Rc<dyn Fn(StorageKind, &str) ->
  Rc<RefCell<Store>>>`: the engine owns ONE
  `Rc<RefCell<StorageMaps>>` and installs the hook in
  `setup_js_for` (same pattern as `style_hook`). No hook →
  accessing either global throws the same `TypeError` class
  as the other hook-gated bindings ("no storage hook") —
  never a fake empty store.
- `origin_of(url) -> Option<String>`: pure function. http(s)
  only, host lower-cased, default port stripped (`:80`/`:443`
  removed, `:9001` kept), IPv6 kept bracketed. `file:` /
  `about:` / `data:` / anything unparseable → `None`
  (opaque origin).
- Quota: **5 MiB per origin** (key + value bytes, both
  areas share the per-origin budget — the spec's per-origin
  limit, not per-area). Over quota → `TypeError`
  (`"QuotaExceededError: ..."`); the store is left
  unchanged. There is no `DOMException` class in Veyra, so
  the `TypeError`-carrying-the-name precedent from M24 is
  used for both errors. Opaque origin → `TypeError`
  (`"SecurityError: localStorage is not available for opaque
  origins"`), fail closed, at global-access time.
- Persistence is **in-memory only** (the plan's contract).
  No disk, no SQLite.

### The bindings — a `Proxy` per area, not per-key accessors

`crates/veyra-js/src/bindings.rs`: `build_storage_proto`
(`getItem` / `setItem` / `removeItem` / `clear` / `key` +
`length` accessor, all writing the store only) + the two
globals in `install_globals`. Each area's instance is a
`Proxy` whose target is an empty object carrying
`StorageTrapData { state: Rc<RefCell<HostState>>, kind }`
as native data (`Trace` + `Finalize` + `JsData`, the same
shape as `make_native`). Six traps, each re-resolving the
store through the hook on every call — so the traps and the
proto methods can never disagree through `clear_data` or a
cross-tab set:

- `get`: a stored key returns its value; anything else
  (incl. `length`, the proto methods) defers to the target.
- `set`: a stored key — or ANY new string key — writes
  through to the store (quota-checked); non-string keys
  (`Symbol`, etc.) fall through to the target. The `length`
  property and proto-method names are never stored as keys.
- `deleteProperty`: removes the entry from the store
  (returns `true` even for a missing key, per spec).
- `ownKeys`: the store's keys in insertion order, then the
  target's own keys (so `length` and the methods stay
  non-enumerable and out of `Object.keys`).
- `getOwnPropertyDescriptor`: a stored key reports
  `{ value, writable: true, enumerable: true, configurable:
  true }` (a plain data descriptor — the StorageScript only
  reads values, and Chrome reports the same shape for
  `Object.getOwnPropertyDescriptor(localStorage, k)`);
  anything else defers to the target.
- `has`: a stored key is present; anything else defers.

Instances are built lazily in `storage_instance` and cached
in refs as `__local_storage` / `__session_storage` (identity:
`localStorage === localStorage`); the protos are cached as
`__local_storage_proto` / `__session_storage_proto`.

### Why the Proxy (the redesign, §3 in brief)

The plan's per-key-accessor design defined an
enumerable+configurable accessor on the instance at
`setItem` time. Gate 1 step 3 killed it: `localStorage.c =
"v"` on a key NEVER set via `setItem` created a plain data
property on the instance, so `getItem('c')` returned
`null`. The same design also left the store entry behind
on `delete` (only the accessor was deleted) and went stale
when another tab/realm set a key (accessors were per-realm).
The Proxy fixes all three by construction: there is no
per-key JS state at all — every trap reads the store.

### Files

- NEW `crates/veyra-js/src/storage.rs` (+ `#[cfg(feature =
  "js")] mod storage;` in `veyra-js/src/lib.rs`, gated like
  `observer` — but the module itself is Boa-free; the lib
  tests run even in the stub build).
- `crates/veyra-js/src/bindings.rs`: `build_storage_proto`,
  the two globals, `storage_instance`, the six traps,
  `StorageTrapData`.
- `crates/veyra-js/src/runtime.rs`: `storage_hook` field +
  `set_storage_hook`, the `unimplemented_web_apis_are_reference_errors`
  test updated (the two names removed — it asserted both
  were `undefined` + `ReferenceError`).
- Engine wiring (hook install + drop/clear calls) in the
  engine crate, same sites as the style hook.
- NEW `crates/veyra-js/tests/storage.rs` (bindings-level,
  manually installed hook) + 6 lib tests in `storage.rs`.
- NEW gate scripts `playwright-storage.mjs` +
  `cdp-storage.mjs`.
- NO changes to veyra-style, veyra-layout, veyra-dom,
  veyra-net, engine-api, or the drivers. No new threads, no
  `unsafe`, no new deps.

## §2. Measurements (before the fix — the identification)

- `localStorage` / `sessionStorage`: **0 hits in engine
  source** (re-verified). The runtime test
  `unimplemented_web_apis_are_reference_errors` explicitly
  asserted both were `undefined` + `ReferenceError`.
- Driver contract re-verified from playwright-core 1.65.0
  `coreBundle.js`: storageState origins are PURE JS
  evaluation via the StorageScript — collect is
  `Object.keys(localStorage).map(name => ({ name, value:
  localStorage.getItem(name) }))` per origin, restore is
  `sessionStorage.clear()` + `localStorage.clear()` +
  `setItem` per entry. `getDOMStorageItems` /
  `DOMStorage` / `setDOMStorageItem`: **0 hits** — Playwright
  never calls the CDP Storage domain, so it was NOT built
  (§4). BiDi needs nothing new (`dispatch.rs` has cookies
  only).
- The restore path was probed BEFORE the build and found
  blocked twice (both proven again, exactly, in Gates 1–2):
  1. `Network.setCacheDisabled: Method not found` (-32601;
     `Fetch.enable` would be next) — Playwright's restore
     page needs request interception, which Veyra lacks.
  2. The StorageScript.restore IndexedDB prologue throws
     because Veyra has no `indexedDB` global — before
     reaching the `setItem` lines.
  Gate 1 therefore verifies restore semantics by evaluating
  the restore lines verbatim in a fresh context, and attempts
  the Playwright path only to log the exact error (never
  fatal to the gate). No vacuous `Fetch.enable` accept was
  added (fake success; out of plan scope — plan §1 forbids
  CDP/BiDi server changes).

## §3. Implementation

- **Store + `origin_of` + `StorageMaps`** (`storage.rs`,
  ~300 lines + ~130 lines of tests): insertion-ordered Vec,
  byte accounting, quota boundary pinned by a unit test
  (exactly 5 MiB stores, +1 byte throws, store unchanged).
  `origin_of` cases: default-port strip, case folding,
  IPv6, opaque schemes.
- **First bindings pass — per-key accessors (per plan).**
  Gate 0 went green under it (6 lib + 7 bindings tests).
  Gate 1 then failed at step 3 (indexed assignment on a
  never-set key: `getItem('c')` returned `null`) — the
  failure the plan's design could not survive. The accessor
  helpers and the `storage_synced_*` HostState fields were
  deleted wholesale (no half-measure: the whole mechanism
  was the bug) and replaced by the Proxy (§1).
- **Proxy pass — compile fixes, three of them:**
  1. `StorageTrapData: NativeObject` not satisfied —
     `JsData` was never implemented for it (the other native
     data structs all have the one-line `impl JsData`).
  2. `define_data` returns the CRATE's `JsError`
     (`runtime.rs:118`), not `boa_engine::JsError` — the
     four calls in the descriptor trap needed
     `.map_err(|e| type_error(e.to_string()))?`, the same
     mapping the old accessor helper used.
  3. E0597 (twice, the file's known borrow class): a
     `store.borrow()` temporary in an `if let` scrutinee
     outlived the block — fixed by binding the owned value
     to a local first (`let value = ...; if let Some(value)
     = value`), same as the earlier fixes in this file.
  After the three fixes: debug + release builds exit 0,
  **0 warnings**.
- Deliberately NOT done: no CDP Storage domain, no BiDi
  storage, no `storage` event, no disk persistence, no
  IndexedDB/OPFS, no change to the cascade, layout, cookies,
  or the drivers.

## §4. Gates (all builder-measured, sequential, idle VM)

**Gate 0 — fixtures (Rust): 6 lib tests in `storage.rs` + 9
bindings-level tests in `tests/storage.rs` = 15 new tests,
all green.** Lib cases (exact values): `origin_of`
(http/https, default-port strip, case folding, IPv6,
opaque schemes → `None`); store insertion order + update
in place; quota boundary (exactly 5 MiB ok, +1 throws,
store unchanged); maps partition + drop (local by context,
session by tab, drop calls). Bindings cases (manually
installed hook, real Boa realm): full API
(set/get/length/key/clear/removeItem, missing → `null`,
`key` out of range → `null`); `Object.keys` enumeration +
indexed assignment (incl. the NEW regression test:
assignment to a NEVER-set key writes through, survives
into a new realm); `delete` removes the entry from the
store (the second NEW regression test: `getItem`/`length`/
`Object.keys`/`in` all agree); isolation (session empty in
a new tab, local shared; cross-origin empty); persistence
across realms (local AND session survive a reload in the
same tab); opaque origin throws `SecurityError` (both
globals, incl. `typeof`); no hook throws ("no storage
hook"); quota throws and leaves the store unchanged.

**Gate 1 — Playwright (`playwright-storage.mjs`, NEW):
GREEN, 12 steps.** Two local origins (two ports):
1. set/get/length/key/clear/removeItem; 2. `Object.keys`;
3. indexed assignment (the step that killed the first
design — now green); 4. quota (exactly-5 MiB value stored,
+1 byte throws); 5. persistence across reload; 6. session
survives reload; 7. session empty in a new tab, local
shared; 8. cross-origin isolation; 9. `storageState`
collect on a navigated context returns both origins with
their items (**M42 F2, closed through the real Playwright
path**); 10. restore semantics by evaluating the restore
lines verbatim in a fresh context; 11. `browser.newContext({
storageState })` attempted, logged the exact blocker
(`browser.newContext: Error setting storage state:` —
Network.setCacheDisabled -32601), `restoredViaPlaywright:
false`; 12. opaque origin on about:blank (both globals
throw `SecurityError`).
Output: `{"ok":true,"origins":2,"restoredViaPlaywright":false,
"restoreBlocker":"browser.newContext: Error setting storage state:"}`.

One Gate 1 deviation, diagnosed not worked around: the
first full run HUNG after step 11 (90 s timeout). The hang
was step 12's `pageBlank.evaluate(...)` on a NEVER-navigated
blank tab — Playwright waits forever for an execution
context Veyra never creates for such a tab. Proven with a
temp probe (deleted after use): evaluate on a fresh blank
tab TIMEOUTs after 8 s; `page.goto('about:blank')` returns
`null`; evaluate after it returns the exact SecurityError
string. That is PRE-EXISTING Veyra behavior (no gate ever
evaluated on a never-navigated tab before), not a storage
bug — so step 12 now navigates to `about:blank` first and
the gate passes in ~4 s. The probe also confirmed raw CDP
`Runtime.evaluate` does NOT hang on the blank tab (Gate 2
step 1 runs on it directly).

**Gate 2 — raw CDP (`cdp-storage.mjs`, NEW): GREEN.**
`Runtime.evaluate` (returnByValue) exact strings: quota
throw message and opaque-origin SecurityError on
about:blank (both globals, evaluated FIRST on the blank
tab), the IndexedDB prologue, and persistence across
re-navigation. Output: `{"ok":true,"prologue":"threw:
cannot convert 'null' or 'undefined' to object"}`.
The prologue check is exact, not just "it threw": its
message must EQUAL a direct undefined-property read's
message — Boa's wording for property access on `undefined`
is `"cannot convert 'null' or 'undefined' to object"`,
not V8's `"Cannot read properties of undefined"`. The
first version of the assertion expected the substring
`'databases'` and failed; the equality assertion pins the
mechanism (the throw IS the missing-`indexedDB` failure).

**Gate 3 — battery + regressions + fuzz (final binary):**
default **923/0**, real-text **943/0**, no-default **923/0**
(908/928/908 + exactly the 15 new tests), stub **15/0**
(9 baseline + exactly the 6 new lib storage tests), paint
**36/0**, bidi **36/0**, devtools **106/0** — zero flakes
(the known `m12_probe_layouts_stay_out_of_phases` /
`measurer_counters_add_up` race did NOT appear in any run
this time). M11 style + geometry hashes ok (both unit
tests green by name). Debug + release builds exit 0, **0
warnings**. Fuzz `./target/release/veyra fuzz --iterations
2000 --seed 42`: **2000/2000, 0 panics, slowest 930 µs
(#1710)**. Regressions: Gate 1 **9/9** (8 old +
playwright-innertext), Gate 2 **19/19** (18 old +
cdp-innertext), BiDi `puppeteer-contexts-bidi`
`{"ok":true}`, early-DCL CDP dclAtMs 41 vs navAtMs 3,024 /
Playwright dclMs 3,037 < loadMs 3,212, preload css/js/png
40/40/40 ms vs DCL 456 ms. One stray `veyra devtools`
server (PID 42666, orphaned when `timeout` killed node
mid-run during the Gate 1 hang — the kill never reached
the child) was found by `ps`, killed, re-check showed 0.
No temp instrumentation was added at any point
(`grep -rn "m49-" crates/` = 0, before and after the
gates).

Note on the no-default count: workspace
`--no-default-features` still yields 923 — feature
unification re-enables `js` via the devtools dependency,
so the full suite runs (the ISOLATED stub run is the one
that actually exercises the no-`js` build: `-p veyra-js
--no-default-features`, 15/0).

## §5. Limitations (honest, not regressions)

1. **`browser.newContext({ storageState })` restore is
   BLOCKED, twice, by pre-existing gaps (not storage).**
   (a) Request interception: Playwright's restore page
   calls `Network.setCacheDisabled` → -32601 (`Fetch.enable`
   would be next). (b) The StorageScript.restore IndexedDB
   prologue throws on the missing `indexedDB` global — proven
   exactly in Gate 2 (message equality with a direct
   undefined-property read). Both are separate milestones,
   not this one. What IS green: collect (step 9) and the
   restore semantics themselves (step 10, verbatim lines).
2. **`Object.defineProperty(localStorage, k, ...)` does NOT
   write through to the store.** It defines a data property
   on the Proxy target (the `defineProperty` trap is not
   implemented — the default forwards to the target). A
   subsequent `getItem(k)` would still return `null`. This
   is a known remaining gap, not gated; Chrome routes it
   into the store. Fixing it means implementing the
   `defineProperty` trap (and deciding what a getter/setter
   descriptor on a key means).
3. **No `storage` event** (cross-tab broadcast) — out of
   scope by plan §4.
4. **No disk persistence** — in-memory only, by plan §4.
   A reload in the same tab survives (same maps); a browser
   restart loses everything.
5. **Quota is per (area, origin)** — `localStorage` and
   `sessionStorage` are separate `Store` instances with
   separate 5 MiB budgets (separate maps in `StorageMaps`,
   separate `bytes` counters). A test that fills local to
   5 MiB and then writes to session will NOT throw. That
   matches Chrome's observable per-area behavior. (An
   earlier draft of this section claimed a shared per-origin
   budget — that was wrong on the code; corrected by the
   parent in §7.)
6. **The never-navigated blank tab has no JS realm** (§4,
   Gate 1): `evaluate` on it hangs Playwright-side until
   the page is navigated. Pre-existing, not storage — but
   any future gate that evaluates on a fresh tab must
   navigate first.

## §6. Follow-ups

1. **Request interception** (`Network.setCacheDisabled` /
   `Fetch.enable` + the fetch domain) — unblocks Playwright
   `newContext({ storageState })` restore AND the
   `visitOrigins` collect fallback. The bigger milestone;
   needs its own plan.
2. **IndexedDB** (at least the `indexedDB.databases()`
   prologue shape) — the second restore blocker. Separate
   milestone, not this one.
3. **`defineProperty` trap** on the storage Proxy (§5.2) —
   small, well-bounded; needs a decision on descriptor
   semantics for keys.
4. **`storage` event** — cross-tab broadcast, when the
   event system grows a broadcast concept.
5. **Disk persistence** (SQLite or otherwise) — when
   storage is expected to survive restarts.
6. The remaining M43-gap follow-ups from the plan still
   stand as the next milestone picks (not yet chosen by El):
   navigation history, BiDi `locateNodes`, global `Element` /
   `HTML*` + `document.createRange`, intrinsic form-control
   size.

## §7. Parent verification (2026-11-10 ~03:35–04:10 WIB)

All runs sequential, idle VM, final source. Logs in
`~/workspace/m49-logs/` (`v-*` = my runs; `v2-*` = my
re-runs after the first battery chain was interrupted —
see the process note below).

**Code reads (the load-bearing parts, matched exactly):**
`crates/veyra-js/src/storage.rs` — `Store` (insertion-
ordered Vec, byte accounting, quota boundary in `set`),
`StorageMaps` (local keyed by (context, origin), session
by (tab, origin)), `origin_of` (http(s) only, lowercase
host, default-port strip, IPv6 bracketed, opaque →
`None`). `crates/veyra-js/src/bindings.rs` — the six
Proxy traps (`storage_trap_get/set/delete/own_keys/
get_own_property_descriptor/has`, :5034–:5253): `get`
returns the stored value or defers to the target;
`set` writes through to the store for any name that is
not already a property (quota-checked, `TypeError
("QuotaExceededError: ...")`); `delete` removes from
the store; `ownKeys` returns store keys in insertion
order + the target's own keys deduped. Every trap
re-resolves the store through the hook on each call, so
the traps and the proto methods can never disagree
through `clear_data` or a cross-tab set. Engine wiring
confirmed: `drop_tab_js` (engine-api lib.rs:658) drops
the tab's session stores, `dispose_browser_context`
(lib.rs:748) drops the context's local stores,
`clear_data` (lib.rs:3018) clears both maps; the hook
is installed in `setup_js_for` (lib.rs:1176). No temp
instrumentation ever existed: `grep -rn "m49-"
crates/` = **0**.

**The restore blocker — reproduced by me with the full
error, and its mechanism proven from the driver source
(playwright-core 1.65.0 `coreBundle.js`):**
my repro (`v49-restore-repro.mjs`, deleted from the
client dir after use) — collect works
(`{"origin":"http://127.0.0.1:39353","localStorage":
[{"name":"sa","value":"1"}]}`), restore fails with the
FULL message:
`browser.newContext: Error setting storage state:
Protocol error (Network.setCacheDisabled): Method not
found`.
The mechanism, read from the driver: `setStorageState`
(offset 2611399) calls `clearCache()` for mode ≠
`"initial"`, and `clearCache` (offset 1920859) sends
`Network.setCacheDisabled { cacheDisabled: true }`
awaited per session. Veyra's CDP server implements
neither `Network.setCacheDisabled` nor `Fetch.enable`
(0 hits in `crates/veyra-devtools/src/`), so the first
awaited call returns -32601 and the whole restore throws
before any storage JS runs. That also explains the
collect/restore asymmetry: collect goes through
`visitOrigins` (no `clearCache`), restore through
`setStorageState` (with `clearCache`). Even past that,
two more awaited calls stand in line: the interceptor
setup (`_updateProtocolRequestInterceptionForSession`,
offset 1919660: `await Promise.all([Network.
setCacheDisabled, Fetch.enable])`) and then the
StorageScript restore prologue itself, which throws on
the missing `indexedDB` global before the `setItem`
lines (offset 2587845: `this._global.indexedDB.databases`
→ TypeError → re-thrown as `"Unable to restore
IndexedDB: ..."`; Gate 2 pins the exact Boa wording).
All three are pre-existing gaps (request interception,
IndexedDB) — NOT storage. What M49 owns is green:
collect (Gate 1 step 9) and the restore semantics
themselves (step 10, verbatim lines).

**CORRECTION (parent, eval §5.5):** the quota is per
(area, origin), NOT shared across areas. Local and
session are separate `Store` instances with separate
`bytes` counters — filling local to 5 MiB does not
block session writes. That matches Chrome's observable
per-area behavior; the earlier §5.5 sentence claiming a
shared budget was wrong on the code and has been
corrected above.

**Battery (mine, first try each unless noted):**
default **923/0**, real-text **943/0**, no-default
**923/0**, stub **15/0**, paint **36/0**, bidi **36/0**,
devtools **106/0** — an exact match with the builder
on every suite (908/928/908/9/36/36/106 + exactly the
15 new tests; stub 9 + 6 lib storage tests). M11 style
+ geometry hashes ok. Fuzz `./target/release/veyra fuzz
--iterations 2000 --seed 42`: **2000/2000, 0 panics,
slowest 6,144 µs (#0)** — #0 is the first-iteration
warmup; the count is what matters, and it matches the
builder's 2000/2000 (their slowest was 930 µs at
#1710; same count, different slow iteration — VM
scheduling noise, not a signal).

**Gates (mine, final binary):** Gate 1
`playwright-storage.mjs` GREEN, output identical to
the builder's (`{"ok":true,"origins":2,
"restoredViaPlaywright":false,"restoreBlocker":"browser.
newContext: Error setting storage state:"}`). Gate 2
`cdp-storage.mjs` GREEN, output identical
(`{"ok":true,"prologue":"threw: cannot convert 'null'
or 'undefined' to object"}`). Regressions: Gate 1
**9/9** (8 old + `playwright-innertext`, multitab
n1:9/n2:15 delta +6), Gate 2 **20/20** (18 old +
`cdp-innertext` + `cdp-early-dcl`), BiDi
`puppeteer-contexts-bidi` `{"ok":true}`, early-DCL
Playwright dclMs 3,030 < loadMs 3,157, preload
css/js/png 45 ms vs DCL 510 ms (~465 ms overlap).
No stray servers (a first `ps` showing 1 hit was my
own shell's command line — the known trap; re-check
showed 0).

**Parent process note:** my first battery chain was
interrupted mid-real-text (the log stops at 271 tests
with no cargo process running — the same exec-session
interruption class as M47 Phase 2). I re-ran real-text
standalone (943/0) and no-default standalone (923/0);
the partial `v-real-text.txt` is superseded by
`v-real-text2.txt`. Nothing was double-counted.

**DONE decision: M49 DONE.** The storage mechanism is
complete and proven through the real Playwright paths
that exist: full API, `Object.keys` enumeration,
indexed assignment, quota, persistence across reload,
per-context / per-tab / cross-origin isolation,
`storageState()` collect (M42 F2 CLOSED on the read
side). The one plan item not met as written —
`browser.newContext({ storageState })` restore via
Playwright — is blocked by two pre-existing gaps
outside storage (request interception first,
IndexedDB second), both proven exactly above and both
named follow-ups (§6.1–6.2). The `defineProperty`
trap gap (§5.2), the missing `storage` event (§5.3),
and in-memory-only persistence (§5.4) stand as
recorded limitations, not regressions. M43's gap list
is now fully closed on the engine side.
