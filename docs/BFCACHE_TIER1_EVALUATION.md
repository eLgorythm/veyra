# bfcache Tier 1 Evaluation (M181, chain item 24)

## §1 Background

Picked by El 2026-12-09 21:10 WIB after M180 DONE. Audit:
traversal always re-parses stored html, JS/DOM/form state dies
on back/forward, no PageTransitionEvent/persisted/dispatch.
Plan: `docs/M181_PLAN.md`.

## §2 Scope

Park (Document, TabJs) per history entry in Engine keyed
(tab_id, index), cap 2/tab LRU, restore without re-parse,
pagehide/pageshow + PageTransitionEvent, timers frozen while
parked, reload always fresh, popstate unchanged. Out: full
spec eligibility, cross-tab, prerender, scroll restoration.

## §3 Implementation

- New `crates/veyra-engine-api/src/bfcache.rs`: parking store
  `Engine::bfcache: HashMap<u64, Vec<ParkedPage>>` keyed by
  tab id; each `ParkedPage` carries history index, live
  `Document`, url, title, stored html, and the whole `TabJs`
  (main/sandbox/worker/frame runtimes park together).
- Cap 2 parked pages per tab, LRU evict oldest; eviction
  falls back honestly to stored-html reload. Evict/truncate/
  replace/tab-close disposal releases runtimes, records
  worker/frame `Destroyed`, prunes routing maps, force-
  collects (M47 rule).
- Eligibility Tier 1 subset, explicit: live document exists,
  the entry still has stored html, not the initial empty
  `about:blank`. Full spec eligibility is NOT implemented
  (§6).
- Push navigation parks the outgoing document under its old
  index and drops parked forward entries (push truncates).
  Replace and reload discard the outgoing document, fire
  `pagehide persisted=false`, drop any parked copy of the
  current index; reload always fresh, never restores.
  `document.write` rewrite and CDP `Page.setDocumentContent`
  are `LoadKind::Rewrite`: no park, no pagehide/pageshow.
- Traversal: parked target restores without re-parse or
  script re-run; outgoing parks under its own index first.
  Same-index traversal = reload. Non-restore traversal parks
  before stored/local load. Refetch traversal parks first
  and on fetch error rolls the index back and restores the
  parked outgoing document.
- `popstate`/`hashchange` semantics unchanged (M57/M102);
  `pageshow` deferred via `pending_pageshow` so order is
  popstate/hashchange before pageshow for restore
  (`persisted=true`) and fresh traversal load
  (`persisted=false`). Fresh loads fire `pageshow
  persisted=false` after JS `load`, including initial load.
- `PageTransitionEvent` in `veyra-js` bindings: prototype
  chains to `Event.prototype`, readonly `persisted`,
  constructor requires `new`, nonempty type,
  `init.persisted` defaults false; prototype looked up from
  `__veyra_refs` at call time (M169 rule).
- Timers freeze naturally: parked runtimes are not ticked;
  on restore they resume from schedule (may be immediately
  due). Gate pins frozen-while-parked + resume-after-restore.
- Console continuity: parking leaves a placeholder `TabJs`
  (loader id, touch/timezone, `preserved_console`); restore
  adopts the outgoing console log so the actor positional
  watermark stays exact.
- Restore syncs runtime history cells (length/index/state —
  the stack may have grown while parked) and installs via
  core `Tab::restore_live` so `last_html` matches the entry.
- Rust tests `crates/veyra-engine-api/tests/bfcache.rs`:
  4 tests (back/forward live state, reload fresh, cap evict
  reload, PageTransitionEvent constructor), `#[cfg(js)]`.

## §4 Gate

Twin gates, continue-on-failure, loopback fixture `/a`–`/h`
(each page records `__runs`, `__log`, `__ticks`, form input):

- CDP `crates/veyra-devtools/tests/client/playwright-bfcache.mjs`
- BiDi `crates/veyra-bidi/tests/client/puppeteer-bfcache-bidi.mjs`

nd1 title, nd2 `history.back` typeof, then 11 checks:
1 initial `pageshow:false` + ctor/defaults/instanceof;
2 fresh B pageshow false, runs once; 3 back restores A
JS/form/DOM/title, scripts run once; 4 log order
`pageshow:false:true,pagehide:true,popstate,pageshow:true:true`;
5 timer frozen while parked; 6 timer resumes; 7 forward
restores B; 8 back to A same realm; 9 reload always fresh;
10 within cap F restored; 11 cap evict E reloads fresh.

