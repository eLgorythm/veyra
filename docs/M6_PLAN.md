# Veyra Milestone 6 — Implementation Plan (Networking / Page Loader)

Status: in progress (2026-11-07). Verified baseline before M6:
`cargo test` **207/207 green** (M1–M5), `cargo build` zero warnings.
**Do not rewrite M1–M5. Do not implement browser UI (shells), image
decoding, or JS.** Networking only: the page loader that makes
`http(s)` navigation real.

Scope note (read `docs/ROADMAP.md` Phase 3 before assuming): ROADMAP
Phase 3 is the *browser application* — Android shell (needs SDK/NDK)
and Linux shell (needs GTK4) — neither of which exists in this
sandbox. M6 is the **networking half of Phase 3/4** per
`docs/ENGINE_DECISIONS.md` §5 (`hyper` + `rustls`): the page loader
(`veyra-net`) + `Engine::navigate` for `http(s)`. Shells stay blocked
and are NOT in this milestone; say so in the final report and docs,
do not pretend otherwise.

Read first: `docs/ENGINE_DECISIONS.md` §5, `docs/SECURITY.md`,
`crates/veyra-core/src/browser.rs` (`navigate()`, `NavigationError`,
`resolve_input`, `load_html_in_active`), `crates/veyra-core/src/url.rs`
(URL parser — check whether it can resolve a relative URL against a
base; if not, that is a small `veyra-core` extension for M6),
`crates/veyra-engine-api/src/lib.rs` (`Engine::navigate`,
`load_html`, the dirty-flag chain), `docs/COMPOSITOR_EVALUATION.md`
§6 (spike pattern to imitate: fetch first, record verbatim).

## Audit findings (verified 2026-11-07, do not re-assume)

- `Browser::navigate` is **synchronous** and returns
  `Result<String, NavigationError>`; `http`/`https` today return
  `NavigationError::NetworkNotImplemented(url)` — never faked.
- `tokio 1.54.1` IS in the cargo registry cache (transitive); `hyper`,
  `hyper-rustls`, `rustls`, `webpki-roots` are NOT cached — the spike
  must fetch them.
- Whether this sandbox can reach the general internet (beyond
  crates.io) is UNKNOWN — the spike must test `https://example.com`
  and record the outcome. All deterministic tests must use a local
  test server, never the live internet.
- Lesson from M5: `composite-fuzz` 2,000 iterations in **debug** took
  ~32 minutes. Fuzz in M6 runs in **release** mode (or ≤500 iterations
  in debug) — see the fuzz section; do not repeat the M5 wait.

## Spike (do this FIRST, record verbatim in `NETWORKING_EVALUATION.md`)

1. `cargo fetch` for `hyper` (1.x), `hyper-rustls`, `rustls`,
   `webpki-roots`, `tokio` (rt + macros + time, minimal features) in a
   scratch manifest. Record exact resolved versions on rustc 1.99.1.
2. Outbound HTTPS from this sandbox: fetch `https://example.com` with
   the spike client. Record: reachable? status? TLS verified by
   default (no flags to disable it)?
3. Sync-engine integration: compare (a) one `tokio` current-thread
   runtime owned by the client, `block_on` per fetch, vs (b) a fresh
   runtime per fetch. Measure the trivial overhead of (b) (runtime
   build time) and pick (a) unless it is unworkable — record the
   measurement and the choice.
4. Local test server: a `hyper` server on `127.0.0.1:0` (ephemeral
   port) serving fixed responses must work in this sandbox — it is
   the backbone of every deterministic test below.

If the spike fails (no crates fetch, or no outbound net AND the local
server fails), STOP and report: do not hand-roll HTTP or TLS, do not
vendor a client by copying code, do not claim networking works.

## Architecture (no circular dependencies)

```
veyra-net (depends: veyra-core for VeyraUrl only; hyper, hyper-rustls, rustls, webpki-roots, tokio)
  feature `network` (default ON) — the whole client; without it the crate only exposes the error types
veyra-engine-api (depends on veyra-net; re-exports; feature `network` default ON, forwarded)
veyra-cli (adds: `veyra fetch`, `veyra navigate`, `veyra net-fuzz`, networking benches)
```

The engine stays synchronous: `Engine` owns a `Box<dyn HttpClient>`
built once; each fetch is `block_on` inside the client (see spike).
No async leaks into `Engine`, `Browser`, or the CLI.

