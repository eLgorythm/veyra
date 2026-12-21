# M185 Plan — worker throw/reportError must not destroy parent context
Finding (Testing re-run 7): a DedicatedWorker that throws (or calls
reportError) destroys the parent page context; re-goto recovers.
M176 intended worker record-only reporting.
Scope: audit worker error path end-to-end (worker runtime error ->
engine -> actor -> BiDi/CDP context lifecycle); fix so parent
context survives, pageerror/console semantics stay spec-honest;
flip/extend pins in both drivers; negctl vs M184 binary
(~/workspace/m184-logs-v/veyra-debug-m184); standard 11-phase
driver in ~/workspace/m185-logs/; eval docs/WORKER_THROW_EVALUATION.md
§§3-6 builder, §7 parent; dashboard live-update; never commit;
never create builder-tally-verified.
Queue after: cloneNode/append/prepend bundle. document.write
Tier 2 parked, M79/Bab IV excluded.
