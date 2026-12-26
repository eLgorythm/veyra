//! Subresource collection + fetching.
//!
//! `collect_resources` walks the document once, in document order,
//! and returns the subresource requests (stylesheets, external
//! scripts, images) plus the errors for references that can never
//! be fetched (`javascript:` URLs, unresolvable relatives). The
//! plan's `collect` signature (`-> Vec<ResourceRequest>`) cannot
//! carry those skip reasons, so the errors travel alongside —
//! recorded in the engine's `resource_errors()` just like fetch
//! failures.
//!
//! `background-image: url(...)` cannot be collected from the DOM:
//! it lives in computed styles, which only exist after the first
//! style pass (i.e. after stylesheets are fetched). It is collected
//! separately by `collect_background_images` from the `StyleMap`.
//! The computed-style value carries the raw URL (`CssValue::Url`)
//! directly — no stylesheet re-parsing is needed (spike §3).

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use veyra_core::{
    credentials_mode_from_crossorigin, document_base_url, img_element_source_url, parse_url,
    CredentialsMode, VeyraUrl,
};
use veyra_css::CssValue;
use veyra_dom::{descendants_inclusive, Document};
use veyra_net::{FetchCredentials, FetchRequest, HttpClient, HttpResponse, NetError, RedirectHop, RequestContext, RequestKind};
use veyra_style::StyleMap;

use crate::cache::ImageCache;
use crate::image::{decode_image, DecodedImage};
use crate::intercept::{
    basic_auth_header, parse_auth_challenges, InterceptDecision, InterceptPhase, InterceptQuery,
    InterceptResponse, InterceptionHook,
};
use crate::{digest_auth_header, new_cnonce, parse_digest_challenges, request_target};

/// Fallback request ids (M50): when the loader consults a hook but
/// the engine did not pre-mint an id on the request (direct loader
/// use, e.g. a unit test), the loader mints its own. The prefix is
/// deliberately NOT `"req-"` — the engine's `next_request_id()` owns
/// that namespace, and two independent counters minting `"req-N"`
/// would collide in one document's network log.
static NEXT_FALLBACK_ID: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);

fn mint_fallback_id() -> String {
    format!(
        "int-{}",
        NEXT_FALLBACK_ID.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    )
}

/// What a subresource is for. Drives the content-type gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceKind {
    Stylesheet,
    Script,
    Image,
}

/// One subresource to fetch. `url` is absolute (resolved against
/// the document URL at collection time); `referrer` is the document
/// URL, used for the same-origin empty-content-type rule;
/// `context_id` is the browser context the fetch belongs to (M42)
/// — the cookie jar and the HTTP cache are partitioned by it, so a
/// subresource of a page in context A never reads cookies or
/// cached bodies from context B. The engine always sets it;
/// `Default` is `""` (never used for a real fetch).
/// `request_id` (M50) is the Network requestId, pre-minted by the
/// engine (`next_request_id()`) when request interception is enabled
/// for the navigation — the loader attaches it to the outcome so
/// the engine's network log can reuse the id it already emitted in
/// `requestWillBeSent` *before* the hook was consulted. `None`
/// when interception is off (the log mints fresh, exactly as
/// before) or when the request was constructed outside the engine.
/// `method` + `body` (M65) are the request method and body —
/// subresources are always `GET` / `None`; only JS `fetch()`
/// POSTs carry a body (via `fetch_api`, not via this struct).
#[derive(Debug, Clone)]
pub struct ResourceRequest {
    pub url: String,
    pub kind: ResourceKind,
    pub referrer: String,
    pub context_id: String,
    pub request_id: Option<String>,
    pub method: String,
    pub body: Option<Vec<u8>>,
    /// M142: the credentials mode for a MODULE fetch (`Some`),
    /// from the `<script crossorigin>` attribute (entry modules,
    /// read in `collect_resources`) or the importing module
    /// (imports, set by the engine's module hook). `None` for
    /// everything else — classic scripts, stylesheets, images —
    /// which are never CORS-gated and fetch exactly as before
    /// (no `Origin`, unconditional cookies). The single field is
    /// both the module marker and the mode: the loader routes
    /// `Some` requests through the M140 credentials channel
    /// (`fetch_raw_with_method` + `FetchCredentials`) and the
    /// batch forwards it via `FetchRequest.credentials`.
    pub module_credentials: Option<CredentialsMode>,
    /// M201 H3: referrer document's Referrer-Policy.
    pub referrer_policy: Option<String>,
    /// M202 H5: top-level document URL — the SameSite
    /// site-for-cookies. `None` = the referrer IS the top
    /// document (the common subresource case) and the
    /// client falls back to the initiator.
    pub top_level: Option<String>,
    /// M245: extra request headers (BiDi setExtraHeaders),
    /// stamped by the engine; empty = none.
    pub headers: Vec<(String, String)>,
}

/// A fetched resource. `body` and `content_type` are additive to
/// the plan's contract (url/kind/bytes/status/from_cache): without
/// them the engine could not apply a stylesheet, run a script, or
/// decode an image — the metadata alone is unusable.
#[derive(Debug, Clone)]
pub struct LoadedResource {
    pub url: String,
    pub kind: ResourceKind,
    pub bytes: usize,
    pub status: u16,
    pub from_cache: bool,
    pub body: Vec<u8>,
    /// Response media type (lowercased, without parameters), or the
    /// data-URL media type for `data:` resources.
    pub content_type: String,
    /// Response headers as received (M39): the engine's network
    /// log reports the real headers — never `{}` when the real
    /// ones are available. Empty only for `data:` resources.
    pub headers: Vec<(String, String)>,
    /// Redirect hops followed to reach this resource (M39).
    pub redirects: Vec<RedirectHop>,
    /// The HTTP version of the final response (`"http/1.1"` /
    /// `"http/2"`, from the `HttpResponse` — empty for `data:`
    /// resources, which have no HTTP response and never reach
    /// the network log) (M59).
    pub version: String,
    /// URL after redirects (M39): the `responseReceived` URL.
    /// Equals `url` when no redirect was followed.
    pub final_url: String,
    /// M50: the Network requestId, when the engine pre-minted one
    /// (interception enabled) and the loader carried it through.
    /// `None` otherwise — the engine's network log then mints
    /// fresh, exactly as before.
    pub request_id: Option<String>,
}

impl LoadedResource {
    /// Case-insensitive header lookup over the raw response
    /// headers (M147 — the `Content-Type` charset parameter
    /// is NOT in `content_type`, which is the essence only).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Decode the body per the charset rules (M147 — see
    /// `veyra_net::decode::decode_body`). `sniff_html_meta`
    /// is `false` for scripts and stylesheets (only documents
    /// prescan `<meta charset>`).
    pub fn decoded_text(&self, sniff_html_meta: bool) -> String {
        veyra_net::decode::decode_body(&self.body, self.header("content-type"), sniff_html_meta)
    }
}

/// A failed (or skipped) resource. `reason` is a short code —
/// `HttpStatus(404)`, `Timeout`, `TooLarge`, `BadContentType`,
/// `DecodeFailed`, `DecodeUnsupported`, `InvalidUrl`,
/// `UnsupportedScheme`, `TooManyResources`, `NetworkDisabled`,
/// `Dns`, `Connect`, `Tls`, `Io` — never a Rust backtrace.
///
/// `http_response` (M39) carries the HTTP response when one was
/// actually received (a 4xx/5xx status, a content-type rejection,
/// or a body over the cap): the engine's network log can then
/// emit an honest `responseReceived` + `loadingFinished` for a
/// resource the loader refused to USE. `None` when no response
/// was received (DNS/connect/TLS/timeout, cap refusals before
/// any fetch, `data:` failures) — those are `loadingFailed`.
/// `net_error` (M44) carries the transport error for exactly
/// those no-response failures, so the engine's network log can
/// map it to Chrome's `net::ERR_*` text per resource — the
/// loader's single `last_net_error` field cannot hold one error
/// per concurrent result.
#[derive(Debug, Clone)]
pub struct ResourceError {
    pub url: String,
    pub kind: ResourceKind,
    pub reason: String,
    pub http_response: Option<HttpResponse>,
    pub net_error: Option<NetError>,
    /// M50: the Network requestId, when the engine pre-minted one
    /// (interception enabled). `None` otherwise.
    pub request_id: Option<String>,
}

impl ResourceError {
    pub fn new(url: impl Into<String>, kind: ResourceKind, reason: impl Into<String>) -> Self {
        ResourceError {
            url: url.into(),
            kind,
            reason: reason.into(),
            http_response: None,
            net_error: None,
            request_id: None,
        }
    }

    /// Attach the received HTTP response (M39).
    fn with_response(mut self, resp: HttpResponse) -> Self {
        self.http_response = Some(resp);
        self
    }

    /// Attach the transport error (M44).
    fn with_net_error(mut self, err: NetError) -> Self {
        self.net_error = Some(err);
        self
    }
}

/// Loader statistics for one document load.
#[derive(Debug, Clone, Default)]
pub struct ResourceStats {
    pub requested: usize,
    pub loaded: usize,
    pub failed: usize,
    pub from_cache: usize,
    pub bytes_total: usize,
}

/// A raw fetch result for the JS `fetch()` API: no content-type
/// gate, any HTTP status. Returned by `ResourceLoader::fetch_api`.
#[derive(Debug, Clone)]
pub struct ApiFetch {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub final_url: String,
    /// Redirect hops followed to reach `final_url` (M39).
    pub redirects: Vec<RedirectHop>,
    /// The HTTP version of the final response (`"http/1.1"` /
    /// `"http/2"`, M59) — threaded from the `HttpResponse`.
    pub version: String,
    /// True when the response came from the in-memory cache
    /// (M59) — threaded from the `HttpResponse`.
    pub from_cache: bool,
}

/// Script `type` values that run as classic scripts (M7's
/// `CLASSIC_TYPES`, duplicated here because this crate must not
/// depend on `veyra-js` for a constant).
pub(crate) const CLASSIC_TYPES: &[&str] = &[
    "",
    "text/javascript",
    "application/javascript",
    "text/ecmascript",
    "application/ecmascript",
];

/// Script content-types accepted over the network. The plan lists
/// four; `application/ecmascript` is accepted too, matching M7's
/// inline classic-type list — otherwise the same MIME would run
/// inline but be rejected over the network.
const SCRIPT_TYPES: &[&str] = &[
    "text/javascript",
    "application/javascript",
    "application/x-javascript",
    "text/ecmascript",
    "application/ecmascript",
];

const IMAGE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp"];

/// True when `a` and `b` share scheme + host + effective port
/// (default ports count: `http://host` == `http://host:80`).
pub fn same_origin(a: &str, b: &str) -> bool {
    let (Ok(ua), Ok(ub)) = (parse_url(a), parse_url(b)) else {
        return false;
    };
    ua.scheme.eq_ignore_ascii_case(&ub.scheme)
        && ua.host.eq_ignore_ascii_case(&ub.host)
        && ua.effective_port() == ub.effective_port()
}

/// Short reason code for a `NetError`.
fn net_reason(err: &NetError) -> String {
    match err {
        NetError::HttpStatus(s) => format!("HttpStatus({s})"),
        NetError::Timeout => "Timeout".to_string(),
        NetError::BodyTooLarge { .. } => "TooLarge".to_string(),
        NetError::InvalidUrl(_) => "InvalidUrl".to_string(),
        NetError::UnsupportedScheme(_) => "UnsupportedScheme".to_string(),
        NetError::Dns(_) => "Dns".to_string(),
        NetError::Connect(_) => "Connect".to_string(),
        NetError::Tls(_) => "Tls".to_string(),
        NetError::Io(msg) if msg == "networking disabled" => "NetworkDisabled".to_string(),
        NetError::Io(_) => "Io".to_string(),
        NetError::RedirectDowngrade { .. } => "RedirectDowngrade".to_string(),
        NetError::CredentialedRedirect { .. } => "CredentialedRedirect".to_string(),
        NetError::TooManyRedirects => "TooManyRedirects".to_string(),
        NetError::Aborted => "Aborted".to_string(),
        NetError::Blocked(d) => format!("Blocked({d})"),
    }
}

/// Resolve `raw` (possibly relative, possibly with a `#fragment`)
/// against `base`. The fragment is stripped: it never reaches the
/// network. Returns the absolute display URL.
pub(crate) fn resolve_url(base: Option<&VeyraUrl>, raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    let raw = match raw.split_once('#') {
        Some((before, _)) => before,
        None => raw,
    }
    .trim();
    if raw.is_empty() {
        return Err("InvalidUrl".to_string());
    }
    // Absolute URL (has a scheme before any '/', '?' or '#').
    if let Some(colon) = raw.find(':') {
        if !raw[..colon].contains(['/', '?', '#']) {
            return parse_url(raw)
                .map(|u| u.to_display())
                .map_err(|e| e.to_string());
        }
    }
    match base {
        Some(b) => b
            .resolve(raw)
            .map(|u| u.to_display())
            .map_err(|e| e.to_string()),
        None => Err("InvalidUrl".to_string()),
    }
}

/// The loader: one per `Engine`, sharing the engine's HTTP client
/// (`Rc<RefCell<...>>`) so `Engine::set_http_client` (and the
/// `fetch()` hook) see the same client, cookies and cache. Caps are
/// per document — call `reset()` at the start of each load.
pub struct ResourceLoader {
    client: Rc<RefCell<Box<dyn HttpClient>>>,
    max_resources: usize,
    max_bytes_per_resource: usize,
    max_bytes_total: usize,
    stats: ResourceStats,
    errors: Vec<ResourceError>,
    bytes_loaded: usize,
    /// The `NetError` of the most recent failed fetch (M39), if
    /// any: the engine's network log maps it to Chrome's
    /// `net::ERR_*` string for `loadingFailed.errorText`. Cleared
    /// on every `fetch`/`fetch_api` attempt.
    last_net_error: Option<NetError>,
}