## veyra-net — public API contract (exact names; note deviations in docs)

```rust
// client.rs
#[derive(Debug, Clone)]
pub struct NetConfig {
    pub connect_timeout: Duration,   // default 10 s
    pub total_timeout: Duration,     // default 30 s
    pub max_redirects: usize,        // default 5
    pub max_body_bytes: usize,       // default 10 MiB
    pub user_agent: String,          // default "Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)"
    pub cache_max_entries: usize,    // default 100
    pub cache_max_bytes: usize,      // default 20 MiB
}
impl Default for NetConfig { ... }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetError {
    InvalidUrl(String),
    UnsupportedScheme(String),
    Dns(String), Connect(String), Tls(String), Timeout, TooManyRedirects,
    RedirectDowngrade { from: String, to: String }, // https -> http refused
    BodyTooLarge { limit: usize },
    HttpStatus(u16),                 // non-2xx when the caller asked for success-only
    Io(String),
}
impl fmt::Display + std::error::Error for NetError;

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>, // raw order preserved; lookup is case-insensitive
    pub body: Vec<u8>,
    pub final_url: String,
    pub from_cache: bool,
}
impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str>; // case-insensitive
    pub fn content_type(&self) -> Option<&str>;
    pub fn text(&self) -> Result<String, std::string::FromUtf8Error>; // lossy variant: text_lossy()
}

pub trait HttpClient: Send {
    fn fetch(&mut self, url: &str) -> Result<HttpResponse, NetError>; // GET, redirects + cache + cookies applied
    fn fetch_no_cache(&mut self, url: &str) -> Result<HttpResponse, NetError>;
    fn config(&self) -> &NetConfig;
    fn cache_stats(&self) -> (usize, usize); // (entries, bytes)
    fn cookie_count(&self) -> usize;
}

/// Real client: hyper + rustls (webpki-roots). TLS verification is
/// ALWAYS on. There is no flag, config field, or code path that
/// disables it — grep the crate for `danger_` in review; it must
/// return zero matches.
pub struct HyperClient { ... }
impl HyperClient {
    pub fn new(config: NetConfig) -> Result<Self, NetError>;
    pub fn with_transport(...) -> Self; // test seam: see below
}
impl HttpClient for HyperClient { ... }

/// No-network client (used when the `network` feature is off, and in
/// tests that must prove offline behaviour). Every fetch fails with
/// `NetError::Io("networking disabled")`.
pub struct NullClient;
```

Redirect policy (pure function, unit-testable — put it in `redirect.rs`):
```rust
pub fn resolve_redirect(current: &VeyraUrl, location: &str, redirects_so_far: usize, max: usize) -> Result<VeyraUrl, NetError>;
// - Relative Location resolved against the current URL (needs VeyraUrl::resolve — add to veyra-core if missing; small, tested).
// - Only http/https targets; anything else -> UnsupportedScheme.
// - https -> http downgrade -> RedirectDowngrade (fail closed, documented).
// - redirects_so_far >= max -> TooManyRedirects.
// - 301/302/303/307/308 followed; 303 always becomes GET (we only ever GET, so this is trivially satisfied — document it).
```

Cookies (`cookies.rs`, in-memory jar, no persistence in M6):
```rust
pub struct CookieJar { ... }
impl CookieJar {
    pub fn new() -> Self;
    pub fn store(&mut self, set_cookie: &str, request_url: &VeyraUrl); // parses name=value + Domain/Path/Expires/Max-Age/Secure/HttpOnly; ignores malformed attributes, never panics
    pub fn header_for(&self, url: &VeyraUrl) -> Option<String>; // domain-suffix + path-prefix + Secure-only-on-https matching; expired cookies dropped
    pub fn count(&self) -> usize;
    pub fn clear(&mut self);
}
```
SameSite is stored but NOT enforced in M6 (no JS/fetch contexts yet) — document it as a gap, do not claim enforcement.

