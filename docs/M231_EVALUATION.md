# M231 Evaluation — IDBDatabase lifecycle events

Baseline M230: battery 2105/2127/2105, regressions 411/412,
TND 104/47 (known rename delta), M11 unmoved.

## What was built

- Per-realm connection registry (`HostState::idb_connections`):
  every `open()` registers its connection (established on
  success); pending upgrade/delete queue
  (`HostState::idb_pending`, FIFO per database).
- `versionchange` (old/new versions, `newVersion: null` on
  delete) dispatched as a task to other established
  connections when an upgrade or delete is requested;
  handlers closing their connection unblock the request.
- `blocked` on the waiting request (`onblocked` +
  listeners) when a blocker stays open; the upgrade/delete
  then truly waits — it applies only after the last blocker
  closes (`close()` schedules the lifecycle job). Opens
  queued behind a pending upgrade/delete wait their turn.
  With no blockers everything still applies synchronously
  (Playwright restore determinism preserved).
- `error` bubbles request -> transaction -> database (same
  event object, `target` = request, phase BUBBLING,
  `bubbles`/`cancelable` true); `preventDefault()` keeps
  the transaction alive; otherwise `abort` follows and
  bubbles transaction -> database. Manual `tx.abort()`
  keeps the pinned error+abort pair, both bubbling to the
  database. `stopPropagation()` is honored between phases.
- `close` event: abnormal closure only (spec — `close()`
  itself never fires it). The tick pump detects an
  established connection whose database vanished from the
  store (deleted from another tab/realm, data cleared),
  force-closes it, and fires `close`.

## Gate

`playwright-idb-lifecycle.mjs` (CDP) +
`puppeteer-idb-lifecycle-bidi.mjs` (BiDi), 8 checks each:
versionchange-close-upgrade, blocked-then-unblock, delete
versionchange/blocked, error bubbling order/target,
preventDefault keeps tx alive, manual abort bubbling,
close() fires no close event, cross-tab delete force-close.

## Honest remainders

- Cross-tab/frame `versionchange`: the registry is
  per-realm, so an upgrade in tab B does not notify (or
  wait for) a connection held by tab A — it proceeds, and
  A's connection is only force-closed if the database is
  deleted (detected on tick), not on version bump.
- Delete-then-recreate between ticks: the forced-close
  check sees the name present again and does not fire.
- `IDBVersionChangeEvent` has no global constructor;
  events carry `oldVersion`/`newVersion` own properties
  (the pre-existing upgradeneeded shape).
- No rollback on throwing upgradeneeded / abort (unchanged
  documented deviation); manual abort still fires
  error+abort (pinned deviation, now bubbling).

## §7 Parent verdict

(parent fills)

## §7 Parent verdict (2026-12-23)
DONE parent-verified. Sha 128a6a69; gate 8/8+8/8; battery 2105/0.
Builder negctl 1/8 regressions effective 412/414. Remainders:
cross-tab versionchange absent (per-realm registry).
