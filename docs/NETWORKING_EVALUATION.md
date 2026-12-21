# Networking Evaluation (Milestone 6, 2026-11-07)

How `http(s)` page loading was added to Veyra Core: the spike, the
client, the policy modules, the engine integration, the CLI, and
everything the milestone deliberately does NOT do.

## 1. Spike (verbatim outcome)

Scratch crate `~/net-spike`, 2026-11-07, rustc 1.99.1. Resolved
versions: **hyper 1.12.0, hyper-util 0.1.21, hyper-rustls 0.27.10,
rustls 0.23.46, webpki-roots 1.0.11, tokio 1.54.1, http-body-util
0.1.5, bytes 1.12.1**.

- Outbound HTTPS works: `https://example.com` → **200, 577 bytes**,
  TLS verified by default (no flags). First fetch 21.2 s, second
  4.2 s — likely slow DNS in this sandbox (the same stall reappeared
  once during the M6 CLI smoke test: a DuckDuckGo search navigation
  hit the 30 s total timeout, then succeeded in 0.45 s on retry).
- Local hyper server on `127.0.0.1:0`: roundtrip **850 µs**.
- Fresh-runtime build cost **68 µs** → decision: one owned
  current-thread runtime, `block_on` per fetch (see §3).
- hyper 1.x has **no high-level client without `hyper-util`**
  (the legacy `Client`) — deviation from the plan's assumption,
  recorded in §7.
- `hyper-rustls` 0.27 has **no `tokio` feature** — use
  `native-tokio`. `hyper::server` needs the `server` feature.

Baseline before M6: `cargo test` **207/207 green**. After M6:
**242/242 green** (35 new tests; see §6).

## 2. What was built

### `veyra-net` (new crate)

- `client.rs` — `NetConfig` (connect 10 s, total 30 s,
  max_redirects 5, max_body 10 MiB, UA
  `Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)`, cache 100
  entries / 20 MiB), `NetError`, `HttpResponse` (case-insensitive
  `header()`, `content_type()` media type, `text()`/`text_lossy()`),
  `HttpClient` trait, `NullClient` (every fetch fails
  `Io("networking disabled")`), `HyperClient` (owned current-thread
  runtime; `ClientState` split from the runtime to fix the borrow
  conflict between `Runtime::block_on` and `fetch_async(&mut self)`),
  `HyperTransport`, `Transport` trait (object-safe via
  `Pin<Box<dyn Future>>`), `classify_client_error`.
- `redirect.rs` — `resolve_redirect` (scheme check, HTTPS→HTTP
  downgrade refused), `is_redirect`, `parse_http_url`.
- `cookies.rs` — `CookieJar`: domain-suffix, path-prefix,
  `Secure`-only-on-https, expiry via IMF-fixdate parser
  `parse_http_date`, Max-Age precedence over Expires. **SameSite is
  stored but NOT enforced in M6** — documented gap (§8).
- `cache.rs` — `MemoryCache`: `no-store` never stored, `no-cache`
  stored but always revalidated, `max-age`/`Expires` freshness,
  only status 200 cached, ETag revalidation, oldest-first eviction;
  `build_cached`, `freshness`, `cache_control`, `header` helpers.
- Feature `network` (default ON). Without it the crate only exposes
  the error types, the policy modules, and `NullClient`.

### `veyra-core` (small extensions)

- `VeyraUrl` gained `port: Option<u16>`, `default_port()`,
  `effective_port()`, `resolve()` (RFC 3986 §5.2 simplified:
  absolute URLs, `//host/path` inherits scheme, `/path` inherits
  scheme/host/port, `?query` inherits path, relative-path merge
  with base dir + dot-segment removal, fragments dropped),
  `parse_host_port` helper (IPv6 `[::1]:8080` supported;
  non-numeric port lenient → no port, host kept).
- `to_display()` includes `:port`, never includes userinfo
  (userinfo stripped at parse time).
- `resolve_input` made `pub` and exported from `veyra-core`
  (so the engine can classify input before delegating to
  `Browser::navigate`).
- `NavigationError` new variants: `HttpStatus(u16)`,
  `UnsupportedContentType(String)`, `Network(String)`.