Cache (`cache.rs`, in-memory, GET only):
```rust
pub struct MemoryCache { ... }
impl MemoryCache {
    pub fn new(max_entries: usize, max_bytes: usize) -> Self;
    pub fn get(&mut self, url: &str) -> Option<CachedResponse>; // fresh only (max-age / Expires not passed); stale entries return None (caller revalidates)
    pub fn put(&mut self, url: String, resp: CachedResponse);   // honours no-store (never stored); evicts oldest-first when over either cap
    pub fn revalidate_headers(&self, url: &str) -> Vec<(String, String)>; // If-None-Match (ETag) / If-Modified-Since
}
pub struct CachedResponse { pub status: u16, pub headers: Vec<(String, String)>, pub body: Vec<u8>, pub stored_at: Instant, pub max_age: Option<Duration>, pub etag: Option<String>, pub last_modified: Option<String> }
```
Rules: `Cache-Control: no-store` → never stored; `no-cache` → stored but always revalidated; `max-age=N` / `Expires` → freshness; 304 on revalidation → serve stored body with updated headers and `from_cache = true`; only 200 responses are cached (document).

## veyra-engine-api additions

Re-export `veyra_net::{HttpClient, HyperClient, NullClient, NetConfig, NetError, HttpResponse}` (client types only when the `network` feature is on).
`Engine` additions:
```rust
pub fn http_client(&mut self) -> &mut dyn HttpClient; // for shells/tests
pub fn navigate_network(&mut self, input: &str) -> Result<String, NavigationError>; // http(s) path of navigate (see below)
```
`Engine::navigate(input)` behaviour after M6 (keep the existing
signature and all existing branches):
- `about:blank` / `veyra:home` / `data:` — unchanged (no network).
- `http` / `https` — with the `network` feature: fetch via the owned
  client (blocking). On 2xx with `Content-Type: text/html` (or
  `application/xhtml+xml`, or a missing content-type on a `.html`/
  extensionless path — document the exact rule chosen): load the body
  as UTF-8 lossy into the active tab via the existing `load_html`
  path, record the history entry with the FINAL url, mark
  style/layout/paint/compositor dirty through the existing chain,
  return the page title. On non-2xx → `NavigationError::HttpStatus(status)`
  (new variant — add it; keep `NetworkNotImplemented` for the
  no-`network` build). On a non-HTML content type →
  `NavigationError::UnsupportedContentType(String)` (new variant).
  On any `NetError` → `NavigationError::Network(NetError)` (new
  variant wrapping the net error; its Display must not leak the raw
  URL's userinfo/password — the URL parser must already strip or
  refuse credentials in URLs; check and document).
- `http` / `https` — WITHOUT the `network` feature: unchanged,
  `NavigationError::NetworkNotImplemented(url)` (test this build).
- Search queries (input without a scheme that `resolve_input` turns
  into a search URL) keep working through the same http(s) path.

Subresource loading (`<link rel=stylesheet>`, `<img>`, `<script
src>`) is NOT in M6: `ExternalStylesheet` is still recorded, never
fetched; images stay placeholders. The resource loader is a later
milestone — document it, do not half-build it here.

## Tests (all must pass; do not weaken M1–M5 tests)

Local test server (in `veyra-net/tests/` + engine-api tests): a small
`hyper` server bound to `127.0.0.1:0`, routes driven by the test
(`/ok` 200 HTML, `/css` text/css, `/redirect/<n>` chains,
`/redirect-loop`, `/slow` (2 s delay), `/big` (11 MiB),
`/etag` (ETag + 304), `/set-cookie` (several Set-Cookie variants),
`/echo-cookie` (returns the Cookie header it received),
`/not-found` 404, `/plain` text/plain). The server runs on its own
tokio runtime inside the test; the client under test is the sync
`HyperClient`.

- `veyra-net` unit tests: redirect policy (relative resolution,
  downgrade refusal, loop cap, non-http scheme), cookie jar (domain
  suffix, path prefix, Secure-on-http dropped, expiry, malformed
  Set-Cookie ignored), cache (freshness math, no-store, no-cache
  revalidation, eviction caps, 304 flow via a fake transport),
  config defaults.
- `veyra-net` integration tests (local server): fetch 200 HTML +
  content-type; 404 → `HttpStatus(404)`; redirect chain 3 → final
  URL + body; loop → TooManyRedirects; timeout (server delay 2 s,
  client total 100 ms) → Timeout; body cap (11 MiB vs 10 MiB cap) →
  BodyTooLarge; cookies set then echoed back; cache hit (server hit
  count 1 for two fetches, second `from_cache`); ETag revalidation
  (304 → cached body, `from_cache`); no-store never cached.
