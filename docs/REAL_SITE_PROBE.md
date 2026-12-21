# Real-site probe (M43) — Playwright against real websites

**Date:** 2026-11-09, ~13:00 WIB. **Binary:** `target/debug/veyra`
(M42 build, untouched). **Driver:** playwright-core 1.65.0 over CDP
(`connectOverCDP`), one server, sites sequential, **10 s timeout per
step** (plan §2). **Exit code of the probe script: 0** — all three
sites were attempted and results recorded. The probe measures only;
**zero engine source changes** (Veyra is not a git repo; no `.rs`
file was modified during this task — newest `.rs` mtime is
2026-11-09 04:47 UTC, the M42 build, before this session).

Script: `crates/veyra-devtools/tests/client/playwright-probe.mjs`.
Raw outputs: `~/workspace/m43-logs/` — `probe-stdout.txt` (one JSON
line per site + `PROBE_EXIT=0`), `probe-stderr.txt`,
`site-{example,hackernews,wikipedia}.json`.

No site blocked the probe (no bot wall, no CAPTCHA on any of the
three). TLS verification works: rustls + webpki-roots verified real
certificates on all three hosts.

## §1. example.com — FULL PASS (no first failure)

| Step | Result |
|---|---|
| goto (domcontentloaded) | ok, **548 ms** |
| networkidle | ok, **498 ms** |
| title | ok, **"Example Domain"** (69 ms) |
| body | ok — `textContent` 156 chars: "This domain is for use in documentation examples…" |
| screenshot | ok, **58,018 bytes** (1,470 ms) |
| localStorage | `typeof` → `"undefined"`; direct access → `ReferenceError: localStorage is not defined` |

Findings (both pre-known gaps, now observed on a real site):
- **`Element.innerText` is NOT implemented** — `innerTextPresent: false`.
  Only `textContent` works. Any page script or helper reading
  `innerText` gets `undefined`.
- **No localStorage** — as expected (M42 F2). `typeof` returns
  `"undefined"` (never throws); direct access throws ReferenceError.

## §2. news.ycombinator.com — probe timeout; NOT reproduced

Probe run: **first failure = `goto`, `page.goto: Timeout 10000ms
exceeded`** (waiting until `domcontentloaded`). All later steps
skipped. 33,521-byte HTML, 4 subresources
(`news.css`, `hn.js`, `y18.svg`, `s.gif`).

**Follow-up (same task, diagnostic — not a probe re-run): the
timeout did NOT reproduce in 4/4 runs.**
- Raw CDP, single target (`diag-cdp-nav.mjs`): load burst at
  **1.28 s** — all 5 requests 200, `lifecycleEvent DOMContentLoaded`
  + `loadEventFired` received.
- Raw CDP, two targets, second navigates (`diag-two-targets.mjs`):
  load burst at **1.09 s** on the second target's session
  (`frameNavigated frame=3`, `DOMContentLoaded frame=3`) — server
  routing to the second target is correct.
- Playwright, exact probe sequence (`repro-pw-hn.mjs`):
  **HN OK in 1,405 ms**.
- Playwright, exact replication incl. screenshot + `page.close()`
  (`repro-pw-hn2.mjs`): **HN OK in 938 ms**, title "Hacker News";
  `page.close()` 49 ms, `browser.close()` 7 ms — no hang anywhere.

Driver audit (coreBundle.js): `domcontentloaded` is satisfied by
`Page.lifecycleEvent` name `DOMContentLoaded` (or
`Page.domContentEventFired`); Veyra emits the full burst
(`init`, `DOMContentLoaded`, `load` + `loadEventFired`) and
`Page.setLifecycleEventsEnabled` correctly sets the per-session
flag (server.rs:1789). Nothing in the engine, server routing, or
driver path explains a 10 s stall — no hang, no missing API, no
routing bug found.

**Classification: TRANSIENT, unreproduced.** Most likely a one-off
network stall (DNS / TLS-handshake scheduling in the sandbox) on
that single fetch — **stated as a guess, not proven**: the failed
run left no driver log to prove which. Not a systematic engine
gap; do not build a milestone on it. If it ever recurs, re-run
with `DEBUG=pw:protocol` on the failing run itself.

## §3. en.wikipedia.org/wiki/Internet — goto timeout; load is real but slow

Probe run: **first failure = `goto`, `page.goto: Timeout 10000ms
exceeded`** (waiting until `domcontentloaded`). All later steps
skipped.

**Diagnostic (`diag-cdp-nav.mjs`, 25 s budget) proves the load
DOES complete — it just takes ~18.5 s:**
- `Page.navigate` replied at **18.51 s** (the synchronous load
  blocks the actor; the reply comes only after the whole load).
- **53 requests, all 200/302**, in a burst at 18.54–18.56 s:
  document 1,142,843 bytes; 2 stylesheets (213,080 + 6,881);
  1 script (71,210); 49 images (incl. the CentralAutoLogin 1×1
  tracking pixel, 302 → auth.wikimedia.org, followed fine).
- `lifecycleEvent init / DOMContentLoaded / load` +
  `loadEventFired` all arrived at **18.56 s**.

So this is **load latency, not load failure**. The page would load
with a longer timeout. What makes it slow (inference from the
numbers, labelled as such — the burst event timing does not
apportion per-request time): 1.1 MB HTML + 52 subresources fetched
**synchronously, sequentially, one fresh TLS connection per
fetch** (curl fetches the document alone in 1.49 s), plus
parse + layout of a large DOM. ~17 s of the 18.5 s is the
subresource phase.

