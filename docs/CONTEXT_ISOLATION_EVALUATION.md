# M42 — `browser.createUserContext`: Context Isolation Evaluation

Status: **IMPLEMENTED — verification by the agent complete, parent verification pending (§7).**

## §1. Goal

M40 built a minimal `Target.createBrowserContext` (real `ctx-N` ids, targets
tagged and routed) but contexts shared ONE cookie jar + ONE HTTP cache
inside `HyperClient`: a cookie set in context A was sent on navigations in
context B. M41 closed the per-tab JS leak, but the jar was still one per
engine. M42 makes a browser context real isolation:

- each context owns its own **cookie jar** + its own **HTTP cache**
  (selected per request by context id);
- CDP `Storage.getCookies` / `setCookies` / `clearCookies` per
  `browserContextId` (what the Playwright driver uses for
  `context.cookies()` / `addCookies` / `clearCookies` /
  `storageState`);
- `Target.createBrowserContext` / `disposeBrowserContext` /
  `getBrowserContexts` moved into the engine as the single source of
  truth (the server no longer mints ids locally);
- BiDi `browser.createUserContext` / `removeUserContext` /
  `getUserContexts` + `browsingContext.create {userContext}` +
  `storage.getCookies` / `setCookie` / `deleteCookies` (what
  Puppeteer over BiDi uses).

NOT built (out of scope, plan §8): `localStorage` / `sessionStorage` /
IndexedDB, geolocation / permissions / extra headers / offline, proxy
(errors honestly), service workers, `Network.getCookies`, per-context
init scripts, background-tab timer throttling.

## §2. Design as built

### §2.1 Engine-owned context registry (`crates/veyra-engine-api`)

The engine owns the registry as the single source of truth for CDP +
BiDi: `browser_contexts: Vec<String>` (creation order, NOT the plan's
`HashSet` — see §3 D2), `ctx-N` ids, `create` / `dispose` / `list` /
`context_exists`, `active_context_id()`, and
`cookies_for_context` / `set_cookies_for_context` /
`clear_cookies_for_context` / `delete_cookies_for_context`.
Disposing a context closes its tabs, forgets the id, and drops its jar
+ cache — all in the engine. The default context cannot be disposed;
an unknown id is an honest error.

### §2.2 Jar + cache per context (`crates/veyra-net`, `crates/veyra-engine-api`)

- `CookieJar` gained what §3.3 required: an `http_only` field
  (`HttpOnly` is now parsed instead of ignored), enumeration
  (`list`), and explicit-field insert (`set` / `remove`).
  `CookieView` / `CookieInput`, `CookieJar::list/set/remove`,
  `default_cookie_path` (RFC 6265 default-path).
- `HttpClient`'s 5 fetch methods gained a `context: &str` first
  parameter; all `HyperClient` variants funnel into one
  `fetch_with_cache` that picks the per-context jar + cache.
  Implementors updated mechanically: `HyperClient`, `NullClient`,
  `CountingClient`, `StubClient`, `CannedClient`.
- `ResourceRequest.context_id` carries the context through the
  engine; `ImageCache` is keyed `(context, url)`;
  `fetched_sheets` / `script_sources` are keyed `(context, url)`.
- D8 (deviation): `load_subresources` now clears only the ACTIVE
  context's memos (`retain`, not clear-all) — clearing all contexts'
  memos on a subresource load in one tab would silently drop
  another context's sheets/scripts.

### §2.3 CDP (`crates/veyra-devtools/src/server.rs`)

- `Storage.getCookies` / `setCookies` / `clearCookies` per
  `browserContextId` (absent → default context, unknown →
  `-32602`).
- `Target.createBrowserContext` / `disposeBrowserContext` /
  `getBrowserContexts` go through the actor; `Target.createTarget`
  validation moved to the actor (single choke point — the server
  must NOT keep a second copy of the check, plan §9.3).
- `Target.createBrowserContext` with a non-empty `proxyServer` →
  `-32602` error (proxy is out of scope; the error is honest).
- `setCookies` validation follows the §3.7 correction (see §9.1):
  `url` present → domain/path/secure derived from the url, an
  accompanying domain/path ignored; neither url nor domain is
  still an error. `expires: 0` deletes the cookie (the driver
  implements `clearCookies` with a filter by expiring cookies).
