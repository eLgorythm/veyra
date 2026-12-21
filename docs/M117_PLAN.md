# M117 PLAN — Session-scoped preload storage (owner-tag + prune)

Chain item after M116 (El: "Lanjut selesaikan sisa m111/m112",
2026-11-21 20:48 WIB — one milestone at a time, parent verifies
each). Audit notes: `~/workspace/m113-logs-v/m117-audit-notes.md`
(parent, during M113 regressions; from M108 eval §5). Eval doc
to write: `docs/SESSION_PRELOAD_EVALUATION.md`.

## §1. The problem (WD violation, M108 §5)

Preload-script storage is ENGINE-GLOBAL: `Engine.init_scripts:
Vec<InitScript>` (lib.rs:512) with NO owner/session field.
`Engine::add_init_script` (lib.rs:2918) takes `(source,
contexts, from_bidi, sandbox)` — no owner. CDP
(`Page.addScriptToEvaluateOnNewDocument`) and BiDi
(`script.addPreloadScript`) share the same vec. Consequence: a
BiDi session's preload script runs on EVERY tab (including
CDP-driven tabs) and SURVIVES its session — a second session
(or CDP) sees the first session's scripts, and there is no
cleanup. That violates the WD's per-session preload model.

Worse, BiDi's `script_add_preload_script` (dispatch.rs:2621)
does not even RECEIVE the session id — its call site
(dispatch.rs:216) is `script_add_preload_script(state,
params)`, while other dispatch fns take `session:
&Option<String>`. The session id must be threaded through
first.

A session-end hook EXISTS: `session_end` (dispatch.rs:318) +
the connection-close path (`server.rs`) — dispatch.rs:331
documents "session.end and the connection-close path" as the
pruning site.

## §2. Check first (before choosing the design)

How many live BiDi sessions can one server have, and does any
real driver use two at once? Verify from the server code (how
sessions are keyed/registered) AND from Puppeteer's behavior:
Puppeteer opens one session per browser; two Puppeteer
instances = two SERVERS, not two sessions on one server.
Record the finding in the eval with evidence (code refs,
not assertions). If no real driver runs two live sessions
against the same engine, option (a) is the honest scope.

## §3. Design — option (a): owner-tag + prune on session end (minimal)

1. Add an owner to `InitScript`: BiDi session id, or
   CDP-global. BiDi `addPreloadScript` tags the calling
   session; CDP adds stay owner-global.
2. Thread the session id into `script_add_preload_script`
   (call site dispatch.rs:216) — the same `session:
   &Option<String>` shape other dispatch fns use. A BiDi call
   with no session (should not happen — record what the code
   actually does) gets a sensible owner; do NOT invent a
   session.
3. `session_end` + the connection-close path call
   `engine.remove_init_scripts_of_session(id)` (new engine
   method): prune every script owned by that session.
4. `removePreloadScript` rejects another session's id with
   `no such preload script` (WD-faithful: a session cannot
   remove what it does not own). Own-session removal and
   CDP removal unchanged.
5. `run_scripts` UNCHANGED — no session filtering at run time.

CDP scripts must keep working unchanged (owner = global; CDP
has no sessions; the `removeInitScript` path untouched).
M115's registration-order interleave is untouched — the owner
tag must not disturb the Vec order.

## §4. What option (a) does NOT close (record as deviation)

While TWO sessions are alive simultaneously, session A's
scripts still run on tabs that session B navigates — the WD
says scripts are per-session, and `run_scripts` cannot tell
which session navigated (the engine carries no session id
through navigation). That is the remaining deviation, and it
also means M115's cross-session-order deviation is only PARTLY
closed by this milestone. Option (b) — full per-session
storage with the session id threaded through navigation — is
the bigger refactor that would close it; it is NOT in scope
unless the §2 check finds a real driver that runs two live
sessions on one server AND depends on the isolation. If the
check finds such a driver, stop and re-plan with the parent
instead of silently building (b).

## §5. Gates

Gate 1 (BiDi, raw-WS, new
`crates/veyra-bidi/tests/client/raw-session-preload-bidi.mjs`,
kept as a permanent regression; raw-WS because two sessions
must be driven explicitly — Puppeteer cannot open a second
session on the same server):

1. (prune-on-end) Session A adds a preload script (title
   write); session A ends (`session.end` + connection close);
   session B navigates a fresh tab → title untouched. PASS.
   NOTE: under option (a) `run_scripts` is unchanged, so while
   A is STILL alive its script DOES run on B's tab — that is
   the recorded §4 deviation, NOT a gate failure. Do not write
   an assertion that A's script is hidden from B while A is
   alive; that assertion belongs to option (b).
2. (cross-remove) Session B calls `removePreloadScript` on
   A's script id (before A ends) → `no such preload script`.
   PASS.
3. (own-remove) Session A removes its own script → success;
   navigate → script does not run. PASS.
4. (cdp-untouched) A CDP script (added via
   `Page.addScriptToEvaluateOnNewDocument`) still runs on a
   CDP-driven tab after A ends AND after B ends. PASS.
5. (order-kept) M115 order still holds: two scripts from the
   same session run in registration order (title "ab").
   PASS.

Engine tests (new, in `crates/veyra-engine-api/tests/` or the
appropriate crate): owner-tagging (a BiDi-owned script and a
CDP-global script coexist; `remove_init_scripts_of_session`
removes only the BiDi-owned one); cross-session removal
rejection at the engine level if the check lives there.

## §6. Non-goals

- Option (b) full per-session storage (unless §2 finds a real
  two-live-sessions driver — then re-plan, do not build).
- No change to `run_scripts` ordering (M115) or eagerness
  (M111 Tier 2).
- No change to `SandboxRegistry` / realm ids.
- No fault isolation, no per-tab processes (parked).

## §7. Risks / deviations to record

- If the §2 check shows the server cannot even HAVE two live
  sessions (single-session server), say so with the code ref
  — then the cross-session cases in §5 are untestable live
  and the gate must drive them via two sequential sessions
  (A ends, then B) instead. Do NOT fake a second live session.
- The builder's first gate run must be on a FRESH workspace
  build (debug + release) — the M59/M114 stale-binary lesson.
- Line numbers in the audit notes are from the M113 era and
  may have shifted — verify against current source.

## §8. Files

- Plan: this file. Eval: `docs/SESSION_PRELOAD_EVALUATION.md`
  (§§0–6 builder, §7 parent).
- Gate: `crates/veyra-bidi/tests/client/raw-session-preload-bidi.mjs`.
- Logs: `~/workspace/m117-logs/` (builder), parent verifies
  with own runs in `~/workspace/m117-logs-v/`.
- IMPORTANT (M116 lesson): copy the suite drivers from the
  M116 PARENT logs (`~/workspace/m116-logs-v/`, whose `L=`
  already points at `m116-logs-v`) and sed the `L=` line to
  `~/workspace/m117-logs` — do NOT copy parent drivers and
  run your suites into the `-v` dir. Your logs live in
  `~/workspace/m117-logs/`; the parent's in `m117-logs-v/`.
