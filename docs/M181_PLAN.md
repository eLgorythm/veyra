# M181 Plan — bfcache Tier 1 (chain item 24)

Picked by El 2026-12-09 21:10 WIB. document.write Tier 2 and
item 25 frameset stay parked. Audit basis:
`research-2026-12-09-bfcache-tier1-audit.md` (2026-12-09).

## §1 Audit summary

No bfcache: traversal always re-parses stored html
(`Tab::restore_entry`, `traverse_to_stored`); all JS/DOM/form
state dies on back/forward. `pageshow`/`pagehide` exist only as
handler names; no `PageTransitionEvent`, no `persisted`, no
dispatch. popstate (M57) + hashchange (M102) semantics must not
change. Per-document state is already gathered: `Tab.document`
+ `TabJs` per tab in `Engine::js_runtimes`; timers freeze
naturally when a runtime is not ticked.

## §2 Scope

IN — bfcache Tier 1:
- Park (Document, TabJs) when navigating away from an entry;
  restore on traversal without re-parse / re-run scripts.
  JS/DOM/form state survives back→forward.
- Parking store lives in Engine, keyed (tab_id, history index)
  — HistoryEntry (veyra-core) cannot hold TabJs. Push-truncate
  drops parked forward entries; replace/reload drops the parked
  copy of that index (reload always fresh, never restores).
- Cap: 2 parked entries per tab, LRU evict → honest fallback to
  today's reload path. (One Boa runtime + DOM is far heavier
  than the 1.1 MB html basis of the M47 cap; 2 is the honest
  Tier 1 number, raise only with measurement.)
- `pagehide` before park (persisted=true when parked,
  persisted=false when not), `pageshow` after restore
  (persisted=true); `PageTransitionEvent` constructor;
  initial load pageshow persisted=false.
- Eligibility Tier 1, explicit subset: entry html still stored;
  not a reload; forward stack not truncated past it. Full spec
  eligibility (no-store, unload handlers, open WS/EventSource)
  is OUT — recorded as deviation, never silently claimed.
- Timers: frozen while parked (not ticked); on restore they
  resume from schedule (may be immediately due) — pin in gate.
- CDP/BiDi on restore: pin the actual event shape in the gate
  (frame navigated, execution context identity) — whatever the
  implementation honestly emits, adjudicated in eval §6, never
  faked. Frame registry (M179) parks with TabJs; no doubled or
  lost contextCreated/Destroyed / frameAttached/detached.
- Matrix Navigation+history row updated in BOTH md + JSON,
  claim sized to gate evidence.
- Twin gate scripts, continue-on-failure (M180 pattern):
  state survives back→forward, scripts run once, pageshow
  persisted true/false shapes, pagehide persisted, timer frozen
  while parked, cap evict → reload, popstate unchanged,
  reload fresh.
- Negctl vs M180 binary `~/workspace/m180-logs-v/veyra-debug-m180`
  (debug `750a6362…`): nondiscriminating pass, discriminating
  fail, reported as measured.

OUT: full spec eligibility, cross-tab bfcache, prerender,
speculation rules, scroll restoration (unless already present —
check, do not silently scope in), frameset, document.write
Tier 2.

## §3 Verification

Standard 11-phase driver in `~/workspace/m181-logs/`, resumable
phase markers, tally `builder-verification-tally.txt`; parent
verifies independently in `~/workspace/m181-logs-v/`. Update
driver sha constants in the same step as any fix-round rebuild.
Dashboard live updates; builder never commits; parent creates
`builder-tally-verified`. Baseline M180: battery
1954/1974/1954/83, regressions 254, matrix 201/92, CDP 92/16,
lib 371/1018.
