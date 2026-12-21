# M144 PLAN — CORS Tier 2 follow-up bundle (6 items)

## §0. Summary

El ordered it 2026-11-25 19:21–19:22 WIB ("selesaikan gap CORS Tier 2 dulu,
dan follow-up CORS 2"): M143 (the 16th worker gate check) first, then this
bundle — the six open deviations from M142 §5 + the M143 plan §1.3. All six
are small, well-bounded, and audit-verified below; two of them (items 2, 3)
touch the SHARED redirect loop (`fetch_async` in `veyra-net`), so the full
suite is the tripwire, not an afterthought. Standing rule (M139/M140/M142):
the builder reads the LIVE Fetch Standard text BEFORE writing engine code
for items 2 and 3; if the spec says this plan is wrong, the spec wins and
the correction goes on the record.

## §1. Problem and evidence (audit-verified by the parent, 2026-11-26)

### §1.1 Item 1 — entry both-bad error ordering

A module ENTRY that is BOTH CORS-bad and MIME-bad reports the loader's
original error, not the CORS error. The import path already re-checks: the
engine-side hook closure's Err arm (`crates/veyra-engine-api/src/lib.rs:1747`)
runs `cors_check_module_fetch` when `err.http_response` is `Some`, and a CORS
failure replaces the error on the JS surface (the loader's own error log
keeps its single original entry). The batch-1 entry loop does NOT: its
`if let (Some(mode), Ok(loaded))` check site (lib.rs:6642) only runs on `Ok`,
and its `Err(_)` arm (lib.rs:6708) DISCARDS the error entirely — evicting the
stale entry, nothing else. The plumbing exists: `fetch_many_logged` returns
`Vec<Result<LoadedResource, ResourceError>>` and `ResourceError.http_response:
Option<HttpResponse>` (`veyra-resource/src/loader.rs:157-161`) carries the
response when one was received. Open question for the builder (adjudicated
in §7): the entry loop has no JS surface to replace — its surface IS the
loader's error list + the evicted entry. Mirror the import path's semantics
(CORS failure recorded, loader log keeps ONE entry — do NOT double-record)
and state the chosen shape in the eval.

### §1.2 Item 2 — `Origin: null` after a cross-origin hop

The M142 Origin-insertion site (`veyra-net/src/client.rs:1068-1090`) carries
the comment verbatim: "Redirect hops re-send the same document origin (the
post-cross-origin-hop `Origin: null` rule is a shared follow-up with
`fetch()`)." The loop already tracks the exact signal it needs: `tainted`
becomes true once ANY hop is cross-origin with the request origin (the M140
sticky-taint evaluation, same loop, just above). What is NOT settled is the
rule itself: the parent does NOT assert from memory when Origin becomes null
(which hops, cors-mode only or all, whether it persists on a redirect back
to the original origin). The builder settles it from live Fetch Standard
text (§4.4/§4.5/§4.6 — quote the steps in the eval, M140 §2.4 precedent)
BEFORE touching the loop. The fix lands in the shared `fetch_async` loop,
so `fetch()` AND modules get it together; the M138 cors-fetch gates and the
M140 credentials gates are the tripwires.

### §1.3 Item 3 — Fetch §4.5 steps 9–10: credentialed-redirect block

A redirect whose `Location` contains credentials (userinfo) must fail with
a network error instead of being followed. It is NOT implemented, and it
CANNOT be implemented inside `resolve_redirect`: `VeyraUrl` strips userinfo
(`veyra-core/src/url.rs:256`, "Never includes userinfo"), so by the time
`resolve_redirect` (`veyra-net/src/redirect.rs:19`) parses the target, the
credentials are already gone. The check must happen on the RAW `Location`
string in the `fetch_async` redirect branch (client.rs, the `is_redirect`
arm — `let location = find_header(&headers, "location")`), BEFORE
`resolve_redirect` consumes it. The builder settles the exact step text live
(Fetch §4.5 steps 9–10: what counts as "includes credentials", and that the
result is a network error at the redirect step) and quotes it in the eval.
Shared loop again — `fetch()` AND modules get it together.

