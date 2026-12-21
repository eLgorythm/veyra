# M188 Plan — corrected small batch

Finding (re-run 7, corrected 2026-12-11): isSecureContext absent
(no hits in crates/), document.timeline absent (only media
comments). @supports parsed at compile (veyra-css parser.rs:150)
— condition completeness needs audit. innerText exists since
M48, hidden handling needs audit before claiming gap.

Scope:
- window.isSecureContext (https + loopback/file per spec
  potentially-trustworthy; worker scope too if trivial).
- document.timeline.currentTime (DocumentTimeline; monotonic,
  consistent with performance.now origin as far as honest;
  pin deviation if origin differs). Lightpanda 1.0.8-rc1 notes
  React/Next hydration reads it at top level.
- Audit @supports condition evaluation + innerText hidden:
  fix only proven gaps, pin honest deviations, flip stale pins.
Twin gates both drivers, negctl vs M187 binary
(~/workspace/m188-logs/veyra-debug-m187), standard 11-phase
driver ~/workspace/m188-logs/ with per-script timeout 240s
(modern-probe 900s), eval docs/SMALL_BATCH_EVALUATION.md
§§3-6 builder §7 parent, dashboard live-update, never commit,
never builder-tally-verified. document.write Tier 2 parked,
M79/Bab IV excluded.