impl ResourceLoader {
    pub fn new(client: Rc<RefCell<Box<dyn HttpClient>>>) -> Self {
        ResourceLoader {
            client,
            // M220 A200-M6: caps sized for real pages (hundreds
            // of subresources, multi-MB bundles) while staying
            // bounded; retained caches keep their own caps.
            max_resources: 512,
            max_bytes_per_resource: 16 * 1024 * 1024,
            max_bytes_total: 128 * 1024 * 1024,
            stats: ResourceStats::default(),
            errors: Vec::new(),
            bytes_loaded: 0,
            last_net_error: None,
        }
    }

    /// The `NetError` of the most recent failed fetch (M39), if
    /// any — for the engine's `loadingFailed.errorText` mapping.
    pub fn last_net_error(&self) -> Option<&NetError> {
        self.last_net_error.as_ref()
    }

    /// Test seam: build a loader over a client the caller owns
    /// directly (no `Rc` wrapper needed).
    pub fn new_shared(client: Rc<RefCell<Box<dyn HttpClient>>>) -> Self {
        Self::new(client)
    }

    pub fn set_max_resources(&mut self, n: usize) {
        self.max_resources = n;
    }

    pub fn set_max_bytes_per_resource(&mut self, n: usize) {
        self.max_bytes_per_resource = n;
    }

    pub fn set_max_bytes_total(&mut self, n: usize) {
        self.max_bytes_total = n;
    }

    /// Reset per-document stats, errors and byte totals. Called by
    /// the engine at the start of every load.
    pub fn reset(&mut self) {
        self.stats = ResourceStats::default();
        self.errors.clear();
        self.bytes_loaded = 0;
    }

    pub fn stats(&self) -> &ResourceStats {
        &self.stats
    }

    pub fn errors(&self) -> &[ResourceError] {
        &self.errors
    }

    /// Record an error the caller discovered after `fetch`
    /// returned (e.g. an image that fetched fine but failed to
    /// decode). Counts as a failure in the stats, like a fetch
    /// failure would.
    pub fn record_error(&mut self, err: ResourceError) {
        self.record(err);
    }

    /// M142: record a CORS refusal of a module entry — the
    /// response arrived, the module is refused for CORS, so the
    /// failure is a resource error (reason = the §4.10 message,
    /// verbatim) WITH the refused response attached, exactly as
    /// a 404 / `BadContentType` error carries its response. The
    /// engine records it from its batch loop (it cannot build a
    /// `ResourceError` itself — `ResourceError::new` stays
    /// private to this crate).
    pub fn record_cors_failure(&mut self, url: &str, response: HttpResponse, message: String) {
        self.record(
            ResourceError::new(url, ResourceKind::Script, message).with_response(response),
        );
    }

    /// M144 item 1: replace the recorded reason of the error for
    /// `url` — the batch-1 entry loop's CORS-before-MIME re-check
    /// found the response CORS-bad, so the CORS message is the
    /// reason the module didn't load, not the loader's original
    /// (MIME / 4xx) reason. Replaces the MOST RECENT entry for
    /// the URL (the batch just fetched it); keeps ONE entry (no
    /// double-record), leaves the attached response untouched, and
    /// does not change the failure count. A no-op when no error
    /// for the URL is recorded. The engine calls it from its batch
    /// loop (the mirror of the import path's Err arm, which puts
    /// the CORS error on the JS surface instead — an entry has no
    /// JS surface, so its error list IS the surface).
    pub fn replace_error_reason(&mut self, url: &str, reason: String) {
        if let Some(err) = self.errors.iter_mut().rev().find(|e| e.url == url) {
            err.reason = reason;
        }
    }

    /// Raw fetch for the JS `fetch()` API (M8): same client,
    /// cache, cookies, redirect and TLS rules as `fetch`, but NO
    /// content-type gate (any media type is a valid `Response`)
    /// and any HTTP status is returned (a 404 is a `Response`,
    /// not an error). Enforces the per-resource and total byte
    /// caps; the bytes count against the total cap but NOT against
    /// `ResourceStats` (those count load-time subresources only).
    /// Errors are plain strings, for the binding's `TypeError`.
    /// The fetch runs in the given browser context (M42): its
    /// cookies and cache are that context's. M65: `method` +
    /// `body` carry the JS `fetch()` method and string body
    /// (`"GET"` / `None` for a plain GET) — forwarded to the
    /// client's `fetch_raw_with_method`, so a POST really sends.
    /// M140: `credentials` is the fetch's credentials channel
    /// (mode + document origin) — forwarded to the client's
    /// `fetch_raw_with_method`, which enforces the per-hop rule.
    /// `None` = today's unconditional attach.
    pub fn fetch_api(
        &mut self,
        context: &str,
        url: &str,
        headers: &[(String, String)],
        method: &str,
        body: Option<&[u8]>,
        credentials: Option<FetchCredentials>,
        referrer_policy: Option<String>,
        top_level: Option<String>,
    ) -> Result<ApiFetch, String> {
        self.last_net_error = None;
        // M201: initiator = document origin (credentials channel).
        let mut fr = FetchRequest::new(context, url);
        fr.headers = headers.to_vec();
        fr.method = method.to_string();
        fr.body = body.map(|b| b.to_vec());
        fr.req_ctx = RequestContext::new(
            credentials.as_ref().map(|c| c.origin.clone()),
            RequestKind::Fetch,
        )
        .with_top_level(top_level);
        fr.req_ctx.referrer_policy = referrer_policy;
        fr.credentials = credentials;
        let resp = self.client.borrow_mut().fetch_request(&fr);
        let resp = match resp {
            Ok(resp) => resp,
            Err(e) => {
                self.last_net_error = Some(e.clone());
                return Err(net_reason(&e));
            }
        };
        if resp.body.len() > self.max_bytes_per_resource {
            return Err("resource too large".to_string());
        }
        if self.bytes_loaded + resp.body.len() > self.max_bytes_total {
            return Err("resource too large".to_string());
        }
        self.bytes_loaded += resp.body.len();
        Ok(ApiFetch {
            status: resp.status,
            headers: resp.headers,
            body: resp.body,
            final_url: resp.final_url,
            redirects: resp.redirects,
            version: resp.version,
            from_cache: resp.from_cache,
        })
    }

    fn record(&mut self, err: ResourceError) {
        self.stats.failed += 1;
        self.errors.push(err);
    }

    /// Fetch one resource through the shared client, enforcing the
    /// count/byte caps and the per-kind content-type gate. A
    /// `data:image/*;base64,...` image URL is decoded inline (no
    /// network fetch); any other non-http(s) scheme is
    /// `UnsupportedScheme`. Never panics; every failure is a
    /// `ResourceError` and is recorded.
    pub fn fetch(&mut self, req: &ResourceRequest) -> Result<LoadedResource, ResourceError> {
        if self.stats.requested >= self.max_resources {
            let err = ResourceError::new(&req.url, req.kind, "TooManyResources");
            self.record(err.clone());
            return Err(err);
        }
        self.stats.requested += 1;

        // data: images decode inline; anything else non-http(s) is refused.
        if req.url.starts_with("data:") {
            return self.fetch_data(req);
        }
        let scheme = req.url.split(':').next().unwrap_or("").to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            let err = ResourceError::new(&req.url, req.kind, "UnsupportedScheme");
            self.record(err.clone());
            return Err(err);
        }

