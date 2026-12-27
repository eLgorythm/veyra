# M254 evaluation — EventSource Tier 1

## §1 Scope shipped

`EventSource` (audit M247 queue #4 remainder), window + worker,
per `docs/M254_PLAN.md` (gassed by El 2026-12-27).

- **Net** (`crates/veyra-net/src/sse_client.rs`, new): streaming
  path beside fetch — one background thread per connection
  (WS M82 shape), own current-thread tokio runtime,
  `HyperTransport` frame-by-frame body reads, redirects
  followed (max 20, downgrade refused via `resolve_redirect`),
  `Accept: text/event-stream`, `Cache-Control: no-cache`,
  `Origin`, initial `Cookie`, `Last-Event-ID` on reconnect.
  No total timeout, no collect, no cache. Bounded inbound
  channel (64 chunks); overflow aborts the connection and
  reports via flag + Dropped (never silent event drop).
  tokio `macros` feature enabled in veyra-net for `select!`.
- **Reconnect on the connection thread** (plan stop clause):
  server `retry:` delay (default 3000 ms, clamped
  10–60000 ms) and `Last-Event-ID` ride shared control
  atomics/mutex the JS parser updates; the thread sleeps and
  reconnects while the page idles. Gate check 4 proves
  reconnect on a page that only waits.
- **Parser** (pure, in `eventsource_bindings.rs`): incremental
  UTF-8 with incomplete-tail holdback, BOM stripped once,
  CR/LF/CRLF (held trailing CR), `data`/`event`/`id`/`retry`
  fields, comments, dispatch on blank line only with
  non-empty data buffer, id/retry persist across reconnects.
  4 unit tests.
- **JS binding** (`eventsource_bindings.rs`, new): lazy
  accessor install (M253 pattern, known-fast untouched),
  constructor `(url, {withCredentials})`, readyState
  CONNECTING/OPEN/CLOSED + constants on ctor and instance,
  `url`, `withCredentials`, `close()`,
  `onopen`/`onmessage`/`onerror`, `addEventListener`/
  `removeEventListener`/`dispatchEvent`, real `MessageEvent`
  (registry proto; `data`/`origin`/`lastEventId`/`ports`,
  `target`/`currentTarget` via new `EventState`
  `target_es_id` fields). Mixed-content/CSP connect-src/PNA
  literal checks mirror WebSocket (sync SecurityError).
  Cookies attach same-origin or withCredentials only.
  Cap 128 live per realm. Drop of instance state closes the
  thread (navigation/teardown).
- **Offline emulation** (M250): going offline aborts live
  streams (error + CONNECTING) and holds reconnect; online
  releases the hold and the thread reconnects.
- **Spec correction vs plan draft**: 204 / non-200 /
  non-`text/event-stream` / CORS failure fail the connection
  permanently (error + CLOSED, no reconnect) per HTML spec;
  the draft said retry for non-200. Transport drops/EOF are
  error + CONNECTING + reconnect.

## §2 Gate

8 checks, CDP + BiDi twins vs local SSE servers: open+message
+constants+url; named event + lastEventId + MessageEvent
instanceof/origin/target; comment+retry+multiline data;
reconnect on idle page with `Last-Event-ID: 5` echoed by
server (2 hits); 204 permanent (1 hit after 700 ms);
close() stops events; cross-origin CORS ok/denied +
withCredentials ok/`*`-rejected; two-tab isolation + old
surface. **CDP 8/8, BiDi 8/8, negctl M253 (`7042db65`) 0/8.**
Prior gates M242–M253 all green (exit 0; M250 negctl exit 1
as expected).

## §3 Honest remainders

- Cookie header decided at construction, reused on reconnect
  (jar not re-evaluated per reconnect).
- PNA: literal-target check only; hostname-rebinding pinning
  not done for SSE (transport resolver backstop is
  unrestricted like navigation).
- Bfcache eligibility with an open stream unchanged (plan
  out-of-scope).
- Worker blob and fetch socket streaming remain separate
  tiers (plan out-of-scope), not claimed.
- `EventSource` not in the M242 registry table (lazy
  accessor, streams precedent); no `Symbol.toStringTag`.

## §4 Battery

Default **2174/0** (+4 parser tests vs M253 2170), realtext
**2196/0**, nodefault **2174/0**, stub **89/0**, TND
**104/47** exit 101, failed set identical to canonical
except the known M227 rename (`tab_traverses_focus`), fuzz
2000/0, M11 style+geometry hashes unmoved.
Incidents: VM restart killed the chain mid-nodefault
(resumed, green phases not rerun); stub/TND first failed to
compile (`es_poll` init missing `#[cfg(feature = "js")]`) —
fixed, rerun green; default binary rebuilt after the fix.

## §5 Regressions and suites

Regressions **453/454** as-run (total grew 452→454: the two
M254 gate scripts joined the set; both modern-probes passed
this run). Sole failure `playwright-element.mjs` (img-late
timing) passed isolated rerun → effective **454/454**.
Raw 17/17, Gate3 23/23, jscompat 149+149+6.
Known-fast median **21.2 ms** (first-use isolated, pin
50 ms unmoved).
Binary shas final: debug `09236d70`, release `975dc9a4`
(pre/post-battery pair `ab14c976`/`ca004776` stable; final
pair differs by the cfg-line fix).

## §6 Changed files

6 modified (bindings, lib, runtime, worker_bindings,
veyra-net Cargo.toml/lib) + 5 new (sse_client.rs,
eventsource_bindings.rs, 2 gate scripts, this evaluation;
M254_PLAN pre-existing untracked). No stale pins found or
changed. No commit/push/dashboard by builder.

## §7 Parent verdict

Parent-verified 2026-12-27. Gate CDP 8/8 parent rerun,
BiDi 8/8, negctl M253 0/8, M242-M253 gates green;
battery 2174/0 default+nodefault, realtext 2196/0, stub
89/0, TND 104/47 canonical, fuzz 2000/0, M11 unmoved;
regressions 453/454 as-run, effective 454/454 (timing
isolated green, both modern-probes passed); raw 17/17,
Gate3 23/23, jscompat 149+149+6; known-fast median
21.2 ms vs unmoved 50 ms pin; debug 09236d70.
Verdict: DONE.