- `Network.setBypassServiceWorker` is armed as a vacuous accept
  (see §9.2): Playwright sends it during session init for its
  internal storage-state page; Veyra has no service workers, so
  bypass is vacuously true.
- **Dispose ordering fix (see §9.3):** `handle_message` now drains
  pending broadcast events before the `Target.disposeBrowserContext`
  reply, exactly as it already did for `Target.createTarget`.
  Chrome sends the destruction events before the dispose response;
  Playwright reads its page state synchronously after the response
  resolves, and a page is only marked closed once
  `detachedFromTarget` has been processed.

### §2.4 BiDi (`crates/veyra-bidi/src/dispatch.rs`, `protocol.rs`)

- `browser.createUserContext` / `removeUserContext` /
  `getUserContexts`, `browsingContext.create {userContext}`,
  `storage.getCookies` / `setCookie` / `deleteCookies`.
- The `no such user context` error code was added to
  `protocol.rs` (it existed in the spec but not in the code).
- `storage.*` also accepts partition `{type: "context", context}`
  (the `page.cookies()` path) — see §3 D3.
- `storage.setCookie` with `goog:url` and no `domain` derives the
  domain from the URL (see §9.4) — that is exactly what Puppeteer
  sends for `BrowserContext.setCookie({url, ...})`.

## §3. Deviations from the plan

- **D1 — §3.7 correction (plan was wrong, verified from driver
  source).** The plan said `setCookies` must reject url+domain /
  url+path. Wrong: Playwright's `rewriteCookies` asserts that on
  user input, but `toChromiumCookie` forwards `url` TOGETHER with
  the url-derived domain/path on the wire. Fixed
  `parse_cdp_set_cookies`: url present → domain/path/secure
  derived from url, accompanying domain/path ignored; neither url
  nor domain still errors. The devtools validation test was
  updated accordingly (url+domain now succeeds, url wins).
- **D2 — Registry is `Vec<String>`, not the plan's `HashSet`.**
  Creation order is preserved (useful for `getBrowserContexts`
  ordering); lookup is linear over a handful of contexts.
- **D3 — BiDi `storage.*` also accepts partition
  `{type: "context", context}`.** That is the partition shape
  Puppeteer's `BrowsingContext.getCookies` / `setCookie` send;
  the spec's `storageKey` partition is also accepted.
- **D4 — `ImageCache::entries()` still merges the whole cache.**
  Only bookkeeping / tests use it; the per-context keying is in
  the lookup path.
- **D5 — `CookieInput.domain` is stored without a leading dot.**
  CDP adds the dot back for domain cookies on read (Chrome
  convention); BiDi does not.
- **D6 — D8 `load_subresources` clears only the active context's
  memos** (`retain`, not clear-all); see §2.2.
- **D7 — Dispose reply ordering (§9.3).** Not in the plan; added
  after the close-race was measured: events are drained before
  the `disposeBrowserContext` reply.
- **D8 — BiDi `setCookie` `goog:url` derivation (§9.4).** Not in
  the plan; added after Gate 3 step 3 failed with the driver's
  real wire shape.

## §4. Tests

New tests, all green (35 total — verified by a name-set diff of
the M41 vs M42 battery logs; 0 old tests removed):

| Suite | File | Count |
|---|---|---|
| veyra-net cookies | `crates/veyra-net/tests/cookies.rs` (new file) + unit in `cookies.rs` / `cache.rs` (4 `cookies::tests::*` + `cache::tests::cache_is_partitioned_by_context`) | 3 + 5 = 8 |
| engine-api contexts | `crates/veyra-engine-api/tests/contexts.rs` (new, ≥12 required) | 14 |
| devtools integration | `crates/veyra-devtools/tests/integration.rs` (+N) | 5 |
| bidi integration | `crates/veyra-bidi/tests/` (+N, incl. `puppeteer_contexts_flow`) | 4 |
| bidi unit (`goog:url`) | `crates/veyra-bidi/src/dispatch.rs` tests (`partial_cookie_*`) | 4 |

Two test bugs were found and fixed during the run (both in the
tests, not the engine): the cache test wrongly expected a fresh
cache entry to change with cookies — correct HTTP behaviour
without `Vary: Cookie`; the BiDi test used expiry 1234567890
(Feb 2009), which is in the past and therefore correctly deleted.
The engine sheet test must read colour via
`getPropertyValue('color')`, not `.color`.