        let resp = {
            // Scope the client borrow: the `RefMut` temporary must
            // drop before `record()` borrows `self` mutably below.
            // M39: `fetch_raw` (not `fetch`) — a 4xx/5xx status is
            // a RESPONSE the engine must report (responseReceived
            // + loadingFinished), not a transport error. Only a
            // transport failure (DNS/connect/TLS/timeout) is an
            // error here, and its `NetError` is kept for the
            // engine's `loadingFailed.errorText` mapping.
            // M142: a MODULE request (`module_credentials: Some`)
            // goes through the M140 credentials channel instead:
            // `fetch_raw_with_method` with `FetchCredentials`
            // (mode + the referrer as the request origin) — the
            // client then applies the per-hop cookie rule and
            // sends `Origin` on cross-origin hops. Same cache /
            // raw flags as `fetch_raw` (GET, no body), so the
            // only difference is the credentials channel.
            self.last_net_error = None;
            {
                let mut fr = FetchRequest::new(req.context_id.clone(), req.url.clone());
                fr.req_ctx = RequestContext::new(
                    Some(req.referrer.clone()),
                    RequestKind::Subresource,
                )
                .with_top_level(req.top_level.clone());
                fr.req_ctx.referrer_policy = req.referrer_policy.clone();
                fr.credentials = req.module_credentials.map(|mode| FetchCredentials {
                    mode,
                    origin: req.referrer.clone(),
                });
                fr.headers = req.headers.clone();
                self.client.borrow_mut().fetch_request(&fr)
            }
        };
        let resp = match resp {
            Ok(resp) => resp,
            Err(err) => {
                self.last_net_error = Some(err.clone());
                let reason = net_reason(&err);
                let err =
                    ResourceError::new(&req.url, req.kind, reason).with_net_error(err);
                self.record(err.clone());
                return Err(err);
            }
        };
        if resp.status >= 400 {
            let err = ResourceError::new(
                &req.url,
                req.kind,
                format!("HttpStatus({})", resp.status),
            )
            .with_response(resp);
            self.record(err.clone());
            return Err(err);
        }
        self.finish(req, resp)
    }

    /// Fetch several resources at once (M44). Results are in
    /// INPUT order, one per request. The HTTP(S) requests go
    /// through ONE `client.fetch_many` call — concurrent in
    /// `HyperClient`, sequential through the trait default
    /// elsewhere — while `data:` URLs decode inline and
    /// non-http(s) schemes refuse, exactly as in `fetch`.
    /// Per-request pre-checks (count cap, `data:`, scheme) run
    /// in input order first; the batch's `finish()` (content-type
    /// gate, byte caps, stats) runs in input order after. The
    /// recorded `errors()` stay in input order too: the inner
    /// calls record as they go, so the errors recorded during
    /// this call are re-ordered by input index at the end (the
    /// `stats.failed` count is already right and is not
    /// touched twice).
    pub fn fetch_many(
        &mut self,
        reqs: &[ResourceRequest],
    ) -> Vec<Result<LoadedResource, ResourceError>> {
        self.fetch_many_with_hook(reqs, None, false)
    }

    /// M68: re-issue a subresource GET with an `Authorization`
    /// header, honoring `cache_disabled` (the retried 200 must
    /// not be cached on a cache-disabled tab). M144 item 4: the
    /// retry carries the request's credentials channel
    /// (`FetchCredentials`, built from the module entry's mode +
    /// referrer — the same construction as phase 1's
    /// `fr.credentials`) through the M142 6th parameter, so the
    /// retried request gets the entry's per-hop cookie rule and
    /// `Origin` handling instead of the plain `None` treatment.
    /// `None` (non-module requests) keeps today's behavior.
    fn retry_subresource_with_auth(
        &self,
        context_id: &str,
        url: &str,
        cache_disabled: bool,
        auth: String,
        credentials: Option<FetchCredentials>,
        referrer: &str,
        top_level: Option<String>,
    ) -> Result<HttpResponse, NetError> {
        let mut fr = FetchRequest::new(context_id, url);
        fr.method = "GET".to_string();
        fr.headers = vec![("authorization".to_string(), auth)];
        fr.use_cache = !cache_disabled;
        fr.credentials = credentials;
        fr.req_ctx = RequestContext::new(
            Some(referrer.to_string()),
            RequestKind::Subresource,
        )
        .with_top_level(top_level);
        self.client.borrow_mut().fetch_request(&fr)
    }

    /// `fetch_many` with an interception hook and cache mode
    /// (M50). `hook` is consulted in phase 2 for every fetchable
    /// request, in input order, before the batch runs — never for
    /// `data:` URLs (phase 1 inlines them) or ineligible requests
    /// (cap / scheme), so the hook only ever sees a request the
    /// loader would really fetch. `cache_disabled` selects
    /// `use_cache: false` on every batch entry
    /// (`Network.setCacheDisabled`). Without a hook the behaviour
    /// is exactly `fetch_many`'s.
    pub fn fetch_many_with_hook(
        &mut self,
        reqs: &[ResourceRequest],
        mut hook: Option<&mut InterceptionHook>,
        cache_disabled: bool,
    ) -> Vec<Result<LoadedResource, ResourceError>> {
        let base_errors = self.errors.len();
        self.last_net_error = None;
        let mut outcomes: Vec<Option<Result<LoadedResource, ResourceError>>> =
            vec![None; reqs.len()];
        let mut to_fetch: Vec<FetchRequest> = Vec::new();
        let mut to_fetch_idx: Vec<usize> = Vec::new();
        // Phase 1: pre-checks in input order.
        for (i, req) in reqs.iter().enumerate() {
            if self.stats.requested >= self.max_resources {
                let err = ResourceError::new(&req.url, req.kind, "TooManyResources");
                self.record(err.clone());
                outcomes[i] = Some(Err(err));
                continue;
            }
            self.stats.requested += 1;
            if req.url.starts_with("data:") {
                outcomes[i] = Some(self.fetch_data(req));
                continue;
            }
            let scheme = req.url.split(':').next().unwrap_or("").to_ascii_lowercase();
            if scheme != "http" && scheme != "https" {
                let err = ResourceError::new(&req.url, req.kind, "UnsupportedScheme");
                self.record(err.clone());
                outcomes[i] = Some(Err(err));
                continue;
            }
            to_fetch.push({
                let mut fr = FetchRequest::new(req.context_id.clone(), req.url.clone());
                // M65: forward the request's own method + body
                // (subresources are GET / None today; the
                // forwarding keeps the batch honest if a
                // non-GET request ever arrives here).
                fr.method = req.method.clone();
                fr.body = req.body.clone();
                // M142: forward a module request's credentials
                // mode (origin = the referrer = the document URL)
                // — the client applies the per-hop cookie rule
                // and sends `Origin` on cross-origin hops for
                // it. Non-module requests carry `None` (today's
                // unconditional behavior, unchanged).
                fr.credentials = req.module_credentials.map(|mode| FetchCredentials {
                    mode,
                    origin: req.referrer.clone(),
                });
                fr.headers = req.headers.clone();
                fr.req_ctx = RequestContext::new(
                    Some(req.referrer.clone()),
                    RequestKind::Subresource,
                )
                .with_top_level(req.top_level.clone());
                fr.req_ctx.referrer_policy = req.referrer_policy.clone();
                fr
            });
            to_fetch_idx.push(i);
        }
        // Phase 2: consult the hook (if any), then one batch fetch.
        // `ids[j]` is the Network requestId for `to_fetch[j]` — the
        // engine pre-minted one when interception is on, else `None`
        // (the engine's log mints fresh, as before). The fallback
        // mint only fires when a hook is installed but the engine
        // did not set an id (direct loader use).
        if !to_fetch.is_empty() {
            let mut ids: Vec<Option<String>> = vec![None; to_fetch.len()];
            let mut batch: Vec<FetchRequest> = Vec::new();
            let mut batch_pos: Vec<usize> = Vec::new();
            let mut synthetic: Vec<Option<Result<HttpResponse, NetError>>> =
                vec![None; to_fetch.len()];
            // The headers the client WOULD send (the hook query
            // shows them to the client before the fetch exists).
            let default_headers: Vec<(String, String)> = {
                let user_agent = self.client.borrow().config().user_agent.clone();
                vec![
                    ("user-agent".to_string(), user_agent),
                    ("accept".to_string(), "*/*".to_string()),
                ]
            };
            for (j, fetch_req) in to_fetch.iter().enumerate() {
                let i = to_fetch_idx[j];
                let req = &reqs[i];
                let Some(h) = hook.as_deref_mut() else {
                    let mut entry = fetch_req.clone();
                    entry.use_cache = !cache_disabled;
                    batch.push(entry);
                    batch_pos.push(j);
                    continue;
                };
                let id = req.request_id.clone().unwrap_or_else(mint_fallback_id);
                ids[j] = Some(id.clone());
                let resource_type = match req.kind {
                    ResourceKind::Stylesheet => "Stylesheet",
                    ResourceKind::Script => "Script",
                    ResourceKind::Image => "Image",
                };
                let query = InterceptQuery {
                    url: req.url.clone(),
                    method: "GET".to_string(),
                    headers: default_headers.clone(),
                    resource_type: resource_type.to_string(),
                    network_request_id: id,
                    phase: InterceptPhase::Request,
                    response: None,
                    auth_challenges: vec![],
                };
                match h(query) {
                    InterceptDecision::Continue {
                        url,
                        method,
                        headers,
                        post_data,
                    } => {
                        // The engine only ever sends GET: a method
                        // override or a postData is refused
                        // honestly instead of silently fetched as
                        // GET.
                        if let Some(m) = &method {
                            if !m.eq_ignore_ascii_case("get") {
                                synthetic[j] = Some(Err(NetError::Io(
                                    "method override not supported".to_string(),
                                )));
                                continue;
                            }
                        }
                        if post_data.is_some() {
                            synthetic[j] = Some(Err(NetError::Io(
                                "postData override not supported".to_string(),
                            )));
                            continue;
                        }
                        let mut entry = fetch_req.clone();
                        if let Some(u) = url {
                            entry.url = u;
                        }
                        if let Some(hdrs) = headers {
                            entry.headers = hdrs;
                        }
                        entry.use_cache = !cache_disabled;
                        batch.push(entry);
                        batch_pos.push(j);
                    }
                    InterceptDecision::ContinueResponse { .. } => {
                        // A `ContinueResponse` at the request phase
                        // is a programming error: the dispatch layer
                        // rejects `continueResponse` there before it
                        // ever becomes a decision. Refuse honestly
                        // (same shape as the method-override refusal
                        // above) instead of silently continuing.
                        synthetic[j] = Some(Err(NetError::Io(
                            "continueResponse is only valid at the response phase"
                                .to_string(),
                        )));
                        continue;
                    }
                    InterceptDecision::ContinueWithAuth { .. } => {
                        // A `ContinueWithAuth` at the request phase
                        // is a programming error: the dispatch layer
                        // rejects `continueWithAuth` there before it
                        // ever becomes a decision. Refuse honestly
                        // instead of silently continuing.
                        synthetic[j] = Some(Err(NetError::Io(
                            "continueWithAuth is only valid at the auth phase".to_string(),
                        )));
                        continue;
                    }
                    InterceptDecision::Fulfill {
                        status,
                        headers,
                        body,
                    } => {
                        // No client call: the body is synthesized
                        // here and still flows through `finish()`'s
                        // MIME/caps checks in phase 3.
                        synthetic[j] = Some(Ok(HttpResponse {
                            status,
                            headers,
                            body,
                            final_url: req.url.clone(),
                            from_cache: false,
                            // Fulfilled by interception (M50): no
                            // transport, conventional version —
                            // same as `HttpResponse::synthetic`.
                            version: "http/1.1".to_string(),
                            redirects: Vec::new(),
                        }));
                    }
                    InterceptDecision::Fail { error_reason } => {
                        let net_err = if error_reason == "Aborted" {
                            NetError::Aborted
                        } else {
                            NetError::Io(format!("request failed: {error_reason}"))
                        };
                        synthetic[j] = Some(Err(net_err));
                    }
                }
            }
            let batch_results: Vec<Result<HttpResponse, NetError>> = if batch.is_empty() {
                Vec::new()
            } else {
                self.client.borrow_mut().fetch_many(&batch)
            };
            // Reassemble in to_fetch order: synthetic slots first,
            // batch results by their to_fetch position.
            let mut results: Vec<Option<Result<HttpResponse, NetError>>> =
                vec![None; to_fetch.len()];
            for (j, slot) in synthetic.into_iter().enumerate() {
                results[j] = slot;
            }
            for (k, pos) in batch_pos.into_iter().enumerate() {
                results[pos] = Some(batch_results[k].clone());
            }
            let results: Vec<Result<HttpResponse, NetError>> = results
                .into_iter()
                .map(|r| r.expect("every to_fetch slot is synthetic or batched"))
                .collect();
            // Phase 3: finish in input order.
            for (j, result) in results.into_iter().enumerate() {
                let i = to_fetch_idx[j];
                let req = &reqs[i];
                // M61: the response-phase consult — per entry, in
                // document order, for every `Ok(resp)` of ANY
                // status (a 404 IS a response: the `>= 400` arm
                // below still applies, to the POST-decision
                // status). `Err(net_err)` never pauses (no
                // response exists). A request-phase `Fulfill`
                // synthetic is consulted too — it IS a response.
                // `data:` never pauses (phase 1 inlined it) and
                // redirect hops never pause individually (the
                // client follows redirects internally; only the
                // FINAL response per request pauses — the same
                // rule as M59's one-`responseCompleted`-per-request).
                let result = match result {
                    Ok(mut resp) => {
                        match hook.as_deref_mut() {
                            Some(h) => {
                                let resource_type = match req.kind {
                                    ResourceKind::Stylesheet => "Stylesheet",
                                    ResourceKind::Script => "Script",
                                    ResourceKind::Image => "Image",
                                };
                                let id = ids[j]
                                    .clone()
                                    .unwrap_or_else(mint_fallback_id);
                                let query = InterceptQuery {
                                    url: resp.final_url.clone(),
                                    method: "GET".to_string(),
                                    headers: vec![],
                                    resource_type: resource_type.to_string(),
                                    network_request_id: id,
                                    phase: InterceptPhase::Response,
                                    response: Some(InterceptResponse {
                                        status: resp.status,
                                        headers: resp.headers.clone(),
                                        from_cache: resp.from_cache,
                                        version: resp.version.clone(),
                                        redirect_count: resp.redirects.len() as u32,
                                        body_len: resp.body.len(),
                                    }),
                                    auth_challenges: vec![],
                                };
                                match h(query) {
                                    // Plain continue (see the
                                    // document path: only the plain
                                    // form can arrive here).
                                    InterceptDecision::Continue { .. } => Ok(resp),
                                    InterceptDecision::ContinueResponse {
                                        status,
                                        headers,
                                    } => {
                                        if let Some(status) = status {
                                            resp.status = status;
                                        }
                                        // Spec "update the response"
                                        // step 9: the given headers
                                        // REPLACE the response's
                                        // header list entirely.
                                        if let Some(headers) = headers {
                                            resp.headers = headers;
                                        }
                                        Ok(resp)
                                    }
                                    InterceptDecision::Fulfill {
                                        status,
                                        headers,
                                        body,
                                    } => Ok(HttpResponse {
                                        status,
                                        headers,
                                        body,
                                        final_url: resp.final_url.clone(),
                                        from_cache: false,
                                        version: "http/1.1".to_string(),
                                        redirects: Vec::new(),
                                    }),
                                    InterceptDecision::ContinueWithAuth { .. } => {
                                        // A `ContinueWithAuth` at
                                        // the response phase is a
                                        // programming error: the
                                        // dispatch layer rejects
                                        // `continueWithAuth` there
                                        // before it ever becomes a
                                        // decision. Refuse honestly
                                        // instead of silently
                                        // continuing.
                                        Err(NetError::Io(
                                            "continueWithAuth is only valid at the auth phase"
                                                .to_string(),
                                        ))
                                    }
                                    InterceptDecision::Fail { error_reason } => {
                                        let net_err = if error_reason == "Aborted" {
                                            NetError::Aborted
                                        } else {
                                            NetError::Io(format!(
                                                "request failed: {error_reason}"
                                            ))
                                        };
                                        Err(net_err)
                                    }
                                }
                            }
                            None => Ok(resp),
                        }
                    }
                    Err(net_err) => Err(net_err),
                };
                // M68: the auth-phase consult — per entry, only
                // when the (post-response-consult) response is a
                // 401 carrying a parseable `WWW-Authenticate`
                // challenge. Same rules as the document path:
                // `provideCredentials` re-issues the SAME GET
                // with an `Authorization` header — Digest first
                // (computed here from the full challenge
                // params), Basic second — the retried response
                // replaces `result` wholesale under the SAME
                // network request id (the record in `finish()` /
                // the `>= 400` branch below is emitted once, for
                // the retried response), and the consult runs
                // once — a second 401 flows to the `>= 400`
                // branch as a normal failed resource. A Digest
                // retry whose 401 answers `stale=true` with a
                // fresh nonce gets ONE bounded engine-internal
                // re-retry (§3.4 of the M68 plan).
                let result = match result {
                    Ok(resp) if resp.status == 401 => {
                        let challenges: Vec<(String, String)> = resp
                            .headers
                            .iter()
                            .filter(|(name, _)| {
                                name.eq_ignore_ascii_case("www-authenticate")
                            })
                            .flat_map(|(_, value)| parse_auth_challenges(value))
                            .collect();
                        if challenges.is_empty() {
                            Ok(resp)
                        } else {
                            match hook.as_deref_mut() {
                                Some(h) => {
                                    let resource_type = match req.kind {
                                        ResourceKind::Stylesheet => "Stylesheet",
                                        ResourceKind::Script => "Script",
                                        ResourceKind::Image => "Image",
                                    };
                                    let id = ids[j]
                                        .clone()
                                        .unwrap_or_else(mint_fallback_id);
                                    let query = InterceptQuery {
                                        url: resp.final_url.clone(),
                                        method: "GET".to_string(),
                                        headers: vec![],
                                        resource_type: resource_type.to_string(),
                                        network_request_id: id,
                                        phase: InterceptPhase::Auth,
                                        response: Some(InterceptResponse {
                                            status: resp.status,
                                            headers: resp.headers.clone(),
                                            from_cache: resp.from_cache,
                                            version: resp.version.clone(),
                                            redirect_count: resp.redirects.len() as u32,
                                            body_len: resp.body.len(),
                                        }),
                                        auth_challenges: challenges.clone(),
                                    };
                                    match h(query) {
                                        InterceptDecision::ContinueWithAuth {
                                            credentials:
                                                Some((username, password)),
                                        } => {
                                            // M68: same selection rule as
                                            // the document path — Digest
                                            // first (from the full challenge
                                            // params), Basic second. The
                                            // subresource `uri` is the
                                            // request-target of `req.url`
                                            // (subresources are GET).
                                            let uri = parse_url(&req.url)
                                                .ok()
                                                .map(|u| request_target(&u));
                                            let digest = resp
                                                .headers
                                                .iter()
                                                .filter(|(name, _)| {
                                                    name.eq_ignore_ascii_case(
                                                        "www-authenticate",
                                                    )
                                                })
                                                .flat_map(|(_, value)| {
                                                    parse_digest_challenges(value)
                                                })
                                                .collect::<Vec<_>>();
                                            let mut used_nonce: Option<String> = None;
                                            let mut auth: Option<String> = None;
                                            if let Some(uri) = &uri {
                                                for ch in &digest {
                                                    if let Some(h) = digest_auth_header(
                                                        ch,
                                                        &username,
                                                        &password,
                                                        "GET",
                                                        uri,
                                                        &new_cnonce(),
                                                    ) {
                                                        used_nonce =
                                                            Some(ch.nonce.clone());
                                                        auth = Some(h);
                                                        break;
                                                    }
                                                }
                                            }
                                            if auth.is_none()
                                                && challenges.iter().any(|(scheme, _)| {
                                                    scheme.eq_ignore_ascii_case("Basic")
                                                })
                                            {
                                                auth = Some(basic_auth_header(
                                                    &username, &password,
                                                ));
                                            }
                                            match auth {
                                                // No usable Digest and no
                                                // Basic: resume with the 401.
                                                None => Ok(resp),
                                                Some(auth) => {
                                                    let mut retried =
                                                        self.retry_subresource_with_auth(
                                                            &req.context_id,
                                                            &req.url,
                                                            cache_disabled,
                                                            auth,
                                                            req.module_credentials.map(|mode| FetchCredentials {
                                                                mode,
                                                                origin: req.referrer.clone(),
                                                            }),
                                                            &req.referrer,
                                                            req.top_level.clone(),
                                                        );
                                                    // M68 §3.4: bounded
                                                    // `stale=true` re-retry,
                                                    // Digest only (same rule
                                                    // as the document path).
                                                    let stale_header = match (
                                                        &retried, &used_nonce, &uri,
                                                    ) {
                                                        (Ok(r), Some(used), Some(uri))
                                                            if r.status == 401 =>
                                                        {
                                                            r.headers
                                                                .iter()
                                                                .filter(|(name, _)| {
                                                                    name.eq_ignore_ascii_case(
                                                                        "www-authenticate",
                                                                    )
                                                                })
                                                                .flat_map(|(_, value)| {
                                                                    parse_digest_challenges(
                                                                        value,
                                                                    )
                                                                })
                                                                .find(|ch| {
                                                                    ch.stale
                                                                        && ch.nonce != *used
                                                                })
                                                                .and_then(|ch| {
                                                                    digest_auth_header(
                                                                        &ch,
                                                                        &username,
                                                                        &password,
                                                                        "GET",
                                                                        uri,
                                                                        &new_cnonce(),
                                                                    )
                                                                })
                                                        }
                                                        _ => None,
                                                    };
                                                    if let Some(header) = stale_header {
                                                        retried = self
                                                            .retry_subresource_with_auth(
                                                                &req.context_id,
                                                                &req.url,
                                                                cache_disabled,
                                                                header,
                                                                req.module_credentials.map(|mode| FetchCredentials {
                                                                    mode,
                                                                    origin: req.referrer.clone(),
                                                                }),
                                                                &req.referrer,
                                                                req.top_level.clone(),
                                                            );
                                                    }
                                                    retried
                                                }
                                            }
                                        }
                                        // `default` / `cancel`
                                        // (None) or a plain `Continue`
                                        // (the closed-channel
                                        // fail-open): resume with the
                                        // 401 as received.
                                        InterceptDecision::ContinueWithAuth { .. }
                                        | InterceptDecision::Continue { .. } => Ok(resp),
                                        InterceptDecision::ContinueResponse { .. }
                                        | InterceptDecision::Fulfill { .. }
                                        | InterceptDecision::Fail { .. } => {
                                            Err(NetError::Io(
                                                "only continueWithAuth is valid at the auth phase"
                                                    .to_string(),
                                            ))
                                        }
                                    }
                                }
                                None => Ok(resp),
                            }
                        }
                    }
                    other => other,
                };
                let mut outcome = match result {
                    // Same as `fetch`: a 4xx/5xx status is a
                    // RESPONSE the engine must report, not a
                    // loaded resource — never pass it to `finish`.
                    Ok(resp) if resp.status >= 400 => {
                        let err = ResourceError::new(
                            &req.url,
                            req.kind,
                            format!("HttpStatus({})", resp.status),
                        )
                        .with_response(resp);
                        self.record(err.clone());
                        Err(err)
                    }
                    Ok(resp) => self.finish(req, resp),
                    Err(net_err) => {
                        self.last_net_error = Some(net_err.clone());
                        let reason = net_reason(&net_err);
                        let err = ResourceError::new(&req.url, req.kind, reason)
                            .with_net_error(net_err);
                        self.record(err.clone());
                        Err(err)
                    }
                };
                // Attach the pre-minted id to the outcome (M50):
                // the engine's network log reuses it for the
                // request it already emitted in `requestWillBeSent`.
                // (The `errors()` entry recorded above carries no
                // id — only the returned outcome is the log's
                // source, and the error list is reporting-only.)
                if let Some(id) = &ids[j] {
                    match &mut outcome {
                        Ok(loaded) => loaded.request_id = Some(id.clone()),
                        Err(err) => err.request_id = Some(id.clone()),
                    }
                }
                outcomes[i] = Some(outcome);
            }
        }
        // Re-order this call's recorded errors by input index
        // (phases 1 and 3 record in batch order, not document
        // order). `stats.failed` was already counted once per
        // failure by the inner `record()` calls — push directly.
        self.errors.truncate(base_errors);
        for outcome in outcomes.iter() {
            if let Some(Err(err)) = outcome {
                self.errors.push(err.clone());
            }
        }
        outcomes
            .into_iter()
            .map(|o| o.expect("every slot is filled in phases 1/3"))
            .collect()
    }

    /// Inline `data:` handling: only `data:image/*;base64,...` for
    /// images decodes; everything else is `UnsupportedScheme`. The
    /// returned body is the raw (base64-decoded) bytes — the engine
    /// decodes them through the normal path, exactly like a fetched
    /// image.
    fn fetch_data(&mut self, req: &ResourceRequest) -> Result<LoadedResource, ResourceError> {
        if req.kind != ResourceKind::Image {
            let err = ResourceError::new(&req.url, req.kind, "UnsupportedScheme");
            self.record(err.clone());
            return Err(err);
        }
        match crate::image::parse_data_image(&req.url) {
            Some(Ok((media_type, bytes))) => {
                // Validate the image now (so a corrupt data: URL is
                // DecodeFailed, not a silent placeholder later) but
                // keep the raw bytes as the body.
                if let Err(e) = decode_image(&bytes, &media_type) {
                    let reason = match e {
                        crate::image::DecodeError::TooLarge => "TooLarge",
                        crate::image::DecodeError::Unsupported => "DecodeUnsupported",
                        crate::image::DecodeError::UnsupportedFormat => "BadContentType",
                        crate::image::DecodeError::Invalid => "DecodeFailed",
                    };
                    let err = ResourceError::new(&req.url, req.kind, reason);
                    self.record(err.clone());
                    return Err(err);
                }
                let len = bytes.len();
                self.stats.loaded += 1;
                self.stats.bytes_total += len;
                self.bytes_loaded += len;
                Ok(LoadedResource {
                    url: req.url.clone(),
                    kind: req.kind,
                    bytes: len,
                    status: 200,
                    from_cache: false,
                    body: bytes,
                    content_type: media_type,
                    headers: vec![],
                    redirects: vec![],
                    final_url: req.url.clone(),
                    request_id: None,
                    // `data:` has no HTTP response — and
                    // `record_loaded` skips `data:` URLs, so this
                    // is never emitted (M59).
                    version: String::new(),
                })
            }
            Some(Err(_)) => {
                let err = ResourceError::new(&req.url, req.kind, "DecodeFailed");
                self.record(err.clone());
                Err(err)
            }
            None => {
                let err = ResourceError::new(&req.url, req.kind, "UnsupportedScheme");
                self.record(err.clone());
                Err(err)
            }
        }
    }

    /// Content-type gate + byte caps + stats for a fetched response.
    /// The `data:` path does not come through here (its body is
    /// decoded pixels, not the raw bytes).
    fn finish(
        &mut self,
        req: &ResourceRequest,
        resp: HttpResponse,
    ) -> Result<LoadedResource, ResourceError> {
        let media_type = resp.content_type().unwrap_or_default();
        let allowed = match req.kind {
            ResourceKind::Stylesheet => {
                media_type == "text/css" || (media_type.is_empty() && same_origin(&req.url, &req.referrer))
            }
            ResourceKind::Script => {
                SCRIPT_TYPES.contains(&media_type.as_str())
                    || (media_type.is_empty() && same_origin(&req.url, &req.referrer))
            }
            ResourceKind::Image => IMAGE_TYPES.contains(&media_type.as_str()),
        };
        if !allowed {
            let err =
                ResourceError::new(&req.url, req.kind, "BadContentType").with_response(resp);
            self.record(err.clone());
            return Err(err);
        }
        if resp.body.len() > self.max_bytes_per_resource {
            let err = ResourceError::new(&req.url, req.kind, "TooLarge").with_response(resp);
            self.record(err.clone());
            return Err(err);
        }
        if self.bytes_loaded + resp.body.len() > self.max_bytes_total {
            let err = ResourceError::new(&req.url, req.kind, "TooLarge").with_response(resp);
            self.record(err.clone());
            return Err(err);
        }
        self.stats.loaded += 1;
        if resp.from_cache {
            self.stats.from_cache += 1;
        }
        self.stats.bytes_total += resp.body.len();
        self.bytes_loaded += resp.body.len();
        Ok(LoadedResource {
            url: req.url.clone(),
            kind: req.kind,
            bytes: resp.body.len(),
            status: resp.status,
            from_cache: resp.from_cache,
            body: resp.body,
            content_type: media_type,
            headers: resp.headers,
            redirects: resp.redirects,
            final_url: resp.final_url,
            request_id: None,
            version: resp.version,
        })
    }
}

