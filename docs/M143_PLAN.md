# M143 PLAN — CORS Tier 2 gap: the 16th gate check (worker cross-origin module import deny)

## §0. Summary

M142 closed the M137 deviation with 15 gate checks on both drivers — but §7.3
recorded one open gap: worker inclusion is proven by an ENGINE TEST only
(`module_worker_import_uses_default_same_origin_mode`, a real worker runtime
through the shared seam), not by a gate check. The parent accepted that proof
for M142 and recorded a 16th gate check as an open follow-up. El ordered the
Tier 2 gap finished first ("selesaikan gap CORS Tier 2 dulu", 2026-11-25
19:21 WIB) and the CORS Tier 2 follow-up after it ("Dan follow up cors 2",
19:22 WIB). This milestone is the gap: add check 16 — worker cross-origin
module import deny, over BiDi AND its CDP twin — to the two reworked
cross-origin-modules gates. No engine change is expected; if the fixed tree
does NOT deny, §3.2 governs (diagnose to ground truth first).

## §1. Problem and evidence

### §1.1 What the engine test proves — and what it does not

`module_worker_import_uses_default_same_origin_mode` (`veyra-js/src/runtime.rs`,
M142) constructs a REAL worker runtime via `BoaRuntime::new_worker(&shared)`
with the shared `SharedDocState`, installs a recording hook, evaluates a module
importing `./lib.js`, and asserts the hook was called with mode `SameOrigin`
and the import value round-trips. It proves the worker's loader goes through
the shared seam with the default mode. It does NOT prove the engine-side CORS
closure over real HTTP for a worker import: no HTTP server, no redirect hops,
no real `Access-Control-Allow-Origin` headers, no protocol round-trip. The
server-path identity of the hook (the only thing a gate check adds) is
established by M120 (workers share the hook through `SharedDocState`) and
M141 (worker realms over BiDi) — but the END-TO-END denial over the wire, in
a real worker, through a real driver, is unproven. That is the gap.

### §1.2 Audit: the worker import path exists (parent, 2026-11-25)

- Page-level workers are CLASSIC scripts: `create_worker`
  (`crates/veyra-engine-api/src/lib.rs:3260`) fetches the worker script with
  `module_credentials: None` and runs `worker.eval(&source, url)` — the
  `Worker` constructor (`worker_bindings.rs:695`) takes ONLY a URL (length 1,
  `args.first()`); a second `{type: 'module'}` argument is IGNORED, there is
  no module-worker constructor. A worker's own module imports go through the
  module hook, which carries the mode (M142 comment at `lib.rs:3290`).
- A classic script's dynamic `import()` has no importing module, so its mode
  is the default `same-origin` (`Referrer::Script`, no map lookup — M142
  `mode_for_referrer`, `loader.rs:232`; engine test
  `module_dynamic_import_from_classic_uses_same_origin_mode`, main realm).
  The worker realm's loader is the same machinery (`new_worker` shares the
  `SharedDocState`; the M142 worker engine test proves the hook fires for a
  worker module import).
- Observation pattern exists (M120/M141): a worker `postMessage`s JSON back
  to the page; the page stores it in a global; the gate polls the global via
  `evaluate`. The silence gate (`puppeteer-worker-silence-bidi.mjs`) shows
  the worker lifecycle over BiDi (`page.workers()`, timer trigger); the
  cross-origin gate's fixture already has echo endpoints proving `Origin` is
  sent, and its checks 9/10/14 already pin deny outcomes via dynamic
  `import()` in try/catch.
- The worker script itself is fetched same-origin (main server), so no CORS
  applies to it — only its IMPORT is denied. The worker realm survives a
  failed import (the load throw is recorded in `script_errors`; the realm
  still exists — `create_worker` comment), so the worker can catch and report.

### §1.3 The M144 queue (not this milestone)

The "follow up cors 2" bundle, to run AFTER M143 is verified (El's order):
the M142 §5 deviations — entry both-bad error ordering, `Origin: null`
post-cross-origin-hop (shared with `fetch()`), Fetch §4.5 steps 9–10
credentialed-redirect block (shared with `fetch()`), M68 auth retry carrying
the module credentials mode, inline-module mode-map key collision, and a gate
pin that the anonymous entry's fetch sends `Origin` (same-origin ≢ omit,
observable over the wire). Each needs its own audit; none is started here.

## §2. Design — check 16

