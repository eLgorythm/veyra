# M261 Evaluation — Cache Storage Tier 1

## 1. Scope delivered
Window realm only, in-memory, partitioned by (browser
context, origin) via an engine hook (the M51 IDB shape);
`caches` accessor is secure-context only. CacheStorage
open/has/delete/keys/match (incl. `cacheName`); Cache
match/matchAll/put/add/addAll/delete/keys. Atomic batch
put: validate-all + quota-check before any mutation, so
addAll failure (fetch 404, duplicate, quota) stores
nothing. Vary matching, put TypeErrors (non-GET, 206,
Vary:*, non-http(s) scheme, used body), ignoreSearch /
ignoreMethod / ignoreVary. Quota 64 MiB per origin;
opaque responses count body + 7,000,000 B padding.
Illegal constructors Cache/CacheStorage, registry entries.

## 2. Files
New: `cache_storage.rs` (pure store, ungated),
`cache_bindings.rs` (Boa bindings; add/addAll fetch
chaining in a small JS installer over a native atomic
putBatch), gate twins. Wiring: lib.rs, runtime
`cache_hook` + `set_cache_hook`, bindings install,
interface_registry, engine-api `cache_maps` + hook +
drop_context. `build_response_object` /
`build_request_object` widened to pub(crate).

## 3. Gate evidence
Gate CDP 8/8, BiDi 8/8, negctl M260 (4d32207e) 0/8.
Prior gates M242–M260 all exit 0 (negctls exit 1 as
expected). Checks: open/put/match + storage match/keys/
has; add/addAll real fetch; addAll atomic rollback on
404; put TypeErrors; ignoreSearch/ignoreMethod/delete;
Vary + ignoreVary; illegal ctors + identity; storage
delete + cacheName.

## 4. Battery / regressions
Battery default 2178/0 (+3 cache unit tests), realtext
effective 2200/0 (2199/1 in-chain, the 1 a timing
microbench flake `microbenchmark_split_sane`, green on
isolated rerun), nodefault 2178/0 (rerun), stub 89/0,
TND 104/47 canonical set modulo the M227 rename
(tab_traverses_focus), fuzz 2000/0, M11 unmoved.
Regressions 468/468, raw 17/17, Gate3 23/23, jscompat
149/149 both. Known-fast median 32.6 ms vs unmoved
50 ms pin. Sha stable pre/post battery and after final
rebuild: debug 0622aa02, release 889b25a0, release
69,080,072 B.

## 5. Incidents (disclosed)
One VM restart killed the chain mid-battery-default;
resumed via a resume driver (build phases already green
were not rerun). Linker Bus error / disk-quota killed
realtext (twice) and nodefault in-chain despite ~45-54
GB df-free; orphan-target cleanup + deleting stale
m258/m259 negctl binaries (525 MB each; m260 negctl
kept) opened quota, reruns at -j 2 green/effective as
above. A RefCell double-borrow in batch_put (cache
borrow_mut + storage total_size) panicked the engine
thread on first gate run; fixed by computing sizes
before the mutable borrow. A refs-undefined singleton
bug made `caches` read undefined; fixed with an object
filter (the M254 pattern).

## 6. Honest remainders
No service worker, no fetch interception, no disk
persistence, no worker realm — this is a storage API,
not PWA/offline, and nothing claims otherwise. Quota is
a fixed 64 MiB approximation, opaque padding a fixed
7 MB approximation. `add`/`addAll` fetch through the
page fetch path (CORS/opaque semantics inherited).
Cache objects outlive storage.delete of their name
(writes go to the detached cache). Response bodyUsed is
set by put. Fragment/query handling is string-level
(ignoreSearch strips query; fragments always stripped).

## 7. Parent verdict
Parent-verified 2026-12-28. Gate CDP 8/8 parent rerun
(debug 0622aa02), BiDi 8/8, negctl M260 0/8, M242-M260
gates green; battery 2178/0, realtext effective 2200/0,
nodefault 2178/0, stub 89/0, TND 104/47 canonical, fuzz
2000/0, M11 unmoved; regressions 468/468; raw 17/17,
Gate3 23/23, jscompat 149/149; known-fast 32.6ms vs 50 pin.
Verdict: DONE.