### `veyra-engine-api` (integration)

- Feature `network` (default ON, forwarded to
  `veyra-net/network`; dep with `default-features = false`,
  same pattern as M5's compositor dep).
- Re-exports `HttpClient`, `HttpResponse`, `NetConfig`, `NetError`,
  `NullClient` always; `HyperClient` only with `network`.
- `Engine` owns `http_client: Box<dyn HttpClient>` (real
  `HyperClient` with `network`, `NullClient` without it or when
  client construction fails) and `last_http_status: Option<u16>`.
- `Engine::navigate` intercepts `http(s)` — including search
  queries, which resolve to a search-engine `https` URL — and
  routes them to `navigate_network`; everything else delegates to
  `Browser::navigate` as before.
- `Engine::navigate_network(input)` fetches, applies the
  content-type gate (§4), loads the HTML via `load_html` (so the
  style → layout → paint → compositor dirty chain runs), and
  returns the page title. `Engine::http_client()` exposes the
  client for shells/tests; `Engine::last_http_status()` reports
  the last network status without a second fetch.
- The M1-era test `http_is_refused_honestly_not_faked` is now
  `#[cfg(not(feature = "network"))]` — its premise (no HTTP stack)
  is exactly what M6 changes — and a no-network test for
  `navigate_network` was added. The network behaviour is covered
  by `tests/network.rs` instead (see §6).

### CLI (`veyra-cli`)

- `veyra fetch <url> [--output <file>] [--dump-headers]
  [--no-cache]` — prints status, final URL, content-type, body
  bytes, from-cache; `--output` writes the raw body binary-safe;
  the body is never printed to stdout. Errors print `NetError`,
  exit 1. `--no-cache` sets the cache to zero entries/bytes.
- `veyra navigate <url>` — prints final URL, HTTP status, title,
  body bytes (outer HTML length). No PNG flag.
- `veyra net-fuzz [--iterations N] [--seed S]` — see §5.
- `veyra bench` gained a networking section (local server only):
  cold fetch, cached fetch, 3-redirect fetch, 1 MiB body fetch.
- Feature `network` (default ON) forwarding to
  `veyra-engine-api/network` + `veyra-net/network`. Without it,
  `fetch` prints "networking disabled" and exits 1; `navigate`
  returns the honest `NetworkNotImplemented` error; `net-fuzz`
  runs part (a) only.

## 3. Sync/async boundary

The engine is synchronous (`Rc<RefCell>` DOM, no threads). The HTTP
client is async (hyper + tokio). The boundary is one owned
current-thread Tokio runtime inside `HyperClient`:

- `HyperClient::new` builds the runtime once (68 µs in the spike).
- Each `fetch` calls `Runtime::block_on(fetch_async(...))`.
- `ClientState` (client + cache + cookies + config) is stored
  separately from the runtime so `block_on` and `fetch_async(&mut
  self)` do not borrow-conflict.
- No background threads, no channels, no DOM access from async
  code. The runtime lives and dies with the client; dropping the
  engine drops the runtime.

## 4. Content-type gate

`navigate_network` loads a response as a page only when:

- `Content-Type` is `text/html` or `application/xhtml+xml`, **or**
- the response has NO content-type AND the URL path looks like
  HTML (last segment empty, extensionless, or `.html`/`.htm`).

Anything else → `NavigationError::UnsupportedContentType` with the
received content-type (or `(none)`). Non-2xx → `HttpStatus(status)`.
`NetError` → `Network(msg)` (Display string — see §7 for why the
error is not wrapped by value).

## 5. Fuzzing

`veyra net-fuzz` (release mode — the M5 lesson: the debug
composite-fuzz took 32 minutes):

- **(a)** Random URL strings into `VeyraUrl::resolve` and
  `resolve_redirect` (+ `is_redirect` on random status/location
  pairs), under `catch_unwind`.
- **(b)** Random bytes served as a raw HTTP response over a local
  TCP socket (`std::net`, plain server in a thread) into
  `HyperClient`: valid 200, random status codes, random headers,
  wrong `Content-Length`, truncated bodies, garbage before the
  status line, or an immediate close. The server closes after
  every write, so no iteration can hang waiting for more body;
  the client also runs on short timeouts (connect 1 s, total 2 s)
  as a backstop.

Result (2026-11-07, release): **2,000 iterations, 0 panics**,
2.19 s wall, slowest iteration 2,378 µs (#1045). A re-run after
the final build: 2,000 iterations, 0 panics, slowest 5,235 µs
(#648) — the slowest case varies run to run; the panic count
does not.

Regression re-runs (release binary, 100 iterations each):
composite-fuzz 0 panics (slowest 64,608 µs), paint-fuzz 0 panics
(slowest 40,555 µs). (The plan said debug/short for these; release
is stricter and faster, so release was used.)

## 6. Tests

`cargo test` (default): **242 passed, 0 failed** (baseline 207 +
35 new). Per-crate new tests:

| Crate | New tests | What they cover |
|---|---|---|
| `veyra-net` lib | 15 | redirect policy, cookies, cache, URL resolve |
| `veyra-net` `tests/client.rs` | 12 | 200 HTML; 404 → `HttpStatus(404)`; redirect chain 3 → final `/ok`; loop → `TooManyRedirects`; slow 2 s vs 100 ms timeout → `Timeout`; 11 MiB body vs 10 MiB cap → `BodyTooLarge`; cookies set then echoed; cache hit with server hits == 1; ETag 304 serves cached body; no-store hits == 2; connect refused on port 1 → `Connect`; `nonexistent.invalid` → `Dns` or `Connect` |
| `veyra-net` `tests/tls.rs` | 1 | self-signed cert rejected with `NetError::Tls("invalid peer certificate: Other(OtherError(CaUsedAsEndEntity))")` |
| `veyra-net` `tests/live.rs` | 1 | gated on `VEYRA_LIVE_NET=1`: example.com 200, body contains "Example Domain"; without the env var it prints a skip and passes |
| `veyra-engine-api` `tests/network.rs` | 5 | navigate local `/ok` → title, history, composite frame; `/plain` → `UnsupportedContentType`; `/not-found` → `HttpStatus(404)`; search via local search engine; `navigate_network` + `http_client()` direct |
| `veyra-core` | 1 | URL resolve/port coverage (in the existing url test set) |

- `cargo test --no-default-features -p veyra-engine-api
  -p veyra-net`: **56 passed, 0 failed, 0 warnings**; `http(s)`
  navigation → `NetworkNotImplemented` in both crates.
- `cargo test --features real-text -p veyra-paint`: **37 passed,
  0 failed** (2 pre-existing warnings: deprecated
  `Face::from_slice` in veyra-layout, unused `mut` in the paint
  raster test — both pre-date M6).
- `cargo build`: **zero warnings** (default and no-default builds).

### Test servers

- `veyra-net/tests/common.rs`: `TestServer` on `127.0.0.1:0`
  (own tokio runtime in a spawned thread, shutdown on Drop),
  routes `/ok` (200 HTML, max-age=60), `/css`, `/plain`,
  `/not-found` (404), `/echo-cookie`, `/set-cookie` (two
  Set-Cookie headers), `/etag` (304 on matching `If-None-Match`),
  `/nocache` (no-store), `/slow` (2 s delay), `/big` (11 MiB),
  `/search`, `/redirect/<n>`, `/redirect-loop`; per-path hit
  counters.
- `veyra-engine-api/tests/server.rs`: a compact duplicate of the
  same idea (plain HTTP only, routes `/ok`, `/plain`,
  `/not-found`, `/search`); `veyra-net/tests/common.rs` cannot be
  shared cross-crate.
- TLS test: first attempt (rcgen + tokio-rustls acceptor in-test)
  failed — the client got `ConnectionReset`, because the acceptor
  drops the socket on handshake failure before the client reads
  the fatal alert (RST race). Rewritten to use **`openssl
  s_server`** (`/usr/bin/openssl`, OpenSSL 3.0.13): generates a
  self-signed cert in a temp dir, spawns `s_server -www`, polls
  TCP readiness; **skips gracefully with a printed message if the
  openssl binary is unavailable**. `rcgen` 0.13.2 + `tokio-rustls`
  0.26.6 were fetched then removed from dev-deps. Note:
  `openssl req -x509` creates a CA cert, hence the
  `CaUsedAsEndEntity` detail in the rejection — still a genuine
  verification failure.

### Error classification

`classify_client_error` walks the error chain through BOTH
`source()` AND `io::Error::get_ref()`: `io::Error::source()`
returns `None` for nested rustls errors. Verified chain for a
self-signed cert (against local `openssl s_server`): legacy Error
→ `io::Error(Other)` → `io::Error(InvalidData)` →
`rustls::Error InvalidCertificate(Other(OtherError
(CaUsedAsEndEntity)))`. The classifier also matches message
substrings ("invalid peer certificate", "unknownissuer",
"certificate", "tls"). `hyper_util::client::legacy::Error` has
**no `is_timeout` method** — timeouts are handled by the caller's
`tokio::time::timeout` wrapper instead.

## 7. Deviations from `M6_PLAN.md`

1. **hyper-util is required.** The plan assumed hyper 1.x ships a
   high-level client; it does not — `hyper_util::client::legacy`
   is the client. `hyper-util 0.1.21` added as a dependency.
2. **`NavigationError::Network(String)` instead of wrapping
   `NetError`.** `veyra-core` cannot depend on `veyra-net`
   (circular: `veyra-net` depends on `veyra-core` for `VeyraUrl`).
   The `NetError` Display string is stored instead.
3. **`hyper-rustls` 0.27 has no `tokio` feature** — `native-tokio`
   is used (spike finding).
4. **TLS test uses `openssl s_server`, not rcgen + tokio-rustls**
   (RST race, §6). `rcgen`/`tokio-rustls` removed from dev-deps.
5. **Timeout classification via caller wrapper**, not
   `Error::is_timeout` (does not exist); error-chain walk via
   `get_ref()` (see §6).
6. **`Engine::last_http_status()` added.** The plan's CLI spec
   requires `veyra navigate` to print the HTTP status, but the
   plan's API contract returns only the title from
   `navigate_network`. The engine now records the last network
   status instead of forcing a second fetch.
7. **`is_redirect` exported from `veyra-net`** (in addition to
   `resolve_redirect`) so the net-fuzzer can exercise the redirect
   policy directly.
8. **Regression fuzzers ran on the release binary**, not debug
   (plan said debug/short; release is stricter and faster).
9. **Bench server fix (not in the plan).** The first networking
   bench reported `net-redirect` at 41.03 ms while cold fetch was
   0.14 ms. A Python redirect server proved the client is fast
   (3-redirect fetch ~5 ms wall including process startup), so
   the 41 ms was the bench's own `std::net` server: two small
   writes + Nagle/delayed-ACK on loopback. Fixed with one
   combined write + `TCP_NODELAY`; redirect is now 0.11–0.16 ms.
   The wrong number was never reported as a result.
10. **`HttpResponse::content_type()` returns `Option<String>`**,
    not the plan's `Option<&str>`: it is the media type with
    parameters stripped and lowercased, so it cannot borrow the
    header. The raw value is still available via
    `header("content-type")`.
11. **`NullClient` is a struct holding a `NetConfig`** (built with
    `NullClient::new()`), not the plan's unit struct — `config()`
    needs something to return.
12. **ETag 304 flow is covered by the integration test** (server
    returns 304 → cached body, `from_cache`), not by a
    fake-transport unit test as the plan's unit-test list
    suggested. The `Transport` seam exists (`with_transport` +
    `FailTransport` in the client unit tests) and is used for
    failure-path coverage.

## 8. Known gaps (honest)

- **Subresource loading is NOT in M6.** `<link rel=stylesheet>`,
  `<img>`, `<script src>` are never fetched;
  `ExternalStylesheet` is still recorded only; images stay
  placeholders. A page that needs its stylesheet looks unstyled.
- **SameSite is stored but not enforced** (cookies).
- **No persistent cookies/cache** — in-memory only, dropped with
  the client.
- **No HTTP/3**, no HTTP/2 prior-knowledge tuning beyond hyper's
  defaults, no proxy support, no client certificates.
- **No shells.** Android/Linux UI still blocked on SDK/NDK and
  GTK4 in this sandbox (unchanged from M1–M5).
- **Style-compute is still slow** (M2 baseline 107.53 ms / 204
  elements / 800 rules) — a fetched page pays it once per load.
- **No image decoding** (`<img>`/background-image still
  placeholders) — unchanged from M4.
- Live-network numbers in this sandbox are noisy: DNS stalls of
  4–21 s were observed (spike + one CLI smoke-test timeout that
  succeeded on retry). All bench numbers below are local-server
  only and are a floor, not internet performance.

## 9. Dependencies added (M6)

| Crate | Version | Purpose | License |
|---|---|---|---|
| hyper | 1.12.0 | HTTP/1.1 + HTTP/2 | MIT/Apache-2.0 |
| hyper-util | 0.1.21 | legacy client, server runtime (tests) | MIT/Apache-2.0 |
| hyper-rustls | 0.27.10 | rustls connector for hyper | MIT/Apache-2.0 |
| rustls | 0.23.46 | TLS (via hyper-rustls) | MIT/Apache-2.0/ISC |
| webpki-roots | 1.0.11 | Mozilla root store | MPL-2.0 |
| tokio | 1.54.1 | async runtime | MIT |
| http-body-util | 0.1.5 | body collection, `Limited` cap | MIT |
| http | 1.3.1 | request/response types | MIT/Apache-2.0 |
| bytes | 1.12.1 | body buffers | MIT |

All are isolated-functionality libraries (HTTP/TLS/runtime), none is
a browser engine. **TLS verification is never disabled in any code
path**: there is no `danger_accept_invalid_certs`, no custom
verifier, no `danger_` call anywhere in `veyra-net` (a grep for
`danger_` returns only the doc comment in `client.rs` that states
this rule). The self-signed TLS test exists precisely to prove a
bad cert fails.

## 10. Smoke tests (2026-11-07, release CLI)

- `veyra navigate http://127.0.0.1:8472/index.html`
  (python http.server): final URL correct, **HTTP 200**, title
  "Smoke Page", body 82 bytes.
- `veyra fetch http://127.0.0.1:8472/index.html --output
  /tmp/smoke/out.html --dump-headers --no-cache`: status 200,
  final URL, content-type `text/html`, 82 bytes, from-cache false,
  headers dumped, output file 82 bytes.
- `veyra fetch https://example.com` (live): **200, 577 bytes**,
  0.68 s wall.
- `veyra navigate "example domain"` (live search): final URL
  `https://duckduckgo.com/?q=example+domain`, **HTTP 200**,
  title "example domain at DuckDuckGo", 28,307 bytes outer HTML,
  0.45 s wall. (First attempt hit the 30 s total timeout on a
  sandbox DNS stall, then succeeded on retry — §1.)
- No-network release CLI (`--no-default-features`): `veyra fetch`
  → "networking disabled", exit 1; `veyra navigate` → honest
  `NetworkNotImplemented`, exit 1; `veyra net-fuzz` runs part (a)
  only, 0 panics.

## 11. Drive-by fixes (not M6 scope, found while verifying)

- **Feature-default leak (real bug, fixed).** A plain path
  dependency enables the dependency's own defaults even when the
  dependent is built with `--no-default-features`. `veyra-cli`
  depended on `veyra-engine-api` (default `skia` + `network`)
  and on `veyra-paint` (default `skia`) without
  `default-features = false`, and `veyra-engine-api` depended on
  `veyra-paint` the same way. The result was a split-brain binary:
  `veyra fetch` refused (CLI `network` off) while `veyra
  navigate` fetched (engine `network` still on). Fixed by adding
  `default-features = false` to all three deps and forwarding the
  features explicitly (`cargo tree --no-default-features` now
  shows no features on `veyra-engine-api`). Same M5 pattern as
  the compositor/net deps.
- **Pre-existing M5 warnings in `--no-default-features` builds
  (fixed).** `Transform`/`Rasterizer` imports in
  veyra-compositor (only used by `skia` code) and `PaintColor` +
  an unused `first` in `tests/composite.rs` warned when built
  without `skia`. Gated the imports with `#[cfg(feature =
  "skia")]` and added a feature-independent assertion on the
  frame pixmap size. No behaviour changed.