### §2.1 Shape

ONE new check, added to BOTH gate scripts (the twins stay identical — the
M142 pattern; the §7.3 follow-up says "over BiDi" because the worker
infrastructure is BiDi-centric, but the check itself is driver-neutral and
the CDP twin runs the same page code):

- Fixture (main server, same-origin): `/w16.js`, a CLASSIC worker script:
  `self.onmessage = async (e) => { try { const m = await import(e.data); self.postMessage({ok:true, value:m.v}); } catch (err) { self.postMessage({ok:false, name:err.name, message:err.message}); } };`
  The URL to import arrives via `postMessage` so the fixture stays static
  (the M120 worker pattern — no per-run fixture generation).
- Page code: `const w = new Worker('/w16.js'); w.onmessage = (e) => { window.__w16 = e.data; }; w.postMessage(X + '/noacao.js');` then poll
  `window.__w16` (up to 10 s, the gate's usual budget).
- Assertion: `__w16.ok === false`, `__w16.name === 'TypeError'`,
  `__w16.message` contains `CORS check failed` (the M142 hook error text,
  verbatim through the loader's `TypeError` wrap — the same message check 14
  already asserts for the deny side).
- NEGCTL EXPECTATION (M112 precedent, written BEFORE the fixed-tree run): on
  the unmodified (M141) tree there is NO CORS at all, so the worker import
  LOADS and check 16 FAILS. Negctl: **11/16 both, failing exactly
  {9,10,11,14,16}**. Read both negctl logs in full; any check whose negctl
  verdict differs from this set means the GATE is wrong (or the plan is),
  not the engine.
- Fixed tree: **16/16 both**.

### §2.2 What this check does NOT do

- No allow-side worker check (a worker import WITH ACAO loading is the same
  allow path checks 1–8 already pin; the gap is the DENY only).
- No `use-credentials` worker variant (the entry-mode inheritance check 14
  already pins it for the page; the worker's dynamic import always uses the
  default `same-origin` mode — that IS the point: the worker cannot smuggle
  a different mode in).
- No engine change. See §3.2 for the only exception.

## §3. Implementation

### §3.1 Gate change (the milestone)

1. Add `/w16.js` to the MAIN server fixture in both gate scripts.
2. Add check 16 to both scripts (same name, same assertion, same poll
   budget). Update the header comments: total 15 → 16, negctl expectation
   11/16 failing {9,10,11,14,16}.
3. Re-run: fixed tree 16/16 both; negctl (preserved M141 binary, the M142
   swap-restore pattern) 11/16 both, failing exactly {9,10,11,14,16}.
4. Regression count UNCHANGED (the checks live inside the existing gate
   scripts, which are already in the globs) — verify the count stays 173.

### §3.2 If the fixed tree does NOT deny — STOP and diagnose

Before writing the gate, prove the deny with a MINIMAL repro (a scratch
script, not the gate): same-origin page + worker + dynamic import of the
x-origin no-ACAO module, over BiDi. If the fixed tree denies, proceed (§3.1).
If it does NOT deny, diagnose to ground truth and report the cause BEFORE
changing anything: (a) if the GATE shape is wrong (worker never runs, import
never reaches the hook, message never arrives), fix the shape; (b) if the
ENGINE is wrong (the worker import path bypasses the CORS closure — a real
M142 gap in the worker path), fix it MINIMALLY and adjudicate in §7 — a
missing deny here would be a genuine defect, not a test to bend the engine
for. Do NOT change the engine to pass the gate without a diagnosed cause.

## §4. Gates

- `puppeteer-cross-origin-modules-bidi.mjs`: 15 → **16 checks**.
- `playwright-cross-origin-modules.mjs`: 15 → **16 checks**.
- Negctl (M141 binary): **11/16 both**, failing exactly {9,10,11,14,16}.
- No other gate script changes. No new fixture server (the two loopback
  servers already exist; `/w16.js` joins the main server).

## §5. Deviations and follow-ups

- None new. The M144 queue (§1.3) stays queued. If §3.2(b) triggers, the
  engine fix and its justification go here (builder) and §7 (parent).

## §6. Tallies (builder)

[Builder fills in: fixed-tree gates 16/16 both; negctl 11/16 both with the
failure set; regressions count; any §3.2 diagnosis.]

## §7. Parent verification

[Parent fills in.]

## §8. Logs

[Builder fills in.]