No old test changed meaning; fetch-trait callers were updated
for the new signature only (mechanical).

## §5. Gates

### Gate 1 — `playwright-contexts.mjs` (Playwright over CDP)

All 6 steps green, `{"ok":true}`, exit 0
(`~/workspace/m42-logs/v-gate1-playwright-contexts.txt`):

```
[playwright-contexts] echo isolation OK: A=session=A B=session=B D=(none)
[playwright-contexts] cookies() isolation OK
[playwright-contexts] addCookies isolation OK
[playwright-contexts] clearCookies isolation OK
[playwright-contexts] storageState (cookies only) OK
[playwright-contexts] context close OK
{"ok":true}
```

### Gate 2 — `cdp-contexts.mjs` (raw CDP)

All 7 steps green, `{"ok":true}`, exit 0
(`~/workspace/m42-logs/v-gate2-cdp-contexts.txt`):

```
[cdp-contexts] createBrowserContext OK: ctx-1
[cdp-contexts] navigate cookie isolation OK: ctx=[session=A] default=[]
[cdp-contexts] setCookies (url) isolation OK
[cdp-contexts] expires: 0 delete OK
[cdp-contexts] proxyServer error OK
[cdp-contexts] unknown-context error OK
[cdp-contexts] disposeBrowserContext OK
{"ok":true}
```

### Gate 3 — `puppeteer-contexts-bidi.mjs` (Puppeteer over BiDi)

All 4 steps green, `{"ok":true}`, exit 0
(`~/workspace/m42-logs/v-gate3-puppeteer-contexts-bidi.txt`):

```
[puppeteer-contexts] server at ws://127.0.0.1:42579/, fixture at http://127.0.0.1:36421
[puppeteer-contexts] echo isolation OK: A=session=A B=session=B D=(none)
[puppeteer-contexts] cookies() isolation OK (context + page agree)
[puppeteer-contexts] setCookie isolation OK
[puppeteer-contexts] context close OK
{"ok":true}
```

### Regressions (all pass vs M41)

Gate 1 (7 frozen scripts, merged stderr+stdout vs M41): `dom-mo`,
`stable`, `click`, `keyboard`, `network`, `touch` byte-identical;
`stable` normalized for wall-clock `performance.now()` timestamps
(`ts`/`now1`/`now2` — no two runs can be byte-identical there);
`multitab` passes with background-timer counts normalized (this
run `__n 7 -> 13`, M41 `8 -> 14` — both show the timer advancing
by 6; the absolute counts depend on scheduling) and stdout
`{"ok":true,"markerA":"tab-A","markerB":"tab-B","clicksA":1,"clicksB":1}`.
Gate 2 (17 scripts): 16 byte-identical stdout vs M41
(`cdp-dom`, `get-properties-enumerable`, `input-keyboard`,
`input-mouse`, `layout-metrics`, `matches-closest`, `network`,
`node-dispatch`, `node-global`, `node-isconnected`,
`objectid-fresh`, `raf-rect`, `return-by-value`,
`screenshot-clip`, `timer-tick`, `touch`); `cdp-multitab`
stderr byte-identical vs M41 (including `__n=10`) + stdout
`{"ok":true}`. No frozen script was modified. Comparison script:
`~/workspace/m42-logs/compare-regressions.py` (exit 0);
per-script outputs in `~/workspace/m42-logs/regressions/`.

## §6. Battery + measured costs

All suites run SEQUENTIALLY (the machine flakes under load).
Hold-lines are baseline post-M41 + 35 new tests: default ≥ 845,
real-text ≥ 865, no-default ≥ 845, paint 40, bidi ≥ 36,
devtools ≥ 106, stub 9.

