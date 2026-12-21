# M142 PLAN — CORS Tier 2: module loader applies the CORS check + `crossorigin`

## §0. Summary

M137 deleted the `same_origin` gate and loads cross-origin modules with NO CORS check at all
(deliberate deviation, `CROSS_ORIGIN_MODULES_EVALUATION.md` §5.1). M138 built the CORS machinery
for `fetch()` (`cors.rs`: safelist predicates, `cors_check` §4.10, preflight, `filter_response_headers`);
M139 closed its follow-ups; M140 built the credentials channel (`CredentialsMode`, sticky taint).
M142 applies that machinery to the LAST unguarded fetch path: module scripts. Per WHATWG HTML,
module scripts are fetched with CORS mode — the response needs `Access-Control-Allow-Origin` —
and the `crossorigin` attribute selects the credentials mode. After M142, a cross-origin module
whose response carries no (or a mismatched) `Access-Control-Allow-Origin` fails to load with a
`TypeError`, exactly like `fetch()` in M138. Classic scripts are NOT gated (they are `no-cors`
by spec) — this milestone touches module scripts only.

Scope: entry modules (`<script type="module" src>`) + static imports + dynamic `import()`,
in the main realm, via the shared loader (workers inherit it through the shared
`VeyraModuleLoader` if their origin is well-defined — §2.9). NOT in scope: Tier 3 (XHR
same-origin-only + opaque/`no-cors`), `document.cookie`, import-map `"scopes"`, worker import
maps, `<script>` onload/onerror (M99 open follow-up), preflight for modules (none needed —
§2.7).

## §1. Problem and evidence

### §1.1 The M137 deviation, verbatim

> "Per WHATWG HTML, module scripts are fetched with CORS mode (the response needs
> `Access-Control-Allow-Origin`). Veyra has NO CORS implementation, and building one is a
> separate, bigger milestone (response-header parsing, preflight, credentials mode — none of
> which exist). M137 Tier 1 loads cross-origin modules WITHOUT CORS checks: any `http(s)` URL
> the hook can fetch, loads."

M138 built the missing implementation for `fetch()`. M142 is the milestone M137 deferred to.

### §1.2 Two fetch paths — and neither has both halves of the check

Module loads reach the network through TWO paths, and the CORS check needs (a) the response
headers and (b) the credentials mode, which today live in DIFFERENT places on each path:

- **Dynamic/static imports** go through `VeyraModuleLoader::load_imported_module`
  (`crates/veyra-js/src/loader.rs:232`). It resolves the specifier (import maps included),
  then calls the fetch hook. The hook type is the bottleneck (loader.rs:60):

  ```rust
  pub type ModuleFetchHook = Rc<dyn Fn(&str) -> Result<String, String>>;
  ```

  It returns ONLY the source string. `cors_check` (`cors.rs:203`) needs the response headers,
  which the hook discards — but the ENGINE-side closure that implements the hook
  (`crates/veyra-engine-api/src/lib.rs`, `module_hook`, ~1640–1721) HAS them: it calls
  `loader.fetch(&ResourceRequest { … kind: ResourceKind::Script … })` and gets a
  `LoadedResource` with `headers: Vec<(String, String)>`, `final_url`, `status`,
  `content_type`, `redirects` — then returns only `Ok(source)`. The closure knows the
  document origin (`doc_url`) but NOT the credentials mode: the hook signature carries only
  the URL. Conversely the loader knows the referrer (and therefore, in principle, the
  importing module) but NOT the headers.

- **Entry modules** (`<script type="module" src>`) BYPASS `load_imported_module` entirely —
  the M137 gate header says it plainly: "entry modules were NEVER gated — the resource-loader
  fetch has no origin check and entry modules bypass load_imported_module via eval_module".
  Batch 1 (`collect_resources`, `crates/veyra-resource/src/loader.rs:1248`) fetches the source
  into `script_sources`, and the executor evaluates it via `runtime.eval_module_cached`
  (`crates/veyra-js/src/executor.rs:418`). `ScriptEntry` (`executor.rs:47`) carries
  source/kind/defer/async_/order/invoke_if_callable (+ url) — NO credentials mode, NO element,
  NO attributes. The `crossorigin` attribute is readable only at collection time
  (`collect_resources` already reads `src` and `type` off the element) or not at all.

### §1.3 Nothing carries the mode today

- `crossorigin` / `cross_origin`: ZERO matches in `crates/` outside `cors.rs` and the M140
  credential tests. No `HTMLScriptElement.crossOrigin` accessor, no attribute plumbing.
- `ResourceRequest` (`veyra-resource/src/loader.rs:80`) has url/kind/referrer/context_id/
  request_id/method/body — no credentials field, no module marker (module and classic scripts
  are both `ResourceKind::Script`).