/// Collect subresource requests from the document, in document
/// order: `<link rel="stylesheet">`, classic and module
/// `<script src>`, `<img src>`. Duplicate (URL, kind) pairs are
/// M202: SRI `integrity` metadata verification for
/// `<script>`/`<link>` (same rules as the M201 fetch()
/// check): whitespace-separated `sha256|sha384|sha512-
/// <base64>` tokens, options after `?` ignored, strongest
/// algorithm present wins, empty metadata passes, metadata
/// with no recognized algorithm fails closed.
pub fn verify_integrity(metadata: &str, body: &[u8]) -> bool {
    use sha2::Digest as _;
    if metadata.trim().is_empty() {
        return true;
    }
    let mut best: Option<(u8, Vec<String>)> = None;
    for token in metadata.split_whitespace() {
        let token = token.split('?').next().unwrap_or("");
        let Some((algo, hash)) = token.split_once('-') else {
            continue;
        };
        let strength = match algo.to_ascii_lowercase().as_str() {
            "sha256" => 1,
            "sha384" => 2,
            "sha512" => 3,
            _ => continue,
        };
        match &mut best {
            Some((s, hashes)) if *s == strength => hashes.push(hash.to_string()),
            Some((s, _)) if *s > strength => {}
            _ => best = Some((strength, vec![hash.to_string()])),
        }
    }
    let Some((strength, hashes)) = best else {
        return false;
    };
    let digest: Vec<u8> = match strength {
        1 => sha2::Sha256::digest(body).to_vec(),
        2 => sha2::Sha384::digest(body).to_vec(),
        _ => sha2::Sha512::digest(body).to_vec(),
    };
    let encoded = base64_encode(&digest);
    hashes.iter().any(|h| h == &encoded)
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b[2] & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// fetched once. M213: relative URLs resolve against the
/// document base URL (`<base href>` honored); `<img>` loads the
/// chosen `srcset` candidate (w/x + sizes at `viewport_width`),
/// falling back to `src`. Module scripts are collected as
/// `Script` requests since M10 (their sources are fetched
/// through the same path, MIME gate and caps as classic
/// scripts); non-classic types are not collected.
pub fn collect_resources(
    doc: &Document,
    base_url: &str,
    context_id: &str,
    viewport_width: f32,
    viewport_height: f32,
    device_pixel_ratio: f32,
) -> (Vec<ResourceRequest>, Vec<ResourceError>) {
    let doc_base = document_base_url(doc, base_url);
    let base = parse_url(&doc_base).ok();
    let mut requests = Vec::new();
    let mut errors = Vec::new();
    let mut seen: HashSet<(String, ResourceKind)> = HashSet::new();
    for node in descendants_inclusive(&doc.root) {
        let borrowed = node.borrow();
        if !borrowed.is_element() {
            continue;
        }
        let Some(tag) = borrowed.tag_name().map(|t| t.to_ascii_lowercase()) else {
            continue;
        };
        let (raw, kind, module_credentials): (String, ResourceKind, Option<CredentialsMode>) = match tag.as_str() {
            "link" => {
                let rel = borrowed.get_attribute("rel").unwrap_or("");
                let is_sheet = rel
                    .split_ascii_whitespace()
                    .any(|r| r.eq_ignore_ascii_case("stylesheet"));
                if !is_sheet {
                    continue;
                }
                (borrowed.get_attribute("href").unwrap_or("").to_string(), ResourceKind::Stylesheet, None)
            }
            "script" => {
                let Some(src) = borrowed.get_attribute("src") else {
                    continue;
                };
                if src.is_empty() {
                    continue;
                }
                let type_attr = borrowed.get_attribute("type").unwrap_or("");
                if type_attr.eq_ignore_ascii_case("module") {
                    // M142: a module entry's credentials mode,
                    // from its `crossorigin` attribute — the mode
                    // travels on the request to the batch fetch
                    // (Origin + cookies via the M140 channel) and
                    // to the engine's CORS check after it.
                    (
                        src.to_string(),
                        ResourceKind::Script,
                        Some(credentials_mode_from_crossorigin(
                            borrowed.get_attribute("crossorigin").as_deref(),
                        )),
                    )
                } else if CLASSIC_TYPES
                    .iter()
                    .any(|t| t.eq_ignore_ascii_case(type_attr))
                {
                    (src.to_string(), ResourceKind::Script, None)
                } else {
                    continue;
                }
            }
            "img" => {
                // M213: srcset candidate wins over src; a
                // srcset-only img (no src) is collected too.
                let vp = veyra_css::Viewport::new(viewport_width, viewport_height);
                let Some(src) = img_element_source_url(&node, viewport_width, device_pixel_ratio, &|m| veyra_css::media_query_applies(m, &vp)) else {
                    continue;
                };
                (src, ResourceKind::Image, None)
            }
            // M56: an <input type=image> IS a replaced element
            // with a decoded size — its src is fetched as an
            // image, exactly like an <img>. Missing `type`,
            // any non-image type, or an empty src is not
            // collected (same guards as the img arm); the
            // `javascript:` scheme check below the match covers
            // this arm too. The type value is the RAW attribute
            // here (entity-decoded by the tokenizer), compared
            // case-insensitively.
            "input" => {
                let ty = borrowed.get_attribute("type").unwrap_or("");
                if !ty.eq_ignore_ascii_case("image") {
                    continue;
                }
                let Some(src) = borrowed.get_attribute("src") else {
                    continue;
                };
                if src.is_empty() {
                    continue;
                }
                (src.to_string(), ResourceKind::Image, None)
            }
            _ => continue,
        };
        // M202: element `referrerpolicy` attribute (link/
        // script/img/input-image) overrides the document
        // policy for this request.
        let element_referrer_policy = borrowed
            .get_attribute("referrerpolicy")
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| veyra_core::policy::is_referrer_policy(v));
        drop(borrowed);
        let scheme = raw
            .trim()
            .split(':')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if scheme == "javascript" {
            errors.push(ResourceError::new(raw, kind, "UnsupportedScheme"));
            continue;
        }
        match resolve_url(base.as_ref(), &raw) {
            Ok(url) => {
                if seen.insert((url.clone(), kind)) {
                    requests.push(ResourceRequest {
                        url,
                        kind,
                        referrer: base_url.to_string(),
                        context_id: context_id.to_string(),
                        request_id: None,
                        method: "GET".to_string(),
                        body: None,
                        module_credentials,
                        referrer_policy: element_referrer_policy,
                        top_level: None,
                        headers: Vec::new(),
                    });
                }
            }
            Err(reason) => errors.push(ResourceError::new(raw, kind, reason)),
        }
    }
    (requests, errors)
}

