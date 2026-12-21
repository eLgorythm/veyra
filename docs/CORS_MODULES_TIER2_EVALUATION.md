# M142 EVALUATION — CORS Tier 2: module loader applies the CORS check + `crossorigin`

## §0. Summary

M137 loaded cross-origin modules with NO CORS at all (deliberate deviation).
M138 built the CORS machinery for `fetch()`; M140 built the credentials channel.
M142 applies both to the last unguarded fetch path: module scripts.
After M142, a cross-origin module whose response fails the Fetch §4.10 CORS
check fails to load with a `TypeError` carrying the `cors_check` message
verbatim — exactly like `fetch()` in M138. Classic scripts are NEVER gated
(they are `no-cors` by spec).

Scope: entry modules (`<script type="module" src>`) + static imports +
dynamic `import()`, main realm, via the shared loader (workers inherit it
through the shared `VeyraModuleLoader` + shared `SharedDocState` — §2.8).
NOT in scope: Tier 3 (XHR same-origin-only + opaque/`no-cors`),
`document.cookie`, import-map `"scopes"`, worker import maps, `<script>`
onload/onerror (M99), preflight for modules (none needed — §2.6).

## §1. Problem and evidence

M137 (2026-11-24) removed the loader's same-origin gate: cross-origin
modules load with NO CORS at all — a deliberate, recorded deviation
("loads without CORS"). Two fetch paths, neither with both halves:

- **Imports** (static + dynamic `import()`): `VeyraModuleLoader::
  load_imported_module` (`crates/veyra-js/src/loader.rs:232`). The hook
  type was the bottleneck: `pub type ModuleFetchHook = Rc<dyn Fn(&str)
  -> Result<String, String>>` (`loader.rs:60`) — it returned ONLY the
  source and discarded the headers. The engine-side closure in
  `crates/veyra-engine-api/src/lib.rs` (`module_hook`, ~1640–1721) HAD
  the headers (`LoadedResource` with headers/final_url/status/
  content_type/redirects) + the document origin, but NOT the mode.
- **Entries** (`<script type="module" src>`): BYPASS
  `load_imported_module` entirely — batch 1 (`collect_resources`,
  `crates/veyra-resource/src/loader.rs:1248`) fetches into
  `script_sources`, the executor evaluates via
  `runtime.eval_module_cached` (`crates/veyra-js/src/executor.rs:418`).
  `ScriptEntry` (`executor.rs:47`) carried source/kind/defer/async_/
  order/invoke_if_callable (+ url) — NO mode, NO element, NO attributes.
- `crossorigin` / `cross_origin`: ZERO matches in `crates/` outside
  `cors.rs` and the M140 tests — the attribute was never read for modules.
- `ResourceRequest` (`veyra-resource/src/loader.rs:80`) had url/kind/
  referrer/context_id/request_id/method/body — no credentials field, no
  module marker. The `parsed` module cache is keyed by absolute URL only.
- The module fetch went through `ResourceLoader::fetch` /
  `fetch_many` → `HttpClient::fetch_raw` / `fetch_many` →
  `fetch_async` with `credentials: None` — which sends NO `Origin`
  header and attaches cookies UNCONDITIONALLY (§2.4 trace).

Reuse (all pre-existing, §1.5 of the plan): `cors_check(origin,
credentials_include, response_headers)` (`cors.rs:203`) — matches live
Fetch §4.10; `same_origin(a, b)` (`loader.rs:66`); `CredentialsMode` +
`cookies_allowed` + the M140 channel through `fetch_async` (reused, no
second channel); `serialize_origin(url: &VeyraUrl) -> String`
(`bindings.rs:4987`) — PRIVATE to bindings.rs, so M142 gives it a single
public home (`VeyraUrl::serialize_origin`, `veyra-core/src/url.rs`) and
bindings.rs now calls that (no duplicated logic, no two answers).

## §2. Live-spec answers (read BEFORE any engine code)

Sources crawled live 2026-11-25 06:33–06:34 UTC (all WHATWG, current):
- HTML Standard, multipage `webappapis.html` — page ID 3620268239249433554
  ("fetch a module script", "fetch a single module script", HostLoadImportedModule §8.1.6.7.3).
- HTML Standard, multipage `scripting.html` — page ID 3387511328827323537
  ("prepare a script" §4.12.1.1 steps 26–33).
- HTML Standard, multipage `urls-and-fetching.html` — page ID 5238542706638751656
  (CORS settings attributes §2.5.4).
- Fetch Standard `fetch.spec.whatwg.org/` — page ID 803753665642776268
  (same page ID as M140's read; §4.4 HTTP fetch, §4.5 HTTP-redirect fetch,
  §4.6 HTTP-network-or-cache fetch, §4.10 CORS check).
- Corroboration (search results, same session): Chrome 71 Beta blog (2018),
  WebKit bugs 189888 / 210326 + changeset 260003, whatwg/html PR #3656,
  MDN `crossorigin` + "Using modules on the web" + `modulepreload`, WPT
  history (2017 commit 9f47f813 vs 2018 PR #13176), http.dev CORS guide
  ("CORS and redirects").

### §2.1 Entry-module credentials mode from `crossorigin` — PLAN CORRECT

- HTML §4.12.1.1 step 27 (live `scripting.html`): "Let *module script
  credentials mode* be the CORS settings attribute credentials mode for
  *el*'s `crossorigin` content attribute." Step 33 builds the script fetch
  options with credentials mode = that value.
- HTML §2.5.4 (live `urls-and-fetching.html`): the CORS-settings-attribute
  credentials-mode translation switches on the attribute's state:
  Anonymous → "`same-origin`", Use Credentials → "`include`". The No CORS
  row's value is NOT rendered by the crawler (blank in every crawl:
  multipage, dev edition, dejavu, whatpr) — a rendering gap, recorded
  honestly here; the BEHAVIOUR is settled by the 2018 spec change below,
  not by that cell.