- The `parsed` module cache in the loader is keyed by absolute URL only — see §2.2 for why
  that may have to change.

### §1.4 The M137 gate fixture sends NO `Access-Control-Allow-Origin` anywhere

Both gate scripts (`puppeteer-cross-origin-modules-bidi.mjs`,
`playwright-cross-origin-modules.mjs`) serve every module with bare
`{ 'content-type': 'text/javascript' }` and no ACAO header. Under Tier 2, checks 1, 2, 3, 5,
6, 8 and entry check 7 — all asserting that a cross-origin module LOADS — would FAIL. The
gate MUST be reworked as part of this milestone (§4): the fixture sends ACAO for the allow
cases, and new deny checks are added. The 8 M137 checks become the allow-cases (the regression
protection for "modules still load when the server allows"); the deny-checks are the new
discriminators.

### §1.5 What exists to reuse (audit-verified)

- `cors_check(origin, credentials_include, response_headers)` (`cors.rs:203`) — pure, already
  used by `fetch()`; `credentials_include` is exactly (mode == `Include`).
- `same_origin(a, b)` (`loader.rs:66`) — scheme + host + effective port — for the
  cross-origin gate decision (§2.4).
- `CredentialsMode` + `cookies_allowed` + the M140 channel through `fetch_async` — the module
  fetch must REUSE this channel for cookies and the `Origin` header, not invent a second one.
  (Verify what the module fetch passes today — `ResourceRequest` carries no credentials, so
  trace it; §3.3.)
- `serialize_origin(url: &VeyraUrl) -> String` (`bindings.rs:4987`) — PRIVATE to bindings.rs;
  the loader needs the same serialization for the document origin. Either make it `pub(crate)`
  in a shared home or write the loader-local equivalent — do not duplicate the logic in two
  places with two answers.
- The 2026-11-24 CORS research note §2f (verified against HTML/MDN at the time — RE-VERIFY
  live per §2): module scripts ALWAYS mode `cors`; credentials default `same-origin`;
  `crossorigin="anonymous"` → credentials `same-origin` (**NOT `omit` — the trap: a naive
  anonymous→omit mapping is WRONG**); `crossorigin="use-credentials"` → `include`;
  empty/invalid → `anonymous` → `same-origin`. Without the attribute, only `use-credentials`
  matters for modules.

## §2. Design — settle the spec LIVE before any engine code

M139 item 3 and M140 §2.4 are now two for two: the plan's premise was wrong, the live spec
corrected it, and the gate was written to the spec's answer. The builder MUST read the live
HTML Standard ("fetch a module script", "fetch an external module script", the `crossorigin`
attribute state machine) and the live Fetch Standard (§4.10 CORS check, §4.1/§4.5/§4.6) BEFORE
writing engine code, and record the answers — with section numbers — in the eval doc (§2.x
note, same shape as M140 §2.4). The questions:

### §2.1 Entry-module credentials mode from `crossorigin`

Verify §1.5 live: absent → `same-origin`; `anonymous` (including empty/invalid values) →
`same-origin`; `use-credentials` → `include`. There is NO way to get `omit` for a module
script through the attribute. The gate must pin the anonymous→same-origin case explicitly
(ACAO `*` passes; a server that varies on the `Origin` header must still see it).

### §2.2 Dynamic `import()` — inherited mode, and the module-map key

This is the milestone's hardest spec question; do NOT guess it. Settle from the live HTML
Standard: (a) which credentials mode does a dynamic `import()` use — the importing module
script's mode, inherited through the module map / fetch options? (b) Is the module map keyed
by URL alone, or by (URL, credentials mode) — i.e. can the SAME absolute URL be fetched twice
under two modes as two distinct entries? Veyra's `parsed` cache is keyed by URL only. If the
spec keys by (URL, mode), the cache key MUST gain the mode; if the builder finds the spec does
not require it (or Veyra's single-context model makes it moot), record the deviation with the
spec citation. Static imports follow the same rule as dynamic imports (same importing module).

### §2.3 Same-origin short-circuit

The CORS check runs ONLY when the module URL is cross-origin against the DOCUMENT origin
(`same_origin()`). A same-origin module load needs no ACAO — the response tainting is `basic`
and §4.10 never runs. The gate's same-origin control (§4) pins this. (Same rule as M138's
fetch path: the check is a cross-origin phenomenon, not a tax on every load.)

### §2.4 `Origin` header on cross-origin module fetches

A cross-origin module fetch in `cors` mode must send `Origin` (M138's `fetch_binding` sends it
cross-origin only). Trace what the resource-loader fetch sends today for a module URL; if
`Origin` is absent, thread it — through the M140 channel, not a new one. A server that echoes
ACAO from the request `Origin` is the realistic shape; the gate fixture MUST include an
echo-origin allow case (§4), not only ACAO `*`.

### §2.5 Redirects — check the FINAL response