Result: **13/13 both drivers**, exit 0.
Negctl vs M180 binary (`750a6362…`): both drivers exit 1,
**passed 4, failures 9** (checks 1,2,3,4,6,7,8,9,11).
Passing on M180: nd1, nd2, check 5 (vacuous on fresh realm),
check 10 (vacuous runs-once on fresh load) — checks 5 and 10
are effectively nondiscriminating as measured; reported as
such, not as 0/11.

## §5 Verification numbers

Builder verification, `~/workspace/m181-logs/`, tally
`builder-verification-tally.txt`. Binaries: debug
`dde74394cac82bf26f7599b871faa6504822870f3d2aef541fb5a445ffc01810`,
release
`cf7d075688e7469c1c2a82eaf328f907ed29a5b145620937d9cea8d92e902a72`
(touch-forced rebuild reproduced both shas exactly).

- Gate 13/13 both drivers; negctl 4/13 both (9 discriminating
  failures, §4).
- Gates-prev all green incl. M179 iframe 16/16 and M180
  shadow 15/15, both drivers.
- Battery **1958/1978/1958/83** (default/realtext/nodefault/
  stub, all exit 0; +4 vs M180 baseline from the new Rust
  tests), TND **104/47** exit 101, failed set identical to
  `m160-logs-v/tnd-expected-failures.txt`; fuzz + M11 hashes
  green.
- Regressions **256/256**, raw **17/17**, Gate 3 **23/23**,
  jscompat green both drivers + both.
- Lib veyra-js **371/371**, workspace lib **1018/0**;
  matrix **201 rows / VERIFIED 92** (Navigation+history stays
  IMPLEMENTED, updated in MD + JSON); CDP **92 methods /
  16 domains**.

Fix rounds during verification (all recorded, none hidden):
1. Battery default 5 failures: 2 real bugs fixed (stale
   runtime history cells on restore; core `reload()` re-parsing
   the wrong entry's `last_html` after restore → `restore_live`),
   3 pre-bfcache test expectations updated to bfcache semantics
   (stored-traversal triplet now asserted after eviction +
   restore-no-triplet pinned; M47 root retained while parked,
   probe-only after evict; worker parks, dies on evict).
2. Regressions: `playwright-history`, `playwright-history-js`,
   `cdp-history-js` expectations updated — goBack/goForward
   restore returns null response (Chrome bfcache parity),
   popstate log accumulates in the restored realm.

## §6 Deviations and adjudications

- Full spec bfcache eligibility NOT implemented: Cache-Control
  no-store, unload handlers, open WebSocket/EventSource,
  etc. do not block parking. Tier 1 subset only (§3).
- No cross-tab bfcache, prerender, speculation rules, or
  scroll restoration.
- Fragment/pushState entries share a document but parking is
  keyed by history index; only the index left from is parked,
  so some fragment-entry traversals still reload honestly.
- `Page.setDocumentContent` and document.write rewrite fire
  neither pagehide nor pageshow.
- Pageshow handler deferred actions drain at the next JS
  entry point, consistent with existing load-handler behavior.
  Pagehide handler queued navigation actions remain in the
  parked runtime and may drain after restore.
- CDP/BiDi restore event shape is actor-standard navigation
  (commit + DCL milestones, `ContextsRecreated` + `LoadFired`),
  not a spec bfcache-specific event; CDP sees fresh
  execution-context shape although realm/state survived.
  No document network triplet on restore — `page.goBack()`
  returns null, matching Chrome bfcache behavior; the M52
  stored-traversal triplet still fires after eviction.
- Worker/iframe state parks inside `TabJs`; open-connection
  eligibility and frame event re-emission are not fully
  spec-modeled.
- Gate checks 5 and 10 pass vacuously on the M180 negctl
  binary (§4) — nondiscriminating as measured.
- Matrix Navigation+history stays IMPLEMENTED, not VERIFIED.

## §7 Parent verdict

PASS (parent, 2026-12-10). Parent verification in
`~/workspace/m181-logs-v/`: gate 13/13 both drivers, negctl
4/13 vs M180 (9 discriminating fail, checks 5+10
nondiscriminating recorded honestly), battery all green
(TND 104/47 set-identical), regressions 256/256, raw 17/17,
Gate 3 23/23, jscompat green, lib 371/1018, matrix 201/92,
CDP 92/16. Deviations in §6 accepted. Driver died twice
(tick timeout mid-regressions, relaunch from main session);
no clean phase re-run except regressions resume.