### §1.4 Item 4 — M68 auth retry does not carry the module credentials mode

The 401 consult (`veyra-resource/src/loader.rs:941`) re-issues the same GET
with an `Authorization` header via `retry_subresource_with_auth`
(loader.rs:568): `fetch_raw_with_headers[_no_cache](context_id, url,
&[("authorization", auth)])` — the plain variants, WITHOUT `FetchCredentials`.
The M142 `fetch_raw_with_method` (+`_no_cache`) 6th parameter exists for
exactly this; the retry does not use it, so the retried request gets the
`None` treatment (unconditional cookie attach, no Origin handling) instead of
the entry's mode. Both retry call sites (the auth consult AND the Digest
`stale=true` bounded re-retry) go through the ONE function, so one change
covers both. The retried RESPONSE still flows through the batch-1 entry loop
afterwards, so its CORS check is intact — only the retried REQUEST's
credentials treatment is missing. Gate design is the builder's: the gate must
DISTINGUISH "retry carried the mode" from "retry dropped it" — the natural
observable is a fixture endpoint recording the retried request's
`Origin`/`Cookie` headers (same observation-endpoint pattern as item 6).

### §1.5 Item 5 — inline-module mode-map key collision

`modes: RefCell<HashMap<String, CredentialsMode>>` (`veyra-js/src/loader.rs:200`)
is keyed by the module's absolute URL string; `record_mode(&abs, mode)`
(loader.rs:334) and `record_module_mode` (executor.rs:449) both key by URL.
An INLINE module's key IS its document URL — two inline modules on one page
with different `crossorigin` attributes share the key, last wins, and a
dynamic import from the FIRST inline module reads the SECOND one's mode
(`mode_for_referrer`, loader.rs:232, looks up `modes[path]` for
`Referrer::Module`). Documented M142 micro-deviation. The builder audits the
inline-module recording path and chooses the distinguishing key (per-script
counter, element identity, or an equivalent — the key must survive the
`Referrer::Module` lookup). Gate: two inline modules, different `crossorigin`
(`anonymous` vs `use-credentials`), importing the SAME cross-origin module
through the echo endpoints — the two imports must behave differently (the
`anonymous` one loads on ACAO `*` and denies on echo-without-ACAC; the
`use-credentials` one needs echo+ACAC). On the old tree they collide, so the
check FAILS there by design.

### §1.6 Item 6 — gate pin: the anonymous entry's fetch sends `Origin`

M142 §5: "check 13 pins anonymous ≢ include, the exact same-origin-vs-omit
distinction is pinned by engine tests only." The distinction IS observable
over the wire — `same-origin` mode sends `Origin` on a cross-origin fetch,
`omit` would send none — but no gate observes it today: the fixture has NO
observation side-channel (parent grep: no `__observed`/`__seen` endpoint in
either gate script), and the page cannot read a module fetch's request
headers. Design (fixed): the x-origin server records the `Origin` header it
saw on `/entry13.js` and exposes it via a `GET /__observed-entry13-origin`
endpoint; the gate reads it after the entries page loads and asserts it
EQUALS the main origin. On the M141 binary module fetches send NO `Origin`
at all (Origin insertion is M142), so the check FAILS on the old tree.
Builder may adjust the endpoint name/shape; the assertion is fixed.

## §2. Design — rules that govern all six items

### §2.1 Live spec first (items 2, 3 — hard rule)

Before ANY engine code in the shared redirect loop, the builder reads
fetch.spec.whatwg.org live and quotes the governing steps in the eval doc:
for item 2, the `Origin: null` rule (which section, which conditions, does
it persist on redirect-back); for item 3, §4.5 steps 9–10 (what counts as
"includes credentials", network-error result). If the live text contradicts
§1.2/§1.3, the SPEC wins — the plan section is corrected on the record
(M139 item-3 precedent: the parent owned the wrong premise publicly).
No engine code for items 2–3 until the spec quotes are in the eval.