- The 2018 change (whatwg/html PR #3656, "Change how module scripts are
  fetched", merged): the default credentials mode for module script
  requests changed from "`omit`" to "`same-origin`". Chrome 71 Beta blog:
  "The default credentials mode for module script requests is changing
  from `"omit"` to `"same-origin"`, providing credentials to same-origin
  module script requests and their descendant scripts (static and dynamic
  imports)." WebKit bug 210326 / changeset 260003 (2020-04-13): "The
  original spec was using 'omit' crossorigin for modules when crossorigin
  is not set / empty. However, the spec is changed to sending requests
  with 'same-origin' credentials ('anonymous' crossorigin mode) by
  default" — code comment: "Module is always CORS request. If attribute
  is not given, it should be same-origin credential." MDN (current):
  "except module scripts which always use CORS so only
  `crossorigin="use-credentials"` has an effect"; "By default,
  cross-origin module requests are sent without credentials."
- The OLD rule (No CORS → `omit`) survives only in stale snapshots: the
  whatpr.org/html/3424 rendering (pre-#3656, ~2019) and the 2017 WPT
  commit 9f47f813 ("Modules should be loaded without the credentials when
  the crossOrigin attribute is not specified and the target is
  same-origin"). Both were superseded by PR #3656 + WPT #13176 (Oct 2018,
  per WebKit bug 189888 comment 2).
- ANSWER: absent → `same-origin`; `anonymous` (including empty/invalid
  values — missing value default is No CORS, invalid/empty value default
  is Anonymous, §2.5.4) → `same-origin`; `use-credentials` →
  `include`. There is NO way to get `omit` for a module script through
  the attribute. Gate check 13 pins anonymous ≢ include (ACAO `*` fails
  under `include`, passes under `same-origin`); the exact
  same-origin-vs-omit distinction is pinned by an engine test (§3.5),
  because cross-origin the two modes are unobservable apart (neither
  sends cookies cross-origin) — only same-origin cookie-sending
  separates them.

### §2.2 Dynamic `import()` — inherited mode; module map keyed by (URL, TYPE)

- (a) Inherited mode — HTML §8.1.6.7.3 HostLoadImportedModule, steps 4–6
  (live `webappapis.html`): *originalFetchOptions* is the default script
  fetch options; "if *referrer* is a Script or Cyclic Module Record, let
  *referencingScript* be *referrer*.[[HostDefined]] … and set
  *originalFetchOptions* to *referencingScript*'s fetch options";
  *fetchOptions* is "get descendant script fetch options given
  *originalFetchOptions*". Get descendant script fetch options (§8.1.4.2)
  returns a COPY of *originalOptions* changing ONLY integrity metadata
  (via import-map lookup) and fetch priority (`"auto"`) — **the
  credentials mode is inherited unchanged**. "Set up the module script
  request" (§8.1.4.2, confirmed via dejavu/whatpr mirrors — the live
  multipage crawler drops these two definition paragraphs) sets
  *request*'s credentials mode to *options*' credentials mode. Static
  imports follow the same rule (fetch a module script graph passes the
  module script's credentials mode to its descendants). The default
  script fetch options have credentials mode "`same-origin`" (§8.1.4.2).
- (b) Module-map key — HTML §8.1.4.2 / §8.1.6.7 note (live text):
  "A *module map* is a map keyed by tuples consisting of a URL record and
  a string" — the string is the module TYPE (e.g. "`javascript-or-wasm`").
  "Since module maps are keyed by (URL, module type)…" — **NOT by
  credentials mode.** The type is in the key so a wrong-type import does
  not block a correct-type import of the same specifier.
- CONSEQUENCE: Veyra's URL-only `parsed` cache is spec-correct for JS
  modules (type is always `javascript-or-wasm` in Veyra) — **no mode in
  the cache key is required**; the same URL under two modes is ONE entry,
  fetched once under the first fetch's options. No cache-key change.
- Veyra mapping of the (a) rule: the loader tracks each module's
  credentials mode in a per-loader map keyed by absolute URL (§3.2);
  `Referrer::Module(m)` inherits `modes[m.path()]` (default
  `same-origin` when unrecorded); `Referrer::Script(_)` /
  `Referrer::Realm(_)` use the default script fetch options
  (`same-origin`) with NO map lookup — this is exactly HostLoadImportedModule
  step 4 vs steps 5–6, and it kills the classic/inline collision outright
  (a classic script's dynamic `import()` can never inherit an inline
  module's mode).

### §2.3 Same-origin short-circuit — CONFIRMED

Fetch §4.4 (HTTP fetch) step 4 (live, L4508): "If request's response
tainting is `cors` and a CORS check for request and response returns
failure, then return a network error." Main fetch §4.1 step 12
(M140-verified live 2026-11-25 03:46 UTC): tainting stays "`basic`" iff
the current URL's origin is same-origin with the request's origin AND
tainting is already "`basic`"; otherwise it becomes "`cors`". So a
same-origin module load has tainting "`basic`" and §4.10 never runs — no
ACAO needed. Gate check 15 (control) pins this. (Fetch a single module
script step 8 always sets request mode "`cors`" — the mode is `cors`
even same-origin; it is the TAINTING, not the mode, that gates the
check.)

### §2.4 `Origin` header on cross-origin module fetches — TRACE RESULT

Fetch §4.6 step 3 + §4.6 step 12 ("Append a request `Origin` header for
httpRequest"): a `cors`-mode request carries `Origin`. Traced in code:
the module fetch (both paths) goes through `ResourceLoader::fetch` /
`fetch_many` → `HttpClient::fetch_raw` / `fetch_many` → `fetch_async`
with `credentials: None` — which sends NO `Origin` header anywhere and
attaches cookies UNCONDITIONALLY (`attach_cookies = true` when
`credentials` is `None`, `client.rs`). So today module fetches send
neither `Origin` nor mode-gated cookies. Tier 2 threads BOTH through the
M140 channel (§3.3): `FetchCredentials { mode, origin: doc_url }` reaches
`fetch_async`, which (a) applies the per-hop `cookies_allowed` rule and
(b) — NEW in M142 — inserts `Origin: <serialized request origin>` on
cross-origin hops (same rule as M138's `fetch_binding`, which sends
`Origin` cross-origin only; same-origin requests still get no `Origin`,
M138 §5.3 follow-up stays open). The gate's echo-origin allow cases
(checks 12, 14) prove the server sees `Origin`. The `Origin` insertion
lives in `fetch_async` (one place, all `fetch_async` callers) — the
`fetch()` binding already sends the same value via extra headers, and
`HeaderMap::insert` replaces it with the identical string, so there is
no double-send.

### §2.5 Redirects — PLAN CORRECTED (per-hop check, not final-only)

The plan §2.5 says "the CORS check applies to the FINAL response's
headers". **The live spec says otherwise, so the plan is wrong here and
the implementation follows the spec (M139/M140 precedent).** Fetch §4.4
step 4 runs the CORS check on the response from HTTP-network-or-cache
fetch BEFORE the redirect handling in step 6 — so EVERY hop's response
(including 3xx redirect responses) must pass the check; §4.5 step 22
re-runs main fetch per hop (recomputing tainting — "This has to invoke
main fetch to get request's response tainting correct"); §4.5 steps 9–10
additionally block redirects to credentialed URLs. The only carve-outs
are 304/407/service-worker responses (§4.4 step 4 note). Independent
confirmation: http.dev CORS guide, "CORS and redirects": "the browser
runs the CORS check against the redirect response itself before following
the `Location` target. A 302 hop lacking Access-Control-Allow-Origin fails
the fetch even when the final destination sends the header correctly, so
every hop in a redirect chain needs valid CORS headers."
- Veyra CAN implement this exactly: `LoadedResource.redirects` is
  `Vec<RedirectHop>` and each `RedirectHop` carries its hop's
  `headers` (`client.rs:99-108`) — so the check walks the hops in order
  plus the final response, with sticky taint (once any hop is
  cross-origin vs the document origin, every subsequent hop — including a
  redirect BACK to the document origin, M140 lesson — is checked).
  New helper `cors_check_module_fetch` (§3.4).
- NOT implemented: Fetch §4.5 steps 9–10 (redirect to a URL that
  includes credentials — `VeyraUrl` strips userinfo at parse time, so a
  credentialed redirect target cannot be expressed; same gap as the
  `fetch()` path) and the post-cross-origin-hop `Origin: null` rule
  (http.dev note — `fetch()` has the same gap; shared follow-up).

### §2.6 Preflight — none — CONFIRMED

Fetch §4.4 step 1 (live, L4478-4498): preflight runs only when the method
is not CORS-safelisted OR the use-CORS-preflight flag is set, or when a
CORS-unsafe request-header name has no cache match. Module fetches are
GETs with no custom headers — CORS-safelisted — so no preflight. No
preflight machinery built for modules.

### §2.7 Check order vs the MIME gate — CORS first — CONFIRMED (with a
###     Veyra-local ordering note)

Fetch §4.4 step 4 (CORS check) runs during HTTP fetch, before the
response body is consumed as a module script; the MIME check happens at
module-script creation ("fetch a single module script" /
processResponseConsumeBody). So CORS first, MIME second — a CORS failure
is a `TypeError` with the `cors_check` message verbatim; a MIME failure
keeps the existing `BadContentType` path (M137: cross-origin module with
EMPTY content-type = `BadContentType`). Veyra-local note: the shared
resource loader's MIME gate runs inside `fetch`/`fetch_many` BEFORE the
CORS seam sees the headers — so for a response that fails BOTH, Veyra
would report `BadContentType` unless the seam re-checks. The seam DOES
re-check: a loader error that carries its `http_response` (404 /
`BadContentType` / `TooLarge` all attach it) is CORS-checked on those
headers, and a CORS failure replaces the error on the JS/entry surface
(§3.4). The loader's own error log keeps the single original entry
(recorded inside `fetch`); the gate pins the CORS message when ACAO is
missing and the MIME type is fine.

### §2.8 Workers — INCLUDED through the shared seam, no worker-specific work

`BoaRuntime::new_worker` (`runtime.rs:2116`) takes the SAME
`SharedDocState` Rc as the main runtime — so a worker runtime's
`document_url()` IS the document URL (well-defined origin for the gate
decision), and its `VeyraModuleLoader` reads the SAME installed
`module_fetch_hook` from shared state. Worker module imports therefore
go through the SAME hook (same CORS check, same mode inheritance) with
no worker-specific code. The worker script's own credentials mode is
NOT recorded (Veyra does not plumb `WorkerOptions.credentials` — no such
plumbing exists in `engine-api` today), so worker imports use the
default `same-origin` mode — which IS the spec default for worker
scripts (`WorkerOptions` default credentials is "`same-origin`").
Worker inclusion is proven by an ENGINE TEST (§3.5), not a gate check:
the plan §4 enumerates exactly 15 gate checks with no worker check,
while §2.8 asks for "one gate check" — the two conflict, and the 15-check
gate + negctl enumeration (§4) is the binding shape, so the worker proof
lives in engine tests. Parent adjudicates whether a 16th gate check is
wanted.
- Worker import maps stay open (M136 §5.5).

### §2.9 The seam — CHOSEN: (B) hook carries the mode, one check site per path

- **Import path — seam (B).** `ModuleFetchHook` becomes
  `Rc<dyn Fn(&str, CredentialsMode) -> Result<String, String>>`. The
  loader decides the mode (per §2.2, from the referrer's recorded mode,
  default `same-origin`); the ENGINE-side closure enforces it — it
  already has `loaded.headers` + `doc_url`, runs the per-hop helper
  (§3.4) gated on cross-origin, and returns `Err` (CORS message) on
  failure. Ripple: 5 hook constructors (engine-api `module_hook`,
  `js_fuzz` canned hook, `runtime.rs` test hook, `executor.rs` ×2 test
  hooks, `test262_modules.rs` test hook) — all updated, tests ignore the
  mode argument. Seam (A) (hook carries headers) was rejected: it would
  put the check in the loader (which knows the mode but would need the
  document origin serialized + the per-hop walk) AND still need the mode
  threaded for the fetch itself (Origin + cookies) — (B) threads the mode
  once and the check sits next to the headers, where the response lives.
- **Entry path — mode on `ResourceRequest`, check in engine-api after
  batch 1.** `collect_resources` reads `crossorigin` off the `<script>`
  element (same site that reads `src`/`type`) into a new
  `ResourceRequest.module_credentials: Option<CredentialsMode>` field
  (`Some(mode)` = module fetch; `None` = everything else — classic
  scripts are never gated, no marker needed beyond the mode itself).
  The batch fetch threads it through `FetchRequest.credentials` to
  `fetch_async` (Origin + cookies, §3.3). The CORS check runs in
  engine-api's batch-1 loop, where the `LoadedResource` headers live,
  BEFORE the source reaches `script_sources` — a CORS failure withholds
  the source (module never evaluates) and records a `ResourceError`
  whose reason is the CORS message, following the existing
  failed-entry-module path (`collect_scripts_with_sources` skips the
  entry → `skipped_external`; no new event; `<script>` onload/onerror
  never fire, M99 open). A `ScriptEntry`-field + eval-time check was
  rejected: the executor has source + URL only (no headers), so it
  would need a parallel header map threaded through `script_sources`.
- **Constraints honored:** exactly ONE check site per path (hook closure
  for imports; batch-1 loop for entries — a module fetched once is
  checked once); classic scripts NEVER gated (no mode field, no check);
  the M140 credentials channel is reused (no second channel); no
  preflight; CORS-before-MIME per §2.7 (via the `http_response`
  re-check); the `parsed` cache stays URL-only per §2.2(b).

## §3. Implementation

### §3.1 Live-spec read first (before any engine code)

Done 2026-11-25 ~06:33–06:34 UTC — see §2 (all answers recorded with
section numbers; §2.5 corrected the plan per the live spec). The eval
doc §§0–2 were written before the first engine edit.

### §3.2 Mode threading

- `crates/veyra-core/src/credentials.rs`: `CredentialsMode` gains a
  `Hash` derive; new `credentials_mode_from_crossorigin(Option<&str>)
  -> CredentialsMode` — absent / `anonymous` / empty / invalid →
  `SameOrigin`; `use-credentials` (ASCII case-insensitive) → `Include`.
  Lives in veyra-core because `veyra-resource` needs it too
  (`collect_resources` reads the attribute). Re-exported from
  `veyra-core/src/lib.rs` and `veyra-js/src/lib.rs`.
- `crates/veyra-core/src/url.rs`: new `VeyraUrl::serialize_origin()`
  (single home for origin serialization; omits default ports) +
  test `serialize_origin_omits_default_ports`. `bindings.rs`' private
  `serialize_origin` fn REMOVED; its caller now uses
  `d.serialize_origin()`.
- `crates/veyra-js/src/loader.rs`: `ModuleFetchHook` becomes
  `Rc<dyn Fn(&str, CredentialsMode) -> Result<String, String>>`;
  `VeyraModuleLoader` gains `modes: RefCell<HashMap<String,
  CredentialsMode>>` (URL-only key — §2.2(b): the spec module map is
  (URL, type), type always `javascript-or-wasm`); `record_mode(url,
  mode)` (pub — called by the executor) and `mode_for_referrer
  (&Referrer)` (private: `Referrer::Module(m)` inherits
  `modes[m.path()]`, default `same-origin`; `Referrer::Script` /
  `Referrer::Realm` use the default with NO map lookup — Boa 0.22
  `Referrer` is `Module(Module)` / `Realm(Realm)` / `Script(Script)`).
  `load_imported_module` passes the mode to the hook and records it
  after a successful fetch (so a module's descendants inherit the mode
  it was fetched with — the same URL under two modes is ONE cache entry,
  fetched once under the first fetch's options, per §2.2(b)). Module
  docs updated (M137 "NO CORS" text replaced).
- `crates/veyra-js/src/executor.rs`: `ScriptEntry` gains
  `credentials_mode: Option<CredentialsMode>` (Some for Module entries
  from the element's `crossorigin`, None for Classic); both collectors
  (`collect_scripts`, `collect_scripts_with_sources`) set it;
  `run_scripts` records the mode in the loader BEFORE eval
  (`record_module_mode(url, mode)`, key = entry URL external / doc URL
  inline).
- `crates/veyra-js/src/runtime.rs`: new `BoaRuntime::
  record_module_mode(url, mode)` delegating to the loader, next to
  `set_import_map`.

### §3.3 Credentials channel + `Origin` (one place, all callers)

- `crates/veyra-net/src/client.rs`: `FetchCredentials` gains `Hash`;
  `FetchRequest` gains `credentials: Option<FetchCredentials>` (default
  None in `new()`; part of the dedup key — different modes fetch
  separately). `fetch_many` (HyperClient) passes
  `req.credentials.clone()` into `fetch_async` (was hardcoded `None`).
  `fetch_async` inserts `Origin: <serialized request origin>` inside
  the redirect loop next to the cookie attach, ONLY when `credentials`
  is Some AND the current hop is cross-origin vs the request origin AND
  no `Origin` is already in the extra headers (preserves the `fetch()`
  binding's identical value and interception overrides; same-origin hops
  get no `Origin` — M138 §5.3 stays open). Redirect hops re-send the
  same document origin (the post-cross-origin-hop `Origin: null` rule
  is a shared follow-up with `fetch()` — §5).
- `crates/veyra-resource/src/loader.rs`: `ResourceRequest` gains
  `module_credentials: Option<CredentialsMode>` (`Some` = module fetch,
  `None` = everything else). `collect_resources` sets it for module
  scripts from the element's `crossorigin`. `ResourceLoader::fetch`
  (single, hook path) routes module requests through
  `fetch_raw_with_method(ctx, url, "GET", &[], None,
  Some(FetchCredentials{mode, origin: referrer}))` (same use_cache/raw
  flags as `fetch_raw`). `fetch_many_with_hook` phase 1 forwards
  `fr.credentials = req.module_credentials.map(|mode|
  FetchCredentials{mode, origin: req.referrer})`. All 11 literal sites
  updated (collect_resources, collect_background_images, test helpers,
  scan.rs, resource_fuzz.rs, engine-api hook + create_worker). The
  worker-script fetch in `create_worker` carries `None` (a classic
  script fetch; cross-origin workers are rejected before fetch).

### §3.4 The check (one site per path)

- `crates/veyra-js/src/cors.rs`: new `cors_check_module_fetch(doc_url,
  mode, hops: &[RedirectHop], final_url, final_headers)` — walks the
  redirect hops in order + the final response with sticky taint (once
  any hop is cross-origin vs the document origin, every subsequent hop
  — including a redirect BACK — is checked; §2.5). Unparseable doc URL
  (`about:blank`) serializes to `""` so ACAO `*` still passes for
  non-include (§4.10 step 3) while an echo fails. Re-exported from
  `veyra-js/src/lib.rs` (`pub use cors::cors_check_module_fetch`).
- **Import path (hook closure, engine-api `module_hook`)**: on
  `Ok(loaded)` the closure runs the helper; on failure it pushes a
  network record with status/headers/body + `error_text` = the CORS
  message, does NOT push to `module_sink`, and returns `Err(cors_msg)`
  — the loader wraps the hook's `Err` in `TypeError`, so the message is
  verbatim on the JS surface. On `Err(err)` WITH an `http_response`
  (404 / `BadContentType` / `TooLarge`) the helper runs on that
  response (CORS-before-MIME, §2.7) and a CORS failure REPLACES the
  error on the JS surface; the loader's own error log keeps its single
  original entry (NOT re-recorded). — CLARIFICATION of §2.7: the
  `http_response` re-check is import-path-only. The entry path checks
  `Ok` responses only (below): a both-bad entry keeps the loader's
  original error, because the entry was already refused and there is no
  JS error surface to replace — the existing failed-entry-module path
  is the whole accounting there.
- **Entry path (batch-1 loop, engine-api)**: for Script results with
  `module_credentials: Some(mode)`, the loop runs the helper on
  `Ok(loaded)` BEFORE the source reaches `script_sources`. On failure
  it records the refusal via the loader's new `record_cors_failure(url,
  response, message)` (a `ResourceError` with the CORS message as its
  reason, WITH the refused response attached, exactly as a 404 /
  `BadContentType` error carries its response — `ResourceError::new`
  stays private to veyra-resource, so the engine records through this
  method), evicts any stale entry exactly as the `Err` arm does, and
  skips the insert — the module never evaluates, following the EXISTING
  failed-entry-module path (`collect_scripts_with_sources` skips the
  entry → `skipped_external`; no new event). The plan §3.4 wording
  "`modules_failed`" is NOT literally honored; the existing path wins
  per §2.9's explicit constraint. Note: the batch record step inside
  `fetch_many_logged` logs the HTTP load (responseReceived +
  loadingFinished) BEFORE the batch loop refuses the entry — the network
  log records the HTTP transaction truthfully (the response arrived);
  the refusal is recorded in `resource_errors`.
- Other hook constructors (new signature, mode ignored): `crates/
  veyra-cli/src/js_fuzz.rs` (canned hook), `crates/veyra-js/src/
  runtime.rs` (test hook), `crates/veyra-js/src/executor.rs` (three
  test-hook sites), `crates/veyra-js/tests/test262_modules.rs`
  (test hook).
  Init-script `ScriptEntry` (engine-api `run_scripts`) carries
  `credentials_mode: None` (classic).

### §3.5 Engine tests — 12 new, all passing by name

- `veyra-core`: `crossorigin_attribute_maps_to_mode` (absent/anonymous/
  empty/invalid → SameOrigin; `use-credentials` + `USE-CREDENTIALS` →
  Include), `serialize_origin_omits_default_ports`.
- `veyra-js` `cors.rs` (5): `module_fetch_check_final_only_and_
  same_origin`, `module_fetch_check_walks_every_hop_with_sticky_taint`,
  `module_fetch_check_opaque_document_origin`,
  `module_fetch_check_include_from_opaque_origin_never_passes_star`,
  `module_fetch_check_include_checks_every_hop`.
- `veyra-js` `executor.rs` (3): `module_import_inherits_entry_use_
  credentials_mode`, `module_import_inherits_entry_default_same_origin_
  mode`, `collect_scripts_records_entry_module_credentials_mode`.
- `veyra-js` `runtime.rs` (2): `module_dynamic_import_from_classic_
  uses_same_origin_mode`, `module_worker_import_uses_default_same_
  origin_mode` (worker runtime + recording hook: import succeeds with
  mode SameOrigin — §2.8 proof, engine-test level).
- Results: `cargo test -p veyra-core -p veyra-net -p veyra-resource
  -p veyra-js --lib` — core 17/17, net 48/48, resource 72/72, js
  234/234 (`tests-veyra-js-lib2.log`). Two test bugs found and fixed
  during this run (both in the tests, not the engine): the earlier
  session's sticky test moved `same_hop` three times (fixed with
  `.clone()` at the first two uses), and the mode-recording test used
  `collect_scripts` (inline-only) for `src` scripts (rewritten to
  `collect_scripts_with_sources`). No engine change was made to pass a
  test.
- **Two defects found by battery run 1, fixed before the final
  run (see §6):** (1) my code broke the no-JS stub build — the
  `cors_check_module_fetch` re-export in `veyra-js/src/lib.rs` was
  ungated while `mod cors` is `#[cfg(feature = "js")]`, and
  `record_module_mode` in `runtime.rs` used `self.module_loader`,
  which the stub `BoaRuntime` lacks. Fix: gate the re-export,
  add a `#[cfg(not(feature = "js"))]` no-op `record_module_mode`,
  and gate the three engine-api call sites with
  `#[cfg(feature = "js")]` (the batch-1 check was restructured
  from a `cors_refused` bool into a single gated `if` that
  records + evicts + `continue`s — cleaner under cfg, same
  behavior). Stub checks for both `veyra-js` and
  `veyra-engine-api` now exit 0. (2) One new test was
  accidentally deleted by my own edit — the cors.rs edit
  REPLACED `module_fetch_check_opaque_document_origin` instead
  of appending after it, so the tree briefly had 11 new tests
  while §3.5 and matrix row 98 already said 12. The test is
  re-added (about:blank + ACAO `*` passes for SameOrigin, echo
  fails) and the count is 12 again — verified by name in the
  final battery log (`module_fetch_check_opaque_document_origin
  ... ok`) and by the js 234/234 total.
- `TEST_CAPABILITY_MATRIX.md` row 98 updated ("loads without CORS" →
  "CORS-enforced", 15/15 gates cited); row 128's "module loader CORS
  unbuilt (Tier 2)" → "built (M142, Tier 2)" with the M142 gates cited.

## §4. Gates

Reworked IN PLACE (same two files, M137's 8 checks kept as ACAO
allow-cases, checks 9–15 appended): `crates/veyra-bidi/tests/client/
puppeteer-cross-origin-modules-bidi.mjs` and `crates/veyra-devtools/
tests/client/playwright-cross-origin-modules.mjs` (CDP/Playwright twin
— identical fixture and checks, only the driver differs).

Fixture: same two loopback servers (different ports = cross-origin).
The x-origin server now sends ACAO per path — `*` on the allow set
(`/xlib.js`, `/xmid.js`, `/xleaf.js`, `/url.js`, `/sub.js`,
`/entry.js`, `/entry13.js`), echo-Origin + ACAC on `/echo-acac.js` and
on the `use-credentials` entry modules (`/entry11.js`, `/entry12.js`,
`/entry14.js` — see the fixture correction below), echo-Origin without
ACAC on `/echo-noacac.js`, mismatched ACAO (`https://example.invalid`)
on `/mismatch.js`, no ACAO on `/noacao.js`, no ACAO on 404s. The main
server sends ACAO `*` on `/abs.js` (check 7's absolute import — same-
origin vs the document, so no check runs; the header is belt-and-
braces) and NO ACAO on `/same.js` (check 15). Checks:

- 1–8 (M137, now allow-cases): cross-origin import loads, transitive
  import loads, `import.meta.resolve` + import loads, 404 throws (NOT
  'not supported'), `import.meta.url`, import-map entry loads,
  import-map prefix entry loads, entry module + absolute import loads.
- 9 (deny): dynamic `import()` cross-origin no ACAO → `TypeError`,
  message contains `CORS check failed`.
- 10 (deny): ACAO mismatched → same `TypeError`.
- 11 (deny): entry `crossorigin="use-credentials"`, static import of
  the echo endpoint WITHOUT `ACAC: true` → the entry never runs
  (marker stays unset).
- 12 (allow): entry `crossorigin="use-credentials"`, echo WITH `ACAC:
  true` → loads.
- 13 (allow): entry `crossorigin="anonymous"` + `ACAO: *` → loads
  (pins anonymous→same-origin, NOT omit).
- 14 (inheritance): dynamic `import()` from an entry loaded with
  `use-credentials` inherits `include` — the echo+ACAC import succeeds,
  the echo-without-ACAC import fails with the CORS `TypeError`.
- 15 (control): same-origin module import with NO ACAO → loads.
  Passes on the old tree by design — recorded as CONTROL (M112
  precedent), not a discriminator.

### Negctl expectation (written BEFORE the fixed-tree run)

On the unmodified (M141) tree there is NO CORS at all, so:
PASS {1,2,3,4,5,6,7,8,12,13,15} (11 checks), FAIL {9,10,11,14}
(4 checks), both drivers.

### Negctl result — matches the expectation EXACTLY, both drivers

- First run (against the reworked gates, M141 binary still in
  `target/debug/veyra`): BiDi **11/15** (`negctl-bidi.log`), CDP
  **11/15** (`negctl-cdp.log`) — failing exactly {9,10,11,14} in both.
  Both logs read in full.
- Re-run after the fixture correction below, against the FINAL gate
  shape (M141 binary swapped back in from
  `m142-logs/negctl-bin/veyra-debug`, M142 binary preserved in
  `m142-logs/fixed-bin/` and restored after): BiDi **11/15**
  (`negctl-bidi-final.log`), CDP **11/15** (`negctl-cdp-final.log`) —
  failing exactly {9,10,11,14} in both. The gate discriminates exactly
  as designed; the fixture correction did not change any negctl verdict
  (on the old tree the response headers are ignored entirely).

### Fixed-tree result — 15/15 both drivers

- BiDi **15/15** exit 0 (`gate-bidi.log`), CDP **15/15** exit 0
  (`gate-cdp.log`). Re-run after the binary restore: BiDi 15/15 again
  (`gate-bidi-restore.log`).
- Check 14's deny branch observes the exact message:
  `CORS check failed: credentials mode is include but response has no
  Access-Control-Allow-Credentials: true`.

### Two gate bugs found by the fixed-tree run (fixture wrong, engine right)

1. **Entry fetch needs echo+ACAC too.** The first fixed-tree run
   scored 11/15 with `entries=null` — checks 11–14 never landed. The
   `use-credentials` entries (11, 12, 14) were served with ACAO `*`,
   and ACAO `*` NEVER satisfies `include` (Fetch §4.10 step 2) — so
   their OWN fetches were refused before their imports were attempted.
   The engine was right; the fixture was wrong. Fixed by serving
   `/entry11.js`, `/entry12.js`, `/entry14.js` with echo-Origin +
   ACAC (new `X_ECHO_ACAC` set in both scripts); entry13
   (`anonymous`) stays on ACAO `*`. After the fix: 14/15.
2. **Undefined serializes to `null`.** Check 11 then failed with
   `entries={"e11":null,...}` — an unset `window.__e11` round-trips
   through the evaluate call as `null`, not `undefined`. Fixed the
   assertion to `entries.e11 == null` (covers both) in both scripts.
   After the fix: 15/15. The negctl verdict for check 11 is unaffected
   (on the old tree `e11` is the string `'e11-echo-ok'`).

### Gate corrections found during regression verification (engine right, gates wrong)

The first full regressions run scored 169/173 — the 4 failures were
all pre-existing gates whose fixtures/expectations predate CORS
enforcement, not engine bugs. Each was diagnosed to ground truth
with a minimal repro (`m142-logs/repro-err-import.mjs`, kept in the
log dir) before any gate was touched:

1. **`playwright-followup-m139.mjs` + `puppeteer-followup-m139-bidi.mjs`,
   checks 4 + 7 (both drivers, 10/12).**
   - Check 4: the import-mapped `app/lib/util.js` is CROSS-ORIGIN
     and the x-origin server sent NO ACAO — under Tier 2 the import
     is correctly refused. Fix: serve ACAO `*` on `/lib/util.js`
     (both scripts); the [control] now resolves for the right reason.
   - Check 7: the dynamic import of the same-origin `err.mjs`
     reported (0, 0) instead of (0, 6) — the import never ran. The
     repro proved why: the evaluate ran on the WRONG document. The
     CDP twin picks `list.find(type === 'page')` — the browser's
     initial about:blank tab (id 1), not the /parse page (id 2) —
     and the BiDi twin evaluates in a fresh tab it never navigates
     (about:blank). An opaque-origin document's no-ACAO module
     import is CORRECTLY refused, so both reported (0, 0); in
     M139–M141 the same wrong-target evaluates passed silently
     (modules loaded without CORS). Fix: CDP twin selects the
     /parse target by URL; BiDi twin navigates its fresh tab to
     /parse first. After the fixes: **12/12 both drivers** — and
     12/12 on the M141 binary too, so the corrections preserve the
     gates' meaning (they still pin the M139 features).
2. **`jscompat-cdp.mjs` + `jscompat-bidi.mjs`, check (B)
   cross-origin modules (CDP 77/78 before the fix).** The check
   dynamically imports `cross-origin-lib.mjs` from the x-origin
   server, which sends ACAO only for `/data.json` — the no-ACAO
   module is correctly refused under Tier 2. Fix: ACAO `*` for
   `/cross-origin-lib.mjs` ONLY (the (F) checks use the same
   server as their deny side via `data-deny.json`, untouched).
   After the fix: **78/0/0 both drivers**.
3. The other two first-run failures were flakes, confirmed by
   isolation: `puppeteer-second-nav-bidi.mjs` passes alone
   (exit 0), and `playwright-wikipedia.mjs` fails identically on
   the M141 binary (10 s goto timeout — the known flake; curl
   from the VM reaches Wikipedia in 1.3 s, so it is engine-side
   slowness on the heavy page in debug mode, not the network).

## §5. Deviations and follow-ups

- **Tier 3 stays open**: XHR same-origin-only + opaque / `no-cors`
  (`Response.type` opaque arm). `document.cookie` unbuilt.
- **Same-origin `Origin` sending (M138 §5.3)**: M142 closes only the
  MODULE half (cross-origin hops get `Origin` when a credentials
  channel is present). The `fetch()`/XHR half stays open.
- **Post-cross-origin-hop `Origin: null`** (Fetch §4.5 / http.dev
  note): not implemented — redirect hops re-send the same document
  origin. Shared gap with `fetch()`; open follow-up.
- **Fetch §4.5 steps 9–10** (redirect to a credentialed URL): not
  implemented — `VeyraUrl` strips userinfo at parse time, so a
  credentialed redirect target cannot be expressed. Same gap as the
  `fetch()` path.
- **M68 auth retry** does not carry the module credentials mode
  (known gap, vanishingly rare: a cross-origin module behind basic
  auth).
- **Worker import maps** stay open (M136 §5.5). Import-map `"scopes"`
  stays open. `<script>` onload/onerror (M99) stays open.
- **Inline-module mode-map key collision** (documented micro-deviation):
  two inline modules with different `crossorigin` in one document share
  the doc-URL mode-map key; the last recording wins. External entries
  are unaffected (distinct URLs). Duplicate external entry with
  different `crossorigin`: the first load's mode governs already-fetched
  imports (the spec's single module-map entry agrees).
- **Entry both-bad ordering**: a loader error that carries its response
  is CORS-checked only on the IMPORT path (§3.4). An entry that fails
  BOTH CORS and MIME keeps the loader's original error
  (`BadContentType` / 404) in the resource log — the entry was already
  refused, so there is nothing to re-check on the entry surface.
- **§2.8 vs §4 tension** (carried from the plan): §2.8 asks for "one
  gate check" proving worker inclusion, but §4 enumerates exactly 15
  gate checks with no worker check. The worker proof lives in engine
  tests (§3.5); the parent adjudicates whether a 16th gate check is
  wanted.
- **Check 13's exactness limit**: check 13 pins anonymous ≢ include,
  NOT anonymous = same-origin exactly — cross-origin, same-origin and
  omit are unobservable apart (neither sends cookies cross-origin); the
  exact distinction is pinned by an engine test
  (`crossorigin_attribute_maps_to_mode` + `collect_scripts_records_
  entry_module_credentials_mode`).
- **CLOSED by M142** (do not re-list as open): the M137 deviation
  "cross-origin modules load without CORS"; M138 §5.4 (credentials
  channel — now used by modules too).

## §6. Tallies

All numbers below are measured on the FINAL tree (stub fix + the
re-added opaque test + the §4 gate corrections + the debug binary
rebuilt clean after the `eprintln` probe was removed). Battery run 1
(11-test tree, stub broken) is superseded and is recorded only as
the run that found the two defects in §3.5.

| Suite | M141 baseline | M142 final | Notes |
|---|---|---|---|
| `cargo check --workspace` | exit 0 | exit 0 | 3 pre-existing warnings only (bindings.rs:921,:942, observer.rs:215) |
| Debug build | exit 0 | exit 0 | `build-debug-final.log` (after the debug probe was removed) |
| Release build | exit 0 | exit 0 | `build-release-final.log`, final tree |
| Engine lib tests | core 17, net 48, resource 72, js 222 | core 17/17, net 48/48, resource 72/72, js **234/234** | +12 new M142 tests, all passing by name (§3.5) |
| M142 gates (reworked in place) | — | BiDi **15/15**, CDP **15/15** | negctl 11/15 both, failing exactly {9,10,11,14} (twice, incl. final gate shape) |
| Battery default | 1675 passed, 0 failed | **1687 passed, 0 failed** | 1675 + 12 ✓ |
| Battery realtext | 1694 passed, 1 failed (known `measurer_counters_add_up` flake) | **1707 passed, 0 failed** | 1694 + 12 + 1 flake-passing = 1707 ✓ |
| Battery nodefault | 1675 passed, 0 failed | **1687 passed, 0 failed** | 1675 + 12 ✓ |
| Battery stub | 65 passed, 0 failed, exit 0 | **66 passed, 0 failed, exit 0** | 65 + 1 (mode-recording test runs without js) — the run-1 break is fixed |
| Battery true-nodefault | 73 passed, 47 failed, exit 101 | **73 passed, 47 failed, exit 101** | failure set IDENTICAL to M141 (47/47 same names, diffed by script) |
| Battery fuzz | 2000/2000, 0 panics | **2000/2000, 0 panics** | slowest 24,792 µs (#0) |
| Battery M11 | style 1/1, geometry 1/1 | **style 1/1, geometry 1/1** | hashes unchanged (guardrail pins hold) |
| Regressions | 173/173 effective (172/173 as-run, Wikipedia flake) | **172/173 as-run, 173/173 effective** | only `playwright-wikipedia.mjs` (known 10 s goto flake; fails identically on the M141 binary) |
| Raw | 16/16 | **16/16** | |
| Gate 3 | 23/23 | **23/23** | |
| Modern probes | 11/11 both | **11/11 both** | `probe-cdp.log`, `probe-bidi.log`, exit 0 |
| Old probe | 3/3 | **2/3** | example + hackernews pass; Wikipedia same 10 s goto timeout as regressions (environmental, fails on M141 binary too) |
| jscompat | 78/0/0 both | **78/0/0 both** | after the §4 ACAO fixture correction (was 77/78 CDP before it) |
| followup-m139 (regression) | 12/12 both | **12/12 both** | after the §4 gate corrections; 12/12 on the M141 binary too |

Battery run 2 (final tree): driver `run-battery.sh` 08:15:13–09:04:00 UTC,
driver exit 0. Regressions run 2 (after the §4 corrections): 172/173
as-run, only Wikipedia.

## §7. Parent verification

### §7.1 Live-spec verification (parent, own reads, 2026-11-25 ~17:20 WIB)

Crawled fresh (2026-11-25 10:16 UTC), same pages the builder used — the parent did NOT
take the builder's citations on trust:

- **§2.5 per-hop check — CONFIRMED.** Fetch §4.4 step 4 (L4508): "If request's
  response tainting is `cors` and a CORS check for request and response returns failure,
  then return a network error" — this runs inside HTTP fetch (main fetch), on the response
  from HTTP-network-or-cache fetch. §4.4 step 6 (L4529–4556): a redirect response runs
  HTTP-redirect fetch. §4.5 step 22 (L4642): "Return the result of running main fetch
  given fetchParams and recursive" — "This has to invoke main fetch to get request's
  response tainting correct." So the §4.4 step 4 check runs on EVERY hop's response,
  including the redirect response itself. The plan's "final-only" was wrong; the
  builder's per-hop implementation follows the spec. Fetch §4.5 steps 9–10 (L4586–4591,
  credentialed redirect targets blocked) also confirmed as live text — the builder
  correctly records them as NOT implemented (`VeyraUrl` strips userinfo), the same gap
  as the `fetch()` path. Fetch §4.6 step 3 (L4697–4707, `includeCredentials` rule) is
  consistent with M140.
- **§2.2(b) module-map key — CONFIRMED.** HTML §8.1.4.2 (L4172–4173): "A module map is
  a map keyed by tuples consisting of a URL record and a string"; L4184–4188: "Since
  module maps are keyed by (URL, module type)…" — the string is the module TYPE, never
  the credentials mode. Veyra's URL-only `parsed` cache is spec-correct for JS modules.
- **§2.2(a) inherited mode — CONFIRMED in structure.** HTML §8.1.6.7.3
  HostLoadImportedModule steps 4–6 (L4380–4392): `originalFetchOptions` is the default
  script fetch options, then set to the referencing script's fetch options when the
  referrer is a Script or Cyclic Module Record; step 10 (L4466) passes them through
  "get descendant script fetch options". The descendant-options definition itself was
  not visible in the live multipage crawl (the same limitation the builder recorded
  honestly) — the inheritance chain is established by steps 4–6 + 10, and gate check 14
  pins the observable behavior end to end.

### §7.2 Code verification (parent, own reads — no tally depends on these)

- `cors_check_module_fetch` (`cors.rs:252`): walks the redirect hops in order plus the
  final response, sticky taint (once any hop is cross-origin vs the document origin,
  every subsequent hop is checked), `cors_check` on each tainted hop's headers. Matches
  §4.4/§4.5 as verified in §7.1.
- **Import path — one check site** (`engine-api/src/lib.rs`, `module_hook` ~1682,
  ~1747): `Ok(loaded)` arm runs the helper and on failure pushes a network record with
  `error_text` = the CORS message, does NOT push to `module_sink`, returns
  `Err(cors_msg)` (the loader wraps the hook's `Err` in `TypeError`, so the message is
  verbatim on the JS surface). `Err(err)` arm with `http_response` re-checks on that
  response and a CORS failure replaces the error (CORS-before-MIME, §2.7).
- **Entry path — one check site** (batch-1 loop, `lib.rs` ~6642): `if let (Some(mode),
  Ok(loaded))` — module entries only, `Ok` only — runs the helper BEFORE the source
  reaches `script_sources`; on failure `record_cors_failure` (a `ResourceError` with
  the CORS message + the refused response attached, `veyra-resource/src/loader.rs:395`),
  evicts the stale entry exactly as the `Err` arm does, `continue`s. Classic scripts
  (`module_credentials: None`) are never checked.
- **Mode threading** (all read): `mode_for_referrer` (`loader.rs:232`) — `Referrer::
  Module(m)` inherits `modes[m.path()]`, default `SameOrigin`; `Script`/`Realm` use
  the default with NO map lookup (exactly HostLoadImportedModule steps 4 vs 5–6, and
  it kills the classic/inline collision outright). `load_imported_module` passes the
  mode to the hook, wraps the hook's `Err` in `TypeError`, and `record_mode(&abs, mode)`
  after a successful parse. `ScriptEntry.credentials_mode` is set in both collectors
  (`executor.rs:173`, `:280`) and `run_scripts` records it before eval (`:447–449`).
  `collect_resources` reads `crossorigin` off the `<script>` element into
  `ResourceRequest.module_credentials` (referrer = the document base URL, so the
  batch-1 check's `&req.referrer` IS the document URL). `ResourceLoader::fetch`
  routes `Some(mode)` through `fetch_raw_with_method` with `FetchCredentials { mode,
  origin: referrer }`. `client.rs:1068` inserts `Origin` only on a cross-origin hop,
  only when no `Origin` is already in the extra headers (no double-send with the
  `fetch()` binding's identical value).
- `credentials_mode_from_crossorigin` (`veyra-core/src/credentials.rs:42`): ONLY
  `use-credentials` (ASCII case-insensitive) → `Include`; absent / `anonymous` /
  empty / invalid → `SameOrigin`. `VeyraUrl::serialize_origin` (`url.rs:86`) is the
  single home for origin serialization (omits default ports); the old private
  `serialize_origin` in `bindings.rs` is REMOVED (grep: zero matches).
- **Worker test** (`runtime.rs:6584`, `module_worker_import_uses_default_same_origin_
  mode`): a REAL worker runtime via `BoaRuntime::new_worker(&shared)` with the shared
  `SharedDocState`, a recording hook, a real `eval_module` importing `./lib.js` —
  asserts the hook was called with mode `SameOrigin` and the import's value reads back.
  This proves the worker's loader goes through the shared seam with the default mode.
- **Gate scripts** (read in full): BiDi gate has the 15 checks exactly as §4
  describes, fixture endpoints as described (`X_ECHO_ACAC` set, deny set, `/abs.js`
  ACAO `*`, `/same.js` no ACAO); the CDP twin has the IDENTICAL 15 check names.
  Followup-m139 corrections read as described: `/lib/util.js` serves ACAO `*` with a
  comment stating the reason (the [control] import was correctly refused under Tier 2
  without it) — the check itself is unchanged, still pinning "import-map entry loads";
  CDP raw section selects the `/parse` target by URL; BiDi raw section navigates its
  fresh tab to `/parse` first. jscompat: ACAO `*` for `/data.json` OR
  `/cross-origin-lib.mjs` ONLY, in both scripts; the (F) deny side (`data-deny.json`)
  untouched.
- **Builder's logs read** (not yet re-run): negctl-final both 11/15, failing exactly
  {9,10,11,14} with the expected failure details (noacao/mismatch `ok: true` on the
  old tree; e11 loaded; e14.deny loaded); fixed gates 15/15 both; regressions driver2
  172/173, only `playwright-wikipedia.mjs`; TND failure set diffed by the parent —
  IDENTICAL to M141 (47/47 same names); matrix rows 98 + 128 updated as §3.5 says;
  the 12 new tests found passing by name in the builder's logs (10 in
  `tests-veyra-js-lib2.log` at js 234/234, 2 core tests in `battery-default.log`,
  and `collect_scripts_records_entry_module_credentials_mode` in `tests-stub.log` —
  which is the stub 65→66 (+1)).

### §7.3 §2.8 vs §4 tension — adjudicated

ACCEPTED as an engine-test proof, with the 16th gate check recorded as an open
follow-up (not a blocker). Reasons: the plan's §2.8 and §4 genuinely conflict (§2.8
asks for "one gate check", §4 enumerates exactly 15 checks with no worker check), and
the builder resolved the conflict toward the binding gate shape; the engine test
proves the mechanism with a real worker runtime, a real loader, and a real import —
not a stub — and the server-path identity of the hook (the only thing a gate check
would add) is already established by M120 (workers share the hook through
`SharedDocState`) and M141 (worker realms over BiDi). The follow-up: a 16th gate
check (worker cross-origin module import, deny over BiDi) — to be added when the gate
is next touched, with its negctl re-enumerated.

### §7.4 Own tallies (parent, `~/workspace/m142-logs-v/`)

- Builds debug + release exit 0; warnings = exactly the 3 pre-existing
  (`bindings.rs:921`, `:942`, `observer.rs:215`).
- Battery: default **1687/0**, realtext **1707/0**, nodefault **1687/0**, stub
  **66/0**, true-nodefault **73/47** (exit 101, expected), fuzz **2000/2000**
  (slowest 33,169 µs #0), M11 style ✓ + geometry ✓, cross-check **5220/47**.
  All 12 new tests pass BY NAME in the parent's own logs (the executor test
  is `module_import_inherits_entry_default_same_origin_mode` — the parent's
  first check string dropped `entry_` and found it on re-grep). TND failure
  set diffed by the parent: IDENTICAL to M141 (47/47 same names).
- Cross-origin-modules gates: **15/15 both** (parent's own runs, fixed tree).
- Own negctl with the preserved M141 binary
  (`~/workspace/m142-logs/negctl-bin/veyra-debug` swapped into
  `target/debug/veyra`, M142 binary preserved at
  `~/workspace/m142-logs-v/fixed-bin/veyra-debug` and restored
  byte-identical after — `cmp` clean, twice): **11/15 both**, failing exactly
  {9,10,11,14}, with the expected failure details (noacao/mismatch load
  `ok: true`, e11 loads, e14.deny loads). The negctl binary's behavior is
  itself the proof it is the old tree.
- Corrected followup-m139 gate: **12/12 both on the fixed tree AND 12/12 both
  on the M141 binary** — the three corrections preserve the gate's meaning.
  Check 7 still reports (0,6) on both trees.
- jscompat: **78/0/0 both**.
- Regressions: **173/173 effective** (172/1 as-run — only
  `playwright-wikipedia.mjs`, the known DEBUG 10 s goto flake: `page.goto:
  Timeout 10000ms exceeded.`). Proof (same procedure as M82–M141): the gate
  copied into the client dir with `10_000` → `30_000` (diff-verified: only
  the four substitutions), run on the RELEASE binary via `VEYRA_BIN` —
  exit 0, goto 9,175 ms, bodyChars 146,797, title "Internet - Wikipedia";
  the proof copy was deleted after. The builder's own regressions run was
  also 172/173 with the same single failure.
- Raw: **16/16**. Gate 3: **23/23**.
- Probes (counted from the parent's own regressions logs, not re-run
  separately): modern probe **11/11 both** (11 × `firstFailure: null` per
  driver, no non-null). Old probe **3/3 effective** (2/3 as-run — wikipedia
  failed with the same DEBUG 10 s goto timeout; the release proof above
  covers it).
- Delta vs M141: **+12/+12/+12/+1** (default/realtext/nodefault/stub) — the 12
  new engine tests; TND unchanged at 73/47.

### §7.5 Verdict

**PASS.** The M137 deviation is closed: cross-origin modules are now
CORS-enforced on both drivers, with the credentials channel threaded through
the module loader, the per-hop check verified against live spec text, and
the gates proving both the allow and the deny sides on the fixed tree and
the old tree. The three gate corrections were engine-right and preserve
meaning (proven on both binaries). The two battery-run-1 defects were
honestly recorded and the final tree is clean. Follow-ups: CORS Tier 3, the
16th worker gate check, and the §5 deviations as listed.

## §8. Logs

All logs under `~/workspace/m142-logs/` (drivers copied from
`~/workspace/m141-logs-v/`, `L=` updated in all four, diff vs M141
is only the `L=` line):

- `run-battery.sh`, `run-regressions.sh`, `run-raw.sh`,
  `run-gate3.sh` — the four suite drivers.
- Battery run 2 (final tree): `battery-default.log` (1687/0),
  `battery-realtext.log` (1707/0), `battery-nodefault.log`
  (1687/0), `battery-stub.log` (66/0), `battery-true-nodefault.log`
  (73/47), `fuzz.log` (2000/2000), `battery-m11-style.log`,
  `battery-m11-geometry.log`, `battery-progress.txt`,
  `battery-driver2.log`. Battery run 1 (superseded, 11-test tree,
  stub broken): its per-phase logs were overwritten by run 2
  (same filenames) and its driver log `battery-driver.log` is
  0 bytes — the run-1 tallies (1686/1706/1686, stub exit 101)
  survive only in this eval (§6) and the builder's report-back.
- Stub verification: `check-stub.log` (`veyra-js`
  `--no-default-features` exit 0), `check-engstub.log`
  (`veyra-engine-api` `--no-default-features` exit 0),
  `tests-stub.log` (66/0), `tests-veyra-js-lib.log` (run 1,
  233/233), `tests-veyra-js-lib2.log` (final, 234/234).
- Builds: `build-debug-final.log`, `build-release-final.log`
  (both exit 0, final tree).
- Gates: `gate-bidi.log`, `gate-cdp.log` (15/15),
  `gate-bidi-restore.log` (15/15 after binary restore),
  `negctl-bidi.log`, `negctl-cdp.log`,
  `negctl-bidi-final.log`, `negctl-cdp-final.log` (all 11/15,
  failing exactly {9,10,11,14}).
- Binaries: `negctl-bin/` (M141 debug + release, preserved),
  `fixed-bin/veyra-debug` (final M142 debug binary).
- Regression diagnosis: `repro-err-import.mjs` (minimal repro
  proving the about:blank-tab root cause for followup check 7),
  `repro-followup-m139-m142.log` (10/12), `repro-followup-m139-m141.log`
  (12/12), `repro-followup-m139-fixed.log` + `repro-followup-m139-bidi-fixed.log`
  (12/12 after corrections), `repro-followup-m139-m141-fixed.log` +
  `repro-followup-m139-bidi-m141-fixed.log` (12/12 on M141 — gate
  meaning preserved), `repro-second-nav.log` (exit 0),
  `repro-wikipedia.log`, `repro-wikipedia2.log`,
  `repro-wikipedia-m141.log` (all the same 10 s goto timeout).
- Regressions: `regressions-driver.log` (run 1: 169/173),
  `regressions-driver2.log` (run 2: 172/173, only Wikipedia),
  `reg-*.log` (per-script, 173 files).
- Raw: `raw-driver.log` (16/16). Gate 3: `gate3-driver.log`
  (23/23).
- Probes/jscompat: `probe-cdp.log` (11/11), `probe-bidi.log`
  (11/11), `probe-old.log` + `probe-old2.log` (2/3, Wikipedia),
  `jscompat-cdp.log` + `jscompat-bidi.log` (78/0/0).