/// Collect `background-image: url(...)` from computed styles, in
/// style-map order. Called after the first style pass (stylesheets
/// must be fetched first, or the URLs are not in the map yet).
/// Duplicate (URL, kind) pairs are dropped. URLs are resolved
/// against the document URL (not the stylesheet URL — a documented
/// M8 simplification).
pub fn collect_background_images(
    styles: &StyleMap,
    base_url: &str,
    context_id: &str,
) -> (Vec<ResourceRequest>, Vec<ResourceError>) {
    let base = parse_url(base_url).ok();
    let mut requests = Vec::new();
    let mut errors = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (_node, style) in &styles.entries {
        let Some(CssValue::Url(raw)) = style.get_str("background-image") else {
            continue;
        };
        if raw.trim().is_empty() {
            continue;
        }
        match resolve_url(base.as_ref(), raw) {
            Ok(url) => {
                if seen.insert(url.clone()) {
                    requests.push(ResourceRequest {
                        url,
                        kind: ResourceKind::Image,
                        referrer: base_url.to_string(),
                        context_id: context_id.to_string(),
                        request_id: None,
                        method: "GET".to_string(),
                        body: None,
                        module_credentials: None,
                        referrer_policy: None,
                        top_level: None,
                        headers: Vec::new(),
                    });
                }
            }
            Err(reason) => errors.push(ResourceError::new(
                raw.clone(),
                ResourceKind::Image,
                reason,
            )),
        }
    }
    (requests, errors)
}

/// Decode a fetched image response into the engine's image cache
/// (shared helper for the engine: MIME gate already passed in
/// `ResourceLoader::finish`).
pub fn decode_loaded_image(
    loaded: &LoadedResource,
    content_type: &str,
) -> Result<Rc<DecodedImage>, ResourceError> {
    decode_image(&loaded.body, content_type).map(Rc::new).map_err(|e| {
        let reason = match e {
            crate::image::DecodeError::TooLarge => "TooLarge",
            crate::image::DecodeError::Unsupported => "DecodeUnsupported",
            crate::image::DecodeError::UnsupportedFormat => "BadContentType",
            crate::image::DecodeError::Invalid => "DecodeFailed",
        };
        ResourceError::new(&loaded.url, ResourceKind::Image, reason)
    })
}

