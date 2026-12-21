# M187 Plan — event deviations bundle

Finding (Testing re-run 7 + research 2026-12-11 code audit):
- eventPhase + NONE/CAPTURING_PHASE/AT_TARGET/BUBBLING_PHASE absent.
- stopImmediatePropagation absent; stopPropagation currently wrong
  (breaks per-node listener loop; spec: other listeners on same
  object still run). Separate two flags in all listener loops
  (node, window, merged-main paths).
- passive parsed/stored, not enforced: preventDefault in passive
  listener must be no-op.
- composedPath works since M180 for node dispatch; empty for
  window/non-node targets (XHR/WS/worker) — fix or pin honestly.
- isTrusted, timeStamp absent; legacy srcElement/cancelBubble/
  returnValue absent (cheap, include if trivial).

Scope: implement per DOM Standard, twin gates both drivers,
negctl vs M186 binary (~/workspace/m187-logs/veyra-debug-m186),
standard 11-phase driver ~/workspace/m187-logs/, eval
docs/EVENT_DEVIATIONS_EVALUATION.md §§3-6 builder §7 parent,
dashboard live-update, never commit, never builder-tally-verified.
document.write Tier 2 parked, M79/Bab IV excluded.