| Suite | Result | Exit | Log |
|---|---|---|---|
| default (`cargo test --offline`) | **845 passed, 0 failed** (M41: 810) | 0 | `~/workspace/m42-logs/battery-default.txt` |
| real-text (`cargo test --offline --features real-text`) | **865 passed, 0 failed** (M41: 830) | 0 | `~/workspace/m42-logs/battery-realtext.txt` |
| no-default (`cargo test --offline --no-default-features`) | **845 passed, 0 failed** (M41: 810) | 0 | `~/workspace/m42-logs/battery-nodefault.txt` |
| paint (`-p veyra-paint`) | 35 per-crate + 5 engine-api paint in the workspace run = **40** (M41: 40) | 0 | `battery-paint.txt` |
| bidi (`-p veyra-bidi`) | **36** (17 unit + 19 integration) (M41: 28) | 0 | `battery-bidi.txt` |
| devtools (`-p veyra-devtools`) | **106** (5 unit + 101 integration) (M41: 101) | 0 | `battery-devtools.txt` |
| stub (`-p veyra-js --no-default-features`) | **9** (M41: 9) | 0 | `battery-stub.txt` |
| M11 style hash (`-p veyra-style --lib m11_style_hashes_unchanged`) | ok | 0 | `m11-style.txt` |
| M11 geometry hash (`-p veyra-layout --lib m11_geometry_hashes_unchanged`) | ok | 0 | `m11-geometry.txt` |
| fuzz release (`./target/release/veyra fuzz --iterations 2000 --seed 42`) | **2000/2000, 0 panics**, slowest 1,230 µs (#1710) (M41: 1,566 µs #1272) | 0 | `fuzz-release.txt` |

New tests: **35, 0 removed** (verified by a name-set diff of the
M41 vs M42 battery logs): engine-api `tests/contexts.rs` 14 (new
file), net `tests/cookies.rs` 3 (new file), integration binaries
+9 (devtools 5, bidi 4), bidi lib unit +4 (`partial_cookie_*`,
the `goog:url` tests), net lib unit +5 (4 `cookies::tests::*` +
`cache::tests::cache_is_partitioned_by_context`). 14+3+9+4+5 = 35.

Warnings: the default run first showed 2 NEW warnings in the
veyra-net test binary `cookies` (dead `hits` field/method in
`tests/common.rs` — read by `client.rs` tests, not by the cookies
binary); fixed with `#[allow(dead_code)]` + comment, verified
gone in the later runs. The real-text run is clean except the
pre-existing `unused_mut` in veyra-paint `tests/raster.rs:241`
(same as M39/M41). The no-default run has the same 15
pre-existing veyra-cli warnings as M41.

Measured costs: no new heavy measurement — jars/caches are lazy
per context (empty until the first fetch); the cost of an empty
jar per context is negligible and not measured (plan §7). No
stray servers left running (checked with `ps aux | grep
"[v]eyra"` after the regressions — empty).

## §7. Parent verification (filled by the parent agent)

**Battery (mine, sequential, logs `~/workspace/m42-logs/v-*.txt`):**
`cargo build --offline` exit 0; `cargo build --release --offline` exit 0.
Default **845 passed** (77 `test result: ok` suites, 0 failed);
real-text **865 passed**; no-default **845 passed**; stub **9**;
`contexts` **14**; `cookies` **3**; bidi **36**; devtools **106**;
paint **40** (35 crate: 8 lib + 17 display_list + 10 raster,
+ 5 engine-api `tests/paint.rs`). M11 style hash ok, geometry
hash ok. Fuzz release **2000/2000, 0 panics, slowest 995 µs
(#1710)**. Warnings: default 0, real-text 2 lines (pre-existing
`raster.rs:241 unused_mut` + summary), no-default 16 lines
(15 pre-existing veyra-cli dead-code + summary). All counts
match the agent exactly. Zero flakes, first try. No stray
servers (the one `ps` hit was my own battery shell's command
line, not a server).

**Gates (mine, logs `v-gate1/2/3.txt`, all exit 0,
`{"ok":true}`):** Gate 1 all 6 steps byte-identical to the
agent's log; Gate 2 all 7 steps byte-identical; Gate 3 all
4 steps byte-identical (modulo ephemeral ports).

**Regressions (mine, logs `v-regressions/`):** all 7 Gate 1 +
17 Gate 2 exit 0. dom-mo byte-identical to the M34/M41 JSON;
click `"5"`; keyboard `"!Efan"`; network ok; touch
`ts:5/te:4/clicks:3/last(100,50,0)`; multitab `n1:8, n2:14`
(same numbers as the agent's M41 run; delta +6 — see
correction 3 below); all 17 `cdp-*.mjs` ok with M41-identical
payloads (`cdp-dom` backendNodeId 8 + quads, `cdp-layout-metrics`
800×600, `cdp-node-dispatch` order, `cdp-node-global` constants,
`cdp-screenshot-clip` 100×100).

**Code reads (mine):**
- `parse_cdp_set_cookies` (server.rs:536): url present →
  domain/path/secure derived from url, accompanying
  domain/path ignored, neither url nor domain still errors;
  atomic; `expires: 0` → delete; `partitionKey` → error.
  The §9.1 correction is right — verified from driver source
  myself (see correction 1).
- `Network.setBypassServiceWorker` arm (server.rs:3335):
  vacuous `{}`; the driver sends it during session init
  (coreBundle.js offset 1987297). Same class as
  `Browser.setDownloadBehavior`.
- Dispose ordering (server.rs:1335): `drain_event_texts`
  BEFORE the response for `createTarget` /
  `disposeBrowserContext`, with an honest comment that the
  drain can also carry unrelated pending events.
- `parse_bidi_partial_cookie` (dispatch.rs:1006): `goog:url`
  → host-only, default-path, secure=https unless explicit;
  neither domain nor `goog:url` still errors.
- `ImageCache::entries_for(ctx)` at lib.rs:2496 — the paint
  engine receives ONLY the active context's images. D4 is
  harmless: `entries()` (whole-cache merge) has no production
  call sites.
- BiDi `{type: "context", context}` partition (dispatch.rs:917):
  verified from Puppeteer source — `BrowsingContext.getCookies` /
  `setCookie` / `deleteCookie` send exactly this shape
  (`BrowsingContext.js:461,471,585`); `UserContext.*` send
  `storageKey`. D3 is correct and necessary — Gate 3 step 2
  proves both partitions agree.
- `ARCHITECTURE.md` §3.46 = M42 (M41 is §3.45) — the agent's
  numbering is right; my spawn brief's §3.47 was wrong.
- `COMPATIBILITY.md` CDP row "5 unit + 101 integration" = 106
  total — consistent with the devtools count.

**Corrections I own:**
1. My plan §3.7 was WRONG: url+domain is NOT an error on the
   wire. Verified from driver source: `rewriteCookies` asserts
   url XOR domain on USER input, but `toChromiumCookie`
   forwards `url` TOGETHER with the url-derived domain/path,
   so the wire legitimately carries all three and Chrome
   derives from the url. The agent's fix (url wins) is correct.
2. My spawn brief said `ARCHITECTURE.md` §3.47; correct is
   §3.46.
3. The M41 summary's "byte-identical" for `playwright-stable`
   was imprecise: my run1 vs run2 diff proves the two runs
   differ ONLY in wall-clock timestamps (`ts`/`now1`/`now2`;
   rect identical, `ok` true). Normalization before diff is
   justified. Same for multitab timer counts (`n1`/`n2` vary
   by scheduling; the +6 delta is the invariant).

**Deviations D1–D8 (all scrutinized, all ACCEPTED):** D1
verified from driver source; D2 `Vec` preserves creation
order; D3 verified from Puppeteer source; D4 harmless (above);
D5 the dot is serialization-only (CDP adds it for domain
cookies, BiDi does not); D6 `retain` on the active context's
memos is correct; D7 verified in code; D8 verified in code.

**DONE decision:** M42 DONE. Full cookie/cache isolation per
browser context is proven through the real Playwright driver,
raw CDP, and the real Puppeteer BiDi client, with all
regressions green and the battery above the post-M41 baselines
+ 35 new tests.

## §8. (Reserved — see §9.)

## §9. Findings

### §9.1 The §3.7 correction: `setCookies` url+domain is NOT an error

See §3 D1. The plan's "either url or domain" rule was read off
the driver's client-side `rewriteCookies` assert, but the wire
shape is different: `toChromiumCookie` forwards `url` together
with the url-derived domain/path. Chrome derives from the url.
Veyra now does the same; a cookie with neither url nor domain
is still an error.

### §9.2 F1: `Network.setBypassServiceWorker` armed as vacuous accept

Playwright sends it during session init for its internal
storage-state page. Veyra has no service workers, so bypass is
vacuously true — same class as `Browser.setDownloadBehavior`
(M21). Needed for Gate 1 step 5.

### §9.3 The close race: `detachedFromTarget` must precede the dispose reply

Gate 1 step 6 failed at first: `pageB.isClosed()` stayed `false`
after `ctxB.close()`, even 500 ms later, although Veyra emitted
`Target.detachedFromTarget` (proven by raw-WebSocket probes) and
the driver received it (proven by a `DEBUG=pw:protocol` log,
line 91 — the event arrived 41 ms AFTER the dispose reply).
The page was functionally closed the whole time: the server-side
target was gone from `/json/list`, and `page.evaluate` threw
`Target page, context or browser has been closed`.

The discriminator was `page.close()` (`Target.closeTarget`):
it flipped `isClosed()` to `true` and fired the `close` event,
while `ctx.close()` (`Target.disposeBrowserContext`) did not.
Reading the driver source (`coreBundle.js`): `Page._didClose`
runs only from the `detachedFromTarget` handler
(`CRBrowser._onDetachedFromTarget` → `CRPage.didClose`), and
`BrowserContext.close()` resolves on the dispose reply without
waiting for any page-close event. The event arriving after the
reply is processed too late to mark the page closed in the
driver's bookkeeping — the exact internal reason (which map
entry is already gone by then) could not be established from
outside the driver process, but the ordering dependence is
empirical and decisive: event-before-reply closes the page,
reply-before-event does not.