### §2.2 One seam per item, no drive-bys

- (1) Batch-1 entry loop Err arm only — mirror the import-path Err arm.
- (2)+(3) The shared `fetch_async` redirect branch only — no per-caller
  forks. `fetch()`, XHR, modules, navigation all share the loop; a fix that
  special-cases one caller is wrong.
- (4) `retry_subresource_with_auth` only (+ its `fetch_raw_with_headers`
  variants if a credentials parameter is needed — reuse the M142 6th-param
  pattern, do not invent a second channel).
- (5) The mode-map keying only — `record_mode` / `mode_for_referrer` /
  `record_module_mode`. Do NOT rework the loader's module identity.
- (6) Gate + fixture only — no engine change.
- No item may change another item's gate, and no item may touch the
  `fetch()` binding, the preflight path, or the M140 cookie rules except
  through the shared loop items (2, 3).

### §2.3 Gates — homes and negctl discipline

- Module-surface checks (items 1, 4, 5, 6) go in the cross-origin-modules
  gates (`puppeteer-cross-origin-modules-bidi.mjs` /
  `playwright-cross-origin-modules.mjs`), 16 → **20 checks**. All four FAIL
  on the M141 binary by design (items 1/4/5 need the new engine behaviour;
  item 6 needs M142's Origin insertion).
- Shared-loop checks (items 2, 3) go in the M138 cors-fetch gates
  (`puppeteer-cors-fetch-bidi.mjs` / `playwright-cors-fetch.mjs`) — confirm
  the current check count from the files first, then extend. Both FAIL on
  the old tree by design.
- The twins stay identical (the M142 pattern — diff after the edit; only
  pre-existing driver-specific parts differ).
- NEGCTL EXPECTATIONS are written in the eval BEFORE the fixed-tree run
  (M112 precedent). Any check whose negctl verdict differs from its written
  expectation means the GATE is wrong (or the plan is), not the engine.
- Engine tests: every engine item (1–5) gets engine tests by name in the
  eval (the M142 pattern: cors.rs / loader / runtime / client modules as
  appropriate). Item 6 is gate-only.

## §3. Implementation

Order: (6) first (gate-only, no engine risk), then (1), (5), (4), then
(2)+(3) together (spec-settled, shared loop, last because the blast radius
is widest). Per item: minimal repro or engine test FIRST proving the current
behaviour, then the fix, then the gate, then negctl for that item's checks.
If any item's live-spec reading or repro shows the plan's framing is wrong,
STOP that item, record it, and continue the others — one blocked item does
not hold the bundle.

## §4. Gates

- Cross-origin-modules gates: 16 → **20 checks** (items 1, 4, 5, 6).
- Cors-fetch gates: **8 → 10 checks** (items 2, 3; base count verified
  from the files by the parent, 2026-11-26).
- Negctl (preserved M141 binary, M142/M143 swap-restore pattern, binary
  restored byte-identical after): every NEW check FAILS on the old tree;
  the old checks keep their M143 negctl set {9,10,11,14,16} for the
  x-origin gates.
- Regression count UNCHANGED (all checks live inside existing gate scripts
  already in the globs) — verify the count stays 173.

## §5. Deviations and follow-ups

- None new at plan time. Anything an item cannot close goes here with its
  reason (builder) and the parent adjudicates in §7. CORS Tier 3 (XHR +
  opaque) stays queued, NOT part of this bundle. M79 parked, Bab IV
  excluded.

## §6. Tallies (builder)

[Builder fills in: per-item gates + negctl; battery; regressions; raw;
Gate 3; probes; jscompat; engine-test delta.]

## §7. Parent verification

[Parent fills in.]

## §8. Logs

[Builder fills in.]