Second facet, structural: Veyra emits `DOMContentLoaded` only
**together with `load`, at the very end of the synchronous load**
(server.rs:3663 — one burst). Playwright therefore cannot observe
DCL early; `waitUntil: 'domcontentloaded'` waits for the full
load. On a heavy page that is the difference between resolving
and timing out.

## §4. Ranked gap list (what blocks real sites first)

1. **Synchronous full-load latency** — the single biggest real-site
   blocker. Any heavy page (Wikipedia: 18.5 s) exceeds a 10 s
   `goto` timeout. Facets: (a) subresources fetched sequentially
   with a fresh TLS connection per fetch — no parallelism, no
   connection reuse; (b) `DOMContentLoaded` is emitted only with
   `load` at the end, so early-DCL waiters gain nothing. Fix
   direction (M44+, not this probe): parallel/pooled fetching,
   and/or emit DCL when the parser finishes instead of with load.
2. **`Element.innerText` missing** — observed on the one fully
   loaded site. Small, concrete, independently fixable.
3. **No localStorage** (already known, M42 F2) — blocks
   `storageState` with origins and any site touching
   `localStorage` at load. Needs its own milestone.
4. **HN probe timeout — transient, unreproduced** (see §2). Not a
   gap. Recorded so nobody builds on a ghost.
5. Not gaps (proven by this probe): TLS verification of real
   certs works; no bot wall / CAPTCHA on these three sites;
   cookie/cache isolation was not re-tested here (M42 gates
   cover it on fixtures).

## §5. Out of scope / not probed

- Framework-heavy sites (React/Vue/etc.) — next probe tier,
  after gap 1 is addressed.
- `fullPage` screenshots (need scrolling — not built).
- Login/paywall pages.
- `storageState` with origins (blocked by gap 3).

## §6. Evidence index (`~/workspace/m43-logs/`)

- `probe-stdout.txt`, `probe-stderr.txt` — the probe run
  (`PROBE_EXIT=0`).
- `site-example.json`, `site-hackernews.json`,
  `site-wikipedia.json` — per-site JSON.
- `diag-cdp-nav.mjs` + `diag-hn.txt` + `diag-wiki.txt` — raw-CDP
  load timelines (HN burst 1.28 s; Wikipedia burst 18.56 s).
- `diag-two-targets.mjs` + `diag-two-targets-hn.txt` — lifecycle
  burst reaches the second target's session (1.09 s).
- `repro-pw-hn.mjs` + `repro-pw-hn-stdout/stderr.txt` — Playwright
  repro, HN OK 1,405 ms.
- `repro-pw-hn2-stdout/stderr.txt` — exact replication incl.
  screenshot + close, HN OK 938 ms, title "Hacker News". (The
  repro2 script itself was written straight into the client dir
  and deleted after the run; only its logs remain here.)
- `playwright-probe.mjs` itself lives in
  `crates/veyra-devtools/tests/client/` (diagnostic scripts in
  `m43-logs/` only; the two `repro-pw-hn*.mjs` copies in the
  client dir were deleted after the runs).

## §7. Parent verification (filled by the parent agent)

**My re-run of the same script**
(`~/workspace/m43-logs/v-probe-stdout.txt`, exit 0, no script
changes):
- example.com FULL PASS — goto 552 ms, networkidle 499 ms,
  title "Example Domain", textContent 156 chars, screenshot
  **58,018 bytes (byte-identical to the agent's run)**,
  localStorage typeof `"undefined"` + ReferenceError.
  Near-identical to the agent's numbers (548/498 ms).
- hackernews FULL PASS — goto 939 ms, networkidle 500 ms,
  title "Hacker News", body textContent 3,788 chars (real
  front-page text), screenshot 62,370 bytes. **This is the
  5th consecutive successful HN load** (agent's 4 repros +
  mine) — the probe's single HN timeout is confirmed
  transient, not a systematic gap.
- wikipedia goto timeout at 10 s, all later steps skipped —
  **reproduces the agent's finding exactly**, consistent
  with the 18.5 s load proven by the raw-CDP diag.

**Checks:** doc numbers verified against the raw per-site
JSONs (all three match exactly); diag numbers verified in
the raw logs (HN burst 1.28 s, wiki navigate reply 18.51 s /
burst 18.54 s, document 1,142,843 bytes); the DCL-burst claim
verified in code (server.rs:3663 comment — the lifecycle
burst is emitted together after the synchronous load).
Zero engine changes: no `.rs` file modified at/after
06:00 UTC (the probe window); the only file added is
`playwright-probe.mjs`. No stray servers (`v-stray.txt`
empty).

**One correction:** the doc's "newest .rs mtime is
2026-11-09 04:47 UTC" is wrong — the actual newest .rs
mtime is 12:31 WIB = **05:31 UTC**
(`veyra-net/tests/common.rs`, an M42-era write). The
conclusion (nothing changed during the probe) is
unaffected.

**DONE decision:** M43 DONE. The probe measured what it was
supposed to measure; the ranked gap list in §4 stands:
(1) synchronous full-load latency, (2) `Element.innerText`,
(3) localStorage. The HN timeout is a confirmed transient.