- TLS tests: a local TLS server with a self-signed cert (generate the
  cert in the test with `rcgen` as a dev-dependency, or ship a
  pre-generated test cert under `tests/certs/` — pick one, document
  it): fetch MUST fail with a TLS error (this proves verification is
  on — the most important test in the milestone). Live-gated test
  (`VEYRA_LIVE_NET=1`): fetch `https://example.com` → 200 and body
  contains "Example Domain"; when the env var is unset the test
  passes trivially (skipped) and the skip is printed, never counted
  as a fetch.
- `veyra-engine-api` tests (`tests/network.rs`): navigate to the
  local server's `/ok` → title correct, history has the final URL,
  styles/layout/paint/compositor all dirty-then-clean through a
  `composite_now()` call; navigate to `/plain` → UnsupportedContentType;
  navigate to `/not-found` → HttpStatus(404); search input → goes
  through the search URL (DuckDuckGo default — this hits the live
  internet, so gate it behind `VEYRA_LIVE_NET=1` too, or point the
  test config at the local server as the search engine — prefer the
  latter, it is deterministic).
- No-network build: `cargo test --no-default-features -p veyra-engine-api`
  (and `-p veyra-net`): navigate http(s) → NetworkNotImplemented;
  `veyra fetch` prints a clear "networking disabled" error, exit 1.
- Fuzz: `veyra net-fuzz [--iterations N] [--seed S]` — (a) random
  URL strings into the redirect-policy + URL-resolution code, (b)
  random bytes served as a raw HTTP response over a local TCP socket
  (malformed status lines/headers/chunked bodies) into `HyperClient`
  — **in release mode for the 2,000-iteration target** (M5 lesson:
  debug fuzz is ~30 min; release is the number that counts).
  Target: 2,000 iterations, 0 panics. Re-run `composite-fuzz` 100
  and `paint-fuzz` 100 (debug, short) as regression.
- Benchmarks: extend `veyra bench` with a networking section against
  the local server (median of 7, release): cold fetch (no cache),
  cached fetch, 3-redirect fetch, 1 MiB body fetch. Report real
  numbers only; note that local-server numbers are a floor, not
  internet performance.

## CLI

- `veyra fetch <url> [--output <file>] [--dump-headers] [--no-cache]`
  — prints status, final URL, content-type, body bytes, from-cache;
  `--output` writes the raw body (binary-safe); on error prints the
  `NetError` and exits 1. Never prints the body to stdout by default
  (binary safety).
- `veyra navigate <url>` — loads the page through the Engine and
  prints final URL, HTTP status, title, and body bytes (no PNG in
  M6 — rendering a fetched page is `veyra paint`/`veyra composite`
  on a saved file; do not add a PNG flag here).
- `veyra net-fuzz [--iterations N] [--seed S]`.

## Docs to update (in the same work)

- New `docs/NETWORKING_EVALUATION.md`: spike outcome (versions,
  outbound-net result verbatim, runtime choice + measurement),
  coverage table, test/fuzz/bench numbers, known gaps (subresources,
  SameSite, persistent cookies/cache, HTTP/3, no shell).
- `docs/ARCHITECTURE.md`: networking layer, sync/async boundary,
  invalidation on navigation.
- `docs/ROADMAP.md`: networking (Phase 3/4) checked with M6 date +
  numbers; shells still open with the sandbox blocker stated.
- `docs/COMPATIBILITY.md`: Networking → Partial with limits.
- `docs/ENGINE_DECISIONS.md`: append §15 (hyper version, runtime
  model, downgrade refusal, cache/cookie scope, spike outcome).
- `docs/BENCHMARKS.md`: networking bench numbers (real only).
- `README.md`: M6 status line.

## Verification before reporting

`cargo build` (zero warnings), `cargo test` (all green, old 207 + new),
`cargo test --no-default-features -p veyra-engine-api -p veyra-net`,
`cargo test --features real-text -p veyra-paint` (still green),
`veyra net-fuzz --iterations 2000` (**release**), `veyra bench`
(release, networking section), `veyra fetch https://example.com`
(live, only if the sandbox allows it — otherwise record the block),
`veyra navigate http://127.0.0.1:<local>/ok` smoke via the CLI
against the test server. Report ONLY measured numbers. If something
is not implemented, say so in the docs and the final message — never
claim it.