/// Re-export for the engine: decode + cache one fetched image.
/// The entry is keyed by (browser context, URL) (M42): the same
/// URL fetched in two contexts can hold different bytes.
pub fn cache_loaded_image(
    cache: &mut ImageCache,
    context: &str,
    loaded: &LoadedResource,
    content_type: &str,
) -> Result<(), ResourceError> {
    let img = decode_loaded_image(loaded, content_type)?;
    cache.insert(context.to_string(), loaded.url.clone(), img);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    };
    use veyra_html::parse_document;
    use veyra_net::{HttpResponse, NetConfig};

    /// A client that serves canned responses and counts fetches.
    struct CannedClient {
        calls: Arc<AtomicUsize>,
        /// Headers the client was asked to send (M50: proves a
        /// Continue header override reaches the client).
        headers_seen: Arc<Mutex<Vec<(String, String)>>>,
        /// M65: (method, body) pairs `fetch_raw_with_method`
        /// was asked to send — proves `fetch_api` forwards the
        /// JS `fetch()` method + string body to the client.
        methods_seen: Arc<Mutex<Vec<(String, Option<Vec<u8>>)>>>,
        /// M144 item 4: the `FetchCredentials` each
        /// `fetch_raw_with_method` call carried (`None` = the
        /// plain treatment) — proves the M68 auth retry carries
        /// the module entry's credentials mode instead of
        /// dropping it. Recorded in call order: the batch fetch
        /// first, the credential retry second.
        credentials_seen: Arc<Mutex<Vec<Option<FetchCredentials>>>>,
        routes: HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>,
        /// M64: auth-gated routes — URL → (expected
        /// `Authorization` value, success response). A request
        /// WITHOUT the expected header falls through to the
        /// plain `routes` entry (the 401); a request WITH it
        /// (the credential retry) gets the success response.
        auth: HashMap<String, (String, (u16, Vec<(String, String)>, Vec<u8>))>,
        /// M68: Digest-gated routes — URL → success response.
        /// ANY `Authorization: Digest ...` header unlocks it
        /// (the cnonce is random per attempt, so no exact
        /// header can be pinned here). The header's
        /// CORRECTNESS is proven by the real-server engine
        /// tests (TestServer recomputes the response); this
        /// canned path proves the retry plumbing: a Digest
        /// header is sent and the resource resolves.
        digest_auth: HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>,
        config: NetConfig,
    }

    impl CannedClient {
        fn new(routes: HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>) -> Self {
            CannedClient {
                calls: Arc::new(AtomicUsize::new(0)),
                headers_seen: Arc::new(Mutex::new(Vec::new())),
                methods_seen: Arc::new(Mutex::new(Vec::new())),
                credentials_seen: Arc::new(Mutex::new(Vec::new())),
                routes,
                auth: HashMap::new(),
                digest_auth: HashMap::new(),
                config: NetConfig::default(),
            }
        }

        fn with_auth(
            routes: HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>,
            auth: HashMap<String, (String, (u16, Vec<(String, String)>, Vec<u8>))>,
        ) -> Self {
            CannedClient {
                calls: Arc::new(AtomicUsize::new(0)),
                headers_seen: Arc::new(Mutex::new(Vec::new())),
                methods_seen: Arc::new(Mutex::new(Vec::new())),
                credentials_seen: Arc::new(Mutex::new(Vec::new())),
                routes,
                auth,
                digest_auth: HashMap::new(),
                config: NetConfig::default(),
            }
        }

        fn with_digest_auth(
            routes: HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>,
            digest_auth: HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>,
        ) -> Self {
            CannedClient {
                calls: Arc::new(AtomicUsize::new(0)),
                headers_seen: Arc::new(Mutex::new(Vec::new())),
                methods_seen: Arc::new(Mutex::new(Vec::new())),
                credentials_seen: Arc::new(Mutex::new(Vec::new())),
                routes,
                auth: HashMap::new(),
                digest_auth,
                config: NetConfig::default(),
            }
        }
    }

    impl HttpClient for CannedClient {
        fn fetch(&mut self, _context: &str, url: &str) -> Result<HttpResponse, NetError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match self.routes.get(url) {
                Some((status, headers, body)) => Ok(HttpResponse {
                    status: *status,
                    headers: headers.clone(),
                    body: body.clone(),
                    final_url: url.to_string(),
                    from_cache: false,
                    // Canned test client: no transport,
                    // conventional version.
                    version: "http/1.1".to_string(),
                    redirects: vec![],
                }),
                None => Err(NetError::HttpStatus(404)),
            }
        }

        fn fetch_no_cache(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
            self.fetch(context, url)
        }

        fn fetch_raw_with_headers(
            &mut self,
            context: &str,
            url: &str,
            headers: &[(String, String)],
        ) -> Result<HttpResponse, NetError> {
            self.headers_seen
                .lock()
                .unwrap()
                .extend(headers.iter().cloned());
            // M64: the credential retry — the expected
            // `Authorization` header unlocks the success
            // response for an auth-gated route.
            if let Some((expected, (status, resp_headers, body))) = self.auth.get(url) {
                if headers.iter().any(|(k, v)| {
                    k.eq_ignore_ascii_case("authorization") && v == expected
                }) {
                    self.calls.fetch_add(1, Ordering::SeqCst);
                    return Ok(HttpResponse {
                        status: *status,
                        headers: resp_headers.clone(),
                        body: body.clone(),
                        final_url: url.to_string(),
                        from_cache: false,
                        version: "http/1.1".to_string(),
                        redirects: vec![],
                    });
                }
            }
            // M68: the Digest retry — any `Authorization:
            // Digest ...` header unlocks the success
            // response (see the `digest_auth` field: the
            // cnonce is random, so no exact header can be
            // pinned; correctness is proven server-side).
            if let Some((status, resp_headers, body)) = self.digest_auth.get(url) {
                if headers.iter().any(|(k, v)| {
                    k.eq_ignore_ascii_case("authorization")
                        && v.trim_start().starts_with("Digest ")
                }) {
                    self.calls.fetch_add(1, Ordering::SeqCst);
                    return Ok(HttpResponse {
                        status: *status,
                        headers: resp_headers.clone(),
                        body: body.clone(),
                        final_url: url.to_string(),
                        from_cache: false,
                        version: "http/1.1".to_string(),
                        redirects: vec![],
                    });
                }
            }
            self.fetch(context, url)
        }

        fn fetch_raw_with_headers_no_cache(
            &mut self,
            context: &str,
            url: &str,
            headers: &[(String, String)],
        ) -> Result<HttpResponse, NetError> {
            self.fetch_raw_with_headers(context, url, headers)
        }

        /// M65: record the method + body, then serve. A plain
        /// GET delegates to `fetch_raw_with_headers` (keeps the
        /// M64 auth-retry path); anything else is served from
        /// the routes directly — the canned client has no
        /// transport, so "serving" a POST means returning the
        /// route's response, which is all `fetch_api` needs.
        /// M140: the credentials channel is ignored here (the
        /// canned client has no cookie jar) — but M144 item 4
        /// RECORDS it in `credentials_seen`, so a test can prove
        /// the caller passed the mode instead of dropping it.
        fn fetch_raw_with_method(
            &mut self,
            context: &str,
            url: &str,
            method: &str,
            headers: &[(String, String)],
            body: Option<&[u8]>,
            credentials: Option<FetchCredentials>,
        ) -> Result<HttpResponse, NetError> {
            self.credentials_seen
                .lock()
                .unwrap()
                .push(credentials.clone());
            self.methods_seen
                .lock()
                .unwrap()
                .push((method.to_string(), body.map(|b| b.to_vec())));
            if method.eq_ignore_ascii_case("get") && body.is_none() {
                return self.fetch_raw_with_headers(context, url, headers);
            }
            self.calls.fetch_add(1, Ordering::SeqCst);
            match self.routes.get(url) {
                Some((status, resp_headers, resp_body)) => Ok(HttpResponse {
                    status: *status,
                    headers: resp_headers.clone(),
                    body: resp_body.clone(),
                    final_url: url.to_string(),
                    from_cache: false,
                    version: "http/1.1".to_string(),
                    redirects: vec![],
                }),
                None => Err(NetError::HttpStatus(404)),
            }
        }

        fn fetch_raw(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
            self.fetch(context, url)
        }

        fn config(&self) -> &NetConfig {
            &self.config
        }

        fn cache_stats(&self) -> (usize, usize) {
            (0, 0)
        }

        fn cookie_count(&self) -> usize {
            0
        }
    }

    fn client_with(
        routes: HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>,
    ) -> (
        CannedClient,
        Arc<AtomicUsize>,
        Arc<Mutex<Vec<(String, String)>>>,
    ) {
        let client = CannedClient::new(routes);
        let calls = client.calls.clone();
        let headers = client.headers_seen.clone();
        (client, calls, headers)
    }

    fn loader_with(
        routes: HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>,
    ) -> (ResourceLoader, Arc<AtomicUsize>) {
        let (client, calls, _) = client_with(routes);
        let shared: Rc<RefCell<Box<dyn HttpClient>>> =
            Rc::new(RefCell::new(Box::new(client)));
        (ResourceLoader::new(shared), calls)
    }

    /// Like `loader_with`, plus the headers the client was asked
    /// to send (M50: Continue header overrides).
    fn loader_with_headers(
        routes: HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>,
    ) -> (
        ResourceLoader,
        Arc<AtomicUsize>,
        Arc<Mutex<Vec<(String, String)>>>,
    ) {
        let (client, calls, headers) = client_with(routes);
        let shared: Rc<RefCell<Box<dyn HttpClient>>> =
            Rc::new(RefCell::new(Box::new(client)));
        (ResourceLoader::new(shared), calls, headers)
    }

    /// Like `loader_with_headers`, plus auth-gated routes (M64).
    fn loader_with_auth(
        routes: HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>,
        auth: HashMap<String, (String, (u16, Vec<(String, String)>, Vec<u8>))>,
    ) -> (
        ResourceLoader,
        Arc<AtomicUsize>,
        Arc<Mutex<Vec<(String, String)>>>,
    ) {
        let client = CannedClient::with_auth(routes, auth);
        let calls = client.calls.clone();
        let headers = client.headers_seen.clone();
        let shared: Rc<RefCell<Box<dyn HttpClient>>> =
            Rc::new(RefCell::new(Box::new(client)));
        (ResourceLoader::new(shared), calls, headers)
    }

    /// Like `loader_with_auth`, plus the `FetchCredentials` each
    /// `fetch_raw_with_method` call carried (M144 item 4).
    fn loader_with_auth_credentials(
        routes: HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>,
        auth: HashMap<String, (String, (u16, Vec<(String, String)>, Vec<u8>))>,
    ) -> (
        ResourceLoader,
        Arc<AtomicUsize>,
        Arc<Mutex<Vec<(String, String)>>>,
        Arc<Mutex<Vec<Option<FetchCredentials>>>>,
    ) {
        let client = CannedClient::with_auth(routes, auth);
        let calls = client.calls.clone();
        let headers = client.headers_seen.clone();
        let credentials = client.credentials_seen.clone();
        let shared: Rc<RefCell<Box<dyn HttpClient>>> =
            Rc::new(RefCell::new(Box::new(client)));
        (ResourceLoader::new(shared), calls, headers, credentials)
    }

    /// Like `loader_with`, plus the (method, body) pairs the
    /// client was asked to send (M65: `fetch_api` POST).
    fn loader_with_digest_auth(
        routes: HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>,
        digest_auth: HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>,
    ) -> (
        ResourceLoader,
        Arc<AtomicUsize>,
        Arc<Mutex<Vec<(String, String)>>>,
    ) {
        let client = CannedClient::with_digest_auth(routes, digest_auth);
        let calls = client.calls.clone();
        let headers = client.headers_seen.clone();
        let shared: Rc<RefCell<Box<dyn HttpClient>>> =
            Rc::new(RefCell::new(Box::new(client)));
        (ResourceLoader::new(shared), calls, headers)
    }

    fn loader_with_methods(
        routes: HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>,
    ) -> (ResourceLoader, Arc<Mutex<Vec<(String, Option<Vec<u8>>)>>>) {
        let client = CannedClient::new(routes);
        let methods = client.methods_seen.clone();
        let shared: Rc<RefCell<Box<dyn HttpClient>>> =
            Rc::new(RefCell::new(Box::new(client)));
        (ResourceLoader::new(shared), methods)
    }

    fn ct(kind: &str) -> Vec<(String, String)> {
        vec![("content-type".to_string(), kind.to_string())]
    }

    fn req(url: &str, kind: ResourceKind) -> ResourceRequest {
        ResourceRequest {
            url: url.to_string(),
            kind,
            referrer: "http://example.com/page.html".to_string(),
            context_id: "default".to_string(),
            request_id: None,
            method: "GET".to_string(),
            body: None,
            module_credentials: None,
            referrer_policy: None,
            top_level: None,
            headers: Vec::new(),
        }
    }

    #[test]
    fn collect_document_order_and_dedupe() {
        let doc = parse_document(
            r#"<html><head>
            <link rel="stylesheet" href="/a.css">
            <script src="/a.js"></script>
            <link rel="stylesheet" href="/a.css">
            <script src="/b.js" defer></script>
            </head><body>
            <img src="/i.png"><img src="/i.png">
            <img src="javascript:alert(1)">
            <a href="/x.css">not a resource</a>
            </body></html>"#,
        )
        .document;
        let (reqs, errs) = collect_resources(&doc, "http://example.com/dir/page.html", "default", 800.0, 600.0, 1.0);
        let urls: Vec<&str> = reqs.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "http://example.com/a.css",
                "http://example.com/a.js",
                "http://example.com/b.js",
                "http://example.com/i.png",
            ]
        );
        assert_eq!(reqs[0].kind, ResourceKind::Stylesheet);
        assert_eq!(reqs[1].kind, ResourceKind::Script);
        assert_eq!(reqs[3].kind, ResourceKind::Image);
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].reason, "UnsupportedScheme");
    }

    #[test]
    fn collect_image_inputs_as_images() {
        let doc = parse_document(
            r#"<html><body>
            <input type="image" src="/a.png">
            <input TYPE="IMAGE" src="/b.png">
            <input type="text" src="/c.png">
            <input src="/d.png">
            <input type="image" src="">
            <input type="image" src="javascript:alert(1)">
            <img src="/a.png">
            <input type="image" src="/a.png">
            </body></html>"#,
        )
        .document;
        let (reqs, errs) = collect_resources(&doc, "http://example.com/dir/page.html", "default", 800.0, 600.0, 1.0);
        let urls: Vec<&str> = reqs.iter().map(|r| r.url.as_str()).collect();
        // /a.png once (img + two inputs share one URL — dedup by
        // (URL, kind)), /b.png once (TYPE is case-insensitive).
        // type=text, missing type, empty src: not collected.
        assert_eq!(
            urls,
            [
                "http://example.com/a.png",
                "http://example.com/b.png",
            ]
        );
        assert!(reqs.iter().all(|r| r.kind == ResourceKind::Image));
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].reason, "UnsupportedScheme");
    }

    #[test]
    fn collect_resolves_relative_dotdot_and_query() {
        let doc = parse_document(
            r#"<html><head><link rel="stylesheet" href="../css/s.css?v=2"></head><body></body></html>"#,
        )
        .document;
        let (reqs, _) = collect_resources(&doc, "http://example.com/a/b/page.html", "default", 800.0, 600.0, 1.0);
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].url, "http://example.com/a/css/s.css?v=2");
    }

    #[test]
    fn collect_includes_modules_but_not_nonclassic_types() {
        let doc = parse_document(
            r#"<html><head>
            <script src="/m.js" type="module"></script>
            <script src="/j.js" type="application/json"></script>
            <script src="/ok.js" type="text/javascript"></script>
            </head><body></body></html>"#,
        )
        .document;
        let (reqs, _) = collect_resources(&doc, "http://example.com/", "default", 800.0, 600.0, 1.0);
        // M10: module scripts are fetched like classic scripts.
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].url, "http://example.com/m.js");
        assert_eq!(reqs[0].kind, ResourceKind::Script);
        assert_eq!(reqs[1].url, "http://example.com/ok.js");
    }

    #[test]
    fn content_type_gate() {
        let mut routes = HashMap::new();
        routes.insert(
            "http://example.com/s.css".to_string(),
            (200, ct("text/html"), b"div{}".to_vec()),
        );
        routes.insert(
            "http://example.com/ok.css".to_string(),
            (200, ct("text/css"), b"div{color:red}".to_vec()),
        );
        routes.insert(
            "http://example.com/a.js".to_string(),
            (200, ct("text/html"), b"1".to_vec()),
        );
        routes.insert(
            "http://example.com/b.js".to_string(),
            (200, ct("application/javascript"), b"2".to_vec()),
        );
        routes.insert(
            "http://example.com/i.png".to_string(),
            (200, ct("text/html"), b"xx".to_vec()),
        );
        let (mut loader, _) = loader_with(routes);
        assert_eq!(
            loader.fetch(&req("http://example.com/s.css", ResourceKind::Stylesheet)).unwrap_err().reason,
            "BadContentType"
        );
        assert!(loader
            .fetch(&req("http://example.com/ok.css", ResourceKind::Stylesheet))
            .is_ok());
        assert_eq!(
            loader.fetch(&req("http://example.com/a.js", ResourceKind::Script)).unwrap_err().reason,
            "BadContentType"
        );
        assert!(loader
            .fetch(&req("http://example.com/b.js", ResourceKind::Script))
            .is_ok());
        assert_eq!(
            loader.fetch(&req("http://example.com/i.png", ResourceKind::Image)).unwrap_err().reason,
            "BadContentType"
        );
        assert_eq!(loader.stats().failed, 3);
        assert_eq!(loader.stats().loaded, 2);
    }

    #[test]
    fn empty_content_type_same_origin_only() {
        let mut routes = HashMap::new();
        routes.insert(
            "http://example.com/same.css".to_string(),
            (200, vec![], b"div{}".to_vec()),
        );
        routes.insert(
            "http://other.com/x.css".to_string(),
            (200, vec![], b"div{}".to_vec()),
        );
        let (mut loader, _) = loader_with(routes);
        assert!(loader
            .fetch(&req("http://example.com/same.css", ResourceKind::Stylesheet))
            .is_ok());
        assert_eq!(
            loader
                .fetch(&req("http://other.com/x.css", ResourceKind::Stylesheet))
                .unwrap_err()
                .reason,
            "BadContentType"
        );
    }

    #[test]
    fn errors_recorded_and_page_continues() {
        let routes = HashMap::new(); // everything 404s
        let (mut loader, calls) = loader_with(routes);
        let err = loader
            .fetch(&req("http://example.com/no.css", ResourceKind::Stylesheet))
            .unwrap_err();
        assert_eq!(err.reason, "HttpStatus(404)");
        assert_eq!(loader.stats().failed, 1);
        assert_eq!(loader.errors().len(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // A later fetch still works (loader is not poisoned).
        let mut routes2 = HashMap::new();
        routes2.insert(
            "http://example.com/ok.css".to_string(),
            (200, ct("text/css"), b"div{}".to_vec()),
        );
        let (mut loader2, _) = loader_with(routes2);
        assert!(loader2
            .fetch(&req("http://example.com/ok.css", ResourceKind::Stylesheet))
            .is_ok());
    }

    #[test]
    fn caps_enforced() {
        let mut routes = HashMap::new();
        for i in 0..5 {
            routes.insert(
                format!("http://example.com/{i}.css"),
                (200, ct("text/css"), b"div{}".to_vec()),
            );
        }
        let (mut loader, _) = loader_with(routes);
        loader.set_max_resources(2);
        for i in 0..3 {
            let _ = loader.fetch(&req(
                &format!("http://example.com/{i}.css"),
                ResourceKind::Stylesheet,
            ));
        }
        assert_eq!(loader.stats().loaded, 2);
        assert_eq!(loader.errors().last().unwrap().reason, "TooManyResources");

        let mut routes2 = HashMap::new();
        routes2.insert(
            "http://example.com/big.css".to_string(),
            (200, ct("text/css"), vec![b'x'; 100]),
        );
        let (mut loader2, _) = loader_with(routes2);
        loader2.set_max_bytes_per_resource(10);
        assert_eq!(
            loader2
                .fetch(&req("http://example.com/big.css", ResourceKind::Stylesheet))
                .unwrap_err()
                .reason,
            "TooLarge"
        );
        let (mut loader3, _) = loader_with({
            let mut r = HashMap::new();
            r.insert(
                "http://example.com/a.css".to_string(),
                (200, ct("text/css"), vec![b'x'; 60]),
            );
            r.insert(
                "http://example.com/b.css".to_string(),
                (200, ct("text/css"), vec![b'x'; 60]),
            );
            r
        });
        loader3.set_max_bytes_total(100);
        assert!(loader3
            .fetch(&req("http://example.com/a.css", ResourceKind::Stylesheet))
            .is_ok());
        assert_eq!(
            loader3
                .fetch(&req("http://example.com/b.css", ResourceKind::Stylesheet))
                .unwrap_err()
                .reason,
            "TooLarge"
        );
    }

    #[test]
    fn same_origin_cases() {
        assert!(same_origin("http://example.com/a", "http://example.com:80/b"));
        assert!(same_origin("https://example.com/a", "https://example.com:443/b"));
        assert!(!same_origin("http://example.com/a", "https://example.com/b"));
        assert!(!same_origin("http://example.com/a", "http://other.com/b"));
        assert!(!same_origin("http://example.com:81/a", "http://example.com/b"));
        assert!(!same_origin("not a url", "http://example.com/b"));
    }

    #[test]
    fn collect_background_images_from_style_map() {
        use veyra_style::{
            collect_author_stylesheets, StyleEngine, user_agent_stylesheet,
        };
        let doc = parse_document(
            r#"<html><head><style>.bg{background-image:url(/bg.png)}</style></head>
            <body><div class="bg"></div><div style="background-image:url(inline.png)"></div></body></html>"#,
        )
        .document;
        let mut engine = StyleEngine::new();
        let (author_sheets, _) = collect_author_stylesheets(&doc);
        let mut sheets = vec![(user_agent_stylesheet(), veyra_style::Origin::UserAgent)];
        for sheet in author_sheets {
            sheets.push((sheet, veyra_style::Origin::Author));
        }
        engine.stylesheets = sheets;
        let map = engine.compute(&doc);
        let (reqs, errs) = collect_background_images(&map, "http://example.com/dir/page.html", "default");
        assert!(errs.is_empty());
        let urls: Vec<&str> = reqs.iter().map(|r| r.url.as_str()).collect();
        assert!(urls.contains(&"http://example.com/bg.png"), "{urls:?}");
        assert!(urls.contains(&"http://example.com/dir/inline.png"), "{urls:?}");
        assert!(reqs.iter().all(|r| r.kind == ResourceKind::Image));
    }

    #[test]
    fn fetch_many_returns_input_order_and_records_errors_in_order() {
        let mut routes = HashMap::new();
        routes.insert(
            "http://example.com/a.css".to_string(),
            (200, ct("text/css"), b"div{}".to_vec()),
        );
        routes.insert(
            "http://example.com/gone.css".to_string(),
            (404, ct("text/css"), b"nope".to_vec()),
        );
        routes.insert(
            "http://example.com/a.js".to_string(),
            (200, ct("text/javascript"), b"1".to_vec()),
        );
        let (mut loader, calls) = loader_with(routes);
        // 1x1 transparent PNG, data: URL (decodes inline).
        let data_png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let reqs = vec![
            req("http://example.com/gone.css", ResourceKind::Stylesheet),
            req("http://example.com/a.css", ResourceKind::Stylesheet),
            ResourceRequest {
                url: data_png.to_string(),
                kind: ResourceKind::Image,
                referrer: "http://example.com/page.html".to_string(),
                context_id: "default".to_string(),
                request_id: None,
                method: "GET".to_string(),
                body: None,
                module_credentials: None,
                referrer_policy: None,
                top_level: None,
                headers: Vec::new(),
            },
            req("http://example.com/a.js", ResourceKind::Script),
            req("ftp://example.com/x.css", ResourceKind::Stylesheet),
            req("http://example.com/missing.png", ResourceKind::Image),
        ];
        let results = loader.fetch_many(&reqs);
        assert_eq!(results.len(), 6);
        // Results in input order: Ok, Ok, Ok(data:), Ok, Err, Err.
        assert!(results[0].is_err(), "gone.css 404: {:?}", results[0]);
        assert!(results[1].is_ok());
        assert!(results[2].is_ok(), "data: png decodes inline: {:?}", results[2]);
        assert!(results[3].is_ok());
        assert!(results[4].is_err(), "ftp: refused: {:?}", results[4]);
        assert!(results[5].is_err(), "missing.png 404: {:?}", results[5]);
        // A 404 RESPONSE (not a transport error) carries the
        // response — the Phase 3 status check, not finish().
        let gone = results[0].as_ref().unwrap_err();
        assert_eq!(gone.reason, "HttpStatus(404)");
        assert_eq!(gone.http_response.as_ref().unwrap().status, 404);
        // A transport failure carries the NetError per resource.
        let missing = results[5].as_ref().unwrap_err();
        assert_eq!(missing.reason, "HttpStatus(404)");
        assert_eq!(
            missing.net_error,
            Some(NetError::HttpStatus(404)),
            "per-result net error, not the shared last_net_error"
        );
        // Errors recorded in INPUT order, not phase order: the
        // Phase-3 error at index 0 precedes the Phase-1 error
        // at index 4.
        let reasons: Vec<&str> = loader.errors().iter().map(|e| e.reason.as_str()).collect();
        assert_eq!(
            reasons,
            ["HttpStatus(404)", "UnsupportedScheme", "HttpStatus(404)"],
            "errors in input order: {reasons:?}"
        );
        assert_eq!(loader.stats().requested, 6);
        assert_eq!(loader.stats().loaded, 3);
        assert_eq!(loader.stats().failed, 3);
        // Only the 4 http(s) requests reached the client.
        assert_eq!(calls.load(Ordering::SeqCst), 4);
    }

    /// M50 Gate 0: the hook's three decisions, applied by the
    /// loader. Continue re-heads the real fetch; Fulfill serves
    /// bytes without touching the client; Fail aborts; a Fulfill
    /// with the wrong MIME is still rejected by `finish()`; a
    /// `data:` URL is never consulted; pre-minted request ids ride
    /// through to the outcomes.
    #[test]
    fn fetch_many_with_hook_applies_continue_fulfill_fail() {
        let mut routes = HashMap::new();
        routes.insert(
            "http://example.com/a.css".to_string(),
            (200, ct("text/css"), b"div{}".to_vec()),
        );
        routes.insert(
            "http://example.com/b.js".to_string(),
            (200, ct("text/javascript"), b"real-b();".to_vec()),
        );
        let (mut loader, calls, headers_seen) = loader_with_headers(routes);
        let data_png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let hook_calls = Arc::new(AtomicUsize::new(0));
        let hook_calls2 = hook_calls.clone();
        let mut hook: InterceptionHook = Box::new(move |q| {
            hook_calls2.fetch_add(1, Ordering::SeqCst);
            if q.url.ends_with("/a.css") {
                InterceptDecision::Continue {
                    url: None,
                    method: None,
                    headers: Some(vec![("x-test".to_string(), "1".to_string())]),
                    post_data: None,
                }
            } else if q.url.ends_with("/b.js") {
                InterceptDecision::Fulfill {
                    status: 200,
                    headers: vec![("content-type".to_string(), "text/javascript".to_string())],
                    body: b"window.__b = 1;".to_vec(),
                }
            } else if q.url.ends_with("/c.js") {
                InterceptDecision::Fail {
                    error_reason: "Aborted".to_string(),
                }
            } else {
                // d.js: fulfilled with the WRONG mime — finish()
                // must reject it (fulfill is data, not a bypass).
                InterceptDecision::Fulfill {
                    status: 200,
                    headers: vec![("content-type".to_string(), "text/html".to_string())],
                    body: b"nope".to_vec(),
                }
            }
        });
        let mut req_a = req("http://example.com/a.css", ResourceKind::Stylesheet);
        req_a.request_id = Some("req-1".to_string());
        let mut req_b = req("http://example.com/b.js", ResourceKind::Script);
        req_b.request_id = Some("req-2".to_string());
        let mut req_c = req("http://example.com/c.js", ResourceKind::Script);
        req_c.request_id = Some("req-3".to_string());
        let mut req_d = req("http://example.com/d.js", ResourceKind::Script);
        req_d.request_id = Some("req-4".to_string());
        let req_data = ResourceRequest {
            url: data_png.to_string(),
            kind: ResourceKind::Image,
            referrer: "http://example.com/page.html".to_string(),
            context_id: "default".to_string(),
            request_id: Some("req-5".to_string()),
            method: "GET".to_string(),
            body: None,
            module_credentials: None,
            referrer_policy: None,
            top_level: None,
            headers: Vec::new(),
        };
        let results = loader.fetch_many_with_hook(
            &[req_a, req_b, req_c, req_d, req_data],
            Some(&mut hook),
            false,
        );
        assert_eq!(results.len(), 5);
        // M61: the hook is consulted once per PHASE per
        // fetchable request — request + response — never for
        // the data: URL, and never at response phase for the
        // request-phase Fail (no response exists): a.css 2 +
        // b.js 2 + c.js 1 + d.js 2 = 7.
        assert_eq!(hook_calls.load(Ordering::SeqCst), 7);
        // Only the continued request reached the client.
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // The override header reached the client.
        let seen = headers_seen.lock().unwrap();
        assert!(
            seen.iter().any(|(n, v)| n == "x-test" && v == "1"),
            "override header not sent: {seen:?}"
        );
        drop(seen);
        // Continue: the canned body, id carried through.
        let a = results[0].as_ref().unwrap();
        assert_eq!(a.body, b"div{}".to_vec());
        assert_eq!(a.request_id.as_deref(), Some("req-1"));
        // Fulfill: the hooked body, NOT the canned one, and the
        // client never saw b.js (calls == 1 proves it).
        let b = results[1].as_ref().unwrap();
        assert_eq!(b.body, b"window.__b = 1;".to_vec());
        assert_eq!(b.request_id.as_deref(), Some("req-2"));
        // Fail: Aborted, with the NetError attached.
        let c = results[2].as_ref().unwrap_err();
        assert_eq!(c.reason, "Aborted");
        assert_eq!(c.net_error, Some(NetError::Aborted));
        assert_eq!(c.request_id.as_deref(), Some("req-3"));
        // Fulfill with the wrong MIME: rejected by finish().
        let d = results[3].as_ref().unwrap_err();
        assert_eq!(d.reason, "BadContentType");
        assert_eq!(d.request_id.as_deref(), Some("req-4"));
        // data: inlined without a hook consultation; the loader
        // never assigns it the engine's pre-minted id.
        let data = results[4].as_ref().unwrap();
        assert_eq!(data.request_id, None);
    }

    /// M61: the response-phase consult — one hook, consulted
    /// twice. The request phase continues everything plain;
    /// the response phase overrides the status (a.css 200 →
    /// 404: the stylesheet is NOT loaded), replaces the
    /// headers wholesale (b.js gets `text/html`: finish()
    /// rejects it — the replace is total, not a merge), fails
    /// (c.js), fulfills (d.js), and rescues a 404 (e.css 404
    /// → 200: a 404 IS a response, consulted like any other).
    #[test]
    fn fetch_many_with_hook_response_phase_decisions() {
        let mut routes = HashMap::new();
        routes.insert(
            "http://example.com/a.css".to_string(),
            (200, ct("text/css"), b"div{}".to_vec()),
        );
        routes.insert(
            "http://example.com/b.js".to_string(),
            (200, ct("text/javascript"), b"real-b();".to_vec()),
        );
        routes.insert(
            "http://example.com/c.js".to_string(),
            (200, ct("text/javascript"), b"real-c();".to_vec()),
        );
        routes.insert(
            "http://example.com/d.js".to_string(),
            (200, ct("text/javascript"), b"real-d();".to_vec()),
        );
        routes.insert(
            "http://example.com/e.css".to_string(),
            (404, ct("text/css"), b"nope".to_vec()),
        );
        let (mut loader, _) = loader_with(routes);
        let request_calls = Arc::new(AtomicUsize::new(0));
        let response_calls = Arc::new(AtomicUsize::new(0));
        let request_calls2 = request_calls.clone();
        let response_calls2 = response_calls.clone();
        let mut hook: InterceptionHook = Box::new(move |q| {
            match q.phase {
                InterceptPhase::Request => {
                    request_calls2.fetch_add(1, Ordering::SeqCst);
                    assert!(q.response.is_none(), "no payload at request phase");
                    InterceptDecision::cont()
                }
                InterceptPhase::Response => {
                    response_calls2.fetch_add(1, Ordering::SeqCst);
                    let resp = q
                        .response
                        .as_ref()
                        .expect("response payload at response phase");
                    if q.url.ends_with("/a.css") {
                        assert_eq!(resp.status, 200);
                        assert!(
                            resp.headers
                                .iter()
                                .any(|(n, v)| n == "content-type" && v == "text/css"),
                            "a.css payload headers: {:?}",
                            resp.headers
                        );
                        InterceptDecision::ContinueResponse {
                            status: Some(404),
                            headers: None,
                        }
                    } else if q.url.ends_with("/b.js") {
                        InterceptDecision::ContinueResponse {
                            status: None,
                            headers: Some(vec![(
                                "content-type".to_string(),
                                "text/html".to_string(),
                            )]),
                        }
                    } else if q.url.ends_with("/c.js") {
                        InterceptDecision::Fail {
                            error_reason: "Aborted".to_string(),
                        }
                    } else if q.url.ends_with("/d.js") {
                        InterceptDecision::Fulfill {
                            status: 200,
                            headers: vec![(
                                "content-type".to_string(),
                                "text/javascript".to_string(),
                            )],
                            body: b"hooked();".to_vec(),
                        }
                    } else {
                        // e.css: served 404, rescued to 200.
                        assert_eq!(resp.status, 404, "e.css payload status");
                        InterceptDecision::ContinueResponse {
                            status: Some(200),
                            headers: None,
                        }
                    }
                }
                // M64: no 401 in this fixture — the Auth phase
                // never fires here; the arm exists only for
                // exhaustiveness.
                InterceptPhase::Auth => InterceptDecision::cont(),
            }
        });
        let reqs: Vec<ResourceRequest> = [
            "http://example.com/a.css",
            "http://example.com/b.js",
            "http://example.com/c.js",
            "http://example.com/d.js",
            "http://example.com/e.css",
        ]
        .iter()
        .enumerate()
        .map(|(i, url)| {
            let kind = if url.ends_with(".css") {
                ResourceKind::Stylesheet
            } else {
                ResourceKind::Script
            };
            let mut r = req(url, kind);
            r.request_id = Some(format!("req-{}", i + 1));
            r
        })
        .collect();
        let results = loader.fetch_many_with_hook(&reqs, Some(&mut hook), false);
        assert_eq!(results.len(), 5);
        // Every request consulted at both phases (all five
        // produced a response).
        assert_eq!(request_calls.load(Ordering::SeqCst), 5);
        assert_eq!(response_calls.load(Ordering::SeqCst), 5);
        // a.css: 404 override — the >= 400 arm, not finish().
        let a = results[0].as_ref().unwrap_err();
        assert_eq!(a.reason, "HttpStatus(404)", "a.css: {a:?}");
        assert_eq!(a.request_id.as_deref(), Some("req-1"));
        // b.js: headers REPLACED (content-type now text/html)
        // — finish() rejects the script, proving the replace
        // is total, not a same-name merge.
        let b = results[1].as_ref().unwrap_err();
        assert_eq!(b.reason, "BadContentType", "b.js: {b:?}");
        // c.js: response-phase Fail.
        let c = results[2].as_ref().unwrap_err();
        assert_eq!(c.reason, "Aborted");
        assert_eq!(c.net_error, Some(NetError::Aborted));
        // d.js: response-phase Fulfill.
        let d = results[3].as_ref().unwrap();
        assert_eq!(d.body, b"hooked();".to_vec());
        // e.css: 404 rescued to 200.
        let e = results[4].as_ref().unwrap();
        assert_eq!(e.body, b"nope".to_vec());
        assert_eq!(e.status, 200);
    }

    /// M61: a `ContinueResponse` arriving at the REQUEST phase
    /// is a programming error (the dispatch layer rejects the
    /// command there) — the loader refuses it honestly instead
    /// of silently continuing.
    #[test]
    fn fetch_many_with_hook_continue_response_at_request_phase_is_refused() {
        let mut routes = HashMap::new();
        routes.insert(
            "http://example.com/a.css".to_string(),
            (200, ct("text/css"), b"div{}".to_vec()),
        );
        let (mut loader, _) = loader_with(routes);
        let mut hook: InterceptionHook = Box::new(move |q| match q.phase {
            InterceptPhase::Request => InterceptDecision::ContinueResponse {
                status: Some(200),
                headers: None,
            },
            InterceptPhase::Response => InterceptDecision::cont(),
            // M64: the Auth phase is not exercised here.
            InterceptPhase::Auth => InterceptDecision::cont(),
        });
        let results =
            loader.fetch_many_with_hook(&[req("http://example.com/a.css", ResourceKind::Stylesheet)], Some(&mut hook), false);
        let err = results[0].as_ref().unwrap_err();
        assert_eq!(
            err.net_error,
            Some(NetError::Io(
                "continueResponse is only valid at the response phase".to_string()
            )),
            "err: {err:?}"
        );
    }

    /// M64: a `ContinueWithAuth` arriving at the REQUEST phase
    /// is a programming error (the dispatch layer rejects the
    /// command there) — the loader refuses it honestly instead
    /// of silently continuing.
    #[test]
    fn fetch_many_with_hook_continue_with_auth_at_request_phase_is_refused() {
        let mut routes = HashMap::new();
        routes.insert(
            "http://example.com/a.css".to_string(),
            (200, ct("text/css"), b"div{}".to_vec()),
        );
        let (mut loader, _) = loader_with(routes);
        let mut hook: InterceptionHook = Box::new(move |q| match q.phase {
            InterceptPhase::Request => InterceptDecision::ContinueWithAuth {
                credentials: Some(("user".to_string(), "pass".to_string())),
            },
            InterceptPhase::Response => InterceptDecision::cont(),
            InterceptPhase::Auth => InterceptDecision::cont(),
        });
        let results = loader.fetch_many_with_hook(
            &[req("http://example.com/a.css", ResourceKind::Stylesheet)],
            Some(&mut hook),
            false,
        );
        let err = results[0].as_ref().unwrap_err();
        assert_eq!(
            err.net_error,
            Some(NetError::Io(
                "continueWithAuth is only valid at the auth phase".to_string()
            )),
            "err: {err:?}"
        );
    }

    /// M64: a subresource 401 with a Basic challenge pauses at
    /// the Auth phase; `provideCredentials` retries with the
    /// `Authorization` header and the retried 200 is the
    /// response that loads.
    #[test]
    fn fetch_many_with_hook_auth_retry_resolves_script() {
        let mut routes = HashMap::new();
        routes.insert(
            "http://example.com/a.js".to_string(),
            (
                401,
                vec![
                    ("content-type".to_string(), "text/javascript".to_string()),
                    (
                        "www-authenticate".to_string(),
                        "Basic realm=\"Veyra\"".to_string(),
                    ),
                ],
                b"nope".to_vec(),
            ),
        );
        let mut auth = HashMap::new();
        auth.insert(
            "http://example.com/a.js".to_string(),
            (
                "Basic dXNlcjpwYXNz".to_string(),
                (200, ct("text/javascript"), b"hooked();".to_vec()),
            ),
        );
        let (mut loader, calls, headers_seen) = loader_with_auth(routes, auth);
        let auth_pauses = Arc::new(AtomicUsize::new(0));
        let auth_pauses_hook = auth_pauses.clone();
        let mut hook: InterceptionHook = Box::new(move |q| match q.phase {
            InterceptPhase::Request => InterceptDecision::cont(),
            InterceptPhase::Response => InterceptDecision::cont(),
            InterceptPhase::Auth => {
                auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
                assert_eq!(
                    q.auth_challenges,
                    vec![("Basic".to_string(), "Veyra".to_string())],
                    "challenges: {:?}",
                    q.auth_challenges
                );
                InterceptDecision::ContinueWithAuth {
                    credentials: Some(("user".to_string(), "pass".to_string())),
                }
            }
        });
        let results = loader.fetch_many_with_hook(
            &[req("http://example.com/a.js", ResourceKind::Script)],
            Some(&mut hook),
            false,
        );
        let loaded = results[0].as_ref().unwrap();
        assert_eq!(loaded.body, b"hooked();".to_vec());
        assert_eq!(loaded.status, 200);
        assert_eq!(
            auth_pauses.load(Ordering::SeqCst),
            1,
            "exactly one Auth pause"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2, "first fetch + one retry");
        assert!(
            headers_seen.lock().unwrap().iter().any(|(k, v)| {
                k.eq_ignore_ascii_case("authorization") && v == "Basic dXNlcjpwYXNz"
            }),
            "retry carried the Authorization header: {:?}",
            headers_seen.lock().unwrap()
        );
    }

    /// M144 item 4: the M68 auth retry carries the module
    /// entry's credentials mode — the retried request goes
    /// through the M140 channel (`FetchCredentials`, mode + the
    /// referrer as the request origin), not the plain `None`
    /// treatment. The canned client records every
    /// `fetch_raw_with_method` call's credentials: the batch
    /// fetch uses the trait-default `fetch_many` (plain `fetch`,
    /// no channel — the REAL client's override forwards
    /// `fr.credentials`, proven by the M142 gates), so the ONLY
    /// `fetch_raw_with_method` call here is the retry itself.
    #[test]
    fn fetch_many_with_hook_auth_retry_carries_module_credentials() {
        let mut routes = HashMap::new();
        routes.insert(
            "http://example.com/a.js".to_string(),
            (
                401,
                vec![
                    ("content-type".to_string(), "text/javascript".to_string()),
                    (
                        "www-authenticate".to_string(),
                        "Basic realm=\"Veyra\"".to_string(),
                    ),
                ],
                b"nope".to_vec(),
            ),
        );
        let mut auth = HashMap::new();
        auth.insert(
            "http://example.com/a.js".to_string(),
            (
                "Basic dXNlcjpwYXNz".to_string(),
                (200, ct("text/javascript"), b"hooked();".to_vec()),
            ),
        );
        let (mut loader, calls, _headers_seen, credentials_seen) =
            loader_with_auth_credentials(routes, auth);
        let mut hook: InterceptionHook = Box::new(move |q| match q.phase {
            InterceptPhase::Request => InterceptDecision::cont(),
            InterceptPhase::Response => InterceptDecision::cont(),
            InterceptPhase::Auth => InterceptDecision::ContinueWithAuth {
                credentials: Some(("user".to_string(), "pass".to_string())),
            },
        });
        let mut request = req("http://example.com/a.js", ResourceKind::Script);
        request.module_credentials = Some(CredentialsMode::Include);
        let results =
            loader.fetch_many_with_hook(&[request], Some(&mut hook), false);
        let loaded = results[0].as_ref().unwrap();
        assert_eq!(loaded.body, b"hooked();".to_vec());
        assert_eq!(loaded.status, 200);
        assert_eq!(calls.load(Ordering::SeqCst), 2, "first fetch + one retry");
        let expected = Some(FetchCredentials {
            mode: CredentialsMode::Include,
            origin: "http://example.com/page.html".to_string(),
        });
        assert_eq!(
            credentials_seen.lock().unwrap().as_slice(),
            &[expected],
            "the retry — and only the retry — carries the entry's mode"
        );
    }

    /// M64: the one-retry rule at the loader — wrong
    /// credentials retry once, the second 401 does NOT pause
    /// again, and the resource fails as a 401.
    #[test]
    fn fetch_many_with_hook_auth_wrong_credentials_pauses_once() {
        let mut routes = HashMap::new();
        routes.insert(
            "http://example.com/a.js".to_string(),
            (
                401,
                vec![
                    ("content-type".to_string(), "text/javascript".to_string()),
                    (
                        "www-authenticate".to_string(),
                        "Basic realm=\"Veyra\"".to_string(),
                    ),
                ],
                b"nope".to_vec(),
            ),
        );
        // The gate expects different credentials than the hook
        // supplies, so the retry 401s again.
        let mut auth = HashMap::new();
        auth.insert(
            "http://example.com/a.js".to_string(),
            (
                "Basic d3Jvbmc6Y3JlZHM=".to_string(),
                (200, ct("text/javascript"), b"hooked();".to_vec()),
            ),
        );
        let (mut loader, calls, _) = loader_with_auth(routes, auth);
        let auth_pauses = Arc::new(AtomicUsize::new(0));
        let auth_pauses_hook = auth_pauses.clone();
        let mut hook: InterceptionHook = Box::new(move |q| match q.phase {
            InterceptPhase::Request => InterceptDecision::cont(),
            InterceptPhase::Response => InterceptDecision::cont(),
            InterceptPhase::Auth => {
                auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
                InterceptDecision::ContinueWithAuth {
                    credentials: Some(("user".to_string(), "pass".to_string())),
                }
            }
        });
        let results = loader.fetch_many_with_hook(
            &[req("http://example.com/a.js", ResourceKind::Script)],
            Some(&mut hook),
            false,
        );
        assert!(results[0].is_err(), "second 401 fails the resource");
        assert_eq!(
            auth_pauses.load(Ordering::SeqCst),
            1,
            "no second Auth pause"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2, "first fetch + one retry");
    }

    /// M68: the loader path — a Digest-only challenge is now
    /// answered with a Digest `Authorization` (M64's
    /// "never retries" was Tier 2; the retry resolves the
    /// resource). The canned server accepts ANY Digest
    /// header (random cnonce); the header's correctness is
    /// proven by the real-server engine tests.
    #[test]
    fn fetch_many_with_hook_auth_digest_only_resolves_with_digest() {
        let mut routes = HashMap::new();
        routes.insert(
            "http://example.com/a.js".to_string(),
            (
                401,
                vec![
                    ("content-type".to_string(), "text/javascript".to_string()),
                    (
                        "www-authenticate".to_string(),
                        "Digest realm=\"Veyra\", nonce=\"abc\"".to_string(),
                    ),
                ],
                b"nope".to_vec(),
            ),
        );
        let mut digest_auth = HashMap::new();
        digest_auth.insert(
            "http://example.com/a.js".to_string(),
            (
                200,
                vec![("content-type".to_string(), "text/javascript".to_string())],
                b"hooked();".to_vec(),
            ),
        );
        let (mut loader, calls, headers_seen) = loader_with_digest_auth(routes, digest_auth);
        let auth_pauses = Arc::new(AtomicUsize::new(0));
        let auth_pauses_hook = auth_pauses.clone();
        let mut hook: InterceptionHook = Box::new(move |q| match q.phase {
            InterceptPhase::Request => InterceptDecision::cont(),
            InterceptPhase::Response => InterceptDecision::cont(),
            InterceptPhase::Auth => {
                auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
                assert_eq!(
                    q.auth_challenges,
                    vec![("Digest".to_string(), "Veyra".to_string())],
                    "challenges: {:?}",
                    q.auth_challenges
                );
                InterceptDecision::ContinueWithAuth {
                    credentials: Some(("user".to_string(), "pass".to_string())),
                }
            }
        });
        let results = loader.fetch_many_with_hook(
            &[req("http://example.com/a.js", ResourceKind::Script)],
            Some(&mut hook),
            false,
        );
        let loaded = results[0].as_ref().unwrap();
        assert_eq!(loaded.body, b"hooked();".to_vec());
        assert_eq!(loaded.status, 200);
        assert_eq!(
            auth_pauses.load(Ordering::SeqCst),
            1,
            "exactly one Auth pause"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2, "first fetch + one retry");
        assert!(
            headers_seen.lock().unwrap().iter().any(|(k, v)| {
                k.eq_ignore_ascii_case("authorization") && v.starts_with("Digest ")
            }),
            "retry carried a Digest Authorization header: {:?}",
            headers_seen.lock().unwrap()
        );
    }

    /// M64: `default` / `cancel` (no credentials) at Auth
    /// resume with the 401 — no retry, one pause.
    #[test]
    fn fetch_many_with_hook_auth_no_credentials_resumes_with_401() {
        let mut routes = HashMap::new();
        routes.insert(
            "http://example.com/a.js".to_string(),
            (
                401,
                vec![
                    ("content-type".to_string(), "text/javascript".to_string()),
                    (
                        "www-authenticate".to_string(),
                        "Basic realm=\"Veyra\"".to_string(),
                    ),
                ],
                b"nope".to_vec(),
            ),
        );
        let (mut loader, calls) = loader_with(routes);
        let auth_pauses = Arc::new(AtomicUsize::new(0));
        let auth_pauses_hook = auth_pauses.clone();
        let mut hook: InterceptionHook = Box::new(move |q| match q.phase {
            InterceptPhase::Request => InterceptDecision::cont(),
            InterceptPhase::Response => InterceptDecision::cont(),
            InterceptPhase::Auth => {
                auth_pauses_hook.fetch_add(1, Ordering::SeqCst);
                InterceptDecision::ContinueWithAuth { credentials: None }
            }
        });
        let results = loader.fetch_many_with_hook(
            &[req("http://example.com/a.js", ResourceKind::Script)],
            Some(&mut hook),
            false,
        );
        assert!(results[0].is_err(), "401 without credentials fails the resource");
        assert_eq!(
            auth_pauses.load(Ordering::SeqCst),
            1,
            "exactly one Auth pause"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1, "no retry fetch");
    }

    #[test]
    fn fetch_many_respects_count_cap() {
        let mut routes = HashMap::new();
        for i in 0..3 {
            routes.insert(
                format!("http://example.com/{i}.css"),
                (200, ct("text/css"), b"div{}".to_vec()),
            );
        }
        let (mut loader, calls) = loader_with(routes);
        loader.set_max_resources(2);
        let reqs: Vec<ResourceRequest> = (0..3)
            .map(|i| req(&format!("http://example.com/{i}.css"), ResourceKind::Stylesheet))
            .collect();
        let results = loader.fetch_many(&reqs);
        assert!(results[0].is_ok());
        assert!(results[1].is_ok());
        assert_eq!(results[2].as_ref().unwrap_err().reason, "TooManyResources");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(loader.stats().loaded, 2);
        assert_eq!(loader.stats().failed, 1);
    }

    #[test]
    fn fetch_api_returns_any_status_and_enforces_caps() {
        let mut routes = HashMap::new();
        routes.insert(
            "http://example.com/gone".to_string(),
            (404, vec![], b"nope".to_vec()),
        );
        routes.insert(
            "http://example.com/big".to_string(),
            (200, vec![], vec![0u8; 1024]),
        );
        let (mut loader, _calls) = loader_with(routes);
        // A 404 is a result, not an error.
        let ok = loader
            .fetch_api("default", "http://example.com/gone", &[], "GET", None, None, None, None)
            .unwrap();
        assert_eq!(ok.status, 404);
        assert_eq!(ok.body, b"nope");
        assert_eq!(ok.final_url, "http://example.com/gone");
        // A network failure is a plain string.
        let err = loader
            .fetch_api("default", "http://example.com/unknown", &[], "GET", None, None, None, None)
            .unwrap_err();
        assert!(!err.is_empty());
        // The per-resource cap is enforced.
        loader.set_max_bytes_per_resource(100);
        assert!(loader
            .fetch_api("default", "http://example.com/big", &[], "GET", None, None, None, None)
            .is_err());
        // fetch_api does not touch the load-time stats.
        assert_eq!(loader.stats().requested, 0);
        assert_eq!(loader.stats().loaded, 0);
    }

    /// M65: `fetch_api` forwards the JS `fetch()` method + body
    /// to the client's `fetch_raw_with_method` — a POST reaches
    /// the client with its bytes, and a GET still arrives as
    /// `("GET", None)`.
    #[test]
    fn fetch_api_forwards_post_method_and_body() {
        let mut routes = HashMap::new();
        routes.insert(
            "http://example.com/echo".to_string(),
            (200, vec![], b"posted".to_vec()),
        );
        let (mut loader, methods) = loader_with_methods(routes);
        let ok = loader
            .fetch_api(
                "default",
                "http://example.com/echo",
                &[("content-type".to_string(), "text/plain;charset=UTF-8".to_string())],
                "POST",
                Some(b"hello=world"),
                None,
                None,
                None,
            )
            .unwrap();
        assert_eq!(ok.status, 200);
        assert_eq!(ok.body, b"posted");
        let get = loader
            .fetch_api("default", "http://example.com/echo", &[], "GET", None, None, None, None)
            .unwrap();
        assert_eq!(get.status, 200);
        let seen = methods.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].0, "POST");
        assert_eq!(seen[0].1.as_deref(), Some(b"hello=world".as_slice()));
        assert_eq!(seen[1].0, "GET");
        assert_eq!(seen[1].1, None);
    }
}