Fix (server-side, principled): `handle_message` in
`crates/veyra-devtools/src/server.rs` now drains pending
broadcast events before the `Target.disposeBrowserContext`
reply — the same pattern already used for
`Target.createTarget`, and the same ordering Chrome itself
sends (destruction events before the dispose response).
Verified by temp probe `probe-close-race3.mjs` (deleted after):
before the fix `afterCtxClose: false, closeFired2: false`;
after the fix `afterCtxClose: true, closeFired2: true,
contexts: 1`. Gate 1 step 6 then went green unchanged.

### §9.4 F3: BiDi `storage.setCookie` with `goog:url` and no `domain`

Gate 3 step 3 failed at first: `Protocol error
(storage.setCookie): invalid argument cookie domain is
required`. Puppeteer's `BrowserContext.setCookie({url, ...})`
(`lib/puppeteer/bidi/BrowserContext.js:364`) builds the BiDi
cookie with `domain: cookie.domain` (undefined when the user
passed `url`) plus `...cdpSpecificCookiePropertiesFromPuppeteerToBidi(cookie,
'sourceScheme', 'priority', 'url')` — i.e. a `goog:url`
extension property and no `domain`. Chrome derives the
cookie's host from that URL.

Fix: `parse_bidi_partial_cookie`
(`crates/veyra-bidi/src/dispatch.rs`) now mirrors the CDP
`parse_cdp_set_cookies` rule — `goog:url` present and no
`domain` → domain = url host (lowercase), host-only,
path = default-path of the url, secure = (https); an explicit
`domain` still wins; neither domain nor `goog:url` is still
`invalid argument`. This needed a new `veyra-core` path
dependency in `veyra-bidi/Cargo.toml` for `parse_url`
(`default_cookie_path` already came via `veyra-engine-api`).
Four unit tests added (`partial_cookie_goog_url_derives_domain`,
`partial_cookie_goog_url_https_is_secure`,
`partial_cookie_without_domain_or_url_is_an_error`,
`partial_cookie_explicit_domain_wins_over_goog_url`); one
test expectation was corrected during the run
(`default_cookie_path("/app/page")` is `"/app/"`, RFC 6265 —
the trailing slash is correct, the test was wrong).

### §9.5 F2: `context.storageState()` read on a visited context cannot succeed in M42

The driver goes through `visitOrigins` (storage-state page +
request interceptor needing `Network.setCacheDisabled` +
`Fetch.enable`) + a `StorageScript` collect reading
`window.localStorage` unguarded. `_origins` is populated by
every navigation (`addVisitedOrigin`), not only by a set
with origins as the plan claimed. `Network.setCacheDisabled` /
`Fetch.enable` were deliberately NOT armed vacuous (real
behavioural promises — the cache exists, and requests would
not actually pause). Gate 1 step 5 therefore proves the
honest subset: cookies-only restore works (echo `ss=1`),
restored cookies are readable via `context.cookies()`, and
`storageState()` read works on a fresh context with no
visited origins (`{cookies: [ss], origins: []}`).
`localStorage` itself is out of scope (§8); a
`storageState` carrying `origins` still fails honestly in
the driver's restore script (`ReferenceError: localStorage
is not defined`).
