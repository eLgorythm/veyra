# M259 Evaluation — PerformanceObserver Tier 1

Gassed by El 2026-12-28 (draft plan audited from code).
Logs: `~/workspace/m259-logs/`. No commit/push/dashboard.

## 1. Built

- `PerformanceObserver(callback)` with `observe({type,
  buffered})` / `observe({entryTypes})`, `disconnect()`,
  `takeRecords()`. Delivery is a microtask (GenericJob, the
  MutationObserver vehicle) — never synchronous from
  `mark()`/`measure()`; callback receives
  `(PerformanceObserverEntryList, observer)`, throwing
  callbacks go through the standard error reporting path.
- `PerformanceObserver.supportedEntryTypes` is a frozen
  `["mark", "measure", "navigation"]` — only types the
  engine actually produces. Observing any other type
  (`resource`, `longtask`, …) throws TypeError, as do
  `entryTypes`+`type`/`buffered` combinations, empty
  `entryTypes`, missing options, missing/non-function
  callback, and calling without `new`.
- `buffered: true` delivers existing entries (including
  the navigation entry) sorted by startTime; non-buffered
  observers miss old entries; re-observe after disconnect
  works. Live mark/measure queue to matching observers
  with `detail` preserved.
- Interfaces in the M242 registry: `PerformanceEntry`,
  `PerformanceMark`, `PerformanceMeasure`,
  `PerformanceNavigationTiming`,
  `PerformanceResourceTiming`,
  `PerformanceObserverEntryList` (illegal constructors,
  correct prototype chains), `PerformanceObserver`
  constructible. Entry objects from `mark()`/`measure()`/
  `getEntries*()` now carry the real prototypes —
  `instanceof PerformanceMark`/`PerformanceEntry` and
  `Object.prototype.toString` both correct.
- Navigation entry `duration` freezes at first synthesis
  instead of growing with every read (labelled
  approximation: no loadEventEnd signal exists in state).

Files: `navigator_window_bindings.rs` (+462),
`runtime.rs` (+21, observer state), `interface_registry.rs`
(+8), gate twins. Tracked diff +487/−4.

## 2. Gate

- CDP 8/8, BiDi 8/8, negctl M258 (`41c35453`) 0/8
  (`PerformanceObserver is not defined`).
- Prior gates M242–M258 all exit 0 (33 gate runs; only
  the two negctl runs exit 1 as designed).

## 3. Battery

- default **2175/0**, realtext **2197/0** (rerun2),
  nodefault **2175/0** (rerun), stub **89/0**,
  TND **104/47** (failed set = canonical 47 modulo the
  known M227 rename), fuzz **2000/0**, M11 hashes unmoved.

## 4. Regressions / raw / Gate3 / jscompat

- Regressions **462/464** — only the two modern-probe
  external timeouts (CDP + BiDi, known class).
- Raw **17/17**, Gate3 **23/23**, jscompat green.

## 5. Performance / binaries

- Known-fast median 49.3 ms in-chain, 47.0 ms rerun,
  45.8 ms idle rerun vs unmoved 50 ms pin; one loaded
  rerun read 54.2 ms. Negctl M258 on the same loaded
  machine read 47.9 ms — machine load, not a regression
  from this change; pin not moved.
- Debug sha `74de2b19`, release `bbbb0cb5`, stable
  pre/post battery and across rebuilds; release size
  68,943,656 B (+268,776 vs M258 68,674,880 B).

## 6. Incidents / honest remainders

- Disk-quota linker Bus errors hit realtext (twice) and
  nodefault (once) despite ~49 GB df-free; orphan cleanup
  between variants/reruns, realtext rerun2 with `-j 2`
  green. No tally claimed from a Bus-error run.
- One VM restart killed the chain mid-regressions
  (BiDi modern-probe); resumed via exit markers, green
  scripts not rerun.
- Remainders: no `resource`/`paint`/`longtask`/LCP/CLS/
  `event` entries (no data source; observing them throws
  honestly), no `setResourceTimingBufferSize`, worker
  realm has no PerformanceObserver (worker `performance`
  has no mark/measure either), navigation duration is a
  frozen first-read approximation, entry buffer caps are
  unbounded (mark/measure lists grow like before).

## 7. Parent verdict

Parent-verified 2026-12-28. Gate CDP 8/8 parent rerun
(debug 74de2b19), BiDi 8/8, negctl M258 0/8, M242-M258
gates green; battery 2175/0, realtext 2197/0, nodefault
2175/0, stub 89/0, TND 104/47 canonical, fuzz 2000/0,
M11 unmoved; regressions 462/464 (2 modern-probe external
timeouts); raw 17/17, Gate3 23/23, jscompat green;
known-fast 45.8-49.3 ms vs unmoved 50 ms pin (load).
Verdict: DONE.