The loader follows redirects (`LoadedResource.final_url`, `redirects`). The CORS check applies
to the FINAL response's headers, against the document origin. If any hop goes cross-origin,
the check applies (the M140 sticky-taint lesson: taint is a property of the fetch, not of the
current hop — a redirect back to the document origin does NOT un-taint the fetch for the
check's purposes; verify the exact shape live and record it).

### §2.6 Preflight — none

Module fetches are GETs with no custom headers — CORS-safelisted, no preflight. Verify live;
do NOT build preflight machinery for modules. If the live text surprises the builder (it
shouldn't), stop and report to the parent before building anything.

### §2.7 Check order vs the MIME gate

CORS first (fetch-level), MIME second (module-script creation). A CORS failure surfaces as a
`TypeError` carrying the `cors_check` message verbatim (`"CORS check failed: …"` — the M138
message shape the fetch path already pins). A MIME failure keeps the existing `BadContentType`
path (M137: cross-origin module with EMPTY content-type = `BadContentType`). The gate pins the
CORS message when ACAO is missing and the MIME type is fine.

### §2.8 Workers

Workers share the same `VeyraModuleLoader` (M137 §5.2 — `BoaRuntime::new_worker`,
`runtime.rs:2073`), so a worker's module imports get the check through the SAME seam, with no
worker-specific work — PROVIDED the worker runtime's `document_url()` (loader.rs:215, the
shared `document_url`) gives a well-defined origin for the gate decision. The builder must
verify what that value is for a worker runtime. If it is well-defined, workers are included
with one gate check proving it; if it is undefined/absent, workers are EXPLICITLY deferred
with a pin test recording the absence — same precedent as M136 §5.5 (workers get no import
maps).

### §2.9 The seam — builder chooses, parent adjudicates

There are two defensible seams; the builder picks ONE per path and justifies it in the eval:

- **(A) Hook carries headers** — change `ModuleFetchHook` to return the response headers with
  the source (e.g. `Result<(String, Vec<(String, String)>), String>` or a small struct);
  `load_imported_module` runs `cors_check` with the mode the loader knows. Ripple: every
  hook constructor (`engine-api` module_hook, `js_fuzz` canned hook, `executor.rs` tests,
  `test262_modules.rs`) must be updated — count them first.
- **(B) Hook carries the mode** — change the hook to `Fn(&str, CredentialsMode) -> …`; the
  ENGINE-side closure runs `cors_check` (it already has `loaded.headers` + `doc_url`) and
  returns `Err` on failure. The loader decides the mode (from the referrer / entry attribute);
  the closure enforces it. One check site, next to the headers.
- **Entry path** (either seam): the mode must travel from `collect_resources` (which reads the
  element) to the fetch — either a new field on `ResourceRequest` (carrying the mode and, if
  needed, a module marker so classic scripts are never gated) with the check in
  `ResourceLoader::finish` next to the MIME gate, or a mode field on `ScriptEntry` with the
  check at eval time against the stored `LoadedResource` headers. The builder picks; the
  constraint is that the entry check runs BEFORE `eval_module_cached` and the failure follows
  the existing failed-entry-module path (resource error recorded, module never evaluates —
  do NOT invent a new event; `<script>` onload/onerror never fire, M99 open follow-up).

Constraints on ANY seam: exactly ONE check site per path (no double-checking — a module
fetched once must be checked once); classic scripts NEVER gated; no second credentials
channel; no new preflight machinery; the `parsed` cache behavior follows §2.2.

## §3. Implementation

1. **Live-spec read first** (§2) — record the answers with section numbers in the eval doc
   BEFORE engine code. If any §2 answer contradicts this plan, the plan is wrong, not the
   spec: correct the plan in the eval and tell the parent in the report-back.
2. **Thread the mode.** `collect_resources` reads `crossorigin` off the `<script>` element
   (same site that reads `src`/`type`); the loader tracks the importing module's mode for
   imports (cache keying per §2.2). Wire the mode through the chosen seam (§2.9).
3. **Enforce the check.** `cors_check` at the seam, gated on cross-origin (§2.3), against the
   FINAL response headers (§2.5), CORS-before-MIME (§2.7). Thread `Origin` + credentials
   through the module fetch via the M140 channel (§2.4, §3.3 of the M140 plan — reuse
   `FetchCredentials`/`cookies_allowed`, do not re-implement).
4. **Failure mode.** CORS failure → `TypeError` with the `cors_check` message verbatim, at
   both paths (import rejection reason; entry-module resource error + `modules_failed`, module
   never evaluates). No new events, no silent success, no fake module.
5. **Engine tests** (M138/M140 precedent: double-digit, all passing by name). Cover at the
   seam: allow with ACAO `*` (mode same-origin), allow with echo-origin + ACAC (mode include),
   deny with no ACAO, deny with mismatched ACAO, deny include-without-ACAC, same-origin
   no-ACAO passes, anonymous→same-origin (NOT omit), invalid/empty `crossorigin` → same-origin,
   entry-module mode from the attribute, dynamic-import mode inheritance (per §2.2).
6. **Gate rework + docs.** Rework the two M137 gate scripts in place (§4); update
   `TEST_CAPABILITY_MATRIX.md` (the cross-origin-modules row — M137's row 98 — from "loads
   without CORS" to "CORS-enforced"); jscompat MUST stay 78/0/0 both (its fixtures are
   same-origin; if any jscompat check moves, that is a defect, not a re-baseline).

## §4. Gates

**Rework the two M137 gate scripts in place** (same files, same 8 checks as allow-cases, new
checks appended). Fixture: the SAME two loopback servers (different ports = cross-origin),
but the servers now send ACAO per path — an allow set and a deny set. The x-origin server
needs at least: `/xlib.js` etc. with `ACAO: *` (allow, mode same-origin); an echo-origin
endpoint (`ACAO: <request Origin>`, for the include-allow case, + `ACAC: true`); a no-ACAO
endpoint; a mismatched-ACAO endpoint (`ACAO: https://example.invalid`); an include-without-
ACAC endpoint. The main-origin server needs the same echo/no-ACAO variants for the entry's
absolute import (check 7's target).

Checks (both drivers, identical):
- **1–8 (M137, now allow-cases):** cross-origin import loads, transitive import loads,
  `import.meta.resolve` + import loads, 404 throws (NOT 'not supported'), `import.meta.url`,
  import-map entry loads, import-map prefix entry loads, entry module + absolute import loads
  — all with ACAO present. These MUST keep passing: they are the regression protection.
- **9 (deny):** dynamic `import()` of a cross-origin module with NO ACAO → `TypeError`,
  message contains `CORS check failed`.
- **10 (deny):** ACAO mismatched (echoes a different origin) → same `TypeError`.
- **11 (deny):** entry module with `crossorigin="use-credentials"`, server echoes the origin
  but WITHOUT `ACAC: true` → `TypeError`.
- **12 (allow):** entry module with `crossorigin="use-credentials"`, server echoes the origin
  WITH `ACAC: true` → loads.
- **13 (allow):** entry module with `crossorigin="anonymous"` + `ACAO: *` → loads (pins
  anonymous→same-origin, NOT omit).
- **14 (inheritance):** dynamic `import()` from an entry module loaded with
  `use-credentials` inherits `include` — the import of a cross-origin module succeeds ONLY
  with echo-origin + ACAC, and FAILS against the no-ACAC endpoint. (Shape follows the §2.2
  live answer; if the spec says otherwise, the check follows the spec and the eval says so.)
- **15 (control):** same-origin module import with NO ACAO → loads. Passes on the old tree by
  design — record as CONTROL (M112 precedent), not a discriminator.

**Negctl — enumerate BEFORE the fixed-tree run** (M112 precedent; the corrected gate's
expectation is written in the eval §4 first, then measured). On the unmodified tree there is
NO CORS at all, so: checks 1–8 + 12 + 13 + 15 PASS (everything loads); checks 9, 10, 11, 14
(the deny half) FAIL (they load when they must not). The negctl is therefore a MIXED
expectation — write the exact expected pass-set per driver before running it, and read both
negctl logs in full. Any check whose negctl verdict differs from the written expectation
means the gate is wrong (or the plan is), not the engine — correct the gate, never bend the
engine to it.

Shape notes (M137 pattern, keep): dynamic `import()` in try/catch per check (a failed STATIC
import fails the link phase before any code runs); 10 s watchdog per evaluate; exit 0 = all
pass; summary JSON on stdout. Regression count STAYS 173 (rework in place, no new files) —
if the builder judges a separate gate file cleaner, say so in the report-back and the parent
adjudicates the count then; do not silently change it.

## §5. Deviations and follow-ups

- Tier 3 stays open (XHR same-origin-only + opaque/`no-cors`, `Response.type` opaque arm).
- `document.cookie` stays unbuilt.
- Same-origin `Origin` sending (M138 §5.3) — if Tier 2 threads `Origin` for module fetches
  only, the fetch/XHR half of that follow-up stays open; note which half closed.
- Worker import maps (M136 §5.5) stay open; workers' CORS inclusion follows §2.8.
- Module-map keying (§2.2) if deferred — record as a deviation with the spec citation.
- `<script>` onload/onerror (M99) stays open — a CORS-blocked entry module produces no
  element event in Veyra today, same as any other failed entry script.

## §6. Tallies (builder)

[Builder fills in.]

## §7. Parent verification

[Parent fills in.]

## §8. Logs

[Builder fills in: `~/workspace/m142-logs/`.]
